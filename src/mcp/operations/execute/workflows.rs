//! Task-level read workflows built from existing bounded services.

use anyhow::{Result, anyhow, bail};
use chrono::{DateTime, Days, NaiveDate, SecondsFormat, Utc};
use futures::StreamExt;
use serde_json::{Map, Value, json};
use uuid::Uuid;

use crate::mcp::auth::{McpAccessPolicy, McpScope};
use crate::mcp::dispatcher::McpApiResponse;
use crate::service::billing::{
    AttemptsQuery, ReportQuery, query_billing_attempts_page_value, query_billing_report_value,
};
use crate::service::stats::{RecentRequestsQuery, query_recent_requests_value};
use crate::state::AppState;

use super::billing::compact_billing_attempts;
use super::common::{api_error, positive_integer, reject_unknown_keys};
use super::logs::compact_recent_logs;
use super::{execute_operation, operation_is_read_only};

/// Maximum roots enriched with billing attempts in one investigation.
const MAX_BILLING_ENRICHED_ROOTS: usize = 3;

/// Investigates recent requests with bounded retry grouping and optional billing attempts.
#[allow(clippy::too_many_lines)]
pub(super) async fn execute_logs_investigate(
    state: &AppState,
    policy: McpAccessPolicy,
    args: &Map<String, Value>,
) -> Result<McpApiResponse> {
    reject_unknown_keys(
        args,
        &[
            "range",
            "status",
            "projectId",
            "providerId",
            "limit",
            "startTime",
            "endTime",
        ],
    )?;
    let limit = positive_integer(args.get("limit"), 5, 10, "limit")?;
    let status = match args.get("status").and_then(Value::as_str) {
        None => "error",
        Some(value @ ("all" | "success" | "error")) => value,
        Some(_) => bail!("args.status must be one of 'all', 'success', or 'error'"),
    };
    let range = args.get("range").and_then(Value::as_str).unwrap_or("24h");
    let window_seconds = match range {
        "1h" => 3600,
        "6h" => 6 * 3600,
        "24h" => 24 * 3600,
        "7d" => 7 * 24 * 3600,
        "30d" => 30 * 24 * 3600,
        _ => bail!("args.range must be one of 1h, 6h, 24h, 7d, or 30d"),
    };
    let now = Utc::now();
    let default_start =
        DateTime::from_timestamp(now.timestamp() - window_seconds, 0).unwrap_or(now);
    let start_time = args.get("startTime").and_then(Value::as_str).map_or_else(
        || default_start.to_rfc3339_opts(SecondsFormat::Secs, true),
        str::to_string,
    );
    let end_time = args.get("endTime").and_then(Value::as_str).map_or_else(
        || now.to_rfc3339_opts(SecondsFormat::Secs, true),
        str::to_string,
    );
    let page_size = u32::try_from(limit.saturating_mul(2).max(5)).unwrap_or(20);
    let query = RecentRequestsQuery {
        project_id: args
            .get("projectId")
            .and_then(Value::as_str)
            .map(str::to_string),
        provider_id: args
            .get("providerId")
            .and_then(Value::as_str)
            .map(str::to_string),
        model_id: None,
        status: Some(status.to_string()),
        model_type: None,
        start_time: Some(start_time.clone()),
        end_time: Some(end_time.clone()),
        page: Some(1),
        page_size: Some(page_size.min(20)),
        limit: None,
    };
    let body = match query_recent_requests_value(state, &query).await {
        Ok(body) => body,
        Err(error) => {
            let (status, body) = api_error(error);
            return Ok(McpApiResponse { status, body });
        }
    };
    let limit_usize = usize::try_from(limit).unwrap_or(5);
    let compact = compact_recent_logs(body, limit_usize.saturating_mul(2));
    let items = compact
        .get("items")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    let mut grouped: Vec<(String, Vec<Value>)> = Vec::new();
    for item in items {
        let uid = item
            .get("requestUid")
            .and_then(Value::as_str)
            .unwrap_or("unknown")
            .to_string();
        if let Some((_, attempts)) = grouped.iter_mut().find(|(existing, _)| *existing == uid) {
            attempts.push(item);
        } else {
            grouped.push((uid, vec![item]));
        }
    }
    let total_roots = grouped.len();
    let mut roots = Vec::new();
    for (root_index, (uid, attempts)) in grouped.into_iter().take(limit_usize).enumerate() {
        let attempt_count = attempts.len();
        let has_retries = attempt_count > 1
            || attempts
                .iter()
                .any(|item| item.get("hasRetries").and_then(Value::as_bool) == Some(true));
        let mut root = json!({
            "requestUid": uid,
            "attemptCount": attempt_count,
            "hasRetries": has_retries,
            "attempts": attempts,
        });
        if root_index < MAX_BILLING_ENRICHED_ROOTS
            && policy.allows_scope(McpScope::Billing)
            && let Ok(request_uid) = Uuid::parse_str(&uid)
            && let Some(root_object) = root.as_object_mut()
        {
            let billing_query = AttemptsQuery {
                request_uid,
                page: Some(1),
            };
            match query_billing_attempts_page_value(state, &billing_query, 10).await {
                Ok(body) => {
                    root_object.insert("billing".to_string(), compact_billing_attempts(body));
                }
                Err(error) => {
                    let (status, body) = api_error(error);
                    root_object.insert(
                        "billing".to_string(),
                        json!({"ok":false,"status":status,"error":body}),
                    );
                }
            }
        }
        roots.push(root);
    }
    Ok(McpApiResponse {
        status: 200,
        body: json!({
            "window": {"startTime": start_time, "endTime": end_time, "range": range},
            "status": status,
            "items": roots,
            "total": total_roots,
            "coverage": "bounded sample; totals describe only returned roots",
        }),
    })
}

/// Aggregates bounded original-currency billing totals for one date range.
pub(super) async fn execute_billing_compare(
    state: &AppState,
    args: &Map<String, Value>,
) -> Result<McpApiResponse> {
    reject_unknown_keys(args, &["from", "to", "projectId", "providerId", "modelId"])?;
    let today = Utc::now().date_naive();
    let to = parse_date(args.get("to"), today, "to")?;
    let default_from = to.checked_sub_days(Days::new(7)).unwrap_or(to);
    let from = parse_date(args.get("from"), default_from, "from")?;
    if from > to {
        bail!("args.from must be on or before args.to")
    }
    let query = ReportQuery {
        from,
        to,
        project_id: args
            .get("projectId")
            .and_then(Value::as_str)
            .map(str::to_string),
        provider_id: args
            .get("providerId")
            .and_then(Value::as_str)
            .map(str::to_string),
        model_id: args
            .get("modelId")
            .and_then(Value::as_str)
            .map(str::to_string),
        page: Some(1),
    };
    match query_billing_report_value(state, &query).await {
        Ok(body) => {
            let compact = json!({
                "from": from.to_string(),
                "to": to.to_string(),
                "totals": body.get("totals").cloned().unwrap_or_else(|| json!([])),
                "attempts": body.get("attempts").cloned().unwrap_or(json!(0)),
                "unpriced": body.get("unpriced").cloned().unwrap_or(json!(0)),
                "displayCurrency": body.get("displayCurrency").cloned().unwrap_or(Value::Null),
                "convertedTotal": body.get("convertedTotal").cloned().unwrap_or(Value::Null),
                "fxMissingDays": body.get("fxMissingDays").cloned().unwrap_or(json!(0)),
                "hasNext": body.get("hasNext").cloned().unwrap_or(json!(false)),
            });
            Ok(McpApiResponse {
                status: 200,
                body: compact,
            })
        }
        Err(error) => {
            let (status, body) = api_error(error);
            Ok(McpApiResponse { status, body })
        }
    }
}

/// Parses an optional YYYY-MM-DD date argument with a default value.
fn parse_date(value: Option<&Value>, default: NaiveDate, name: &str) -> Result<NaiveDate> {
    match value {
        None => Ok(default),
        Some(Value::String(text)) => NaiveDate::parse_from_str(text, "%Y-%m-%d")
            .map_err(|_| anyhow!("args.{name} must be a YYYY-MM-DD date")),
        Some(_) => bail!("args.{name} must be a YYYY-MM-DD date string"),
    }
}

/// Runs up to four independent read-only operations in one bounded call.
#[allow(clippy::too_many_lines)]
pub(super) async fn execute_read_batch(
    state: &AppState,
    policy: McpAccessPolicy,
    args: &Map<String, Value>,
) -> Result<McpApiResponse> {
    reject_unknown_keys(args, &["operations"])?;
    let Some(operations) = args.get("operations").and_then(Value::as_array) else {
        bail!("args.operations must be an array of 1 to 4 operation requests")
    };
    if operations.is_empty() || operations.len() > 4 {
        bail!("args.operations must contain 1 to 4 items")
    }
    let mut items = Vec::with_capacity(operations.len());
    for (index, item) in operations.iter().enumerate() {
        let Some(object) = item.as_object() else {
            bail!("args.operations[{index}] must be an object")
        };
        if let Some(unknown) = object
            .keys()
            .find(|key| !matches!(key.as_str(), "op" | "args" | "view" | "fields"))
        {
            bail!("args.operations[{index}] has unknown key '{unknown}'")
        }
        let Some(op) = object.get("op").and_then(Value::as_str) else {
            bail!("args.operations[{index}].op must be a string")
        };
        if op == "read.batch" {
            bail!("read.batch cannot be nested")
        }
        let args_value = object.get("args").cloned();
        if args_value.as_ref().is_some_and(|value| !value.is_object()) {
            bail!("args.operations[{index}].args must be an object")
        }
        let view = object
            .get("view")
            .and_then(Value::as_str)
            .map(str::to_string);
        let fields = object.get("fields").cloned();
        items.push((index, op.to_string(), args_value, view, fields));
    }
    let mut stream = futures::stream::iter(items.into_iter().map(
        |(index, op, item_args, view, fields)| async move {
            if !operation_is_read_only(policy, &op) {
                return (
                    index,
                    json!({
                        "index": index,
                        "op": op,
                        "ok": false,
                        "error": {
                            "code": "operation_not_permitted",
                            "message": "read.batch only accepts permitted read or validate operations"
                        }
                    }),
                );
            }
            let response = Box::pin(execute_operation(
                state,
                policy,
                &op,
                item_args.as_ref(),
                view.as_deref(),
                fields.as_ref(),
            ))
            .await;
            let value = match response {
                Ok(response) if response.is_ok() => json!({
                    "index": index,
                    "op": op,
                    "ok": true,
                    "data": response.body,
                }),
                Ok(response) => json!({
                    "index": index,
                    "op": op,
                    "ok": false,
                    "status": response.status,
                    "error": response.body,
                }),
                Err(error) => json!({
                    "index": index,
                    "op": op,
                    "ok": false,
                    "error": {"code": "invalid_operation", "message": error.to_string()},
                }),
            };
            (index, value)
        },
    ))
    .buffer_unordered(2);
    let mut results = Vec::with_capacity(4);
    while let Some((index, value)) = stream.next().await {
        results.push((index, value));
    }
    results.sort_by_key(|(index, _)| *index);
    Ok(McpApiResponse {
        status: 200,
        body: json!({"results": results.into_iter().map(|(_, value)| value).collect::<Vec<_>>() }),
    })
}

/// Runs one built-in read-only recipe used by sandbox `codemode.run`.
///
/// # Errors
/// Returns an error for an unknown recipe name or an upstream operation failure.
pub(crate) async fn execute_recipe(
    state: &AppState,
    policy: McpAccessPolicy,
    name: &str,
    args: Option<&Value>,
) -> Result<Value> {
    let (op, args_value, fields) = match name {
        "health" => ("system.health", json!({}), None),
        "recent-errors" => (
            "logs.recent",
            json!({
                "status": args.and_then(|v| v.get("status")).and_then(Value::as_str).unwrap_or("error"),
                "limit": args.and_then(|v| v.get("limit")).and_then(Value::as_u64).unwrap_or(5),
                "projectId": args.and_then(|v| v.get("projectId")).cloned().unwrap_or(Value::Null),
            }),
            None,
        ),
        "provider-models" => (
            "listProviderModels",
            json!({
                "q": args.and_then(|v| v.get("q")).cloned().unwrap_or(Value::Null),
                "providerId": args.and_then(|v| v.get("providerId")).cloned().unwrap_or(Value::Null),
                "pageSize": args.and_then(|v| v.get("limit")).and_then(Value::as_u64).unwrap_or(20),
            }),
            Some(json!([
                "items.id",
                "items.slug",
                "items.name",
                "items.providerId",
                "items.enabled"
            ])),
        ),
        "billing-attempts" => {
            let Some(request_uid) = args.and_then(|v| v.get("requestUid")).cloned() else {
                bail!("recipe 'billing-attempts' requires args.requestUid")
            };
            ("billing.attempts", json!({"requestUid": request_uid}), None)
        }
        other => bail!(
            "unknown recipe '{other}'; available recipes: health, recent-errors, provider-models, billing-attempts"
        ),
    };
    let mut filtered_args = Map::new();
    if let Some(object) = args_value.as_object() {
        for (key, value) in object {
            if !value.is_null() {
                filtered_args.insert(key.clone(), value.clone());
            }
        }
    }
    let response = execute_operation(
        state,
        policy,
        op,
        Some(&Value::Object(filtered_args)),
        None,
        fields.as_ref(),
    )
    .await?;
    if response.is_ok() {
        Ok(response.body)
    } else {
        bail!(
            "recipe '{name}' failed with status {}: {}",
            response.status,
            response.body
        )
    }
}

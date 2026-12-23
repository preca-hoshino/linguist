//! Bounded recent-log operation and result projection.

use anyhow::{Result, anyhow, bail};
use serde_json::{Map, Value, json};

use crate::mcp::dispatcher::McpApiResponse;
use crate::service::stats::{RecentRequestsQuery, query_recent_requests_value};
use crate::state::AppState;

use super::common::{
    api_error, positive_integer, reject_unknown_keys, validate_argument_string_lengths,
};

/// Executes a bounded recent-log query using the existing shared service DTO.
pub(super) async fn execute_recent_logs(
    state: &AppState,
    args: &Map<String, Value>,
) -> Result<McpApiResponse> {
    const ALLOWED: &[&str] = &[
        "startTime",
        "endTime",
        "status",
        "modelType",
        "projectId",
        "providerId",
        "modelId",
        "page",
        "limit",
    ];
    reject_unknown_keys(args, ALLOWED)?;
    validate_argument_string_lengths(
        args,
        &[
            "startTime",
            "endTime",
            "status",
            "modelType",
            "projectId",
            "providerId",
            "modelId",
        ],
        256,
    )?;
    validate_recent_status(args)?;
    validate_nonempty_filters(
        args,
        &[
            "startTime",
            "endTime",
            "modelType",
            "projectId",
            "providerId",
            "modelId",
        ],
    )?;
    let limit = positive_integer(args.get("limit"), 5, 20, "limit")?;
    let page = positive_integer(args.get("page"), 1, 100_000, "page")?;
    let query_value = json!({
        "startTime": args.get("startTime"),
        "endTime": args.get("endTime"),
        "status": args.get("status"),
        "modelType": args.get("modelType"),
        "projectId": args.get("projectId"),
        "providerId": args.get("providerId"),
        "modelId": args.get("modelId"),
        "page": page,
        "pageSize": limit,
    });
    let query: RecentRequestsQuery = serde_json::from_value(query_value)
        .map_err(|error| anyhow!("invalid logs.recent args: {error}"))?;
    match query_recent_requests_value(state, &query).await {
        Ok(body) => Ok(McpApiResponse {
            status: 200,
            body: compact_recent_logs(body, usize::try_from(limit).unwrap_or(20)),
        }),
        Err(error) => {
            let (status, body) = api_error(error);
            Ok(McpApiResponse { status, body })
        }
    }
}

/// Reads bounded script execution history with safe failure diagnostics.
pub(super) async fn execute_script_logs(
    state: &AppState,
    args: &Map<String, Value>,
) -> Result<McpApiResponse> {
    reject_unknown_keys(
        args,
        &[
            "q",
            "status",
            "hook",
            "owner",
            "startTime",
            "endTime",
            "page",
            "limit",
        ],
    )?;
    validate_argument_string_lengths(
        args,
        &["q", "status", "hook", "owner", "startTime", "endTime"],
        120,
    )?;
    let limit = positive_integer(args.get("limit"), 5, 20, "limit")?;
    let page = positive_integer(args.get("page"), 1, 100_000, "page")?;
    let mut params = args.clone();
    params.remove("limit");
    params.insert("pageSize".to_string(), json!(limit));
    params.insert("page".to_string(), json!(page));
    let query: crate::web::script_logs_api::QueryParams =
        serde_json::from_value(Value::Object(params))?;
    match crate::web::script_logs_api::query_value(state, &query).await {
        Ok(mut body) => {
            if let Some(obj) = body.as_object_mut() {
                obj.remove("available");
                obj.remove("liveItems");
            }
            Ok(McpApiResponse { status: 200, body })
        }
        Err(error) => {
            let (status, body) = api_error(error);
            Ok(McpApiResponse { status, body })
        }
    }
}

/// Rejects statuses that the shared query layer would otherwise silently ignore.
pub(super) fn validate_recent_status(args: &Map<String, Value>) -> Result<()> {
    if let Some(status) = args.get("status") {
        match status.as_str() {
            Some("all" | "success" | "error") => {}
            _ => bail!("args.status must be one of 'all', 'success', or 'error'"),
        }
    }
    Ok(())
}

/// Rejects empty strings that would otherwise be normalized into an unfiltered query.
pub(super) fn validate_nonempty_filters(args: &Map<String, Value>, keys: &[&str]) -> Result<()> {
    for key in keys {
        if args
            .get(*key)
            .and_then(Value::as_str)
            .is_some_and(|value| value.trim().is_empty())
        {
            bail!("args.{key} must not be empty when supplied")
        }
    }
    Ok(())
}

/// Removes administrative filter options and unneeded details from recent logs.
pub(super) fn compact_recent_logs(mut body: Value, limit: usize) -> Value {
    const ITEM_FIELDS: &[&str] = &[
        "requestUid",
        "createdAt",
        "projectId",
        "projectName",
        "callModelId",
        "callModelName",
        "providerId",
        "providerName",
        "modelId",
        "modelName",
        "attemptIndex",
        "hasRetries",
        "statusCode",
        "upstreamStatusCode",
        "downstreamStatusCode",
        "upstreamOutcome",
        "downstreamOutcome",
        "modelType",
        "isStream",
        "inputTokens",
        "outputTokens",
        "cacheReadTokens",
        "cacheHitRate",
        "totalTokens",
        "ttftMs",
        "totalDurationMs",
        "billingCurrency",
        "billingAmount",
        "billingStatus",
    ];
    if let Some(object) = body.as_object_mut() {
        if let Some(items) = object.get_mut("items").and_then(Value::as_array_mut) {
            items.truncate(limit);
            for item in items {
                if let Some(item) = item.as_object_mut() {
                    item.retain(|key, _| ITEM_FIELDS.contains(&key.as_str()));
                }
            }
        }
        for key in ["projects", "providers", "models"] {
            object.remove(key);
        }
    }
    body
}

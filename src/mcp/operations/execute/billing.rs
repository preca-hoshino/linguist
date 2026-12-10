//! Bounded retry-chain billing operation and safe result projection.

use anyhow::{Result, anyhow, bail};
use serde_json::{Map, Value};

use crate::mcp::dispatcher::McpApiResponse;
use crate::service::billing::{AttemptsQuery, query_billing_attempts_page_value};
use crate::state::AppState;

use super::common::{api_error, positive_integer, reject_unknown_keys};

/// Executes the existing bounded retry-chain billing service, then caps visible attempts.
pub(super) async fn execute_billing_attempts(
    state: &AppState,
    args: &Map<String, Value>,
) -> Result<McpApiResponse> {
    reject_unknown_keys(args, &["requestUid", "page", "limit"])?;
    if args.get("requestUid").and_then(Value::as_str).is_none() {
        bail!("args.requestUid is required and must be a UUID string")
    }
    let limit = usize::try_from(positive_integer(args.get("limit"), 5, 20, "limit")?).unwrap_or(20);
    let mut query_args = args.clone();
    query_args.remove("limit");
    let query: AttemptsQuery = serde_json::from_value(Value::Object(query_args))
        .map_err(|error| anyhow!("invalid billing.attempts args: {error}"))?;
    match query_billing_attempts_page_value(state, &query, limit).await {
        Ok(body) => Ok(McpApiResponse {
            status: 200,
            body: compact_billing_attempts(body),
        }),
        Err(error) => {
            let (status, body) = api_error(error);
            Ok(McpApiResponse { status, body })
        }
    }
}

/// Projects billing attempts to safe summary fields and preserves pagination metadata.
pub(super) fn compact_billing_attempts(mut body: Value) -> Value {
    const ITEM_FIELDS: &[&str] = &[
        "requestUid",
        "parentRequestUid",
        "attemptIndex",
        "createdAt",
        "projectId",
        "projectName",
        "providerId",
        "providerName",
        "modelId",
        "modelName",
        "statusCode",
        "currency",
        "amount",
        "convertedAmount",
        "billingStatus",
    ];
    if let Some(items) = body.get_mut("items").and_then(Value::as_array_mut) {
        for item in items {
            if let Some(item) = item.as_object_mut() {
                item.retain(|key, _| ITEM_FIELDS.contains(&key.as_str()));
            }
        }
    }
    body
}

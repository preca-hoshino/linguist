//! Health-operation execution and dependency-state projection.

use anyhow::Result;
use serde_json::{Map, Value, json};

use crate::mcp::dispatcher::McpApiResponse;
use crate::service::health::query_healthz_value;
use crate::state::AppState;

use super::common::reject_unknown_keys;

/// Executes the dependency health probe while hiding diagnostic strings.
pub(super) async fn execute_health(
    state: &AppState,
    args: &Map<String, Value>,
) -> Result<McpApiResponse> {
    reject_unknown_keys(args, &[])?;
    let (_, body) = query_healthz_value(state).await;
    // A degraded readiness probe is still a successful MCP read; report degradation in `data`.
    Ok(McpApiResponse {
        status: 200,
        body: json!({
            "status": body.get("status").cloned().unwrap_or(Value::String("degraded".to_string())),
            "service": body.get("service").cloned().unwrap_or(Value::String("linguist".to_string())),
            "database": stable_dependency(body.get("database")),
            "redis": stable_dependency(body.get("redis")),
        }),
    })
}

/// Maps a health dependency value to a stable state without exposing diagnostic strings.
pub(super) fn stable_dependency(value: Option<&Value>) -> Value {
    let Some(value) = value.and_then(Value::as_str) else {
        return Value::String("unknown".to_string());
    };
    if value == "ok" || value == "disabled" {
        Value::String(value.to_string())
    } else if value.starts_with("degraded:") {
        Value::String("degraded".to_string())
    } else {
        Value::String("unavailable".to_string())
    }
}

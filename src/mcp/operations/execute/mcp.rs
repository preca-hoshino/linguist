//! Typed MCP operations for MCP Gateway telemetry, server probing, and Core runtime.

use anyhow::{Result, anyhow, bail};
use serde_json::{Map, Value, json};

use crate::mcp::dispatcher::McpApiResponse;
use crate::mcp_gateway::admin_api::{McpLogsQuery, query_recent_mcp_logs_value, test_server_value};
use crate::mcp_gateway::stats_api::{RangeQuery, query_mcp_overview};
use crate::service::stats::{RuntimeMonitoringQuery, query_monitoring_runtime_value};
use crate::state::AppState;

use super::common::{
    api_error, optional_nonempty_string, positive_integer, reject_unknown_keys,
    validate_argument_string_lengths,
};

/// Reads one bounded page of recent MCP gateway calls (`mcp.logs.recent`).
pub(super) async fn execute_mcp_recent_logs(
    state: &AppState,
    args: &Map<String, Value>,
) -> Result<McpApiResponse> {
    const ALLOWED: &[&str] = &[
        "endpointId",
        "serverId",
        "errorLayer",
        "includeProtocol",
        "startTime",
        "endTime",
        "page",
        "limit",
    ];
    reject_unknown_keys(args, ALLOWED)?;
    validate_argument_string_lengths(
        args,
        &[
            "endpointId",
            "serverId",
            "errorLayer",
            "startTime",
            "endTime",
        ],
        256,
    )?;
    if let Some(layer) = args.get("errorLayer").and_then(Value::as_str)
        && !matches!(layer, "ok" | "error" | "transport" | "jsonrpc" | "tool")
    {
        bail!("args.errorLayer must be one of ok, error, transport, jsonrpc, or tool");
    }
    if let Some(inc) = args.get("includeProtocol")
        && !inc.is_boolean()
    {
        bail!("args.includeProtocol must be a boolean");
    }
    let limit = positive_integer(args.get("limit"), 5, 20, "limit")?;
    let page = positive_integer(args.get("page"), 1, 100_000, "page")?;
    let query_val = json!({
        "endpointId": args.get("endpointId"),
        "serverId": args.get("serverId"),
        "errorLayer": args.get("errorLayer"),
        "includeProtocol": args.get("includeProtocol"),
        "startTime": args.get("startTime"),
        "endTime": args.get("endTime"),
        "page": page,
        "pageSize": limit,
    });
    let query: McpLogsQuery = serde_json::from_value(query_val)
        .map_err(|error| anyhow!("invalid mcp.logs.recent args: {error}"))?;
    match query_recent_mcp_logs_value(state, &query).await {
        Ok(mut body) => {
            if let Some(obj) = body.as_object_mut() {
                obj.remove("endpoints");
                obj.remove("servers");
            }
            Ok(McpApiResponse { status: 200, body })
        }
        Err(error) => {
            let (status, body) = api_error(error);
            Ok(McpApiResponse { status, body })
        }
    }
}

/// Reads MCP gateway overview KPIs and daily call counts (`mcp.overview`).
pub(super) async fn execute_mcp_overview(
    state: &AppState,
    args: &Map<String, Value>,
) -> Result<McpApiResponse> {
    reject_unknown_keys(args, &["days"])?;
    let days = positive_integer(args.get("days"), 30, 371, "days")?;
    let query: RangeQuery = serde_json::from_value(json!({ "days": days }))
        .map_err(|error| anyhow!("invalid mcp.overview args: {error}"))?;
    match query_mcp_overview(state, &query).await {
        Ok(body) => Ok(McpApiResponse { status: 200, body }),
        Err(error) => {
            let (status, body) = api_error(error);
            Ok(McpApiResponse { status, body })
        }
    }
}

/// Reads gateway runtime telemetry (`core.runtime`).
pub(super) async fn execute_core_runtime(
    state: &AppState,
    args: &Map<String, Value>,
) -> Result<McpApiResponse> {
    reject_unknown_keys(args, &["range", "window", "startTime", "endTime"])?;
    validate_argument_string_lengths(args, &["range", "window", "startTime", "endTime"], 128)?;
    let query: RuntimeMonitoringQuery = serde_json::from_value(Value::Object(args.clone()))
        .map_err(|error| anyhow!("invalid core.runtime args: {error}"))?;
    match query_monitoring_runtime_value(state, &query).await {
        Ok(body) => Ok(McpApiResponse { status: 200, body }),
        Err(error) => {
            let (status, body) = api_error(error);
            Ok(McpApiResponse { status, body })
        }
    }
}

/// Probes an upstream MCP server (`tools/list`) and syncs cached capabilities (`mcp.server.test`).
pub(super) async fn execute_mcp_server_test(
    state: &AppState,
    args: &Map<String, Value>,
) -> Result<McpApiResponse> {
    reject_unknown_keys(args, &["id"])?;
    validate_argument_string_lengths(args, &["id"], 64)?;
    let Some(id) = optional_nonempty_string(args, "id")? else {
        bail!("args.id is required (msv_...)");
    };
    match test_server_value(state, id).await {
        Ok(body) => Ok(McpApiResponse { status: 200, body }),
        Err(error) => {
            let (status, body) = api_error(error);
            Ok(McpApiResponse { status, body })
        }
    }
}

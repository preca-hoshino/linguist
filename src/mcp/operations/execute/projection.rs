//! Field allowlists and typed-operation result projection.

use anyhow::{Result, anyhow, bail};
use serde_json::{Map, Value};

/// Projects a supported subset of top-level result fields.
pub(super) fn project_fields(operation: &str, body: &Value, fields: &Value) -> Result<Value> {
    validate_fields(operation, fields)?;
    let fields = fields
        .as_array()
        .ok_or_else(|| anyhow!("fields must be an array of field names"))?;
    let mut projected = Map::new();
    for field in fields {
        let field = field
            .as_str()
            .ok_or_else(|| anyhow!("fields entries must be strings"))?;
        if let Some(value) = body.get(field) {
            projected.insert(field.to_string(), value.clone());
        }
    }
    Ok(Value::Object(projected))
}

/// Validates the field whitelist before executing a potentially expensive operation.
pub(super) fn validate_fields(operation: &str, fields: &Value) -> Result<()> {
    let fields = fields
        .as_array()
        .ok_or_else(|| anyhow!("fields must be an array of field names"))?;
    if fields.len() > 32 {
        bail!("fields may contain at most 32 names")
    }
    let allowed: &[&str] = match operation {
        "system.health" => &["status", "service", "database", "redis"],
        "scripts.logs" => &[
            "items",
            "page",
            "pageSize",
            "total",
            "totalPages",
            "dropped",
        ],
        "logs.recent" => &[
            "items",
            "page",
            "pageSize",
            "total",
            "totalPages",
            "hasNext",
            "displayCurrency",
        ],
        "billing.attempts" => &["requestUid", "items", "totals", "unpriced", "hasNext"],
        "catalog.resolve" => &["items", "hasMore", "matched"],
        "mcp.logs.recent" => &["items", "page", "pageSize", "total", "hasNext"],
        "mcp.overview" => &["summary", "days"],
        "core.runtime" => &["snapshot", "series", "summary"],
        "mcp.server.test" => &[
            "ok",
            "protocolVersion",
            "latencyMs",
            "toolCount",
            "tools",
            "error",
        ],
        _ => &[],
    };
    for field in fields {
        let Some(field) = field.as_str() else {
            bail!("fields entries must be strings")
        };
        if !allowed.contains(&field) {
            bail!("unsupported field '{field}' for operation '{operation}'")
        }
    }
    Ok(())
}

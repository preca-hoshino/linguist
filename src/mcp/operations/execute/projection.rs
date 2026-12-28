//! Field allowlists, dotted-field projection, and summary views for MCP results.

use anyhow::{Result, anyhow, bail};
use serde_json::{Map, Value, json};

/// Projects a supported subset of result fields, including dotted paths under arrays.
pub(super) fn project_fields_flexible(
    operation: &str,
    body: &Value,
    fields: &Value,
    enforce_allowlist: bool,
) -> Result<Value> {
    let fields = fields
        .as_array()
        .ok_or_else(|| anyhow!("fields must be an array of field names"))?;
    if fields.len() > 32 {
        bail!("fields may contain at most 32 names")
    }
    let names = fields
        .iter()
        .map(|field| {
            field
                .as_str()
                .map(str::to_string)
                .ok_or_else(|| anyhow!("fields entries must be strings"))
        })
        .collect::<Result<Vec<_>>>()?;
    if enforce_allowlist {
        validate_field_names(operation, &names)?;
    } else {
        validate_present_fields(body, &names)?;
    }
    let mut projected = Map::new();
    for name in names {
        let path = name.split('.').collect::<Vec<_>>();
        copy_path(body, &path, &mut projected, true)?;
    }
    Ok(Value::Object(projected))
}

/// Validates a field list against typed-operation allowlists, accepting dotted children.
pub(super) fn validate_fields(operation: &str, fields: &Value) -> Result<()> {
    let fields = fields
        .as_array()
        .ok_or_else(|| anyhow!("fields must be an array of field names"))?;
    if fields.len() > 32 {
        bail!("fields may contain at most 32 names")
    }
    let names = fields
        .iter()
        .map(|field| {
            field
                .as_str()
                .map(str::to_string)
                .ok_or_else(|| anyhow!("fields entries must be strings"))
        })
        .collect::<Result<Vec<_>>>()?;
    validate_field_names(operation, &names)
}

/// Validates field names against the per-operation allowlist.
fn validate_field_names(operation: &str, fields: &[String]) -> Result<()> {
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
        "logs.investigate" => &[
            "window", "status", "items", "roots", "coverage", "billing", "total",
        ],
        "billing.attempts" => &["requestUid", "items", "totals", "unpriced", "hasNext"],
        "billing.compare" => &[
            "from",
            "to",
            "totals",
            "attempts",
            "unpriced",
            "displayCurrency",
            "convertedTotal",
            "fxMissingDays",
            "hasNext",
        ],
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
        "read.batch" => &["results"],
        _ => &[],
    };
    for field in fields {
        let root = field.split('.').next().unwrap_or(field);
        if !allowed.contains(&root) {
            let available = if allowed.is_empty() {
                "none".to_string()
            } else {
                allowed.join(", ")
            };
            bail!(
                "unsupported field '{field}' for operation '{operation}'; available fields: {available}"
            )
        }
    }
    Ok(())
}

/// Verifies that dotted paths exist in the returned body before projection.
fn validate_present_fields(body: &Value, fields: &[String]) -> Result<()> {
    let available = body.as_object().map_or_else(Vec::new, |object| {
        object.keys().cloned().collect::<Vec<_>>()
    });
    for field in fields {
        let path = field.split('.').collect::<Vec<_>>();
        if !path_exists(body, &path) {
            bail!(
                "unknown field '{field}'; available top-level fields: {}",
                if available.is_empty() {
                    "none".to_string()
                } else {
                    available.join(", ")
                }
            )
        }
    }
    Ok(())
}

/// Returns whether a dotted path can be found in a JSON value (arrays checked per element).
fn path_exists(value: &Value, path: &[&str]) -> bool {
    let Some((first, rest)) = path.split_first() else {
        return true;
    };
    match value {
        Value::Object(map) => {
            let Some(child) = map.get(*first) else {
                return false;
            };
            if rest.is_empty() {
                return true;
            }
            match child {
                Value::Array(items) => items.iter().all(|item| path_exists(item, rest)),
                other => path_exists(other, rest),
            }
        }
        Value::Array(items) => items.iter().all(|item| path_exists(item, path)),
        _ => false,
    }
}

/// Copies the selected dotted path from `source` into `target`, preserving container shape.
fn copy_path(
    source: &Value,
    path: &[&str],
    target: &mut Map<String, Value>,
    root: bool,
) -> Result<()> {
    let Some((first, rest)) = path.split_first() else {
        return Ok(());
    };
    if !root {
        return Ok(());
    }
    let Some(value) = source.get(*first) else {
        bail!("field '{first}' is not present in the result")
    };
    if rest.is_empty() {
        target.insert((*first).to_string(), value.clone());
        return Ok(());
    }
    let projected_child = project_nested(value, rest)?;
    match target.get_mut(*first) {
        Some(existing) => merge_json(existing, projected_child),
        None => {
            target.insert((*first).to_string(), projected_child);
        }
    }
    Ok(())
}

/// Projects remaining path segments through an object or each element of an array.
fn project_nested(value: &Value, path: &[&str]) -> Result<Value> {
    let Some((first, rest)) = path.split_first() else {
        return Ok(value.clone());
    };
    match value {
        Value::Object(map) => {
            let Some(child) = map.get(*first) else {
                bail!("field '{first}' is not present in the result")
            };
            if rest.is_empty() {
                let mut out = Map::new();
                out.insert((*first).to_string(), child.clone());
                Ok(Value::Object(out))
            } else {
                let nested = project_nested(child, rest)?;
                let mut out = Map::new();
                out.insert((*first).to_string(), nested);
                Ok(Value::Object(out))
            }
        }
        Value::Array(items) => {
            let mut out = Vec::with_capacity(items.len());
            for item in items {
                out.push(project_nested(item, path)?);
            }
            Ok(Value::Array(out))
        }
        _ => bail!("cannot project field '{first}' from a scalar value"),
    }
}

/// Merges a projected value into an existing projected value.
fn merge_json(existing: &mut Value, incoming: Value) {
    match (existing, incoming) {
        (Value::Object(left), Value::Object(right)) => {
            for (key, value) in right {
                match left.get_mut(&key) {
                    Some(existing) => merge_json(existing, value),
                    None => {
                        left.insert(key, value);
                    }
                }
            }
        }
        (Value::Array(left), Value::Array(right)) => {
            for (existing_item, incoming_item) in left.iter_mut().zip(right) {
                merge_json(existing_item, incoming_item);
            }
        }
        (existing, incoming) => *existing = incoming,
    }
}

/// Applies the optional `summary` view by dropping heavy optional fields.
pub(super) fn apply_view(view: Option<&str>, body: Value) -> Value {
    if view != Some("summary") {
        return body;
    }
    summarize_value(body)
}

/// Drops script source, long series, and derived metadata from a summary result.
fn summarize_value(value: Value) -> Value {
    match value {
        Value::Object(mut map) => {
            map.remove("derivedMeta");
            map.remove("derivedHooks");
            map.remove("derivedTags");
            if let Some(scripts) = map.get_mut("scripts").and_then(Value::as_array_mut) {
                for script in scripts {
                    if let Some(object) = script.as_object_mut()
                        && let Some(code) = object.remove("code")
                    {
                        object.insert(
                            "codeChars".to_string(),
                            json!(code.as_str().map_or(0, |text| text.chars().count())),
                        );
                    }
                }
            }
            for (key, child) in &mut map {
                if key == "series" {
                    if let Value::Array(items) = child {
                        items.truncate(24);
                    }
                } else {
                    let taken = std::mem::replace(child, Value::Null);
                    *child = summarize_value(taken);
                }
            }
            Value::Object(map)
        }
        Value::Array(items) => Value::Array(items.into_iter().map(summarize_value).collect()),
        other => other,
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

    use super::{apply_view, project_fields_flexible};
    use serde_json::{Value, json};

    #[test]
    fn dot_projection_keeps_item_shape() {
        let body = json!({
            "items": [
                {"id": "a", "slug": "s1", "name": "One", "extra": 1},
                {"id": "b", "slug": "s2", "name": "Two", "extra": 2}
            ],
            "total": 2
        });
        let projected = project_fields_flexible(
            "listProviders",
            &body,
            &json!(["items.id", "items.slug"]),
            false,
        )
        .unwrap();
        assert_eq!(projected["items"][0], json!({"id": "a", "slug": "s1"}));
        assert_eq!(projected["items"][1], json!({"id": "b", "slug": "s2"}));
        assert!(projected.get("total").is_none());
    }

    #[test]
    fn unknown_catalog_fields_report_available_keys() {
        let body = json!({"items": [], "total": 0});
        let error = project_fields_flexible("listProviders", &body, &json!(["missing"]), false)
            .unwrap_err()
            .to_string();
        assert!(error.contains("available top-level fields"));
        assert!(error.contains("items"));
    }

    #[test]
    fn typed_allowlist_still_rejects_unknown_fields() {
        let body = json!({"status": "ok", "databasePassword": "secret"});
        let error =
            project_fields_flexible("system.health", &body, &json!(["databasePassword"]), true)
                .unwrap_err()
                .to_string();
        assert!(error.contains("unsupported field"));
    }

    #[test]
    fn summary_view_removes_script_bodies() {
        let body = json!({
            "id": "rt",
            "scripts": [{"id": "s1", "code": "export function hi() {}", "name": "S"}],
            "derivedMeta": {"x": 1}
        });
        let summary = apply_view(Some("summary"), body);
        assert!(summary["scripts"][0].get("code").is_none());
        assert_eq!(summary["scripts"][0]["codeChars"].as_u64(), Some(23));
        assert!(summary.get("derivedMeta").is_none());
    }

    #[test]
    fn nested_object_projection_works() {
        let body = Value::Object(serde_json::Map::from_iter([(
            "snapshot".to_string(),
            json!({"cpu": 1, "rss": 2, "nested": {"x": 1, "y": 2}}),
        )]));
        let projected =
            project_fields_flexible("core.runtime", &body, &json!(["snapshot.nested.x"]), true)
                .unwrap();
        assert_eq!(projected, json!({"snapshot": {"nested": {"x": 1}}}));
    }
}

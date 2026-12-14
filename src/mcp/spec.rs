//! Pre-resolved `OpenAPI` 3.1 specification and `linguist.d.ts` resource provider for MCP.

use std::collections::HashSet;

mod billing;
mod catalog;
mod mcp_gateway;
mod monitoring;
mod schemas;
mod stats;
mod system;
use schemas::build_schemas;
use std::sync::OnceLock;

use serde_json::{Map, Value, json};

use crate::mcp::auth::McpAccessPolicy;
use crate::mcp::operations::lookup;

/// Embedded `linguist.d.ts` v2 script authoring contract exposed as an MCP resource.
pub const LINGUIST_DTS: &str = include_str!("../../linguist.d.ts");

/// Cached pre-resolved `OpenAPI` 3.1 specification (`$ref`-free).
static RESOLVED_SPEC: OnceLock<Value> = OnceLock::new();

/// Cached lightweight `OpenAPI` summary JSON for `linguist://openapi/summary`.
static SUMMARY_JSON: OnceLock<String> = OnceLock::new();

/// Returns the pre-resolved, `$ref`-free `OpenAPI` 3.1 specification for Linguist's control-plane APIs.
#[must_use]
pub fn resolved_openapi_spec() -> &'static Value {
    RESOLVED_SPEC.get_or_init(|| {
        let mut raw = build_raw_spec();
        let components = raw.get("components").cloned().unwrap_or_else(|| json!({}));
        let mut visiting = HashSet::new();
        dereference_refs(&mut raw, &components, &mut visiting);
        raw
    })
}

/// Returns a policy-filtered `OpenAPI` view for legacy MCP search without changing the resource.
#[must_use]
pub fn openapi_spec_for_policy(policy: McpAccessPolicy) -> Value {
    let mut spec = resolved_openapi_spec().clone();
    let Some(paths) = spec.get_mut("paths").and_then(Value::as_object_mut) else {
        return spec;
    };
    paths.retain(|path, methods| {
        let Some(methods) = methods.as_object_mut() else {
            return false;
        };
        methods.retain(|method, _| {
            lookup(method, path).is_some_and(|operation| policy.allows_operation(&operation))
        });
        !methods.is_empty()
    });
    // The canonical spec has already been fully dereferenced, so these global schemas are
    // redundant for allowed paths and would otherwise advertise DTOs used only by write routes.
    if let Some(spec) = spec.as_object_mut() {
        spec.remove("components");
    }
    spec
}

/// Returns a compact JSON summary of all MCP-accessible API operations grouped by tag.
#[must_use]
pub fn openapi_summary_json() -> &'static str {
    SUMMARY_JSON.get_or_init(|| build_openapi_summary(resolved_openapi_spec()))
}

/// Returns a compact `OpenAPI` summary containing only operations allowed by the active policy.
#[must_use]
pub fn openapi_summary_json_for_policy(policy: McpAccessPolicy) -> String {
    build_openapi_summary(&openapi_spec_for_policy(policy))
}

/// Serializes path-level summaries from a previously policy-filtered `OpenAPI` view.
fn build_openapi_summary(spec: &Value) -> String {
    let mut ops = Vec::new();
    if let Some(paths) = spec.get("paths").and_then(Value::as_object) {
        for (path, methods) in paths {
            if let Some(method_map) = methods.as_object() {
                for (method, op) in method_map {
                    ops.push(json!({
                        "method": method.to_uppercase(),
                        "path": path,
                        "summary": op.get("summary").and_then(Value::as_str).unwrap_or(""),
                        "tags": op.get("tags").cloned().unwrap_or_else(|| json!([])),
                    }));
                }
            }
        }
    }
    serde_json::to_string_pretty(&json!({
        "info": spec.get("info").cloned().unwrap_or_else(|| json!({})),
        "operationCount": ops.len(),
        "operations": ops,
    }))
    .unwrap_or_else(|_| "{}".to_string())
}

/// Recursively resolves internal `#/components/...` `$ref` pointers in place.
fn dereference_refs(node: &mut Value, components: &Value, visiting: &mut HashSet<String>) {
    if let Some(obj) = node.as_object_mut()
        && let Some(ref_str) = obj.get("$ref").and_then(Value::as_str).map(str::to_string)
        && !visiting.contains(&ref_str)
        && let Some(target) = resolve_component_pointer(components, &ref_str)
    {
        let mut resolved = target.clone();
        visiting.insert(ref_str.clone());
        dereference_refs(&mut resolved, components, visiting);
        visiting.remove(&ref_str);

        // Preserve sibling override keys (e.g. description) if any.
        obj.remove("$ref");
        if let Some(resolved_obj) = resolved.as_object() {
            for (k, v) in resolved_obj {
                obj.entry(k.clone()).or_insert_with(|| v.clone());
            }
        } else {
            *node = resolved;
            return;
        }
    }

    match node {
        Value::Object(map) => {
            for val in map.values_mut() {
                dereference_refs(val, components, visiting);
            }
        }
        Value::Array(arr) => {
            for val in arr.iter_mut() {
                dereference_refs(val, components, visiting);
            }
        }
        _ => {}
    }
}

/// Looks up a `#/components/<section>/<name>` pointer inside `components`.
fn resolve_component_pointer<'a>(components: &'a Value, pointer: &str) -> Option<&'a Value> {
    let rest = pointer.strip_prefix("#/components/")?;
    let mut cur = components;
    for segment in rest.split('/') {
        cur = cur.get(segment)?;
    }
    Some(cur)
}

/// Constructs the raw `OpenAPI` 3.1.0 document before `$ref` dereferencing.
#[allow(clippy::too_many_lines)]
fn build_raw_spec() -> Value {
    let mut paths = Map::new();

    system::add_paths(&mut paths);
    catalog::add_paths(&mut paths);
    mcp_gateway::add_paths(&mut paths);
    stats::add_paths(&mut paths);
    monitoring::add_paths(&mut paths);
    billing::add_paths(&mut paths);
    json!({
        "openapi": "3.1.0",
        "info": {
            "title": "Linguist Control-Plane API",
            "version": env!("CARGO_PKG_VERSION"),
            "description": "Programmable Model & MCP gateway catalog, telemetry, health, and billing APIs exposed via Linguist Admin MCP."
        },
        "tags": [
            { "name": "system", "description": "Gateway health and readiness" },
            { "name": "catalog", "description": "Model providers, provider-models, projects, project-models, routes, and v2 scripts" },
            { "name": "mcp_gateway", "description": "MCP upstream servers, MCP downstream endpoints, tool sync, and key rotation" },
            { "name": "stats", "description": "Model & MCP overviews, leaderboards, daily stats, and request logs" },
            { "name": "monitoring", "description": "Core, Model, and MCP monitoring metrics" },
            { "name": "health", "description": "Model & MCP health settings, circuit breaker resume, and reliability buckets" },
            { "name": "billing", "description": "FX rates, bounded expense reports, and retry attempt billing" }
        ],
        "paths": paths,
        "components": {
            "schemas": build_schemas()
        }
    })
}

/// Builds an optional `OpenAPI` query parameter object.
fn param_query(name: &str, description: &str, schema_type: &str) -> Value {
    json!({
        "name": name,
        "in": "query",
        "required": false,
        "description": description,
        "schema": { "type": schema_type }
    })
}

/// Builds a required `OpenAPI` query parameter object.
fn param_query_required(name: &str, description: &str, schema_type: &str) -> Value {
    json!({
        "name": name,
        "in": "query",
        "required": true,
        "description": description,
        "schema": { "type": schema_type }
    })
}

/// Capitalizes the first ASCII character of `s`.
fn capitalize_ascii(s: &str) -> String {
    let mut chars = s.chars();
    match chars.next() {
        Some(first) => format!("{}{}", first.to_ascii_uppercase(), chars.as_str()),
        None => String::new(),
    }
}

#[cfg(test)]
mod tests;

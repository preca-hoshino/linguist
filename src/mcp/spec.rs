//! Pre-resolved `OpenAPI` 3.1 specification and `linguist.d.ts` resource provider for MCP.

use std::collections::HashSet;
use std::sync::OnceLock;

use serde_json::{Map, Value, json};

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

/// Returns a compact JSON summary of all MCP-accessible API operations grouped by tag.
#[must_use]
pub fn openapi_summary_json() -> &'static str {
    SUMMARY_JSON.get_or_init(|| {
        let spec = resolved_openapi_spec();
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
    })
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

    // 1. System
    paths.insert(
        "/healthz".to_string(),
        json!({
            "get": {
                "tags": ["system"],
                "operationId": "getHealthz",
                "summary": "Check service, PostgreSQL, and Redis readiness",
                "responses": {
                    "200": { "description": "Service is healthy or degraded (fail-open)" },
                    "503": { "description": "Database or required Redis is unavailable" }
                }
            }
        }),
    );

    // 2. Catalog global endpoints
    paths.insert(
        "/api/v1/catalog/status".to_string(),
        json!({
            "get": {
                "tags": ["catalog"],
                "operationId": "getCatalogStatus",
                "summary": "Get committed PostgreSQL revision and loaded ArcSwap revision",
                "responses": { "200": { "description": "Catalog sync status" } }
            }
        }),
    );
    paths.insert(
        "/api/v1/catalog/icons".to_string(),
        json!({
            "get": {
                "tags": ["catalog"],
                "operationId": "listCatalogIcons",
                "summary": "List embedded LobeHub SVG icon packs and slugs",
                "responses": { "200": { "description": "Available icon packs" } }
            }
        }),
    );
    paths.insert(
        "/api/v1/catalog/scripts/validate".to_string(),
        json!({
            "post": {
                "tags": ["catalog"],
                "operationId": "validateCatalogScripts",
                "summary": "Compile and validate a v2 TS/JS script chain without saving",
                "requestBody": {
                    "required": true,
                    "content": {
                        "application/json": {
                            "schema": { "$ref": "#/components/schemas/ValidateScriptsInput" },
                            "example": {
                                "scope": "project",
                                "scripts": [
                                    {
                                        "id": "scr_00000001",
                                        "slug": "default",
                                        "name": "Default",
                                        "enabled": true,
                                        "code": "export const tags = [\"demo\"];\nexport async function onIngress() { return { kind: \"continue\" }; }"
                                    }
                                ]
                            }
                        }
                    }
                },
                "responses": {
                    "200": { "description": "Compilation succeeded with extracted tags, meta, and hooks" },
                    "400": { "description": "Script compilation failed" }
                }
            }
        }),
    );

    // 3. Expanded catalog resource endpoints (5 concrete tables)
    let resources: [(&str, &str, &str, &str, bool, bool); 5] = [
        (
            "providers",
            "Providers",
            "ProviderWriteInput",
            "Upstream AI providers (OpenAI, DeepSeek, etc.)",
            false,
            false,
        ),
        (
            "provider-models",
            "ProviderModels",
            "ProviderModelWriteInput",
            "Upstream models belonging to a provider",
            true,
            false,
        ),
        (
            "projects",
            "Projects",
            "ProjectWriteInput",
            "Consumer projects with Bearer API keys",
            false,
            false,
        ),
        (
            "project-models",
            "ProjectModels",
            "ProjectModelWriteInput",
            "Client-facing call models belonging to a project",
            false,
            true,
        ),
        (
            "routes",
            "Routes",
            "RouteWriteInput",
            "Routing rules selecting upstream targets and fallbacks",
            false,
            false,
        ),
    ];

    for (slug, pascal, schema_name, desc, has_provider_scope, has_project_scope) in resources {
        let mut list_params = vec![
            param_query("q", "Search substring (max 200 chars)", "string"),
            param_query("page", "1-based page index (1..100000)", "integer"),
            param_query("pageSize", "Rows per page (1..100, default 25)", "integer"),
            param_query("enabled", "Filter by enabled boolean", "boolean"),
        ];
        if has_provider_scope {
            list_params.push(param_query(
                "providerId",
                "Filter by parent provider ID (prv_...)",
                "string",
            ));
        }
        if has_project_scope {
            list_params.push(param_query(
                "projectId",
                "Filter by parent project ID (prj_...)",
                "string",
            ));
        }

        paths.insert(
            format!("/api/v1/catalog/{slug}"),
            json!({
                "get": {
                    "tags": ["catalog"],
                    "operationId": format!("list{pascal}"),
                    "summary": format!("List {desc}"),
                    "parameters": list_params,
                    "responses": { "200": { "description": "Paginated catalog items" } }
                },
                "post": {
                    "tags": ["catalog"],
                    "operationId": format!("create{pascal}"),
                    "summary": format!("Create a new {slug} entry"),
                    "requestBody": {
                        "required": true,
                        "content": {
                            "application/json": {
                                "schema": { "$ref": format!("#/components/schemas/{schema_name}") }
                            }
                        }
                    },
                    "responses": {
                        "200": { "description": "Created entry revision and allocated short-hash ID" },
                        "400": { "description": "Validation or script compile error" }
                    }
                },
                "put": {
                    "tags": ["catalog"],
                    "operationId": format!("update{pascal}"),
                    "summary": format!("Update an existing {slug} entry (requires id)"),
                    "requestBody": {
                        "required": true,
                        "content": {
                            "application/json": {
                                "schema": { "$ref": format!("#/components/schemas/{schema_name}") }
                            }
                        }
                    },
                    "responses": {
                        "200": { "description": "Updated catalog revision" },
                        "409": { "description": "Optimistic concurrency revision_conflict" }
                    }
                },
                "delete": {
                    "tags": ["catalog"],
                    "operationId": format!("delete{pascal}"),
                    "summary": format!("Soft-delete a {slug} entry by id"),
                    "parameters": [
                        param_query_required("id", "Immutable short-hash ID", "string"),
                        param_query("expectedRevision", "Optional optimistic concurrency revision", "integer"),
                    ],
                    "responses": {
                        "200": { "description": "Deleted entry revision" },
                        "409": { "description": "has_children or revision_conflict" }
                    }
                }
            }),
        );

        paths.insert(
            format!("/api/v1/catalog/{slug}/detail"),
            json!({
                "get": {
                    "tags": ["catalog"],
                    "operationId": format!("get{pascal}Detail"),
                    "summary": format!("Get full editable detail for one {slug} entry"),
                    "parameters": [
                        param_query_required("id", "Immutable short-hash ID", "string"),
                    ],
                    "responses": {
                        "200": { "description": "Full item detail including scripts[]" },
                        "404": { "description": "Item not found" }
                    }
                }
            }),
        );

        paths.insert(
            format!("/api/v1/catalog/{slug}/reorder"),
            json!({
                "post": {
                    "tags": ["catalog"],
                    "operationId": format!("reorder{pascal}"),
                    "summary": format!("Reorder {slug} entries"),
                    "requestBody": {
                        "required": true,
                        "content": {
                            "application/json": {
                                "schema": { "$ref": "#/components/schemas/ReorderInput" }
                            }
                        }
                    },
                    "responses": { "200": { "description": "Updated catalog revision" } }
                }
            }),
        );

        paths.insert(
            format!("/api/v1/catalog/{slug}/batch"),
            json!({
                "post": {
                    "tags": ["catalog"],
                    "operationId": format!("batch{pascal}"),
                    "summary": format!("Batch enable, disable, or delete {slug} entries"),
                    "requestBody": {
                        "required": true,
                        "content": {
                            "application/json": {
                                "schema": { "$ref": "#/components/schemas/BatchInput" }
                            }
                        }
                    },
                    "responses": { "200": { "description": "Batch result with affectedCount" } }
                }
            }),
        );
    }

    // 4. Stats endpoints
    paths.insert(
        "/api/v1/stats/overview".to_string(),
        json!({
            "get": {
                "tags": ["stats"],
                "operationId": "getStatsOverview",
                "summary": "Get overview KPIs, active streak, and daily token heatmap",
                "parameters": [
                    param_query("projectId", "Optional project ID filter", "string"),
                    param_query("providerId", "Optional provider ID filter", "string"),
                    param_query("days", "Calendar days to include (default 365)", "integer"),
                ],
                "responses": { "200": { "description": "Overview statistics" } }
            }
        }),
    );
    paths.insert(
        "/api/v1/stats/leaderboard".to_string(),
        json!({
            "get": {
                "tags": ["stats"],
                "operationId": "getStatsLeaderboard",
                "summary": "Get model decode speed and TTFT leaderboard",
                "parameters": [
                    param_query("projectId", "Optional project ID filter", "string"),
                    param_query("providerId", "Optional provider ID filter", "string"),
                    param_query("days", "Time window in days (0 = all time)", "integer"),
                    param_query("sort", "Sort key: avg_decode_tps | p50_decode_tps | p90_decode_tps | avg_ttft_ms", "string"),
                ],
                "responses": { "200": { "description": "Leaderboard rows" } }
            }
        }),
    );
    paths.insert(
        "/api/v1/stats/daily-models".to_string(),
        json!({
            "get": {
                "tags": ["stats"],
                "operationId": "getStatsDailyModels",
                "summary": "Get daily per-model token usage series",
                "parameters": [
                    param_query("projectId", "Optional project ID filter", "string"),
                    param_query("providerId", "Optional provider ID filter", "string"),
                    param_query("days", "Number of days (e.g. 7, 14, 30, 90)", "integer"),
                ],
                "responses": { "200": { "description": "Daily model breakdown" } }
            }
        }),
    );
    paths.insert(
        "/api/v1/stats/recent-requests".to_string(),
        json!({
            "get": {
                "tags": ["stats"],
                "operationId": "getRecentRequests",
                "summary": "Get paginated request logs with latency, tokens, and billing status",
                "parameters": [
                    param_query("projectId", "Optional project ID filter", "string"),
                    param_query("providerId", "Optional provider ID filter", "string"),
                    param_query("modelId", "Optional model ID filter", "string"),
                    param_query("status", "Status filter: all | success | error", "string"),
                    param_query("startTime", "Inclusive RFC 3339 timestamp", "string"),
                    param_query("endTime", "Exclusive RFC 3339 timestamp", "string"),
                    param_query("page", "1-based page index (default 1)", "integer"),
                    param_query("pageSize", "Page size (1..100, default 20)", "integer"),
                ],
                "responses": { "200": { "description": "Paginated request logs" } }
            }
        }),
    );

    // 5. Monitoring endpoints
    let monitoring_params = json!([
        param_query(
            "range",
            "Time range: 1h | 6h | 24h | 7d | 30d | 90d",
            "string"
        ),
        param_query(
            "granularity",
            "Bucket granularity: auto | minute | hour | day",
            "string"
        ),
        param_query("projectId", "Optional project ID filter", "string"),
        param_query("providerId", "Optional provider ID filter", "string"),
        param_query("modelId", "Optional model ID filter", "string"),
        param_query(
            "streamMode",
            "Stream filter (performance): all | stream | non_stream",
            "string"
        ),
    ]);

    for (kind, summary) in [
        (
            "traffic",
            "Get traffic volume, token breakdown, and RPM/TPM monitoring",
        ),
        (
            "performance",
            "Get TTFT, decode TPS, and gateway overhead percentiles",
        ),
        (
            "routing",
            "Get route hit rates, fallback chains, and candidate distribution",
        ),
        (
            "errors",
            "Get error rates, HTTP status breakdown, and top error details",
        ),
        (
            "cost",
            "Get cost monitoring series, component totals, and rankings",
        ),
    ] {
        paths.insert(
            format!("/api/v1/stats/monitoring/{kind}"),
            json!({
                "get": {
                    "tags": ["monitoring"],
                    "operationId": format!("getMonitoring{}", capitalize_ascii(kind)),
                    "summary": summary,
                    "parameters": monitoring_params,
                    "responses": { "200": { "description": "Monitoring metrics payload" } }
                }
            }),
        );
    }

    paths.insert(
        "/api/v1/stats/monitoring/runtime".to_string(),
        json!({
            "get": {
                "tags": ["monitoring"],
                "operationId": "getMonitoringRuntime",
                "summary": "Get in-process runtime metrics (CPU, RSS, PG pool, Redis, WS, Boa)",
                "parameters": [
                    param_query("window", "Time window: 5m | 15m | 1h | 6h | 24h", "string"),
                ],
                "responses": { "200": { "description": "Runtime snapshot and samples" } }
            }
        }),
    );

    // 6. Billing endpoints
    paths.insert(
        "/api/v1/billing/fx".to_string(),
        json!({
            "get": {
                "tags": ["billing"],
                "operationId": "getBillingFx",
                "summary": "Get cached FX conversion rate from source currency to configured display currency",
                "parameters": [
                    param_query_required("currency", "3-letter uppercase ISO currency code (e.g. USD)", "string"),
                ],
                "responses": { "200": { "description": "Cached FX rate" } }
            }
        }),
    );
    paths.insert(
        "/api/v1/billing/report".to_string(),
        json!({
            "get": {
                "tags": ["billing"],
                "operationId": "getBillingReport",
                "summary": "Get bounded date-range billing report and paginated attempts",
                "parameters": [
                    param_query_required("from", "Inclusive start date (YYYY-MM-DD)", "string"),
                    param_query_required("to", "Inclusive end date (YYYY-MM-DD, span < 366 days)", "string"),
                    param_query("projectId", "Optional project ID filter", "string"),
                    param_query("providerId", "Optional provider ID filter", "string"),
                    param_query("modelId", "Optional model ID filter", "string"),
                    param_query("page", "1-based page index (1..100000)", "integer"),
                ],
                "responses": { "200": { "description": "Billing report" } }
            }
        }),
    );
    paths.insert(
        "/api/v1/billing/attempts".to_string(),
        json!({
            "get": {
                "tags": ["billing"],
                "operationId": "getBillingAttempts",
                "summary": "Get all upstream retry attempts and billing details for a requestUid",
                "parameters": [
                    param_query_required("requestUid", "UUID of any attempt in the request group", "string"),
                    param_query("page", "1-based page index", "integer"),
                ],
                "responses": { "200": { "description": "Retry chain attempts and totals" } }
            }
        }),
    );
    paths.insert(
        "/api/v1/stats/billing".to_string(),
        json!({
            "post": {
                "tags": ["billing"],
                "operationId": "queryBillingDashboard",
                "summary": "Query 365-day billing totals and per-request cost rows (read-only)",
                "requestBody": {
                    "required": true,
                    "content": {
                        "application/json": {
                            "schema": { "$ref": "#/components/schemas/DashboardQuery" },
                            "example": {
                                "displayCurrency": "CNY",
                                "requestUids": []
                            }
                        }
                    }
                },
                "responses": { "200": { "description": "Dashboard billing summary" } }
            }
        }),
    );
    paths.insert(
        "/api/v1/stats/billing/attempts".to_string(),
        json!({
            "get": {
                "tags": ["billing"],
                "operationId": "getStatsBillingAttempts",
                "summary": "Alias of GET /api/v1/billing/attempts",
                "parameters": [
                    param_query_required("requestUid", "UUID of any attempt in the request group", "string"),
                    param_query("page", "1-based page index", "integer"),
                ],
                "responses": { "200": { "description": "Retry chain attempts and totals" } }
            }
        }),
    );

    json!({
        "openapi": "3.1.0",
        "info": {
            "title": "Linguist Control-Plane API",
            "version": env!("CARGO_PKG_VERSION"),
            "description": "Programmable AI gateway catalog, telemetry, monitoring, and billing APIs exposed via Linguist API MCP."
        },
        "tags": [
            { "name": "system", "description": "Gateway health and readiness" },
            { "name": "catalog", "description": "Providers, provider-models, projects, project-models, routes, and v2 scripts" },
            { "name": "stats", "description": "Overview, leaderboard, daily models, and request logs" },
            { "name": "monitoring", "description": "Traffic, performance, routing, errors, cost, and runtime monitoring" },
            { "name": "billing", "description": "FX rates, bounded expense reports, and retry attempt billing" }
        ],
        "paths": paths,
        "components": {
            "schemas": build_schemas()
        }
    })
}

/// Builds reusable component schemas referenced by `build_raw_spec`.
#[allow(clippy::too_many_lines)]
fn build_schemas() -> Value {
    json!({
        "ScriptItem": {
            "type": "object",
            "required": ["id", "slug", "name", "enabled", "code"],
            "properties": {
                "id": { "type": "string", "description": "Short-hash or client script ID (e.g. scr_00000001)" },
                "slug": { "type": "string" },
                "name": { "type": "string" },
                "enabled": { "type": "boolean" },
                "code": { "type": "string", "description": "TypeScript/JavaScript v2 module exporting lifecycle hooks, tags, and meta" }
            }
        },
        "ValidateScriptsInput": {
            "type": "object",
            "required": ["scripts", "scope"],
            "properties": {
                "scope": { "type": "string", "enum": ["project", "callModel", "route", "model", "provider"] },
                "scripts": { "type": "array", "items": { "$ref": "#/components/schemas/ScriptItem" } }
            }
        },
        "ProviderWriteInput": {
            "type": "object",
            "required": ["slug", "name"],
            "properties": {
                "id": { "type": "string", "description": "Required on update (prv_...), omitted on create" },
                "slug": { "type": "string" },
                "name": { "type": "string" },
                "icon": { "type": "string" },
                "enabled": { "type": "boolean", "default": true },
                "apiKey": { "type": "string", "description": "Omit or leave empty on update to preserve existing sealed key" },
                "clearApiKey": { "type": "boolean", "default": false },
                "scripts": { "type": "array", "items": { "$ref": "#/components/schemas/ScriptItem" } },
                "expectedRevision": { "type": "integer" }
            }
        },
        "ProviderModelWriteInput": {
            "type": "object",
            "required": ["providerId", "slug", "name"],
            "properties": {
                "id": { "type": "string", "description": "Required on update (mdl_...), omitted on create" },
                "providerId": { "type": "string", "description": "Parent provider ID (prv_...)" },
                "slug": { "type": "string" },
                "name": { "type": "string" },
                "icon": { "type": "string" },
                "enabled": { "type": "boolean", "default": true },
                "scripts": { "type": "array", "items": { "$ref": "#/components/schemas/ScriptItem" } },
                "expectedRevision": { "type": "integer" }
            }
        },
        "ProjectWriteInput": {
            "type": "object",
            "required": ["slug", "name", "apiKey"],
            "properties": {
                "id": { "type": "string", "description": "Required on update (prj_...), omitted on create" },
                "slug": { "type": "string", "pattern": "^[A-Za-z0-9_-]+$" },
                "name": { "type": "string" },
                "icon": { "type": "string" },
                "enabled": { "type": "boolean", "default": true },
                "apiKey": { "type": "string" },
                "scripts": { "type": "array", "items": { "$ref": "#/components/schemas/ScriptItem" } },
                "expectedRevision": { "type": "integer" }
            }
        },
        "ProjectModelWriteInput": {
            "type": "object",
            "required": ["projectId", "slug", "name"],
            "properties": {
                "id": { "type": "string", "description": "Required on update (cml_...), omitted on create" },
                "projectId": { "type": "string", "description": "Parent project ID (prj_...)" },
                "slug": { "type": "string" },
                "name": { "type": "string" },
                "icon": { "type": "string" },
                "enabled": { "type": "boolean", "default": true },
                "scripts": { "type": "array", "items": { "$ref": "#/components/schemas/ScriptItem" } },
                "expectedRevision": { "type": "integer" }
            }
        },
        "RouteWriteInput": {
            "type": "object",
            "required": ["slug", "name"],
            "properties": {
                "id": { "type": "string", "description": "Required on update (rte_...), omitted on create" },
                "slug": { "type": "string" },
                "name": { "type": "string" },
                "icon": { "type": "string" },
                "enabled": { "type": "boolean", "default": true },
                "scripts": { "type": "array", "items": { "$ref": "#/components/schemas/ScriptItem" } },
                "expectedRevision": { "type": "integer" }
            }
        },
        "ReorderInput": {
            "type": "object",
            "required": ["orderedIds"],
            "properties": {
                "parentId": { "type": "string", "description": "Required for provider-models and project-models" },
                "orderedIds": { "type": "array", "items": { "type": "string" } },
                "expectedRevision": { "type": "integer" }
            }
        },
        "BatchInput": {
            "type": "object",
            "required": ["ids", "action"],
            "properties": {
                "ids": { "type": "array", "items": { "type": "string" } },
                "action": { "type": "string", "enum": ["enable", "disable", "delete"] },
                "expectedRevision": { "type": "integer" }
            }
        },
        "DashboardQuery": {
            "type": "object",
            "properties": {
                "projectId": { "type": "string" },
                "providerId": { "type": "string" },
                "displayCurrency": { "type": "string", "description": "3-letter uppercase ISO currency code" },
                "requestUids": { "type": "array", "maxItems": 50, "items": { "type": "string", "format": "uuid" } }
            }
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
mod tests {
    #![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

    use super::*;

    fn contains_ref(val: &Value) -> bool {
        match val {
            Value::Object(map) => {
                if map.contains_key("$ref") {
                    return true;
                }
                map.values().any(contains_ref)
            }
            Value::Array(arr) => arr.iter().any(contains_ref),
            _ => false,
        }
    }

    #[test]
    fn frozen_http_contract_fixture_matches_openapi_and_mcp_dispatcher() {
        let fixture: Value = serde_json::from_str(include_str!(
            "../../scripts/bench/contracts/http-openapi.json"
        ))
        .unwrap();
        assert_eq!(fixture["schemaVersion"], 1);
        assert_eq!(fixture["baselineCommit"], "9633a72");

        let paths = resolved_openapi_spec()["paths"].as_object().unwrap();
        for (path, methods) in fixture["operations"].as_object().unwrap() {
            let actual_methods = paths
                .get(path)
                .unwrap_or_else(|| panic!("OpenAPI contract path disappeared: {path}"));
            for (method, contract) in methods.as_object().unwrap() {
                let operation = actual_methods.get(method).unwrap_or_else(|| {
                    panic!("OpenAPI contract method disappeared: {method} {path}")
                });
                assert_eq!(operation["operationId"], contract["operationId"]);
                assert!(crate::mcp::dispatcher::is_supported_route(method, path));

                let parameters = operation["parameters"].as_array();
                for required in contract["requiredQuery"].as_array().unwrap() {
                    let name = required.as_str().unwrap();
                    assert!(
                        parameters.is_some_and(|params| {
                            params.iter().any(|parameter| {
                                parameter["in"] == "query"
                                    && parameter["name"] == name
                                    && parameter["required"] == true
                            })
                        }),
                        "missing required query parameter {name} for {method} {path}"
                    );
                }
            }
        }

        assert!(crate::mcp::dispatcher::is_supported_route(
            "GET", "/healthz"
        ));
        assert!(!crate::mcp::dispatcher::is_supported_route(
            "GET",
            "/api/v1/mcp/info"
        ));
    }

    #[test]
    fn resolved_spec_has_no_remaining_refs_and_covers_expected_paths() {
        let spec = resolved_openapi_spec();
        assert!(!contains_ref(spec), "resolved spec must not contain $ref");
        let paths = spec.get("paths").and_then(Value::as_object);
        assert!(paths.is_some());
        if let Some(paths) = paths {
            assert!(paths.contains_key("/healthz"));
            assert!(paths.contains_key("/api/v1/catalog/providers"));
            assert!(paths.contains_key("/api/v1/catalog/routes/batch"));
            assert!(paths.contains_key("/api/v1/stats/overview"));
            assert!(paths.contains_key("/api/v1/stats/monitoring/runtime"));
            assert!(paths.contains_key("/api/v1/billing/report"));
            assert!(!paths.contains_key("/api/v1/mcp/info"));
        }
    }
}

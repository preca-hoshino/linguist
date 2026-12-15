//! MCP Gateway catalog and health management API specification paths.

use super::{param_query, param_query_required};
use serde_json::{Map, Value, json};

/// Path query/body parameters shared by `/api/v1/mcp/servers` and `/api/v1/mcp/endpoints`.
fn mcp_list_params() -> Value {
    json!([
        param_query("q", "Search substring (id, slug, or name)", "string"),
        param_query("page", "1-based page index (default 1)", "integer"),
        param_query("pageSize", "Rows per page (1..100, default 20)", "integer"),
    ])
}

/// Adds MCP Gateway & Health Control-Plane paths to the shared `OpenAPI` specification.
#[allow(clippy::too_many_lines)]
pub(super) fn add_paths(paths: &mut Map<String, Value>) {
    paths.insert(
        "/api/v1/mcp/servers".to_string(),
        json!({
            "get": {
                "tags": ["mcp_gateway"],
                "operationId": "listMcpServers",
                "summary": "List configured upstream MCP servers with capability and script counts",
                "parameters": mcp_list_params(),
                "responses": { "200": { "description": "Paginated MCP servers" } }
            },
            "post": {
                "tags": ["mcp_gateway"],
                "operationId": "createMcpServer",
                "summary": "Create a new upstream MCP server (streamable_http, sse, or stdio)",
                "requestBody": {
                    "required": true,
                    "content": {
                        "application/json": {
                            "schema": { "$ref": "#/components/schemas/McpServerWriteInput" }
                        }
                    }
                },
                "responses": { "200": { "description": "Created MCP server ID and revision" } }
            },
            "put": {
                "tags": ["mcp_gateway"],
                "operationId": "updateMcpServer",
                "summary": "Update an upstream MCP server, credentials, health mode, or v2 scripts",
                "requestBody": {
                    "required": true,
                    "content": {
                        "application/json": {
                            "schema": { "$ref": "#/components/schemas/McpServerWriteInput" }
                        }
                    }
                },
                "responses": { "200": { "description": "Updated MCP server ID and revision" } }
            },
            "delete": {
                "tags": ["mcp_gateway"],
                "operationId": "deleteMcpServer",
                "summary": "Soft-delete a non-system upstream MCP server",
                "parameters": [param_query_required("id", "MCP server ID (msv_...)", "string")],
                "responses": { "200": { "description": "Soft-delete confirmation and revision" } }
            }
        }),
    );

    paths.insert(
        "/api/v1/mcp/servers/detail".to_string(),
        json!({
            "get": {
                "tags": ["mcp_gateway"],
                "operationId": "getMcpServerDetail",
                "summary": "Get full detail for one upstream MCP server, discovered tools, and scripts",
                "parameters": [param_query_required("id", "MCP server ID (msv_...)", "string")],
                "responses": { "200": { "description": "MCP server detail" } }
            }
        }),
    );

    paths.insert(
        "/api/v1/mcp/servers/{id}/test".to_string(),
        json!({
            "post": {
                "tags": ["mcp_gateway"],
                "operationId": "testMcpServer",
                "summary": "Probe an upstream MCP server via tools/list and sync cached capabilities",
                "parameters": [{
                    "name": "id",
                    "in": "path",
                    "required": true,
                    "description": "MCP server ID (msv_...)",
                    "schema": { "type": "string" }
                }],
                "responses": { "200": { "description": "Connectivity result and discovered tools" } }
            }
        }),
    );

    paths.insert(
        "/api/v1/mcp/endpoints".to_string(),
        json!({
            "get": {
                "tags": ["mcp_gateway"],
                "operationId": "listMcpEndpoints",
                "summary": "List downstream MCP HTTP endpoints with binding and script counts",
                "parameters": mcp_list_params(),
                "responses": { "200": { "description": "Paginated MCP endpoints" } }
            },
            "post": {
                "tags": ["mcp_gateway"],
                "operationId": "createMcpEndpoint",
                "summary": "Create a downstream MCP HTTP endpoint with forwarding bindings and scripts",
                "requestBody": {
                    "required": true,
                    "content": {
                        "application/json": {
                            "schema": { "$ref": "#/components/schemas/McpEndpointWriteInput" }
                        }
                    }
                },
                "responses": { "200": { "description": "Created endpoint ID, API key, and revision" } }
            },
            "put": {
                "tags": ["mcp_gateway"],
                "operationId": "updateMcpEndpoint",
                "summary": "Update a downstream MCP HTTP endpoint, bindings, or v2 scripts",
                "requestBody": {
                    "required": true,
                    "content": {
                        "application/json": {
                            "schema": { "$ref": "#/components/schemas/McpEndpointWriteInput" }
                        }
                    }
                },
                "responses": { "200": { "description": "Updated endpoint ID and revision" } }
            },
            "delete": {
                "tags": ["mcp_gateway"],
                "operationId": "deleteMcpEndpoint",
                "summary": "Soft-delete a downstream MCP endpoint",
                "parameters": [param_query_required("id", "MCP endpoint ID (mep_...)", "string")],
                "responses": { "200": { "description": "Soft-delete confirmation and revision" } }
            }
        }),
    );

    paths.insert(
        "/api/v1/mcp/endpoints/detail".to_string(),
        json!({
            "get": {
                "tags": ["mcp_gateway"],
                "operationId": "getMcpEndpointDetail",
                "summary": "Get full detail for one MCP endpoint including bindings and scripts",
                "parameters": [param_query_required("id", "MCP endpoint ID (mep_...)", "string")],
                "responses": { "200": { "description": "MCP endpoint detail" } }
            }
        }),
    );

    paths.insert(
        "/api/v1/mcp/endpoints/{id}/rotate-key".to_string(),
        json!({
            "post": {
                "tags": ["mcp_gateway"],
                "operationId": "rotateMcpEndpointKey",
                "summary": "Rotate an MCP endpoint API key with a 10-minute grace window",
                "parameters": [{
                    "name": "id",
                    "in": "path",
                    "required": true,
                    "description": "MCP endpoint ID (mep_...)",
                    "schema": { "type": "string" }
                }],
                "responses": { "200": { "description": "New endpoint API key and expiry" } }
            }
        }),
    );

    paths.insert(
        "/api/v1/mcp/routes".to_string(),
        json!({
            "get": {
                "tags": ["mcp_gateway"],
                "operationId": "listMcpRoutes",
                "summary": "List ordered script-driven MCP routing rules with compiled bindings and hooks",
                "parameters": mcp_list_params(),
                "responses": { "200": { "description": "Paginated MCP routes" } }
            },
            "post": {
                "tags": ["mcp_gateway"],
                "operationId": "createMcpRoute",
                "summary": "Create a script-driven MCP route rule (export const bindings / onMcpListTools / onMcpRoute)",
                "requestBody": {
                    "required": true,
                    "content": {
                        "application/json": {
                            "schema": { "$ref": "#/components/schemas/McpRouteWriteInput" }
                        }
                    }
                },
                "responses": { "200": { "description": "Created MCP route ID and revision" } }
            },
            "put": {
                "tags": ["mcp_gateway"],
                "operationId": "updateMcpRoute",
                "summary": "Update an MCP route rule and optionally recompile its script chain",
                "requestBody": {
                    "required": true,
                    "content": {
                        "application/json": {
                            "schema": { "$ref": "#/components/schemas/McpRouteWriteInput" }
                        }
                    }
                },
                "responses": { "200": { "description": "Updated MCP route ID and revision" } }
            },
            "delete": {
                "tags": ["mcp_gateway"],
                "operationId": "deleteMcpRoute",
                "summary": "Soft-delete an MCP route rule",
                "parameters": [param_query_required("id", "MCP route ID (mrt_...)", "string")],
                "responses": { "200": { "description": "Soft-delete confirmation and revision" } }
            }
        }),
    );

    paths.insert(
        "/api/v1/mcp/routes/detail".to_string(),
        json!({
            "get": {
                "tags": ["mcp_gateway"],
                "operationId": "getMcpRouteDetail",
                "summary": "Get full detail for one MCP route including compiled bindings and scripts",
                "parameters": [param_query_required("id", "MCP route ID (mrt_...)", "string")],
                "responses": { "200": { "description": "MCP route detail" } }
            }
        }),
    );

    paths.insert(
        "/api/v1/mcp/routes/reorder".to_string(),
        json!({
            "post": {
                "tags": ["mcp_gateway"],
                "operationId": "reorderMcpRoutes",
                "summary": "Reorder active MCP route evaluation positions",
                "requestBody": {
                    "required": true,
                    "content": {
                        "application/json": {
                            "schema": {
                                "type": "object",
                                "required": ["ids"],
                                "properties": {
                                    "ids": { "type": "array", "items": { "type": "string" } },
                                    "expectedRevision": { "type": "integer", "description": "Optional optimistic concurrency revision" }
                                }
                            }
                        }
                    }
                },
                "responses": { "200": { "description": "Reorder confirmation and revision" } }
            }
        }),
    );

    paths.insert(
        "/api/v1/health/settings".to_string(),
        json!({
            "get": {
                "tags": ["health"],
                "operationId": "getModelHealthSettings",
                "summary": "Get active Model health probe configuration and suspended provider count",
                "responses": { "200": { "description": "Model health settings" } }
            },
            "put": {
                "tags": ["health"],
                "operationId": "updateModelHealthSettings",
                "summary": "Update Model health probe interval, thresholds, and test prompt",
                "requestBody": {
                    "required": true,
                    "content": {
                        "application/json": {
                            "schema": { "$ref": "#/components/schemas/ModelHealthSettingsInput" }
                        }
                    }
                },
                "responses": { "200": { "description": "Updated Model health settings" } }
            }
        }),
    );

    paths.insert(
        "/api/v1/health/mcp/settings".to_string(),
        json!({
            "get": {
                "tags": ["health"],
                "operationId": "getMcpHealthSettings",
                "summary": "Get active MCP health probe configuration and suspended server count",
                "responses": { "200": { "description": "MCP health settings" } }
            },
            "put": {
                "tags": ["health"],
                "operationId": "updateMcpHealthSettings",
                "summary": "Update MCP health probe interval, thresholds, and probeMode",
                "requestBody": {
                    "required": true,
                    "content": {
                        "application/json": {
                            "schema": { "$ref": "#/components/schemas/McpHealthSettingsInput" }
                        }
                    }
                },
                "responses": { "200": { "description": "Updated MCP health settings" } }
            }
        }),
    );

    paths.insert(
        "/api/v1/health/providers/{id}/resume".to_string(),
        json!({
            "post": {
                "tags": ["health"],
                "operationId": "resumeProviderCircuit",
                "summary": "Manually clear circuit breaker suspension for a model provider",
                "parameters": [{
                    "name": "id",
                    "in": "path",
                    "required": true,
                    "description": "Provider ID (prv_...)",
                    "schema": { "type": "string" }
                }],
                "responses": { "200": { "description": "Resume result" } }
            }
        }),
    );

    paths.insert(
        "/api/v1/health/mcp-servers/{id}/resume".to_string(),
        json!({
            "post": {
                "tags": ["health"],
                "operationId": "resumeMcpServerCircuit",
                "summary": "Manually clear circuit breaker suspension for an upstream MCP server",
                "parameters": [{
                    "name": "id",
                    "in": "path",
                    "required": true,
                    "description": "MCP server ID (msv_...)",
                    "schema": { "type": "string" }
                }],
                "responses": { "200": { "description": "Resume result" } }
            }
        }),
    );
}

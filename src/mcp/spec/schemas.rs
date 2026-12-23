//! Reusable `OpenAPI` component schemas.

use serde_json::{Value, json};

/// Builds reusable component schemas referenced by `build_raw_spec`.
#[allow(clippy::too_many_lines)]
pub(super) fn build_schemas() -> Value {
    json!({
        "ScriptItem": {
            "type": "object",
            "required": ["id", "slug", "name", "enabled", "code"],
            "properties": {
                "id": { "type": "string", "description": "Use an empty string for a new script; preserve the existing scr_ ID when editing" },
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
                "scope": { "type": "string", "enum": ["project", "callModel", "route", "model", "provider", "mcpServer", "mcpEndpoint", "mcpTool"] },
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
                "healthCheckEnabled": { "type": "boolean", "description": "Enable scheduled chat-only probes (requires at least one enabled chat model). Provider-only onHealthCheck may return continue, suspend or resume." },
                "healthCheckModelId": { "type": ["string","null"], "description": "This provider's enabled chat model ID; send together with healthCheckEnabled" },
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
                "modelType": { "type": "string", "enum": ["chat", "rerank", "embedding", "decision", "image"], "default": "chat" },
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
                "allowedModelTypes": {
                    "type": "array",
                    "items": { "type": "string", "enum": ["chat", "rerank", "embedding", "decision", "image"] },
                    "description": "Optional allowed model types whitelist (empty = auto-follow enabled call models)"
                },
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
                "modelType": { "type": "string", "enum": ["chat", "rerank", "embedding", "decision", "image"], "default": "chat" },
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
                "modelType": { "type": ["string", "null"], "enum": ["chat", "rerank", "embedding", "decision", "image", null], "description": "Optional model type scope (null = global)" },
                "routeConfig": { "type": ["object", "null"], "description": "Optional declarative zero-VM route config" },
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
        },
        "McpBindingWriteInput": {
            "type": "object",
            "required": ["mcpServerId"],
            "properties": {
                "mcpServerId": { "type": "string", "description": "Primary upstream MCP server ID (msv_...)" },
                "fallbackServerId": { "type": ["string", "null"] },
                "enabled": { "type": "boolean", "default": true },
                "namespacePrefix": { "type": "string", "default": "" },
                "allowTools": { "type": ["array", "null"], "items": { "type": "string" } },
                "denyTools": { "type": "array", "items": { "type": "string" } },
                "readOnlyOnly": { "type": "boolean", "default": false }
            }
        },
        "McpServerWriteInput": {
            "type": "object",
            "required": ["slug", "name", "transportType"],
            "properties": {
                "id": { "type": "string", "description": "Required on update (msv_...), omitted on create" },
                "slug": { "type": "string" },
                "name": { "type": "string" },
                "icon": { "type": "string" },
                "enabled": { "type": "boolean", "default": true },
                "transportType": { "type": "string", "enum": ["streamable_http", "sse", "stdio"] },
                "transportConfig": { "type": "object" },
                "credentials": { "type": ["object", "null"], "description": "Omit on edit to preserve existing sealed credentials" },
                "clearCredentials": { "type": "boolean", "default": false },
                "healthEnabled": { "type": "boolean", "default": false },
                "healthMode": { "type": "string", "enum": ["ping", "list_tools", "call_tool"] },
                "healthToolName": { "type": ["string", "null"] },
                "healthToolArgs": { "type": ["object", "null"] },
                "scripts": { "type": "array", "items": { "$ref": "#/components/schemas/ScriptItem" } }
            }
        },
        "McpEndpointWriteInput": {
            "type": "object",
            "required": ["slug", "name"],
            "properties": {
                "id": { "type": "string", "description": "Required on update (mep_...), omitted on create" },
                "slug": { "type": "string" },
                "name": { "type": "string" },
                "icon": { "type": "string" },
                "enabled": { "type": "boolean", "default": true },
                "apiKey": { "type": "string", "description": "Optional on create/update; omit on update to keep existing key" },
                "allowQueryToken": { "type": "boolean", "default": false },
                "scripts": { "type": "array", "items": { "$ref": "#/components/schemas/ScriptItem" } }
            }
        },
        "McpRouteWriteInput": {
            "type": "object",
            "required": ["slug", "name"],
            "properties": {
                "id": { "type": "string", "description": "Required on update (mrt_...), omitted on create" },
                "slug": { "type": "string" },
                "name": { "type": "string" },
                "icon": { "type": "string" },
                "enabled": { "type": "boolean", "default": true },
                "scripts": { "type": "array", "items": { "$ref": "#/components/schemas/ScriptItem" } }
            }
        },
        "ModelHealthSettingsInput": {
            "type": "object",
            "required": ["enabled", "intervalSecs", "degradedMs", "timeoutMs", "prompt", "expected"],
            "properties": {
                "enabled": { "type": "boolean" },
                "intervalSecs": { "type": "integer", "minimum": 60, "maximum": 3600 },
                "degradedMs": { "type": "integer" },
                "timeoutMs": { "type": "integer" },
                "prompt": { "type": "string" },
                "expected": { "type": "string" }
            }
        },
        "McpHealthSettingsInput": {
            "type": "object",
            "required": ["enabled", "intervalSecs", "degradedMs", "timeoutMs", "probeMode"],
            "properties": {
                "enabled": { "type": "boolean" },
                "intervalSecs": { "type": "integer", "minimum": 60, "maximum": 3600 },
                "degradedMs": { "type": "integer" },
                "timeoutMs": { "type": "integer" },
                "probeMode": { "type": "string", "enum": ["server", "ping", "list_tools"] }
            }
        }
    })
}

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
                "healthCheckEnabled": { "type": "boolean", "description": "Enable scheduled probes. Provider-only onHealthCheck may return continue, suspend or resume." },
                "healthCheckModelId": { "type": ["string","null"], "description": "This provider's model; send together with healthCheckEnabled" },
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

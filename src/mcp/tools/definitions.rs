//! MCP tool list schemas and concise usage descriptions.

use crate::mcp::auth::McpAccessPolicy;
use serde_json::{Value, json};

/// Returns the `tools/list` payload for Linguist's Code Mode MCP server.
#[must_use]
pub fn list_tools_value(policy: McpAccessPolicy) -> Value {
    let code_note = if policy.allow_code_mode {
        "or use {code} for long-tail queries through linguist.request."
    } else {
        "(Code Mode sandbox is disabled by policy; use {op} / {q} only)."
    };
    let execute_desc = if policy.read_only {
        format!(
            "Execute one typed read with {{op, args?, view?, fields?}} {code_note} Common operations: system.health(), core.runtime(), logs.recent(), mcp.logs.recent(), mcp.overview(), billing.attempts(), catalog.resolve(). This MCP token is READ-ONLY; typed operation results use {{ok,data}} or {{ok:false,error}}."
        )
    } else {
        format!(
            "Execute one typed operation with {{op, args?, view?, fields?}} {code_note} Common operations: system.health(), core.runtime(), logs.recent(), mcp.logs.recent(), mcp.overview(), mcp.server.test(), billing.attempts(), catalog.resolve(). Model & MCP catalog CRUD are available by operation ID via search; operation results use {{ok,data}} or {{ok:false,error}}."
        )
    };

    json!({
        "tools": [
            {
                "name": "search",
                "description": "Search typed operations with {q, detail?, limit?}; use {code} when Code Mode is enabled to inspect the OpenAPI spec. Query results respect Admin MCP permission scopes.",
                "inputSchema": {
                    "type": "object",
                    "properties": {
                        "q": { "type": "string", "description": "Natural-language terms or exact typed operation ID" },
                        "detail": { "type": "boolean", "default": false },
                        "limit": { "type": "integer", "minimum": 1, "maximum": 5, "default": 3 },
                        "code": {
                            "type": "string",
                            "description": "JavaScript/TypeScript arrow function to query `spec` (e.g. `async () => { ... }`)."
                        }
                    },
                    "anyOf": [
                        { "required": ["q"], "not": { "required": ["code"] } },
                        { "required": ["code"], "not": { "anyOf": [{ "required": ["q"] }, { "required": ["detail"] }, { "required": ["limit"] }] } }
                    ],
                    "additionalProperties": false
                },
                "annotations": {
                    "title": "Search Linguist OpenAPI Spec",
                    "readOnlyHint": true,
                    "destructiveHint": false,
                    "idempotentHint": true,
                    "openWorldHint": false
                }
            },
            {
                "name": "execute",
                "description": execute_desc,
                "inputSchema": {
                    "type": "object",
                    "properties": {
                        "op": { "type": "string", "description": "Operation ID from search, e.g. system.health, mcp.logs.recent, or listMcpServers" },
                        "args": { "type": "object", "description": "Operation-specific arguments; unknown fields are rejected", "additionalProperties": true },
                        "view": { "type": "string", "enum": ["summary"] },
                        "fields": { "type": "array", "items": { "type": "string" }, "description": "Optional allowlisted top-level result fields" },
                        "code": {
                            "type": "string",
                            "description": "JavaScript/TypeScript async arrow function using `linguist.request(...)` (e.g. `async () => { ... }`)."
                        }
                    },
                    "anyOf": [
                        { "required": ["op"], "not": { "required": ["code"] } },
                        { "required": ["code"], "not": { "anyOf": [{ "required": ["op"] }, { "required": ["args"] }, { "required": ["view"] }, { "required": ["fields"] }] } }
                    ],
                    "additionalProperties": false
                },
                "annotations": {
                    "title": "Execute Linguist API Code",
                    "readOnlyHint": policy.read_only,
                    "destructiveHint": !policy.read_only && policy.allow_destructive,
                    "idempotentHint": false,
                    "openWorldHint": false
                }
            }
        ]
    })
}

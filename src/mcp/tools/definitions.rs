//! MCP tool list schemas and concise usage descriptions.

use serde_json::{Value, json};

/// Returns the `tools/list` payload for Linguist's Code Mode MCP server.
#[must_use]
pub fn list_tools_value(read_only: bool) -> Value {
    let execute_desc = if read_only {
        "Execute one typed read with {op, args?, view?, fields?}, or use {code} for long-tail queries through linguist.request. Common operations: system.health(); logs.recent(startTime?, endTime?, status?, page=1, limit=5, max 20); billing.attempts(requestUid, page?, limit=5, max 20); catalog.resolve(id | kind+slug, owner?, limit=5, max 5). This MCP token is READ-ONLY; typed operation results use {ok,data} or {ok:false,error}."
    } else {
        "Execute one typed read with {op, args?, view?, fields?}, or use {code} for long-tail queries through linguist.request. Common operations: system.health(); logs.recent(startTime?, endTime?, status?, page=1, limit=5, max 20); billing.attempts(requestUid, page?, limit=5, max 20); catalog.resolve(id | kind+slug, owner?, limit=5, max 5). Code Mode supports reads and writes on the exposed API; typed operation results use {ok,data} or {ok:false,error}."
    };

    json!({
        "tools": [
            {
                "name": "search",
                "description": "Search typed operations with {q, detail?, limit?}; use {code} for long-tail discovery in the resolved OpenAPI spec. Query results respect the current token policy.",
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
                        "op": { "type": "string", "description": "Typed read operation ID, e.g. system.health, logs.recent, billing.attempts" },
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
                    "readOnlyHint": read_only,
                    "destructiveHint": !read_only,
                    "idempotentHint": false,
                    "openWorldHint": false
                }
            }
        ]
    })
}

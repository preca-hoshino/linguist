//! MCP tool list schemas and concise usage descriptions.

use crate::mcp::auth::McpAccessPolicy;
use serde_json::{Value, json};

/// Returns the `tools/list` payload for Linguist's Code Mode MCP server.
#[must_use]
pub fn list_tools_value(policy: McpAccessPolicy) -> Value {
    let code_note = if policy.allow_code_mode {
        "or use {code} with codemode.search/describe/spec/run and linguist.request/op."
    } else {
        "(Code Mode sandbox is disabled by policy; use {op} and {q} only)."
    };
    let execute_desc = if policy.read_only {
        format!(
            "Execute one typed read with {{op, args?, view?, fields?}} {code_note} Pass query, body, or typed arguments either flat in args or under args.query/args.body; fields accepts dotted paths such as items.id; view:'summary' omits script source and long series. Common operations: system.health(), core.runtime(), logs.recent(), logs.investigate(), mcp.logs.recent(), mcp.overview(), billing.attempts(), billing.compare(), catalog.resolve(), read.batch(). This MCP token is READ-ONLY; results use {{ok,data,meta?}} or {{ok:false,error}}."
        )
    } else {
        format!(
            "Execute one typed operation with {{op, args?, view?, fields?}} {code_note} Pass query, body, or typed arguments either flat in args or under args.query/args.body; fields accepts dotted paths such as items.id; view:'summary' omits script source and long series. Common operations: system.health(), core.runtime(), logs.recent(), logs.investigate(), mcp.logs.recent(), mcp.overview(), mcp.server.test(), billing.attempts(), billing.compare(), catalog.resolve(), read.batch(). Model and MCP catalog CRUD are available by operation ID; results use {{ok,data,meta?}} or {{ok:false,error}}."
        )
    };
    let search_desc = "Search operations or query the OpenAPI spec. {q, detail?, limit?} performs ranked discovery across typed operations and catalog routes (limit 1-10, default 5; detail:true returns compact schemas, signatures, and examples). {code} runs an async arrow function in the discovery sandbox with codemode.spec(), codemode.search(query, options), codemode.describe(op), codemode.run(recipe, args), and the legacy global spec object. Types: declare const codemode: { spec(): Promise<OpenApiSpec>; search(query: string, options?: {detail?: boolean; limit?: number}): Promise<SearchResult>; describe(op: string): Promise<OperationDoc | null>; run(recipe: string, args?: object): Promise<unknown> }; Example: async () => { const hits = await codemode.search('provider models', {detail:true}); return hits.operations.map(o => o.op); }. Query results respect Admin MCP permission scopes.";
    let execute_code_note = if policy.allow_code_mode {
        " Code Mode {code}: declare const codemode: { spec(): Promise<OpenApiSpec>; search(query: string, options?: {detail?: boolean; limit?: number}): Promise<SearchResult>; describe(op: string): Promise<OperationDoc | null>; run(recipe: string, args?: object): Promise<unknown>; request(options: RequestOptions): Promise<unknown> }; declare const linguist: { request(options: {method:'GET'|'POST'|'PUT'|'DELETE'; path:string; query?:object; body?:unknown; throwOnError?:boolean}): Promise<unknown>; op(op: string, args?: object, options?: {view?: 'summary'; fields?: string[]; throwOnError?: boolean}): Promise<unknown>; spec(): Promise<OpenApiSpec> }; Example: async () => { const detail = await linguist.request({method:'GET', path:'/api/v1/catalog/providers/detail', query:{id:'prv_...'}}); return detail; }. A write recipe: const cur = await linguist.request({method:'GET', path:'/api/v1/catalog/routes/detail', query:{id:'rte_...'}}); await linguist.request({method:'PUT', path:'/api/v1/catalog/routes', body:{...cur.item, expectedRevision: cur.revision}});"
    } else {
        ""
    };
    let execute_desc = format!("{execute_desc}{execute_code_note}");

    json!({
        "tools": [
            {
                "name": "search",
                "description": search_desc,
                "inputSchema": {
                    "type": "object",
                    "properties": {
                        "q": { "type": "string", "description": "Natural-language terms or exact typed operation ID" },
                        "detail": { "type": "boolean", "default": false },
                        "limit": { "type": "integer", "minimum": 1, "maximum": 10, "default": 5 },
                        "code": {
                            "type": "string",
                            "description": "JavaScript/TypeScript arrow function to query the sandbox spec via codemode.spec() or legacy global spec."
                        }
                    },
                    "anyOf": [
                        { "required": ["q"], "not": { "required": ["code"] } },
                        { "required": ["code"], "not": { "anyOf": [{ "required": ["q"] }, { "required": ["detail"] }, { "required": ["limit"] }] } }
                    ],
                    "additionalProperties": false
                },
                "annotations": {
                    "title": "Search Linguist Operations and OpenAPI Spec",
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
                        "op": { "type": "string", "description": "Operation ID from search, e.g. system.health, logs.recent, logs.investigate, or listMcpServers" },
                        "args": { "type": "object", "description": "Operation-specific arguments; unknown fields are rejected", "additionalProperties": true },
                        "view": { "type": "string", "enum": ["summary"] },
                        "fields": { "type": "array", "items": { "type": "string" }, "description": "Optional field names or dotted paths (e.g. items.id) to project" },
                        "code": {
                            "type": "string",
                            "description": "JavaScript/TypeScript async arrow function using codemode.* and linguist.request/op (e.g. `async () => { ... }`)."
                        }
                    },
                    "anyOf": [
                        { "required": ["op"], "not": { "required": ["code"] } },
                        { "required": ["code"], "not": { "anyOf": [{ "required": ["op"] }, { "required": ["args"] }, { "required": ["view"] }, { "required": ["fields"] }] } }
                    ],
                    "additionalProperties": false
                },
                "annotations": {
                    "title": "Execute Linguist API Operation or Code",
                    "readOnlyHint": policy.read_only,
                    "destructiveHint": !policy.read_only && policy.allow_destructive,
                    "idempotentHint": false,
                    "openWorldHint": false
                }
            }
        ]
    })
}

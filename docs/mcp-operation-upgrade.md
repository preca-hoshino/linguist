# MCP operation contract update

This release keeps the configured MCP endpoint, Streamable HTTP transport, JSON-RPC protocol negotiation, temporary-token authentication, resource URIs, and the `search` / `execute` tool names. It adds direct typed reads and query-based discovery; existing Code Mode remains available for long-tail OpenAPI work.

## New tool inputs

- `search({ q, detail?, limit? })` discovers the typed operation IDs available under the caller's MCP policy. `limit` is 1–5 (default 3). `search({ code })` remains available for OpenAPI-spec queries.
- `execute({ op, args?, view?, fields? })` executes a typed, allowlisted read without entering Boa. The initial operations are `system.health`, `logs.recent`, `billing.attempts`, and `catalog.resolve`. Operation arguments are validated strictly; unknown fields and unsupported views are rejected. `execute({ code })` remains available for Code Mode.
- The `op` and `code` forms are mutually exclusive. A valid MCP token grants read and write access to the exposed API through Code Mode. Use `search({ code })` to inspect the OpenAPI spec and `execute({ code })` with `linguist.request(...)` for writes. The old `[mcp].read_only` setting is ignored. Existing typed reads still work; catalog routes can also be called directly by operation ID. Token authentication and configured secret redaction still apply.

## Catalog calls and receipts

- Find operations with `search({q:"update provider-models"})`. Use the exact returned ID with `detail:true` to get the request schema. Call `execute({op:"updateProviderModels",args:{body:{...}}})` or pass `args.query` for routes taking query parameters.
- Use an empty `scripts[].id` for a new script and retain the server-assigned ID when editing. Catalog errors in direct calls include `error.status` and `error.body`.
- A failed Code Mode invocation can include `receipts.items` in request order. `committed` means the write returned success; `unknown` means the result could not be confirmed. Sequential requests are not one transaction: read back unknown writes before retrying. Receipts are bounded and report omitted items. Use `expectedRevision` to guard against overwriting concurrent edits. The existing `batch*` routes atomically enable, disable, or delete, not batch upsert.

## Result shape change

Both typed and Code Mode tool calls now return a compact JSON envelope in text `content` and matching MCP `structuredContent`:

```json
{"ok":true,"data":{}}
```

Failures use a stable error envelope, for example:

```json
{"ok":false,"error":{"code":"operation_timeout","message":"Operation exceeded the configured wall-clock limit","retryable":true}}
```

Clients that previously parsed Code Mode's bare success value, or expected an unstructured error string, must parse `ok` / `data` / `error`. Oversized results return a valid `result_too_large` envelope rather than partial JSON. The response budget includes the duplicated text and structured representations.

Common typed reads may be called directly; `initialize.instructions` no longer asks clients to search first. Use search when the operation ID or its signature is unknown. No database schema change or additional endpoint is introduced by this contract.

The frozen pre-change wire description remains in [`scripts/bench/mcp/legacy-contract.json`](../scripts/bench/mcp/legacy-contract.json); the current protocol E2E suite checks that the legacy transport, resources, tool names, and Code Mode inputs remain present alongside the new schema.

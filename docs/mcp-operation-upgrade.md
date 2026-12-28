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

## Discovery, arguments, and Code Mode helpers

- `search({q, detail?, limit?})` now uses deterministic weighted token ranking across typed operations and catalog routes. `limit` is 1-10 (default 5); `detail:true` returns compact schemas, signatures, and examples for every hit; empty results return nearest operation IDs instead of fixed domain words; responses include `total`, `hasMore`, and `truncated`.
- `execute({op, args?, view?, fields?})` accepts catalog route query and body fields either flat in `args` or wrapped as `{query?, body?}`. Typed operations also accept a single `{query:{...}}` wrapper. `op` resolves case-insensitively across separators and common singular/plural forms; unknown IDs return nearest suggestions, expected argument summaries, and examples.
- `fields` supports dotted paths such as `items.id` or `items.slug`; typed operations keep per-operation allowlists. `view:"summary"` omits script source bodies, derived metadata, and long series arrays.
- Code Mode `search({code})` and `execute({code})` both expose `codemode.spec()`, `codemode.search(query, options)`, `codemode.describe(op)`, and `codemode.run(recipe, args)`. `execute` additionally exposes `linguist.request(options)`, `linguist.op(op, args, options)`, and `codemode.request(options)`. `codemode.spec()` resolves `$ref`s and filters routes by the active policy; the legacy global `spec` object remains available in search snippets.
- Helper failures return the real sanitized JavaScript or HTTP cause with `requestId`, an actionable `hint`, and `retryable` classification. Failed snippets include captured `console` output and bounded `receipts` with `committed`/`unknown` outcomes. Wall-clock timeouts, CPU limits, memory limits, API call limits, syntax errors, and helper argument errors have distinct public codes.
- `linguist.request(..., {throwOnError:false})` returns `{ok:true,status,data}` on success and `{ok:false,status,error}` on failure; default behavior returns the parsed body and throws an Error carrying the HTTP status and body on failure.

## Result size and observability

- Results are trimmed structurally instead of being discarded: strings, arrays, and objects are shortened largest-first while staying valid JSON of the same shape, with `--- TRUNCATED ---` markers. Oversized success envelopes remain `ok:true` and carry `meta:{truncated,originalChars,hint}`; `tool_result` keeps text and structured content within one encoded budget.
- Task-focused typed reads are available under the same permissions: `logs.investigate`, `billing.compare`, and `read.batch` (1-4 independent read/validate operations, bounded concurrency 2). Built-in read-only recipes for `codemode.run` are `health`, `recent-errors`, `provider-models`, and `billing-attempts`.
- `GET /api/v1/mcp/metrics` (and `mcp.metrics` WebSocket RPC) returns process-local call counts, error-code breakdowns, empty-search/truncation counters, average duration/result size, top operations, and the last 24 hourly buckets. The built-in MCP settings page displays these metrics.

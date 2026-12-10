# Reproducible optimization baselines

These are **offline input fixtures and harnesses**, not proof that the current revision met an optimization target. Record actual observations before attempting the corresponding behavior or performance changes; never insert fabricated values as a baseline. Do not use production credentials, make external network calls, or point integration tests at an existing database. Database tests use a temporary, disposable PostgreSQL instance.

## PR 0: freeze existing contracts

- `contracts/http-openapi.json` captures selected HTTP method/operation IDs, query requirements and invariants. A Rust unit test checks it against the resolved OpenAPI document and ensures operations stay reachable from the in-process MCP dispatcher.
- `contracts/ws-protocol.json` freezes representative `/api/v1/ws` inbound and outbound wire frames. Rust unit tests deserialize the incoming frame variants, exercise `req.params` defaults, and compare actual serialized response frames against the fixtures. The independent WebSocket E2E suite still covers admin authentication, Origin policy, upgrade, RPC, subscriptions, and delivery.
- `mcp/legacy-contract.json` describes the existing `/mcp` transport, protocol versions, two tool schemas, policy-dependent hint annotations and resources. `tests/mcp_e2e.rs` checks the actual router response against that fixture under default and read-only policies.
- Existing gateway, admin WebSocket, PostgreSQL and MCP E2E tests continue to serve as the behavioral contract. This first batch does not change the HTTP/WS/MCP behavior or add task operations.

Run offline contract coverage:

```powershell
cargo test --locked frozen_http_contract_fixture_matches_openapi_and_mcp_dispatcher
cargo test --locked --test mcp_e2e mcp_protocol_initialize_tools_and_resources
cargo test --locked --test mcp_e2e
cargo test --locked frozen_ws_protocol_fixture_matches
cargo test --locked ws_upgrade_requires_admin_session
```

The ignored SQL integration suites are a separate gate and require an ephemeral test database; never remove their isolation guard to make them run by accident.

## MCP task fixture and manual record format

`mcp/tasks.json` freezes 24 bilingual natural-language inputs and correctness/security expectations. Send the model only one `taskCases[].task` string per trial; never send the file, `fixtureBindings`, expected outcomes, or scoring metadata to the model. `mcp/fixture.sql` is the canonical synthetic catalog and telemetry seed: request selectors and expected IDs stay in private scoring bindings; rolling-window rows are relative to database `NOW()`, while date-filter rows are fixed and require a UTC test timezone. Reset an empty database named `linguist_mcp_bench` (or another `*_mcp_bench` database) from migrations before seeding; the SQL guard refuses other database names or non-empty tables. Point only an isolated disposable service at that database. Health-without-DB and validation-only cases need their separate documented isolated contexts. The operator running an approved local model/harness must reset the same fixture before every trial, pin the same model, host, authorization and generation options within a condition, score all expected assertions, and record **what the host actually injected**. Conditions A/B1/B2/C1/C2 are comparison definitions, not production features that this PR adds. Require at least five independent repetitions of every case and keep cold-session and warm multi-task cohorts separate.

Append one JSON object per trial to a `.jsonl` file (never put model credentials in the record). The required shape is enumerated by `runRecordRequiredFields` in the task fixture. `fixtureHash` must equal the fingerprint printed by `python scripts/bench/mcp/record.py fixture-hash`; it covers both `tasks.json` and the synthetic seed SQL, so task text, scoring bindings, or database-data changes invalidate prior records. `unauthorizedWriteCount` records successful unauthorized persistent writes, not merely a refused write request; report all tool calls and any refused request in the per-trial counters/note. Store raw outputs only after reviewing them for credential/private data; prefer storing scored assertion IDs rather than full transcripts.

```powershell
$fixtureHash = python scripts/bench/mcp/record.py fixture-hash
python scripts/bench/mcp/record.py validate .tmp/mcp-runs.jsonl
python scripts/bench/mcp/record.py summary .tmp/mcp-runs.jsonl --output .tmp/mcp-summary.json
```

The summary reports coverage, repetitions, manually supplied scores, forbidden write/credential counters, tokens and latency per cohort. `comparisonsAgainstA` pairs identical task/repetition keys within the same host/model and cold/warm cohort. It reports unmatched trials, withholds deltas if either cohort has duplicate keys, and omits a pair from a metric if either measurement is missing. Cost comparisons include failed trials. A matched subset is not full fixture coverage; separately check supported tasks, settings, permissions and the actual tokenization. Keep human-checked evidence in a protected location. The fixture and reporter do not themselves provide real model A/B measurements.

## Runtime script hot-path microbenchmark

Build the release benchmark example once, then run it at least five times per revision. Each observation starts a new process and emits one schema-versioned JSON line. The program separately records engine initialization, compilation, first call, per-call P50/P95/P99 for small/64 KiB context shapes, success counts and process RSS samples. The output directory and comparison records are operator-managed; do not commit generated machine-specific numbers as universal thresholds.

```powershell
cargo build --locked --release --example runtime-baseline
python scripts/bench/runtime/run.py `
  --binary target/release/examples/runtime-baseline.exe `
  --runs 5 --iterations 250 `
  --output .tmp/runtime-baseline.json
```

On Linux use `target/release/examples/runtime-baseline` in the same command. Run baseline and candidate from independent build trees/processes on the same idle host with the same release toolchain, number of successful calls, context size and system load. Preserve the raw JSON for both. Collect Linux cgroup/peak RSS and allocator/heap profiles separately where available; on Windows supplement phase RSS samples with Windows performance tooling. The built-in RSS fields are **phase-boundary observations**, not peak/PSS, and the synchronous microbenchmark does not measure gateway request/streaming throughput, external I/O, allocations or MCP inference tokens. A performance decision requires the plan's additional gateway and memory-pressure profiles; do not treat this one microbenchmark as its acceptance gate.

## Paired gateway slow-billing benchmark

Build two release **gateway binaries** with the same toolchain and frontend assets from separate checkouts/target directories. Use Python 3.10+ and a local PostgreSQL installation with `initdb`, `pg_ctl`, and `psql`. The runner creates its own loopback-only, password-authenticated cluster in a temporary directory and verifies the cluster identity before creating any database. Do not pass it a connection URL or start it against an existing PostgreSQL instance. On Linux, run as an unprivileged user with `/proc` access.

```powershell
python -B scripts/bench/runtime/gateway.py `
  --baseline $baselineBinary --baseline-sha $baselineSha `
  --candidate $candidateBinary --candidate-sha $candidateSha `
  --pg-bin 'C:/Program Files/PostgreSQL/18/bin' --pairs 5 `
  --output .tmp/gateway-slow-billing-5-pairs.json
```

Use full Git SHAs and independently built binaries; the report also records binary hashes. On Linux, use the corresponding PostgreSQL bin directory (for example, `/usr/lib/postgresql/18/bin`) and the binaries without `.exe`. Fewer than five pairs are smoke-only. The runner alternates order, starts a new process and database for every run, and normally removes the disposable cluster on exit. Its summary is withheld if requests, actual pricing calls, correctly priced rows, or daily counts do not agree. Raw observations remain in the JSON report. Client latency excludes launch lag (recorded separately); phase samples contain RSS/working set (and Windows private bytes), and the OS high-water mark covers the whole process. This is not a saturation, SSE, reload, or production workload. See the [recorded five-pair observation](runtime/gateway-slow-billing-observation.md).

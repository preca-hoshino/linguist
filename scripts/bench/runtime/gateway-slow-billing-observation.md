# Slow-billing gateway comparison — 2026-12-10

This is one measured PR 4a workload, **not** the full §4.4 acceptance matrix. Two independently built Windows x64 release binaries were exercised through real HTTP, Boa workers, and disposable PostgreSQL. Redis and MCP were disabled. The loopback upstream was synthetic; no production resources were used.

- Baseline: `3987125f8e343b010d368a494cff8b86bad1fc26`. Candidate: `1e6d1c3c1fdb45a51cdb1c5774dd823ced1fc4ae`. Both used Rust 1.99.1, identical frontend assets and the same gateway configuration apart from assigned ports and database names. The baseline already bounds log-writer billing concurrency to four; this comparison does not isolate that earlier change or attribute differences to individual commits.
- Five alternating pairs, fresh gateway process and empty database for each observation: 12 warmup requests, 96 at 24 requests/s, then two 12-request bursts, with drains and cooldowns. Each request carries 256 KiB of chat content and runs foreground routing hooks. Each successful attempt makes one uncached 120 ms pricing request from its billing hook.
- All 10 runs matched the offered load and persistence checks: 660 successful replies, 660 correctly priced attempts, and 660 daily-stat increments **per revision**, each at USD 0.000036 per attempt. Every process reached four concurrent pricing calls, and every steady phase observed chat traffic overlapping pricing I/O.

| Metric (per-process results aggregated across five runs) | Baseline | Candidate | Delta |
|---|---:|---:|---:|
| Median steady client P95 | 44.493 ms | 43.786 ms | −1.6% |
| Median steady client P99 | 58.255 ms | 55.875 ms | −4.1% |
| Median steady working set | 37.64 MiB | 37.33 MiB | −0.8% |
| Median process peak working set | 56.61 MiB | 55.75 MiB | −1.5% |
| Largest process peak working set | 56.98 MiB | 57.35 MiB | +0.7% |
| Median measured-phase CPU per successful request | 6.98 ms | 6.39 ms | −8.5% |

CPU includes warmup, measured requests, billing drain, and cooldown (not startup). The worst observed steady per-run P99 was 61.950 ms for baseline and 72.692 ms for candidate. At 96 requests per steady phase, nearest-rank P99 is the slowest request in that run, so the lower median does not establish a tail-latency improvement. This workload did **not** demonstrate the plan's target reductions of 25% steady memory and 30% peak memory. This run does not cover overload rejection, large slow responses, SSE timing, reloads, or production behavior.

Reproduce with [the paired gateway runner](../README.md#paired-gateway-slow-billing-benchmark). The operator-local artifact is `.tmp/gateway-slow-billing-5-pairs.json`; its SHA-256 is `023e0c06d1c93f967545a234f57948bf85c1d4fccd923b2f2516beed4317eb72`. It contains the exact executable, runner and SQL fixture digests, all ten trials, raw request and process samples, and the successful-work checks.

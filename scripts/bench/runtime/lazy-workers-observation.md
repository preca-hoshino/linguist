# Lazy script worker startup — paired release experiment

Compared eager `286addbae6dc1582acec386cc422ed07389d40b6` with lazy `adaabbd0e535b009a3094ced61cba986e0788121` on the same Windows x64 host. The two binaries were built separately in release mode with the same toolchain, lockfile, frontend assets and `runtime-baseline` source. Five pairs ran in alternating order, each binary in a fresh process. Every process completed the cold call, eight warmup calls and 1,000 measured synchronous `onResponse` calls per context (small and 64 KiB), with no lifecycle errors.

| Per-process measurement, median of five runs | Eager | Lazy |
|---|---:|---:|
| Engine construction | 19.616 ms | 0.005 ms |
| First hook after construction and compilation | 0.801 ms | 19.353 ms |
| Construction + first hook, summed within each run | 20.437 ms | 19.357 ms |
| Small-context warm P95 | 1.855 ms | 1.974 ms |
| 64 KiB context warm P95 | 1.890 ms | 2.052 ms |
| Working set immediately after construction | 12.42 MiB | 10.80 MiB |
| Working set after VM warmup | 17.53 MiB | 17.59 MiB |

The experiment moves about 19 ms of setup onto the first hook. The immediate working-set saving did not persist after warmup. Warm P95 moved in the wrong direction in this sample; the test does not establish whether that smaller difference is reproducible. Keep eager startup for release rather than shift a measured delay onto the first request without evidence of a gateway-level benefit.

This is a synchronous script-engine microbenchmark, not a gateway idle, concurrent cold traffic, catalog reload, or peak-memory test. It does not demonstrate the plan's runtime performance targets. Raw samples and both executable hashes are in the operator-local `.tmp/pr4b-lazy-runtime-5-pairs.json` (SHA-256 `0ca2044213cd4a784d7a70673bfb3d89f37f8ea6de275f05fab9494ed18701bc`).

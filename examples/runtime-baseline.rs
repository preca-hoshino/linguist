//! Reproducible, isolated-process baseline for the Boa lifecycle-hook hot path.
//!
//! Build with `cargo build --locked --release --example runtime-baseline`, then run the
//! resulting executable in a fresh process for each observation. This is a microbenchmark,
//! not a proxy throughput, end-to-end latency, or production RSS measurement.

#![allow(clippy::missing_docs_in_private_items)]

use std::time::Instant;

use anyhow::{Context as _, Result};
use linguist::config::ScriptEngineConfig;
use linguist::models::ScriptItem;
use linguist::script_engine::ScriptEngine;
use linguist::script_engine::compiler::ScriptScope;
use serde_json::{Value, json};
use sysinfo::{ProcessRefreshKind, ProcessesToUpdate, System};

const BENCH_HOOK: &str = r#"
export function onResponse(ctx) {
    const payload = ctx.originalJson?.payload;
    if (typeof payload === "string" && payload.length === 65536) {
        return { kind: "continue", measuredPayloadBytes: payload.length };
    }
    return { kind: "continue", measuredPayloadBytes: payload?.length ?? 0 };
}
"#;

#[tokio::main]
#[allow(clippy::too_many_lines)]
async fn main() -> Result<()> {
    let iterations = std::env::args()
        .nth(1)
        .and_then(|arg| arg.parse::<usize>().ok())
        .unwrap_or(250)
        .max(1);
    let mut system = System::new().ok();
    let rss_before_engine = process_rss_bytes(system.as_mut());

    let engine_started = Instant::now();
    let engine = ScriptEngine::new(ScriptEngineConfig::default());
    let engine_init_ns = elapsed_ns(engine_started);
    let rss_after_engine = process_rss_bytes(system.as_mut());

    let compile_started = Instant::now();
    let chain = engine
        .compile_chain(
            &[ScriptItem {
                id: "scr_bench0001".to_string(),
                slug: "runtime-baseline".to_string(),
                name: "Runtime baseline".to_string(),
                enabled: true,
                code: BENCH_HOOK.to_string(),
                ..ScriptItem::default()
            }],
            ScriptScope::Project,
        )
        .context("compile benchmark lifecycle hook")?;
    let compile_ns = elapsed_ns(compile_started);
    let unit = chain
        .units
        .first()
        .context("benchmark hook should compile to one runtime unit")?;

    let small_context = json!({
        "request": { "requestId": "bench", "attempt": 1, "isStream": false },
        "originalJson": { "choices": [{ "message": { "content": "ok" } }] }
    });
    let large_context = json!({
        "request": { "requestId": "bench", "attempt": 1, "isStream": false },
        "originalJson": { "payload": "x".repeat(64 * 1024) }
    });

    let cold_started = Instant::now();
    engine
        .execute_lifecycle_hook(unit, "onResponse", &small_context)
        .await
        .context("execute first cold lifecycle hook")?;
    let cold_first_call_ns = elapsed_ns(cold_started);
    let rss_after_first_call = process_rss_bytes(system.as_mut());

    // The default pool has two to four workers. Warm more than one complete round-robin pass,
    // so measured samples primarily represent a resident VM on each worker.
    for _ in 0..8 {
        engine
            .execute_lifecycle_hook(unit, "onResponse", &small_context)
            .await
            .context("warm lifecycle worker VMs")?;
    }
    let rss_after_warmup = process_rss_bytes(system.as_mut());

    let small = measure_case(&engine, unit, &small_context, iterations, 0).await?;
    let large = measure_case(&engine, unit, &large_context, iterations, 64 * 1024).await?;
    let rss_after_measurement = process_rss_bytes(system.as_mut());

    let result = json!({
        "schemaVersion": 1,
        "benchmark": "boa-lifecycle-onResponse",
        "crateVersion": linguist::crate_version(),
        "os": std::env::consts::OS,
        "arch": std::env::consts::ARCH,
        "scriptTimeoutMs": ScriptEngineConfig::default().timeout_ms,
        "scriptArrayBufferLimitMb": ScriptEngineConfig::default().memory_limit_mb,
        "workerCount": std::thread::available_parallelism().map_or(2, |n| n.get().clamp(2, 4)),
        "iterationsPerContext": iterations,
        "contextBytes": {
            "smallApprox": serde_json::to_vec(&small_context).map_or(0, |v| v.len()),
            "large": serde_json::to_vec(&large_context).map_or(0, |v| v.len())
        },
        "cold": {
            "engineInitNs": engine_init_ns,
            "compileNs": compile_ns,
            "firstHookNs": cold_first_call_ns
        },
        "warm": {
            "smallContext": small,
            "largeContext": large
        },
        "expectedOutcomes": {
            "decision": "continue",
            "smallContextPayloadBytes": 0,
            "largeContextPayloadBytes": 65536
        },
        "rssBytes": {
            "beforeEngine": rss_before_engine,
            "afterEngineInit": rss_after_engine,
            "afterFirstHook": rss_after_first_call,
            "afterVmWarmup": rss_after_warmup,
            "afterMeasurement": rss_after_measurement
        },
        "runtimeCounters": {
            "lifecycleCalls": engine.runtime_stats().lifecycle_calls,
            "lifecycleErrors": engine.runtime_stats().lifecycle_errors,
            "configuredWarmupCalls": 8,
            "completedBenchmarkCalls": iterations.saturating_mul(2)
        },
        "notes": [
            "One fresh process per observation; compile/build time is excluded from measurements.",
            "RSS is sampled at phase boundaries; it is not an OS high-water mark.",
            "The hook is synchronous and performs no external I/O; it does not measure gateway throughput."
        ]
    });
    println!("{}", serde_json::to_string(&result)?);
    Ok(())
}

async fn measure_case(
    engine: &ScriptEngine,
    unit: &linguist::models::CompiledScriptUnit,
    context: &Value,
    iterations: usize,
    expected_payload_bytes: usize,
) -> Result<Value> {
    let mut samples_ns = Vec::with_capacity(iterations);
    let total_started = Instant::now();
    for _ in 0..iterations {
        let started = Instant::now();
        let result = engine
            .execute_lifecycle_hook(unit, "onResponse", context)
            .await
            .context("execute measured lifecycle hook")?;
        anyhow::ensure!(
            result
                .as_ref()
                .and_then(|decision| decision.get("kind"))
                .and_then(Value::as_str)
                == Some("continue"),
            "benchmark hook returned an unexpected decision"
        );
        anyhow::ensure!(
            result
                .as_ref()
                .and_then(|decision| decision.get("measuredPayloadBytes"))
                .and_then(Value::as_u64)
                == Some(u64::try_from(expected_payload_bytes).unwrap_or(u64::MAX)),
            "benchmark hook did not observe the expected JSON context"
        );
        samples_ns.push(elapsed_ns(started));
    }
    let total_ns = elapsed_ns(total_started);
    samples_ns.sort_unstable();

    Ok(json!({
        "successfulCalls": samples_ns.len(),
        "totalNs": total_ns,
        "meanNs": samples_ns.iter().copied().map(u128::from).sum::<u128>() / samples_ns.len() as u128,
        "p50Ns": percentile(&samples_ns, 50),
        "p95Ns": percentile(&samples_ns, 95),
        "p99Ns": percentile(&samples_ns, 99)
    }))
}

fn percentile(sorted: &[u64], percentile: usize) -> u64 {
    // Nearest-rank percentiles make a p95 of five observations select the maximum.
    let rank = sorted.len() * percentile;
    let index = rank.div_ceil(100).saturating_sub(1);
    sorted.get(index).copied().unwrap_or_default()
}

fn elapsed_ns(started: Instant) -> u64 {
    u64::try_from(started.elapsed().as_nanos()).unwrap_or(u64::MAX)
}

fn process_rss_bytes(system: Option<&mut System>) -> Option<u64> {
    let system = system?;
    let pid = sysinfo::get_current_pid().ok()?;
    system.refresh_processes_specifics(
        ProcessesToUpdate::Some(&[pid]),
        true,
        ProcessRefreshKind::nothing().with_memory(),
    );
    system.process(pid).map(sysinfo::Process::memory)
}

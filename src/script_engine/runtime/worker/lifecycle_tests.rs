//! Admission and cancellation checks using the real Boa dispatcher.

use std::sync::Arc;
use std::sync::atomic::AtomicUsize;
use std::time::Duration;

use anyhow::{Context, Result};
use axum::{Json, Router, routing::get};
use serde_json::{Value, json};
use tokio::net::TcpListener;
use tokio::sync::{mpsc, oneshot};
use tokio::task::LocalSet;
use tokio::time::{sleep, timeout};

use crate::config::ScriptEngineConfig;
use crate::models::{CompiledScriptUnit, ScriptItem};
use crate::script_engine::compiler::{ScriptScope, compile_script_chain};

use super::super::admission::RuntimeAdmission;
use super::super::http_cache::HttpCache;
use super::super::kv::ScriptKvStore;
use super::super::{HOST_SLOTS, HttpContext, ScriptRuntimeCounters, ScriptRuntimePool};
use super::{RuntimeJob, run_worker, spawn_worker_thread};

/// Deliberately small budget so one outstanding foreground call saturates the lane.
fn fixture(
    workers: impl FnOnce(HttpContext) -> Vec<mpsc::Sender<RuntimeJob>>,
) -> Result<(ScriptRuntimePool, CompiledScriptUnit)> {
    let config = Arc::new(ScriptEngineConfig {
        timeout_ms: 500,
        net_timeout_ms: 15_000,
        allowed_hosts: vec!["127.0.0.1".into()],
        ..ScriptEngineConfig::default()
    });
    let mut chain = compile_script_chain(
        &[ScriptItem {
            id: "scr_11111111".into(),
            slug: "worker-test".into(),
            name: "Worker lifecycle test".into(),
            enabled: true,
            code: r#"
                export async function onIngress(ctx) {
                    if (ctx.fail) throw new Error("fixture failure");
                    if (ctx.url) {
                        const quote = await linguist.http.fetchJson(ctx.url, { cacheKey: 'quote' });
                        return { kind: 'continue', value: quote };
                    }
                    return { kind: 'continue', value: ctx.value };
                }
            "#
            .into(),
            ..ScriptItem::default()
        }],
        config.timeout_ms,
        config.memory_limit_mb,
        ScriptScope::Project,
    )?;
    let unit = chain.units.pop().context("missing compiled test hook")?;
    let cache = Arc::new(HttpCache::default());
    let kv = Arc::new(ScriptKvStore::default());
    let counters = Arc::new(ScriptRuntimeCounters::default());
    let http = HttpContext {
        client: reqwest::Client::builder().no_proxy().build()?,
        cache: Arc::clone(&cache),
        kv,
        config,
        counters: Arc::clone(&counters),
        script_logs: Arc::new(std::sync::OnceLock::new()),
    };
    Ok((
        ScriptRuntimePool {
            workers: Arc::new(workers(http)),
            rr: Arc::new(AtomicUsize::new(0)),
            http_cache: cache,
            counters,
            script_logs: Arc::new(std::sync::OnceLock::new()),
            admission: Arc::new(RuntimeAdmission::with_capacities(
                2,
                1,
                1,
                1024 * 1024,
                Duration::from_millis(100),
            )),
        },
        unit,
    ))
}

/// Runs the fixture's hook via the actual queue and reply path.
async fn invoke(
    pool: &ScriptRuntimePool,
    unit: &CompiledScriptUnit,
    input: &Value,
) -> Result<Option<Value>> {
    pool.execute_lifecycle_hook(
        unit.compile_id,
        &unit.js_code,
        &unit.hooks,
        "onIngress",
        input,
    )
    .await
}

/// Waits for the worker to relinquish both its bytes and job slot.
async fn wait_idle(pool: &ScriptRuntimePool) -> Result<()> {
    timeout(Duration::from_secs(5), async {
        loop {
            let stats = pool.stats();
            if stats.admission_active_total == 0 && stats.admission_active_estimated_bytes == 0 {
                break;
            }
            sleep(Duration::from_millis(5)).await;
        }
    })
    .await
    .context("worker did not release its admission budget")
}

#[tokio::test]
async fn real_worker_skips_a_cancelled_queued_job() -> Result<()> {
    let (tx, rx) = mpsc::channel(2);
    // Run the production worker loop only after the first caller has dropped its reply.
    let mut http = None;
    let (pool, unit) = fixture(|ctx| {
        http = Some(ctx);
        vec![tx]
    })?;
    let http = http.context("missing test worker context")?;
    let input = json!({"url": "not-a-url"}); // no network even if the rejected job runs
    {
        let mut call = std::pin::pin!(invoke(&pool, &unit, &input));
        assert!(futures::poll!(call.as_mut()).is_pending());
    }
    assert_eq!(rx.len(), 1);
    assert_eq!(pool.stats().admission_active_total, 1);
    assert!(pool.stats().admission_active_estimated_bytes > 0);
    LocalSet::new()
        .run_until(async move {
            let worker = tokio::task::spawn_local(run_worker(rx, http));
            wait_idle(&pool).await?;
            let decision = invoke(&pool, &unit, &json!({"value": "fresh"})).await?;
            assert_eq!(
                decision,
                Some(json!({"kind": "continue", "value": "fresh"}))
            );
            assert_eq!(pool.stats().http_calls, 0);
            assert!(HOST_SLOTS.with(|slots| slots.borrow().is_empty()));
            drop(pool);
            worker.await?;
            Ok(())
        })
        .await
}

/// Returns the next gate for a loopback request, never waiting on a stalled test indefinitely.
async fn next_request(
    arrived: &mut mpsc::Receiver<oneshot::Sender<&'static str>>,
) -> Result<oneshot::Sender<&'static str>> {
    timeout(Duration::from_secs(5), arrived.recv())
        .await
        .context("worker did not start its HTTP request")?
        .context("loopback server closed")
}

#[tokio::test]
async fn real_worker_holds_admission_during_io_and_cleans_up_on_cancel() -> Result<()> {
    let (pool, unit) = fixture(|http| vec![spawn_worker_thread(0, http)])?;
    let listener = TcpListener::bind("127.0.0.1:0").await?;
    let input = json!({"url": format!("http://{}/quote", listener.local_addr()?)});
    let (entered, mut arrived) = mpsc::channel(2);
    let app = Router::new().route(
        "/quote",
        get(move || {
            let entered = entered.clone();
            async move {
                let (release, wait) = oneshot::channel();
                let _ = entered.send(release).await;
                Json(wait.await.unwrap_or("abandoned"))
            }
        }),
    );
    let server = tokio::spawn(async move { axum::serve(listener, app).await });
    let start = || {
        let (pool, unit, input) = (pool.clone(), unit.clone(), input.clone());
        tokio::spawn(async move { invoke(&pool, &unit, &input).await })
    };
    let first = start();
    let late_reply = next_request(&mut arrived).await?;
    let stats = pool.stats();
    assert_eq!(stats.admission_active_foreground, 1);
    assert!(stats.admission_active_estimated_bytes > 0);
    let rejected = invoke(&pool, &unit, &json!({"value": "rejected"})).await;
    assert!(rejected.is_err_and(|err| err.to_string().contains("admission timed out")));
    assert_eq!(pool.stats().admission_rejected, 1);
    assert_eq!(pool.stats().admission_active_total, 1);
    assert_eq!(pool.stats().lifecycle_calls, 1);

    first.abort();
    assert!(first.await.is_err_and(|err| err.is_cancelled()));
    wait_idle(&pool).await?;

    // The first HTTP handler still has not responded. The replacement must start its own
    // flight for the same key, proving cancellation removed the first request's cache guard.
    let replacement = start();
    next_request(&mut arrived)
        .await?
        .send("fresh")
        .map_err(|_| anyhow::anyhow!("replacement request was cancelled"))?;
    let expected = Some(json!({"kind": "continue", "value": "fresh"}));
    assert_eq!(
        timeout(Duration::from_secs(5), replacement).await???,
        expected
    );
    let _ = late_reply.send("stale");
    assert_eq!(invoke(&pool, &unit, &input).await?, expected);
    assert_eq!(pool.stats().http_cache_hits, 1);
    assert_eq!(pool.stats().http_singleflight_coalesced, 0);
    assert_eq!(pool.stats().http_calls, 3);

    let failed = invoke(&pool, &unit, &json!({"fail": true})).await;
    assert!(failed.is_err_and(|err| err.to_string().contains("fixture failure")));
    assert_eq!(pool.stats().lifecycle_errors, 1);
    assert_eq!(pool.stats().admission_admitted, 4);
    assert_eq!(pool.stats().admission_active_total, 0);
    assert_eq!(pool.stats().admission_active_estimated_bytes, 0);
    server.abort();
    Ok(())
}

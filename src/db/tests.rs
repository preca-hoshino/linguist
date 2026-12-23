//! Unit and disposable-PostgreSQL tests for database compatibility behavior.

use std::sync::Arc;
use std::time::Duration;

use anyhow::{Context, Result};
use axum::{Json, Router, extract::Path, routing::get};
use chrono::{DateTime, Utc};
use rust_decimal::Decimal;
use sqlx::PgPool;
use tokio::net::TcpListener;
use tokio::sync::{mpsc, oneshot};
use uuid::Uuid;

use crate::catalog::secrets::CatalogSecrets;
use crate::catalog::{CatalogProvider, RuntimeCatalog};
use crate::config::{DatabaseConfig, ScriptEngineConfig};
use crate::db::catalog::PgCatalogProvider;
use crate::db::demo::{DemoModelEntry, build_demo_record};
use crate::db::recent::request_cache_hit_rate;
use crate::db::request_logs::persist_request_log;
use crate::db::{LogWriterHandle, normalize_pagination, query_recent_requests};
use crate::models::ScriptItem;
use crate::script_engine::{ScriptEngine, compiler::ScriptScope};

#[test]
fn request_cache_rate_preserves_unknown_and_validates_input() {
    assert_eq!(request_cache_hit_rate(100, 80, Some(true)), Some(80.0));
    assert_eq!(request_cache_hit_rate(100, 0, Some(true)), Some(0.0));
    assert_eq!(request_cache_hit_rate(100, 0, None), None);
    assert_eq!(request_cache_hit_rate(100, 20, None), Some(20.0));
    assert_eq!(request_cache_hit_rate(100, 20, Some(false)), None);
    assert_eq!(request_cache_hit_rate(0, 0, Some(true)), None);
    assert_eq!(request_cache_hit_rate(100, 101, Some(true)), None);
}

#[test]
fn pagination_bounds_and_total_pages() {
    assert_eq!(normalize_pagination(0, 0, 0), (1, 1, 1));
    assert_eq!(normalize_pagination(1, 20, 0), (1, 20, 1));
    assert_eq!(normalize_pagination(1, 20, 20), (1, 20, 1));
    assert_eq!(normalize_pagination(2, 20, 21), (2, 20, 2));
    assert_eq!(normalize_pagination(3, 500, 250), (3, 100, 3));
}

#[sqlx::test(migrations = "./migrations")]
#[ignore = "requires a disposable PostgreSQL server via DATABASE_URL"]
async fn recent_requests_filter_both_open_ends_and_count(pool: PgPool) -> Result<()> {
    sqlx::query("INSERT INTO catalog_providers (id, slug, position, name, icon) VALUES ('prv_11111111', 'provider', 0, 'Provider', 'openai')").execute(&pool).await?;
    sqlx::query("INSERT INTO catalog_provider_models (id, provider_id, slug, position, name, icon) VALUES ('mdl_11111111', 'prv_11111111', 'model', 0, 'Model', 'openai')").execute(&pool).await?;
    sqlx::query("INSERT INTO catalog_projects (id, slug, position, name, icon, api_key) VALUES ('prj_11111111', 'proj', 0, 'Proj', 'openai', 'test')").execute(&pool).await?;
    sqlx::query("INSERT INTO catalog_project_models (id, project_id, slug, position, name, icon) VALUES ('cml_11111111', 'prj_11111111', 'cm', 0, 'CM', 'openai')").execute(&pool).await?;
    let times = [
        "2026-12-01T00:00:00Z",
        "2026-12-02T00:00:00Z",
        "2026-12-03T00:00:00Z",
    ];
    for time in &times {
        sqlx::query("INSERT INTO request_logs (request_uid, created_at, project_id, call_model_id, provider_id, model_id, status_code, is_stream) VALUES ($1, $2, 'prj_11111111', 'cml_11111111', 'prv_11111111', 'mdl_11111111', 200, true)")
                .bind(Uuid::new_v4())
                .bind(DateTime::parse_from_rfc3339(time)?.with_timezone(&Utc))
                .execute(&pool).await?;
    }
    let catalog = RuntimeCatalog::new(vec![], vec![], vec![]);
    let start = DateTime::parse_from_rfc3339(times[1])?.with_timezone(&Utc);
    let end = DateTime::parse_from_rfc3339(times[2])?.with_timezone(&Utc);
    let query = |from, to| {
        query_recent_requests(
            &pool, &catalog, None, 0, None, None, None, None, None, from, to, 1, 1,
        )
    };
    let both = query(Some(start), Some(end)).await?;
    assert_eq!(both.total, 1);
    assert_eq!(both.items[0].created_at, start);
    assert_eq!(query(None, Some(end)).await?.total, 2);
    assert_eq!(query(Some(start), None).await?.total, 2);
    assert_eq!(query(None, None).await?.total, 3);
    Ok(())
}

#[sqlx::test(migrations = "./migrations")]
#[ignore = "requires a disposable PostgreSQL server via DATABASE_URL"]
async fn billing_persists_unpriced_and_deduplicates_request_uid(pool: PgPool) -> Result<()> {
    sqlx::query("INSERT INTO catalog_providers (id, slug, position, name, icon) VALUES ('prv_11111111', 'provider', 0, 'Provider', 'openai')").execute(&pool).await?;
    sqlx::query("INSERT INTO catalog_provider_models (id, provider_id, slug, position, name, icon) VALUES ('mdl_11111111', 'prv_11111111', 'model', 0, 'Model', 'openai')").execute(&pool).await?;
    sqlx::query("INSERT INTO catalog_projects (id, slug, position, name, icon, api_key) VALUES ('prj_11111111', 'proj', 0, 'Proj', 'openai', 'k-test')").execute(&pool).await?;
    sqlx::query("INSERT INTO catalog_project_models (id, project_id, slug, position, name, icon) VALUES ('cml_11111111', 'prj_11111111', 'cm', 0, 'CM', 'openai')").execute(&pool).await?;
    sqlx::query("INSERT INTO catalog_route_rules (id, slug, position, name, icon) VALUES ('rte_11111111', 'r1', 0, 'R1', 'openrouter')").execute(&pool).await?;

    let now = Utc::now();
    let mut rng = 5;
    let entry = DemoModelEntry {
        provider_id: "prv_11111111",
        model_id: "mdl_11111111",
        project_id: "prj_11111111",
        call_model_id: "cml_11111111",
        route_rule_id: Some("rte_11111111"),
        base_tps: 10.0,
        base_ttft: 20.0,
    };
    let mut record = build_demo_record(&entry, now, 0, &mut rng);
    let config = DatabaseConfig::default();
    let engine =
        crate::script_engine::ScriptEngine::new(crate::config::ScriptEngineConfig::default());
    persist_request_log(&pool, &config, 0, &engine, &mut record).await?;
    persist_request_log(&pool, &config, 0, &engine, &mut record).await?;
    let status: String =
        sqlx::query_scalar("SELECT billing_status FROM request_logs WHERE request_uid=$1")
            .bind(record.request_uid)
            .fetch_one(&pool)
            .await?;
    assert_eq!(status, "unpriced");
    let count: i64 = sqlx::query_scalar(
        "SELECT request_count FROM daily_model_stats WHERE provider_id='prv_11111111'",
    )
    .fetch_one(&pool)
    .await?;
    assert_eq!(count, 1);
    Ok(())
}

/// One arrival at the loopback quote server and the signal that completes its HTTP reply.
type QuoteArrival = (u32, oneshot::Sender<()>);

/// Waits for one worker to reach the server, bounding the test on a stalled worker.
async fn next_quote(arrivals: &mut mpsc::Receiver<QuoteArrival>) -> Result<QuoteArrival> {
    tokio::time::timeout(Duration::from_secs(5), arrivals.recv())
        .await
        .context("billing worker did not request a quote")?
        .context("quote server closed")
}

/// Persists every record with its exact quote even when billing completes out of order.
#[sqlx::test(
    migrations = "./migrations",
    fixtures("../../tests/fixtures/gateway_billing_catalog.sql")
)]
#[ignore = "requires a disposable PostgreSQL server via DATABASE_URL"]
async fn log_writer_prices_slow_batches_without_losing_attempts(pool: PgPool) -> Result<()> {
    let listener = TcpListener::bind("127.0.0.1:0").await?;
    let addr = listener.local_addr()?;
    let (entered, mut arrivals) = mpsc::channel::<QuoteArrival>(16);
    let mock = Router::new().route(
        "/quote/{amount}",
        get(move |Path(amount): Path<u32>| {
            let entered = entered.clone();
            async move {
                let (release, wait) = oneshot::channel();
                if entered.send((amount, release)).await.is_ok() {
                    let _ = wait.await;
                }
                Json(amount.to_string())
            }
        }),
    );
    let server = tokio::spawn(async move { axum::serve(listener, mock).await });
    let engine = ScriptEngine::new(ScriptEngineConfig {
        timeout_ms: 500,
        billing_net_timeout_ms: 15_000,
        allowed_hosts: vec!["127.0.0.1".into()],
        ..ScriptEngineConfig::default()
    });
    let catalog = PgCatalogProvider::new(
        pool.clone(),
        CatalogSecrets::from_hex(&"00".repeat(32))?,
        engine.clone(),
    );
    let mut snapshot = catalog.load_catalog().await?;
    snapshot.providers[0].compiled = engine.compile_chain(
        &[ScriptItem {
            id: "scr_11111111".into(),
            slug: "quote".into(),
            name: "Loopback quote".into(),
            enabled: true,
            code: format!(
                "export async function onBilling(b) {{
                    const price = await linguist.http.fetchJson('http://{addr}/quote/' + b.state.amount);
                    b.draft.setTotal('USD', price);
                }}"
            ),
            ..ScriptItem::default()
        }],
        ScriptScope::Provider,
    )?;
    let snapshot = Arc::new(snapshot);
    let writer = LogWriterHandle::spawn(pool.clone(), DatabaseConfig::default(), 0, engine.clone());
    let entry = DemoModelEntry {
        provider_id: "prv_11111111",
        model_id: "mdl_11111111",
        project_id: "prj_11111111",
        call_model_id: "cml_11111111",
        route_rule_id: Some("rte_11111111"),
        base_tps: 10.0,
        base_ttft: 20.0,
    };
    let mut records = Vec::new();
    let mut rng = 5;
    let now = Utc::now();
    for amount in 1..=9_u32 {
        let mut record = build_demo_record(&entry, now, u64::from(amount), &mut rng);
        record.script_state = serde_json::json!({ "amount": amount });
        record.catalog_snapshot = Some(Arc::clone(&snapshot));
        records.push((record.request_uid, amount));
        writer.send(record);
    }

    let mut first_wave = Vec::new();
    for _ in 0..4 {
        first_wave.push(next_quote(&mut arrivals).await?);
    }
    first_wave.sort_unstable_by_key(|(amount, _)| *amount);
    assert_eq!(
        first_wave
            .iter()
            .map(|(amount, _)| *amount)
            .collect::<Vec<_>>(),
        [1, 2, 3, 4]
    );
    // A fifth quote cannot start while the first four are blocked on I/O.
    assert!(
        tokio::time::timeout(Duration::from_millis(250), arrivals.recv())
            .await
            .is_err()
    );

    // Completing the fourth quote lets the next one start without waiting for the first.
    let (_, release) = first_wave.pop().context("missing fourth quote")?;
    release
        .send(())
        .map_err(|()| anyhow::anyhow!("fourth quote was cancelled"))?;
    for expected in 5..=9 {
        let (amount, release) = next_quote(&mut arrivals).await?;
        assert_eq!(amount, expected);
        release
            .send(())
            .map_err(|()| anyhow::anyhow!("quote {amount} was cancelled"))?;
    }
    for (amount, release) in first_wave.into_iter().rev() {
        release
            .send(())
            .map_err(|()| anyhow::anyhow!("quote {amount} was cancelled"))?;
    }
    writer.flush_and_shutdown(Duration::from_secs(10)).await;
    server.abort();

    let stats = writer.stats();
    assert_eq!(
        (
            stats.enqueued,
            stats.persisted,
            stats.dropped,
            stats.retries
        ),
        (9, 9, 0, 0)
    );
    let runtime_stats = engine.runtime_stats();
    assert_eq!(
        (
            runtime_stats.on_billing_calls,
            runtime_stats.on_billing_errors
        ),
        (9, 0)
    );
    for (uid, amount) in records {
        let (actual, currency, status): (Option<Decimal>, String, String) = sqlx::query_as(
            "SELECT billing_amount, billing_currency, billing_status FROM request_logs WHERE request_uid=$1",
        )
        .bind(uid)
        .fetch_one(&pool)
        .await?;
        assert_eq!(
            (actual, currency.as_str(), status.as_str()),
            (Some(Decimal::from(amount)), "USD", "priced")
        );
    }
    Ok(())
}

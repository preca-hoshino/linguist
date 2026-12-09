//! Unit and disposable-PostgreSQL tests for database compatibility behavior.

use anyhow::Result;
use chrono::{DateTime, Utc};
use sqlx::PgPool;
use uuid::Uuid;

use crate::catalog::RuntimeCatalog;
use crate::db::demo::{DemoModelEntry, build_demo_record};
use crate::db::recent::request_cache_hit_rate;
use crate::db::request_logs::persist_request_log;
use crate::db::{normalize_pagination, query_recent_requests};

use crate::config::DatabaseConfig;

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
            &pool, &catalog, None, None, None, None, None, from, to, 1, 1,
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

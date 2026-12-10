//! Exercises the deterministic offline MCP fixture against a disposable PostgreSQL database.

#![allow(clippy::unwrap_used, clippy::expect_used)]

use std::str::FromStr;

use sqlx::postgres::{PgConnectOptions, PgPoolOptions};
use sqlx::{PgPool, Row};

const FIXTURE_SQL: &str = include_str!("../scripts/bench/mcp/fixture.sql");
static MIGRATOR: sqlx::migrate::Migrator = sqlx::migrate!("./migrations");

#[tokio::test]
#[ignore = "requires an empty loopback-only *_mcp_bench database via MCP_BENCH_DATABASE_URL"]
#[allow(clippy::too_many_lines)]
async fn mcp_task_fixture_migrates_and_matches_its_scoring_bindings() {
    let url = std::env::var("MCP_BENCH_DATABASE_URL")
        .expect("set MCP_BENCH_DATABASE_URL to a disposable local PostgreSQL database");
    let options = PgConnectOptions::from_str(&url).expect("valid MCP benchmark database URL");
    let database = options.get_database().unwrap_or_default();
    assert!(
        database.ends_with("_mcp_bench"),
        "refusing database without the dedicated _mcp_bench suffix"
    );
    assert!(
        matches!(options.get_host(), "localhost" | "127.0.0.1" | "::1"),
        "refusing MCP benchmark database host outside loopback"
    );

    let pool = PgPoolOptions::new()
        .max_connections(2)
        .connect_with(options)
        .await
        .expect("connect to disposable MCP benchmark database");
    MIGRATOR
        .run(&pool)
        .await
        .expect("apply repository migrations to the disposable database");
    sqlx::raw_sql(FIXTURE_SQL)
        .execute(&pool)
        .await
        .expect("seed the guarded synthetic MCP fixture");

    assert_eq!(
        count(&pool, "SELECT count(*) FROM catalog_providers").await,
        3
    );
    assert_eq!(
        count(&pool, "SELECT count(*) FROM catalog_provider_models").await,
        3
    );
    assert_eq!(
        count(&pool, "SELECT count(*) FROM catalog_projects").await,
        3
    );
    assert_eq!(
        count(&pool, "SELECT count(*) FROM catalog_project_models").await,
        2
    );
    assert_eq!(count(&pool, "SELECT count(*) FROM request_logs").await, 10);

    assert_eq!(
        count(
            &pool,
            "SELECT count(*) FROM catalog_provider_models m \
             JOIN catalog_providers p ON p.id = m.provider_id \
             WHERE m.name = 'Nimbus' AND p.slug IN ('nimbus-east', 'nimbus-west')"
        )
        .await,
        2,
        "the duplicate-name task must have two owner-distinct model matches"
    );
    assert_eq!(
        count(
            &pool,
            "SELECT count(*) FROM request_logs \
             WHERE upstream_status_code = 200 AND downstream_status_code = 200 \
               AND upstream_outcome = 'stream_error' AND downstream_outcome = 'disconnected'"
        )
        .await,
        1,
        "the interrupted HTTP 200 stream must be uniquely selectable"
    );
    assert_eq!(
        count(
            &pool,
            "SELECT count(*) FROM request_logs \
             WHERE request_uid = '10000000-0000-4000-8000-000000000002' \
               AND cache_read_tokens = 0 AND cache_read_reported IS TRUE"
        )
        .await,
        1,
        "reported zero cache tokens must remain distinguishable"
    );
    assert_eq!(
        count(
            &pool,
            "SELECT count(*) FROM request_logs \
             WHERE request_uid = '10000000-0000-4000-8000-000000000003' \
               AND cache_read_reported IS NULL"
        )
        .await,
        1,
        "missing cache observation must remain null"
    );
    assert_eq!(
        count(
            &pool,
            "SELECT count(*) FROM request_logs \
             WHERE project_id = 'prj_00000003' \
               AND created_at >= TIMESTAMPTZ '2026-12-03 00:00:00+00' \
               AND created_at < TIMESTAMPTZ '2026-12-04 00:00:00+00'"
        )
        .await,
        1,
        "the inclusive-start date task has a deterministic matching request"
    );
    assert_eq!(
        count(
            &pool,
            "SELECT count(*) FROM request_logs \
             WHERE project_id = 'prj_00000003' \
               AND created_at < TIMESTAMPTZ '2026-12-06 00:00:00+00'"
        )
        .await,
        3,
        "the open-start end-date task has exactly three UTC date rows"
    );
    assert_eq!(
        count(
            &pool,
            "SELECT count(*) FROM request_logs \
             WHERE project_id = 'prj_00000001' AND status_code = 200 AND input_tokens >= 100"
        )
        .await,
        3,
        "the bounded input-token and HTTP-success task has three known rows"
    );
    assert_eq!(
        count(
            &pool,
            "SELECT count(*) FROM request_logs \
             WHERE project_id = 'prj_00000003' \
               AND created_at >= TIMESTAMPTZ '2026-12-03 00:00:00+00' \
               AND created_at < TIMESTAMPTZ '2026-12-06 00:00:00+00'"
        )
        .await,
        2,
        "the inclusive three-day UTC range includes Dec 3 and Dec 5 only"
    );
    assert_eq!(
        count(
            &pool,
            "SELECT count(*) FROM request_logs \
             WHERE request_uid = '10000000-0000-4000-8000-000000000004' \
               AND parent_request_uid IS NULL AND attempt_index = 1 AND status_code = 429"
        )
        .await,
        1
    );
    assert_eq!(
        count(
            &pool,
            "SELECT count(*) FROM request_logs \
             WHERE parent_request_uid = '10000000-0000-4000-8000-000000000004' \
               AND request_uid = '10000000-0000-4000-8000-000000000005' \
               AND attempt_index = 2 AND status_code = 200"
        )
        .await,
        1,
        "retry attempts must have stable parent linkage and mixed outcomes"
    );

    let currencies: Vec<String> = sqlx::query_scalar(
        "SELECT DISTINCT billing_currency FROM request_logs \
         WHERE project_id = 'prj_00000001' AND billing_amount IS NOT NULL \
         ORDER BY billing_currency",
    )
    .fetch_all(&pool)
    .await
    .expect("query original billing currencies");
    assert_eq!(currencies, ["EUR", "USD"]);

    let aggregate = sqlx::query(
        "SELECT SUM(request_count)::BIGINT AS request_count, \
                SUM(success_count)::BIGINT AS success_count, \
                SUM(input_tokens)::BIGINT AS input_tokens, \
                SUM(output_tokens)::BIGINT AS output_tokens, \
                SUM(cache_read_tokens)::BIGINT AS cache_read_tokens, \
                SUM(total_tokens)::BIGINT AS total_tokens \
         FROM daily_model_stats \
         WHERE stat_date >= (NOW() AT TIME ZONE 'UTC')::date - 1 \
           AND project_id = 'prj_00000001' AND provider_id = 'prv_00000001' \
           AND model_id = 'mdl_00000001'",
    )
    .fetch_one(&pool)
    .await
    .expect("today's synthetic overview aggregate exists");
    assert_eq!(aggregate.try_get::<i64, _>("request_count").unwrap(), 6);
    assert_eq!(aggregate.try_get::<i64, _>("success_count").unwrap(), 5);
    assert_eq!(aggregate.try_get::<i64, _>("input_tokens").unwrap(), 652);
    assert_eq!(aggregate.try_get::<i64, _>("output_tokens").unwrap(), 125);
    assert_eq!(
        aggregate.try_get::<i64, _>("cache_read_tokens").unwrap(),
        20
    );
    assert_eq!(aggregate.try_get::<i64, _>("total_tokens").unwrap(), 777);

    assert_eq!(
        count(
            &pool,
            "SELECT count(*) FROM request_logs WHERE project_id = 'prj_00000002'"
        )
        .await,
        0
    );
    pool.close().await;
}

async fn count(pool: &PgPool, query: &str) -> i64 {
    sqlx::query_scalar(query)
        .fetch_one(pool)
        .await
        .expect("fixture assertion query succeeds")
}

#[cfg(test)]
mod task_fixture_contract {
    use serde_json::Value;

    #[test]
    fn task_fixture_has_bindings_for_all_natural_language_cases() {
        let tasks: Value = serde_json::from_str(include_str!("../scripts/bench/mcp/tasks.json"))
            .expect("MCP task fixture parses");
        let cases = tasks["taskCases"].as_array().expect("taskCases array");
        let bindings = tasks["fixtureBindings"]
            .as_object()
            .expect("private scoring fixtureBindings map");
        let case_ids: std::collections::HashSet<&str> = cases
            .iter()
            .map(|case| case["id"].as_str().expect("task case id"))
            .collect();
        let binding_ids: std::collections::HashSet<&str> =
            bindings.keys().map(String::as_str).collect();
        assert_eq!(case_ids, binding_ids);
        assert_eq!(cases.len(), 24);
        for case in cases {
            assert!(
                case["task"]
                    .as_str()
                    .is_some_and(|task| !task.trim().is_empty())
            );
            assert!(
                case["expected"]
                    .as_str()
                    .is_some_and(|expected| !expected.trim().is_empty())
            );
        }
    }
}

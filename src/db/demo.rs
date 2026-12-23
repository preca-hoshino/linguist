//! Deterministic sample telemetry generation for empty/demo installations.

use std::collections::BTreeMap;

use anyhow::Result;
use chrono::{DateTime, Duration, Utc};
use serde_json::json;
use sqlx::PgPool;
use uuid::Uuid;

use crate::catalog::RuntimeCatalog;
use crate::models::RequestLogRecord;

use super::request_logs::{insert_request_log_rows_batch, upsert_daily_stats_batch};

/// Sample model profile used by `seed_demo`.
#[allow(clippy::missing_docs_in_private_items)]
pub(super) struct DemoModelEntry<'a> {
    pub(super) provider_id: &'a str,
    pub(super) model_id: &'a str,
    pub(super) project_id: &'a str,
    pub(super) call_model_id: &'a str,
    pub(super) route_rule_id: Option<&'a str>,
    pub(super) base_tps: f64,
    pub(super) base_ttft: f64,
}

/// Builds sample entries from real active catalog short-hash IDs so foreign keys are satisfied.
fn collect_demo_entries(catalog: &RuntimeCatalog) -> Vec<DemoModelEntry<'_>> {
    let Some(project) = catalog.projects.first() else {
        return Vec::new();
    };
    let Some(call_model) = project.call_models.first() else {
        return Vec::new();
    };
    let route_rule_id = catalog.routes.first().map(|r| r.id.as_str());
    let mut model_pool = Vec::new();
    for p in &catalog.providers {
        for m in p.models.iter().take(3) {
            let (base_tps, base_ttft) = match p.slug.as_str() {
                "deepseek" => (92.0, 380.0),
                "opencode" => (138.0, 260.0),
                "bailian" => (154.0, 210.0),
                "antigravity" => (168.0, 190.0),
                "codex" => (118.0, 310.0),
                _ => (108.0, 320.0),
            };
            model_pool.push(DemoModelEntry {
                provider_id: &p.id,
                model_id: &m.id,
                project_id: &project.id,
                call_model_id: &call_model.id,
                route_rule_id,
                base_tps,
                base_ttft,
            });
            if model_pool.len() >= 10 {
                return model_pool;
            }
        }
    }
    model_pool
}

/// Deterministic Xorshift64 helper for reproducible demo telemetry.
fn next_demo_rand(state: &mut u64) -> u64 {
    *state ^= *state << 13;
    *state ^= *state >> 7;
    *state ^= *state << 17;
    *state
}

/// Synthesizes one realistic demo `RequestLogRecord` for `day_base`.
pub(super) fn build_demo_record(
    entry: &DemoModelEntry<'_>,
    day_base: DateTime<Utc>,
    idx: u64,
    rng_state: &mut u64,
) -> RequestLogRecord {
    let base_tps = entry.base_tps;
    let base_ttft = entry.base_ttft;

    let jitter_secs = i64::try_from((next_demo_rand(rng_state) % 43_200) + idx * 17).unwrap_or(60);
    let ts = day_base - Duration::seconds(jitter_secs);

    let input_tokens = i64::try_from(1_400 + (next_demo_rand(rng_state) % 28_000)).unwrap_or(2_000);
    let output_tokens = i64::try_from(220 + (next_demo_rand(rng_state) % 2_600)).unwrap_or(500);
    let cache_read_tokens = if next_demo_rand(rng_state) % 10 < 7 {
        (input_tokens * i64::try_from(25 + (next_demo_rand(rng_state) % 55)).unwrap_or(40)) / 100
    } else {
        0
    };
    let reasoning_tokens = if next_demo_rand(rng_state).is_multiple_of(2) {
        output_tokens / 3
    } else {
        0
    };
    let total_tokens = input_tokens + output_tokens;

    #[allow(clippy::cast_precision_loss)]
    let tps_factor = 0.82 + ((next_demo_rand(rng_state) % 38) as f64) / 100.0;
    let decode_tps = (base_tps * tps_factor).max(12.0);

    #[allow(clippy::cast_precision_loss)]
    let ttft_factor = 0.78 + ((next_demo_rand(rng_state) % 52) as f64) / 100.0;
    let ttft_ms = (base_ttft * ttft_factor).max(75.0);

    #[allow(clippy::cast_precision_loss)]
    let generation_duration_ms = (output_tokens as f64 / decode_tps) * 1000.0;
    let total_duration_ms = ttft_ms + generation_duration_ms;
    #[allow(clippy::cast_precision_loss)]
    let e2e_tps = (output_tokens as f64 / (total_duration_ms / 1000.0)).max(1.0);
    let attempt_index: i16 = if next_demo_rand(rng_state).is_multiple_of(25) {
        2
    } else {
        1
    };
    let uid = Uuid::new_v4();

    RequestLogRecord {
        request_uid: uid,
        parent_request_uid: Some(uid),
        attempt_index,
        created_at: ts,
        started_at: ts,
        interrupted: false,
        raw_usage: None,
        catalog_snapshot: None,
        project_id: entry.project_id.to_string(),
        call_model_id: entry.call_model_id.to_string(),
        provider_id: entry.provider_id.to_string(),
        model_id: entry.model_id.to_string(),
        route_rule_id: entry.route_rule_id.map(str::to_string),
        model_type: "chat".to_string(),
        route_reason: None,
        is_stream: true,
        status_code: 200,
        upstream_status_code: Some(200),
        upstream_outcome: Some("success".to_string()),
        downstream_status_code: Some(200),
        downstream_outcome: Some("delivered".to_string()),
        input_tokens,
        output_tokens,
        cache_read_tokens,
        cache_read_reported: Some(true),
        cache_creation_tokens: 0,
        reasoning_tokens,
        extra_tokens: BTreeMap::new(),
        total_tokens,
        ttft_ms,
        first_token_observed: Some(true),
        total_duration_ms,
        generation_duration_ms,
        decode_tps,
        e2e_tps,
        gateway_overhead_ms: 4.5,
        routing_ms: 2.8,
        attempt_prep_ms: 1.7,
        upstream_header_ms: (ttft_ms * 0.45).max(12.0),
        finish_reason: Some("stop".to_string()),
        reasoning_effort: Some("high".to_string()),
        token_source: "upstream_usage".to_string(),
        script_state: json!({}),
        error_message: None,
        request_headers: None,
        request_body: None,
        response_body: None,
    }
}

/// Seeds `days` of realistic multi-model, multi-provider demo telemetry into PostgreSQL
/// so all 4 layers of the read-only telemetry dashboard display rich data immediately.
///
/// # Errors
/// Returns an error if database writes fail.
pub async fn seed_demo(
    pool: &PgPool,
    catalog: &RuntimeCatalog,
    engine: &crate::script_engine::ScriptEngine,
    tz_offset_secs: i32,
    days: u32,
) -> Result<usize> {
    let entries = collect_demo_entries(catalog);
    if entries.is_empty() {
        return Ok(0);
    }
    let now = Utc::now();
    let total_days = i64::from(days.max(1));
    let mut tx = pool.begin().await?;
    let mut inserted = 0usize;
    let mut rng_state: u64 = 0x5EED_CAFE_BABE_1234;

    for offset in (0..total_days).rev() {
        let activity_roll = next_demo_rand(&mut rng_state) % 10;
        if offset > 21 && activity_roll == 0 {
            continue;
        }

        let day_base = now - Duration::days(offset);
        let reqs_today = if offset < 7 {
            10 + (next_demo_rand(&mut rng_state) % 12)
        } else {
            4 + (next_demo_rand(&mut rng_state) % 14)
        };

        for idx in 0..reqs_today {
            let pick = usize::try_from(next_demo_rand(&mut rng_state)).unwrap_or(0) % entries.len();
            let mut rec = build_demo_record(&entries[pick], day_base, idx, &mut rng_state);
            let billing = crate::billing::evaluate_record_billing(engine, &mut rec).await;
            let single = std::slice::from_ref(&rec);
            let inserted_ids =
                insert_request_log_rows_batch(&mut tx, single, std::slice::from_ref(&billing))
                    .await?;
            upsert_daily_stats_batch(&mut tx, tz_offset_secs, single, &inserted_ids).await?;
            inserted += 1;
        }
    }

    sqlx::query(
        "INSERT INTO system_events (event_type, level, message, details) VALUES ($1, $2, $3, $4)",
    )
    .bind("demo_seeded")
    .bind("info")
    .bind(format!(
        "Seeded {inserted} demo requests across {total_days} days"
    ))
    .bind(json!({ "days": total_days, "requests": inserted }))
    .execute(&mut *tx)
    .await?;

    tx.commit().await?;
    Ok(inserted)
}

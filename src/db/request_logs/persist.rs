//! Transactional persistence for request logs, payloads, and daily aggregates.

use std::collections::{BTreeMap, HashMap};

use anyhow::Result;
use chrono::NaiveDate;
use sqlx::{PgPool, Row};
use uuid::Uuid;

use crate::config::DatabaseConfig;
use crate::db::local_stat_date;
use crate::models::RequestLogRecord;

/// In-memory accumulator for `daily_model_stats` batch upserts.
#[derive(Default)]
struct DailyStatAgg {
    /// Number of requests in this bucket.
    request_count: i64,
    /// Number of 2xx requests in this bucket.
    success_count: i64,
    /// Sum of input tokens.
    input_tokens: i64,
    /// Sum of output tokens.
    output_tokens: i64,
    /// Sum of cache read tokens.
    cache_read_tokens: i64,
    /// Sum of cache creation tokens.
    cache_creation_tokens: i64,
    /// Sum of reasoning tokens.
    reasoning_tokens: i64,
    /// Sum of total tokens.
    total_tokens: i64,
    /// Sum of TTFT (ms) over observations where first-token timing was recorded.
    sum_ttft_ms: f64,
    /// Count of requests contributing to `sum_ttft_ms`.
    ttft_count: i64,
    /// Sum of generation duration (ms).
    sum_generation_duration_ms: f64,
    /// Sum of total request duration (ms).
    sum_total_duration_ms: f64,
}

/// Persists a single request log record (convenience wrapper used by tests).
#[cfg(test)]
pub(in crate::db) async fn persist_request_log(
    pool: &PgPool,
    config: &DatabaseConfig,
    tz_offset_secs: i32,
    engine: &crate::script_engine::ScriptEngine,
    rec: &mut RequestLogRecord,
) -> Result<()> {
    let billing = crate::billing::evaluate_record_billing(engine, rec).await;
    persist_request_log_batch(
        pool,
        config,
        tz_offset_secs,
        std::slice::from_ref(rec),
        &[billing],
    )
    .await
}

/// Inserts a batch of request logs, optional payloads, and pre-aggregated `daily_model_stats`
/// inside a single PostgreSQL transaction.
pub(in crate::db) async fn persist_request_log_batch(
    pool: &PgPool,
    config: &DatabaseConfig,
    tz_offset_secs: i32,
    batch: &[RequestLogRecord],
    billings: &[crate::billing::BillingResult],
) -> Result<()> {
    let mut tx = pool.begin().await?;
    let inserted_ids = insert_request_log_rows_batch(&mut tx, batch, billings).await?;
    if inserted_ids.is_empty() {
        tx.commit().await?;
        return Ok(());
    }

    insert_request_payload_rows_batch(&mut tx, config, batch, &inserted_ids).await?;
    upsert_daily_stats_batch(&mut tx, tz_offset_secs, batch, &inserted_ids).await?;

    tx.commit().await?;
    Ok(())
}

/// Bulk-inserts `request_logs` rows and returns a map of newly inserted `request_uid -> id`.
pub(in crate::db) async fn insert_request_log_rows_batch(
    tx: &mut sqlx::Transaction<'_, sqlx::Postgres>,
    batch: &[RequestLogRecord],
    billings: &[crate::billing::BillingResult],
) -> Result<HashMap<Uuid, i64>> {
    let mut extra_tokens_json = Vec::with_capacity(batch.len());
    for rec in batch {
        extra_tokens_json.push(serde_json::to_value(&rec.extra_tokens)?);
    }

    let mut qb: sqlx::QueryBuilder<'_, sqlx::Postgres> = sqlx::QueryBuilder::new(
        "INSERT INTO request_logs ( \
            request_uid, parent_request_uid, attempt_index, created_at, \
            project_id, call_model_id, provider_id, model_id, route_rule_id, \
            model_type, route_reason, \
            is_stream, status_code, input_tokens, output_tokens, \
            cache_read_tokens, cache_read_reported, cache_creation_tokens, reasoning_tokens, total_tokens, \
            ttft_ms, first_token_observed, total_duration_ms, generation_duration_ms, decode_tps, e2e_tps, \
            finish_reason, reasoning_effort, token_source, script_state, \
            billing_amount, billing_currency, billing_status, billing_details, extra_tokens, \
            gateway_overhead_ms, routing_ms, attempt_prep_ms, upstream_header_ms, \
            upstream_status_code, upstream_outcome, downstream_status_code, downstream_outcome \
        ) ",
    );

    qb.push_values(
        batch
            .iter()
            .zip(billings.iter())
            .zip(extra_tokens_json.iter()),
        |mut b, ((rec, billing), extra)| {
            b.push_bind(rec.request_uid)
                .push_bind(rec.parent_request_uid)
                .push_bind(rec.attempt_index)
                .push_bind(rec.created_at)
                .push_bind((rec.project_id != "system").then_some(&rec.project_id))
                .push_bind((rec.project_id != "system").then_some(&rec.call_model_id))
                .push_bind(&rec.provider_id)
                .push_bind(&rec.model_id)
                .push_bind(&rec.route_rule_id)
                .push_bind(if rec.model_type.is_empty() {
                    "chat"
                } else {
                    rec.model_type.as_str()
                })
                .push_bind(&rec.route_reason)
                .push_bind(rec.is_stream)
                .push_bind(rec.status_code)
                .push_bind(rec.input_tokens)
                .push_bind(rec.output_tokens)
                .push_bind(rec.cache_read_tokens)
                .push_bind(rec.cache_read_reported)
                .push_bind(rec.cache_creation_tokens)
                .push_bind(rec.reasoning_tokens)
                .push_bind(rec.total_tokens)
                .push_bind(rec.ttft_ms)
                .push_bind(rec.first_token_observed)
                .push_bind(rec.total_duration_ms)
                .push_bind(rec.generation_duration_ms)
                .push_bind(rec.decode_tps)
                .push_bind(rec.e2e_tps)
                .push_bind(&rec.finish_reason)
                .push_bind(&rec.reasoning_effort)
                .push_bind(&rec.token_source)
                .push_bind(&rec.script_state)
                .push_bind(billing.amount)
                .push_bind(&billing.currency)
                .push_bind(&billing.status)
                .push_bind(&billing.details)
                .push_bind(extra)
                .push_bind(rec.gateway_overhead_ms)
                .push_bind(rec.routing_ms)
                .push_bind(rec.attempt_prep_ms)
                .push_bind(rec.upstream_header_ms)
                .push_bind(rec.upstream_status_code)
                .push_bind(&rec.upstream_outcome)
                .push_bind(rec.downstream_status_code)
                .push_bind(&rec.downstream_outcome);
        },
    );
    qb.push(" ON CONFLICT (request_uid) DO NOTHING RETURNING request_uid, id");

    let rows = qb.build().fetch_all(&mut **tx).await?;
    let mut inserted = HashMap::with_capacity(rows.len());
    for row in rows {
        let uid: Uuid = row.try_get("request_uid")?;
        let id: i64 = row.try_get("id")?;
        inserted.insert(uid, id);
    }
    Ok(inserted)
}

/// Returns whether an error payload row should be persisted for `rec`.
fn should_persist_error_payload(config: &DatabaseConfig, rec: &RequestLogRecord) -> bool {
    let is_error = rec.status_code >= 400
        || rec.interrupted
        || rec.downstream_status_code.is_some_and(|code| code >= 400);
    rec.error_message.is_some()
        && (config.log_full_payload || (config.log_error_payload && is_error))
}

/// Bulk-inserts eligible `request_payloads` rows for newly inserted `request_logs` records.
async fn insert_request_payload_rows_batch(
    tx: &mut sqlx::Transaction<'_, sqlx::Postgres>,
    config: &DatabaseConfig,
    batch: &[RequestLogRecord],
    inserted_ids: &HashMap<Uuid, i64>,
) -> Result<()> {
    let payload_rows: Vec<(i64, &RequestLogRecord)> = batch
        .iter()
        .filter_map(|rec| {
            let log_id = inserted_ids.get(&rec.request_uid).copied()?;
            should_persist_error_payload(config, rec).then_some((log_id, rec))
        })
        .collect();

    if payload_rows.is_empty() {
        return Ok(());
    }

    let mut qb: sqlx::QueryBuilder<'_, sqlx::Postgres> = sqlx::QueryBuilder::new(
        "INSERT INTO request_payloads ( \
            request_log_id, error_message, created_at \
        ) ",
    );
    qb.push_values(payload_rows, |mut b, (log_id, rec)| {
        b.push_bind(log_id)
            .push_bind(&rec.error_message)
            .push_bind(rec.created_at);
    });
    qb.build().execute(&mut **tx).await?;
    Ok(())
}

/// Pre-aggregates and bulk-upserts `daily_model_stats` in deterministic key order.
#[allow(clippy::too_many_lines)]
pub(in crate::db) async fn upsert_daily_stats_batch(
    tx: &mut sqlx::Transaction<'_, sqlx::Postgres>,
    tz_offset_secs: i32,
    batch: &[RequestLogRecord],
    inserted_ids: &HashMap<Uuid, i64>,
) -> Result<()> {
    let mut aggs: BTreeMap<(NaiveDate, &str, &str, &str, &str), DailyStatAgg> =
        std::collections::BTreeMap::new();

    for rec in batch {
        if rec.project_id == "system" || !inserted_ids.contains_key(&rec.request_uid) {
            continue;
        }
        let stat_date = local_stat_date(rec.created_at, tz_offset_secs);
        let model_type = if rec.model_type.is_empty() {
            "chat"
        } else {
            rec.model_type.as_str()
        };
        let key = (
            stat_date,
            model_type,
            rec.project_id.as_str(),
            rec.provider_id.as_str(),
            rec.model_id.as_str(),
        );
        let is_success = i64::from((200..300).contains(&rec.status_code));
        let has_ttft =
            rec.first_token_observed == Some(true) || (model_type == "chat" && rec.ttft_ms > 0.0);
        let ttft_add = if has_ttft { rec.ttft_ms } else { 0.0 };
        let ttft_cnt_add = i64::from(has_ttft);
        aggs.entry(key)
            .and_modify(|agg| {
                agg.request_count += 1;
                agg.success_count += is_success;
                agg.input_tokens += rec.input_tokens;
                agg.output_tokens += rec.output_tokens;
                agg.cache_read_tokens += rec.cache_read_tokens;
                agg.cache_creation_tokens += rec.cache_creation_tokens;
                agg.reasoning_tokens += rec.reasoning_tokens;
                agg.total_tokens += rec.total_tokens;
                agg.sum_ttft_ms += ttft_add;
                agg.ttft_count += ttft_cnt_add;
                agg.sum_generation_duration_ms += rec.generation_duration_ms;
                agg.sum_total_duration_ms += rec.total_duration_ms;
            })
            .or_insert_with(|| DailyStatAgg {
                request_count: 1,
                success_count: is_success,
                input_tokens: rec.input_tokens,
                output_tokens: rec.output_tokens,
                cache_read_tokens: rec.cache_read_tokens,
                cache_creation_tokens: rec.cache_creation_tokens,
                reasoning_tokens: rec.reasoning_tokens,
                total_tokens: rec.total_tokens,
                sum_ttft_ms: ttft_add,
                ttft_count: ttft_cnt_add,
                sum_generation_duration_ms: rec.generation_duration_ms,
                sum_total_duration_ms: rec.total_duration_ms,
            });
    }

    if aggs.is_empty() {
        return Ok(());
    }

    let mut qb: sqlx::QueryBuilder<'_, sqlx::Postgres> = sqlx::QueryBuilder::new(
        "INSERT INTO daily_model_stats ( \
            stat_date, model_type, project_id, provider_id, model_id, \
            request_count, success_count, input_tokens, output_tokens, \
            cache_read_tokens, cache_creation_tokens, reasoning_tokens, total_tokens, \
            sum_ttft_ms, ttft_count, sum_generation_duration_ms, sum_total_duration_ms, updated_at \
        ) ",
    );
    qb.push_values(aggs, |mut b, ((stat_date, mt, pid, provid, mid), agg)| {
        b.push_bind(stat_date)
            .push_bind(mt)
            .push_bind(pid)
            .push_bind(provid)
            .push_bind(mid)
            .push_bind(agg.request_count)
            .push_bind(agg.success_count)
            .push_bind(agg.input_tokens)
            .push_bind(agg.output_tokens)
            .push_bind(agg.cache_read_tokens)
            .push_bind(agg.cache_creation_tokens)
            .push_bind(agg.reasoning_tokens)
            .push_bind(agg.total_tokens)
            .push_bind(agg.sum_ttft_ms)
            .push_bind(agg.ttft_count)
            .push_bind(agg.sum_generation_duration_ms)
            .push_bind(agg.sum_total_duration_ms)
            .push("NOW()");
    });
    qb.push(
        " ON CONFLICT (stat_date, model_type, project_id, provider_id, model_id) \
        DO UPDATE SET \
            request_count = daily_model_stats.request_count + EXCLUDED.request_count, \
            success_count = daily_model_stats.success_count + EXCLUDED.success_count, \
            input_tokens = daily_model_stats.input_tokens + EXCLUDED.input_tokens, \
            output_tokens = daily_model_stats.output_tokens + EXCLUDED.output_tokens, \
            cache_read_tokens = daily_model_stats.cache_read_tokens + EXCLUDED.cache_read_tokens, \
            cache_creation_tokens = daily_model_stats.cache_creation_tokens + EXCLUDED.cache_creation_tokens, \
            reasoning_tokens = daily_model_stats.reasoning_tokens + EXCLUDED.reasoning_tokens, \
            total_tokens = daily_model_stats.total_tokens + EXCLUDED.total_tokens, \
            sum_ttft_ms = daily_model_stats.sum_ttft_ms + EXCLUDED.sum_ttft_ms, \
            ttft_count = daily_model_stats.ttft_count + EXCLUDED.ttft_count, \
            sum_generation_duration_ms = daily_model_stats.sum_generation_duration_ms + EXCLUDED.sum_generation_duration_ms, \
            sum_total_duration_ms = daily_model_stats.sum_total_duration_ms + EXCLUDED.sum_total_duration_ms, \
            updated_at = NOW()",
    );
    qb.build().execute(&mut **tx).await?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use chrono::Utc;

    use super::*;

    fn sample_record(
        status_code: i32,
        downstream_status_code: Option<i32>,
        interrupted: bool,
        error_message: Option<&str>,
    ) -> RequestLogRecord {
        let now = Utc::now();
        RequestLogRecord {
            request_uid: Uuid::new_v4(),
            parent_request_uid: None,
            attempt_index: 1,
            created_at: now,
            started_at: now,
            interrupted,
            raw_usage: None,
            catalog_snapshot: None,
            project_id: "prj_1".into(),
            call_model_id: "cml_1".into(),
            provider_id: "prv_1".into(),
            model_id: "mdl_1".into(),
            route_rule_id: None,
            model_type: "chat".into(),
            route_reason: None,
            is_stream: true,
            status_code,
            upstream_status_code: Some(status_code),
            upstream_outcome: Some("stream_error".into()),
            downstream_status_code,
            downstream_outcome: Some("error".into()),
            input_tokens: 0,
            output_tokens: 0,
            cache_read_tokens: 0,
            cache_read_reported: None,
            cache_creation_tokens: 0,
            reasoning_tokens: 0,
            extra_tokens: BTreeMap::new(),
            total_tokens: 0,
            ttft_ms: 0.0,
            first_token_observed: Some(false),
            total_duration_ms: 1.0,
            generation_duration_ms: 0.0,
            decode_tps: 0.0,
            e2e_tps: 0.0,
            gateway_overhead_ms: 0.0,
            routing_ms: 0.0,
            attempt_prep_ms: 0.0,
            upstream_header_ms: 0.0,
            finish_reason: None,
            reasoning_effort: None,
            token_source: "upstream_usage".into(),
            script_state: serde_json::json!({}),
            error_message: error_message.map(str::to_string),
            request_headers: None,
            request_body: None,
            response_body: None,
        }
    }

    #[test]
    fn error_payload_persists_for_interrupted_or_error_downstream_200_rows() {
        let cfg = DatabaseConfig {
            log_error_payload: true,
            log_full_payload: false,
            ..DatabaseConfig::default()
        };
        assert!(should_persist_error_payload(
            &cfg,
            &sample_record(200, Some(502), true, Some("upstream reset"))
        ));
        assert!(should_persist_error_payload(
            &cfg,
            &sample_record(200, Some(200), true, Some("client closed SSE stream early"))
        ));
        assert!(!should_persist_error_payload(
            &cfg,
            &sample_record(200, Some(200), false, Some("ignored"))
        ));
        assert!(!should_persist_error_payload(
            &cfg,
            &sample_record(200, Some(502), true, None)
        ));
    }
}

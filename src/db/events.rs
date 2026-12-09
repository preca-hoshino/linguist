//! Operational event persistence helpers.

use serde_json::Value;
use sqlx::PgPool;
use tracing::warn;

/// Records an operational lifecycle event into `system_events`.
pub async fn log_system_event(
    pool: &PgPool,
    event_type: &str,
    level: &str,
    message: &str,
    details: Value,
) {
    let res = sqlx::query(
        "INSERT INTO system_events (event_type, level, message, details) VALUES ($1, $2, $3, $4)",
    )
    .bind(event_type)
    .bind(level)
    .bind(message)
    .bind(details)
    .execute(pool)
    .await;

    if let Err(err) = res {
        warn!(event_type, error = %err, "failed to record system_events entry");
    }
}

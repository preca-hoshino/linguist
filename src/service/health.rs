//! Shared service, database, and Redis readiness query.

use axum::http::StatusCode;
use serde_json::{Value, json};

use crate::state::AppState;

/// Computes service, database, and Redis readiness payload for HTTP and MCP.
pub(crate) async fn query_healthz_value(state: &AppState) -> (StatusCode, Value) {
    let (db_ok, db_label) = if let Some(pool) = &state.db_pool {
        match sqlx::query("SELECT 1").execute(pool).await {
            Ok(_) => (true, "ok".to_string()),
            Err(err) => (false, format!("error: {err}")),
        }
    } else {
        (true, "disabled".to_string())
    };

    let (redis_ok, redis_label) = if let Some(redis) = &state.redis {
        match redis.ping().await {
            Ok(_) => (true, "ok".to_string()),
            Err(err) => (redis.fail_open(), format!("degraded: {err}")),
        }
    } else {
        (true, "disabled".to_string())
    };

    let overall_ok = db_ok && redis_ok;
    let status_code = if overall_ok {
        StatusCode::OK
    } else {
        StatusCode::SERVICE_UNAVAILABLE
    };
    let status_str = if overall_ok && !redis_label.starts_with("degraded") {
        "ok"
    } else {
        "degraded"
    };

    (
        status_code,
        json!({
            "status": status_str,
            "service": "linguist",
            "database": db_label,
            "redis": redis_label,
        }),
    )
}

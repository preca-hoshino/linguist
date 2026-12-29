//! Shared query normalization, Redis caching, serialization, and error mapping.

use axum::http::StatusCode;
use chrono::{DateTime, Utc};
use serde::Serialize;
use serde_json::Value;
use tracing::warn;

use crate::models::ModelType;
use crate::service::api_error::ApiError;
use crate::state::AppState;

/// Normalizes empty strings to `None`.
pub(super) fn clean_opt(val: Option<&str>) -> Option<&str> {
    val.map(str::trim).filter(|s| !s.is_empty())
}

/// Validates and normalizes an optional `model_type` query parameter.
///
/// Accepts `None`, empty strings, `"all"`, or one of the 5 canonical [`ModelType`] values.
pub(super) fn parse_model_type_filter(raw: Option<&str>) -> Result<Option<&'static str>, ApiError> {
    let Some(value) = clean_opt(raw) else {
        return Ok(None);
    };
    if value.eq_ignore_ascii_case("all") {
        return Ok(None);
    }
    ModelType::parse(value)
        .map(|mt| Some(mt.as_str()))
        .ok_or_else(|| {
            ApiError::with_message(
                StatusCode::BAD_REQUEST,
                "invalid_query",
                format!(
                    "unsupported model_type '{value}'; expected one of: all, chat, rerank, embedding, decision, image"
                ),
            )
        })
}

/// Parses a user-supplied log boundary without assuming a server timezone.
pub(super) fn parse_log_time(
    raw: Option<&str>,
    field: &str,
) -> Result<Option<DateTime<Utc>>, ApiError> {
    let Some(value) = clean_opt(raw) else {
        return Ok(None);
    };
    DateTime::parse_from_rfc3339(value)
        .map(|date| Some(date.with_timezone(&Utc)))
        .map_err(|_| {
            ApiError::with_message(
                StatusCode::BAD_REQUEST,
                "invalid_query",
                format!("{field} must be an RFC 3339 timestamp"),
            )
        })
}

/// Computes a short-TTL cache duration in seconds based on monitoring range.
pub(super) fn monitoring_cache_ttl(range: &str) -> u64 {
    match range {
        "1h" => 10,
        "6h" | "24h" => 30,
        _ => 60,
    }
}

/// Reads a cached JSON response from Redis when enabled (unless `bypass_cache`),
/// or computes, caches, and returns it as `serde_json::Value`.
pub(super) async fn cached_stats_value<T, F, Fut>(
    state: &AppState,
    subkey: &str,
    ttl_secs: u64,
    bypass_cache: bool,
    compute: F,
) -> Result<Value, ApiError>
where
    T: Serialize,
    F: FnOnce() -> Fut,
    Fut: std::future::Future<Output = anyhow::Result<T>>,
{
    let cache_key = state
        .redis
        .as_ref()
        .map(|r| r.key(&format!("sys:stats:{subkey}")));
    if !bypass_cache && let (Some(redis), Some(key)) = (&state.redis, &cache_key) {
        match redis.get_json::<Value>(key).await {
            Ok(Some(cached)) => return Ok(cached),
            Ok(None) => {}
            Err(err) => warn!(error = %err, "Redis stats cache read failed; querying PostgreSQL"),
        }
    }

    match compute().await {
        Ok(resp) => {
            let val = serde_json::to_value(&resp).map_err(|err| {
                ApiError::with_message(
                    StatusCode::INTERNAL_SERVER_ERROR,
                    "serialization_error",
                    err.to_string(),
                )
            })?;
            if let (Some(redis), Some(key)) = (&state.redis, &cache_key)
                && let Err(err) = redis.set_json_ex(key, &val, ttl_secs).await
            {
                warn!(error = %err, "Redis stats cache write failed");
            }
            Ok(val)
        }
        Err(err) => Err(db_api_error(&err)),
    }
}

/// Serializes any response DTO into `serde_json::Value`.
pub(super) fn to_api_value<T: Serialize>(resp: T) -> Result<Value, ApiError> {
    serde_json::to_value(resp).map_err(|err| {
        ApiError::with_message(
            StatusCode::INTERNAL_SERVER_ERROR,
            "serialization_error",
            err.to_string(),
        )
    })
}

/// Logs a database query failure and returns a safe, non-revealing `ApiError` (HTTP 500).
pub(super) fn db_api_error(err: &anyhow::Error) -> ApiError {
    tracing::error!(error = %err, "statistics database query failed");
    ApiError::with_message(
        StatusCode::INTERNAL_SERVER_ERROR,
        "internal_error",
        "Internal server error",
    )
}

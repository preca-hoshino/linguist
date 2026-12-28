//! Cloudflare Code Mode-inspired API MCP server (`search` + `execute`),
//! temporary token authentication, and admin management endpoints.

pub mod auth;
pub mod dispatcher;
mod errors;
pub mod operations;
pub mod protocol;
pub mod sandbox;
pub mod spec;
pub mod tools;

use std::collections::BTreeMap;
use std::sync::{Arc, Mutex};
use std::time::{SystemTime, UNIX_EPOCH};

use anyhow::Result;
use axum::extract::{DefaultBodyLimit, Extension, State};
use axum::http::{HeaderMap, HeaderName, HeaderValue, Method, StatusCode};
use axum::middleware::from_fn_with_state;
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use axum::{Json, Router};
use serde_json::{Value, json};
use sqlx::PgPool;
use tokio::sync::Semaphore;
use tower_http::cors::{Any, CorsLayer};

use crate::auth::session::AdminSession;
use crate::catalog::secrets::CatalogSecrets;
use crate::config::McpConfig;
use crate::db;
use crate::redis_store::RedisStore;
use crate::service::api_error::ApiError;
use crate::state::AppState;

use self::auth::{McpTokenStore, require_mcp_token};
use self::sandbox::McpSandboxPool;

/// Maximum JSON-RPC request body size accepted by `/mcp` (256 KiB).
const MAX_MCP_BODY_BYTES: usize = 256 * 1024;

/// One hourly bucket of in-memory MCP tool-call counters.
#[derive(Debug, Default, Clone, Copy)]
struct HourBucket {
    /// Number of tool calls.
    calls: u64,
    /// Number of failed tool calls.
    errors: u64,
    /// Number of empty search results.
    empty_searches: u64,
    /// Number of results trimmed by structural truncation.
    truncated: u64,
}

/// Mutable in-memory MCP tool-call metrics.
#[derive(Debug)]
struct MetricsState {
    /// Unix timestamp when the process started collecting metrics.
    started_at: i64,
    /// Total tool calls.
    total_calls: u64,
    /// Total failed tool calls.
    error_calls: u64,
    /// Total searches with zero results.
    empty_searches: u64,
    /// Total truncated results.
    truncated_calls: u64,
    /// Cumulative duration in milliseconds.
    total_duration_ms: u64,
    /// Cumulative serialized result bytes.
    total_result_bytes: u64,
    /// Counts by tool name.
    tool_counts: BTreeMap<String, u64>,
    /// Counts by operation or search label.
    operation_counts: BTreeMap<String, u64>,
    /// Counts by public error code.
    error_counts: BTreeMap<String, u64>,
    /// Rolling hourly buckets keyed by Unix hour.
    hourly: BTreeMap<i64, HourBucket>,
}

impl Default for MetricsState {
    fn default() -> Self {
        Self {
            started_at: now_secs(),
            total_calls: 0,
            error_calls: 0,
            empty_searches: 0,
            truncated_calls: 0,
            total_duration_ms: 0,
            total_result_bytes: 0,
            tool_counts: BTreeMap::new(),
            operation_counts: BTreeMap::new(),
            error_counts: BTreeMap::new(),
            hourly: BTreeMap::new(),
        }
    }
}

/// Process-local MCP call metrics exposed to the admin settings page.
#[derive(Debug, Default)]
pub struct McpMetrics {
    /// Protected counters.
    state: Mutex<MetricsState>,
}

impl McpMetrics {
    /// Creates empty call metrics.
    #[must_use]
    pub fn new() -> Self {
        Self {
            state: Mutex::new(MetricsState::default()),
        }
    }

    /// Records one completed tool call.
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn record(
        &self,
        tool: &str,
        operation: Option<&str>,
        duration_ms: u64,
        is_error: bool,
        empty_search: bool,
        truncated: bool,
        result_bytes: u64,
        error_code: Option<&str>,
    ) {
        let Ok(mut state) = self.state.lock() else {
            return;
        };
        let now = now_secs();
        let hour = now / 3600;
        state.total_calls = state.total_calls.saturating_add(1);
        state.total_duration_ms = state.total_duration_ms.saturating_add(duration_ms);
        state.total_result_bytes = state.total_result_bytes.saturating_add(result_bytes);
        *state.tool_counts.entry(tool.to_string()).or_insert(0) += 1;
        *state
            .operation_counts
            .entry(operation.unwrap_or(tool).to_string())
            .or_insert(0) += 1;
        if is_error {
            state.error_calls = state.error_calls.saturating_add(1);
            if let Some(code) = error_code {
                *state.error_counts.entry(code.to_string()).or_insert(0) += 1;
            }
        }
        if empty_search {
            state.empty_searches = state.empty_searches.saturating_add(1);
        }
        if truncated {
            state.truncated_calls = state.truncated_calls.saturating_add(1);
        }
        let bucket = state.hourly.entry(hour).or_default();
        bucket.calls = bucket.calls.saturating_add(1);
        if is_error {
            bucket.errors = bucket.errors.saturating_add(1);
        }
        if empty_search {
            bucket.empty_searches = bucket.empty_searches.saturating_add(1);
        }
        if truncated {
            bucket.truncated = bucket.truncated.saturating_add(1);
        }
        state.hourly.retain(|hour_key, _| *hour_key >= hour - 24);
    }

    /// Returns a JSON snapshot with summary, breakdowns, and the last 24 hourly buckets.
    #[must_use]
    pub fn snapshot(&self) -> Value {
        let Ok(state) = self.state.lock() else {
            return json!({});
        };
        let now_hour = now_secs() / 3600;
        let mut hourly = Vec::with_capacity(24);
        for offset in (0..24).rev() {
            let hour = now_hour - offset;
            let bucket = state.hourly.get(&hour).copied().unwrap_or_default();
            let label = chrono::DateTime::from_timestamp(hour * 3600, 0)
                .map_or_else(String::new, |time| {
                    time.format("%Y-%m-%dT%H:00:00Z").to_string()
                });
            hourly.push(json!({
                "hour": label,
                "calls": bucket.calls,
                "errors": bucket.errors,
                "emptySearches": bucket.empty_searches,
                "truncated": bucket.truncated,
            }));
        }
        let calls = state.total_calls;
        let error_rate = if calls == 0 {
            0.0
        } else {
            f64::from(u32::try_from(state.error_calls).unwrap_or(u32::MAX))
                / f64::from(u32::try_from(calls).unwrap_or(u32::MAX))
        };
        let empty_rate = if calls == 0 {
            0.0
        } else {
            f64::from(u32::try_from(state.empty_searches).unwrap_or(u32::MAX))
                / f64::from(u32::try_from(calls).unwrap_or(u32::MAX))
        };
        json!({
            "summary": {
                "calls": state.total_calls,
                "errors": state.error_calls,
                "errorRate": error_rate,
                "emptySearches": state.empty_searches,
                "emptySearchRate": empty_rate,
                "truncated": state.truncated_calls,
                "avgDurationMs": state.total_duration_ms.checked_div(calls).unwrap_or(0),
                "avgResultBytes": state.total_result_bytes.checked_div(calls).unwrap_or(0),
                "startedAt": state.started_at,
            },
            "tools": state.tool_counts,
            "operations": top_map(&state.operation_counts, 20),
            "errorsByCode": state.error_counts,
            "hourly": hourly,
        })
    }
}

/// Returns the current Unix timestamp in seconds.
fn now_secs() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |duration| {
            i64::try_from(duration.as_secs()).unwrap_or(i64::MAX)
        })
}

/// Keeps only the highest-count entries in a counter map.
fn top_map(map: &BTreeMap<String, u64>, limit: usize) -> BTreeMap<String, u64> {
    let mut entries = map.iter().collect::<Vec<_>>();
    entries.sort_by(|left, right| right.1.cmp(left.1).then_with(|| left.0.cmp(right.0)));
    entries
        .into_iter()
        .take(limit)
        .map(|(key, value)| (key.clone(), *value))
        .collect()
}

/// Shared MCP runtime holding config, temporary token store, and isolated Boa sandbox pool.
#[derive(Debug)]
pub struct McpRuntime {
    /// Active MCP configuration.
    config: Arc<McpConfig>,
    /// Temporary single-token store and rotation manager.
    auth: Arc<McpTokenStore>,
    /// Dedicated Boa JS/TS sandbox worker pool.
    sandbox: Arc<McpSandboxPool>,
    /// Application state snapshot used by typed in-process operations (MCP field is unset).
    state: AppState,
    /// One request concurrency budget shared by typed operations and Boa sandbox calls.
    operation_semaphore: Arc<Semaphore>,
    /// Process-local MCP tool-call metrics.
    metrics: McpMetrics,
}

impl McpRuntime {
    /// Initializes [`McpRuntime`] (token store + dedicated Boa sandbox worker pool).
    ///
    /// # Errors
    /// Returns an error if temporary token initialization against PostgreSQL fails.
    pub async fn init(
        config: McpConfig,
        state: AppState,
        db_pool: Option<PgPool>,
        secrets: Option<CatalogSecrets>,
        redis: Option<RedisStore>,
        main_handle: tokio::runtime::Handle,
    ) -> Result<Self> {
        let auth = Arc::new(McpTokenStore::init(&config, db_pool, secrets, redis).await?);
        let cfg = Arc::new(config);
        let operation_semaphore = Arc::new(Semaphore::new(cfg.max_concurrency.max(1)));
        let sandbox = Arc::new(McpSandboxPool::new(
            Arc::clone(&cfg),
            &state,
            &main_handle,
            Arc::clone(&operation_semaphore),
        ));
        Ok(Self {
            config: cfg,
            auth,
            sandbox,
            state,
            operation_semaphore,
            metrics: McpMetrics::new(),
        })
    }

    /// Creates a lightweight [`McpRuntime`] with an explicit static token (for tests).
    #[must_use]
    pub fn new_for_test(
        config: McpConfig,
        token: String,
        state: &AppState,
        main_handle: &tokio::runtime::Handle,
    ) -> Self {
        let auth = Arc::new(McpTokenStore::new_static(
            token,
            auth::McpTokenSource::Static,
        ));
        let cfg = Arc::new(config);
        let operation_semaphore = Arc::new(Semaphore::new(cfg.max_concurrency.max(1)));
        let sandbox = Arc::new(McpSandboxPool::new(
            Arc::clone(&cfg),
            state,
            main_handle,
            Arc::clone(&operation_semaphore),
        ));
        Self {
            config: cfg,
            auth,
            sandbox,
            state: state.clone(),
            operation_semaphore,
            metrics: McpMetrics::new(),
        }
    }

    /// Returns the MCP configuration.
    #[must_use]
    pub fn config(&self) -> &McpConfig {
        &self.config
    }

    /// Returns the temporary token store.
    #[must_use]
    pub fn auth(&self) -> &McpTokenStore {
        &self.auth
    }

    /// Returns the isolated Boa sandbox pool.
    #[must_use]
    pub fn sandbox(&self) -> &McpSandboxPool {
        &self.sandbox
    }

    /// Returns the captured application state for in-process MCP operations.
    #[must_use]
    pub fn app_state(&self) -> &AppState {
        &self.state
    }

    /// Returns process-local MCP tool-call metrics.
    #[must_use]
    pub fn metrics(&self) -> &McpMetrics {
        &self.metrics
    }

    /// Waits briefly for the shared read-operation concurrency budget.
    ///
    /// # Errors
    /// Returns an error when MCP concurrency is saturated or the semaphore is closed.
    pub async fn acquire_operation_permit(&self) -> Result<tokio::sync::OwnedSemaphorePermit> {
        tokio::time::timeout(
            std::time::Duration::from_millis(500),
            Arc::clone(&self.operation_semaphore).acquire_owned(),
        )
        .await
        .map_err(|_| anyhow::anyhow!("MCP sandbox is busy (concurrency limit reached)"))?
        .map_err(|_| anyhow::anyhow!("MCP sandbox semaphore closed"))
    }
}

/// Builds the Streamable HTTP MCP router protected by [`require_mcp_token`].
pub fn mcp_router(state: AppState, config: &McpConfig) -> Router<AppState> {
    let mount_path = config.normalized_path();
    let cors = CorsLayer::new()
        .allow_origin(Any)
        .allow_methods([Method::POST, Method::GET, Method::DELETE, Method::OPTIONS])
        .allow_headers([
            HeaderName::from_static("content-type"),
            HeaderName::from_static("accept"),
            HeaderName::from_static("authorization"),
            HeaderName::from_static("mcp-protocol-version"),
            HeaderName::from_static("mcp-session-id"),
        ])
        .expose_headers([HeaderName::from_static("mcp-protocol-version")]);

    Router::new()
        .route(
            &mount_path,
            post(protocol::post_handler)
                .get(protocol::method_not_allowed_handler)
                .delete(protocol::method_not_allowed_handler),
        )
        .layer(DefaultBodyLimit::max(MAX_MCP_BODY_BYTES))
        .route_layer(from_fn_with_state(state, require_mcp_token))
        .layer(cors)
}

/// Registers OIDC + CSRF protected admin endpoints for viewing and rotating the MCP token.
pub fn admin_router() -> Router<AppState> {
    Router::new()
        .route("/api/v1/mcp/info", get(get_mcp_info_handler))
        .route("/api/v1/mcp/metrics", get(get_mcp_metrics_handler))
        .route("/api/v1/mcp/token/rotate", post(rotate_mcp_token_handler))
}

/// Builds the `/api/v1/mcp/info` payload for HTTP and WebSocket RPC channels.
pub(crate) fn query_mcp_info_value(state: &AppState) -> Value {
    let cfg = &state.config.mcp;
    let limits = json!({
        "maxApiCalls": cfg.max_api_calls,
        "cpuTimeoutMs": cfg.cpu_timeout_ms,
        "wallTimeoutMs": cfg.wall_timeout_ms,
        "maxOutputChars": cfg.max_output_chars,
    });

    if let Some(mcp) = state.mcp.as_ref() {
        let snap = mcp.auth().snapshot();
        json!({
            "enabled": cfg.enabled,
            "path": cfg.normalized_path(),
            "authMode": "temporary_token",
            "tokenSource": snap.source,
            "canRotate": mcp.auth().can_rotate(),
            "token": snap.token,
            "tokenUpdatedAt": snap.updated_at,
            "readOnly": false,
            "redactSecrets": cfg.redact_secrets,
            "limits": limits,
        })
    } else {
        json!({
            "enabled": false,
            "path": cfg.normalized_path(),
            "authMode": "temporary_token",
            "tokenSource": null,
            "canRotate": false,
            "token": null,
            "tokenUpdatedAt": null,
            "readOnly": false,
            "redactSecrets": cfg.redact_secrets,
            "limits": limits,
        })
    }
}

/// Rotates the database-backed temporary MCP token and returns updated `McpInfo`.
///
/// # Errors
/// Returns [`ApiError`] if MCP is disabled, token is externally managed, or DB write fails.
pub(crate) async fn rotate_mcp_token_value(state: &AppState) -> Result<Value, ApiError> {
    let Some(mcp) = state.mcp.as_ref() else {
        return Err(ApiError::with_message(
            StatusCode::SERVICE_UNAVAILABLE,
            "mcp_disabled",
            "API MCP is not enabled",
        ));
    };
    if !mcp.auth().can_rotate() {
        return Err(ApiError::with_message(
            StatusCode::CONFLICT,
            "token_managed_externally",
            "Temporary MCP token is configured via environment or config.toml and cannot be rotated from the UI",
        ));
    }

    mcp.auth().rotate().await.map_err(|err| {
        ApiError::with_message(
            StatusCode::INTERNAL_SERVER_ERROR,
            "mcp_rotate_failed",
            err.to_string(),
        )
    })?;

    if let Some(pool) = state.db_pool.as_ref() {
        db::log_system_event(
            pool,
            "mcp_token_rotated",
            "info",
            "Rotated temporary MCP access token",
            json!({ "path": state.config.mcp.normalized_path() }),
        )
        .await;
    }

    Ok(query_mcp_info_value(state))
}

/// `GET /api/v1/mcp/metrics` handler returning process-local call metrics.
async fn get_mcp_metrics_handler(State(state): State<AppState>) -> Response {
    let snapshot = query_mcp_metrics_value(&state);
    let mut resp = Json(snapshot).into_response();
    resp.headers_mut().insert(
        axum::http::header::CACHE_CONTROL,
        HeaderValue::from_static("no-store"),
    );
    resp
}

/// Builds the process-local MCP call metrics payload for HTTP and WebSocket RPC channels.
pub(crate) fn query_mcp_metrics_value(state: &AppState) -> Value {
    state.mcp.as_ref().map_or_else(
        || McpMetrics::new().snapshot(),
        |mcp| mcp.metrics().snapshot(),
    )
}

/// `GET /api/v1/mcp/info` handler.
async fn get_mcp_info_handler(State(state): State<AppState>) -> Response {
    let mut resp = Json(query_mcp_info_value(&state)).into_response();
    resp.headers_mut().insert(
        axum::http::header::CACHE_CONTROL,
        HeaderValue::from_static("no-store"),
    );
    resp
}

/// `POST /api/v1/mcp/token/rotate` handler (CSRF-protected).
async fn rotate_mcp_token_handler(
    State(state): State<AppState>,
    Extension(session): Extension<AdminSession>,
    headers: HeaderMap,
) -> Response {
    if !crate::service::auth::verify_csrf(&session, &headers) {
        return ApiError::new(StatusCode::FORBIDDEN, "csrf_mismatch").into_response();
    }
    match rotate_mcp_token_value(&state).await {
        Ok(val) => {
            let mut resp = Json(val).into_response();
            resp.headers_mut().insert(
                axum::http::header::CACHE_CONTROL,
                HeaderValue::from_static("no-store"),
            );
            resp
        }
        Err(err) => err.into_response(),
    }
}

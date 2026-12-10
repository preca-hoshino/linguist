//! Cloudflare Code Mode-inspired API MCP server (`search` + `execute`),
//! temporary token authentication, and admin management endpoints.

pub mod auth;
pub mod dispatcher;
pub mod operations;
pub mod protocol;
pub mod sandbox;
pub mod spec;
pub mod tools;

use std::sync::Arc;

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
            "readOnly": cfg.read_only,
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
            "readOnly": cfg.read_only,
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

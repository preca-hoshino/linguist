//! Temporary single-token MCP authentication, AEAD persistence, and rotation.
//!
//! This module is intentionally isolated behind [`McpRequestContext`] and [`McpAccessPolicy`]
//! so future OAuth 2.1 or multi-token RBAC can replace it without touching protocol, spec,
//! sandbox, or dispatcher layers.

use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use anyhow::{Context, Result, anyhow, bail};
use arc_swap::ArcSwap;
use axum::Json;
use axum::extract::{Request, State};
use axum::http::{HeaderMap, HeaderValue, Method, StatusCode, Uri, header};
use axum::middleware::Next;
use axum::response::{IntoResponse, Response};
use chrono::{DateTime, Utc};
use futures::StreamExt;
use ring::rand::{SecureRandom, SystemRandom};
use serde::Serialize;
use serde_json::json;
use sqlx::{PgPool, Row};
use tokio::sync::Notify;
use tracing::{info, warn};

use crate::catalog::secrets::{CatalogSecrets, tokens_equal};
use crate::config::McpConfig;
use crate::redis_store::RedisStore;
use crate::state::AppState;

/// Prefix for generated temporary MCP tokens.
const MCP_TOKEN_PREFIX: &str = "lmcp_";

/// Minimum interval between DB fallback refreshes on token mismatch.
const DB_REFRESH_DEBOUNCE: Duration = Duration::from_secs(3);

/// Origin of the currently active temporary MCP token.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum McpTokenSource {
    /// Overridden via `LINGUIST_MCP_TOKEN` environment variable.
    Env,
    /// Overridden via `[mcp].token` in `config.toml`.
    Config,
    /// Auto-generated and AEAD-sealed in PostgreSQL `catalog_state`.
    Database,
    /// Ephemeral in-memory token used in tests without PostgreSQL.
    Static,
}

/// Snapshot of the active temporary MCP token and its metadata.
#[derive(Clone)]
pub struct McpTokenSnapshot {
    /// Plaintext temporary token.
    pub token: String,
    /// Source of the active token.
    pub source: McpTokenSource,
    /// Timestamp when the database-backed token was last initialized or rotated.
    pub updated_at: Option<DateTime<Utc>>,
}

impl std::fmt::Debug for McpTokenSnapshot {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("McpTokenSnapshot")
            .field("token", &"[REDACTED]")
            .field("source", &self.source)
            .field("updated_at", &self.updated_at)
            .finish()
    }
}

/// Authenticated identity for an incoming MCP request (extension point for future auth).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum McpAuthContext {
    /// Authenticated via the temporary single MCP access token.
    TemporaryToken,
}

/// Individual content categories that can be granted to Admin MCP.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u8)]
pub enum McpScope {
    /// Model catalog CRUD (`providers`, `provider-models`, `projects`, `project-models`, `routes`).
    ModelCatalog = 1 << 0,
    /// MCP gateway catalog CRUD (`mcp/servers`, `mcp/endpoints`, test/sync, rotate-key).
    McpCatalog = 1 << 1,
    /// Model telemetry (`stats/overview`, `stats/recent-requests`, `stats/monitoring/{traffic,performance,routing,errors}`).
    ModelTelemetry = 1 << 2,
    /// MCP telemetry (`stats/overview/mcp`, `stats/mcp-recent-requests`, `stats/monitoring/mcp/*`).
    McpTelemetry = 1 << 3,
    /// Core system, runtime, scripts & health (`healthz`, `scripts.logs`, `core/*`, `reliability`, `health/*`).
    CoreMonitoring = 1 << 4,
    /// Billing & cost analytics (`billing/*`, `stats/monitoring/{cost,core/cost,mcp/cost}`).
    Billing = 1 << 5,
}

/// Bitset of enabled [`McpScope`] values.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct McpScopeSet(u8);

impl McpScopeSet {
    /// Mask with all content scopes enabled.
    pub const ALL_MASK: u8 = (McpScope::ModelCatalog as u8)
        | (McpScope::McpCatalog as u8)
        | (McpScope::ModelTelemetry as u8)
        | (McpScope::McpTelemetry as u8)
        | (McpScope::CoreMonitoring as u8)
        | (McpScope::Billing as u8);

    /// Policy scope set allowing all six content domains.
    pub const ALL: Self = Self(Self::ALL_MASK);

    /// Empty scope set denying all content domains.
    pub const NONE: Self = Self(0);

    /// Builds a scope set from individual boolean flags.
    #[allow(clippy::fn_params_excessive_bools)]
    #[must_use]
    pub const fn from_flags(
        model_catalog: bool,
        mcp_catalog: bool,
        model_telemetry: bool,
        mcp_telemetry: bool,
        core_monitoring: bool,
        billing: bool,
    ) -> Self {
        let mut mask = 0u8;
        if model_catalog {
            mask |= McpScope::ModelCatalog as u8;
        }
        if mcp_catalog {
            mask |= McpScope::McpCatalog as u8;
        }
        if model_telemetry {
            mask |= McpScope::ModelTelemetry as u8;
        }
        if mcp_telemetry {
            mask |= McpScope::McpTelemetry as u8;
        }
        if core_monitoring {
            mask |= McpScope::CoreMonitoring as u8;
        }
        if billing {
            mask |= McpScope::Billing as u8;
        }
        Self(mask)
    }

    /// Returns `true` when `scope` is granted.
    #[must_use]
    pub const fn allows(self, scope: McpScope) -> bool {
        (self.0 & (scope as u8)) != 0
    }

    /// Returns `true` when any scope bit in `required_mask` is granted.
    #[must_use]
    pub const fn allows_any_mask(self, required_mask: u8) -> bool {
        (self.0 & required_mask) != 0
    }

    /// Builds a scope set from a raw bitmask.
    #[must_use]
    pub const fn from_mask(mask: u8) -> Self {
        Self(mask & Self::ALL_MASK)
    }

    /// Returns `true` when no scope bit is set.
    #[must_use]
    pub const fn is_empty(self) -> bool {
        self.0 == 0
    }
}

/// Effective per-request authorization policy enforced by the MCP dispatcher.
#[allow(clippy::struct_excessive_bools)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct McpAccessPolicy {
    /// Whether no write is permitted in any domain (derived convenience flag).
    pub read_only: bool,
    /// Whether destructive delete operations are permitted (still requires write access).
    pub allow_destructive: bool,
    /// Whether Boa JS sandbox Code Mode (`search({code})` / `execute({code})`) is enabled.
    pub allow_code_mode: bool,
    /// Domains with at least read access.
    pub scopes: McpScopeSet,
    /// Domains with write access.
    pub write_scopes: McpScopeSet,
    /// Domains allowed to read plaintext API keys / credentials.
    pub secret_read_scopes: McpScopeSet,
    /// Domains allowed to write or rotate API keys / credentials.
    pub secret_write_scopes: McpScopeSet,
}

impl McpAccessPolicy {
    /// Full-access policy across all domains and operations.
    #[must_use]
    pub const fn full_access(redact_secrets: bool) -> Self {
        Self {
            read_only: false,
            allow_destructive: true,
            allow_code_mode: true,
            scopes: McpScopeSet::ALL,
            write_scopes: McpScopeSet::ALL,
            secret_read_scopes: if redact_secrets {
                McpScopeSet::NONE
            } else {
                McpScopeSet::ALL
            },
            secret_write_scopes: McpScopeSet::ALL,
        }
    }

    /// Read-only policy across all content domains.
    #[must_use]
    pub const fn read_only_all(redact_secrets: bool) -> Self {
        Self {
            read_only: true,
            allow_destructive: false,
            allow_code_mode: true,
            scopes: McpScopeSet::ALL,
            write_scopes: McpScopeSet::NONE,
            secret_read_scopes: if redact_secrets {
                McpScopeSet::NONE
            } else {
                McpScopeSet::ALL
            },
            secret_write_scopes: McpScopeSet::NONE,
        }
    }

    /// Builds an effective policy from persisted Admin MCP settings.
    #[must_use]
    pub(crate) fn from_admin_settings(
        settings: &crate::mcp_gateway::admin_api::McpAdminSettingsDto,
        force_read_only: bool,
    ) -> Self {
        let mut read_mask = 0u8;
        let mut write_mask = 0u8;
        for (level, scope) in [
            (
                settings.model_catalog_access.as_str(),
                McpScope::ModelCatalog,
            ),
            (settings.mcp_catalog_access.as_str(), McpScope::McpCatalog),
            (
                settings.model_telemetry_access.as_str(),
                McpScope::ModelTelemetry,
            ),
            (
                settings.mcp_telemetry_access.as_str(),
                McpScope::McpTelemetry,
            ),
            (
                settings.core_monitoring_access.as_str(),
                McpScope::CoreMonitoring,
            ),
            (settings.billing_access.as_str(), McpScope::Billing),
        ] {
            match level {
                "off" => {}
                "read" => {
                    read_mask |= scope as u8;
                }
                _ => {
                    read_mask |= scope as u8;
                    write_mask |= scope as u8;
                }
            }
        }
        let mut secret_read_mask = 0u8;
        if settings.model_secret_read {
            secret_read_mask |= McpScope::ModelCatalog as u8;
        }
        if settings.mcp_secret_read {
            secret_read_mask |= McpScope::McpCatalog as u8;
        }
        let mut secret_write_mask = 0u8;
        if settings.model_secret_write {
            secret_write_mask |= McpScope::ModelCatalog as u8;
        }
        if settings.mcp_secret_write {
            secret_write_mask |= McpScope::McpCatalog as u8;
        }
        if force_read_only {
            write_mask = 0;
            secret_write_mask = 0;
        }
        Self {
            read_only: force_read_only || write_mask == 0,
            allow_destructive: settings.allow_destructive_operations && !force_read_only,
            allow_code_mode: settings.allow_code_mode,
            scopes: McpScopeSet::from_mask(read_mask),
            write_scopes: McpScopeSet::from_mask(write_mask),
            secret_read_scopes: McpScopeSet::from_mask(secret_read_mask),
            secret_write_scopes: McpScopeSet::from_mask(secret_write_mask),
        }
    }

    /// Returns `true` when a single content scope is allowed.
    #[must_use]
    pub const fn allows_scope(self, scope: McpScope) -> bool {
        self.scopes.allows(scope)
    }

    /// Returns `true` when secrets for this API path must be redacted in responses.
    #[must_use]
    pub fn redacts_secrets_for_path(self, path: &str) -> bool {
        if path.starts_with("/api/v1/catalog/") {
            !self.secret_read_scopes.allows(McpScope::ModelCatalog)
        } else if path.starts_with("/api/v1/mcp/") {
            !self.secret_read_scopes.allows(McpScope::McpCatalog)
        } else {
            false
        }
    }
}

/// Request-scoped MCP execution context injected by the auth middleware.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct McpRequestContext {
    /// Authenticated caller identity.
    pub auth: McpAuthContext,
    /// Effective access policy.
    pub policy: McpAccessPolicy,
}

/// Thread-safe store managing the temporary MCP token lifecycle and multi-instance sync.
#[derive(Debug)]
pub struct McpTokenStore {
    /// Lock-free active token snapshot.
    active: Arc<ArcSwap<McpTokenSnapshot>>,
    /// Optional PostgreSQL pool for persistence and rotation.
    db_pool: Option<PgPool>,
    /// Optional catalog AEAD secrets for sealing/opening the DB token.
    secrets: Option<CatalogSecrets>,
    /// Optional Redis store for Pub/Sub rotation broadcast.
    redis: Option<RedisStore>,
    /// Debounce timestamp for DB fallback reload on mismatch.
    last_db_refresh: Mutex<Option<Instant>>,
}

impl McpTokenStore {
    /// Creates an in-memory static token store (primarily for tests or DB-less dry runs).
    #[must_use]
    pub fn new_static(token: String, source: McpTokenSource) -> Self {
        Self {
            active: Arc::new(ArcSwap::from_pointee(McpTokenSnapshot {
                token,
                source,
                updated_at: None,
            })),
            db_pool: None,
            secrets: None,
            redis: None,
            last_db_refresh: Mutex::new(None),
        }
    }

    /// Initializes the temporary MCP token store from env, config, or PostgreSQL.
    ///
    /// # Errors
    /// Returns an error if PostgreSQL query/encryption fails during token initialization.
    pub async fn init(
        config: &McpConfig,
        db_pool: Option<PgPool>,
        secrets: Option<CatalogSecrets>,
        redis: Option<RedisStore>,
    ) -> Result<Self> {
        if let Ok(env_token) = std::env::var("LINGUIST_MCP_TOKEN") {
            let trimmed = env_token.trim();
            if !trimmed.is_empty() {
                return Ok(Self {
                    active: Arc::new(ArcSwap::from_pointee(McpTokenSnapshot {
                        token: trimmed.to_string(),
                        source: McpTokenSource::Env,
                        updated_at: None,
                    })),
                    db_pool,
                    secrets,
                    redis,
                    last_db_refresh: Mutex::new(None),
                });
            }
        }

        let cfg_token = config.token.trim();
        if !cfg_token.is_empty() {
            return Ok(Self {
                active: Arc::new(ArcSwap::from_pointee(McpTokenSnapshot {
                    token: cfg_token.to_string(),
                    source: McpTokenSource::Config,
                    updated_at: None,
                })),
                db_pool,
                secrets,
                redis,
                last_db_refresh: Mutex::new(None),
            });
        }

        if let (Some(pool), Some(sec)) = (&db_pool, &secrets) {
            let snapshot = load_or_init_db_token(pool, sec).await?;
            let active = Arc::new(ArcSwap::from_pointee(snapshot));

            if let Some(redis_store) = &redis
                && redis_store.pubsub_enabled()
            {
                let wake = Arc::new(Notify::new());
                tokio::spawn(subscribe_token_updates(
                    redis_store.clone(),
                    Arc::clone(&wake),
                ));
                tokio::spawn(reload_token_on_wake(
                    pool.clone(),
                    sec.clone(),
                    Arc::clone(&active),
                    wake,
                ));
            }

            return Ok(Self {
                active,
                db_pool,
                secrets,
                redis,
                last_db_refresh: Mutex::new(None),
            });
        }

        let generated = generate_mcp_token()?;
        Ok(Self::new_static(generated, McpTokenSource::Static))
    }

    /// Returns a snapshot of the active temporary token.
    #[must_use]
    pub fn snapshot(&self) -> Arc<McpTokenSnapshot> {
        self.active.load_full()
    }

    /// Returns `true` when the active token is database-managed and can be rotated via API.
    #[must_use]
    pub fn can_rotate(&self) -> bool {
        self.snapshot().source == McpTokenSource::Database
            && self.db_pool.is_some()
            && self.secrets.is_some()
    }

    /// Verifies `candidate` against the active token in constant time.
    ///
    /// For database-managed tokens, a mismatch triggers a debounced PostgreSQL re-read so
    /// rotations on another instance are picked up even when Redis Pub/Sub is disabled.
    pub async fn verify(&self, candidate: &str) -> bool {
        let snap = self.active.load();
        if tokens_equal(snap.token.as_bytes(), candidate.as_bytes()) {
            return true;
        }
        if snap.source != McpTokenSource::Database {
            return false;
        }
        let Some((pool, sec)) = self.db_pool.as_ref().zip(self.secrets.as_ref()) else {
            return false;
        };
        if !self.should_refresh_from_db() {
            return false;
        }
        match load_db_token_optional(pool, sec).await {
            Ok(Some(refreshed)) => {
                let matched = tokens_equal(refreshed.token.as_bytes(), candidate.as_bytes());
                self.active.store(Arc::new(refreshed));
                matched
            }
            Ok(None) => false,
            Err(err) => {
                warn!(error = %err, "failed to refresh MCP token from PostgreSQL");
                false
            }
        }
    }

    /// Generates, seals, persists, and broadcasts a new temporary MCP token.
    ///
    /// # Errors
    /// Returns an error if the token is externally managed or PostgreSQL write fails.
    pub async fn rotate(&self) -> Result<Arc<McpTokenSnapshot>> {
        if !self.can_rotate() {
            bail!("MCP token is externally managed and cannot be rotated via API");
        }
        let (Some(pool), Some(sec)) = (&self.db_pool, &self.secrets) else {
            bail!("PostgreSQL or CatalogSecrets unavailable for MCP token rotation");
        };

        let next_token = generate_mcp_token()?;
        let sealed = sec.seal_mcp_token(&next_token)?;
        let updated_at: DateTime<Utc> = sqlx::query_scalar(
            "UPDATE catalog_state \
             SET mcp_token_encrypted = $1, mcp_token_updated_at = NOW() \
             WHERE singleton \
             RETURNING mcp_token_updated_at",
        )
        .bind(&sealed)
        .fetch_one(pool)
        .await
        .context("failed to persist rotated MCP token")?;

        let snapshot = Arc::new(McpTokenSnapshot {
            token: next_token,
            source: McpTokenSource::Database,
            updated_at: Some(updated_at),
        });
        self.active.store(Arc::clone(&snapshot));

        if let Some(redis) = &self.redis
            && redis.pubsub_enabled()
            && let Err(err) = redis
                .publish(&mcp_token_channel(redis), &updated_at.to_rfc3339())
                .await
        {
            warn!(error = %err, "failed to publish MCP token rotation to Redis Pub/Sub");
        }

        info!("rotated temporary MCP access token");
        Ok(snapshot)
    }

    /// Checks and updates the DB refresh debounce timer.
    fn should_refresh_from_db(&self) -> bool {
        let Ok(mut guard) = self.last_db_refresh.lock() else {
            return false;
        };
        let now = Instant::now();
        if let Some(last) = *guard
            && now.duration_since(last) < DB_REFRESH_DEBOUNCE
        {
            return false;
        }
        *guard = Some(now);
        true
    }
}

/// Axum middleware enforcing the temporary MCP token (`Authorization: Bearer` or `?token=`).
pub(super) async fn require_mcp_token(
    State(state): State<AppState>,
    mut request: Request,
    next: Next,
) -> Response {
    if request.method() == Method::OPTIONS {
        return next.run(request).await;
    }

    let Some(mcp) = state.mcp.as_ref() else {
        return (
            StatusCode::NOT_FOUND,
            Json(json!({ "error": "mcp_disabled" })),
        )
            .into_response();
    };

    let candidate = extract_mcp_token(request.headers(), request.uri());
    let authorized = match candidate.as_deref() {
        Some(token) if !token.is_empty() => mcp.auth().verify(token).await,
        _ => false,
    };

    if !authorized {
        let mut resp = (
            StatusCode::UNAUTHORIZED,
            Json(json!({
                "error": "unauthorized",
                "message": "Missing or invalid MCP token",
            })),
        )
            .into_response();
        resp.headers_mut()
            .insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
        resp.headers_mut().insert(
            header::WWW_AUTHENTICATE,
            HeaderValue::from_static("Bearer realm=\"linguist-mcp\""),
        );
        return resp;
    }

    let policy = if let Some(pool) = state.db_pool.as_ref()
        && let Ok(settings) = crate::mcp_gateway::admin_api::load_admin_settings_dto(pool).await
    {
        McpAccessPolicy::from_admin_settings(&settings, false)
    } else {
        McpAccessPolicy::full_access(state.config.mcp.redact_secrets)
    };

    request.extensions_mut().insert(McpRequestContext {
        auth: McpAuthContext::TemporaryToken,
        policy,
    });
    next.run(request).await
}

/// Extracts a temporary MCP token from `Authorization: Bearer <token>` or `?token=<token>`.
#[must_use]
pub fn extract_mcp_token(headers: &HeaderMap, uri: &Uri) -> Option<String> {
    if let Some(raw_auth) = headers
        .get(header::AUTHORIZATION)
        .and_then(|v| v.to_str().ok())
    {
        let trimmed = raw_auth.trim();
        if trimmed.len() > 7 && trimmed[..7].eq_ignore_ascii_case("bearer ") {
            let tok = trimmed[7..].trim();
            if !tok.is_empty() {
                return Some(tok.to_string());
            }
        }
    }

    let query = uri.query()?;
    for pair in query.split('&') {
        let (key, val) = pair.split_once('=').unwrap_or((pair, ""));
        if key == "token" {
            let decoded = percent_decode(val);
            let trimmed = decoded.trim();
            if !trimmed.is_empty() {
                return Some(trimmed.to_string());
            }
        }
    }
    None
}

/// Generates a cryptographically random `lmcp_` token (256-bit entropy, URL-safe Base64).
///
/// # Errors
/// Returns an error if the OS CSPRNG fails.
pub fn generate_mcp_token() -> Result<String> {
    let mut bytes = [0u8; 32];
    SystemRandom::new()
        .fill(&mut bytes)
        .map_err(|_| anyhow!("failed to generate random MCP token"))?;
    Ok(format!("{MCP_TOKEN_PREFIX}{}", base64url_no_pad(&bytes)))
}

/// Returns the Redis Pub/Sub channel name for MCP token rotation notifications.
fn mcp_token_channel(redis: &RedisStore) -> String {
    redis.key("sys:mcp_token_rev")
}

/// Loads the sealed MCP token from `catalog_state`, or atomically initializes one if `NULL`.
async fn load_or_init_db_token(
    pool: &PgPool,
    secrets: &CatalogSecrets,
) -> Result<McpTokenSnapshot> {
    if let Some(existing) = load_db_token_optional(pool, secrets).await? {
        return Ok(existing);
    }

    let candidate = generate_mcp_token()?;
    let sealed = secrets.seal_mcp_token(&candidate)?;
    let _ = sqlx::query(
        "UPDATE catalog_state \
         SET mcp_token_encrypted = $1, mcp_token_updated_at = NOW() \
         WHERE singleton AND mcp_token_encrypted IS NULL",
    )
    .bind(&sealed)
    .execute(pool)
    .await
    .context("failed to initialize MCP token in catalog_state")?;

    load_db_token_optional(pool, secrets)
        .await?
        .ok_or_else(|| anyhow!("catalog_state singleton row missing after MCP token init"))
}

/// Reads and decrypts the sealed MCP token from `catalog_state`, returning `None` if unset.
async fn load_db_token_optional(
    pool: &PgPool,
    secrets: &CatalogSecrets,
) -> Result<Option<McpTokenSnapshot>> {
    let row = sqlx::query(
        "SELECT mcp_token_encrypted, mcp_token_updated_at FROM catalog_state WHERE singleton",
    )
    .fetch_optional(pool)
    .await
    .context("failed to query MCP token from catalog_state")?;

    let Some(row) = row else {
        return Ok(None);
    };
    let encrypted: Option<Vec<u8>> = row
        .try_get("mcp_token_encrypted")
        .context("missing mcp_token_encrypted column")?;
    let updated_at: Option<DateTime<Utc>> = row
        .try_get("mcp_token_updated_at")
        .context("missing mcp_token_updated_at column")?;

    let Some(blob) = encrypted else {
        return Ok(None);
    };
    let token = secrets.open_mcp_token(&blob)?;
    Ok(Some(McpTokenSnapshot {
        token,
        source: McpTokenSource::Database,
        updated_at,
    }))
}

/// Subscribes to Redis Pub/Sub MCP token rotation notifications.
async fn subscribe_token_updates(redis: RedisStore, wake: Arc<Notify>) {
    let channel = mcp_token_channel(&redis);
    loop {
        match redis.subscribe(&channel).await {
            Ok(mut pubsub) => {
                info!(%channel, "subscribed to Redis MCP token channel");
                let mut stream = pubsub.on_message();
                while let Some(_msg) = stream.next().await {
                    wake.notify_one();
                }
                warn!(%channel, "Redis MCP token Pub/Sub stream ended; reconnecting");
            }
            Err(err) => {
                warn!(%channel, error = %err, "Redis MCP token Pub/Sub subscribe failed; retrying");
            }
        }
        tokio::time::sleep(Duration::from_secs(5)).await;
    }
}

/// Reloads the sealed MCP token from PostgreSQL whenever a Pub/Sub notification arrives.
async fn reload_token_on_wake(
    pool: PgPool,
    secrets: CatalogSecrets,
    active: Arc<ArcSwap<McpTokenSnapshot>>,
    wake: Arc<Notify>,
) {
    loop {
        wake.notified().await;
        match load_db_token_optional(&pool, &secrets).await {
            Ok(Some(snapshot)) => {
                active.store(Arc::new(snapshot));
            }
            Ok(None) => {}
            Err(err) => {
                warn!(error = %err, "failed to reload MCP token on Redis notification");
            }
        }
    }
}

/// Encodes `input` as RFC 4648 URL-safe Base64 without padding.
fn base64url_no_pad(input: &[u8]) -> String {
    const TABLE: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789-_";
    let mut out = String::with_capacity(input.len().div_ceil(3) * 4);
    let mut i = 0;
    while i < input.len() {
        let b0 = input[i];
        let b1 = input.get(i + 1).copied().unwrap_or(0);
        let b2 = input.get(i + 2).copied().unwrap_or(0);
        let rem = input.len() - i;

        out.push(char::from(TABLE[usize::from(b0 >> 2)]));
        out.push(char::from(
            TABLE[usize::from(((b0 & 0x03) << 4) | (b1 >> 4))],
        ));
        if rem > 1 {
            out.push(char::from(
                TABLE[usize::from(((b1 & 0x0f) << 2) | (b2 >> 6))],
            ));
        }
        if rem > 2 {
            out.push(char::from(TABLE[usize::from(b2 & 0x3f)]));
        }
        i += 3;
    }
    out
}

/// Minimal URL query percent-decoder for extracting `?token=...`.
fn percent_decode(raw: &str) -> String {
    let bytes = raw.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%'
            && i + 2 < bytes.len()
            && let (Some(h), Some(l)) = (from_hex(bytes[i + 1]), from_hex(bytes[i + 2]))
        {
            out.push((h << 4) | l);
            i += 3;
            continue;
        }
        if bytes[i] == b'+' {
            out.push(b' ');
        } else {
            out.push(bytes[i]);
        }
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// Decodes one ASCII hex digit.
const fn from_hex(byte: u8) -> Option<u8> {
    match byte {
        b'0'..=b'9' => Some(byte - b'0'),
        b'a'..=b'f' => Some(byte - b'a' + 10),
        b'A'..=b'F' => Some(byte - b'A' + 10),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::expect_used)]
    use super::*;

    #[test]
    fn generated_token_has_prefix_and_url_safe_chars() {
        let tok = generate_mcp_token().expect("token generation should succeed");
        assert!(tok.starts_with(MCP_TOKEN_PREFIX));
        assert_eq!(tok.len(), MCP_TOKEN_PREFIX.len() + 43);
        assert!(
            tok[MCP_TOKEN_PREFIX.len()..]
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
        );
    }

    #[test]
    fn extract_token_prefers_bearer_over_query() {
        let mut headers = HeaderMap::new();
        headers.insert(
            header::AUTHORIZATION,
            HeaderValue::from_static("Bearer lmcp_header_token"),
        );
        let uri: Uri = "/mcp?token=lmcp_query_token".parse().expect("valid uri");
        assert_eq!(
            extract_mcp_token(&headers, &uri).as_deref(),
            Some("lmcp_header_token")
        );

        let empty_headers = HeaderMap::new();
        assert_eq!(
            extract_mcp_token(&empty_headers, &uri).as_deref(),
            Some("lmcp_query_token")
        );
    }
}

//! Shared application state passed across Axum proxy and telemetry handlers.

use std::sync::Arc;
use std::time::Duration;

use anyhow::{Context, Result};
use arc_swap::ArcSwap;
use sqlx::PgPool;

use crate::auth::oidc::OidcClient;
use crate::catalog::RuntimeCatalog;
use crate::config::AppConfig;
use crate::db::LogWriterHandle;
use crate::mcp::McpRuntime;
use crate::metrics_cache::MetricsCache;
use crate::models::RequestLogRecord;
use crate::realtime::RealtimeHub;
use crate::redis_store::RedisStore;
use crate::runtime_metrics::RuntimeMetrics;
use crate::script_engine::ScriptEngine;

/// Thread-safe shared state for Linguist HTTP handlers.
#[derive(Debug, Clone)]
pub struct AppState {
    /// Per-probe capture. A verdict is attached before billing and persistence.
    pub(crate) probe_record: Option<Arc<std::sync::Mutex<Option<RequestLogRecord>>>>,
    /// Loaded TOML configuration.
    pub config: AppConfig,
    /// Lock-free hot-swappable configuration catalog.
    pub catalog: Arc<ArcSwap<RuntimeCatalog>>,
    /// Sliding window metrics cache for Stage ③ candidate selection.
    pub metrics: MetricsCache,
    /// Sandboxed TS/JS script engine.
    pub engine: ScriptEngine,
    /// Pooled upstream HTTP client.
    pub http_client: reqwest::Client,
    /// Optional PostgreSQL pool (used by stats API and `/healthz`).
    pub db_pool: Option<PgPool>,
    /// Optional async log writer handle.
    pub log_writer: Option<LogWriterHandle>,
    /// Optional async MCP gateway log writer handle.
    pub mcp_log_writer: Option<crate::mcp_gateway::McpLogWriterHandle>,
    /// OIDC client and validated admin identity configuration.
    pub oidc: Option<OidcClient>,
    /// Optional Redis store for caching, sessions, and multi-instance coordination.
    pub redis: Option<RedisStore>,
    /// In-process runtime telemetry & HTTP byte/request counters.
    pub runtime: Arc<RuntimeMetrics>,
    /// Real-time event hub for WebSocket subscriptions and graceful connection shutdown.
    pub realtime: Arc<RealtimeHub>,
    /// Optional API MCP runtime (Streamable HTTP + isolated Boa sandbox).
    pub mcp: Option<Arc<McpRuntime>>,
}

impl AppState {
    /// Constructs a new `AppState` with a tuned pooled `reqwest::Client`.
    ///
    /// # Errors
    /// Returns an error if the HTTP client fails to initialize.
    pub fn new(
        config: AppConfig,
        catalog: Arc<ArcSwap<RuntimeCatalog>>,
        metrics: MetricsCache,
        engine: ScriptEngine,
        db_pool: Option<PgPool>,
        log_writer: Option<LogWriterHandle>,
    ) -> Result<Self> {
        let timeout = Duration::from_secs(config.server.upstream_timeout_secs.max(5));
        let http_client = reqwest::Client::builder()
            .connect_timeout(timeout)
            .read_timeout(timeout)
            .pool_max_idle_per_host(64)
            .build()
            .context("failed to build upstream reqwest HTTP client")?;

        Ok(Self {
            probe_record: None,
            config,
            catalog,
            metrics,
            engine,
            http_client,
            db_pool,
            log_writer,
            mcp_log_writer: None,
            oidc: None,
            redis: None,
            runtime: Arc::new(RuntimeMetrics::new()),
            realtime: RealtimeHub::new(),
            mcp: None,
        })
    }

    /// Configures OIDC authentication and admin session verification.
    #[must_use]
    pub fn with_oidc(mut self, oidc: OidcClient) -> Self {
        self.oidc = Some(oidc);
        self
    }

    /// Configures optional Redis integration.
    #[must_use]
    pub fn with_redis(mut self, redis: Option<RedisStore>) -> Self {
        self.redis = redis;
        self
    }

    /// Configures a shared [`RealtimeHub`] instance.
    #[must_use]
    pub fn with_realtime(mut self, realtime: Arc<RealtimeHub>) -> Self {
        self.realtime = realtime;
        self
    }

    /// Configures the optional [`McpRuntime`] instance.
    #[must_use]
    pub fn with_mcp(mut self, mcp: Option<Arc<McpRuntime>>) -> Self {
        self.mcp = mcp;
        self
    }

    /// Configures the optional [`crate::mcp_gateway::McpLogWriterHandle`] instance.
    #[must_use]
    pub fn with_mcp_log_writer(
        mut self,
        writer: Option<crate::mcp_gateway::McpLogWriterHandle>,
    ) -> Self {
        self.mcp_log_writer = writer;
        self
    }

    /// Emits a finalized telemetry record to PostgreSQL if DB logging is active.
    pub fn emit_log(&self, record: RequestLogRecord) {
        if let Some(slot) = &self.probe_record {
            if let Ok(mut slot) = slot.lock() {
                *slot = Some(record);
            }
            return;
        }
        if let Some(writer) = &self.log_writer {
            writer.send(record);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::{MetricsConfig, ScriptEngineConfig};

    #[test]
    fn app_state_initializes_http_client_with_system_and_webpki_roots() {
        let state = AppState::new(
            AppConfig::default(),
            Arc::new(ArcSwap::from_pointee(RuntimeCatalog::default())),
            MetricsCache::new(&MetricsConfig::default()),
            ScriptEngine::new(ScriptEngineConfig::default()),
            None,
            None,
        );
        assert!(state.is_ok());
    }
}

//! Server, database, Redis, script runtime, metrics, billing, and UI configuration.

use serde::{Deserialize, Serialize};

/// Optional display currency for cost reports; accounting always uses the price currency.
#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct BillingConfig {
    /// Three-letter currency code; absent means original currencies only.
    pub display_currency: Option<String>,
}

/// HTTP server bind and upstream timeout settings.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct ServerConfig {
    /// Bind host address.
    pub host: String,
    /// Bind TCP port.
    pub port: u16,
    /// Upstream connection/read inactivity timeout; also the total deadline for non-streaming requests.
    pub upstream_timeout_secs: u64,
    /// Graceful shutdown drain window in seconds for in-flight SSE streams and async logs.
    pub graceful_shutdown_secs: u64,
}

impl Default for ServerConfig {
    fn default() -> Self {
        Self {
            host: "127.0.0.1".to_string(),
            port: 9527,
            upstream_timeout_secs: 600,
            graceful_shutdown_secs: 60,
        }
    }
}

/// PostgreSQL connection and telemetry settings.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct DatabaseConfig {
    /// PostgreSQL connection string.
    pub url: String,
    /// Maximum connection pool size.
    pub max_connections: u32,
    /// Whether to persist request/response payloads when upstream fails (status >= 400).
    pub log_error_payload: bool,
    /// Whether to persist full payloads for all requests.
    pub log_full_payload: bool,
}

impl Default for DatabaseConfig {
    fn default() -> Self {
        Self {
            url: "postgres://linguist:password@127.0.0.1:5432/linguist".to_string(),
            max_connections: 10,
            log_error_payload: true,
            log_full_payload: false,
        }
    }
}

/// Optional Redis connection, key namespace, and degradation settings.
#[derive(Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct RedisConfig {
    /// Whether Redis integration is enabled.
    pub enabled: bool,
    /// Redis connection URL (`redis://...` or `rediss://...`).
    pub url: String,
    /// Key prefix namespace for all Linguist keys in Redis.
    pub key_prefix: String,
    /// Connection establishment timeout in milliseconds.
    pub connect_timeout_ms: u64,
    /// Per-command execution timeout in milliseconds.
    pub command_timeout_ms: u64,
    /// Whether to degrade gracefully to local/PostgreSQL behavior when Redis is unavailable.
    pub fail_open: bool,
    /// Whether to subscribe/publish catalog revision updates via Redis Pub/Sub.
    pub pubsub_enabled: bool,
}

impl std::fmt::Debug for RedisConfig {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("RedisConfig")
            .field("enabled", &self.enabled)
            .field("url", &"[REDACTED]")
            .field("key_prefix", &self.key_prefix)
            .field("connect_timeout_ms", &self.connect_timeout_ms)
            .field("command_timeout_ms", &self.command_timeout_ms)
            .field("fail_open", &self.fail_open)
            .field("pubsub_enabled", &self.pubsub_enabled)
            .finish()
    }
}

impl Default for RedisConfig {
    fn default() -> Self {
        Self {
            enabled: false,
            url: "redis://127.0.0.1:6379/0".to_string(),
            key_prefix: "linguist".to_string(),
            connect_timeout_ms: 1500,
            command_timeout_ms: 200,
            fail_open: true,
            pubsub_enabled: true,
        }
    }
}

/// TS/JS script sandbox constraints, outbound HTTP limits, and automatic fallback triggers.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct ScriptEngineConfig {
    /// Maximum CPU execution time per script invocation in milliseconds.
    pub timeout_ms: u64,
    /// Maximum buffer/memory limit in megabytes.
    pub memory_limit_mb: u64,
    /// HTTP status codes before first byte that trigger fallback retry.
    pub fallback_status_codes: Vec<u16>,
    /// Maximum total network IO timeout per `linguist.http` call in hot request stages (ms).
    pub net_timeout_ms: u64,
    /// Maximum total network IO timeout per `linguist.http` call in async billing stage (ms).
    pub billing_net_timeout_ms: u64,
    /// Maximum `linguist.http` calls allowed per request script stage.
    pub max_http_calls_per_stage: usize,
    /// Maximum `linguist.http` calls allowed per async billing evaluation.
    pub max_http_calls_billing: usize,
    /// Whether scripts may contact private/loopback/link-local IP addresses.
    pub allow_private_network: bool,
    /// Explicit hostnames or IPs allowed even when `allow_private_network` is false.
    pub allowed_hosts: Vec<String>,
}

impl Default for ScriptEngineConfig {
    fn default() -> Self {
        Self {
            timeout_ms: 50,
            memory_limit_mb: 32,
            fallback_status_codes: vec![429, 500, 502, 503, 504],
            net_timeout_ms: 2500,
            billing_net_timeout_ms: 5000,
            max_http_calls_per_stage: 3,
            max_http_calls_billing: 5,
            allow_private_network: false,
            allowed_hosts: Vec::new(),
        }
    }
}

/// Real-time sliding window metrics configuration.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct MetricsConfig {
    /// Sliding window length in minutes.
    pub sliding_window_minutes: u64,
    /// Days of historical logs to warm up on startup from PostgreSQL.
    pub warmup_days_from_db: u32,
}

impl Default for MetricsConfig {
    fn default() -> Self {
        Self {
            sliding_window_minutes: 60,
            warmup_days_from_db: 7,
        }
    }
}

/// Frontend presentation preferences.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct UiConfig {
    /// Browser and header title.
    pub title: String,
    /// Display timezone identifier.
    pub timezone: String,
    /// Default chart range in days.
    pub default_days_range: u32,
    /// Minimum sample count required to show on leaderboard.
    pub leaderboard_min_requests: u64,
}

impl Default for UiConfig {
    fn default() -> Self {
        Self {
            title: "Linguist Gateway & Telemetry".to_string(),
            timezone: "Asia/Shanghai".to_string(),
            default_days_range: 30,
            leaderboard_min_requests: 5,
        }
    }
}

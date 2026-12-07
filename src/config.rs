//! Configuration structures and loader for `config.toml`.

use std::fs;
use std::path::{Path, PathBuf};

use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};

/// Top-level Linguist application configuration loaded from `config.toml`.
#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct AppConfig {
    /// HTTP server settings.
    pub server: ServerConfig,
    /// PostgreSQL logging and telemetry settings.
    pub database: DatabaseConfig,
    /// Optional Redis cache, session, and multi-instance coordination settings.
    pub redis: RedisConfig,
    /// Script engine sandbox limits, network controls, and retry status codes.
    pub script_engine: ScriptEngineConfig,
    /// In-memory sliding window speed cache settings.
    pub metrics: MetricsConfig,
    /// Read-only dashboard presentation settings.
    pub ui: UiConfig,
    /// Optional expense display settings.
    pub billing: BillingConfig,
    /// OIDC authentication settings for the admin console and telemetry dashboard.
    pub oidc: OidcConfig,
    /// WebSocket real-time synchronization settings.
    pub ws: WsConfig,
    /// API MCP (Model Context Protocol) server and sandbox settings.
    pub mcp: McpConfig,
}

/// API MCP (Model Context Protocol) server, temporary token auth, and Boa sandbox settings.
#[derive(Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct McpConfig {
    /// Whether the API MCP Streamable HTTP endpoint is enabled.
    pub enabled: bool,
    /// HTTP mount path for the MCP endpoint (must start with `/`).
    pub path: String,
    /// Optional static temporary MCP token (empty = auto-generated and sealed in PostgreSQL).
    pub token: String,
    /// Whether MCP API execution is restricted to read-only operations.
    pub read_only: bool,
    /// Whether sensitive `apiKey` fields are redacted in MCP responses.
    pub redact_secrets: bool,
    /// Number of dedicated Boa sandbox worker threads.
    pub workers: usize,
    /// Maximum concurrent MCP tool executions.
    pub max_concurrency: usize,
    /// Pure JS CPU timeout per tool call in milliseconds.
    pub cpu_timeout_ms: u64,
    /// Total wall-clock timeout per tool call in milliseconds (including awaited API calls).
    pub wall_timeout_ms: u64,
    /// Maximum Boa VM buffer memory limit in MiB.
    pub memory_limit_mb: u64,
    /// Maximum loop iterations per tool call.
    pub loop_iteration_limit: u64,
    /// Maximum `linguist.request()` calls permitted per `execute` invocation.
    pub max_api_calls: usize,
    /// Maximum JS/TS `code` payload size in bytes.
    pub max_code_bytes: usize,
    /// Maximum formatted output length in characters before truncation.
    pub max_output_chars: usize,
}

impl std::fmt::Debug for McpConfig {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let token_label = if self.token.trim().is_empty() {
            ""
        } else {
            "[REDACTED]"
        };
        f.debug_struct("McpConfig")
            .field("enabled", &self.enabled)
            .field("path", &self.path)
            .field("token", &token_label)
            .field("read_only", &self.read_only)
            .field("redact_secrets", &self.redact_secrets)
            .field("workers", &self.workers)
            .field("max_concurrency", &self.max_concurrency)
            .field("cpu_timeout_ms", &self.cpu_timeout_ms)
            .field("wall_timeout_ms", &self.wall_timeout_ms)
            .field("memory_limit_mb", &self.memory_limit_mb)
            .field("loop_iteration_limit", &self.loop_iteration_limit)
            .field("max_api_calls", &self.max_api_calls)
            .field("max_code_bytes", &self.max_code_bytes)
            .field("max_output_chars", &self.max_output_chars)
            .finish()
    }
}

impl Default for McpConfig {
    fn default() -> Self {
        Self {
            enabled: true,
            path: "/mcp".to_string(),
            token: String::new(),
            read_only: false,
            redact_secrets: true,
            workers: 2,
            max_concurrency: 8,
            cpu_timeout_ms: 1000,
            wall_timeout_ms: 15_000,
            memory_limit_mb: 64,
            loop_iteration_limit: 200_000,
            max_api_calls: 30,
            max_code_bytes: 64 * 1024,
            max_output_chars: 40_000,
        }
    }
}

impl McpConfig {
    /// Returns the normalized HTTP mount path (leading `/`, no trailing `/` unless root).
    #[must_use]
    pub fn normalized_path(&self) -> String {
        let trimmed = self.path.trim();
        if trimmed.is_empty() || trimmed == "/" {
            return "/mcp".to_string();
        }
        let with_leading = if trimmed.starts_with('/') {
            trimmed.to_string()
        } else {
            format!("/{trimmed}")
        };
        let stripped = with_leading.trim_end_matches('/');
        if stripped.is_empty() {
            "/mcp".to_string()
        } else {
            stripped.to_string()
        }
    }
}

/// WebSocket real-time synchronization limits and push throttling settings.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct WsConfig {
    /// Maximum concurrent authenticated WebSocket connections.
    pub max_connections: usize,
    /// Maximum active topic subscriptions per WebSocket connection.
    pub max_subscriptions_per_conn: usize,
    /// Maximum inbound WebSocket message payload size in bytes.
    pub max_message_bytes: usize,
    /// Bounded outbound message queue size per connection.
    pub outbound_queue_size: usize,
    /// Server-suggested heartbeat interval in seconds.
    pub heartbeat_interval_secs: u64,
    /// Idle timeout in seconds before closing silent WebSocket connections.
    pub idle_timeout_secs: u64,
    /// Minimum interval in milliseconds between `stats.recentRequests` pushes.
    pub logs_push_min_interval_ms: u64,
    /// Minimum interval in milliseconds between aggregated stats/monitoring pushes.
    pub stats_push_min_interval_ms: u64,
}

impl Default for WsConfig {
    fn default() -> Self {
        Self {
            max_connections: 64,
            max_subscriptions_per_conn: 32,
            max_message_bytes: 2 * 1024 * 1024,
            outbound_queue_size: 128,
            heartbeat_interval_secs: 20,
            idle_timeout_secs: 60,
            logs_push_min_interval_ms: 1000,
            stats_push_min_interval_ms: 2000,
        }
    }
}

/// OIDC provider and client settings for admin authentication.
#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct OidcConfig {
    /// OIDC issuer URL (must match the discovery document `issuer`).
    pub issuer: String,
    /// OAuth2/OIDC client ID registered with the identity provider.
    pub client_id: String,
    /// External callback URL registered with the identity provider.
    pub redirect_uri: String,
    /// Path to the file containing only the OIDC client secret.
    pub client_secret_file: PathBuf,
}

/// Validated OIDC runtime configuration required by `serve`.
#[derive(Clone)]
pub struct ValidatedOidcConfig {
    /// Normalized issuer URL (trimmed of trailing whitespace).
    pub issuer: String,
    /// OAuth2/OIDC client ID.
    pub client_id: String,
    /// External callback URL.
    pub redirect_uri: String,
    /// Whether the redirect URI uses HTTPS (controls `Secure` cookie attribute).
    pub secure_cookies: bool,
    /// OIDC client secret loaded from `client_secret_file`.
    pub client_secret: String,
    /// Exact OIDC `sub` allowed to hold an admin session.
    pub admin_sub: String,
}

impl std::fmt::Debug for ValidatedOidcConfig {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ValidatedOidcConfig")
            .field("issuer", &self.issuer)
            .field("client_id", &self.client_id)
            .field("redirect_uri", &self.redirect_uri)
            .field("secure_cookies", &self.secure_cookies)
            .field("client_secret", &"[REDACTED]")
            .field("admin_sub", &self.admin_sub)
            .finish()
    }
}

impl OidcConfig {
    /// Validates OIDC configuration fields, reads `client_secret_file`, and requires
    /// `LINGUIST_OIDC_ADMIN_SUB` for `serve`.
    ///
    /// # Errors
    /// Returns an error when any required OIDC parameter, secret file, or admin `sub`
    /// is missing or invalid.
    pub fn validate_for_serve(&self, admin_sub: Option<&str>) -> Result<ValidatedOidcConfig> {
        let issuer = self.issuer.trim().to_string();
        if issuer.is_empty() {
            anyhow::bail!("[oidc].issuer must be configured");
        }
        let issuer_url = reqwest::Url::parse(&issuer)
            .with_context(|| format!("invalid [oidc].issuer URL '{issuer}'"))?;
        validate_oidc_url(&issuer_url, "[oidc].issuer")?;

        let client_id = self.client_id.trim().to_string();
        if client_id.is_empty() {
            anyhow::bail!("[oidc].client_id must be configured");
        }

        let redirect_uri = self.redirect_uri.trim().to_string();
        if redirect_uri.is_empty() {
            anyhow::bail!("[oidc].redirect_uri must be configured");
        }
        let parsed_redirect = reqwest::Url::parse(&redirect_uri)
            .with_context(|| format!("invalid [oidc].redirect_uri URL '{redirect_uri}'"))?;
        validate_oidc_url(&parsed_redirect, "[oidc].redirect_uri")?;
        let secure_cookies = parsed_redirect.scheme() == "https";

        if self.client_secret_file.as_os_str().is_empty() {
            anyhow::bail!("[oidc].client_secret_file must be configured");
        }
        let secret_raw = fs::read_to_string(&self.client_secret_file).with_context(|| {
            format!(
                "failed to read [oidc].client_secret_file at {}",
                self.client_secret_file.display()
            )
        })?;
        let client_secret = secret_raw.trim().to_string();
        if client_secret.is_empty() {
            anyhow::bail!(
                "[oidc].client_secret_file {} is empty",
                self.client_secret_file.display()
            );
        }

        let admin_sub = admin_sub
            .map(str::trim)
            .filter(|value| !value.is_empty())
            .context("LINGUIST_OIDC_ADMIN_SUB environment variable must be set")?
            .to_string();

        Ok(ValidatedOidcConfig {
            issuer,
            client_id,
            redirect_uri,
            secure_cookies,
            client_secret,
            admin_sub,
        })
    }
}

/// Ensures an OIDC URL uses HTTPS, allowing HTTP only for loopback development hosts.
fn validate_oidc_url(url: &reqwest::Url, field: &str) -> Result<()> {
    match url.scheme() {
        "https" => Ok(()),
        "http" => {
            let is_loopback = matches!(
                url.host_str(),
                Some("localhost" | "127.0.0.1" | "[::1]" | "::1")
            );
            if is_loopback {
                Ok(())
            } else {
                anyhow::bail!("{field} must use https:// outside local loopback development");
            }
        }
        other => anyhow::bail!("{field} has unsupported URL scheme '{other}'"),
    }
}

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

impl AppConfig {
    /// Loads configuration from `config_path` and resolves relative asset paths
    /// relative to the directory containing `config_path`.
    ///
    /// # Errors
    /// Returns an error if the file cannot be read or contains invalid TOML.
    pub fn load_from_path(config_path: &Path) -> Result<Self> {
        let raw = fs::read_to_string(config_path)
            .with_context(|| format!("failed to read config file {}", config_path.display()))?;
        let mut config: Self = toml::from_str(&raw)
            .with_context(|| format!("failed to parse TOML config {}", config_path.display()))?;

        let base_dir = config_path
            .parent()
            .filter(|p| !p.as_os_str().is_empty())
            .unwrap_or_else(|| Path::new("."));

        if !config.oidc.client_secret_file.as_os_str().is_empty() {
            config.oidc.client_secret_file =
                resolve_relative(base_dir, &config.oidc.client_secret_file);
        }

        if let Ok(env_url) = std::env::var("LINGUIST_REDIS_URL") {
            let trimmed = env_url.trim();
            if !trimmed.is_empty() {
                config.redis.url = trimmed.to_string();
            }
        }

        Ok(config)
    }
}

/// Resolves a relative path against `base_dir` while preserving absolute paths.
fn resolve_relative(base_dir: &Path, path: &Path) -> PathBuf {
    if path.is_absolute() {
        path.to_path_buf()
    } else {
        base_dir.join(path)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn default_config_roundtrip() {
        let toml_str = toml::to_string(&AppConfig::default()).ok();
        assert!(toml_str.is_some());
        let parsed: Result<AppConfig, _> = toml::from_str(toml_str.as_deref().unwrap_or(""));
        assert!(parsed.is_ok());
    }

    #[test]
    fn oidc_validation_requires_all_fields_and_https_in_prod() {
        let dir = std::env::temp_dir().join(format!("linguist-oidc-cfg-{}", uuid::Uuid::new_v4()));
        assert!(fs::create_dir(&dir).is_ok());
        let secret_path = dir.join("secret");
        assert!(fs::write(&secret_path, "super-secret\n").is_ok());

        let mut cfg = OidcConfig {
            issuer: "https://pass.restart.org.cn/oidc".to_string(),
            client_id: "cid".to_string(),
            redirect_uri: "https://linguist.example.com/auth/callback".to_string(),
            client_secret_file: secret_path.clone(),
        };

        assert!(cfg.validate_for_serve(None).is_err());
        assert!(cfg.validate_for_serve(Some("  ")).is_err());

        let ok = cfg.validate_for_serve(Some("admin-sub-1"));
        assert!(ok.is_ok());
        if let Ok(validated) = ok {
            assert_eq!(validated.client_secret, "super-secret");
            assert!(validated.secure_cookies);
        }

        cfg.redirect_uri = "http://linguist.example.com/auth/callback".to_string();
        assert!(cfg.validate_for_serve(Some("admin-sub-1")).is_err());

        cfg.redirect_uri = "http://localhost:5173/auth/callback".to_string();
        let dev_ok = cfg.validate_for_serve(Some("admin-sub-1"));
        assert!(dev_ok.is_ok());
        if let Ok(validated) = dev_ok {
            assert!(!validated.secure_cookies);
        }

        let _ = fs::remove_dir_all(&dir);
    }
}

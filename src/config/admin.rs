//! Authentication, administrative API, and realtime configuration.

use std::fs;
use std::path::PathBuf;

use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};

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

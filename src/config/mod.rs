//! Configuration structures and loader for `config.toml`.

use serde::{Deserialize, Serialize};

mod admin;
mod loader;
mod runtime;

pub use admin::{McpConfig, OidcConfig, ValidatedOidcConfig, WsConfig};
pub use runtime::{
    BillingConfig, DatabaseConfig, MetricsConfig, RedisConfig, ScriptEngineConfig, ServerConfig,
    UiConfig,
};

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

#[cfg(test)]
mod tests {
    use std::fs;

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

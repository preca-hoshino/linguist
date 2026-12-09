//! Configuration file loader and relative-path resolution.

use std::fs;
use std::path::{Path, PathBuf};

use anyhow::{Context, Result};

use super::AppConfig;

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

//! Linguist programmable script-routed `OpenAI` Chat API gateway and token telemetry library.

pub(crate) mod assets;
pub mod auth;
pub mod billing;
pub mod bootstrap;
pub mod catalog;
pub mod config;
pub mod db;
mod health;
pub mod icons;
pub mod mcp;
pub mod mcp_gateway;
pub mod metrics_cache;
pub mod models;
pub mod monitoring_db;
pub mod proxy;
pub mod realtime;
pub mod redis_store;
pub mod runtime_metrics;
pub mod script_engine;
pub mod script_logs;
pub(crate) mod service;
pub mod state;
pub mod web;

/// Returns the crate version string.
#[must_use]
pub fn crate_version() -> &'static str {
    env!("CARGO_PKG_VERSION")
}

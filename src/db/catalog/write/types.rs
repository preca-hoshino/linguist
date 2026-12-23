//! PostgreSQL catalog write payloads.

use crate::models::{DeclarativeRouteConfig, ModelType, ScriptItem};
use serde::Deserialize;

/// Payload for creating or updating a Provider.
#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProviderWriteInput {
    /// Immutable short-hash ID (`prv_<8hex>`), omitted on create and required on update.
    #[serde(default)]
    pub id: Option<String>,
    /// Editable provider slug (e.g. `deepseek`, `codex-proxy`).
    pub slug: String,
    /// Display name.
    pub name: String,
    /// Optional icon slug (auto-inferred when blank).
    #[serde(default)]
    pub icon: String,
    /// Enabled flag.
    #[serde(default = "default_true")]
    pub enabled: bool,
    /// Optional API key (on update, `None` or empty preserves existing sealed key unless `clear_api_key` is true).
    #[serde(default)]
    pub api_key: Option<String>,
    /// Explicitly clears stored provider API key when updating.
    #[serde(default)]
    pub clear_api_key: bool,
    /// Omitted by legacy writers to preserve probe configuration.
    #[serde(default)]
    pub health_check_enabled: Option<bool>,
    /// Model selected for scheduled provider checks.
    #[serde(default)]
    pub health_check_model_id: Option<String>,
    /// Ordered script chain.
    #[serde(default)]
    pub scripts: Vec<ScriptItem>,
    /// Optional optimistic concurrency revision.
    #[serde(default)]
    pub expected_revision: Option<i64>,
}

/// Payload for creating or updating a `ProviderModel`.
#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProviderModelWriteInput {
    /// Immutable short-hash ID (`mdl_<8hex>`), omitted on create and required on update.
    #[serde(default)]
    pub id: Option<String>,
    /// Parent provider short-hash ID (`prv_<8hex>`).
    pub provider_id: String,
    /// Editable upstream model slug (default `body.model` sent upstream).
    pub slug: String,
    /// Display name.
    pub name: String,
    /// Optional icon slug (auto-inferred when blank).
    #[serde(default)]
    pub icon: String,
    /// Enabled flag.
    #[serde(default = "default_true")]
    pub enabled: bool,
    /// Canonical model type (`chat`, `rerank`, `embedding`, `decision`, `image`).
    #[serde(default)]
    pub model_type: ModelType,
    /// Ordered script chain.
    #[serde(default)]
    pub scripts: Vec<ScriptItem>,
    /// Optional optimistic concurrency revision.
    #[serde(default)]
    pub expected_revision: Option<i64>,
}

/// Payload for creating or updating a Project.
#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProjectWriteInput {
    /// Immutable short-hash ID (`prj_<8hex>`), omitted on create and required on update.
    #[serde(default)]
    pub id: Option<String>,
    /// Editable URL path slug (`^[A-Za-z0-9_-]+$`).
    pub slug: String,
    /// Display name.
    pub name: String,
    /// Optional icon slug (defaults to `"copilot-color"`).
    #[serde(default)]
    pub icon: String,
    /// Enabled flag.
    #[serde(default = "default_true")]
    pub enabled: bool,
    /// Plaintext project Bearer API key.
    pub api_key: String,
    /// Optional model type whitelist (empty = auto-follow enabled call models).
    #[serde(default)]
    pub allowed_model_types: Vec<ModelType>,
    /// Ordered script chain.
    #[serde(default)]
    pub scripts: Vec<ScriptItem>,
    /// Optional optimistic concurrency revision.
    #[serde(default)]
    pub expected_revision: Option<i64>,
}

/// Payload for creating or updating a Project `CallModel`.
#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProjectModelWriteInput {
    /// Immutable short-hash ID (`cml_<8hex>`), omitted on create and required on update.
    #[serde(default)]
    pub id: Option<String>,
    /// Parent project short-hash ID (`prj_<8hex>`).
    pub project_id: String,
    /// Editable `OpenAI` model slug clients send as `model`.
    pub slug: String,
    /// Display name.
    pub name: String,
    /// Optional icon slug (auto-inferred when blank).
    #[serde(default)]
    pub icon: String,
    /// Enabled flag.
    #[serde(default = "default_true")]
    pub enabled: bool,
    /// Canonical model type (`chat`, `rerank`, `embedding`, `decision`, `image`).
    #[serde(default)]
    pub model_type: ModelType,
    /// Ordered script chain.
    #[serde(default)]
    pub scripts: Vec<ScriptItem>,
    /// Optional optimistic concurrency revision.
    #[serde(default)]
    pub expected_revision: Option<i64>,
}

/// Payload for creating or updating a `RouteRule`.
#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RouteWriteInput {
    /// Immutable short-hash ID (`rte_<8hex>`), omitted on create and required on update.
    #[serde(default)]
    pub id: Option<String>,
    /// Editable route rule slug.
    pub slug: String,
    /// Display name.
    pub name: String,
    /// Optional icon slug (defaults to `"openrouter"`).
    #[serde(default)]
    pub icon: String,
    /// Enabled flag.
    #[serde(default = "default_true")]
    pub enabled: bool,
    /// Optional model type scope (`None` = global route matching all types).
    #[serde(default)]
    pub model_type: Option<ModelType>,
    /// Optional declarative zero-VM routing rule specification.
    #[serde(default)]
    pub route_config: Option<DeclarativeRouteConfig>,
    /// Ordered script chain.
    #[serde(default)]
    pub scripts: Vec<ScriptItem>,
    /// Optional optimistic concurrency revision.
    #[serde(default)]
    pub expected_revision: Option<i64>,
}

/// Batch operation supported by catalog list actions.
#[derive(Debug, Clone, Copy, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum BatchAction {
    /// Enable selected items.
    Enable,
    /// Disable selected items.
    Disable,
    /// Soft-delete selected items.
    Delete,
}

/// Helper default `true`.
const fn default_true() -> bool {
    true
}

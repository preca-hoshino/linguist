//! Normalized catalog and compiled-script configuration types.

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

/// Single script unit inside an entity's ordered script chain (`scripts[]`).
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct ScriptItem {
    /// Immutable short-hash identifier (`scr_<8hex>`), empty when creating a new draft script.
    #[serde(default)]
    pub id: String,
    /// Editable slug identifier unique within the owning entity.
    #[serde(default)]
    pub slug: String,
    /// Human-readable display label.
    pub name: String,
    /// Whether this script participates in compilation and execution.
    #[serde(default = "default_true")]
    pub enabled: bool,
    /// TypeScript or JavaScript source code.
    #[serde(default)]
    pub code: String,
}

/// Helper default returning `true` for serde defaults.
const fn default_true() -> bool {
    true
}

/// Pre-compiled executable representation of one enabled script unit.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CompiledScriptUnit {
    /// Process-unique monotonic identifier for VM module caching.
    pub compile_id: u64,
    /// Script identifier.
    pub id: String,
    /// Script display name.
    pub name: String,
    /// Original filename slug used by the editor.
    pub slug: String,
    /// Immutable owner display metadata captured with the catalog snapshot.
    pub owner: Option<ScriptOwner>,
    /// Transpiled JavaScript source ready for lifecycle hook execution.
    pub js_code: String,
    /// Names of lifecycle hooks exported by this unit.
    pub hooks: Vec<String>,
    /// Whether the `onBilling` hook is exported.
    pub has_on_billing: bool,
}

/// Non-sensitive owner metadata retained alongside a compiled script.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ScriptOwner {
    /// Catalog owner type.
    pub kind: String,
    /// Owner identity and display snapshot.
    pub entity: ScriptOwnerEntity,
    /// Parent display snapshot for a model.
    pub parent: Option<ScriptOwnerEntity>,
}

/// Non-sensitive catalog entity display snapshot.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ScriptOwnerEntity {
    /// Stable identity.
    pub id: String,
    /// Display name.
    pub name: String,
    /// URL slug.
    pub slug: String,
    /// Catalog icon.
    pub icon: String,
}

/// Declarative endpoint-to-server binding extracted at compile time from an MCP route script
/// (`export const bindings = [...]`).
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct McpRouteBindingDecl {
    /// Target MCP endpoint slugs, IDs (`mep_...`), or `"*"` for all endpoints.
    pub endpoints: Vec<String>,
    /// Primary upstream MCP server slug or ID (`msv_...`).
    pub server: String,
    /// Optional ordered fallback upstream MCP server slugs or IDs.
    #[serde(default)]
    pub fallbacks: Vec<String>,
    /// Whether this binding entry is active.
    #[serde(default = "default_true")]
    pub enabled: bool,
    /// Optional tool-name namespace prefix (e.g. `"gh__"`).
    #[serde(default)]
    pub namespace_prefix: String,
    /// Optional allowlist of tool name patterns (supports trailing `*`).
    #[serde(default)]
    pub allow_tools: Option<Vec<String>>,
    /// Denylist of tool name patterns (supports trailing `*`).
    #[serde(default)]
    pub deny_tools: Vec<String>,
    /// When true, only tools marked `readOnlyHint` are exposed/callable.
    #[serde(default)]
    pub read_only_only: bool,
}

/// Aggregated compile-time metadata extracted from an entity's ordered `scripts[]`.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct CompiledScriptChain {
    /// Deduplicated union of `export const tags` across enabled scripts.
    pub tags: Vec<String>,
    /// Shallow-merged `export const meta` across enabled scripts (later overwrites earlier).
    pub meta: Map<String, Value>,
    /// Distinct registered hook names exported in lifecycle order.
    pub hooks: Vec<String>,
    /// Declarative MCP route bindings extracted from `export const bindings` (`mcpRoute` scope only).
    pub mcp_bindings: Vec<McpRouteBindingDecl>,
    /// Ordered compiled units for enabled scripts that export at least one runtime hook.
    pub units: Vec<CompiledScriptUnit>,
}

/// Normalized supply-side provider configuration loaded into `RuntimeCatalog`.
#[derive(Debug, Clone)]
pub struct ProviderConfig {
    /// Immutable short-hash identifier (`prv_<8hex>`).
    pub id: String,
    /// Editable provider slug (unique among active providers).
    pub slug: String,
    /// Human-readable display name.
    pub name: String,
    /// Gateway-managed `LobeHub` icon slug.
    pub icon: String,
    /// Whether this provider is enabled.
    pub enabled: bool,
    /// Upstream bearer API key (exposed only in `onPrepareAttempt` and `onBilling`, scrubbed from logs).
    pub api_key: String,
    /// Ordered script chain.
    pub scripts: Vec<ScriptItem>,
    /// Pre-compiled declarations and hooks extracted from `scripts`.
    pub compiled: CompiledScriptChain,
    /// Configured models under this provider.
    pub models: Vec<ModelConfig>,
}

/// Normalized supply-side model configuration loaded into `RuntimeCatalog`.
#[derive(Debug, Clone)]
pub struct ModelConfig {
    /// Immutable short-hash identifier (`mdl_<8hex>`).
    pub id: String,
    /// Owning provider short-hash identifier (`prv_<8hex>`).
    pub provider_id: String,
    /// Editable upstream model slug (default `body.model` sent to upstream).
    pub slug: String,
    /// Display name.
    pub name: String,
    /// Gateway-managed `LobeHub` icon slug.
    pub icon: String,
    /// Whether this model is enabled.
    pub enabled: bool,
    /// Ordered script chain.
    pub scripts: Vec<ScriptItem>,
    /// Pre-compiled declarations and hooks extracted from `scripts`.
    pub compiled: CompiledScriptChain,
}

/// Normalized consume-side project configuration.
#[derive(Debug, Clone)]
pub struct ProjectConfig {
    /// Immutable short-hash identifier (`prj_<8hex>`).
    pub id: String,
    /// Editable URL path slug (`/model/{slug}/v1/...`, unique among active projects).
    pub slug: String,
    /// Project display name.
    pub name: String,
    /// Gateway-managed `LobeHub` icon slug.
    pub icon: String,
    /// Whether this project is enabled.
    pub enabled: bool,
    /// Plaintext gateway authentication key (stripped before entering `ScriptContext`).
    pub api_key: String,
    /// Previously active project API key kept valid during a 10-minute rotation grace window.
    pub previous_api_key: Option<String>,
    /// Expiration timestamp of `previous_api_key`.
    pub previous_api_key_expires_at: Option<DateTime<Utc>>,
    /// Ordered script chain.
    pub scripts: Vec<ScriptItem>,
    /// Pre-compiled declarations and hooks extracted from `scripts`.
    pub compiled: CompiledScriptChain,
    /// Configured call models.
    pub call_models: Vec<CallModelConfig>,
}

/// Normalized consume-side call-model configuration.
#[derive(Debug, Clone)]
pub struct CallModelConfig {
    /// Immutable short-hash identifier (`cml_<8hex>`).
    pub id: String,
    /// Owning project short-hash identifier (`prj_<8hex>`).
    pub project_id: String,
    /// Editable `OpenAI` model slug clients send as `model` (unique within project).
    pub slug: String,
    /// Display name.
    pub name: String,
    /// Gateway-managed `LobeHub` icon slug.
    pub icon: String,
    /// Whether this call model is enabled.
    pub enabled: bool,
    /// Ordered script chain.
    pub scripts: Vec<ScriptItem>,
    /// Pre-compiled declarations and hooks extracted from `scripts`.
    pub compiled: CompiledScriptChain,
}

/// Normalized routing rule stored in `RuntimeCatalog` (evaluated in `position` order).
#[derive(Debug, Clone)]
pub struct RouteRuleConfig {
    /// Immutable short-hash identifier (`rte_<8hex>`, exposed as `ctx.route.ruleId`).
    pub id: String,
    /// Editable route rule slug (unique among active routes).
    pub slug: String,
    /// Rule display name.
    pub name: String,
    /// Gateway-managed `LobeHub` icon slug.
    pub icon: String,
    /// Enabled flag.
    pub enabled: bool,
    /// Ascending evaluation order.
    pub position: i64,
    /// Ordered script chain.
    pub scripts: Vec<ScriptItem>,
    /// Pre-compiled declarations and hooks extracted from `scripts`.
    pub compiled: CompiledScriptChain,
}

/// Supported upstream MCP server transport protocols.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum McpTransportType {
    /// Latest standard single-endpoint Streamable HTTP (2025 stateful & 2026 stateless).
    StreamableHttp,
    /// Legacy dual-endpoint HTTP + SSE transport.
    Sse,
    /// Local child subprocess communicating via newline-delimited JSON-RPC over stdio.
    Stdio,
    /// Built-in in-process Linguist Admin MCP server.
    Builtin,
}

impl McpTransportType {
    /// Parses a database or API transport string into [`McpTransportType`].
    #[must_use]
    pub fn parse(raw: &str) -> Option<Self> {
        match raw {
            "streamable_http" => Some(Self::StreamableHttp),
            "sse" => Some(Self::Sse),
            "stdio" => Some(Self::Stdio),
            "builtin" => Some(Self::Builtin),
            _ => None,
        }
    }

    /// Canonical `snake_case` representation.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::StreamableHttp => "streamable_http",
            Self::Sse => "sse",
            Self::Stdio => "stdio",
            Self::Builtin => "builtin",
        }
    }
}

/// Normalized supply-side MCP server configuration loaded into `RuntimeCatalog`.
#[derive(Debug, Clone)]
#[allow(clippy::struct_excessive_bools)]
pub struct McpServerConfig {
    /// Immutable short-hash identifier (`msv_<8hex>`).
    pub id: String,
    /// Editable server slug (unique among active MCP servers).
    pub slug: String,
    /// Display name.
    pub name: String,
    /// Gateway-managed icon slug.
    pub icon: String,
    /// Whether this MCP server is enabled.
    pub enabled: bool,
    /// Whether this is the protected built-in system MCP server.
    pub is_system: bool,
    /// Upstream transport protocol.
    pub transport_type: McpTransportType,
    /// Non-sensitive transport configuration JSON object.
    pub transport_config: Value,
    /// Decrypted upstream credentials JSON object (never logged).
    pub credentials: Value,
    /// Whether scheduled health probes are enabled for this MCP server.
    pub health_enabled: bool,
    /// Configured health probe mode (`ping`, `list_tools`, `call_tool`).
    pub health_mode: String,
    /// Optional tool name when `health_mode == "call_tool"`.
    pub health_tool_name: Option<String>,
    /// Optional tool arguments JSON when `health_mode == "call_tool"`.
    pub health_tool_args: Option<Value>,
    /// Ordered script chain.
    pub scripts: Vec<ScriptItem>,
    /// Pre-compiled declarations and hooks extracted from `scripts`.
    pub compiled: CompiledScriptChain,
    /// Optional per-tool script overrides under this server.
    pub tool_overrides: Vec<McpToolOverrideConfig>,
}

/// Optional per-tool override and script chain under an [`McpServerConfig`].
#[derive(Debug, Clone)]
pub struct McpToolOverrideConfig {
    /// Immutable short-hash identifier (`mtl_<8hex>`).
    pub id: String,
    /// Owning MCP server short-hash identifier (`msv_<8hex>`).
    pub mcp_server_id: String,
    /// Upstream original tool name.
    pub slug: String,
    /// Display name.
    pub name: String,
    /// Icon slug.
    pub icon: String,
    /// Whether this tool is enabled.
    pub enabled: bool,
    /// Optional description override.
    pub description: String,
    /// Ordered script chain.
    pub scripts: Vec<ScriptItem>,
    /// Pre-compiled declarations and hooks extracted from `scripts`.
    pub compiled: CompiledScriptChain,
}

/// Forwarding mapping binding an [`McpEndpointConfig`] to an upstream [`McpServerConfig`].
#[derive(Debug, Clone)]
pub struct McpEndpointBindingConfig {
    /// Immutable short-hash identifier (`meb_<8hex>`).
    pub id: String,
    /// Owning endpoint short-hash identifier (`mep_<8hex>`).
    pub endpoint_id: String,
    /// Primary upstream MCP server (`msv_<8hex>`).
    pub mcp_server_id: String,
    /// Optional fallback upstream MCP server (`msv_<8hex>`).
    pub fallback_server_id: Option<String>,
    /// Ascending evaluation order.
    pub position: i64,
    /// Whether this binding is active.
    pub enabled: bool,
    /// Optional tool-name namespace prefix (used when aggregating multiple servers).
    pub namespace_prefix: String,
    /// Optional allowlist of tool name patterns.
    pub allow_tools: Option<Vec<String>>,
    /// Denylist of tool name patterns.
    pub deny_tools: Vec<String>,
    /// When true, only tools marked `readOnlyHint` are exposed/callable.
    pub read_only_only: bool,
}

/// Normalized downstream MCP HTTP endpoint configuration (`/mcp/{slug}`).
#[derive(Debug, Clone)]
pub struct McpEndpointConfig {
    /// Immutable short-hash identifier (`mep_<8hex>`).
    pub id: String,
    /// Editable URL path slug (`/mcp/{slug}`).
    pub slug: String,
    /// Display name.
    pub name: String,
    /// Icon slug.
    pub icon: String,
    /// Whether this endpoint is enabled.
    pub enabled: bool,
    /// Whether this is the protected built-in Linguist Admin MCP endpoint.
    pub is_system: bool,
    /// Plaintext endpoint authentication key.
    pub api_key: String,
    /// Previously active endpoint API key kept valid during a 10-minute rotation grace window.
    pub previous_api_key: Option<String>,
    /// Expiration timestamp of `previous_api_key`.
    pub previous_api_key_expires_at: Option<DateTime<Utc>>,
    /// Whether `?token=` query parameter auth is accepted for legacy clients.
    pub allow_query_token: bool,
    /// Ordered script chain.
    pub scripts: Vec<ScriptItem>,
    /// Pre-compiled declarations and hooks extracted from `scripts`.
    pub compiled: CompiledScriptChain,
    /// Ordered upstream server forwarding bindings (legacy fallback).
    pub bindings: Vec<McpEndpointBindingConfig>,
}

/// Ordered script-driven MCP routing rule stored in `RuntimeCatalog` (evaluated in `position` order).
#[derive(Debug, Clone)]
pub struct McpRouteConfig {
    /// Immutable short-hash identifier (`mrt_<8hex>`).
    pub id: String,
    /// Editable MCP route slug (unique among active MCP routes).
    pub slug: String,
    /// Display name.
    pub name: String,
    /// Gateway-managed icon slug.
    pub icon: String,
    /// Whether this route rule is enabled.
    pub enabled: bool,
    /// Ascending evaluation order.
    pub position: i64,
    /// Ordered script chain.
    pub scripts: Vec<ScriptItem>,
    /// Pre-compiled declarations (`tags`, `meta`, `bindings`) and runtime hooks (`onMcpListTools`, `onMcpRoute`, ...).
    pub compiled: CompiledScriptChain,
}

/// Lightweight metadata entry for both active and soft-deleted catalog entities.
#[derive(Debug, Clone, Default)]
pub struct DirectoryEntry {
    /// Immutable short-hash identifier.
    pub id: String,
    /// Last known editable slug.
    pub slug: String,
    /// Last known display name.
    pub name: String,
    /// Last known icon slug.
    pub icon: String,
    /// Owning parent short-hash ID for models and call models.
    pub parent_id: Option<String>,
    /// Whether this entity has been soft-deleted.
    pub is_deleted: bool,
    /// Soft-deletion timestamp when `is_deleted` is true.
    pub deleted_at: Option<DateTime<Utc>>,
}

/// Full entity lookup directory (including soft-deleted entries) for zero-redundancy telemetry joins.
#[derive(Debug, Clone, Default)]
pub struct EntityDirectory {
    /// All providers keyed by short-hash `id`.
    pub providers: std::collections::HashMap<String, DirectoryEntry>,
    /// All provider models keyed by short-hash `id`.
    pub models: std::collections::HashMap<String, DirectoryEntry>,
    /// All projects keyed by short-hash `id`.
    pub projects: std::collections::HashMap<String, DirectoryEntry>,
    /// All project call models keyed by short-hash `id`.
    pub call_models: std::collections::HashMap<String, DirectoryEntry>,
    /// All routing rules keyed by short-hash `id`.
    pub routes: std::collections::HashMap<String, DirectoryEntry>,
    /// All MCP servers keyed by short-hash `id`.
    pub mcp_servers: std::collections::HashMap<String, DirectoryEntry>,
    /// All MCP tool overrides keyed by short-hash `id`.
    pub mcp_tools: std::collections::HashMap<String, DirectoryEntry>,
    /// All MCP endpoints keyed by short-hash `id`.
    pub mcp_endpoints: std::collections::HashMap<String, DirectoryEntry>,
    /// All MCP route rules keyed by short-hash `id`.
    pub mcp_routes: std::collections::HashMap<String, DirectoryEntry>,
}

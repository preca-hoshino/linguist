//! Configuration catalog snapshot (`RuntimeCatalog`) and `CatalogProvider` abstraction.

mod directory;
pub mod postgres;
pub mod read;
pub mod secrets;
pub mod short_id;
pub mod sync;
pub mod validation;

use std::collections::{BTreeSet, HashMap};

use directory::{
    build_directory_from_active, collect_currency_from_meta, extend_directory_with_mcp,
};

use anyhow::Result;
use async_trait::async_trait;
use serde_json::{Value, json};

use crate::catalog::secrets::tokens_equal;
use crate::models::{
    CallModelConfig, CandidateItem, CandidateMetrics, EntityDirectory, McpEndpointConfig,
    McpRouteBindingDecl, McpRouteConfig, McpServerConfig, McpToolOverrideConfig, ModelConfig,
    ModelType, ProjectConfig, ProviderConfig, RouteRuleConfig,
};

/// Loads a complete runtime snapshot, independent of the storage backend.
#[async_trait]
pub trait CatalogProvider: Send + Sync {
    /// Loads and validates a complete `RuntimeCatalog` snapshot.
    async fn load_catalog(&self) -> Result<RuntimeCatalog>;
}

/// Immutable in-memory snapshot of active supply providers/models, consume projects/callModels,
/// ordered routing rules, and full entity directory (including soft-deleted entries) inside `ArcSwap<RuntimeCatalog>`.
#[derive(Debug, Clone, Default)]
pub struct RuntimeCatalog {
    /// Active supply-side providers and models ordered by `position`.
    pub providers: Vec<ProviderConfig>,
    /// Lookup index `provider_id -> index in providers`.
    provider_by_id: HashMap<String, usize>,
    /// Lookup index `model_id -> (provider_idx, model_idx)`.
    model_by_id: HashMap<String, (usize, usize)>,
    /// Active consume-side projects and call models ordered by `position`.
    pub projects: Vec<ProjectConfig>,
    /// Lookup index `project_id -> index in projects`.
    project_by_id: HashMap<String, usize>,
    /// Lookup index `project_slug -> index in projects`.
    project_by_slug: HashMap<String, usize>,
    /// Lookup index `call_model_id -> (project_idx, call_model_idx)`.
    call_model_by_id: HashMap<String, (usize, usize)>,
    /// Active routing rules ordered ascending by `position`.
    pub routes: Vec<RouteRuleConfig>,
    /// Lookup index `route_id -> index in routes`.
    route_by_id: HashMap<String, usize>,
    /// Active supply-side MCP servers ordered by `position`.
    pub mcp_servers: Vec<McpServerConfig>,
    /// Lookup index `mcp_server_id -> index in mcp_servers`.
    mcp_server_by_id: HashMap<String, usize>,
    /// Lookup index `mcp_server_slug -> index in mcp_servers`.
    mcp_server_by_slug: HashMap<String, usize>,
    /// Lookup index `mcp_tool_id -> (server_idx, tool_idx)`.
    mcp_tool_by_id: HashMap<String, (usize, usize)>,
    /// Active downstream MCP endpoints ordered by `position`.
    pub mcp_endpoints: Vec<McpEndpointConfig>,
    /// Lookup index `mcp_endpoint_id -> index in mcp_endpoints`.
    mcp_endpoint_by_id: HashMap<String, usize>,
    /// Lookup index `mcp_endpoint_slug -> index in mcp_endpoints`.
    mcp_endpoint_by_slug: HashMap<String, usize>,
    /// Active ordered MCP route rules (`position` ascending).
    pub mcp_routes: Vec<McpRouteConfig>,
    /// Lookup index `mcp_route_id -> index in mcp_routes`.
    mcp_route_by_id: HashMap<String, usize>,
    /// Full entity directory (active + soft-deleted) for telemetry/billing/monitoring resolution.
    pub directory: EntityDirectory,
    /// Committed PostgreSQL revision; zero for an empty cold-start or test snapshot.
    revision: i64,
}

impl RuntimeCatalog {
    /// Constructs a new `RuntimeCatalog` and indexes providers, models, projects, call models, and ordered routes.
    #[must_use]
    pub fn new(
        providers: Vec<ProviderConfig>,
        projects: Vec<ProjectConfig>,
        mut routes: Vec<RouteRuleConfig>,
    ) -> Self {
        let mut provider_by_id = HashMap::with_capacity(providers.len());
        let mut model_by_id = HashMap::new();
        for (p_idx, p) in providers.iter().enumerate() {
            provider_by_id.insert(p.id.clone(), p_idx);
            for (m_idx, m) in p.models.iter().enumerate() {
                model_by_id.insert(m.id.clone(), (p_idx, m_idx));
            }
        }

        let mut project_by_id = HashMap::with_capacity(projects.len());
        let mut project_by_slug = HashMap::with_capacity(projects.len());
        let mut call_model_by_id = HashMap::new();
        for (p_idx, p) in projects.iter().enumerate() {
            project_by_id.insert(p.id.clone(), p_idx);
            project_by_slug.insert(p.slug.clone(), p_idx);
            for (cm_idx, cm) in p.call_models.iter().enumerate() {
                call_model_by_id.insert(cm.id.clone(), (p_idx, cm_idx));
            }
        }

        routes.sort_by_key(|r| r.position);
        let mut route_by_id = HashMap::with_capacity(routes.len());
        for (r_idx, r) in routes.iter().enumerate() {
            route_by_id.insert(r.id.clone(), r_idx);
        }

        let directory = build_directory_from_active(&providers, &projects, &routes);

        Self {
            providers,
            provider_by_id,
            model_by_id,
            projects,
            project_by_id,
            project_by_slug,
            call_model_by_id,
            routes,
            route_by_id,
            mcp_servers: Vec::new(),
            mcp_server_by_id: HashMap::new(),
            mcp_server_by_slug: HashMap::new(),
            mcp_tool_by_id: HashMap::new(),
            mcp_endpoints: Vec::new(),
            mcp_endpoint_by_id: HashMap::new(),
            mcp_endpoint_by_slug: HashMap::new(),
            mcp_routes: Vec::new(),
            mcp_route_by_id: HashMap::new(),
            directory,
            revision: 0,
        }
    }

    /// Attaches active MCP servers, endpoints, and ordered routes to this snapshot and rebuilds lookup indexes.
    #[must_use]
    pub fn with_mcp(
        mut self,
        mcp_servers: Vec<McpServerConfig>,
        mcp_endpoints: Vec<McpEndpointConfig>,
        mut mcp_routes: Vec<McpRouteConfig>,
    ) -> Self {
        let mut mcp_server_by_id = HashMap::with_capacity(mcp_servers.len());
        let mut mcp_server_by_slug = HashMap::with_capacity(mcp_servers.len());
        let mut mcp_tool_by_id = HashMap::new();
        for (s_idx, s) in mcp_servers.iter().enumerate() {
            mcp_server_by_id.insert(s.id.clone(), s_idx);
            mcp_server_by_slug.insert(s.slug.clone(), s_idx);
            for (t_idx, t) in s.tool_overrides.iter().enumerate() {
                mcp_tool_by_id.insert(t.id.clone(), (s_idx, t_idx));
            }
        }
        let mut mcp_endpoint_by_id = HashMap::with_capacity(mcp_endpoints.len());
        let mut mcp_endpoint_by_slug = HashMap::with_capacity(mcp_endpoints.len());
        for (e_idx, e) in mcp_endpoints.iter().enumerate() {
            mcp_endpoint_by_id.insert(e.id.clone(), e_idx);
            mcp_endpoint_by_slug.insert(e.slug.clone(), e_idx);
        }
        mcp_routes.sort_by_key(|r| r.position);
        let mut mcp_route_by_id = HashMap::with_capacity(mcp_routes.len());
        for (r_idx, r) in mcp_routes.iter().enumerate() {
            mcp_route_by_id.insert(r.id.clone(), r_idx);
        }
        extend_directory_with_mcp(
            &mut self.directory,
            &mcp_servers,
            &mcp_endpoints,
            &mcp_routes,
        );
        self.mcp_servers = mcp_servers;
        self.mcp_server_by_id = mcp_server_by_id;
        self.mcp_server_by_slug = mcp_server_by_slug;
        self.mcp_tool_by_id = mcp_tool_by_id;
        self.mcp_endpoints = mcp_endpoints;
        self.mcp_endpoint_by_id = mcp_endpoint_by_id;
        self.mcp_endpoint_by_slug = mcp_endpoint_by_slug;
        self.mcp_routes = mcp_routes;
        self.mcp_route_by_id = mcp_route_by_id;
        self
    }

    /// Resolves an active MCP server by immutable short-hash ID or editable slug.
    #[must_use]
    pub fn resolve_mcp_server(&self, id_or_slug: &str) -> Option<&McpServerConfig> {
        self.find_mcp_server(id_or_slug)
            .or_else(|| self.find_mcp_server_by_slug(id_or_slug))
    }

    /// Looks up an active MCP route rule by immutable short-hash ID.
    #[must_use]
    pub fn find_mcp_route(&self, route_id: &str) -> Option<&McpRouteConfig> {
        self.mcp_route_by_id
            .get(route_id)
            .and_then(|&idx| self.mcp_routes.get(idx))
    }

    /// Collects all enabled declarative route bindings matching `ep` across enabled MCP routes in `position` order.
    #[must_use]
    pub fn mcp_route_bindings_for_endpoint<'a>(
        &'a self,
        ep: &McpEndpointConfig,
    ) -> Vec<(&'a McpRouteConfig, &'a McpRouteBindingDecl)> {
        let mut out = Vec::new();
        for route in self.mcp_routes.iter().filter(|r| r.enabled) {
            for b in &route.compiled.mcp_bindings {
                if !b.enabled {
                    continue;
                }
                if b.endpoints
                    .iter()
                    .any(|target| target == "*" || target == &ep.id || target == &ep.slug)
                {
                    out.push((route, b));
                }
            }
        }
        out
    }

    /// Looks up an active MCP server by immutable short-hash ID.
    #[must_use]
    pub fn find_mcp_server(&self, server_id: &str) -> Option<&McpServerConfig> {
        self.mcp_server_by_id
            .get(server_id)
            .and_then(|&idx| self.mcp_servers.get(idx))
    }

    /// Looks up an active MCP server by slug.
    #[must_use]
    pub fn find_mcp_server_by_slug(&self, slug: &str) -> Option<&McpServerConfig> {
        self.mcp_server_by_slug
            .get(slug)
            .and_then(|&idx| self.mcp_servers.get(idx))
    }

    /// Looks up an active MCP tool override by ID.
    #[must_use]
    pub fn find_mcp_tool(
        &self,
        tool_id: &str,
    ) -> Option<(&McpServerConfig, &McpToolOverrideConfig)> {
        let &(s_idx, t_idx) = self.mcp_tool_by_id.get(tool_id)?;
        let server = self.mcp_servers.get(s_idx)?;
        let tool = server.tool_overrides.get(t_idx)?;
        Some((server, tool))
    }

    /// Looks up an active MCP endpoint by slug.
    #[must_use]
    pub fn find_mcp_endpoint_by_slug(&self, slug: &str) -> Option<&McpEndpointConfig> {
        self.mcp_endpoint_by_slug
            .get(slug)
            .and_then(|&idx| self.mcp_endpoints.get(idx))
    }

    /// Looks up an active MCP endpoint by ID.
    #[must_use]
    pub fn find_mcp_endpoint(&self, endpoint_id: &str) -> Option<&McpEndpointConfig> {
        self.mcp_endpoint_by_id
            .get(endpoint_id)
            .and_then(|&idx| self.mcp_endpoints.get(idx))
    }

    /// Verifies an MCP endpoint bearer key in constant time (supports 10-min rotation grace window).
    #[must_use]
    pub fn verify_mcp_endpoint_key(&self, endpoint_slug: &str, token: &str) -> bool {
        let now = chrono::Utc::now();
        self.find_mcp_endpoint_by_slug(endpoint_slug)
            .filter(|ep| ep.enabled && !ep.api_key.trim().is_empty())
            .is_some_and(|ep| {
                if tokens_equal(ep.api_key.as_bytes(), token.as_bytes()) {
                    return true;
                }
                if let (Some(prev), Some(expires_at)) = (
                    ep.previous_api_key.as_deref(),
                    ep.previous_api_key_expires_at,
                ) && !prev.trim().is_empty()
                    && now < expires_at
                {
                    return tokens_equal(prev.as_bytes(), token.as_bytes());
                }
                false
            })
    }

    /// Attaches the full database `EntityDirectory` (including soft-deleted records).
    #[must_use]
    pub fn with_directory(mut self, directory: EntityDirectory) -> Self {
        self.directory = directory;
        self
    }

    /// Returns the loaded PostgreSQL revision (zero for an empty/uncommitted snapshot).
    #[must_use]
    pub const fn revision(&self) -> i64 {
        self.revision
    }

    /// Attaches the committed PostgreSQL revision to this snapshot.
    #[must_use]
    pub const fn with_revision(mut self, revision: i64) -> Self {
        self.revision = revision;
        self
    }

    /// Verifies a project bearer credential against an active project selected by `slug` in constant time.
    /// Accepts either the current `api_key` or a rotated `previous_api_key` within its 10-minute grace window.
    #[must_use]
    pub fn verify_project_key(&self, project_slug: &str, token: &str) -> bool {
        let now = chrono::Utc::now();
        self.find_project_by_slug(project_slug)
            .filter(|project| project.enabled && !project.api_key.trim().is_empty())
            .is_some_and(|project| {
                if tokens_equal(project.api_key.as_bytes(), token.as_bytes()) {
                    return true;
                }
                if let (Some(prev), Some(expires_at)) = (
                    project.previous_api_key.as_deref(),
                    project.previous_api_key_expires_at,
                ) && !prev.trim().is_empty()
                    && now < expires_at
                {
                    return tokens_equal(prev.as_bytes(), token.as_bytes());
                }
                false
            })
    }

    /// Looks up an active provider by immutable short-hash ID.
    #[must_use]
    pub fn find_provider(&self, provider_id: &str) -> Option<&ProviderConfig> {
        self.provider_by_id
            .get(provider_id)
            .and_then(|&idx| self.providers.get(idx))
    }

    /// Looks up an active `(provider, model)` pair by short-hash IDs.
    #[must_use]
    pub fn find_model(
        &self,
        provider_id: &str,
        model_id: &str,
    ) -> Option<(&ProviderConfig, &ModelConfig)> {
        let &(p_idx, m_idx) = self.model_by_id.get(model_id)?;
        let provider = self.providers.get(p_idx)?;
        if provider.id != provider_id {
            return None;
        }
        let model = provider.models.get(m_idx)?;
        Some((provider, model))
    }

    /// Looks up an active `(provider, model)` pair by model short-hash ID alone.
    #[must_use]
    pub fn find_model_by_id(&self, model_id: &str) -> Option<(&ProviderConfig, &ModelConfig)> {
        let &(p_idx, m_idx) = self.model_by_id.get(model_id)?;
        let provider = self.providers.get(p_idx)?;
        let model = provider.models.get(m_idx)?;
        Some((provider, model))
    }

    /// Looks up an active project by immutable short-hash ID.
    #[must_use]
    pub fn find_project(&self, project_id: &str) -> Option<&ProjectConfig> {
        self.project_by_id
            .get(project_id)
            .and_then(|&idx| self.projects.get(idx))
    }

    /// Looks up an active project by editable `slug`.
    #[must_use]
    pub fn find_project_by_slug(&self, slug: &str) -> Option<&ProjectConfig> {
        self.project_by_slug
            .get(slug)
            .and_then(|&idx| self.projects.get(idx))
    }

    /// Looks up an active route rule by immutable short-hash ID.
    #[must_use]
    pub fn find_route(&self, route_id: &str) -> Option<&RouteRuleConfig> {
        self.route_by_id
            .get(route_id)
            .and_then(|&idx| self.routes.get(idx))
    }

    /// Resolves an enabled `(project, callModel)` by project `slug` (or `id`) and call-model `slug` (or `id`).
    #[must_use]
    pub fn resolve_project_and_call_model(
        &self,
        project_ref: &str,
        requested_model: &str,
    ) -> Option<(&ProjectConfig, &CallModelConfig)> {
        let project = self
            .find_project_by_slug(project_ref)
            .or_else(|| self.find_project(project_ref))
            .filter(|p| p.enabled)?;
        project
            .call_models
            .iter()
            .find(|cm| cm.enabled && (cm.slug == requested_model || cm.id == requested_model))
            .map(|cm| (project, cm))
    }

    /// Looks up an active `(project, callModel)` by immutable short-hash IDs.
    #[must_use]
    pub fn find_call_model_by_id(
        &self,
        call_model_id: &str,
    ) -> Option<(&ProjectConfig, &CallModelConfig)> {
        let &(p_idx, cm_idx) = self.call_model_by_id.get(call_model_id)?;
        let project = self.projects.get(p_idx)?;
        let cm = project.call_models.get(cm_idx)?;
        Some((project, cm))
    }

    /// Builds the full enabled `(provider, model)` candidate pool enriched with live metrics.
    pub fn build_all_candidates<F>(&self, metrics_lookup: F) -> Vec<CandidateItem>
    where
        F: Fn(&str, &str) -> CandidateMetrics,
    {
        let mut out = Vec::new();
        for provider in &self.providers {
            if !provider.enabled {
                continue;
            }
            for model in &provider.models {
                if !model.enabled {
                    continue;
                }
                out.push(CandidateItem {
                    health: crate::health::unknown(),
                    provider: provider.to_entity_info(),
                    model: model.to_entity_info(),
                    metrics: metrics_lookup(&provider.id, &model.id),
                });
            }
        }
        out
    }

    /// Builds the enabled `(provider, model)` candidate pool strictly isolated to `model_type`.
    pub fn build_candidates_for_type<F>(
        &self,
        model_type: ModelType,
        metrics_lookup: F,
    ) -> Vec<CandidateItem>
    where
        F: Fn(&str, &str) -> CandidateMetrics,
    {
        let mut out = Vec::new();
        for provider in &self.providers {
            if !provider.enabled {
                continue;
            }
            for model in &provider.models {
                if !model.enabled || model.model_type != model_type {
                    continue;
                }
                out.push(CandidateItem {
                    health: crate::health::unknown(),
                    provider: provider.to_entity_info(),
                    model: model.to_entity_info(),
                    metrics: metrics_lookup(&provider.id, &model.id),
                });
            }
        }
        out
    }

    /// Builds the OpenAI-compatible model list for `/model/{project_slug}/v1/models`:
    /// all enabled `callModels` declared under the project, exposing `slug` as `OpenAI` `id`,
    /// along with `model_type` and unique downstream `endpoint`.
    #[must_use]
    pub fn list_openai_models(&self, project_slug: &str) -> Vec<Value> {
        self.list_openai_models_filtered(project_slug, None)
    }

    /// Builds `/model/{project_slug}/v1/models` optionally filtered by [`ModelType`].
    #[must_use]
    pub fn list_openai_models_filtered(
        &self,
        project_slug: &str,
        filter_type: Option<ModelType>,
    ) -> Vec<Value> {
        let Some(project) = self
            .find_project_by_slug(project_slug)
            .filter(|p| p.enabled)
        else {
            return Vec::new();
        };
        project
            .call_models
            .iter()
            .filter(|cm| {
                cm.enabled
                    && filter_type.is_none_or(|mt| cm.model_type == mt)
                    && (project.allowed_model_types.is_empty()
                        || project.allowed_model_types.contains(&cm.model_type))
            })
            .map(|cm| {
                json!({
                    "id": cm.slug,
                    "object": "model",
                    "owned_by": project.slug,
                    "display_name": cm.name,
                    "model_type": cm.model_type.as_str(),
                    "endpoint": format!("/model/{}{}", project.slug, cm.model_type.endpoint_suffix())
                })
            })
            .collect()
    }

    /// Total count of configured models across all supply providers.
    #[must_use]
    pub fn total_models(&self) -> usize {
        self.providers.iter().map(|p| p.models.len()).sum()
    }

    /// Extracts distinct 3-letter currency codes declared in provider/model `meta` for FX warmup.
    #[must_use]
    pub fn declared_currencies(&self) -> BTreeSet<String> {
        let mut out = BTreeSet::new();
        for p in &self.providers {
            collect_currency_from_meta(&p.compiled.meta, &mut out);
            for m in &p.models {
                collect_currency_from_meta(&m.compiled.meta, &mut out);
            }
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use chrono::{Duration, Utc};

    use super::*;
    use crate::models::{CompiledScriptChain, ProjectConfig};

    fn catalog_with_project(
        api_key: &str,
        previous_api_key: Option<&str>,
        previous_api_key_expires_at: Option<chrono::DateTime<Utc>>,
    ) -> RuntimeCatalog {
        RuntimeCatalog::new(
            vec![],
            vec![ProjectConfig {
                id: "prj_11111111".to_string(),
                slug: "coding".to_string(),
                name: "Coding".to_string(),
                icon: "copilot-color".to_string(),
                enabled: true,
                api_key: api_key.to_string(),
                previous_api_key: previous_api_key.map(str::to_string),
                previous_api_key_expires_at,
                allowed_model_types: vec![],
                scripts: vec![],
                compiled: CompiledScriptChain::default(),
                call_models: vec![],
            }],
            vec![],
        )
    }

    #[test]
    fn rotated_project_key_remains_valid_within_ten_minute_grace_window() {
        let catalog = catalog_with_project(
            "lin-model-AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA",
            Some("lg_old_key"),
            Some(Utc::now() + Duration::minutes(10)),
        );
        assert!(catalog.verify_project_key(
            "coding",
            "lin-model-AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA",
        ));
        assert!(catalog.verify_project_key("coding", "lg_old_key"));
        assert!(!catalog.verify_project_key("coding", "lg_wrong_key"));
    }

    #[test]
    fn expired_rotated_project_key_is_rejected() {
        let catalog = catalog_with_project(
            "lg_new_key",
            Some("lg_old_key"),
            Some(Utc::now() - Duration::seconds(1)),
        );
        assert!(catalog.verify_project_key("coding", "lg_new_key"));
        assert!(!catalog.verify_project_key("coding", "lg_old_key"));
    }
}

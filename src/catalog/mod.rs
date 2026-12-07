//! Configuration catalog snapshot (`RuntimeCatalog`) and `CatalogProvider` abstraction.

pub mod postgres;
pub mod read;
pub mod secrets;
pub mod short_id;
pub mod sync;
pub mod validation;

use std::collections::{BTreeSet, HashMap};

use anyhow::Result;
use async_trait::async_trait;
use serde_json::{Value, json};

use crate::catalog::secrets::tokens_equal;
use crate::models::{
    CallModelConfig, CandidateItem, CandidateMetrics, DirectoryEntry, EntityDirectory, ModelConfig,
    ProjectConfig, ProviderConfig, RouteRuleConfig, infer_model_icon, infer_provider_icon,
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
            directory,
            revision: 0,
        }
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
                    provider: provider.to_entity_info(),
                    model: model.to_entity_info(),
                    metrics: metrics_lookup(&provider.id, &model.id),
                });
            }
        }
        out
    }

    /// Builds the OpenAI-compatible model list for `/model/{project_slug}/v1/models`:
    /// all enabled `callModels` declared under the project, exposing `slug` as `OpenAI` `id`.
    #[must_use]
    pub fn list_openai_models(&self, project_slug: &str) -> Vec<Value> {
        let Some(project) = self
            .find_project_by_slug(project_slug)
            .filter(|p| p.enabled)
        else {
            return Vec::new();
        };
        project
            .call_models
            .iter()
            .filter(|cm| cm.enabled)
            .map(|cm| {
                json!({
                    "id": cm.slug,
                    "object": "model",
                    "owned_by": project.slug,
                    "display_name": cm.name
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

/// Builds a fallback `EntityDirectory` from active in-memory entities (used by unit/e2e tests).
fn build_directory_from_active(
    providers: &[ProviderConfig],
    projects: &[ProjectConfig],
    routes: &[RouteRuleConfig],
) -> EntityDirectory {
    let mut dir = EntityDirectory::default();
    for p in providers {
        dir.providers.insert(
            p.id.clone(),
            DirectoryEntry {
                id: p.id.clone(),
                slug: p.slug.clone(),
                name: p.name.clone(),
                icon: p.icon.clone(),
                parent_id: None,
                is_deleted: false,
                deleted_at: None,
            },
        );
        for m in &p.models {
            dir.models.insert(
                m.id.clone(),
                DirectoryEntry {
                    id: m.id.clone(),
                    slug: m.slug.clone(),
                    name: m.name.clone(),
                    icon: m.icon.clone(),
                    parent_id: Some(p.id.clone()),
                    is_deleted: false,
                    deleted_at: None,
                },
            );
        }
    }
    for proj in projects {
        dir.projects.insert(
            proj.id.clone(),
            DirectoryEntry {
                id: proj.id.clone(),
                slug: proj.slug.clone(),
                name: proj.name.clone(),
                icon: proj.icon.clone(),
                parent_id: None,
                is_deleted: false,
                deleted_at: None,
            },
        );
        for cm in &proj.call_models {
            dir.call_models.insert(
                cm.id.clone(),
                DirectoryEntry {
                    id: cm.id.clone(),
                    slug: cm.slug.clone(),
                    name: cm.name.clone(),
                    icon: cm.icon.clone(),
                    parent_id: Some(proj.id.clone()),
                    is_deleted: false,
                    deleted_at: None,
                },
            );
        }
    }
    for r in routes {
        dir.routes.insert(
            r.id.clone(),
            DirectoryEntry {
                id: r.id.clone(),
                slug: r.slug.clone(),
                name: r.name.clone(),
                icon: r.icon.clone(),
                parent_id: None,
                is_deleted: false,
                deleted_at: None,
            },
        );
    }
    dir
}

impl EntityDirectory {
    /// Resolves `(slug, name, icon, is_deleted)` for a provider short-hash ID.
    #[must_use]
    pub fn provider_display(&self, id: &str) -> (String, String, String, bool) {
        if let Some(entry) = self.providers.get(id) {
            (
                entry.slug.clone(),
                entry.name.clone(),
                entry.icon.clone(),
                entry.is_deleted,
            )
        } else {
            (
                id.to_string(),
                id.to_string(),
                infer_provider_icon(id, id),
                false,
            )
        }
    }

    /// Resolves `(slug, name, icon, is_deleted)` for a provider model short-hash ID.
    #[must_use]
    pub fn model_display(
        &self,
        provider_id: &str,
        model_id: &str,
    ) -> (String, String, String, bool) {
        if let Some(entry) = self.models.get(model_id) {
            (
                entry.slug.clone(),
                entry.name.clone(),
                entry.icon.clone(),
                entry.is_deleted,
            )
        } else {
            let p_icon = self.provider_display(provider_id).2;
            (
                model_id.to_string(),
                model_id.to_string(),
                infer_model_icon(model_id, model_id, &p_icon),
                false,
            )
        }
    }

    /// Resolves `(slug, name, icon, is_deleted)` for a project short-hash ID.
    #[must_use]
    pub fn project_display(&self, id: &str) -> (String, String, String, bool) {
        if let Some(entry) = self.projects.get(id) {
            (
                entry.slug.clone(),
                entry.name.clone(),
                entry.icon.clone(),
                entry.is_deleted,
            )
        } else {
            (
                id.to_string(),
                id.to_string(),
                "copilot-color".to_string(),
                false,
            )
        }
    }

    /// Resolves `(slug, name, icon, is_deleted)` for a call model short-hash ID.
    #[must_use]
    pub fn call_model_display(&self, id: &str) -> (String, String, String, bool) {
        if let Some(entry) = self.call_models.get(id) {
            (
                entry.slug.clone(),
                entry.name.clone(),
                entry.icon.clone(),
                entry.is_deleted,
            )
        } else {
            (id.to_string(), id.to_string(), "openai".to_string(), false)
        }
    }

    /// Resolves `(slug, name, is_deleted)` for an optional route rule short-hash ID.
    #[must_use]
    pub fn route_display(&self, id: Option<&str>) -> Option<(String, String, bool)> {
        let id = id?;
        if let Some(entry) = self.routes.get(id) {
            Some((entry.slug.clone(), entry.name.clone(), entry.is_deleted))
        } else {
            Some((id.to_string(), id.to_string(), false))
        }
    }
}

/// Inspects `meta.currency` and `meta.pricing.currency` for 3-letter ISO currency codes.
fn collect_currency_from_meta(meta: &serde_json::Map<String, Value>, out: &mut BTreeSet<String>) {
    let candidates = [
        meta.get("currency").and_then(Value::as_str),
        meta.get("pricing")
            .and_then(|p| p.get("currency"))
            .and_then(Value::as_str),
    ];
    for c in candidates.into_iter().flatten() {
        let upper = c.trim().to_ascii_uppercase();
        if upper.len() == 3 && upper.bytes().all(|b| b.is_ascii_uppercase()) {
            out.insert(upper);
        }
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
            "lg_new_key",
            Some("lg_old_key"),
            Some(Utc::now() + Duration::minutes(10)),
        );
        assert!(catalog.verify_project_key("coding", "lg_new_key"));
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

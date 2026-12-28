//! Entity directory projections and helpers used to build catalog snapshots.

use std::collections::BTreeSet;

use serde_json::Value;

use crate::models::{
    DirectoryEntry, EntityDirectory, McpEndpointConfig, McpRouteConfig, McpServerConfig,
    ProjectConfig, ProviderConfig, RouteRuleConfig, infer_model_icon, infer_provider_icon,
};

/// Builds a fallback `EntityDirectory` from active in-memory entities (used by unit/e2e tests).
pub(super) fn build_directory_from_active(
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

/// Populates MCP directory entries from active MCP servers, endpoints, and routes.
pub(super) fn extend_directory_with_mcp(
    dir: &mut EntityDirectory,
    mcp_servers: &[McpServerConfig],
    mcp_endpoints: &[McpEndpointConfig],
    mcp_routes: &[McpRouteConfig],
) {
    for s in mcp_servers {
        dir.mcp_servers.insert(
            s.id.clone(),
            DirectoryEntry {
                id: s.id.clone(),
                slug: s.slug.clone(),
                name: s.name.clone(),
                icon: s.icon.clone(),
                parent_id: None,
                is_deleted: false,
                deleted_at: None,
            },
        );
        for t in &s.tool_overrides {
            dir.mcp_tools.insert(
                t.id.clone(),
                DirectoryEntry {
                    id: t.id.clone(),
                    slug: t.slug.clone(),
                    name: t.name.clone(),
                    icon: t.icon.clone(),
                    parent_id: Some(s.id.clone()),
                    is_deleted: false,
                    deleted_at: None,
                },
            );
        }
    }
    for e in mcp_endpoints {
        dir.mcp_endpoints.insert(
            e.id.clone(),
            DirectoryEntry {
                id: e.id.clone(),
                slug: e.slug.clone(),
                name: e.name.clone(),
                icon: e.icon.clone(),
                parent_id: None,
                is_deleted: false,
                deleted_at: None,
            },
        );
    }
    for r in mcp_routes {
        dir.mcp_routes.insert(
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
        if id == "system" {
            return (id.into(), "系统".into(), "system".into(), false);
        }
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
        if id == "health_probe" {
            return (id.into(), "健康检测".into(), String::new(), false);
        }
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

    /// Resolves `(slug, name, icon, is_deleted)` for an MCP server short-hash ID.
    #[must_use]
    pub fn mcp_server_display(&self, id: &str) -> (String, String, String, bool) {
        if let Some(entry) = self.mcp_servers.get(id) {
            let icon = if id == "msv_00000000"
                && matches!(entry.icon.as_str(), "" | "terminal" | "mcpso-color" | "mcp")
            {
                "system".to_string()
            } else {
                entry.icon.clone()
            };
            (
                entry.slug.clone(),
                entry.name.clone(),
                icon,
                entry.is_deleted,
            )
        } else {
            let icon = if id == "msv_00000000" {
                "system".to_string()
            } else {
                "plug".to_string()
            };
            (id.to_string(), id.to_string(), icon, false)
        }
    }

    /// Resolves `(slug, name, icon, is_deleted)` for an MCP endpoint short-hash ID.
    #[must_use]
    pub fn mcp_endpoint_display(&self, id: &str) -> (String, String, String, bool) {
        if id == "system" {
            return (id.into(), "系统".into(), "system".into(), false);
        }
        if let Some(entry) = self.mcp_endpoints.get(id) {
            let icon = if id == "mep_00000000" && entry.icon.trim().is_empty() {
                "system".to_string()
            } else {
                entry.icon.clone()
            };
            (
                entry.slug.clone(),
                entry.name.clone(),
                icon,
                entry.is_deleted,
            )
        } else {
            let icon = if id == "mep_00000000" {
                "system".to_string()
            } else {
                "webhook".to_string()
            };
            (id.to_string(), id.to_string(), icon, false)
        }
    }

    /// Resolves `(slug, name, icon, is_deleted)` for an MCP route short-hash ID.
    #[must_use]
    pub fn mcp_route_display(&self, id: &str) -> (String, String, String, bool) {
        if let Some(entry) = self.mcp_routes.get(id) {
            (
                entry.slug.clone(),
                entry.name.clone(),
                entry.icon.clone(),
                entry.is_deleted,
            )
        } else {
            (id.to_string(), id.to_string(), "route".to_string(), false)
        }
    }

    /// Resolves `(slug, name, icon, is_deleted)` for an MCP tool override short-hash ID.
    #[must_use]
    pub fn mcp_tool_display(&self, id: &str) -> (String, String, String, bool) {
        if let Some(entry) = self.mcp_tools.get(id) {
            (
                entry.slug.clone(),
                entry.name.clone(),
                entry.icon.clone(),
                entry.is_deleted,
            )
        } else {
            (id.to_string(), id.to_string(), "wrench".to_string(), false)
        }
    }
}

/// Inspects `meta.currency` and `meta.pricing.currency` for 3-letter ISO currency codes.
pub(super) fn collect_currency_from_meta(
    meta: &serde_json::Map<String, Value>,
    out: &mut BTreeSet<String>,
) {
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

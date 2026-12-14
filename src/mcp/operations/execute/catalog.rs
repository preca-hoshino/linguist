//! Active runtime-catalog resolution without secrets or script source.

use anyhow::{Result, bail};
use serde_json::{Map, Value, json};

use crate::catalog::RuntimeCatalog;
use crate::mcp::auth::{McpAccessPolicy, McpScope};
use crate::mcp::dispatcher::McpApiResponse;
use crate::state::AppState;

use super::common::{
    optional_nonempty_string, positive_integer, reject_unknown_keys,
    validate_argument_string_lengths,
};

/// Resolves a bounded set of active directory entities using exact predicates.
pub(super) fn execute_catalog_resolve(
    state: &AppState,
    policy: McpAccessPolicy,
    args: &Map<String, Value>,
) -> Result<McpApiResponse> {
    reject_unknown_keys(args, &["id", "kind", "slug", "owner", "limit"])?;
    validate_argument_string_lengths(args, &["id", "kind", "slug", "owner"], 256)?;
    let limit = usize::try_from(positive_integer(args.get("limit"), 5, 5, "limit")?).unwrap_or(5);
    let id = optional_nonempty_string(args, "id")?;
    let slug = optional_nonempty_string(args, "slug")?;
    let kind = optional_nonempty_string(args, "kind")?
        .map(normalize_entity_kind)
        .transpose()?;
    let owner = optional_nonempty_string(args, "owner")?;
    if id.is_some() == slug.is_some() {
        bail!("provide exactly one of args.id or args.slug")
    }
    if slug.is_some() && kind.is_none() {
        bail!("args.kind is required with args.slug")
    }
    let catalog = state.catalog.load();
    let body = resolve_catalog_entity(&catalog, policy, id, kind, slug, owner, limit);
    Ok(McpApiResponse { status: 200, body })
}

/// Resolves entries from the active runtime snapshot without reading secrets or script source.
fn resolve_catalog_entity(
    catalog: &RuntimeCatalog,
    policy: McpAccessPolicy,
    id: Option<&str>,
    kind: Option<&str>,
    slug: Option<&str>,
    owner: Option<&str>,
    limit: usize,
) -> Value {
    let filter = CatalogResolveFilter {
        id,
        kind,
        slug,
        owner,
    };
    let mut result = CatalogCandidateSet::new(filter, limit);
    if policy.allows_scope(McpScope::ModelCatalog) {
        for provider in &catalog.providers {
            result.consider(
                "provider",
                &provider.id,
                &provider.slug,
                &provider.name,
                provider.enabled,
                None,
            );
            for model in &provider.models {
                result.consider(
                    "provider_model",
                    &model.id,
                    &model.slug,
                    &model.name,
                    model.enabled,
                    Some((&provider.id, &provider.slug)),
                );
            }
        }
        for project in &catalog.projects {
            result.consider(
                "project",
                &project.id,
                &project.slug,
                &project.name,
                project.enabled,
                None,
            );
            for model in &project.call_models {
                result.consider(
                    "project_model",
                    &model.id,
                    &model.slug,
                    &model.name,
                    model.enabled,
                    Some((&project.id, &project.slug)),
                );
            }
        }
        for route in &catalog.routes {
            result.consider(
                "route",
                &route.id,
                &route.slug,
                &route.name,
                route.enabled,
                None,
            );
        }
    }
    if policy.allows_scope(McpScope::McpCatalog) {
        for srv in &catalog.mcp_servers {
            result.consider(
                "mcp_server",
                &srv.id,
                &srv.slug,
                &srv.name,
                srv.enabled,
                None,
            );
        }
        for ep in &catalog.mcp_endpoints {
            result.consider(
                "mcp_endpoint",
                &ep.id,
                &ep.slug,
                &ep.name,
                ep.enabled,
                None,
            );
        }
        for rt in &catalog.mcp_routes {
            result.consider(
                "mcp_route",
                &rt.id,
                &rt.slug,
                &rt.name,
                rt.enabled,
                None,
            );
        }
    }
    result.into_value()
}

/// Exact predicates used to resolve catalog IDs, slugs, kinds, and owners.
struct CatalogResolveFilter<'a> {
    /// Exact catalog entity ID, if provided.
    id: Option<&'a str>,
    /// Normalized entity kind, if provided.
    kind: Option<&'a str>,
    /// Exact entity slug, if provided.
    slug: Option<&'a str>,
    /// Exact parent ID or slug; root entities do not match when this filter is supplied.
    owner: Option<&'a str>,
}

impl CatalogResolveFilter<'_> {
    /// Checks all supplied filters against one entity and its optional parent.
    fn matches(
        &self,
        candidate_kind: &str,
        candidate_id: &str,
        candidate_slug: &str,
        parent: Option<(&str, &str)>,
    ) -> bool {
        self.id.is_none_or(|id| candidate_id == id)
            && self.kind.is_none_or(|kind| candidate_kind == kind)
            && self.slug.is_none_or(|slug| candidate_slug == slug)
            && self
                .owner
                .is_none_or(|owner| parent.is_some_and(|(id, slug)| id == owner || slug == owner))
    }
}

/// Retains bounded sorted candidates while counting every exact match.
struct CatalogCandidateSet<'a> {
    /// Exact predicates selected by the caller.
    filter: CatalogResolveFilter<'a>,
    /// Sorted sanitized candidates retained up to the output limit.
    items: Vec<Value>,
    /// Total number of exact matches, including candidates not retained.
    matched: usize,
    /// Maximum number of result candidates to retain.
    limit: usize,
}

impl<'a> CatalogCandidateSet<'a> {
    /// Creates a bounded result accumulator.
    fn new(filter: CatalogResolveFilter<'a>, limit: usize) -> Self {
        Self {
            filter,
            items: Vec::with_capacity(limit.min(5)),
            matched: 0,
            limit,
        }
    }

    /// Adds a matching candidate and retains only the first results in stable order.
    fn consider(
        &mut self,
        kind: &str,
        id: &str,
        slug: &str,
        name: &str,
        enabled: bool,
        parent: Option<(&str, &str)>,
    ) {
        if !self.filter.matches(kind, id, slug, parent) {
            return;
        }
        self.matched = self.matched.saturating_add(1);
        let candidate = entity_candidate(kind, id, slug, name, enabled, parent);
        let index = self
            .items
            .binary_search_by(|item| compare_catalog_candidates(item, &candidate))
            .unwrap_or_else(|index| index);
        if index < self.limit {
            self.items.insert(index, candidate);
            self.items.truncate(self.limit);
        }
    }

    /// Produces the response object with pagination metadata.
    fn into_value(self) -> Value {
        json!({ "items": self.items, "hasMore": self.matched > self.limit, "matched": self.matched })
    }
}

/// Compares catalog entities in the stable result order.
fn compare_catalog_candidates(left: &Value, right: &Value) -> std::cmp::Ordering {
    left["kind"]
        .as_str()
        .cmp(&right["kind"].as_str())
        .then_with(|| left["slug"].as_str().cmp(&right["slug"].as_str()))
        .then_with(|| left["id"].as_str().cmp(&right["id"].as_str()))
}

/// Builds a sanitized result item for one entity, without scripts, metadata or credentials.
pub(super) fn entity_candidate(
    kind: &str,
    id: &str,
    slug: &str,
    name: &str,
    enabled: bool,
    owner: Option<(&str, &str)>,
) -> Value {
    let owner = owner.map(|(id, slug)| json!({ "id": id, "slug": slug }));
    json!({ "kind": kind, "id": id, "slug": slug, "name": name, "enabled": enabled, "owner": owner })
}

/// Normalizes supported human-facing entity kind aliases.
fn normalize_entity_kind(kind: &str) -> Result<&'static str> {
    match kind {
        "provider" | "providers" => Ok("provider"),
        "provider_model" | "provider-model" | "provider-models" => Ok("provider_model"),
        "project" | "projects" => Ok("project"),
        "project_model" | "project-model" | "project-models" | "model" => Ok("project_model"),
        "route" | "routes" => Ok("route"),
        "mcp_server" | "mcp-server" | "mcp-servers" | "server" => Ok("mcp_server"),
        "mcp_endpoint" | "mcp-endpoint" | "mcp-endpoints" | "endpoint" => Ok("mcp_endpoint"),
        "mcp_route" | "mcp-route" | "mcp-routes" => Ok("mcp_route"),
        _ => bail!("unsupported catalog kind '{kind}'"),
    }
}

#[cfg(test)]
mod tests {
    use super::CatalogResolveFilter;

    #[test]
    fn owner_filter_matches_child_parent_id_or_slug_but_never_root_entities() {
        let filter = CatalogResolveFilter {
            id: None,
            kind: None,
            slug: None,
            owner: Some("parent-id"),
        };
        assert!(filter.matches(
            "provider_model",
            "model",
            "model",
            Some(("parent-id", "parent-slug"))
        ));

        let filter = CatalogResolveFilter {
            id: None,
            kind: None,
            slug: None,
            owner: Some("parent-slug"),
        };
        assert!(filter.matches(
            "provider_model",
            "model",
            "model",
            Some(("parent-id", "parent-slug"))
        ));
        assert!(!filter.matches("provider", "root", "root", None));
        assert!(!filter.matches(
            "provider_model",
            "model",
            "model",
            Some(("other-id", "other-slug"))
        ));
    }
}

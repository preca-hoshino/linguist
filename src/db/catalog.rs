//! PostgreSQL is the sole authoritative catalog store for Linguist v0.3.0.

pub mod read;
mod snapshot;
pub mod write;

use anyhow::{Context, Result, ensure};
use async_trait::async_trait;
use chrono::{DateTime, Utc};
use serde::Serialize;
use sqlx::{FromRow, PgPool, Postgres, Transaction};

use crate::catalog::secrets::CatalogSecrets;
use crate::catalog::{CatalogProvider, RuntimeCatalog, validation};
use crate::models::{
    CallModelConfig, DeclarativeRouteConfig, McpEndpointBindingConfig, McpEndpointConfig,
    McpRouteConfig, McpServerConfig, McpToolOverrideConfig, McpTransportType, ModelConfig,
    ModelType, ProjectConfig, ProviderConfig, RouteRuleConfig,
};
use crate::script_engine::ScriptEngine;
use crate::script_engine::compiler::ScriptScope;

/// PostgreSQL-backed gateway snapshot loader and read/write catalog store.
#[derive(Debug, Clone)]
pub struct PgCatalogProvider {
    /// Database connection pool.
    pub(crate) pool: PgPool,
    /// Instance-wide catalog key material.
    pub(crate) secrets: CatalogSecrets,
    /// Script compiler for validating and extracting `tags`, `meta`, and hooks.
    pub(crate) engine: ScriptEngine,
}

/// Catalog state as reported to the operator.
#[derive(Debug, FromRow, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CatalogStatus {
    /// Current database revision; zero means an empty fresh database.
    pub(crate) revision: i64,
    /// Last successful catalog mutation timestamp.
    pub(crate) updated_at: Option<DateTime<Utc>>,
}

impl PgCatalogProvider {
    /// Creates a catalog store using the shared PostgreSQL pool.
    #[must_use]
    pub const fn new(pool: PgPool, secrets: CatalogSecrets, engine: ScriptEngine) -> Self {
        Self {
            pool,
            secrets,
            engine,
        }
    }

    /// Verifies that the database has been upgraded to the v0.3.0 short-hash schema before serving traffic.
    ///
    /// # Errors
    /// Returns an error if the database is still on v0.2 (`schema_version < 3`) or uninitialized.
    pub async fn ensure_v3_schema(&self) -> Result<()> {
        let ver: Option<i32> =
            sqlx::query_scalar("SELECT schema_version FROM catalog_state WHERE singleton")
                .fetch_optional(&self.pool)
                .await
                .context("failed to query catalog_state.schema_version")?;
        ensure!(
            ver == Some(3),
            "Database catalog schema is not on v0.3 (found schema_version={ver:?}); ensure SQLx migrations have been applied."
        );
        Ok(())
    }

    /// Returns the committed revision without loading or compiling scripts.
    ///
    /// # Errors
    /// Returns an error if the query fails.
    pub async fn revision(&self) -> Result<i64, sqlx::Error> {
        sqlx::query_scalar("SELECT revision FROM catalog_state WHERE singleton")
            .fetch_one(&self.pool)
            .await
    }
}

#[async_trait]
impl CatalogProvider for PgCatalogProvider {
    #[allow(clippy::too_many_lines)]
    async fn load_catalog(&self) -> Result<RuntimeCatalog> {
        self.ensure_v3_schema().await?;
        let raw = self.read_snapshot().await?;
        let engine = self.engine.clone();
        tokio::task::spawn_blocking(move || {
            let mut providers = Vec::with_capacity(raw.providers.len());
            for p in raw.providers {
                let mut compiled = engine
                    .compile_chain(&p.scripts, ScriptScope::Provider)
                    .with_context(|| {
                        format!("invalid scripts on provider '{}' ({})", p.slug, p.id)
                    })?;
                let parent = script_entity(&p.id, &p.name, &p.slug, &p.icon);
                set_script_owner(&mut compiled, "provider", &parent, None);
                let mut models = Vec::with_capacity(p.models.len());
                for m in p.models {
                    let mut m_comp = engine
                        .compile_chain(&m.scripts, ScriptScope::Model)
                        .with_context(|| {
                            format!(
                                "invalid scripts on model '{}/{}' ({})",
                                p.slug, m.slug, m.id
                            )
                        })?;
                    set_script_owner(
                        &mut m_comp,
                        "model",
                        &script_entity(&m.id, &m.name, &m.slug, &m.icon),
                        Some(&parent),
                    );
                    models.push(ModelConfig {
                        id: m.id,
                        provider_id: m.provider_id,
                        slug: m.slug,
                        name: m.name,
                        icon: m.icon,
                        enabled: m.enabled,
                        model_type: ModelType::parse(&m.model_type).unwrap_or_default(),
                        scripts: m.scripts,
                        compiled: m_comp,
                    });
                }
                providers.push(ProviderConfig {
                    id: p.id,
                    slug: p.slug,
                    name: p.name,
                    icon: p.icon,
                    enabled: p.enabled,
                    api_key: p.api_key,
                    scripts: p.scripts,
                    compiled,
                    models,
                });
            }

            let mut projects = Vec::with_capacity(raw.projects.len());
            for proj in raw.projects {
                let mut compiled = engine
                    .compile_chain(&proj.scripts, ScriptScope::Project)
                    .with_context(|| {
                        format!("invalid scripts on project '{}' ({})", proj.slug, proj.id)
                    })?;
                let parent = script_entity(&proj.id, &proj.name, &proj.slug, &proj.icon);
                set_script_owner(&mut compiled, "project", &parent, None);
                let mut call_models = Vec::with_capacity(proj.call_models.len());
                for cm in proj.call_models {
                    let mut cm_comp = engine
                        .compile_chain(&cm.scripts, ScriptScope::CallModel)
                        .with_context(|| {
                            format!(
                                "invalid scripts on callModel '{}/{}' ({})",
                                proj.slug, cm.slug, cm.id
                            )
                        })?;
                    set_script_owner(
                        &mut cm_comp,
                        "callModel",
                        &script_entity(&cm.id, &cm.name, &cm.slug, &cm.icon),
                        Some(&parent),
                    );
                    call_models.push(CallModelConfig {
                        id: cm.id,
                        project_id: cm.project_id,
                        slug: cm.slug,
                        name: cm.name,
                        icon: cm.icon,
                        enabled: cm.enabled,
                        model_type: ModelType::parse(&cm.model_type).unwrap_or_default(),
                        scripts: cm.scripts,
                        compiled: cm_comp,
                    });
                }
                let allowed_model_types = proj
                    .allowed_model_types
                    .iter()
                    .filter_map(|raw| ModelType::parse(raw))
                    .collect();
                projects.push(ProjectConfig {
                    id: proj.id,
                    slug: proj.slug,
                    name: proj.name,
                    icon: proj.icon,
                    enabled: proj.enabled,
                    api_key: proj.api_key,
                    previous_api_key: proj.previous_api_key,
                    previous_api_key_expires_at: proj.previous_api_key_expires_at,
                    allowed_model_types,
                    scripts: proj.scripts,
                    compiled,
                    call_models,
                });
            }

            let mut routes = Vec::with_capacity(raw.routes.len());
            for r in raw.routes {
                let mut compiled = engine
                    .compile_chain(&r.scripts, ScriptScope::Route)
                    .with_context(|| format!("invalid scripts on route '{}' ({})", r.slug, r.id))?;
                set_script_owner(
                    &mut compiled,
                    "route",
                    &script_entity(&r.id, &r.name, &r.slug, &r.icon),
                    None,
                );
                let route_config = r
                    .route_config
                    .and_then(|val| serde_json::from_value::<DeclarativeRouteConfig>(val).ok());
                routes.push(RouteRuleConfig {
                    id: r.id,
                    slug: r.slug,
                    name: r.name,
                    icon: r.icon,
                    enabled: r.enabled,
                    position: r.position,
                    model_type: r.model_type.as_deref().and_then(ModelType::parse),
                    route_config,
                    scripts: r.scripts,
                    compiled,
                });
            }

            let mut mcp_servers = Vec::with_capacity(raw.mcp_servers.len());
            for s in raw.mcp_servers {
                let mut compiled = engine
                    .compile_chain(&s.scripts, ScriptScope::McpServer)
                    .with_context(|| {
                        format!("invalid scripts on mcpServer '{}' ({})", s.slug, s.id)
                    })?;
                let parent = script_entity(&s.id, &s.name, &s.slug, &s.icon);
                set_script_owner(&mut compiled, "mcpServer", &parent, None);
                let mut tool_overrides = Vec::with_capacity(s.tool_overrides.len());
                for t in s.tool_overrides {
                    let mut t_comp = engine
                        .compile_chain(&t.scripts, ScriptScope::McpTool)
                        .with_context(|| {
                            format!(
                                "invalid scripts on mcpTool '{}/{}' ({})",
                                s.slug, t.slug, t.id
                            )
                        })?;
                    set_script_owner(
                        &mut t_comp,
                        "mcpTool",
                        &script_entity(&t.id, &t.name, &t.slug, &t.icon),
                        Some(&parent),
                    );
                    tool_overrides.push(McpToolOverrideConfig {
                        id: t.id,
                        mcp_server_id: t.mcp_server_id,
                        slug: t.slug,
                        name: t.name,
                        icon: t.icon,
                        enabled: t.enabled,
                        description: t.description,
                        scripts: t.scripts,
                        compiled: t_comp,
                    });
                }
                let transport_type = McpTransportType::parse(&s.transport_type)
                    .unwrap_or(McpTransportType::StreamableHttp);
                mcp_servers.push(McpServerConfig {
                    id: s.id,
                    slug: s.slug,
                    name: s.name,
                    icon: s.icon,
                    enabled: s.enabled,
                    is_system: s.is_system,
                    transport_type,
                    transport_config: s.transport_config,
                    credentials: s.credentials,
                    health_enabled: s.health_enabled,
                    health_mode: s.health_mode,
                    health_tool_name: s.health_tool_name,
                    health_tool_args: s.health_tool_args,
                    scripts: s.scripts,
                    compiled,
                    tool_overrides,
                });
            }

            let mut mcp_endpoints = Vec::with_capacity(raw.mcp_endpoints.len());
            for e in raw.mcp_endpoints {
                let mut compiled = engine
                    .compile_chain(&e.scripts, ScriptScope::McpEndpoint)
                    .with_context(|| {
                        format!("invalid scripts on mcpEndpoint '{}' ({})", e.slug, e.id)
                    })?;
                set_script_owner(
                    &mut compiled,
                    "mcpEndpoint",
                    &script_entity(&e.id, &e.name, &e.slug, &e.icon),
                    None,
                );
                let bindings = e
                    .bindings
                    .into_iter()
                    .map(|b| McpEndpointBindingConfig {
                        id: b.id,
                        endpoint_id: b.endpoint_id,
                        mcp_server_id: b.mcp_server_id,
                        fallback_server_id: b.fallback_server_id,
                        position: b.position,
                        enabled: b.enabled,
                        namespace_prefix: b.namespace_prefix,
                        allow_tools: b.allow_tools,
                        deny_tools: b.deny_tools,
                        read_only_only: b.read_only_only,
                    })
                    .collect();
                mcp_endpoints.push(McpEndpointConfig {
                    id: e.id,
                    slug: e.slug,
                    name: e.name,
                    icon: e.icon,
                    enabled: e.enabled,
                    is_system: e.is_system,
                    api_key: e.api_key,
                    previous_api_key: e.previous_api_key,
                    previous_api_key_expires_at: e.previous_api_key_expires_at,
                    allow_query_token: e.allow_query_token,
                    scripts: e.scripts,
                    compiled,
                    bindings,
                });
            }

            let mut mcp_routes = Vec::with_capacity(raw.mcp_routes.len());
            for r in raw.mcp_routes {
                let mut compiled = engine
                    .compile_chain(&r.scripts, ScriptScope::McpRoute)
                    .with_context(|| {
                        format!("invalid scripts on mcpRoute '{}' ({})", r.slug, r.id)
                    })?;
                set_script_owner(
                    &mut compiled,
                    "mcpRoute",
                    &script_entity(&r.id, &r.name, &r.slug, &r.icon),
                    None,
                );
                mcp_routes.push(McpRouteConfig {
                    id: r.id,
                    slug: r.slug,
                    name: r.name,
                    icon: r.icon,
                    enabled: r.enabled,
                    position: r.position,
                    scripts: r.scripts,
                    compiled,
                });
            }

            let catalog = RuntimeCatalog::new(providers, projects, routes)
                .with_mcp(mcp_servers, mcp_endpoints, mcp_routes)
                .with_directory(raw.directory)
                .with_revision(raw.revision);
            validation::validate(&catalog)?;
            Ok(catalog)
        })
        .await
        .context("PostgreSQL catalog compilation task failed")?
    }
}

/// Copies non-sensitive display metadata into each immutable compiled catalog snapshot.
fn script_entity(id: &str, name: &str, slug: &str, icon: &str) -> crate::models::ScriptOwnerEntity {
    crate::models::ScriptOwnerEntity {
        id: id.to_string(),
        name: name.to_string(),
        slug: slug.to_string(),
        icon: icon.to_string(),
    }
}

/// Associates compiled units with the catalog object that owns them.
fn set_script_owner(
    chain: &mut crate::models::CompiledScriptChain,
    kind: &str,
    entity: &crate::models::ScriptOwnerEntity,
    parent: Option<&crate::models::ScriptOwnerEntity>,
) {
    for unit in &mut chain.units {
        unit.owner = Some(crate::models::ScriptOwner {
            kind: kind.to_string(),
            entity: entity.clone(),
            parent: parent.cloned(),
        });
    }
}

/// Uses a consistent `REPEATABLE READ` snapshot for reads.
pub(crate) async fn begin_read(pool: &PgPool) -> Result<Transaction<'_, Postgres>, sqlx::Error> {
    let mut tx = pool.begin().await?;
    sqlx::query("SET TRANSACTION ISOLATION LEVEL REPEATABLE READ READ ONLY")
        .execute(&mut *tx)
        .await?;
    Ok(tx)
}

/// Fetches the database-visible catalog status.
pub(crate) async fn catalog_status(pool: &PgPool) -> Result<CatalogStatus, sqlx::Error> {
    sqlx::query_as("SELECT revision, updated_at FROM catalog_state WHERE singleton")
        .fetch_one(pool)
        .await
}

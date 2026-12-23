//! Consistent PostgreSQL catalog snapshot loading and row projections.

use std::collections::HashMap;

use anyhow::{Result, ensure};
use chrono::{DateTime, Utc};
use sqlx::{FromRow, Postgres, Transaction};

use crate::models::{DirectoryEntry, EntityDirectory, ScriptItem};

use super::{PgCatalogProvider, begin_read};

impl PgCatalogProvider {
    /// Reads one committed snapshot consistently from PostgreSQL.
    pub(super) async fn read_snapshot(&self) -> Result<RawLoadedCatalog> {
        let mut tx = begin_read(&self.pool).await?;
        let (revision, key_tag) = sqlx::query_as::<_, (i64, Option<Vec<u8>>)>(
            "SELECT revision, key_tag FROM catalog_state WHERE singleton",
        )
        .fetch_one(&mut *tx)
        .await?;

        if let Some(tag) = key_tag.as_deref() {
            ensure!(
                tag == self.secrets.key_tag().as_slice(),
                "LINGUIST_CATALOG_KEY does not match the PostgreSQL catalog"
            );
        }

        let scripts_by_owner = read_active_scripts(&mut tx, &self.secrets).await?;
        let mut directory = EntityDirectory::default();
        let providers = self
            .read_providers(&mut tx, &scripts_by_owner, &mut directory)
            .await?;
        let projects = read_projects(&mut tx, &scripts_by_owner, &mut directory).await?;
        let routes = read_routes(&mut tx, &scripts_by_owner, &mut directory).await?;
        let mcp_servers = self
            .read_mcp_servers(&mut tx, &scripts_by_owner, &mut directory)
            .await?;
        let mcp_endpoints = read_mcp_endpoints(&mut tx, &scripts_by_owner, &mut directory).await?;
        let mcp_routes = read_mcp_routes(&mut tx, &scripts_by_owner, &mut directory).await?;
        tx.commit().await?;

        Ok(RawLoadedCatalog {
            revision,
            providers,
            projects,
            routes,
            mcp_servers,
            mcp_endpoints,
            mcp_routes,
            directory,
        })
    }

    /// Loads supply-side providers and models (populating `directory` with both active and soft-deleted rows).
    async fn read_providers(
        &self,
        tx: &mut Transaction<'_, Postgres>,
        scripts: &ScriptsByOwner,
        directory: &mut EntityDirectory,
    ) -> Result<Vec<RawProvider>> {
        let mut models_by_provider: HashMap<String, Vec<RawModel>> = HashMap::new();
        for row in sqlx::query_as::<_, ModelRow>(
            "SELECT id, provider_id, slug, name, icon, enabled, model_type, is_deleted, deleted_at \
             FROM catalog_provider_models \
             ORDER BY provider_id, is_deleted ASC, position ASC NULLS LAST, id ASC",
        )
        .fetch_all(&mut **tx)
        .await?
        {
            directory.models.insert(
                row.id.clone(),
                DirectoryEntry {
                    id: row.id.clone(),
                    slug: row.slug.clone(),
                    name: row.name.clone(),
                    icon: row.icon.clone(),
                    parent_id: Some(row.provider_id.clone()),
                    is_deleted: row.is_deleted,
                    deleted_at: row.deleted_at,
                },
            );
            if row.is_deleted {
                continue;
            }
            let unit_scripts = scripts.models.get(&row.id).cloned().unwrap_or_default();
            models_by_provider
                .entry(row.provider_id.clone())
                .or_default()
                .push(RawModel {
                    id: row.id,
                    provider_id: row.provider_id,
                    slug: row.slug,
                    name: row.name,
                    icon: row.icon,
                    enabled: row.enabled,
                    model_type: row.model_type,
                    scripts: unit_scripts,
                });
        }

        let rows = sqlx::query_as::<_, ProviderRow>(
            "SELECT id, slug, name, icon, enabled, encrypted_key, is_deleted, deleted_at \
             FROM catalog_providers \
             ORDER BY is_deleted ASC, position ASC NULLS LAST, id ASC",
        )
        .fetch_all(&mut **tx)
        .await?;

        let mut active = Vec::new();
        for row in rows {
            directory.providers.insert(
                row.id.clone(),
                DirectoryEntry {
                    id: row.id.clone(),
                    slug: row.slug.clone(),
                    name: row.name.clone(),
                    icon: row.icon.clone(),
                    parent_id: None,
                    is_deleted: row.is_deleted,
                    deleted_at: row.deleted_at,
                },
            );
            if row.is_deleted {
                continue;
            }
            let api_key = self.secrets.open_provider(&row.id, row.encrypted_key)?;
            let models = models_by_provider.remove(&row.id).unwrap_or_default();
            let unit_scripts = scripts.providers.get(&row.id).cloned().unwrap_or_default();
            active.push(RawProvider {
                id: row.id,
                slug: row.slug,
                name: row.name,
                icon: row.icon,
                enabled: row.enabled,
                api_key,
                scripts: unit_scripts,
                models,
            });
        }
        Ok(active)
    }

    /// Loads supply-side MCP servers and tool overrides.
    async fn read_mcp_servers(
        &self,
        tx: &mut Transaction<'_, Postgres>,
        scripts: &ScriptsByOwner,
        directory: &mut EntityDirectory,
    ) -> Result<Vec<RawMcpServer>> {
        let mut tools_by_server: HashMap<String, Vec<RawMcpToolOverride>> = HashMap::new();
        for row in sqlx::query_as::<_, McpToolRow>(
            "SELECT id, mcp_server_id, slug, name, icon, enabled, description, is_deleted, deleted_at \
             FROM catalog_mcp_tool_overrides \
             ORDER BY mcp_server_id, is_deleted ASC, position ASC NULLS LAST, id ASC",
        )
        .fetch_all(&mut **tx)
        .await?
        {
            directory.mcp_tools.insert(
                row.id.clone(),
                DirectoryEntry {
                    id: row.id.clone(),
                    slug: row.slug.clone(),
                    name: row.name.clone(),
                    icon: row.icon.clone(),
                    parent_id: Some(row.mcp_server_id.clone()),
                    is_deleted: row.is_deleted,
                    deleted_at: row.deleted_at,
                },
            );
            if row.is_deleted {
                continue;
            }
            let unit_scripts = scripts.mcp_tools.get(&row.id).cloned().unwrap_or_default();
            tools_by_server
                .entry(row.mcp_server_id.clone())
                .or_default()
                .push(RawMcpToolOverride {
                    id: row.id,
                    mcp_server_id: row.mcp_server_id,
                    slug: row.slug,
                    name: row.name,
                    icon: row.icon,
                    enabled: row.enabled,
                    description: row.description,
                    scripts: unit_scripts,
                });
        }

        let rows = sqlx::query_as::<_, McpServerRow>(
            "SELECT id, slug, name, icon, enabled, is_system, transport_type, transport_config, encrypted_credentials, \
                    health_enabled, health_mode, health_tool_name, health_tool_args, is_deleted, deleted_at \
             FROM catalog_mcp_servers \
             ORDER BY is_deleted ASC, is_system DESC, position ASC NULLS LAST, id ASC",
        )
        .fetch_all(&mut **tx)
        .await?;

        let mut active = Vec::new();
        for row in rows {
            directory.mcp_servers.insert(
                row.id.clone(),
                DirectoryEntry {
                    id: row.id.clone(),
                    slug: row.slug.clone(),
                    name: row.name.clone(),
                    icon: row.icon.clone(),
                    parent_id: None,
                    is_deleted: row.is_deleted,
                    deleted_at: row.deleted_at,
                },
            );
            if row.is_deleted {
                continue;
            }
            let raw_creds = self
                .secrets
                .open_provider(&row.id, row.encrypted_credentials)?;
            let credentials = if raw_creds.trim().is_empty() {
                serde_json::json!({ "authType": "none" })
            } else {
                serde_json::from_str(&raw_creds)
                    .unwrap_or_else(|_| serde_json::json!({ "authType": "none" }))
            };
            let tool_overrides = tools_by_server.remove(&row.id).unwrap_or_default();
            let unit_scripts = scripts
                .mcp_servers
                .get(&row.id)
                .cloned()
                .unwrap_or_default();
            active.push(RawMcpServer {
                id: row.id,
                slug: row.slug,
                name: row.name,
                icon: row.icon,
                enabled: row.enabled,
                is_system: row.is_system,
                transport_type: row.transport_type,
                transport_config: row.transport_config,
                credentials,
                health_enabled: row.health_enabled,
                health_mode: row.health_mode,
                health_tool_name: row.health_tool_name,
                health_tool_args: row.health_tool_args,
                scripts: unit_scripts,
                tool_overrides,
            });
        }
        Ok(active)
    }
}

/// Active scripts grouped by owning entity short-hash ID.
#[derive(Default)]
#[allow(clippy::missing_docs_in_private_items)]
struct ScriptsByOwner {
    providers: HashMap<String, Vec<ScriptItem>>,
    models: HashMap<String, Vec<ScriptItem>>,
    projects: HashMap<String, Vec<ScriptItem>>,
    call_models: HashMap<String, Vec<ScriptItem>>,
    routes: HashMap<String, Vec<ScriptItem>>,
    mcp_servers: HashMap<String, Vec<ScriptItem>>,
    mcp_tools: HashMap<String, Vec<ScriptItem>>,
    mcp_endpoints: HashMap<String, Vec<ScriptItem>>,
    mcp_routes: HashMap<String, Vec<ScriptItem>>,
}

/// Loads all non-deleted scripts ordered by `position ASC` and decrypts script-scoped secrets.
async fn read_active_scripts(
    tx: &mut Transaction<'_, Postgres>,
    secrets: &crate::catalog::secrets::CatalogSecrets,
) -> Result<ScriptsByOwner> {
    let rows = sqlx::query_as::<_, ScriptRow>(
        "SELECT id, owner_type, provider_id, provider_model_id, project_id, project_model_id, route_rule_id, \
         mcp_server_id, mcp_tool_id, mcp_endpoint_id, mcp_route_id, \
         slug, name, enabled, code, config, config_version, encrypted_secret_config, has_inspector \
         FROM catalog_scripts \
         WHERE NOT is_deleted \
         ORDER BY position ASC",
    )
    .fetch_all(&mut **tx)
    .await?;

    let mut out = ScriptsByOwner::default();
    for row in rows {
        let opened_secrets = secrets.open_script_secrets(&row.id, row.encrypted_secret_config)?;
        let secret_keys: Vec<String> = opened_secrets.keys().cloned().collect();
        let config_map = row.config.as_object().cloned().unwrap_or_default();
        let item = ScriptItem {
            id: row.id,
            slug: row.slug,
            name: row.name,
            enabled: row.enabled,
            code: row.code,
            config: config_map,
            config_version: row.config_version.max(1),
            secret_values: None,
            secret_keys,
            has_inspector: row.has_inspector,
            resolved_secrets: crate::models::ScriptSecretMap::new(opened_secrets),
        };
        match row.owner_type.as_str() {
            "provider" => {
                if let Some(id) = row.provider_id {
                    out.providers.entry(id).or_default().push(item);
                }
            }
            "provider_model" => {
                if let Some(id) = row.provider_model_id {
                    out.models.entry(id).or_default().push(item);
                }
            }
            "project" => {
                if let Some(id) = row.project_id {
                    out.projects.entry(id).or_default().push(item);
                }
            }
            "project_model" => {
                if let Some(id) = row.project_model_id {
                    out.call_models.entry(id).or_default().push(item);
                }
            }
            "route" => {
                if let Some(id) = row.route_rule_id {
                    out.routes.entry(id).or_default().push(item);
                }
            }
            "mcp_server" => {
                if let Some(id) = row.mcp_server_id {
                    out.mcp_servers.entry(id).or_default().push(item);
                }
            }
            "mcp_tool" => {
                if let Some(id) = row.mcp_tool_id {
                    out.mcp_tools.entry(id).or_default().push(item);
                }
            }
            "mcp_endpoint" => {
                if let Some(id) = row.mcp_endpoint_id {
                    out.mcp_endpoints.entry(id).or_default().push(item);
                }
            }
            "mcp_route" => {
                if let Some(id) = row.mcp_route_id {
                    out.mcp_routes.entry(id).or_default().push(item);
                }
            }
            _ => {}
        }
    }
    Ok(out)
}

/// Loads consumer-side projects and call models (populating `directory` with active and soft-deleted rows).
async fn read_projects(
    tx: &mut Transaction<'_, Postgres>,
    scripts: &ScriptsByOwner,
    directory: &mut EntityDirectory,
) -> Result<Vec<RawProject>> {
    let mut by_project: HashMap<String, Vec<RawCallModel>> = HashMap::new();
    for row in sqlx::query_as::<_, ProjectModelRow>(
        "SELECT id, project_id, slug, name, icon, enabled, model_type, is_deleted, deleted_at \
         FROM catalog_project_models \
         ORDER BY project_id, is_deleted ASC, position ASC NULLS LAST, id ASC",
    )
    .fetch_all(&mut **tx)
    .await?
    {
        directory.call_models.insert(
            row.id.clone(),
            DirectoryEntry {
                id: row.id.clone(),
                slug: row.slug.clone(),
                name: row.name.clone(),
                icon: row.icon.clone(),
                parent_id: Some(row.project_id.clone()),
                is_deleted: row.is_deleted,
                deleted_at: row.deleted_at,
            },
        );
        if row.is_deleted {
            continue;
        }
        let unit_scripts = scripts
            .call_models
            .get(&row.id)
            .cloned()
            .unwrap_or_default();
        by_project
            .entry(row.project_id.clone())
            .or_default()
            .push(RawCallModel {
                id: row.id,
                project_id: row.project_id,
                slug: row.slug,
                name: row.name,
                icon: row.icon,
                enabled: row.enabled,
                model_type: row.model_type,
                scripts: unit_scripts,
            });
    }

    let rows = sqlx::query_as::<_, ProjectRow>(
        "SELECT id, slug, name, icon, enabled, api_key, previous_api_key, previous_api_key_expires_at, allowed_model_types, is_deleted, deleted_at \
         FROM catalog_projects \
         ORDER BY is_deleted ASC, position ASC NULLS LAST, id ASC",
    )
    .fetch_all(&mut **tx)
    .await?;

    let mut active = Vec::new();
    for row in rows {
        directory.projects.insert(
            row.id.clone(),
            DirectoryEntry {
                id: row.id.clone(),
                slug: row.slug.clone(),
                name: row.name.clone(),
                icon: row.icon.clone(),
                parent_id: None,
                is_deleted: row.is_deleted,
                deleted_at: row.deleted_at,
            },
        );
        if row.is_deleted {
            continue;
        }
        let call_models = by_project.remove(&row.id).unwrap_or_default();
        let unit_scripts = scripts.projects.get(&row.id).cloned().unwrap_or_default();
        active.push(RawProject {
            id: row.id,
            slug: row.slug,
            name: row.name,
            icon: row.icon,
            enabled: row.enabled,
            api_key: row.api_key.unwrap_or_default(),
            previous_api_key: row.previous_api_key,
            previous_api_key_expires_at: row.previous_api_key_expires_at,
            allowed_model_types: row.allowed_model_types,
            scripts: unit_scripts,
            call_models,
        });
    }
    Ok(active)
}

/// Loads routing rules (populating `directory` with active and soft-deleted rows).
async fn read_routes(
    tx: &mut Transaction<'_, Postgres>,
    scripts: &ScriptsByOwner,
    directory: &mut EntityDirectory,
) -> Result<Vec<RawRoute>> {
    let rows = sqlx::query_as::<_, rows::ModelRuleRow>(
        "SELECT id, slug, name, icon, enabled, position, model_type, route_config, is_deleted, deleted_at \
         FROM catalog_route_rules \
         ORDER BY is_deleted ASC, position ASC NULLS LAST, id ASC",
    )
    .fetch_all(&mut **tx)
    .await?;

    let mut active = Vec::new();
    for row in rows {
        directory.routes.insert(
            row.id.clone(),
            DirectoryEntry {
                id: row.id.clone(),
                slug: row.slug.clone(),
                name: row.name.clone(),
                icon: row.icon.clone(),
                parent_id: None,
                is_deleted: row.is_deleted,
                deleted_at: row.deleted_at,
            },
        );
        if row.is_deleted {
            continue;
        }
        let unit_scripts = scripts.routes.get(&row.id).cloned().unwrap_or_default();
        active.push(RawRoute {
            id: row.id,
            slug: row.slug,
            name: row.name,
            icon: row.icon,
            enabled: row.enabled,
            position: row.position.unwrap_or(0),
            model_type: row.model_type,
            route_config: row.route_config,
            scripts: unit_scripts,
        });
    }
    Ok(active)
}

/// Loads downstream MCP endpoints and their ordered forwarding bindings.
async fn read_mcp_endpoints(
    tx: &mut Transaction<'_, Postgres>,
    scripts: &ScriptsByOwner,
    directory: &mut EntityDirectory,
) -> Result<Vec<RawMcpEndpoint>> {
    let mut bindings_by_endpoint: HashMap<String, Vec<RawMcpBinding>> = HashMap::new();
    for row in sqlx::query_as::<_, McpBindingRow>(
        "SELECT id, endpoint_id, mcp_server_id, fallback_server_id, position, enabled, namespace_prefix, allow_tools, deny_tools, read_only_only \
         FROM catalog_mcp_endpoint_bindings \
         ORDER BY endpoint_id, position ASC, id ASC",
    )
    .fetch_all(&mut **tx)
    .await?
    {
        bindings_by_endpoint
            .entry(row.endpoint_id.clone())
            .or_default()
            .push(RawMcpBinding {
                id: row.id,
                endpoint_id: row.endpoint_id,
                mcp_server_id: row.mcp_server_id,
                fallback_server_id: row.fallback_server_id,
                position: row.position,
                enabled: row.enabled,
                namespace_prefix: row.namespace_prefix,
                allow_tools: row.allow_tools,
                deny_tools: row.deny_tools,
                read_only_only: row.read_only_only,
            });
    }

    let rows = sqlx::query_as::<_, McpEndpointRow>(
        "SELECT id, slug, name, icon, enabled, is_system, api_key, previous_api_key, previous_api_key_expires_at, allow_query_token, is_deleted, deleted_at \
         FROM catalog_mcp_endpoints \
         ORDER BY is_deleted ASC, is_system DESC, position ASC NULLS LAST, id ASC",
    )
    .fetch_all(&mut **tx)
    .await?;

    let mut active = Vec::new();
    for row in rows {
        directory.mcp_endpoints.insert(
            row.id.clone(),
            DirectoryEntry {
                id: row.id.clone(),
                slug: row.slug.clone(),
                name: row.name.clone(),
                icon: row.icon.clone(),
                parent_id: None,
                is_deleted: row.is_deleted,
                deleted_at: row.deleted_at,
            },
        );
        if row.is_deleted {
            continue;
        }
        let bindings = bindings_by_endpoint.remove(&row.id).unwrap_or_default();
        let unit_scripts = if row.is_system {
            Vec::new()
        } else {
            scripts
                .mcp_endpoints
                .get(&row.id)
                .cloned()
                .unwrap_or_default()
        };
        active.push(RawMcpEndpoint {
            id: row.id,
            slug: row.slug,
            name: row.name,
            icon: row.icon,
            enabled: row.enabled,
            is_system: row.is_system,
            api_key: row.api_key.unwrap_or_default(),
            previous_api_key: row.previous_api_key,
            previous_api_key_expires_at: row.previous_api_key_expires_at,
            allow_query_token: row.allow_query_token,
            scripts: unit_scripts,
            bindings,
        });
    }
    Ok(active)
}

/// Loads ordered MCP routing rules (populating `directory` with active and soft-deleted rows).
async fn read_mcp_routes(
    tx: &mut Transaction<'_, Postgres>,
    scripts: &ScriptsByOwner,
    directory: &mut EntityDirectory,
) -> Result<Vec<RawMcpRoute>> {
    let rows = sqlx::query_as::<_, RuleRow>(
        "SELECT id, slug, name, icon, enabled, position, is_deleted, deleted_at \
         FROM catalog_mcp_routes \
         ORDER BY is_deleted ASC, position ASC NULLS LAST, id ASC",
    )
    .fetch_all(&mut **tx)
    .await?;

    let mut active = Vec::new();
    for row in rows {
        directory.mcp_routes.insert(
            row.id.clone(),
            DirectoryEntry {
                id: row.id.clone(),
                slug: row.slug.clone(),
                name: row.name.clone(),
                icon: row.icon.clone(),
                parent_id: None,
                is_deleted: row.is_deleted,
                deleted_at: row.deleted_at,
            },
        );
        if row.is_deleted {
            continue;
        }
        let unit_scripts = scripts.mcp_routes.get(&row.id).cloned().unwrap_or_default();
        active.push(RawMcpRoute {
            id: row.id,
            slug: row.slug,
            name: row.name,
            icon: row.icon,
            enabled: row.enabled,
            position: row.position.unwrap_or(0),
            scripts: unit_scripts,
        });
    }
    Ok(active)
}

/// Uncompiled catalog snapshot read from PostgreSQL.
pub(super) struct RawLoadedCatalog {
    /// Committed revision.
    pub(super) revision: i64,
    /// Active providers.
    pub(super) providers: Vec<RawProvider>,
    /// Active projects.
    pub(super) projects: Vec<RawProject>,
    /// Active routes.
    pub(super) routes: Vec<RawRoute>,
    /// Active MCP servers.
    pub(super) mcp_servers: Vec<RawMcpServer>,
    /// Active MCP endpoints.
    pub(super) mcp_endpoints: Vec<RawMcpEndpoint>,
    /// Active MCP routes.
    pub(super) mcp_routes: Vec<RawMcpRoute>,
    /// Full entity directory (active + soft-deleted).
    pub(super) directory: EntityDirectory,
}

/// Uncompiled provider row.
#[allow(clippy::missing_docs_in_private_items)]
pub(super) struct RawProvider {
    pub(super) id: String,
    pub(super) slug: String,
    pub(super) name: String,
    pub(super) icon: String,
    pub(super) enabled: bool,
    pub(super) api_key: String,
    pub(super) scripts: Vec<ScriptItem>,
    pub(super) models: Vec<RawModel>,
}

/// Uncompiled provider model row.
#[allow(clippy::missing_docs_in_private_items)]
pub(super) struct RawModel {
    pub(super) id: String,
    pub(super) provider_id: String,
    pub(super) slug: String,
    pub(super) name: String,
    pub(super) icon: String,
    pub(super) enabled: bool,
    pub(super) model_type: String,
    pub(super) scripts: Vec<ScriptItem>,
}

/// Uncompiled project row.
#[allow(clippy::missing_docs_in_private_items)]
pub(super) struct RawProject {
    pub(super) id: String,
    pub(super) slug: String,
    pub(super) name: String,
    pub(super) icon: String,
    pub(super) enabled: bool,
    pub(super) api_key: String,
    pub(super) previous_api_key: Option<String>,
    pub(super) previous_api_key_expires_at: Option<DateTime<Utc>>,
    pub(super) allowed_model_types: Vec<String>,
    pub(super) scripts: Vec<ScriptItem>,
    pub(super) call_models: Vec<RawCallModel>,
}

/// Uncompiled call-model row.
#[allow(clippy::missing_docs_in_private_items)]
pub(super) struct RawCallModel {
    pub(super) id: String,
    pub(super) project_id: String,
    pub(super) slug: String,
    pub(super) name: String,
    pub(super) icon: String,
    pub(super) enabled: bool,
    pub(super) model_type: String,
    pub(super) scripts: Vec<ScriptItem>,
}

/// Uncompiled route row.
#[allow(clippy::missing_docs_in_private_items)]
pub(super) struct RawRoute {
    pub(super) id: String,
    pub(super) slug: String,
    pub(super) name: String,
    pub(super) icon: String,
    pub(super) enabled: bool,
    pub(super) position: i64,
    pub(super) model_type: Option<String>,
    pub(super) route_config: Option<serde_json::Value>,
    pub(super) scripts: Vec<ScriptItem>,
}

/// Uncompiled MCP server row.
#[allow(clippy::missing_docs_in_private_items)]
pub(super) struct RawMcpServer {
    pub(super) id: String,
    pub(super) slug: String,
    pub(super) name: String,
    pub(super) icon: String,
    pub(super) enabled: bool,
    pub(super) is_system: bool,
    pub(super) transport_type: String,
    pub(super) transport_config: serde_json::Value,
    pub(super) credentials: serde_json::Value,
    pub(super) health_enabled: bool,
    pub(super) health_mode: String,
    pub(super) health_tool_name: Option<String>,
    pub(super) health_tool_args: Option<serde_json::Value>,
    pub(super) scripts: Vec<ScriptItem>,
    pub(super) tool_overrides: Vec<RawMcpToolOverride>,
}

/// Uncompiled MCP tool override row.
#[allow(clippy::missing_docs_in_private_items)]
pub(super) struct RawMcpToolOverride {
    pub(super) id: String,
    pub(super) mcp_server_id: String,
    pub(super) slug: String,
    pub(super) name: String,
    pub(super) icon: String,
    pub(super) enabled: bool,
    pub(super) description: String,
    pub(super) scripts: Vec<ScriptItem>,
}

/// Uncompiled MCP endpoint row.
#[allow(clippy::missing_docs_in_private_items)]
pub(super) struct RawMcpEndpoint {
    pub(super) id: String,
    pub(super) slug: String,
    pub(super) name: String,
    pub(super) icon: String,
    pub(super) enabled: bool,
    pub(super) is_system: bool,
    pub(super) api_key: String,
    pub(super) previous_api_key: Option<String>,
    pub(super) previous_api_key_expires_at: Option<DateTime<Utc>>,
    pub(super) allow_query_token: bool,
    pub(super) scripts: Vec<ScriptItem>,
    pub(super) bindings: Vec<RawMcpBinding>,
}

/// Uncompiled MCP endpoint binding row.
#[allow(clippy::missing_docs_in_private_items)]
pub(super) struct RawMcpBinding {
    pub(super) id: String,
    pub(super) endpoint_id: String,
    pub(super) mcp_server_id: String,
    pub(super) fallback_server_id: Option<String>,
    pub(super) position: i64,
    pub(super) enabled: bool,
    pub(super) namespace_prefix: String,
    pub(super) allow_tools: Option<Vec<String>>,
    pub(super) deny_tools: Vec<String>,
    pub(super) read_only_only: bool,
}

/// Uncompiled MCP route row.
#[allow(clippy::missing_docs_in_private_items)]
pub(super) struct RawMcpRoute {
    pub(super) id: String,
    pub(super) slug: String,
    pub(super) name: String,
    pub(super) icon: String,
    pub(super) enabled: bool,
    pub(super) position: i64,
    pub(super) scripts: Vec<ScriptItem>,
}

/// Typed SQL row projections.
#[allow(clippy::missing_docs_in_private_items)]
mod rows {
    use super::{DateTime, FromRow, Utc};

    #[derive(FromRow)]
    pub(super) struct ProviderRow {
        pub(super) id: String,
        pub(super) slug: String,
        pub(super) name: String,
        pub(super) icon: String,
        pub(super) enabled: bool,
        pub(super) encrypted_key: Option<Vec<u8>>,
        pub(super) is_deleted: bool,
        pub(super) deleted_at: Option<DateTime<Utc>>,
    }

    #[derive(FromRow)]
    pub(super) struct ModelRow {
        pub(super) id: String,
        pub(super) provider_id: String,
        pub(super) slug: String,
        pub(super) name: String,
        pub(super) icon: String,
        pub(super) enabled: bool,
        pub(super) model_type: String,
        pub(super) is_deleted: bool,
        pub(super) deleted_at: Option<DateTime<Utc>>,
    }

    #[derive(FromRow)]
    pub(super) struct ProjectRow {
        pub(super) id: String,
        pub(super) slug: String,
        pub(super) name: String,
        pub(super) icon: String,
        pub(super) enabled: bool,
        pub(super) api_key: Option<String>,
        pub(super) previous_api_key: Option<String>,
        pub(super) previous_api_key_expires_at: Option<DateTime<Utc>>,
        pub(super) allowed_model_types: Vec<String>,
        pub(super) is_deleted: bool,
        pub(super) deleted_at: Option<DateTime<Utc>>,
    }

    #[derive(FromRow)]
    pub(super) struct ProjectModelRow {
        pub(super) id: String,
        pub(super) project_id: String,
        pub(super) slug: String,
        pub(super) name: String,
        pub(super) icon: String,
        pub(super) enabled: bool,
        pub(super) model_type: String,
        pub(super) is_deleted: bool,
        pub(super) deleted_at: Option<DateTime<Utc>>,
    }

    #[derive(FromRow)]
    pub(super) struct ModelRuleRow {
        pub(super) id: String,
        pub(super) slug: String,
        pub(super) name: String,
        pub(super) icon: String,
        pub(super) enabled: bool,
        pub(super) position: Option<i64>,
        pub(super) model_type: Option<String>,
        pub(super) route_config: Option<serde_json::Value>,
        pub(super) is_deleted: bool,
        pub(super) deleted_at: Option<DateTime<Utc>>,
    }

    #[derive(FromRow)]
    pub(super) struct RuleRow {
        pub(super) id: String,
        pub(super) slug: String,
        pub(super) name: String,
        pub(super) icon: String,
        pub(super) enabled: bool,
        pub(super) position: Option<i64>,
        pub(super) is_deleted: bool,
        pub(super) deleted_at: Option<DateTime<Utc>>,
    }

    #[derive(FromRow)]
    pub(super) struct ScriptRow {
        pub(super) id: String,
        pub(super) owner_type: String,
        pub(super) provider_id: Option<String>,
        pub(super) provider_model_id: Option<String>,
        pub(super) project_id: Option<String>,
        pub(super) project_model_id: Option<String>,
        pub(super) route_rule_id: Option<String>,
        pub(super) mcp_server_id: Option<String>,
        pub(super) mcp_tool_id: Option<String>,
        pub(super) mcp_endpoint_id: Option<String>,
        pub(super) mcp_route_id: Option<String>,
        pub(super) slug: String,
        pub(super) name: String,
        pub(super) enabled: bool,
        pub(super) code: String,
        pub(super) config: serde_json::Value,
        pub(super) config_version: i32,
        pub(super) encrypted_secret_config: Option<Vec<u8>>,
        pub(super) has_inspector: bool,
    }

    #[derive(FromRow)]
    #[allow(clippy::struct_excessive_bools)]
    pub(super) struct McpServerRow {
        pub(super) id: String,
        pub(super) slug: String,
        pub(super) name: String,
        pub(super) icon: String,
        pub(super) enabled: bool,
        pub(super) is_system: bool,
        pub(super) transport_type: String,
        pub(super) transport_config: serde_json::Value,
        pub(super) encrypted_credentials: Option<Vec<u8>>,
        pub(super) health_enabled: bool,
        pub(super) health_mode: String,
        pub(super) health_tool_name: Option<String>,
        pub(super) health_tool_args: Option<serde_json::Value>,
        pub(super) is_deleted: bool,
        pub(super) deleted_at: Option<DateTime<Utc>>,
    }

    #[derive(FromRow)]
    pub(super) struct McpToolRow {
        pub(super) id: String,
        pub(super) mcp_server_id: String,
        pub(super) slug: String,
        pub(super) name: String,
        pub(super) icon: String,
        pub(super) enabled: bool,
        pub(super) description: String,
        pub(super) is_deleted: bool,
        pub(super) deleted_at: Option<DateTime<Utc>>,
    }

    #[derive(FromRow)]
    #[allow(clippy::struct_excessive_bools)]
    pub(super) struct McpEndpointRow {
        pub(super) id: String,
        pub(super) slug: String,
        pub(super) name: String,
        pub(super) icon: String,
        pub(super) enabled: bool,
        pub(super) is_system: bool,
        pub(super) api_key: Option<String>,
        pub(super) previous_api_key: Option<String>,
        pub(super) previous_api_key_expires_at: Option<DateTime<Utc>>,
        pub(super) allow_query_token: bool,
        pub(super) is_deleted: bool,
        pub(super) deleted_at: Option<DateTime<Utc>>,
    }

    #[derive(FromRow)]
    pub(super) struct McpBindingRow {
        pub(super) id: String,
        pub(super) endpoint_id: String,
        pub(super) mcp_server_id: String,
        pub(super) fallback_server_id: Option<String>,
        pub(super) position: i64,
        pub(super) enabled: bool,
        pub(super) namespace_prefix: String,
        pub(super) allow_tools: Option<Vec<String>>,
        pub(super) deny_tools: Vec<String>,
        pub(super) read_only_only: bool,
    }
}

use rows::{
    McpBindingRow, McpEndpointRow, McpServerRow, McpToolRow, ModelRow, ProjectModelRow, ProjectRow,
    ProviderRow, RuleRow, ScriptRow,
};

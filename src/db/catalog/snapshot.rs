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

        let scripts_by_owner = read_active_scripts(&mut tx).await?;
        let mut directory = EntityDirectory::default();
        let providers = self
            .read_providers(&mut tx, &scripts_by_owner, &mut directory)
            .await?;
        let projects = read_projects(&mut tx, &scripts_by_owner, &mut directory).await?;
        let routes = read_routes(&mut tx, &scripts_by_owner, &mut directory).await?;
        tx.commit().await?;

        Ok(RawLoadedCatalog {
            revision,
            providers,
            projects,
            routes,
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
            "SELECT id, provider_id, slug, name, icon, enabled, is_deleted, deleted_at \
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
}

/// Loads all non-deleted scripts ordered by `position ASC`.
async fn read_active_scripts(tx: &mut Transaction<'_, Postgres>) -> Result<ScriptsByOwner> {
    let rows = sqlx::query_as::<_, ScriptRow>(
        "SELECT id, owner_type, provider_id, provider_model_id, project_id, project_model_id, route_rule_id, \
         slug, name, enabled, code \
         FROM catalog_scripts \
         WHERE NOT is_deleted \
         ORDER BY position ASC",
    )
    .fetch_all(&mut **tx)
    .await?;

    let mut out = ScriptsByOwner::default();
    for row in rows {
        let item = ScriptItem {
            id: row.id,
            slug: row.slug,
            name: row.name,
            enabled: row.enabled,
            code: row.code,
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
        "SELECT id, project_id, slug, name, icon, enabled, is_deleted, deleted_at \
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
                scripts: unit_scripts,
            });
    }

    let rows = sqlx::query_as::<_, ProjectRow>(
        "SELECT id, slug, name, icon, enabled, api_key, previous_api_key, previous_api_key_expires_at, is_deleted, deleted_at \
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
    let rows = sqlx::query_as::<_, RuleRow>(
        "SELECT id, slug, name, icon, enabled, position, is_deleted, deleted_at \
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
        pub(super) slug: String,
        pub(super) name: String,
        pub(super) enabled: bool,
        pub(super) code: String,
    }
}

use rows::{ModelRow, ProjectModelRow, ProjectRow, ProviderRow, RuleRow, ScriptRow};

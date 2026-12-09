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
use crate::models::{CallModelConfig, ModelConfig, ProjectConfig, ProviderConfig, RouteRuleConfig};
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
                let compiled = engine
                    .compile_chain(&p.scripts, ScriptScope::Provider)
                    .with_context(|| {
                        format!("invalid scripts on provider '{}' ({})", p.slug, p.id)
                    })?;
                let mut models = Vec::with_capacity(p.models.len());
                for m in p.models {
                    let m_comp = engine
                        .compile_chain(&m.scripts, ScriptScope::Model)
                        .with_context(|| {
                            format!(
                                "invalid scripts on model '{}/{}' ({})",
                                p.slug, m.slug, m.id
                            )
                        })?;
                    models.push(ModelConfig {
                        id: m.id,
                        provider_id: m.provider_id,
                        slug: m.slug,
                        name: m.name,
                        icon: m.icon,
                        enabled: m.enabled,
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
                let compiled = engine
                    .compile_chain(&proj.scripts, ScriptScope::Project)
                    .with_context(|| {
                        format!("invalid scripts on project '{}' ({})", proj.slug, proj.id)
                    })?;
                let mut call_models = Vec::with_capacity(proj.call_models.len());
                for cm in proj.call_models {
                    let cm_comp = engine
                        .compile_chain(&cm.scripts, ScriptScope::CallModel)
                        .with_context(|| {
                            format!(
                                "invalid scripts on callModel '{}/{}' ({})",
                                proj.slug, cm.slug, cm.id
                            )
                        })?;
                    call_models.push(CallModelConfig {
                        id: cm.id,
                        project_id: cm.project_id,
                        slug: cm.slug,
                        name: cm.name,
                        icon: cm.icon,
                        enabled: cm.enabled,
                        scripts: cm.scripts,
                        compiled: cm_comp,
                    });
                }
                projects.push(ProjectConfig {
                    id: proj.id,
                    slug: proj.slug,
                    name: proj.name,
                    icon: proj.icon,
                    enabled: proj.enabled,
                    api_key: proj.api_key,
                    previous_api_key: proj.previous_api_key,
                    previous_api_key_expires_at: proj.previous_api_key_expires_at,
                    scripts: proj.scripts,
                    compiled,
                    call_models,
                });
            }

            let mut routes = Vec::with_capacity(raw.routes.len());
            for r in raw.routes {
                let compiled = engine
                    .compile_chain(&r.scripts, ScriptScope::Route)
                    .with_context(|| format!("invalid scripts on route '{}' ({})", r.slug, r.id))?;
                routes.push(RouteRuleConfig {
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
                .with_directory(raw.directory)
                .with_revision(raw.revision);
            validation::validate(&catalog)?;
            Ok(catalog)
        })
        .await
        .context("PostgreSQL catalog compilation task failed")?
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

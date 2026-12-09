//! Transactional CRUD, short-hash allocation, soft-delete, script sync, and reordering for PostgreSQL catalog.

use anyhow::{Context, Result, anyhow, bail, ensure};
use serde::Deserialize;
use sqlx::{Postgres, Transaction};

use super::PgCatalogProvider;
use crate::catalog::short_id::{self, EntityKind};
use crate::catalog::validation::validate_script_items;
use crate::db::catalog::read::Resource;
use crate::models::{CompiledScriptChain, ScriptItem, infer_model_icon, infer_provider_icon};
use crate::script_engine::compiler::ScriptScope;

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

impl PgCatalogProvider {
    /// Compiles and validates a script chain off the async runtime.
    async fn compile_and_validate_scripts(
        &self,
        scripts: &[ScriptItem],
        owner: &str,
        scope: ScriptScope,
    ) -> Result<(CompiledScriptChain, Vec<CompiledScriptChain>)> {
        validate_script_items(scripts, owner, true)?;
        let engine = self.engine.clone();
        let list = scripts.to_vec();
        tokio::task::spawn_blocking(move || {
            let chain = engine.compile_chain(&list, scope)?;
            let mut per_unit = Vec::with_capacity(list.len());
            for item in &list {
                per_unit.push(engine.compile_chain(std::slice::from_ref(item), scope)?);
            }
            Ok((chain, per_unit))
        })
        .await
        .context("script compilation task panicked")?
    }

    /// Locks `catalog_state`, validates `key_tag` and `expected_revision`, and increments revision.
    async fn bump_revision(
        &self,
        tx: &mut Transaction<'_, Postgres>,
        expected_revision: Option<i64>,
    ) -> Result<i64> {
        let (revision, key_tag) = sqlx::query_as::<_, (i64, Option<Vec<u8>>)>(
            "SELECT revision, key_tag FROM catalog_state WHERE singleton FOR UPDATE",
        )
        .fetch_one(&mut **tx)
        .await?;

        if let Some(expected) = expected_revision
            && revision != expected
        {
            bail!(
                "revision_conflict: catalog revision changed (expected {expected}, current {revision})"
            );
        }

        let our_tag = self.secrets.key_tag();
        if let Some(existing_tag) = key_tag.as_deref() {
            ensure!(
                existing_tag == our_tag.as_slice(),
                "LINGUIST_CATALOG_KEY does not match the PostgreSQL catalog"
            );
        }

        let new_rev = sqlx::query_scalar::<_, i64>(
            "UPDATE catalog_state \
             SET revision = revision + 1, key_tag = COALESCE(key_tag, $1), updated_at = NOW() \
             WHERE singleton RETURNING revision",
        )
        .bind(our_tag.as_slice())
        .fetch_one(&mut **tx)
        .await?;

        Ok(new_rev)
    }

    /// Creates a new provider and returns `(committed_revision, short_hash_id)`.
    ///
    /// # Errors
    /// Returns an error on duplicate active slug, invalid script, or database error.
    pub async fn create_provider(&self, input: ProviderWriteInput) -> Result<(i64, String)> {
        let slug = input.slug.trim().to_string();
        ensure!(!slug.is_empty(), "provider slug must not be blank");
        let name = input.name.trim().to_string();
        ensure!(!name.is_empty(), "provider name must not be blank");
        let icon = resolve_icon(&input.icon, || infer_provider_icon(&slug, &name));
        let (compiled, per_unit) = self
            .compile_and_validate_scripts(
                &input.scripts,
                &format!("provider '{slug}'"),
                ScriptScope::Provider,
            )
            .await?;

        let mut tx = self.pool.begin().await?;
        let rev = self.bump_revision(&mut tx, input.expected_revision).await?;
        let id = allocate_short_id(&mut tx, "catalog_providers", EntityKind::Provider).await?;
        let sealed = self
            .secrets
            .seal_provider(&id, input.api_key.as_deref().unwrap_or(""))?;
        let next_pos: i64 = sqlx::query_scalar(
            "SELECT COALESCE(MAX(position) + 1, 0) FROM catalog_providers WHERE NOT is_deleted",
        )
        .fetch_one(&mut *tx)
        .await?;

        sqlx::query(
            "INSERT INTO catalog_providers \
             (id, slug, position, name, icon, enabled, encrypted_key, derived_tags, derived_meta, derived_hooks, updated_at) \
             VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, NOW())",
        )
        .bind(&id)
        .bind(&slug)
        .bind(next_pos)
        .bind(&name)
        .bind(&icon)
        .bind(input.enabled)
        .bind(sealed)
        .bind(&compiled.tags)
        .bind(sqlx::types::Json(&compiled.meta))
        .bind(&compiled.hooks)
        .execute(&mut *tx)
        .await?;

        sync_entity_scripts(
            &mut tx,
            "provider",
            "provider_id",
            &id,
            &input.scripts,
            &per_unit,
        )
        .await?;

        tx.commit().await?;
        Ok((rev, id))
    }

    /// Updates an existing active provider by immutable short-hash `id` and returns the committed revision.
    ///
    /// # Errors
    /// Returns an error if the provider does not exist or is soft-deleted, script compilation fails, or revision conflicts.
    pub async fn update_provider(&self, input: ProviderWriteInput) -> Result<i64> {
        let id = require_existing_id(input.id.as_deref(), EntityKind::Provider, "provider")?;
        let slug = input.slug.trim().to_string();
        ensure!(!slug.is_empty(), "provider slug must not be blank");
        let name = input.name.trim().to_string();
        ensure!(!name.is_empty(), "provider name must not be blank");
        let icon = resolve_icon(&input.icon, || infer_provider_icon(&slug, &name));
        let (compiled, per_unit) = self
            .compile_and_validate_scripts(
                &input.scripts,
                &format!("provider '{slug}' ({id})"),
                ScriptScope::Provider,
            )
            .await?;

        let mut tx = self.pool.begin().await?;
        let rev = self.bump_revision(&mut tx, input.expected_revision).await?;

        let existing_key: Option<Option<Vec<u8>>> = sqlx::query_scalar(
            "SELECT encrypted_key FROM catalog_providers WHERE id = $1 AND NOT is_deleted FOR UPDATE",
        )
        .bind(&id)
        .fetch_optional(&mut *tx)
        .await?;

        let Some(old_key) = existing_key else {
            bail!("not_found: active provider '{id}' does not exist");
        };

        let new_sealed = if input.clear_api_key {
            None
        } else if let Some(raw_key) = input.api_key.as_deref() {
            if raw_key.trim().is_empty() {
                None
            } else {
                self.secrets.seal_provider(&id, raw_key)?
            }
        } else {
            old_key
        };

        sqlx::query(
            "UPDATE catalog_providers \
             SET slug = $2, name = $3, icon = $4, enabled = $5, encrypted_key = $6, \
                 derived_tags = $7, derived_meta = $8, derived_hooks = $9, updated_at = NOW() \
             WHERE id = $1 AND NOT is_deleted",
        )
        .bind(&id)
        .bind(&slug)
        .bind(&name)
        .bind(&icon)
        .bind(input.enabled)
        .bind(new_sealed)
        .bind(&compiled.tags)
        .bind(sqlx::types::Json(&compiled.meta))
        .bind(&compiled.hooks)
        .execute(&mut *tx)
        .await?;

        sync_entity_scripts(
            &mut tx,
            "provider",
            "provider_id",
            &id,
            &input.scripts,
            &per_unit,
        )
        .await?;

        tx.commit().await?;
        Ok(rev)
    }

    /// Creates a new provider model and returns `(committed_revision, short_hash_id)`.
    ///
    /// # Errors
    /// Returns an error if parent provider is missing/deleted or script compilation fails.
    pub async fn create_provider_model(
        &self,
        input: ProviderModelWriteInput,
    ) -> Result<(i64, String)> {
        let pid = input.provider_id.trim().to_string();
        let slug = input.slug.trim().to_string();
        ensure!(
            !pid.is_empty() && !slug.is_empty(),
            "providerId and slug are required"
        );
        let name = input.name.trim().to_string();
        ensure!(!name.is_empty(), "model name must not be blank");
        let (compiled, per_unit) = self
            .compile_and_validate_scripts(
                &input.scripts,
                &format!("model '{pid}/{slug}'"),
                ScriptScope::Model,
            )
            .await?;

        let mut tx = self.pool.begin().await?;
        let rev = self.bump_revision(&mut tx, input.expected_revision).await?;
        let parent_icon: Option<String> = sqlx::query_scalar(
            "SELECT icon FROM catalog_providers WHERE id = $1 AND NOT is_deleted",
        )
        .bind(&pid)
        .fetch_optional(&mut *tx)
        .await?;
        let Some(p_icon) = parent_icon else {
            bail!("not_found: active provider '{pid}' does not exist");
        };
        let icon = resolve_icon(&input.icon, || infer_model_icon(&slug, &name, &p_icon));
        let id = allocate_short_id(
            &mut tx,
            "catalog_provider_models",
            EntityKind::ProviderModel,
        )
        .await?;

        let next_pos: i64 = sqlx::query_scalar(
            "SELECT COALESCE(MAX(position) + 1, 0) FROM catalog_provider_models WHERE provider_id = $1 AND NOT is_deleted",
        )
        .bind(&pid)
        .fetch_one(&mut *tx)
        .await?;

        sqlx::query(
            "INSERT INTO catalog_provider_models \
             (id, provider_id, slug, position, name, icon, enabled, derived_tags, derived_meta, derived_hooks, updated_at) \
             VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, NOW())",
        )
        .bind(&id)
        .bind(&pid)
        .bind(&slug)
        .bind(next_pos)
        .bind(&name)
        .bind(&icon)
        .bind(input.enabled)
        .bind(&compiled.tags)
        .bind(sqlx::types::Json(&compiled.meta))
        .bind(&compiled.hooks)
        .execute(&mut *tx)
        .await?;

        sync_entity_scripts(
            &mut tx,
            "provider_model",
            "provider_model_id",
            &id,
            &input.scripts,
            &per_unit,
        )
        .await?;

        tx.commit().await?;
        Ok((rev, id))
    }

    /// Updates an existing active provider model by immutable short-hash `id` and returns the committed revision.
    ///
    /// # Errors
    /// Returns an error if the model does not exist or is soft-deleted, or script compilation fails.
    pub async fn update_provider_model(&self, input: ProviderModelWriteInput) -> Result<i64> {
        let id = require_existing_id(input.id.as_deref(), EntityKind::ProviderModel, "model")?;
        let pid = input.provider_id.trim().to_string();
        let slug = input.slug.trim().to_string();
        ensure!(!slug.is_empty(), "model slug must not be blank");
        let name = input.name.trim().to_string();
        ensure!(!name.is_empty(), "model name must not be blank");
        let (compiled, per_unit) = self
            .compile_and_validate_scripts(
                &input.scripts,
                &format!("model '{slug}' ({id})"),
                ScriptScope::Model,
            )
            .await?;

        let mut tx = self.pool.begin().await?;
        let rev = self.bump_revision(&mut tx, input.expected_revision).await?;
        let current_pid: Option<String> = sqlx::query_scalar(
            "SELECT provider_id FROM catalog_provider_models WHERE id = $1 AND NOT is_deleted FOR UPDATE",
        )
        .bind(&id)
        .fetch_optional(&mut *tx)
        .await?;
        let Some(existing_pid) = current_pid else {
            bail!("not_found: active model '{id}' does not exist");
        };
        let effective_pid = if pid.is_empty() { existing_pid } else { pid };
        let parent_icon: Option<String> = sqlx::query_scalar(
            "SELECT icon FROM catalog_providers WHERE id = $1 AND NOT is_deleted",
        )
        .bind(&effective_pid)
        .fetch_optional(&mut *tx)
        .await?;
        let p_icon = parent_icon.unwrap_or_else(|| effective_pid.clone());
        let icon = resolve_icon(&input.icon, || infer_model_icon(&slug, &name, &p_icon));

        sqlx::query(
            "UPDATE catalog_provider_models \
             SET slug = $2, name = $3, icon = $4, enabled = $5, \
                 derived_tags = $6, derived_meta = $7, derived_hooks = $8, updated_at = NOW() \
             WHERE id = $1 AND NOT is_deleted",
        )
        .bind(&id)
        .bind(&slug)
        .bind(&name)
        .bind(&icon)
        .bind(input.enabled)
        .bind(&compiled.tags)
        .bind(sqlx::types::Json(&compiled.meta))
        .bind(&compiled.hooks)
        .execute(&mut *tx)
        .await?;

        sync_entity_scripts(
            &mut tx,
            "provider_model",
            "provider_model_id",
            &id,
            &input.scripts,
            &per_unit,
        )
        .await?;

        tx.commit().await?;
        Ok(rev)
    }

    /// Creates a new project with plaintext `apiKey` and returns `(committed_revision, short_hash_id)`.
    ///
    /// # Errors
    /// Returns an error if slug/key is invalid or script compilation fails.
    pub async fn create_project(&self, input: ProjectWriteInput) -> Result<(i64, String)> {
        let slug = input.slug.trim().to_string();
        ensure!(!slug.is_empty(), "project slug must not be blank");
        let name = input.name.trim().to_string();
        ensure!(!name.is_empty(), "project name must not be blank");
        let api_key = input.api_key.trim().to_string();
        ensure!(!api_key.is_empty(), "project apiKey must not be empty");
        let icon = resolve_icon(&input.icon, || "copilot-color".to_string());
        let (compiled, per_unit) = self
            .compile_and_validate_scripts(
                &input.scripts,
                &format!("project '{slug}'"),
                ScriptScope::Project,
            )
            .await?;

        let mut tx = self.pool.begin().await?;
        let rev = self.bump_revision(&mut tx, input.expected_revision).await?;
        let id = allocate_short_id(&mut tx, "catalog_projects", EntityKind::Project).await?;
        let next_pos: i64 = sqlx::query_scalar(
            "SELECT COALESCE(MAX(position) + 1, 0) FROM catalog_projects WHERE NOT is_deleted",
        )
        .fetch_one(&mut *tx)
        .await?;

        sqlx::query(
            "INSERT INTO catalog_projects \
             (id, slug, position, name, icon, enabled, api_key, derived_tags, derived_meta, derived_hooks, updated_at) \
             VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, NOW())",
        )
        .bind(&id)
        .bind(&slug)
        .bind(next_pos)
        .bind(&name)
        .bind(&icon)
        .bind(input.enabled)
        .bind(&api_key)
        .bind(&compiled.tags)
        .bind(sqlx::types::Json(&compiled.meta))
        .bind(&compiled.hooks)
        .execute(&mut *tx)
        .await?;

        sync_entity_scripts(
            &mut tx,
            "project",
            "project_id",
            &id,
            &input.scripts,
            &per_unit,
        )
        .await?;

        tx.commit().await?;
        Ok((rev, id))
    }

    /// Updates an existing active project by immutable short-hash `id` and returns the committed revision.
    ///
    /// # Errors
    /// Returns an error if the project does not exist or is soft-deleted, key is empty, or scripts fail compilation.
    pub async fn update_project(&self, input: ProjectWriteInput) -> Result<i64> {
        let id = require_existing_id(input.id.as_deref(), EntityKind::Project, "project")?;
        let slug = input.slug.trim().to_string();
        ensure!(!slug.is_empty(), "project slug must not be blank");
        let name = input.name.trim().to_string();
        ensure!(!name.is_empty(), "project name must not be blank");
        let api_key = input.api_key.trim().to_string();
        ensure!(!api_key.is_empty(), "project apiKey must not be empty");
        let icon = resolve_icon(&input.icon, || "copilot-color".to_string());
        let (compiled, per_unit) = self
            .compile_and_validate_scripts(
                &input.scripts,
                &format!("project '{slug}' ({id})"),
                ScriptScope::Project,
            )
            .await?;

        let mut tx = self.pool.begin().await?;
        let rev = self.bump_revision(&mut tx, input.expected_revision).await?;

        let existing_key: Option<Option<String>> = sqlx::query_scalar(
            "SELECT api_key FROM catalog_projects WHERE id = $1 AND NOT is_deleted FOR UPDATE",
        )
        .bind(&id)
        .fetch_optional(&mut *tx)
        .await?;
        let Some(old_key_opt) = existing_key else {
            bail!("not_found: active project '{id}' does not exist");
        };
        let rotated_from = old_key_opt
            .map(|k| k.trim().to_string())
            .filter(|k| !k.is_empty() && k != &api_key);

        if let Some(prev_key) = rotated_from {
            sqlx::query(
                "UPDATE catalog_projects \
                 SET slug = $2, name = $3, icon = $4, enabled = $5, api_key = $6, \
                     previous_api_key = $10, previous_api_key_expires_at = NOW() + INTERVAL '10 minutes', \
                     derived_tags = $7, derived_meta = $8, derived_hooks = $9, updated_at = NOW() \
                 WHERE id = $1 AND NOT is_deleted",
            )
            .bind(&id)
            .bind(&slug)
            .bind(&name)
            .bind(&icon)
            .bind(input.enabled)
            .bind(&api_key)
            .bind(&compiled.tags)
            .bind(sqlx::types::Json(&compiled.meta))
            .bind(&compiled.hooks)
            .bind(&prev_key)
            .execute(&mut *tx)
            .await?;
        } else {
            sqlx::query(
                "UPDATE catalog_projects \
                 SET slug = $2, name = $3, icon = $4, enabled = $5, api_key = $6, \
                     derived_tags = $7, derived_meta = $8, derived_hooks = $9, updated_at = NOW() \
                 WHERE id = $1 AND NOT is_deleted",
            )
            .bind(&id)
            .bind(&slug)
            .bind(&name)
            .bind(&icon)
            .bind(input.enabled)
            .bind(&api_key)
            .bind(&compiled.tags)
            .bind(sqlx::types::Json(&compiled.meta))
            .bind(&compiled.hooks)
            .execute(&mut *tx)
            .await?;
        }

        sync_entity_scripts(
            &mut tx,
            "project",
            "project_id",
            &id,
            &input.scripts,
            &per_unit,
        )
        .await?;

        tx.commit().await?;
        Ok(rev)
    }

    /// Creates a new call model under a project and returns `(committed_revision, short_hash_id)`.
    ///
    /// # Errors
    /// Returns an error if parent project is missing/deleted, slug is `"*"`, or scripts fail compilation.
    pub async fn create_project_model(
        &self,
        input: ProjectModelWriteInput,
    ) -> Result<(i64, String)> {
        let pid = input.project_id.trim().to_string();
        let slug = input.slug.trim().to_string();
        ensure!(
            !pid.is_empty() && !slug.is_empty(),
            "projectId and slug are required"
        );
        ensure!(slug != "*", "callModel slug '*' is not allowed");
        let name = input.name.trim().to_string();
        ensure!(!name.is_empty(), "callModel name must not be blank");
        let (compiled, per_unit) = self
            .compile_and_validate_scripts(
                &input.scripts,
                &format!("callModel '{pid}/{slug}'"),
                ScriptScope::CallModel,
            )
            .await?;

        let mut tx = self.pool.begin().await?;
        let rev = self.bump_revision(&mut tx, input.expected_revision).await?;
        let parent_icon: Option<String> = sqlx::query_scalar(
            "SELECT icon FROM catalog_projects WHERE id = $1 AND NOT is_deleted",
        )
        .bind(&pid)
        .fetch_optional(&mut *tx)
        .await?;
        let Some(p_icon) = parent_icon else {
            bail!("not_found: active project '{pid}' does not exist");
        };
        let icon = resolve_icon(&input.icon, || infer_model_icon(&slug, &name, &p_icon));
        let id =
            allocate_short_id(&mut tx, "catalog_project_models", EntityKind::ProjectModel).await?;

        let next_pos: i64 = sqlx::query_scalar(
            "SELECT COALESCE(MAX(position) + 1, 0) FROM catalog_project_models WHERE project_id = $1 AND NOT is_deleted",
        )
        .bind(&pid)
        .fetch_one(&mut *tx)
        .await?;

        sqlx::query(
            "INSERT INTO catalog_project_models \
             (id, project_id, slug, position, name, icon, enabled, derived_tags, derived_meta, derived_hooks, updated_at) \
             VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, NOW())",
        )
        .bind(&id)
        .bind(&pid)
        .bind(&slug)
        .bind(next_pos)
        .bind(&name)
        .bind(&icon)
        .bind(input.enabled)
        .bind(&compiled.tags)
        .bind(sqlx::types::Json(&compiled.meta))
        .bind(&compiled.hooks)
        .execute(&mut *tx)
        .await?;

        sync_entity_scripts(
            &mut tx,
            "project_model",
            "project_model_id",
            &id,
            &input.scripts,
            &per_unit,
        )
        .await?;

        tx.commit().await?;
        Ok((rev, id))
    }

    /// Updates an existing active call model by immutable short-hash `id` and returns the committed revision.
    ///
    /// # Errors
    /// Returns an error if the call model does not exist or is soft-deleted, or scripts fail compilation.
    pub async fn update_project_model(&self, input: ProjectModelWriteInput) -> Result<i64> {
        let id = require_existing_id(input.id.as_deref(), EntityKind::ProjectModel, "callModel")?;
        let pid = input.project_id.trim().to_string();
        let slug = input.slug.trim().to_string();
        ensure!(!slug.is_empty(), "callModel slug must not be blank");
        ensure!(slug != "*", "callModel slug '*' is not allowed");
        let name = input.name.trim().to_string();
        ensure!(!name.is_empty(), "callModel name must not be blank");
        let (compiled, per_unit) = self
            .compile_and_validate_scripts(
                &input.scripts,
                &format!("callModel '{slug}' ({id})"),
                ScriptScope::CallModel,
            )
            .await?;

        let mut tx = self.pool.begin().await?;
        let rev = self.bump_revision(&mut tx, input.expected_revision).await?;
        let current_pid: Option<String> = sqlx::query_scalar(
            "SELECT project_id FROM catalog_project_models WHERE id = $1 AND NOT is_deleted FOR UPDATE",
        )
        .bind(&id)
        .fetch_optional(&mut *tx)
        .await?;
        let Some(existing_pid) = current_pid else {
            bail!("not_found: active callModel '{id}' does not exist");
        };
        let effective_pid = if pid.is_empty() { existing_pid } else { pid };
        let parent_icon: Option<String> = sqlx::query_scalar(
            "SELECT icon FROM catalog_projects WHERE id = $1 AND NOT is_deleted",
        )
        .bind(&effective_pid)
        .fetch_optional(&mut *tx)
        .await?;
        let p_icon = parent_icon.unwrap_or_else(|| "copilot-color".to_string());
        let icon = resolve_icon(&input.icon, || infer_model_icon(&slug, &name, &p_icon));

        sqlx::query(
            "UPDATE catalog_project_models \
             SET slug = $2, name = $3, icon = $4, enabled = $5, \
                 derived_tags = $6, derived_meta = $7, derived_hooks = $8, updated_at = NOW() \
             WHERE id = $1 AND NOT is_deleted",
        )
        .bind(&id)
        .bind(&slug)
        .bind(&name)
        .bind(&icon)
        .bind(input.enabled)
        .bind(&compiled.tags)
        .bind(sqlx::types::Json(&compiled.meta))
        .bind(&compiled.hooks)
        .execute(&mut *tx)
        .await?;

        sync_entity_scripts(
            &mut tx,
            "project_model",
            "project_model_id",
            &id,
            &input.scripts,
            &per_unit,
        )
        .await?;

        tx.commit().await?;
        Ok(rev)
    }

    /// Creates a new route rule at the end of the route chain and returns `(committed_revision, short_hash_id)`.
    ///
    /// # Errors
    /// Returns an error if slug/name is blank or scripts fail compilation.
    pub async fn create_route(&self, input: RouteWriteInput) -> Result<(i64, String)> {
        let slug = input.slug.trim().to_string();
        ensure!(!slug.is_empty(), "route slug must not be blank");
        let name = input.name.trim().to_string();
        ensure!(!name.is_empty(), "route name must not be blank");
        let icon = resolve_icon(&input.icon, || "openrouter".to_string());
        let (compiled, per_unit) = self
            .compile_and_validate_scripts(
                &input.scripts,
                &format!("route '{slug}'"),
                ScriptScope::Route,
            )
            .await?;

        let mut tx = self.pool.begin().await?;
        let rev = self.bump_revision(&mut tx, input.expected_revision).await?;
        let id = allocate_short_id(&mut tx, "catalog_route_rules", EntityKind::RouteRule).await?;
        let next_pos: i64 = sqlx::query_scalar(
            "SELECT COALESCE(MAX(position) + 1, 0) FROM catalog_route_rules WHERE NOT is_deleted",
        )
        .fetch_one(&mut *tx)
        .await?;

        sqlx::query(
            "INSERT INTO catalog_route_rules \
             (id, slug, position, name, icon, enabled, derived_tags, derived_meta, derived_hooks, updated_at) \
             VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, NOW())",
        )
        .bind(&id)
        .bind(&slug)
        .bind(next_pos)
        .bind(&name)
        .bind(&icon)
        .bind(input.enabled)
        .bind(&compiled.tags)
        .bind(sqlx::types::Json(&compiled.meta))
        .bind(&compiled.hooks)
        .execute(&mut *tx)
        .await?;

        sync_entity_scripts(
            &mut tx,
            "route",
            "route_rule_id",
            &id,
            &input.scripts,
            &per_unit,
        )
        .await?;

        tx.commit().await?;
        Ok((rev, id))
    }

    /// Updates an existing active route rule by immutable short-hash `id` and returns the committed revision.
    ///
    /// # Errors
    /// Returns an error if the route does not exist or is soft-deleted, or scripts fail compilation.
    pub async fn update_route(&self, input: RouteWriteInput) -> Result<i64> {
        let id = require_existing_id(input.id.as_deref(), EntityKind::RouteRule, "route")?;
        let slug = input.slug.trim().to_string();
        ensure!(!slug.is_empty(), "route slug must not be blank");
        let name = input.name.trim().to_string();
        ensure!(!name.is_empty(), "route name must not be blank");
        let icon = resolve_icon(&input.icon, || "openrouter".to_string());
        let (compiled, per_unit) = self
            .compile_and_validate_scripts(
                &input.scripts,
                &format!("route '{slug}' ({id})"),
                ScriptScope::Route,
            )
            .await?;

        let mut tx = self.pool.begin().await?;
        let rev = self.bump_revision(&mut tx, input.expected_revision).await?;

        let res = sqlx::query(
            "UPDATE catalog_route_rules \
             SET slug = $2, name = $3, icon = $4, enabled = $5, \
                 derived_tags = $6, derived_meta = $7, derived_hooks = $8, updated_at = NOW() \
             WHERE id = $1 AND NOT is_deleted",
        )
        .bind(&id)
        .bind(&slug)
        .bind(&name)
        .bind(&icon)
        .bind(input.enabled)
        .bind(&compiled.tags)
        .bind(sqlx::types::Json(&compiled.meta))
        .bind(&compiled.hooks)
        .execute(&mut *tx)
        .await?;

        if res.rows_affected() == 0 {
            bail!("not_found: active route '{id}' does not exist");
        }

        sync_entity_scripts(
            &mut tx,
            "route",
            "route_rule_id",
            &id,
            &input.scripts,
            &per_unit,
        )
        .await?;

        tx.commit().await?;
        Ok(rev)
    }

    /// Soft-deletes one active catalog item (never physically deleting rows, protecting telemetry FKs).
    ///
    /// # Errors
    /// Returns an error if the entity does not exist, is already soft-deleted, or still has active child records.
    #[allow(clippy::too_many_lines)]
    pub async fn delete_resource(
        &self,
        resource: Resource,
        id: &str,
        expected_revision: Option<i64>,
    ) -> Result<i64> {
        let mut tx = self.pool.begin().await?;
        let rev = self.bump_revision(&mut tx, expected_revision).await?;

        let affected = match resource {
            Resource::Providers => {
                let child_cnt: i64 = sqlx::query_scalar(
                    "SELECT count(*) FROM catalog_provider_models WHERE provider_id = $1 AND NOT is_deleted",
                )
                .bind(id)
                .fetch_one(&mut *tx)
                .await?;
                ensure!(
                    child_cnt == 0,
                    "has_children: provider '{id}' still has {child_cnt} active models; delete them first"
                );
                let rows = sqlx::query(
                    "UPDATE catalog_providers \
                     SET is_deleted = TRUE, deleted_at = NOW(), enabled = FALSE, position = NULL, \
                         encrypted_key = NULL, updated_at = NOW() \
                     WHERE id = $1 AND NOT is_deleted",
                )
                .bind(id)
                .execute(&mut *tx)
                .await?
                .rows_affected();
                if rows > 0 {
                    soft_delete_owner_scripts(&mut tx, "provider_id", id).await?;
                }
                rows
            }
            Resource::ProviderModels => {
                let rows = sqlx::query(
                    "UPDATE catalog_provider_models \
                     SET is_deleted = TRUE, deleted_at = NOW(), enabled = FALSE, position = NULL, updated_at = NOW() \
                     WHERE id = $1 AND NOT is_deleted",
                )
                .bind(id)
                .execute(&mut *tx)
                .await?
                .rows_affected();
                if rows > 0 {
                    soft_delete_owner_scripts(&mut tx, "provider_model_id", id).await?;
                }
                rows
            }
            Resource::Projects => {
                let child_cnt: i64 = sqlx::query_scalar(
                    "SELECT count(*) FROM catalog_project_models WHERE project_id = $1 AND NOT is_deleted",
                )
                .bind(id)
                .fetch_one(&mut *tx)
                .await?;
                ensure!(
                    child_cnt == 0,
                    "has_children: project '{id}' still has {child_cnt} active call models; delete them first"
                );
                let rows = sqlx::query(
                    "UPDATE catalog_projects \
                     SET is_deleted = TRUE, deleted_at = NOW(), enabled = FALSE, position = NULL, \
                         api_key = NULL, previous_api_key = NULL, previous_api_key_expires_at = NULL, updated_at = NOW() \
                     WHERE id = $1 AND NOT is_deleted",
                )
                .bind(id)
                .execute(&mut *tx)
                .await?
                .rows_affected();
                if rows > 0 {
                    soft_delete_owner_scripts(&mut tx, "project_id", id).await?;
                }
                rows
            }
            Resource::ProjectModels => {
                let rows = sqlx::query(
                    "UPDATE catalog_project_models \
                     SET is_deleted = TRUE, deleted_at = NOW(), enabled = FALSE, position = NULL, updated_at = NOW() \
                     WHERE id = $1 AND NOT is_deleted",
                )
                .bind(id)
                .execute(&mut *tx)
                .await?
                .rows_affected();
                if rows > 0 {
                    soft_delete_owner_scripts(&mut tx, "project_model_id", id).await?;
                }
                rows
            }
            Resource::Routes => {
                let rows = sqlx::query(
                    "UPDATE catalog_route_rules \
                     SET is_deleted = TRUE, deleted_at = NOW(), enabled = FALSE, position = NULL, updated_at = NOW() \
                     WHERE id = $1 AND NOT is_deleted",
                )
                .bind(id)
                .execute(&mut *tx)
                .await?
                .rows_affected();
                if rows > 0 {
                    soft_delete_owner_scripts(&mut tx, "route_rule_id", id).await?;
                }
                rows
            }
        };

        if affected == 0 {
            bail!("not_found: active target '{id}' does not exist");
        }
        tx.commit().await?;
        Ok(rev)
    }

    /// Executes a batch enable, disable, or delete operation across multiple catalog IDs.
    ///
    /// # Errors
    /// Returns an error on revision conflict, active child entities, missing targets, or DB error.
    pub async fn batch_resource(
        &self,
        resource: Resource,
        ids: &[String],
        action: BatchAction,
        expected_revision: Option<i64>,
    ) -> Result<(i64, usize)> {
        ensure!(!ids.is_empty(), "ids must not be empty");
        ensure!(ids.len() <= 200, "too many ids in a single batch");

        let mut tx = self.pool.begin().await?;
        let rev = self.bump_revision(&mut tx, expected_revision).await?;

        let (table, script_fk) = match resource {
            Resource::Providers => ("catalog_providers", "provider_id"),
            Resource::ProviderModels => ("catalog_provider_models", "provider_model_id"),
            Resource::Projects => ("catalog_projects", "project_id"),
            Resource::ProjectModels => ("catalog_project_models", "project_model_id"),
            Resource::Routes => ("catalog_route_rules", "route_rule_id"),
        };

        let affected = match action {
            BatchAction::Enable | BatchAction::Disable => {
                let target_enabled = matches!(action, BatchAction::Enable);
                sqlx::query(&format!(
                    "UPDATE {table} \
                     SET enabled = $2, updated_at = NOW() \
                     WHERE id = ANY($1) AND NOT is_deleted"
                ))
                .bind(ids)
                .bind(target_enabled)
                .execute(&mut *tx)
                .await?
                .rows_affected()
            }
            BatchAction::Delete => {
                if matches!(resource, Resource::Providers) {
                    let child_cnt: i64 = sqlx::query_scalar(
                        "SELECT count(*) FROM catalog_provider_models WHERE provider_id = ANY($1) AND NOT is_deleted",
                    )
                    .bind(ids)
                    .fetch_one(&mut *tx)
                    .await?;
                    ensure!(
                        child_cnt == 0,
                        "has_children: selected providers still have {child_cnt} active models; delete them first"
                    );
                } else if matches!(resource, Resource::Projects) {
                    let child_cnt: i64 = sqlx::query_scalar(
                        "SELECT count(*) FROM catalog_project_models WHERE project_id = ANY($1) AND NOT is_deleted",
                    )
                    .bind(ids)
                    .fetch_one(&mut *tx)
                    .await?;
                    ensure!(
                        child_cnt == 0,
                        "has_children: selected projects still have {child_cnt} active call models; delete them first"
                    );
                }

                let extra_set = match resource {
                    Resource::Providers => ", encrypted_key = NULL",
                    Resource::Projects => {
                        ", api_key = NULL, previous_api_key = NULL, previous_api_key_expires_at = NULL"
                    }
                    _ => "",
                };
                let rows = sqlx::query(&format!(
                    "UPDATE {table} \
                     SET is_deleted = TRUE, deleted_at = NOW(), enabled = FALSE, position = NULL{extra_set}, updated_at = NOW() \
                     WHERE id = ANY($1) AND NOT is_deleted"
                ))
                .bind(ids)
                .execute(&mut *tx)
                .await?
                .rows_affected();

                if rows > 0 {
                    sqlx::query(&format!(
                        "UPDATE catalog_scripts \
                         SET is_deleted = TRUE, deleted_at = NOW(), enabled = FALSE, position = NULL, updated_at = NOW() \
                         WHERE {script_fk} = ANY($1) AND NOT is_deleted"
                    ))
                    .bind(ids)
                    .execute(&mut *tx)
                    .await?;
                }
                rows
            }
        };

        if affected == 0 {
            bail!("not_found: no matching active items found");
        }
        tx.commit().await?;
        Ok((rev, usize::try_from(affected).unwrap_or(0)))
    }

    /// Reorders all active entries in a resource table according to `ordered_ids`.
    ///
    /// # Errors
    /// Returns an error if `ordered_ids` does not match existing active rows or on DB failure.
    pub async fn reorder_resource(
        &self,
        resource: Resource,
        parent_id: Option<&str>,
        ordered_ids: &[String],
        expected_revision: Option<i64>,
    ) -> Result<i64> {
        ensure!(!ordered_ids.is_empty(), "orderedIds must not be empty");
        let mut tx = self.pool.begin().await?;
        let rev = self.bump_revision(&mut tx, expected_revision).await?;

        let (table, parent_col) = match resource {
            Resource::Providers => ("catalog_providers", None),
            Resource::ProviderModels => ("catalog_provider_models", Some("provider_id")),
            Resource::Projects => ("catalog_projects", None),
            Resource::ProjectModels => ("catalog_project_models", Some("project_id")),
            Resource::Routes => ("catalog_route_rules", None),
        };

        let existing: Vec<String> = if let Some(col) = parent_col {
            let pid = parent_id.ok_or_else(|| anyhow!("{col} is required"))?;
            sqlx::query_scalar(&format!(
                "SELECT id FROM {table} WHERE {col} = $1 AND NOT is_deleted ORDER BY position"
            ))
            .bind(pid)
            .fetch_all(&mut *tx)
            .await?
        } else {
            sqlx::query_scalar(&format!(
                "SELECT id FROM {table} WHERE NOT is_deleted ORDER BY position"
            ))
            .fetch_all(&mut *tx)
            .await?
        };

        ensure!(
            existing.len() == ordered_ids.len()
                && existing.iter().all(|id| ordered_ids.contains(id)),
            "orderedIds must contain the exact set of active IDs"
        );

        let offset = 1_000_000_i64;
        for (idx, item_id) in ordered_ids.iter().enumerate() {
            let temp_pos = offset + i64::try_from(idx).unwrap_or(0);
            sqlx::query(&format!(
                "UPDATE {table} SET position = $2 WHERE id = $1 AND NOT is_deleted"
            ))
            .bind(item_id)
            .bind(temp_pos)
            .execute(&mut *tx)
            .await?;
        }

        for (idx, item_id) in ordered_ids.iter().enumerate() {
            let final_pos = i64::try_from(idx).unwrap_or(0);
            sqlx::query(&format!(
                "UPDATE {table} SET position = $2, updated_at = NOW() WHERE id = $1 AND NOT is_deleted"
            ))
            .bind(item_id)
            .bind(final_pos)
            .execute(&mut *tx)
            .await?;
        }

        tx.commit().await?;
        Ok(rev)
    }

    /// Seeds a showcase v0.3.0 catalog when the database has `revision == 0`.
    ///
    /// # Errors
    /// Returns an error if catalog insertion fails.
    #[allow(clippy::too_many_lines)]
    pub async fn seed_demo_catalog_if_empty(&self) -> Result<bool> {
        if self.revision().await? > 0 {
            return Ok(false);
        }

        let (_, deepseek_id) = self
            .create_provider(ProviderWriteInput {
                id: None,
                slug: "deepseek".to_string(),
                name: "深度求索".to_string(),
                icon: "deepseek-color".to_string(),
                enabled: true,
                api_key: Some("sk-demo-deepseek-key".to_string()),
                clear_api_key: false,
                scripts: vec![ScriptItem {
                    id: String::new(),
                    slug: "deepseek-peak".to_string(),
                    name: "峰谷动态计费".to_string(),
                    enabled: true,
                    code: r#"export const meta = { baseUrl: "https://api.deepseek.com", currency: "CNY" };
export async function onBilling(b: BillingContext): Promise<void> {
  const p = b.model.meta.pricing as { input: string; cacheHit: string; output: string } | undefined;
  if (!p || !b.rawUsage) return;
  const started = new Date(b.requestStartedAtUtc);
  const utcMins = started.getUTCHours() * 60 + started.getUTCMinutes();
  const isOffPeak = utcMins >= 16 * 60 + 30 || utcMins < 30;
  const rate = isOffPeak ? "0.5" : "1";
  const hit = b.tokens.cacheRead;
  const miss = Math.max(0, b.tokens.input - hit);
  b.draft.setCurrency("CNY");
  b.draft.addInput("未命中缓存输入", linguist.decMul(linguist.costPerMillion(miss, p.input), rate), `${miss} tok`);
  b.draft.addCacheRead("缓存命中输入", linguist.decMul(linguist.costPerMillion(hit, p.cacheHit), rate), `${hit} tok`);
  b.draft.addOutput("模型输出", linguist.decMul(linguist.costPerMillion(b.tokens.output, p.output), rate), `${b.tokens.output} tok`);
  b.draft.setMeta("billingPeriod", isOffPeak ? "错峰 5 折" : "标准时段");
}"#
                    .to_string(),
                }],
                expected_revision: None,
            })
            .await?;

        self.create_provider_model(ProviderModelWriteInput {
            id: None,
            provider_id: deepseek_id,
            slug: "deepseek-v4-pro".to_string(),
            name: "DeepSeek V4 Pro".to_string(),
            icon: "deepseek-color".to_string(),
            enabled: true,
            scripts: vec![ScriptItem {
                id: String::new(),
                slug: "decl".to_string(),
                name: "能力与单价声明".to_string(),
                enabled: true,
                code: r#"export const tags = ["thinking", "tools", "streaming"];
export const meta = {
  maxInputTokens: 1000000,
  maxOutputTokens: 384000,
  pricing: { input: "2.0", cacheHit: "0.5", output: "8.0" }
};"#
                .to_string(),
            }],
            expected_revision: None,
        })
        .await?;

        let (_, coding_id) = self
            .create_project(ProjectWriteInput {
                id: None,
                slug: "coding".to_string(),
                name: "VS Code Coding".to_string(),
                icon: "githubcopilot".to_string(),
                enabled: true,
                api_key: "lin-proj-coding-demo".to_string(),
                scripts: vec![ScriptItem {
                    id: String::new(),
                    slug: "budget".to_string(),
                    name: "字符预算拦截".to_string(),
                    enabled: true,
                    code: r#"export const meta = { maxCharsLimit: 400000 };
export async function onIngress(ctx: IngressContext) {
  const limit = Number(ctx.request.project.meta.maxCharsLimit ?? 400000);
  if (ctx.request.body.messages?.length && ctx.request.body.messages.length > limit) {
    return { kind: "reject", statusCode: 400, message: `Exceeded project char budget: ${limit}` };
  }
}"#
                    .to_string(),
                }],
                expected_revision: None,
            })
            .await?;

        self.create_project_model(ProjectModelWriteInput {
            id: None,
            project_id: coding_id,
            slug: "smart-coder".to_string(),
            name: "Smart Coder".to_string(),
            icon: "cursor".to_string(),
            enabled: true,
            scripts: vec![ScriptItem {
                id: String::new(),
                slug: "defaults".to_string(),
                name: "默认参数预设".to_string(),
                enabled: true,
                code: r#"export const meta = { defaultEffort: "high" };
export async function onIngress(ctx: IngressContext) {
  if (ctx.request.body.reasoning_effort == null) {
    return { kind: "continue", request: { body: { reasoning_effort: ctx.request.callModel.meta.defaultEffort } } };
  }
}"#
                .to_string(),
            }],
            expected_revision: None,
        })
        .await?;

        self.create_route(RouteWriteInput {
            id: None,
            slug: "coding-smart-coder".to_string(),
            name: "编码助手智能极速路由".to_string(),
            icon: "openrouter".to_string(),
            enabled: true,
            scripts: vec![ScriptItem {
                id: String::new(),
                slug: "select".to_string(),
                name: "按标签与测速选路".to_string(),
                enabled: true,
                code: r#"export async function onRoute(ctx: RouteContext) {
  if (ctx.request.project.slug !== "coding" || ctx.request.callModel.slug !== "smart-coder") return;
  const pool = ctx.candidates.filter((c) => {
    if (ctx.request.body.messages && ctx.request.body.messages.some((m: any) => Array.isArray(m.content) && m.content.some((p: any) => p.type === "image_url")) && !c.model.tags.includes("vision")) return false;
    if (Array.isArray(ctx.request.body.tools) && ctx.request.body.tools.length > 0 && !c.model.tags.includes("tools")) return false;
    return true;
  });
  if (pool.length === 0) return { kind: "reject", statusCode: 400, message: "No eligible upstream model" };
  pool.sort((a, b) => (b.metrics.avgDecodeTps ?? 80) - (a.metrics.avgDecodeTps ?? 80));
  return {
    kind: "selectRoute",
    target: { providerId: pool[0].provider.id, modelId: pool[0].model.id, maxAttempts: 2 },
    fallbacks: pool.slice(1, 3).map((c) => ({ providerId: c.provider.id, modelId: c.model.id })),
    statePatch: { rewriteResponseModel: true },
  };
}"#
                .to_string(),
            }],
            expected_revision: None,
        })
        .await?;

        Ok(true)
    }
}

/// Validates and returns an existing immutable short-hash ID for update operations.
fn require_existing_id(raw: Option<&str>, kind: EntityKind, label: &str) -> Result<String> {
    let trimmed = raw.map_or("", str::trim);
    ensure!(
        short_id::is_valid_for_kind(trimmed, kind),
        "invalid {label} short-hash id '{trimmed}'"
    );
    Ok(trimmed.to_string())
}

/// Allocates a collision-free random short-hash ID in `table`.
async fn allocate_short_id(
    tx: &mut Transaction<'_, Postgres>,
    table: &str,
    kind: EntityKind,
) -> Result<String> {
    for _ in 0..8 {
        let candidate = short_id::generate_random(kind)?;
        let exists: bool = sqlx::query_scalar(&format!(
            "SELECT EXISTS(SELECT 1 FROM {table} WHERE id = $1)"
        ))
        .bind(&candidate)
        .fetch_one(&mut **tx)
        .await?;
        if !exists {
            return Ok(candidate);
        }
    }
    bail!("failed to allocate unique short-hash id in {table}")
}

/// Soft-deletes all active scripts belonging to a soft-deleted catalog entity.
async fn soft_delete_owner_scripts(
    tx: &mut Transaction<'_, Postgres>,
    fk_col: &str,
    owner_id: &str,
) -> Result<()> {
    sqlx::query(&format!(
        "UPDATE catalog_scripts \
         SET is_deleted = TRUE, deleted_at = NOW(), enabled = FALSE, position = NULL, updated_at = NOW() \
         WHERE {fk_col} = $1 AND NOT is_deleted"
    ))
    .bind(owner_id)
    .execute(&mut **tx)
    .await?;
    Ok(())
}

/// Diff-syncs an entity's `scripts[]` into `catalog_scripts`:
/// - Removed scripts are soft-deleted (`is_deleted = TRUE`), never physically deleted.
/// - Retained scripts preserve their immutable `scr_<8hex>` ID.
/// - Newly added scripts receive fresh random `scr_<8hex>` IDs.
#[allow(clippy::too_many_lines)]
async fn sync_entity_scripts(
    tx: &mut Transaction<'_, Postgres>,
    owner_type: &str,
    fk_col: &str,
    owner_id: &str,
    scripts: &[ScriptItem],
    per_unit_compiled: &[CompiledScriptChain],
) -> Result<()> {
    let mut resolved_ids = Vec::with_capacity(scripts.len());
    let mut is_existing = Vec::with_capacity(scripts.len());

    let existing_active: Vec<String> = sqlx::query_scalar(&format!(
        "SELECT id FROM catalog_scripts WHERE {fk_col} = $1 AND NOT is_deleted"
    ))
    .bind(owner_id)
    .fetch_all(&mut **tx)
    .await?;

    for item in scripts {
        let trimmed_id = item.id.trim();
        if trimmed_id.is_empty() {
            let new_id = allocate_short_id(tx, "catalog_scripts", EntityKind::Script).await?;
            resolved_ids.push(new_id);
            is_existing.push(false);
        } else {
            ensure!(
                short_id::is_valid_for_kind(trimmed_id, EntityKind::Script),
                "invalid script short-hash id '{trimmed_id}'"
            );
            ensure!(
                existing_active.iter().any(|eid| eid == trimmed_id),
                "script '{trimmed_id}' does not belong to active {owner_type} '{owner_id}'"
            );
            resolved_ids.push(trimmed_id.to_string());
            is_existing.push(true);
        }
    }

    let kept_ids: Vec<&str> = resolved_ids
        .iter()
        .zip(is_existing.iter())
        .filter_map(|(id, kept)| (*kept).then_some(id.as_str()))
        .collect();

    if kept_ids.is_empty() {
        soft_delete_owner_scripts(tx, fk_col, owner_id).await?;
    } else {
        sqlx::query(&format!(
            "UPDATE catalog_scripts \
             SET is_deleted = TRUE, deleted_at = NOW(), enabled = FALSE, position = NULL, updated_at = NOW() \
             WHERE {fk_col} = $1 AND NOT is_deleted AND NOT (id = ANY($2))"
        ))
        .bind(owner_id)
        .bind(&kept_ids)
        .execute(&mut **tx)
        .await?;

        // Shift kept scripts to temporary position and slug to avoid partial unique collisions on reorder/swap.
        for (idx, sid) in kept_ids.iter().enumerate() {
            let temp_pos = 1_000_000_i64 + i64::try_from(idx).unwrap_or(0);
            let temp_slug = format!("__tmp_{sid}");
            sqlx::query(
                "UPDATE catalog_scripts SET position = $2, slug = $3 WHERE id = $1 AND NOT is_deleted",
            )
            .bind(*sid)
            .bind(temp_pos)
            .bind(temp_slug)
            .execute(&mut **tx)
            .await?;
        }
    }

    for (idx, ((item, sid), (existing, unit_compiled))) in scripts
        .iter()
        .zip(resolved_ids.iter())
        .zip(is_existing.iter().zip(per_unit_compiled.iter()))
        .enumerate()
    {
        let pos = i64::try_from(idx).unwrap_or(0);
        let slug = item.slug.trim();
        let name = if item.name.trim().is_empty() {
            slug
        } else {
            item.name.trim()
        };

        if *existing {
            sqlx::query(
                "UPDATE catalog_scripts \
                 SET slug = $2, position = $3, name = $4, enabled = $5, code = $6, \
                     derived_tags = $7, derived_meta = $8, derived_hooks = $9, updated_at = NOW() \
                 WHERE id = $1 AND NOT is_deleted",
            )
            .bind(sid)
            .bind(slug)
            .bind(pos)
            .bind(name)
            .bind(item.enabled)
            .bind(&item.code)
            .bind(&unit_compiled.tags)
            .bind(sqlx::types::Json(&unit_compiled.meta))
            .bind(&unit_compiled.hooks)
            .execute(&mut **tx)
            .await?;
        } else {
            sqlx::query(&format!(
                "INSERT INTO catalog_scripts \
                 (id, owner_type, {fk_col}, slug, position, name, enabled, code, \
                  derived_tags, derived_meta, derived_hooks, updated_at) \
                 VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, $11, NOW())"
            ))
            .bind(sid)
            .bind(owner_type)
            .bind(owner_id)
            .bind(slug)
            .bind(pos)
            .bind(name)
            .bind(item.enabled)
            .bind(&item.code)
            .bind(&unit_compiled.tags)
            .bind(sqlx::types::Json(&unit_compiled.meta))
            .bind(&unit_compiled.hooks)
            .execute(&mut **tx)
            .await?;
        }
    }

    Ok(())
}

/// Resolves an icon slug, falling back to the derived default if blank.
fn resolve_icon<F>(raw: &str, fallback: F) -> String
where
    F: FnOnce() -> String,
{
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        fallback()
    } else {
        trimmed.to_string()
    }
}

//! Project call-model catalog write operations.

use anyhow::{Result, bail, ensure};

use super::PgCatalogProvider;
use super::shared::{allocate_short_id, require_existing_id, resolve_icon, sync_entity_scripts};
use super::types::ProjectModelWriteInput;
use crate::catalog::short_id::EntityKind;
use crate::models::infer_model_icon;
use crate::script_engine::compiler::ScriptScope;

impl PgCatalogProvider {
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
             (id, project_id, slug, position, name, icon, enabled, model_type, derived_tags, derived_meta, derived_hooks, updated_at) \
             VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, $11, NOW())",
        )
        .bind(&id)
        .bind(&pid)
        .bind(&slug)
        .bind(next_pos)
        .bind(&name)
        .bind(&icon)
        .bind(input.enabled)
        .bind(input.model_type.as_str())
        .bind(&compiled.tags)
        .bind(sqlx::types::Json(&compiled.meta))
        .bind(&compiled.hooks)
        .execute(&mut *tx)
        .await?;

        sync_entity_scripts(
            &mut tx,
            &self.secrets,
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
        let existing: Option<(String, String)> = sqlx::query_as(
            "SELECT project_id, model_type FROM catalog_project_models WHERE id = $1 AND NOT is_deleted FOR UPDATE",
        )
        .bind(&id)
        .fetch_optional(&mut *tx)
        .await?;
        let Some((existing_pid, existing_model_type)) = existing else {
            bail!("not_found: active callModel '{id}' does not exist");
        };
        if existing_model_type != input.model_type.as_str() {
            bail!(
                "invalid_model_type: modelType cannot be changed after creation (expected '{existing_model_type}', got '{}')",
                input.model_type.as_str()
            );
        }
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
            &self.secrets,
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
}

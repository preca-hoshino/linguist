//! Project catalog write operations.

use anyhow::{Result, bail, ensure};

use super::PgCatalogProvider;
use super::shared::{allocate_short_id, require_existing_id, resolve_icon, sync_entity_scripts};
use super::types::ProjectWriteInput;
use crate::catalog::short_id::EntityKind;
use crate::script_engine::compiler::ScriptScope;

impl PgCatalogProvider {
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

        let allowed_types: Vec<String> = {
            let mut out = Vec::new();
            for mt in &input.allowed_model_types {
                let s = mt.as_str().to_string();
                if !out.contains(&s) {
                    out.push(s);
                }
            }
            out
        };

        sqlx::query(
            "INSERT INTO catalog_projects \
             (id, slug, position, name, icon, enabled, api_key, allowed_model_types, derived_tags, derived_meta, derived_hooks, updated_at) \
             VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, $11, NOW())",
        )
        .bind(&id)
        .bind(&slug)
        .bind(next_pos)
        .bind(&name)
        .bind(&icon)
        .bind(input.enabled)
        .bind(&api_key)
        .bind(&allowed_types)
        .bind(&compiled.tags)
        .bind(sqlx::types::Json(&compiled.meta))
        .bind(&compiled.hooks)
        .execute(&mut *tx)
        .await?;

        sync_entity_scripts(
            &mut tx,
            &self.secrets,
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

        let allowed_types: Vec<String> = {
            let mut out = Vec::new();
            for mt in &input.allowed_model_types {
                let s = mt.as_str().to_string();
                if !out.contains(&s) {
                    out.push(s);
                }
            }
            out
        };

        if let Some(prev_key) = rotated_from {
            sqlx::query(
                "UPDATE catalog_projects \
                 SET slug = $2, name = $3, icon = $4, enabled = $5, api_key = $6, \
                     allowed_model_types = $11, \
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
            .bind(&allowed_types)
            .execute(&mut *tx)
            .await?;
        } else {
            sqlx::query(
                "UPDATE catalog_projects \
                 SET slug = $2, name = $3, icon = $4, enabled = $5, api_key = $6, \
                     allowed_model_types = $10, \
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
            .bind(&allowed_types)
            .execute(&mut *tx)
            .await?;
        }

        sync_entity_scripts(
            &mut tx,
            &self.secrets,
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
}

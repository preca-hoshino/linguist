//! Provider catalog write operations.

use anyhow::{Result, bail, ensure};

use super::PgCatalogProvider;
use super::shared::{allocate_short_id, require_existing_id, resolve_icon, sync_entity_scripts};
use super::types::ProviderWriteInput;
use crate::catalog::short_id::EntityKind;
use crate::models::infer_provider_icon;
use crate::script_engine::compiler::ScriptScope;

impl PgCatalogProvider {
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
}

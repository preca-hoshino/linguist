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
        ensure!(
            !input.health_check_enabled.unwrap_or(false) && input.health_check_model_id.is_none(),
            "create a provider model before configuring probes"
        );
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
            &self.secrets,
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

        if let Some(enabled) = input.health_check_enabled {
            ensure!(
                !enabled || input.health_check_model_id.is_some(),
                "select an enabled chat model for health checks"
            );
            if let Some(model) = &input.health_check_model_id {
                let valid: bool = sqlx::query_scalar(
                    "SELECT EXISTS(SELECT 1 FROM catalog_provider_models WHERE id=$1 AND provider_id=$2 AND NOT is_deleted AND model_type='chat' AND (enabled OR NOT $3))",
                )
                .bind(model)
                .bind(&id)
                .bind(enabled)
                .fetch_one(&mut *tx)
                .await?;
                ensure!(
                    valid,
                    "invalid health check model: must be an enabled chat model belonging to this provider"
                );
            }
            sqlx::query(
                "UPDATE catalog_providers SET health_enabled=$2,health_model_id=$3 WHERE id=$1",
            )
            .bind(&id)
            .bind(enabled)
            .bind(&input.health_check_model_id)
            .execute(&mut *tx)
            .await?;
        }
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
            &self.secrets,
            "provider",
            "provider_id",
            &id,
            &input.scripts,
            &per_unit,
        )
        .await?;

        sqlx::query("UPDATE provider_health h SET suspended_at=NULL,reason=NULL,script_name=NULL,script_id=NULL,snapshot='{}',lease=NULL,lease_until=NULL WHERE provider_id=$1 AND script_id IS NOT NULL AND NOT EXISTS (SELECT FROM catalog_scripts s WHERE s.id=h.script_id AND s.enabled AND NOT s.is_deleted AND 'onHealthCheck'=ANY(s.derived_hooks))")
          .bind(&id).execute(&mut *tx).await?;
        tx.commit().await?;
        Ok(rev)
    }
}

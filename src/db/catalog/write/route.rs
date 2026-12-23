//! Routing-rule catalog write operations.

use anyhow::{Result, bail, ensure};

use super::PgCatalogProvider;
use super::shared::{allocate_short_id, require_existing_id, resolve_icon, sync_entity_scripts};
use super::types::RouteWriteInput;
use crate::catalog::short_id::EntityKind;
use crate::models::validate_declarative_route_config;
use crate::script_engine::compiler::ScriptScope;

impl PgCatalogProvider {
    /// Creates a new route rule at the end of the route chain and returns `(committed_revision, short_hash_id)`.
    ///
    /// # Errors
    /// Returns an error if slug/name is blank or scripts fail compilation.
    pub async fn create_route(&self, input: RouteWriteInput) -> Result<(i64, String)> {
        let slug = input.slug.trim().to_string();
        ensure!(!slug.is_empty(), "route slug must not be blank");
        let name = input.name.trim().to_string();
        ensure!(!name.is_empty(), "route name must not be blank");
        if let Some(cfg) = &input.route_config {
            validate_declarative_route_config(cfg)?;
        }
        let route_config_json = input
            .route_config
            .as_ref()
            .map(serde_json::to_value)
            .transpose()?;
        let model_type_str = input.model_type.map(crate::models::ModelType::as_str);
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
             (id, slug, position, name, icon, enabled, model_type, route_config, derived_tags, derived_meta, derived_hooks, updated_at) \
             VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, $11, NOW())",
        )
        .bind(&id)
        .bind(&slug)
        .bind(next_pos)
        .bind(&name)
        .bind(&icon)
        .bind(input.enabled)
        .bind(model_type_str)
        .bind(&route_config_json)
        .bind(&compiled.tags)
        .bind(sqlx::types::Json(&compiled.meta))
        .bind(&compiled.hooks)
        .execute(&mut *tx)
        .await?;

        sync_entity_scripts(
            &mut tx,
            &self.secrets,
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
        if let Some(cfg) = &input.route_config {
            validate_declarative_route_config(cfg)?;
        }
        let route_config_json = input
            .route_config
            .as_ref()
            .map(serde_json::to_value)
            .transpose()?;
        let model_type_str = input.model_type.map(crate::models::ModelType::as_str);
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
                 model_type = $6, route_config = $7, \
                 derived_tags = $8, derived_meta = $9, derived_hooks = $10, updated_at = NOW() \
             WHERE id = $1 AND NOT is_deleted",
        )
        .bind(&id)
        .bind(&slug)
        .bind(&name)
        .bind(&icon)
        .bind(input.enabled)
        .bind(model_type_str)
        .bind(&route_config_json)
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
            &self.secrets,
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
}

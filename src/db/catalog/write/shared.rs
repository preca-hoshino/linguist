//! Shared catalog write validation, transaction, and script synchronization helpers.

use std::collections::BTreeMap;

use anyhow::{Context, Result, bail, ensure};
use sqlx::{Postgres, Transaction};

use super::PgCatalogProvider;
use crate::catalog::secrets::CatalogSecrets;
use crate::catalog::short_id::{self, EntityKind};
use crate::catalog::validation::validate_script_items;
use crate::models::{CompiledScriptChain, ScriptItem};
use crate::script_engine::compiler::ScriptScope;

impl PgCatalogProvider {
    /// Compiles and validates a script chain off the async runtime.
    pub(super) async fn compile_and_validate_scripts(
        &self,
        scripts: &[ScriptItem],
        owner: &str,
        scope: ScriptScope,
    ) -> Result<(CompiledScriptChain, Vec<CompiledScriptChain>)> {
        validate_script_items(scripts, owner, true)?;
        let engine = self.engine.clone();
        let list = scripts.to_vec();
        tokio::task::spawn_blocking(move || {
            let mut per_unit = Vec::with_capacity(list.len());
            for (index, item) in list.iter().enumerate() {
                let unit = engine
                    .compile_chain(std::slice::from_ref(item), scope)
                    .map_err(|err| {
                        anyhow::anyhow!("script_compile_failed: scripts[{index}].code: {err:#}")
                    })?;
                per_unit.push(unit);
            }
            let chain = engine
                .compile_chain(&list, scope)
                .map_err(|err| anyhow::anyhow!("script_compile_failed: scripts: {err:#}"))?;
            Ok((chain, per_unit))
        })
        .await
        .context("script compilation task panicked")?
    }

    /// Locks `catalog_state`, validates `key_tag` and `expected_revision`, and increments revision.
    pub(super) async fn bump_revision(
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
}

/// Validates and returns an existing immutable short-hash ID for update operations.
pub(super) fn require_existing_id(
    raw: Option<&str>,
    kind: EntityKind,
    label: &str,
) -> Result<String> {
    let trimmed = raw.map_or("", str::trim);
    ensure!(
        short_id::is_valid_for_kind(trimmed, kind),
        "invalid {label} short-hash id '{trimmed}'"
    );
    Ok(trimmed.to_string())
}

/// Allocates a collision-free random short-hash ID in `table`.
pub(super) async fn allocate_short_id(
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
pub(super) async fn soft_delete_owner_scripts(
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
pub(super) async fn sync_entity_scripts(
    tx: &mut Transaction<'_, Postgres>,
    secrets: &CatalogSecrets,
    owner_type: &str,
    fk_col: &str,
    owner_id: &str,
    scripts: &[ScriptItem],
    per_unit_compiled: &[CompiledScriptChain],
) -> Result<()> {
    let mut resolved_ids = Vec::with_capacity(scripts.len());
    let mut is_existing = Vec::with_capacity(scripts.len());

    let existing_rows: Vec<(String, Option<Vec<u8>>)> = sqlx::query_as(&format!(
        "SELECT id, encrypted_secret_config FROM catalog_scripts WHERE {fk_col} = $1 AND NOT is_deleted"
    ))
    .bind(owner_id)
    .fetch_all(&mut **tx)
    .await?;
    let mut existing_secrets_by_id: BTreeMap<String, Option<Vec<u8>>> =
        existing_rows.into_iter().collect();

    for (index, item) in scripts.iter().enumerate() {
        let trimmed_id = item.id.trim();
        if trimmed_id.is_empty() {
            let new_id = allocate_short_id(tx, "catalog_scripts", EntityKind::Script).await?;
            resolved_ids.push(new_id);
            is_existing.push(false);
        } else {
            ensure!(
                short_id::is_valid_for_kind(trimmed_id, EntityKind::Script),
                "scripts[{index}].id must be an existing scr_<8hex> ID or blank for a new script"
            );
            ensure!(
                existing_secrets_by_id.contains_key(trimmed_id),
                "scripts[{index}].id '{trimmed_id}' does not belong to active {owner_type} '{owner_id}'"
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

        let (persisted_config, persisted_version, has_inspector) = if item.enabled {
            (
                &unit_compiled.normalized_config,
                unit_compiled.config_version.max(1),
                unit_compiled.has_inspector,
            )
        } else {
            (
                &item.config,
                item.config_version.max(1),
                item.has_inspector,
            )
        };

        let existing_blob = existing_secrets_by_id.remove(sid).flatten();
        let sealed_secrets = if let Some(updates) = &item.secret_values {
            let mut merged = secrets.open_script_secrets(sid, existing_blob)?;
            for (k, v) in updates {
                match v {
                    Some(val) if !val.is_empty() => {
                        merged.insert(k.clone(), val.clone());
                    }
                    _ => {
                        merged.remove(k);
                    }
                }
            }
            secrets.seal_script_secrets(sid, &merged)?
        } else {
            existing_blob
        };

        if *existing {
            sqlx::query(
                "UPDATE catalog_scripts \
                 SET slug = $2, position = $3, name = $4, enabled = $5, code = $6, \
                     derived_tags = $7, derived_meta = $8, derived_hooks = $9, \
                     config = $10, config_version = $11, encrypted_secret_config = $12, \
                     has_inspector = $13, updated_at = NOW() \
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
            .bind(sqlx::types::Json(persisted_config))
            .bind(persisted_version)
            .bind(sealed_secrets)
            .bind(has_inspector)
            .execute(&mut **tx)
            .await?;
        } else {
            sqlx::query(&format!(
                "INSERT INTO catalog_scripts \
                 (id, owner_type, {fk_col}, slug, position, name, enabled, code, \
                  derived_tags, derived_meta, derived_hooks, \
                  config, config_version, encrypted_secret_config, has_inspector, updated_at) \
                 VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, $11, $12, $13, $14, $15, NOW())"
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
            .bind(sqlx::types::Json(persisted_config))
            .bind(persisted_version)
            .bind(sealed_secrets)
            .bind(has_inspector)
            .execute(&mut **tx)
            .await?;
        }
    }

    Ok(())
}

/// Resolves an icon slug, falling back to the derived default if blank.
pub(super) fn resolve_icon<F>(raw: &str, fallback: F) -> String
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

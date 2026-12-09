//! Catalog delete, batch, reorder, and demonstration-seed operations.

use anyhow::{Result, anyhow, bail, ensure};

use super::PgCatalogProvider;
use super::shared::soft_delete_owner_scripts;
use super::types::BatchAction;
use crate::catalog::read::Resource;

impl PgCatalogProvider {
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
}

//! Explicit single-transaction v0.2 -> v0.3 short-hash & soft-delete in-place database migrator.

use std::collections::{BTreeMap, HashMap, HashSet};

use anyhow::{Context, Result, bail, ensure};
use chrono::{DateTime, Utc};
use serde_json::Value;
use sqlx::{PgPool, Postgres, Row, Transaction};
use tracing::info;

use super::secrets::CatalogSecrets;
use super::short_id::{self, EntityKind};
use crate::models::{CompiledScriptChain, ScriptItem};
use crate::script_engine::ScriptEngine;
use crate::script_engine::compiler::ScriptScope;

/// Summary report emitted by `migrate-v3` (both `--dry-run` and live execution).
#[derive(Debug, Clone)]
pub struct MigrateV3Report {
    /// Whether changes were rolled back (`--dry-run`).
    pub dry_run: bool,
    /// Active providers migrated.
    pub providers: usize,
    /// Active provider models migrated.
    pub provider_models: usize,
    /// Active projects migrated.
    pub projects: usize,
    /// Active project call models migrated.
    pub call_models: usize,
    /// Active routes migrated.
    pub routes: usize,
    /// Active scripts migrated.
    pub scripts: usize,
    /// Archived soft-deleted entities synthesized for historical FK integrity.
    pub archived_orphans: usize,
    /// Total `request_logs` rows migrated.
    pub request_logs: i64,
    /// Total `daily_model_stats` rows rebuilt.
    pub daily_model_stats: i64,
}

/// Runs the single-transaction v0.2 -> v0.3 in-place PostgreSQL migration.
///
/// # Errors
/// Returns an error if the database is not on `schema_version = 2`, key material mismatches,
/// script compilation fails, or post-migration invariants fail (triggering automatic rollback).
#[allow(clippy::too_many_lines, clippy::similar_names)]
pub async fn run(
    pool: &PgPool,
    secrets: &CatalogSecrets,
    engine: &ScriptEngine,
    tz_offset_secs: i32,
    dry_run: bool,
) -> Result<MigrateV3Report> {
    let mut tx = pool.begin().await?;

    let state_row = sqlx::query(
        "SELECT schema_version, revision, key_tag, billing_fx_rates \
         FROM catalog_state WHERE singleton FOR UPDATE",
    )
    .fetch_one(&mut *tx)
    .await
    .context("failed to lock catalog_state")?;

    let schema_version: i32 = state_row.try_get("schema_version")?;
    ensure!(
        schema_version == 2,
        "expected catalog_state.schema_version = 2, found {schema_version}"
    );
    let old_rev: i64 = state_row.try_get("revision")?;
    let key_tag: Option<Vec<u8>> = state_row.try_get("key_tag")?;
    let fx_rates: Option<Value> = state_row.try_get("billing_fx_rates")?;

    if let Some(tag) = key_tag.as_deref() {
        ensure!(
            tag == secrets.key_tag().as_slice(),
            "LINGUIST_CATALOG_KEY does not match the PostgreSQL catalog"
        );
    }

    // 1. Capture pre-migration telemetry invariants.
    let pre_row = sqlx::query(
        "SELECT COUNT(*)::BIGINT AS cnt, COALESCE(SUM(total_tokens), 0)::BIGINT AS toks FROM request_logs",
    )
    .fetch_one(&mut *tx)
    .await?;
    let pre_log_count: i64 = pre_row.try_get("cnt")?;
    let pre_total_tokens: i64 = pre_row.try_get("toks")?;

    let pre_billing = fetch_billing_sums(&mut tx).await?;

    // 2. Load existing v2 catalog rows.
    let old_providers = sqlx::query_as::<_, V2ProviderRow>(
        "SELECT id, position, name, icon, enabled, encrypted_key, scripts, updated_at \
         FROM catalog_providers ORDER BY position ASC",
    )
    .fetch_all(&mut *tx)
    .await?;

    let old_models = sqlx::query_as::<_, V2ModelRow>(
        "SELECT provider_id, id, position, name, icon, enabled, scripts, updated_at \
         FROM catalog_provider_models ORDER BY provider_id, position ASC",
    )
    .fetch_all(&mut *tx)
    .await?;

    let old_projects = sqlx::query_as::<_, V2ProjectRow>(
        "SELECT id, position, name, icon, enabled, api_key, scripts, updated_at \
         FROM catalog_projects ORDER BY position ASC",
    )
    .fetch_all(&mut *tx)
    .await?;

    let old_call_models = sqlx::query_as::<_, V2ProjectModelRow>(
        "SELECT project_id, id, position, name, icon, enabled, scripts, updated_at \
         FROM catalog_project_models ORDER BY project_id, position ASC",
    )
    .fetch_all(&mut *tx)
    .await?;

    let old_routes = sqlx::query_as::<_, V2RouteRow>(
        "SELECT id, position, name, icon, enabled, scripts, updated_at \
         FROM catalog_route_rules ORDER BY position ASC",
    )
    .fetch_all(&mut *tx)
    .await?;

    // 3. Allocate deterministic short-hash IDs for active entities.
    let mut used_ids: HashSet<String> = HashSet::new();
    let mut prov_map: HashMap<String, String> = HashMap::new();
    let mut model_map: HashMap<(String, String), String> = HashMap::new();
    let mut proj_map: HashMap<String, String> = HashMap::new();
    let mut cm_map: HashMap<(String, String), String> = HashMap::new();
    let mut route_map: HashMap<String, String> = HashMap::new();

    for p in &old_providers {
        let new_id = alloc_det(&mut used_ids, EntityKind::Provider, &p.id);
        prov_map.insert(p.id.clone(), new_id);
    }
    for m in &old_models {
        let key = format!("{}/{}", m.provider_id, m.id);
        let new_id = alloc_det(&mut used_ids, EntityKind::ProviderModel, &key);
        model_map.insert((m.provider_id.clone(), m.id.clone()), new_id);
    }
    for p in &old_projects {
        let new_id = alloc_det(&mut used_ids, EntityKind::Project, &p.id);
        proj_map.insert(p.id.clone(), new_id);
    }
    for cm in &old_call_models {
        let key = format!("{}/{}", cm.project_id, cm.id);
        let new_id = alloc_det(&mut used_ids, EntityKind::ProjectModel, &key);
        cm_map.insert((cm.project_id.clone(), cm.id.clone()), new_id);
    }
    for r in &old_routes {
        let new_id = alloc_det(&mut used_ids, EntityKind::RouteRule, &r.id);
        route_map.insert(r.id.clone(), new_id);
    }

    // 4. Discover historical orphan references in request_logs and daily_model_stats.
    let mut orphan_providers: Vec<ArchivedEntity> = Vec::new();
    let mut orphan_models: Vec<ArchivedChildEntity> = Vec::new();
    let mut orphan_projects: Vec<ArchivedEntity> = Vec::new();
    let mut orphan_call_models: Vec<ArchivedChildEntity> = Vec::new();
    let mut orphan_routes: Vec<ArchivedEntity> = Vec::new();

    let hist_prov_rows = sqlx::query(
        "SELECT provider_id AS id, MAX(provider_name) AS name, MAX(created_at) AS last_seen \
         FROM request_logs GROUP BY provider_id \
         UNION \
         SELECT provider_id AS id, MAX(provider_name) AS name, MAX(updated_at) AS last_seen \
         FROM daily_model_stats GROUP BY provider_id",
    )
    .fetch_all(&mut *tx)
    .await?;
    for row in hist_prov_rows {
        let old_id: String = row.try_get("id")?;
        if !prov_map.contains_key(&old_id) {
            let new_id = alloc_det(&mut used_ids, EntityKind::Provider, &old_id);
            let name: String = row.try_get("name")?;
            let last_seen: DateTime<Utc> = row.try_get("last_seen")?;
            prov_map.insert(old_id.clone(), new_id.clone());
            orphan_providers.push(ArchivedEntity {
                id: new_id,
                slug: nonblank_or(&old_id, "archived-provider"),
                name: nonblank_or(&name, &old_id),
                icon: crate::models::infer_provider_icon(&old_id, &name),
                deleted_at: last_seen,
            });
        }
    }

    let hist_model_rows = sqlx::query(
        "SELECT provider_id AS pid, model_id AS mid, MAX(model_name) AS name, MAX(created_at) AS last_seen \
         FROM request_logs GROUP BY provider_id, model_id \
         UNION \
         SELECT provider_id AS pid, model_id AS mid, MAX(model_name) AS name, MAX(updated_at) AS last_seen \
         FROM daily_model_stats GROUP BY provider_id, model_id",
    )
    .fetch_all(&mut *tx)
    .await?;
    for row in hist_model_rows {
        let old_pid: String = row.try_get("pid")?;
        let old_mid: String = row.try_get("mid")?;
        if let std::collections::hash_map::Entry::Vacant(e) =
            model_map.entry((old_pid.clone(), old_mid.clone()))
        {
            let new_pid = prov_map
                .get(&old_pid)
                .cloned()
                .context("missing archived parent provider")?;
            let key = format!("{old_pid}/{old_mid}");
            let new_id = alloc_det(&mut used_ids, EntityKind::ProviderModel, &key);
            let name: String = row.try_get("name")?;
            let last_seen: DateTime<Utc> = row.try_get("last_seen")?;
            e.insert(new_id.clone());
            orphan_models.push(ArchivedChildEntity {
                id: new_id,
                parent_id: new_pid,
                slug: nonblank_or(&old_mid, "archived-model"),
                name: nonblank_or(&name, &old_mid),
                icon: crate::models::infer_model_icon(&old_mid, &name, "openai"),
                deleted_at: last_seen,
            });
        }
    }

    let hist_proj_rows = sqlx::query(
        "SELECT project_id AS id, MAX(project_name) AS name, MAX(created_at) AS last_seen \
         FROM request_logs GROUP BY project_id \
         UNION \
         SELECT project_id AS id, project_id AS name, MAX(updated_at) AS last_seen \
         FROM daily_model_stats GROUP BY project_id",
    )
    .fetch_all(&mut *tx)
    .await?;
    for row in hist_proj_rows {
        let old_id: String = row.try_get("id")?;
        if !proj_map.contains_key(&old_id) {
            let new_id = alloc_det(&mut used_ids, EntityKind::Project, &old_id);
            let name: String = row.try_get("name")?;
            let last_seen: DateTime<Utc> = row.try_get("last_seen")?;
            proj_map.insert(old_id.clone(), new_id.clone());
            orphan_projects.push(ArchivedEntity {
                id: new_id,
                slug: sanitize_project_slug(&old_id),
                name: nonblank_or(&name, &old_id),
                icon: "copilot-color".to_string(),
                deleted_at: last_seen,
            });
        }
    }

    let hist_cm_rows = sqlx::query(
        "SELECT project_id AS pid, call_model_id AS cid, MAX(call_model_name) AS name, MAX(created_at) AS last_seen \
         FROM request_logs GROUP BY project_id, call_model_id",
    )
    .fetch_all(&mut *tx)
    .await?;
    for row in hist_cm_rows {
        let old_pid: String = row.try_get("pid")?;
        let old_cid: String = row.try_get("cid")?;
        if let std::collections::hash_map::Entry::Vacant(e) =
            cm_map.entry((old_pid.clone(), old_cid.clone()))
        {
            let new_pid = proj_map
                .get(&old_pid)
                .cloned()
                .context("missing archived parent project")?;
            let key = format!("{old_pid}/{old_cid}");
            let new_id = alloc_det(&mut used_ids, EntityKind::ProjectModel, &key);
            let name: String = row.try_get("name")?;
            let last_seen: DateTime<Utc> = row.try_get("last_seen")?;
            let slug = if old_cid.trim().is_empty() || old_cid.trim() == "*" {
                "_legacy".to_string()
            } else {
                old_cid.clone()
            };
            e.insert(new_id.clone());
            orphan_call_models.push(ArchivedChildEntity {
                id: new_id,
                parent_id: new_pid,
                slug,
                name: nonblank_or(&name, &old_cid),
                icon: "openai".to_string(),
                deleted_at: last_seen,
            });
        }
    }

    let hist_route_rows = sqlx::query(
        "SELECT route_rule_id AS id, MAX(created_at) AS last_seen \
         FROM request_logs WHERE btrim(route_rule_id) <> '' GROUP BY route_rule_id",
    )
    .fetch_all(&mut *tx)
    .await?;
    for row in hist_route_rows {
        let old_id: String = row.try_get("id")?;
        if !route_map.contains_key(&old_id) {
            let new_id = alloc_det(&mut used_ids, EntityKind::RouteRule, &old_id);
            let last_seen: DateTime<Utc> = row.try_get("last_seen")?;
            route_map.insert(old_id.clone(), new_id.clone());
            orphan_routes.push(ArchivedEntity {
                id: new_id,
                slug: old_id.clone(),
                name: old_id,
                icon: "openrouter".to_string(),
                deleted_at: last_seen,
            });
        }
    }

    let archived_orphans = orphan_providers.len()
        + orphan_models.len()
        + orphan_projects.len()
        + orphan_call_models.len()
        + orphan_routes.len();

    // 5. Re-encrypt provider keys with new short-hash AAD and compile/adapt all scripts.
    let mut prepared_providers = Vec::with_capacity(old_providers.len());
    let mut prepared_scripts: Vec<PreparedScript> = Vec::new();

    for p in &old_providers {
        let new_id = prov_map[&p.id].clone();
        let plain_key = secrets
            .open_provider(&p.id, p.encrypted_key.clone())
            .with_context(|| format!("failed to decrypt key for provider '{}'", p.id))?;
        let re_sealed = secrets.seal_provider(&new_id, &plain_key)?;
        let (chain, units) = compile_v2_scripts(
            engine,
            &mut used_ids,
            "provider",
            &p.id,
            &new_id,
            &p.scripts.0,
            ScriptScope::Provider,
            false,
        )?;
        prepared_scripts.extend(units);
        prepared_providers.push((p, new_id, re_sealed, chain));
    }

    let mut prepared_models = Vec::with_capacity(old_models.len());
    for m in &old_models {
        let new_pid = prov_map[&m.provider_id].clone();
        let new_id = model_map[&(m.provider_id.clone(), m.id.clone())].clone();
        let (chain, units) = compile_v2_scripts(
            engine,
            &mut used_ids,
            "provider_model",
            &format!("{}/{}", m.provider_id, m.id),
            &new_id,
            &m.scripts.0,
            ScriptScope::Model,
            false,
        )?;
        prepared_scripts.extend(units);
        prepared_models.push((m, new_id, new_pid, chain));
    }

    let mut prepared_projects = Vec::with_capacity(old_projects.len());
    for p in &old_projects {
        let new_id = proj_map[&p.id].clone();
        let (chain, units) = compile_v2_scripts(
            engine,
            &mut used_ids,
            "project",
            &p.id,
            &new_id,
            &p.scripts.0,
            ScriptScope::Project,
            false,
        )?;
        prepared_scripts.extend(units);
        prepared_projects.push((p, new_id, chain));
    }

    let mut prepared_call_models = Vec::with_capacity(old_call_models.len());
    for cm in &old_call_models {
        let new_pid = proj_map[&cm.project_id].clone();
        let new_id = cm_map[&(cm.project_id.clone(), cm.id.clone())].clone();
        let (chain, units) = compile_v2_scripts(
            engine,
            &mut used_ids,
            "project_model",
            &format!("{}/{}", cm.project_id, cm.id),
            &new_id,
            &cm.scripts.0,
            ScriptScope::CallModel,
            false,
        )?;
        prepared_scripts.extend(units);
        prepared_call_models.push((cm, new_id, new_pid, chain));
    }

    let mut prepared_routes = Vec::with_capacity(old_routes.len());
    for r in &old_routes {
        let new_id = route_map[&r.id].clone();
        let (chain, units) = compile_v2_scripts(
            engine,
            &mut used_ids,
            "route",
            &r.id,
            &new_id,
            &r.scripts.0,
            ScriptScope::Route,
            true,
        )?;
        prepared_scripts.extend(units);
        prepared_routes.push((r, new_id, chain));
    }

    // 6. Drop old v2 catalog tables & daily_model_stats, create v3 tables, and insert migrated rows.
    sqlx::raw_sql(
        "DROP TABLE IF EXISTS daily_model_stats; \
         DROP TABLE IF EXISTS catalog_scripts; \
         DROP TABLE IF EXISTS catalog_route_rules; \
         DROP TABLE IF EXISTS catalog_project_models; \
         DROP TABLE IF EXISTS catalog_projects; \
         DROP TABLE IF EXISTS catalog_provider_models; \
         DROP TABLE IF EXISTS catalog_providers; \
         DROP TABLE IF EXISTS catalog_state;",
    )
    .execute(&mut *tx)
    .await?;

    create_v3_catalog_and_stats_tables(&mut tx).await?;

    sqlx::query(
        "INSERT INTO catalog_state (singleton, schema_version, revision, key_tag, billing_fx_rates, updated_at) \
         VALUES (TRUE, 3, $1, $2, $3, NOW())",
    )
    .bind(old_rev + 1)
    .bind(key_tag)
    .bind(fx_rates)
    .execute(&mut *tx)
    .await?;

    for (p, new_id, sealed, chain) in &prepared_providers {
        sqlx::query(
            "INSERT INTO catalog_providers \
             (id, slug, position, name, icon, enabled, encrypted_key, derived_tags, derived_meta, derived_hooks, created_at, updated_at) \
             VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, $11, $11)",
        )
        .bind(new_id)
        .bind(&p.id)
        .bind(p.position)
        .bind(&p.name)
        .bind(&p.icon)
        .bind(p.enabled)
        .bind(sealed)
        .bind(&chain.tags)
        .bind(sqlx::types::Json(&chain.meta))
        .bind(&chain.hooks)
        .bind(p.updated_at)
        .execute(&mut *tx)
        .await?;
    }
    for arch in &orphan_providers {
        sqlx::query(
            "INSERT INTO catalog_providers \
             (id, slug, position, name, icon, enabled, encrypted_key, is_deleted, deleted_at, created_at, updated_at) \
             VALUES ($1, $2, NULL, $3, $4, FALSE, NULL, TRUE, $5, $5, $5)",
        )
        .bind(&arch.id)
        .bind(&arch.slug)
        .bind(&arch.name)
        .bind(&arch.icon)
        .bind(arch.deleted_at)
        .execute(&mut *tx)
        .await?;
    }

    for (m, new_id, new_pid, chain) in &prepared_models {
        sqlx::query(
            "INSERT INTO catalog_provider_models \
             (id, provider_id, slug, position, name, icon, enabled, derived_tags, derived_meta, derived_hooks, created_at, updated_at) \
             VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, $11, $11)",
        )
        .bind(new_id)
        .bind(new_pid)
        .bind(&m.id)
        .bind(m.position)
        .bind(&m.name)
        .bind(&m.icon)
        .bind(m.enabled)
        .bind(&chain.tags)
        .bind(sqlx::types::Json(&chain.meta))
        .bind(&chain.hooks)
        .bind(m.updated_at)
        .execute(&mut *tx)
        .await?;
    }
    for arch in &orphan_models {
        sqlx::query(
            "INSERT INTO catalog_provider_models \
             (id, provider_id, slug, position, name, icon, enabled, is_deleted, deleted_at, created_at, updated_at) \
             VALUES ($1, $2, $3, NULL, $4, $5, FALSE, TRUE, $6, $6, $6)",
        )
        .bind(&arch.id)
        .bind(&arch.parent_id)
        .bind(&arch.slug)
        .bind(&arch.name)
        .bind(&arch.icon)
        .bind(arch.deleted_at)
        .execute(&mut *tx)
        .await?;
    }

    for (p, new_id, chain) in &prepared_projects {
        sqlx::query(
            "INSERT INTO catalog_projects \
             (id, slug, position, name, icon, enabled, api_key, derived_tags, derived_meta, derived_hooks, created_at, updated_at) \
             VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, $11, $11)",
        )
        .bind(new_id)
        .bind(&p.id)
        .bind(p.position)
        .bind(&p.name)
        .bind(&p.icon)
        .bind(p.enabled)
        .bind(&p.api_key)
        .bind(&chain.tags)
        .bind(sqlx::types::Json(&chain.meta))
        .bind(&chain.hooks)
        .bind(p.updated_at)
        .execute(&mut *tx)
        .await?;
    }
    for arch in &orphan_projects {
        sqlx::query(
            "INSERT INTO catalog_projects \
             (id, slug, position, name, icon, enabled, api_key, is_deleted, deleted_at, created_at, updated_at) \
             VALUES ($1, $2, NULL, $3, $4, FALSE, NULL, TRUE, $5, $5, $5)",
        )
        .bind(&arch.id)
        .bind(&arch.slug)
        .bind(&arch.name)
        .bind(&arch.icon)
        .bind(arch.deleted_at)
        .execute(&mut *tx)
        .await?;
    }

    for (cm, new_id, new_pid, chain) in &prepared_call_models {
        sqlx::query(
            "INSERT INTO catalog_project_models \
             (id, project_id, slug, position, name, icon, enabled, derived_tags, derived_meta, derived_hooks, created_at, updated_at) \
             VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, $11, $11)",
        )
        .bind(new_id)
        .bind(new_pid)
        .bind(&cm.id)
        .bind(cm.position)
        .bind(&cm.name)
        .bind(&cm.icon)
        .bind(cm.enabled)
        .bind(&chain.tags)
        .bind(sqlx::types::Json(&chain.meta))
        .bind(&chain.hooks)
        .bind(cm.updated_at)
        .execute(&mut *tx)
        .await?;
    }
    for arch in &orphan_call_models {
        sqlx::query(
            "INSERT INTO catalog_project_models \
             (id, project_id, slug, position, name, icon, enabled, is_deleted, deleted_at, created_at, updated_at) \
             VALUES ($1, $2, $3, NULL, $4, $5, FALSE, TRUE, $6, $6, $6)",
        )
        .bind(&arch.id)
        .bind(&arch.parent_id)
        .bind(&arch.slug)
        .bind(&arch.name)
        .bind(&arch.icon)
        .bind(arch.deleted_at)
        .execute(&mut *tx)
        .await?;
    }

    for (r, new_id, chain) in &prepared_routes {
        sqlx::query(
            "INSERT INTO catalog_route_rules \
             (id, slug, position, name, icon, enabled, derived_tags, derived_meta, derived_hooks, created_at, updated_at) \
             VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, $10)",
        )
        .bind(new_id)
        .bind(&r.id)
        .bind(r.position)
        .bind(&r.name)
        .bind(&r.icon)
        .bind(r.enabled)
        .bind(&chain.tags)
        .bind(sqlx::types::Json(&chain.meta))
        .bind(&chain.hooks)
        .bind(r.updated_at)
        .execute(&mut *tx)
        .await?;
    }
    for arch in &orphan_routes {
        sqlx::query(
            "INSERT INTO catalog_route_rules \
             (id, slug, position, name, icon, enabled, is_deleted, deleted_at, created_at, updated_at) \
             VALUES ($1, $2, NULL, $3, $4, FALSE, TRUE, $5, $5, $5)",
        )
        .bind(&arch.id)
        .bind(&arch.slug)
        .bind(&arch.name)
        .bind(&arch.icon)
        .bind(arch.deleted_at)
        .execute(&mut *tx)
        .await?;
    }

    for scr in &prepared_scripts {
        let fk_col = match scr.owner_type.as_str() {
            "provider" => "provider_id",
            "provider_model" => "provider_model_id",
            "project" => "project_id",
            "project_model" => "project_model_id",
            "route" => "route_rule_id",
            other => bail!("unexpected script owner_type '{other}'"),
        };
        sqlx::query(&format!(
            "INSERT INTO catalog_scripts \
             (id, owner_type, {fk_col}, slug, position, name, enabled, code, derived_tags, derived_meta, derived_hooks) \
             VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, $11)"
        ))
        .bind(&scr.id)
        .bind(&scr.owner_type)
        .bind(&scr.owner_id)
        .bind(&scr.slug)
        .bind(scr.position)
        .bind(&scr.name)
        .bind(scr.enabled)
        .bind(&scr.code)
        .bind(&scr.derived_tags)
        .bind(sqlx::types::Json(&scr.derived_meta))
        .bind(&scr.derived_hooks)
        .execute(&mut *tx)
        .await?;
    }

    // 7. Remap request_logs in-place, drop redundant *_name columns, and enforce FKs + ID indexes.
    sqlx::raw_sql(
        "CREATE TEMP TABLE _v3_id_map (kind TEXT NOT NULL, k1 TEXT NOT NULL, k2 TEXT NOT NULL DEFAULT '', new_id TEXT NOT NULL) ON COMMIT DROP;"
    )
    .execute(&mut *tx)
    .await?;

    for (old_id, new_id) in &prov_map {
        insert_map_row(&mut tx, "provider", old_id, "", new_id).await?;
    }
    for ((old_pid, old_mid), new_id) in &model_map {
        insert_map_row(&mut tx, "model", old_pid, old_mid, new_id).await?;
    }
    for (old_id, new_id) in &proj_map {
        insert_map_row(&mut tx, "project", old_id, "", new_id).await?;
    }
    for ((old_pid, old_cid), new_id) in &cm_map {
        insert_map_row(&mut tx, "call_model", old_pid, old_cid, new_id).await?;
    }
    for (old_id, new_id) in &route_map {
        insert_map_row(&mut tx, "route", old_id, "", new_id).await?;
    }

    sqlx::raw_sql(
        "CREATE INDEX _idx_v3_map ON _v3_id_map (kind, k1, k2); \
         UPDATE request_logs rl SET \
           project_id = (SELECT new_id FROM _v3_id_map WHERE kind = 'project' AND k1 = rl.project_id AND k2 = ''), \
           call_model_id = (SELECT new_id FROM _v3_id_map WHERE kind = 'call_model' AND k1 = rl.project_id AND k2 = rl.call_model_id), \
           provider_id = (SELECT new_id FROM _v3_id_map WHERE kind = 'provider' AND k1 = rl.provider_id AND k2 = ''), \
           model_id = (SELECT new_id FROM _v3_id_map WHERE kind = 'model' AND k1 = rl.provider_id AND k2 = rl.model_id), \
           route_rule_id = CASE WHEN btrim(rl.route_rule_id) = '' THEN NULL ELSE (SELECT new_id FROM _v3_id_map WHERE kind = 'route' AND k1 = rl.route_rule_id AND k2 = '') END;",
    )
    .execute(&mut *tx)
    .await?;

    // Note: in the JOIN above, `mrte` only joined against `rl` if `rl` was before `LEFT JOIN`; rewrite cleanly with sub-updates or explicit CTE.
    // Let's verify no unmapped rows remain, then drop redundant columns and add constraints & indexes.
    let unmapped: i64 = sqlx::query_scalar(
        "SELECT COUNT(*) FROM request_logs \
         WHERE project_id !~ '^prj_[0-9a-f]{8}$' \
            OR call_model_id !~ '^cml_[0-9a-f]{8}$' \
            OR provider_id !~ '^prv_[0-9a-f]{8}$' \
            OR model_id !~ '^mdl_[0-9a-f]{8}$' \
            OR (route_rule_id IS NOT NULL AND route_rule_id !~ '^rte_[0-9a-f]{8}$')",
    )
    .fetch_one(&mut *tx)
    .await?;
    ensure!(
        unmapped == 0,
        "found {unmapped} unmapped request_logs rows after short-hash remapping"
    );

    sqlx::raw_sql(
        "ALTER TABLE request_logs \
            DROP COLUMN IF EXISTS project_name, \
            DROP COLUMN IF EXISTS call_model_name, \
            DROP COLUMN IF EXISTS provider_name, \
            DROP COLUMN IF EXISTS model_name, \
            ALTER COLUMN project_id TYPE TEXT, \
            ALTER COLUMN call_model_id TYPE TEXT, \
            ALTER COLUMN provider_id TYPE TEXT, \
            ALTER COLUMN model_id TYPE TEXT, \
            ALTER COLUMN route_rule_id TYPE TEXT, \
            ALTER COLUMN route_rule_id DROP NOT NULL, \
            ADD CONSTRAINT fk_request_logs_project FOREIGN KEY (project_id) REFERENCES catalog_projects(id) ON DELETE RESTRICT, \
            ADD CONSTRAINT fk_request_logs_call_model FOREIGN KEY (call_model_id) REFERENCES catalog_project_models(id) ON DELETE RESTRICT, \
            ADD CONSTRAINT fk_request_logs_provider FOREIGN KEY (provider_id) REFERENCES catalog_providers(id) ON DELETE RESTRICT, \
            ADD CONSTRAINT fk_request_logs_model FOREIGN KEY (model_id) REFERENCES catalog_provider_models(id) ON DELETE RESTRICT, \
            ADD CONSTRAINT fk_request_logs_route FOREIGN KEY (route_rule_id) REFERENCES catalog_route_rules(id) ON DELETE RESTRICT; \
         DROP INDEX IF EXISTS idx_request_logs_created_at; \
         DROP INDEX IF EXISTS idx_request_logs_project_created; \
         DROP INDEX IF EXISTS idx_request_logs_provider_model_created; \
         DROP INDEX IF EXISTS idx_request_logs_route_created; \
         CREATE INDEX idx_request_logs_created_at ON request_logs (created_at DESC, id DESC); \
         CREATE INDEX idx_request_logs_project_created ON request_logs (project_id, created_at DESC, id DESC); \
         CREATE INDEX idx_request_logs_provider_created ON request_logs (provider_id, created_at DESC, id DESC); \
         CREATE INDEX idx_request_logs_model_created ON request_logs (model_id, created_at DESC, id DESC); \
         CREATE INDEX idx_request_logs_call_model_created ON request_logs (call_model_id, created_at DESC); \
         CREATE INDEX idx_request_logs_route_created ON request_logs (route_rule_id, created_at DESC) WHERE route_rule_id IS NOT NULL; \
         CREATE INDEX idx_request_logs_errors_created ON request_logs (created_at DESC, id DESC) WHERE status_code >= 400;",
    )
    .execute(&mut *tx)
    .await?;

    // 8. Rebuild daily_model_stats from migrated request_logs.
    sqlx::query(
        "INSERT INTO daily_model_stats ( \
            stat_date, project_id, provider_id, model_id, \
            request_count, success_count, input_tokens, output_tokens, \
            cache_read_tokens, cache_creation_tokens, reasoning_tokens, total_tokens, \
            sum_ttft_ms, sum_generation_duration_ms, updated_at \
         ) \
         SELECT \
            (created_at AT TIME ZONE 'UTC' + make_interval(secs => $1::int))::date AS stat_date, \
            project_id, provider_id, model_id, \
            COUNT(*)::BIGINT, \
            COUNT(*) FILTER (WHERE status_code >= 200 AND status_code < 300)::BIGINT, \
            COALESCE(SUM(input_tokens), 0)::BIGINT, \
            COALESCE(SUM(output_tokens), 0)::BIGINT, \
            COALESCE(SUM(cache_read_tokens), 0)::BIGINT, \
            COALESCE(SUM(cache_creation_tokens), 0)::BIGINT, \
            COALESCE(SUM(reasoning_tokens), 0)::BIGINT, \
            COALESCE(SUM(total_tokens), 0)::BIGINT, \
            COALESCE(SUM(ttft_ms), 0)::DOUBLE PRECISION, \
            COALESCE(SUM(generation_duration_ms), 0)::DOUBLE PRECISION, \
            NOW() \
         FROM request_logs \
         GROUP BY 1, 2, 3, 4",
    )
    .bind(tz_offset_secs)
    .execute(&mut *tx)
    .await?;

    // 9. Verify post-migration invariants before COMMIT/ROLLBACK.
    let post_row = sqlx::query(
        "SELECT COUNT(*)::BIGINT AS cnt, COALESCE(SUM(total_tokens), 0)::BIGINT AS toks FROM request_logs",
    )
    .fetch_one(&mut *tx)
    .await?;
    let post_log_count: i64 = post_row.try_get("cnt")?;
    let post_total_tokens: i64 = post_row.try_get("toks")?;
    ensure!(
        post_log_count == pre_log_count && post_total_tokens == pre_total_tokens,
        "request_logs invariant mismatch: pre=({pre_log_count}, {pre_total_tokens}), post=({post_log_count}, {post_total_tokens})"
    );

    let post_billing = fetch_billing_sums(&mut tx).await?;
    ensure!(
        post_billing == pre_billing,
        "billing invariant mismatch: pre={pre_billing:?}, post={post_billing:?}"
    );

    let dms_row = sqlx::query(
        "SELECT COUNT(*)::BIGINT AS rows_cnt, COALESCE(SUM(request_count), 0)::BIGINT AS reqs, COALESCE(SUM(total_tokens), 0)::BIGINT AS toks FROM daily_model_stats",
    )
    .fetch_one(&mut *tx)
    .await?;
    let dms_rows: i64 = dms_row.try_get("rows_cnt")?;
    let dms_reqs: i64 = dms_row.try_get("reqs")?;
    let dms_toks: i64 = dms_row.try_get("toks")?;
    ensure!(
        dms_reqs == pre_log_count && dms_toks == pre_total_tokens,
        "daily_model_stats invariant mismatch: reqs={dms_reqs} (expected {pre_log_count}), toks={dms_toks} (expected {pre_total_tokens})"
    );

    let report = MigrateV3Report {
        dry_run,
        providers: prepared_providers.len(),
        provider_models: prepared_models.len(),
        projects: prepared_projects.len(),
        call_models: prepared_call_models.len(),
        routes: prepared_routes.len(),
        scripts: prepared_scripts.len(),
        archived_orphans,
        request_logs: post_log_count,
        daily_model_stats: dms_rows,
    };

    if dry_run {
        tx.rollback().await?;
        info!(?report, "migrate-v3 dry-run completed and rolled back");
    } else {
        tx.commit().await?;
        info!(?report, "migrate-v3 committed successfully");
    }

    Ok(report)
}

/// Inserts one row into the temporary short-hash mapping table.
async fn insert_map_row(
    tx: &mut Transaction<'_, Postgres>,
    kind: &str,
    k1: &str,
    k2: &str,
    new_id: &str,
) -> Result<()> {
    sqlx::query("INSERT INTO _v3_id_map (kind, k1, k2, new_id) VALUES ($1, $2, $3, $4)")
        .bind(kind)
        .bind(k1)
        .bind(k2)
        .bind(new_id)
        .execute(&mut **tx)
        .await?;
    Ok(())
}

/// Queries per-currency billing sums for invariant checks.
async fn fetch_billing_sums(
    tx: &mut Transaction<'_, Postgres>,
) -> Result<BTreeMap<String, String>> {
    let rows = sqlx::query(
        "SELECT COALESCE(billing_currency, '') AS cur, COALESCE(SUM(billing_amount), 0)::text AS amt \
         FROM request_logs WHERE billing_amount IS NOT NULL GROUP BY 1 ORDER BY 1",
    )
    .fetch_all(&mut **tx)
    .await?;
    let mut map = BTreeMap::new();
    for row in rows {
        let cur: String = row.try_get("cur")?;
        let amt: String = row.try_get("amt")?;
        map.insert(cur, amt);
    }
    Ok(map)
}

/// Allocates a collision-free deterministic short-hash ID.
fn alloc_det(used: &mut HashSet<String>, kind: EntityKind, key: &str) -> String {
    let mut attempt = 0u32;
    loop {
        let candidate_key = if attempt == 0 {
            key.to_string()
        } else {
            format!("{key}#{attempt}")
        };
        let id = short_id::deterministic_for_migration(kind, &candidate_key);
        if used.insert(id.clone()) {
            return id;
        }
        attempt += 1;
    }
}

/// Adapts route scripts that referenced `project.id`, `callModel.id`, `c.provider.id`, `c.model.id`
/// for slug/pattern matching while keeping `providerId: c.provider.id, modelId: c.model.id` intact.
fn adapt_route_script_code(code: &str) -> String {
    code.replace("ctx.request.project.id", "ctx.request.project.slug")
        .replace("ctx.request.callModel.id", "ctx.request.callModel.slug")
        .replace("c.provider.id", "c.provider.slug")
        .replace("c.model.id", "c.model.slug")
}

/// Compiles v2 JSONB `ScriptItem[]` (which lacked `slug`) into v3 `catalog_scripts` rows.
#[allow(clippy::too_many_arguments)]
fn compile_v2_scripts(
    engine: &ScriptEngine,
    used_ids: &mut HashSet<String>,
    owner_type: &str,
    old_owner_key: &str,
    new_owner_id: &str,
    items: &[V2ScriptItem],
    scope: ScriptScope,
    is_route: bool,
) -> Result<(CompiledScriptChain, Vec<PreparedScript>)> {
    let mut converted = Vec::with_capacity(items.len());
    let mut prepared = Vec::with_capacity(items.len());

    for (idx, item) in items.iter().enumerate() {
        let new_id = alloc_det(
            used_ids,
            EntityKind::Script,
            &format!("{owner_type}:{old_owner_key}:{idx}:{}", item.id),
        );
        let code = if is_route {
            adapt_route_script_code(&item.code)
        } else {
            item.code.clone()
        };
        let v3_item = ScriptItem {
            id: new_id.clone(),
            slug: item.id.clone(),
            name: item.name.clone(),
            enabled: item.enabled,
            code: code.clone(),
        };
        let unit_compiled = engine
            .compile_chain(std::slice::from_ref(&v3_item), scope)
            .with_context(|| {
                format!(
                    "failed to compile {owner_type} '{old_owner_key}' script '{}' ({new_id})",
                    item.id
                )
            })?;
        prepared.push(PreparedScript {
            id: new_id,
            owner_type: owner_type.to_string(),
            owner_id: new_owner_id.to_string(),
            slug: item.id.clone(),
            position: i64::try_from(idx).unwrap_or(0),
            name: nonblank_or(&item.name, &item.id),
            enabled: item.enabled,
            code,
            derived_tags: unit_compiled.tags,
            derived_meta: unit_compiled.meta,
            derived_hooks: unit_compiled.hooks,
        });
        converted.push(v3_item);
    }

    let chain = engine.compile_chain(&converted, scope).with_context(|| {
        format!("failed to compile {owner_type} '{old_owner_key}' script chain")
    })?;

    Ok((chain, prepared))
}

/// Creates v3 catalog, script, and `daily_model_stats` tables inside the migration transaction.
#[allow(clippy::too_many_lines)]
async fn create_v3_catalog_and_stats_tables(tx: &mut Transaction<'_, Postgres>) -> Result<()> {
    sqlx::raw_sql(
        r"
        CREATE TABLE catalog_state (
            singleton BOOLEAN PRIMARY KEY DEFAULT TRUE CHECK (singleton),
            schema_version INTEGER NOT NULL DEFAULT 3 CHECK (schema_version = 3),
            revision BIGINT NOT NULL DEFAULT 0 CHECK (revision >= 0),
            key_tag BYTEA CHECK (octet_length(key_tag) = 32),
            billing_fx_rates JSONB,
            updated_at TIMESTAMPTZ
        );

        CREATE TABLE catalog_providers (
            id TEXT PRIMARY KEY CHECK (id ~ '^prv_[0-9a-f]{8}$'),
            slug TEXT NOT NULL CHECK (btrim(slug) <> ''),
            position BIGINT NULL CHECK (position >= 0),
            name TEXT NOT NULL CHECK (btrim(name) <> ''),
            icon TEXT NOT NULL,
            enabled BOOLEAN NOT NULL DEFAULT TRUE,
            encrypted_key BYTEA,
            derived_tags TEXT[] NOT NULL DEFAULT '{}'::text[],
            derived_meta JSONB NOT NULL DEFAULT '{}'::jsonb CHECK (jsonb_typeof(derived_meta) = 'object'),
            derived_hooks TEXT[] NOT NULL DEFAULT '{}'::text[],
            is_deleted BOOLEAN NOT NULL DEFAULT FALSE,
            deleted_at TIMESTAMPTZ NULL,
            created_at TIMESTAMPTZ NOT NULL DEFAULT NOW(),
            updated_at TIMESTAMPTZ NOT NULL DEFAULT NOW(),
            CHECK (is_deleted = (deleted_at IS NOT NULL)),
            CHECK (is_deleted = (position IS NULL))
        );
        CREATE UNIQUE INDEX uq_catalog_providers_slug_active ON catalog_providers (slug) WHERE NOT is_deleted;
        CREATE UNIQUE INDEX uq_catalog_providers_pos_active ON catalog_providers (position) WHERE NOT is_deleted;

        CREATE TABLE catalog_provider_models (
            id TEXT PRIMARY KEY CHECK (id ~ '^mdl_[0-9a-f]{8}$'),
            provider_id TEXT NOT NULL REFERENCES catalog_providers(id) ON DELETE RESTRICT,
            slug TEXT NOT NULL CHECK (btrim(slug) <> ''),
            position BIGINT NULL CHECK (position >= 0),
            name TEXT NOT NULL CHECK (btrim(name) <> ''),
            icon TEXT NOT NULL,
            enabled BOOLEAN NOT NULL DEFAULT TRUE,
            derived_tags TEXT[] NOT NULL DEFAULT '{}'::text[],
            derived_meta JSONB NOT NULL DEFAULT '{}'::jsonb CHECK (jsonb_typeof(derived_meta) = 'object'),
            derived_hooks TEXT[] NOT NULL DEFAULT '{}'::text[],
            is_deleted BOOLEAN NOT NULL DEFAULT FALSE,
            deleted_at TIMESTAMPTZ NULL,
            created_at TIMESTAMPTZ NOT NULL DEFAULT NOW(),
            updated_at TIMESTAMPTZ NOT NULL DEFAULT NOW(),
            CHECK (is_deleted = (deleted_at IS NOT NULL)),
            CHECK (is_deleted = (position IS NULL))
        );
        CREATE INDEX idx_catalog_provider_models_provider_active ON catalog_provider_models (provider_id, is_deleted);
        CREATE INDEX idx_catalog_provider_models_slug_active ON catalog_provider_models (provider_id, slug) WHERE NOT is_deleted;
        CREATE UNIQUE INDEX uq_catalog_provider_models_pos_active ON catalog_provider_models (provider_id, position) WHERE NOT is_deleted;

        CREATE TABLE catalog_projects (
            id TEXT PRIMARY KEY CHECK (id ~ '^prj_[0-9a-f]{8}$'),
            slug TEXT NOT NULL CHECK (slug ~ '^[A-Za-z0-9_-]+$'),
            position BIGINT NULL CHECK (position >= 0),
            name TEXT NOT NULL CHECK (btrim(name) <> ''),
            icon TEXT NOT NULL,
            enabled BOOLEAN NOT NULL DEFAULT TRUE,
            api_key TEXT NULL,
            derived_tags TEXT[] NOT NULL DEFAULT '{}'::text[],
            derived_meta JSONB NOT NULL DEFAULT '{}'::jsonb CHECK (jsonb_typeof(derived_meta) = 'object'),
            derived_hooks TEXT[] NOT NULL DEFAULT '{}'::text[],
            is_deleted BOOLEAN NOT NULL DEFAULT FALSE,
            deleted_at TIMESTAMPTZ NULL,
            created_at TIMESTAMPTZ NOT NULL DEFAULT NOW(),
            updated_at TIMESTAMPTZ NOT NULL DEFAULT NOW(),
            CHECK (is_deleted = (deleted_at IS NOT NULL)),
            CHECK (is_deleted = (position IS NULL)),
            CHECK (is_deleted OR (api_key IS NOT NULL AND btrim(api_key) <> ''))
        );
        CREATE UNIQUE INDEX uq_catalog_projects_slug_active ON catalog_projects (slug) WHERE NOT is_deleted;
        CREATE UNIQUE INDEX uq_catalog_projects_pos_active ON catalog_projects (position) WHERE NOT is_deleted;

        CREATE TABLE catalog_project_models (
            id TEXT PRIMARY KEY CHECK (id ~ '^cml_[0-9a-f]{8}$'),
            project_id TEXT NOT NULL REFERENCES catalog_projects(id) ON DELETE RESTRICT,
            slug TEXT NOT NULL CHECK (btrim(slug) NOT IN ('', '*')),
            position BIGINT NULL CHECK (position >= 0),
            name TEXT NOT NULL CHECK (btrim(name) <> ''),
            icon TEXT NOT NULL,
            enabled BOOLEAN NOT NULL DEFAULT TRUE,
            derived_tags TEXT[] NOT NULL DEFAULT '{}'::text[],
            derived_meta JSONB NOT NULL DEFAULT '{}'::jsonb CHECK (jsonb_typeof(derived_meta) = 'object'),
            derived_hooks TEXT[] NOT NULL DEFAULT '{}'::text[],
            is_deleted BOOLEAN NOT NULL DEFAULT FALSE,
            deleted_at TIMESTAMPTZ NULL,
            created_at TIMESTAMPTZ NOT NULL DEFAULT NOW(),
            updated_at TIMESTAMPTZ NOT NULL DEFAULT NOW(),
            CHECK (is_deleted = (deleted_at IS NOT NULL)),
            CHECK (is_deleted = (position IS NULL))
        );
        CREATE UNIQUE INDEX uq_catalog_project_models_slug_active ON catalog_project_models (project_id, slug) WHERE NOT is_deleted;
        CREATE UNIQUE INDEX uq_catalog_project_models_pos_active ON catalog_project_models (project_id, position) WHERE NOT is_deleted;

        CREATE TABLE catalog_route_rules (
            id TEXT PRIMARY KEY CHECK (id ~ '^rte_[0-9a-f]{8}$'),
            slug TEXT NOT NULL CHECK (btrim(slug) <> ''),
            position BIGINT NULL CHECK (position >= 0),
            name TEXT NOT NULL CHECK (btrim(name) <> ''),
            icon TEXT NOT NULL,
            enabled BOOLEAN NOT NULL DEFAULT TRUE,
            derived_tags TEXT[] NOT NULL DEFAULT '{}'::text[],
            derived_meta JSONB NOT NULL DEFAULT '{}'::jsonb CHECK (jsonb_typeof(derived_meta) = 'object'),
            derived_hooks TEXT[] NOT NULL DEFAULT '{}'::text[],
            is_deleted BOOLEAN NOT NULL DEFAULT FALSE,
            deleted_at TIMESTAMPTZ NULL,
            created_at TIMESTAMPTZ NOT NULL DEFAULT NOW(),
            updated_at TIMESTAMPTZ NOT NULL DEFAULT NOW(),
            CHECK (is_deleted = (deleted_at IS NOT NULL)),
            CHECK (is_deleted = (position IS NULL))
        );
        CREATE UNIQUE INDEX uq_catalog_route_rules_slug_active ON catalog_route_rules (slug) WHERE NOT is_deleted;
        CREATE UNIQUE INDEX uq_catalog_route_rules_pos_active ON catalog_route_rules (position) WHERE NOT is_deleted;

        CREATE TABLE catalog_scripts (
            id TEXT PRIMARY KEY CHECK (id ~ '^scr_[0-9a-f]{8}$'),
            owner_type TEXT NOT NULL CHECK (owner_type IN ('provider', 'provider_model', 'project', 'project_model', 'route')),
            provider_id TEXT NULL REFERENCES catalog_providers(id) ON DELETE RESTRICT,
            provider_model_id TEXT NULL REFERENCES catalog_provider_models(id) ON DELETE RESTRICT,
            project_id TEXT NULL REFERENCES catalog_projects(id) ON DELETE RESTRICT,
            project_model_id TEXT NULL REFERENCES catalog_project_models(id) ON DELETE RESTRICT,
            route_rule_id TEXT NULL REFERENCES catalog_route_rules(id) ON DELETE RESTRICT,
            slug TEXT NOT NULL CHECK (btrim(slug) <> ''),
            position BIGINT NULL CHECK (position >= 0),
            name TEXT NOT NULL CHECK (btrim(name) <> ''),
            enabled BOOLEAN NOT NULL DEFAULT TRUE,
            code TEXT NOT NULL DEFAULT '',
            derived_tags TEXT[] NOT NULL DEFAULT '{}'::text[],
            derived_meta JSONB NOT NULL DEFAULT '{}'::jsonb CHECK (jsonb_typeof(derived_meta) = 'object'),
            derived_hooks TEXT[] NOT NULL DEFAULT '{}'::text[],
            is_deleted BOOLEAN NOT NULL DEFAULT FALSE,
            deleted_at TIMESTAMPTZ NULL,
            created_at TIMESTAMPTZ NOT NULL DEFAULT NOW(),
            updated_at TIMESTAMPTZ NOT NULL DEFAULT NOW(),
            CHECK (num_nonnulls(provider_id, provider_model_id, project_id, project_model_id, route_rule_id) = 1),
            CHECK (
                (owner_type = 'provider' AND provider_id IS NOT NULL) OR
                (owner_type = 'provider_model' AND provider_model_id IS NOT NULL) OR
                (owner_type = 'project' AND project_id IS NOT NULL) OR
                (owner_type = 'project_model' AND project_model_id IS NOT NULL) OR
                (owner_type = 'route' AND route_rule_id IS NOT NULL)
            ),
            CHECK (is_deleted = (deleted_at IS NOT NULL)),
            CHECK (is_deleted = (position IS NULL))
        );
        CREATE UNIQUE INDEX uq_catalog_scripts_prv_pos ON catalog_scripts (provider_id, position) WHERE provider_id IS NOT NULL AND NOT is_deleted;
        CREATE UNIQUE INDEX uq_catalog_scripts_mdl_pos ON catalog_scripts (provider_model_id, position) WHERE provider_model_id IS NOT NULL AND NOT is_deleted;
        CREATE UNIQUE INDEX uq_catalog_scripts_prj_pos ON catalog_scripts (project_id, position) WHERE project_id IS NOT NULL AND NOT is_deleted;
        CREATE UNIQUE INDEX uq_catalog_scripts_cml_pos ON catalog_scripts (project_model_id, position) WHERE project_model_id IS NOT NULL AND NOT is_deleted;
        CREATE UNIQUE INDEX uq_catalog_scripts_rte_pos ON catalog_scripts (route_rule_id, position) WHERE route_rule_id IS NOT NULL AND NOT is_deleted;
        CREATE UNIQUE INDEX uq_catalog_scripts_prv_slug ON catalog_scripts (provider_id, slug) WHERE provider_id IS NOT NULL AND NOT is_deleted;
        CREATE UNIQUE INDEX uq_catalog_scripts_mdl_slug ON catalog_scripts (provider_model_id, slug) WHERE provider_model_id IS NOT NULL AND NOT is_deleted;
        CREATE UNIQUE INDEX uq_catalog_scripts_prj_slug ON catalog_scripts (project_id, slug) WHERE project_id IS NOT NULL AND NOT is_deleted;
        CREATE UNIQUE INDEX uq_catalog_scripts_cml_slug ON catalog_scripts (project_model_id, slug) WHERE project_model_id IS NOT NULL AND NOT is_deleted;
        CREATE UNIQUE INDEX uq_catalog_scripts_rte_slug ON catalog_scripts (route_rule_id, slug) WHERE route_rule_id IS NOT NULL AND NOT is_deleted;
        CREATE INDEX idx_catalog_scripts_list ON catalog_scripts (is_deleted, owner_type, updated_at DESC);

        CREATE TABLE daily_model_stats (
            stat_date DATE NOT NULL,
            project_id TEXT NOT NULL REFERENCES catalog_projects(id) ON DELETE RESTRICT,
            provider_id TEXT NOT NULL REFERENCES catalog_providers(id) ON DELETE RESTRICT,
            model_id TEXT NOT NULL REFERENCES catalog_provider_models(id) ON DELETE RESTRICT,
            request_count BIGINT NOT NULL DEFAULT 0,
            success_count BIGINT NOT NULL DEFAULT 0,
            input_tokens BIGINT NOT NULL DEFAULT 0,
            output_tokens BIGINT NOT NULL DEFAULT 0,
            cache_read_tokens BIGINT NOT NULL DEFAULT 0,
            cache_creation_tokens BIGINT NOT NULL DEFAULT 0,
            reasoning_tokens BIGINT NOT NULL DEFAULT 0,
            total_tokens BIGINT NOT NULL DEFAULT 0,
            sum_ttft_ms DOUBLE PRECISION NOT NULL DEFAULT 0,
            sum_generation_duration_ms DOUBLE PRECISION NOT NULL DEFAULT 0,
            updated_at TIMESTAMPTZ NOT NULL DEFAULT NOW(),
            PRIMARY KEY (stat_date, project_id, provider_id, model_id)
        );
        CREATE INDEX idx_daily_model_stats_date ON daily_model_stats (stat_date DESC);
        CREATE INDEX idx_daily_model_stats_project_date ON daily_model_stats (project_id, stat_date DESC);
        CREATE INDEX idx_daily_model_stats_provider_date ON daily_model_stats (provider_id, stat_date DESC);
        CREATE INDEX idx_daily_model_stats_model_date ON daily_model_stats (model_id, stat_date DESC);
        ",
    )
    .execute(&mut **tx)
    .await?;
    Ok(())
}

/// Returns `primary` if non-blank, otherwise `fallback`.
fn nonblank_or(primary: &str, fallback: &str) -> String {
    let t = primary.trim();
    if t.is_empty() {
        fallback.trim().to_string()
    } else {
        t.to_string()
    }
}

/// Sanitizes an archived project slug to satisfy `^[A-Za-z0-9_-]+$`.
fn sanitize_project_slug(raw: &str) -> String {
    let cleaned: String = raw
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '-' || c == '_' {
                c
            } else {
                '_'
            }
        })
        .collect();
    if cleaned.is_empty() {
        "archived_project".to_string()
    } else {
        cleaned
    }
}

/// Internal structs for reading v2 tables and preparing v3 rows.
#[allow(clippy::missing_docs_in_private_items)]
mod types {
    use chrono::{DateTime, Utc};
    use serde::Deserialize;
    use serde_json::{Map, Value};
    use sqlx::FromRow;
    use sqlx::types::Json;

    #[derive(Debug, Clone, Deserialize)]
    #[serde(rename_all = "camelCase")]
    pub(super) struct V2ScriptItem {
        pub(super) id: String,
        #[serde(default)]
        pub(super) name: String,
        #[serde(default = "default_true")]
        pub(super) enabled: bool,
        #[serde(default)]
        pub(super) code: String,
    }

    const fn default_true() -> bool {
        true
    }

    #[derive(FromRow)]
    pub(super) struct V2ProviderRow {
        pub(super) id: String,
        pub(super) position: i64,
        pub(super) name: String,
        pub(super) icon: String,
        pub(super) enabled: bool,
        pub(super) encrypted_key: Option<Vec<u8>>,
        pub(super) scripts: Json<Vec<V2ScriptItem>>,
        pub(super) updated_at: DateTime<Utc>,
    }

    #[derive(FromRow)]
    pub(super) struct V2ModelRow {
        pub(super) provider_id: String,
        pub(super) id: String,
        pub(super) position: i64,
        pub(super) name: String,
        pub(super) icon: String,
        pub(super) enabled: bool,
        pub(super) scripts: Json<Vec<V2ScriptItem>>,
        pub(super) updated_at: DateTime<Utc>,
    }

    #[derive(FromRow)]
    pub(super) struct V2ProjectRow {
        pub(super) id: String,
        pub(super) position: i64,
        pub(super) name: String,
        pub(super) icon: String,
        pub(super) enabled: bool,
        pub(super) api_key: String,
        pub(super) scripts: Json<Vec<V2ScriptItem>>,
        pub(super) updated_at: DateTime<Utc>,
    }

    #[derive(FromRow)]
    pub(super) struct V2ProjectModelRow {
        pub(super) project_id: String,
        pub(super) id: String,
        pub(super) position: i64,
        pub(super) name: String,
        pub(super) icon: String,
        pub(super) enabled: bool,
        pub(super) scripts: Json<Vec<V2ScriptItem>>,
        pub(super) updated_at: DateTime<Utc>,
    }

    #[derive(FromRow)]
    pub(super) struct V2RouteRow {
        pub(super) id: String,
        pub(super) position: i64,
        pub(super) name: String,
        pub(super) icon: String,
        pub(super) enabled: bool,
        pub(super) scripts: Json<Vec<V2ScriptItem>>,
        pub(super) updated_at: DateTime<Utc>,
    }

    pub(super) struct ArchivedEntity {
        pub(super) id: String,
        pub(super) slug: String,
        pub(super) name: String,
        pub(super) icon: String,
        pub(super) deleted_at: DateTime<Utc>,
    }

    pub(super) struct ArchivedChildEntity {
        pub(super) id: String,
        pub(super) parent_id: String,
        pub(super) slug: String,
        pub(super) name: String,
        pub(super) icon: String,
        pub(super) deleted_at: DateTime<Utc>,
    }

    pub(super) struct PreparedScript {
        pub(super) id: String,
        pub(super) owner_type: String,
        pub(super) owner_id: String,
        pub(super) slug: String,
        pub(super) position: i64,
        pub(super) name: String,
        pub(super) enabled: bool,
        pub(super) code: String,
        pub(super) derived_tags: Vec<String>,
        pub(super) derived_meta: Map<String, Value>,
        pub(super) derived_hooks: Vec<String>,
    }
}

use types::{
    ArchivedChildEntity, ArchivedEntity, PreparedScript, V2ModelRow, V2ProjectModelRow,
    V2ProjectRow, V2ProviderRow, V2RouteRow, V2ScriptItem,
};

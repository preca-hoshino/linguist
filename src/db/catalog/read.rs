//! PostgreSQL catalog read projections for the read-write administration console.

use serde_json::Value;
use sqlx::{PgPool, Postgres, Transaction};

use super::begin_read;

/// Configuration resources exposed by the console.
#[derive(Debug, Clone, Copy)]
pub enum Resource {
    /// Upstream providers.
    Providers,
    /// Models under providers.
    ProviderModels,
    /// Client projects.
    Projects,
    /// Models exposed to a project's clients.
    ProjectModels,
    /// Ordered routing rules.
    Routes,
}

/// Validated filters shared by list and detail queries.
#[derive(Debug, Default)]
pub(crate) struct Filters<'a> {
    /// Exact short-hash entity ID for detail queries.
    pub(crate) id: Option<&'a str>,
    /// ID, slug, or display-name substring.
    pub(crate) search: Option<&'a str>,
    /// Provider short-hash filter on the upstream model list.
    pub(crate) provider: Option<&'a str>,
    /// Owning project short-hash filter.
    pub(crate) project: Option<&'a str>,
    /// Optional enabled status filter (`true` = enabled, `false` = disabled).
    pub(crate) enabled: Option<bool>,
    /// Maximum number of rows, including the next-page probe.
    pub(crate) limit: i64,
    /// Number of preceding list rows.
    pub(crate) offset: i64,
}

/// Reads one revision, matching rows, and total matching count as a consistent snapshot.
///
/// # Errors
/// Returns an error if the transaction or any query fails.
pub(crate) async fn fetch(
    pool: &PgPool,
    resource: Resource,
    filters: &Filters<'_>,
) -> Result<(i64, Vec<Value>, i64), sqlx::Error> {
    let mut tx = begin_read(pool).await?;
    let revision = sqlx::query_scalar("SELECT revision FROM catalog_state WHERE singleton")
        .fetch_one(&mut *tx)
        .await?;

    let (items, total) = match resource {
        Resource::Providers | Resource::Projects => {
            fetch_parents(&mut tx, resource, filters).await?
        }
        Resource::ProviderModels | Resource::ProjectModels => {
            fetch_models(&mut tx, resource, filters).await?
        }
        Resource::Routes => fetch_routes(&mut tx, filters).await?,
    };
    tx.commit().await?;
    Ok((revision, items, total))
}

/// Returns list summaries or one parent entity's full editable shape.
/// Note: `projects` detail includes plaintext `apiKey`; `providers` returns only `hasApiKey`.
async fn fetch_parents(
    tx: &mut Transaction<'_, Postgres>,
    resource: Resource,
    f: &Filters<'_>,
) -> Result<(Vec<Value>, i64), sqlx::Error> {
    let (parents, models, parent_id, script_fk, detail_extras) = if matches!(
        resource,
        Resource::Providers
    ) {
        (
            "catalog_providers",
            "catalog_provider_models",
            "provider_id",
            "provider_id",
            "'healthCheckEnabled', p.health_enabled, 'healthCheckModelId', p.health_model_id, 'hasApiKey', p.encrypted_key IS NOT NULL, 'models', children.refs",
        )
    } else {
        (
            "catalog_projects",
            "catalog_project_models",
            "project_id",
            "project_id",
            "'apiKey', COALESCE(p.api_key, ''), 'previousApiKeyExpiresAt', p.previous_api_key_expires_at, 'callModels', children.refs",
        )
    };

    let count_sql = format!(
        "SELECT count(*) FROM {parents}
         WHERE NOT is_deleted
           AND ($1::text IS NULL OR id = $1)
           AND ($2::text IS NULL OR strpos(lower(id), lower($2)) > 0 OR strpos(lower(slug), lower($2)) > 0 OR strpos(lower(name), lower($2)) > 0)
           AND ($3::boolean IS NULL OR enabled = $3)"
    );
    let total: i64 = sqlx::query_scalar(&count_sql)
        .bind(f.id)
        .bind(f.search)
        .bind(f.enabled)
        .fetch_one(&mut **tx)
        .await?;

    let sql = format!(
        "SELECT jsonb_build_object(
            'id', p.id,
            'slug', p.slug,
            'name', p.name,
            'icon', p.icon,
            'enabled', p.enabled,
            'position', p.position,
            'modelCount', children.count,
            'scriptCount', scr.count,
            'scriptsSummary', scr.summary,
            'derivedTags', to_jsonb(p.derived_tags),
            'derivedMeta', p.derived_meta,
            'derivedHooks', to_jsonb(p.derived_hooks)
        ) || CASE WHEN $1::text IS NULL THEN '{{}}'::jsonb
                  ELSE jsonb_build_object({detail_extras}, 'scripts', scr.full_list) END
         FROM (
            SELECT * FROM {parents}
            WHERE NOT is_deleted
              AND ($1::text IS NULL OR id = $1)
              AND ($2::text IS NULL OR strpos(lower(id), lower($2)) > 0 OR strpos(lower(slug), lower($2)) > 0 OR strpos(lower(name), lower($2)) > 0)
              AND ($3::boolean IS NULL OR enabled = $3)
            ORDER BY position ASC NULLS LAST, id ASC
            LIMIT $4 OFFSET $5
         ) p
         CROSS JOIN LATERAL (
            SELECT count(*) AS count,
                   coalesce(jsonb_agg(jsonb_build_object('id', m.id, 'slug', m.slug, 'name', m.name, 'icon', m.icon, 'enabled', m.enabled) ORDER BY m.position)
                       FILTER (WHERE $1::text IS NOT NULL), '[]'::jsonb) AS refs
            FROM {models} m WHERE m.{parent_id} = p.id AND NOT m.is_deleted
         ) children
         CROSS JOIN LATERAL (
            SELECT count(*) AS count,
                   coalesce(jsonb_agg(jsonb_build_object('id', s.id, 'slug', s.slug, 'name', s.name, 'enabled', s.enabled, 'hasInspector', s.has_inspector) ORDER BY s.position ASC NULLS LAST, s.id ASC), '[]'::jsonb) AS summary,
                   coalesce(jsonb_agg(jsonb_build_object('id', s.id, 'slug', s.slug, 'name', s.name, 'enabled', s.enabled, 'code', s.code, 'config', s.config, 'configVersion', s.config_version, 'hasInspector', s.has_inspector) ORDER BY s.position ASC NULLS LAST, s.id ASC)
                       FILTER (WHERE $1::text IS NOT NULL), '[]'::jsonb) AS full_list
            FROM catalog_scripts s
            WHERE s.{script_fk} = p.id
              AND NOT s.is_deleted
         ) scr
         ORDER BY p.position ASC NULLS LAST, p.id ASC"
    );

    let items = sqlx::query_scalar(&sql)
        .bind(f.id)
        .bind(f.search)
        .bind(f.enabled)
        .bind(f.limit)
        .bind(f.offset)
        .fetch_all(&mut **tx)
        .await?;

    Ok((items, total))
}

/// Reads models scoped by their parent (`provider_id` or `project_id`).
async fn fetch_models(
    tx: &mut Transaction<'_, Postgres>,
    resource: Resource,
    f: &Filters<'_>,
) -> Result<(Vec<Value>, i64), sqlx::Error> {
    let (parents, models, parent_id, script_fk, parent_filter, parent_cols) = if matches!(
        resource,
        Resource::ProviderModels
    ) {
        (
            "catalog_providers",
            "catalog_provider_models",
            "provider_id",
            "provider_model_id",
            f.provider,
            "'providerId', p.id, 'providerSlug', p.slug, 'providerName', p.name, 'providerIcon', p.icon",
        )
    } else {
        (
            "catalog_projects",
            "catalog_project_models",
            "project_id",
            "project_model_id",
            f.project,
            "'projectId', p.id, 'projectSlug', p.slug, 'projectName', p.name, 'projectIcon', p.icon",
        )
    };

    let count_sql = format!(
        "SELECT count(*)
         FROM {models} m
         JOIN {parents} p ON p.id = m.{parent_id} AND NOT p.is_deleted
         WHERE NOT m.is_deleted
           AND ($1::text IS NULL OR m.id = $1)
           AND ($2::text IS NULL OR p.id = $2)
           AND ($3::text IS NULL OR strpos(lower(m.id), lower($3)) > 0 OR strpos(lower(m.slug), lower($3)) > 0 OR strpos(lower(m.name), lower($3)) > 0)
           AND ($4::boolean IS NULL OR m.enabled = $4)"
    );
    let total: i64 = sqlx::query_scalar(&count_sql)
        .bind(f.id)
        .bind(parent_filter)
        .bind(f.search)
        .bind(f.enabled)
        .fetch_one(&mut **tx)
        .await?;

    let sql = format!(
        "SELECT jsonb_build_object(
            'id', m.id,
            'slug', m.slug,
            'name', m.name,
            'icon', m.icon,
            'enabled', m.enabled,
            'position', m.position,
            {parent_cols},
            'scriptCount', scr.count,
            'scriptsSummary', scr.summary,
            'derivedTags', to_jsonb(m.derived_tags),
            'derivedMeta', m.derived_meta,
            'derivedHooks', to_jsonb(m.derived_hooks)
        ) || CASE WHEN $1::text IS NULL THEN '{{}}'::jsonb
                  ELSE jsonb_build_object('scripts', scr.full_list) END
         FROM {models} m
         JOIN {parents} p ON p.id = m.{parent_id} AND NOT p.is_deleted
         CROSS JOIN LATERAL (
            SELECT count(*) AS count,
                   coalesce(jsonb_agg(jsonb_build_object('id', s.id, 'slug', s.slug, 'name', s.name, 'enabled', s.enabled, 'hasInspector', s.has_inspector) ORDER BY s.position ASC NULLS LAST, s.id ASC), '[]'::jsonb) AS summary,
                   coalesce(jsonb_agg(jsonb_build_object('id', s.id, 'slug', s.slug, 'name', s.name, 'enabled', s.enabled, 'code', s.code, 'config', s.config, 'configVersion', s.config_version, 'hasInspector', s.has_inspector) ORDER BY s.position ASC NULLS LAST, s.id ASC)
                       FILTER (WHERE $1::text IS NOT NULL), '[]'::jsonb) AS full_list
            FROM catalog_scripts s
            WHERE s.{script_fk} = m.id
              AND NOT s.is_deleted
         ) scr
         WHERE NOT m.is_deleted
           AND ($1::text IS NULL OR m.id = $1)
           AND ($2::text IS NULL OR p.id = $2)
           AND ($3::text IS NULL OR strpos(lower(m.id), lower($3)) > 0 OR strpos(lower(m.slug), lower($3)) > 0 OR strpos(lower(m.name), lower($3)) > 0)
           AND ($4::boolean IS NULL OR m.enabled = $4)
         ORDER BY p.position ASC NULLS LAST, m.position ASC NULLS LAST, m.id ASC
         LIMIT $5 OFFSET $6"
    );

    let items = sqlx::query_scalar(&sql)
        .bind(f.id)
        .bind(parent_filter)
        .bind(f.search)
        .bind(f.enabled)
        .bind(f.limit)
        .bind(f.offset)
        .fetch_all(&mut **tx)
        .await?;

    Ok((items, total))
}

/// Reads ordered routing rules.
async fn fetch_routes(
    tx: &mut Transaction<'_, Postgres>,
    f: &Filters<'_>,
) -> Result<(Vec<Value>, i64), sqlx::Error> {
    let total: i64 = sqlx::query_scalar(
        r"
        SELECT count(*)
        FROM catalog_route_rules r
        WHERE NOT r.is_deleted
          AND ($1::text IS NULL OR r.id = $1)
          AND ($2::text IS NULL OR strpos(lower(r.id), lower($2)) > 0 OR strpos(lower(r.slug), lower($2)) > 0 OR strpos(lower(r.name), lower($2)) > 0)
          AND ($3::boolean IS NULL OR r.enabled = $3)
        ",
    )
    .bind(f.id)
    .bind(f.search)
    .bind(f.enabled)
    .fetch_one(&mut **tx)
    .await?;

    let items = sqlx::query_scalar(
        r"
        SELECT jsonb_build_object(
            'id', r.id,
            'slug', r.slug,
            'name', r.name,
            'icon', r.icon,
            'enabled', r.enabled,
            'position', r.position,
            'scriptCount', scr.count,
            'scriptsSummary', scr.summary,
            'derivedTags', to_jsonb(r.derived_tags),
            'derivedMeta', r.derived_meta,
            'derivedHooks', to_jsonb(r.derived_hooks)
        ) || CASE WHEN $1::text IS NULL THEN '{}'::jsonb
                  ELSE jsonb_build_object('scripts', scr.full_list) END
        FROM catalog_route_rules r
        CROSS JOIN LATERAL (
            SELECT count(*) AS count,
                   coalesce(jsonb_agg(jsonb_build_object('id', s.id, 'slug', s.slug, 'name', s.name, 'enabled', s.enabled, 'hasInspector', s.has_inspector) ORDER BY s.position ASC NULLS LAST, s.id ASC), '[]'::jsonb) AS summary,
                   coalesce(jsonb_agg(jsonb_build_object('id', s.id, 'slug', s.slug, 'name', s.name, 'enabled', s.enabled, 'code', s.code, 'config', s.config, 'configVersion', s.config_version, 'hasInspector', s.has_inspector) ORDER BY s.position ASC NULLS LAST, s.id ASC)
                       FILTER (WHERE $1::text IS NOT NULL), '[]'::jsonb) AS full_list
            FROM catalog_scripts s
            WHERE s.route_rule_id = r.id
              AND NOT s.is_deleted
        ) scr
        WHERE NOT r.is_deleted
          AND ($1::text IS NULL OR r.id = $1)
          AND ($2::text IS NULL OR strpos(lower(r.id), lower($2)) > 0 OR strpos(lower(r.slug), lower($2)) > 0 OR strpos(lower(r.name), lower($2)) > 0)
          AND ($3::boolean IS NULL OR r.enabled = $3)
        ORDER BY r.position ASC NULLS LAST, r.id ASC
        LIMIT $4 OFFSET $5
        ",
    )
    .bind(f.id)
    .bind(f.search)
    .bind(f.enabled)
    .bind(f.limit)
    .bind(f.offset)
    .fetch_all(&mut **tx)
    .await?;

    Ok((items, total))
}

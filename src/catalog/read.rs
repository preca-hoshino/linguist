//! PostgreSQL catalog read projections for the read-write administration console.

use serde_json::Value;
use sqlx::{PgPool, Postgres, Transaction};

use super::postgres::begin_read;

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
    /// Normalized scripts across all 5 entity types.
    Scripts,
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
    /// Owner type filter for `Resource::Scripts`.
    pub(crate) owner_type: Option<&'a str>,
    /// Owner ID filter for `Resource::Scripts`.
    pub(crate) owner_id: Option<&'a str>,
    /// Exported hook filter for `Resource::Scripts`.
    pub(crate) hook: Option<&'a str>,
    /// Whether to include soft-deleted rows in list queries (detail always returns soft-deleted rows too).
    pub(crate) include_deleted: bool,
    /// Maximum number of rows, including the next-page probe.
    pub(crate) limit: i64,
    /// Number of preceding list rows.
    pub(crate) offset: i64,
}

/// Reads one revision and its requested rows as a consistent snapshot.
pub(crate) async fn fetch(
    pool: &PgPool,
    resource: Resource,
    filters: &Filters<'_>,
) -> Result<(i64, Vec<Value>), sqlx::Error> {
    let mut tx = begin_read(pool).await?;
    let revision = sqlx::query_scalar("SELECT revision FROM catalog_state WHERE singleton")
        .fetch_one(&mut *tx)
        .await?;

    let items = match resource {
        Resource::Providers | Resource::Projects => {
            fetch_parents(&mut tx, resource, filters).await?
        }
        Resource::ProviderModels | Resource::ProjectModels => {
            fetch_models(&mut tx, resource, filters).await?
        }
        Resource::Routes => fetch_routes(&mut tx, filters).await?,
        Resource::Scripts => fetch_scripts(&mut tx, filters).await?,
    };
    tx.commit().await?;
    Ok((revision, items))
}

/// Returns list summaries or one parent entity's full editable shape.
/// Note: `projects` detail includes plaintext `apiKey`; `providers` returns only `hasApiKey`.
async fn fetch_parents(
    tx: &mut Transaction<'_, Postgres>,
    resource: Resource,
    f: &Filters<'_>,
) -> Result<Vec<Value>, sqlx::Error> {
    let (parents, models, parent_id, script_fk, detail_extras) =
        if matches!(resource, Resource::Providers) {
            (
                "catalog_providers",
                "catalog_provider_models",
                "provider_id",
                "provider_id",
                "'hasApiKey', p.encrypted_key IS NOT NULL, 'models', children.refs",
            )
        } else {
            (
                "catalog_projects",
                "catalog_project_models",
                "project_id",
                "project_id",
                "'apiKey', COALESCE(p.api_key, ''), 'callModels', children.refs",
            )
        };

    let sql = format!(
        "SELECT jsonb_build_object(
            'id', p.id,
            'slug', p.slug,
            'name', p.name,
            'icon', p.icon,
            'enabled', p.enabled,
            'position', p.position,
            'isDeleted', p.is_deleted,
            'deletedAt', p.deleted_at,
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
            WHERE ($1::text IS NULL OR id = $1)
              AND ($1::text IS NOT NULL OR $5::boolean OR NOT is_deleted)
              AND ($2::text IS NULL OR strpos(lower(id), lower($2)) > 0 OR strpos(lower(slug), lower($2)) > 0 OR strpos(lower(name), lower($2)) > 0)
            ORDER BY is_deleted ASC, position ASC NULLS LAST, deleted_at DESC NULLS LAST, id ASC
            LIMIT $3 OFFSET $4
         ) p
         CROSS JOIN LATERAL (
            SELECT count(*) AS count,
                   coalesce(jsonb_agg(jsonb_build_object('id', m.id, 'slug', m.slug, 'name', m.name) ORDER BY m.position)
                       FILTER (WHERE $1::text IS NOT NULL), '[]'::jsonb) AS refs
            FROM {models} m WHERE m.{parent_id} = p.id AND NOT m.is_deleted
         ) children
         CROSS JOIN LATERAL (
            SELECT count(*) AS count,
                   coalesce(jsonb_agg(jsonb_build_object('id', s.id, 'slug', s.slug, 'name', s.name, 'enabled', s.enabled) ORDER BY s.position ASC NULLS LAST, s.id ASC), '[]'::jsonb) AS summary,
                   coalesce(jsonb_agg(jsonb_build_object('id', s.id, 'slug', s.slug, 'name', s.name, 'enabled', s.enabled, 'code', s.code) ORDER BY s.position ASC NULLS LAST, s.id ASC)
                       FILTER (WHERE $1::text IS NOT NULL), '[]'::jsonb) AS full_list
            FROM catalog_scripts s
            WHERE s.{script_fk} = p.id
              AND ((NOT p.is_deleted AND NOT s.is_deleted) OR p.is_deleted)
         ) scr
         ORDER BY p.is_deleted ASC, p.position ASC NULLS LAST, p.deleted_at DESC NULLS LAST, p.id ASC"
    );

    sqlx::query_scalar(&sql)
        .bind(f.id)
        .bind(f.search)
        .bind(f.limit)
        .bind(f.offset)
        .bind(f.include_deleted)
        .fetch_all(&mut **tx)
        .await
}

/// Reads models scoped by their parent (`provider_id` or `project_id`).
async fn fetch_models(
    tx: &mut Transaction<'_, Postgres>,
    resource: Resource,
    f: &Filters<'_>,
) -> Result<Vec<Value>, sqlx::Error> {
    let (parents, models, parent_id, script_fk, parent_filter, parent_cols) =
        if matches!(resource, Resource::ProviderModels) {
            (
                "catalog_providers",
                "catalog_provider_models",
                "provider_id",
                "provider_model_id",
                f.provider,
                "'providerId', p.id, 'providerSlug', p.slug, 'providerName', p.name",
            )
        } else {
            (
                "catalog_projects",
                "catalog_project_models",
                "project_id",
                "project_model_id",
                f.project,
                "'projectId', p.id, 'projectSlug', p.slug, 'projectName', p.name",
            )
        };

    let sql = format!(
        "SELECT jsonb_build_object(
            'id', m.id,
            'slug', m.slug,
            'name', m.name,
            'icon', m.icon,
            'enabled', m.enabled,
            'position', m.position,
            'isDeleted', m.is_deleted,
            'deletedAt', m.deleted_at,
            {parent_cols},
            'scriptCount', scr.count,
            'scriptsSummary', scr.summary,
            'derivedTags', to_jsonb(m.derived_tags),
            'derivedMeta', m.derived_meta,
            'derivedHooks', to_jsonb(m.derived_hooks)
        ) || CASE WHEN $1::text IS NULL THEN '{{}}'::jsonb
                  ELSE jsonb_build_object('scripts', scr.full_list) END
         FROM {models} m
         JOIN {parents} p ON p.id = m.{parent_id}
         CROSS JOIN LATERAL (
            SELECT count(*) AS count,
                   coalesce(jsonb_agg(jsonb_build_object('id', s.id, 'slug', s.slug, 'name', s.name, 'enabled', s.enabled) ORDER BY s.position ASC NULLS LAST, s.id ASC), '[]'::jsonb) AS summary,
                   coalesce(jsonb_agg(jsonb_build_object('id', s.id, 'slug', s.slug, 'name', s.name, 'enabled', s.enabled, 'code', s.code) ORDER BY s.position ASC NULLS LAST, s.id ASC)
                       FILTER (WHERE $1::text IS NOT NULL), '[]'::jsonb) AS full_list
            FROM catalog_scripts s
            WHERE s.{script_fk} = m.id
              AND ((NOT m.is_deleted AND NOT s.is_deleted) OR m.is_deleted)
         ) scr
         WHERE ($1::text IS NULL OR m.id = $1)
           AND ($1::text IS NOT NULL OR $6::boolean OR NOT m.is_deleted)
           AND ($2::text IS NULL OR p.id = $2)
           AND ($3::text IS NULL OR strpos(lower(m.id), lower($3)) > 0 OR strpos(lower(m.slug), lower($3)) > 0 OR strpos(lower(m.name), lower($3)) > 0)
         ORDER BY m.is_deleted ASC, p.is_deleted ASC, p.position ASC NULLS LAST, m.position ASC NULLS LAST, m.deleted_at DESC NULLS LAST, m.id ASC
         LIMIT $4 OFFSET $5"
    );

    sqlx::query_scalar(&sql)
        .bind(f.id)
        .bind(parent_filter)
        .bind(f.search)
        .bind(f.limit)
        .bind(f.offset)
        .bind(f.include_deleted)
        .fetch_all(&mut **tx)
        .await
}

/// Reads ordered routing rules.
async fn fetch_routes(
    tx: &mut Transaction<'_, Postgres>,
    f: &Filters<'_>,
) -> Result<Vec<Value>, sqlx::Error> {
    sqlx::query_scalar(
        r"
        SELECT jsonb_build_object(
            'id', r.id,
            'slug', r.slug,
            'name', r.name,
            'icon', r.icon,
            'enabled', r.enabled,
            'position', r.position,
            'isDeleted', r.is_deleted,
            'deletedAt', r.deleted_at,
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
                   coalesce(jsonb_agg(jsonb_build_object('id', s.id, 'slug', s.slug, 'name', s.name, 'enabled', s.enabled) ORDER BY s.position ASC NULLS LAST, s.id ASC), '[]'::jsonb) AS summary,
                   coalesce(jsonb_agg(jsonb_build_object('id', s.id, 'slug', s.slug, 'name', s.name, 'enabled', s.enabled, 'code', s.code) ORDER BY s.position ASC NULLS LAST, s.id ASC)
                       FILTER (WHERE $1::text IS NOT NULL), '[]'::jsonb) AS full_list
            FROM catalog_scripts s
            WHERE s.route_rule_id = r.id
              AND ((NOT r.is_deleted AND NOT s.is_deleted) OR r.is_deleted)
        ) scr
        WHERE ($1::text IS NULL OR r.id = $1)
          AND ($1::text IS NOT NULL OR $5::boolean OR NOT r.is_deleted)
          AND ($2::text IS NULL OR strpos(lower(r.id), lower($2)) > 0 OR strpos(lower(r.slug), lower($2)) > 0 OR strpos(lower(r.name), lower($2)) > 0)
        ORDER BY r.is_deleted ASC, r.position ASC NULLS LAST, r.deleted_at DESC NULLS LAST, r.id ASC
        LIMIT $3 OFFSET $4
        ",
    )
    .bind(f.id)
    .bind(f.search)
    .bind(f.limit)
    .bind(f.offset)
    .bind(f.include_deleted)
    .fetch_all(&mut **tx)
    .await
}

/// Reads normalized scripts across all 5 owning entity types.
async fn fetch_scripts(
    tx: &mut Transaction<'_, Postgres>,
    f: &Filters<'_>,
) -> Result<Vec<Value>, sqlx::Error> {
    sqlx::query_scalar(
        r"
        SELECT jsonb_build_object(
            'id', s.id,
            'slug', s.slug,
            'name', s.name,
            'enabled', s.enabled,
            'position', s.position,
            'ownerType', s.owner_type,
            'ownerId', COALESCE(s.provider_id, s.provider_model_id, s.project_id, s.project_model_id, s.route_rule_id),
            'ownerSlug', COALESCE(p.slug, pm.slug, prj.slug, cm.slug, rr.slug),
            'ownerName', COALESCE(p.name, pm.name, prj.name, cm.name, rr.name),
            'parentOwnerId', COALESCE(pm.provider_id, cm.project_id),
            'derivedTags', to_jsonb(s.derived_tags),
            'derivedHooks', to_jsonb(s.derived_hooks),
            'isDeleted', s.is_deleted,
            'deletedAt', s.deleted_at,
            'updatedAt', s.updated_at
        ) || CASE WHEN $1::text IS NULL THEN '{}'::jsonb
                  ELSE jsonb_build_object('code', s.code, 'derivedMeta', s.derived_meta) END
        FROM catalog_scripts s
        LEFT JOIN catalog_providers p ON p.id = s.provider_id
        LEFT JOIN catalog_provider_models pm ON pm.id = s.provider_model_id
        LEFT JOIN catalog_projects prj ON prj.id = s.project_id
        LEFT JOIN catalog_project_models cm ON cm.id = s.project_model_id
        LEFT JOIN catalog_route_rules rr ON rr.id = s.route_rule_id
        WHERE ($1::text IS NULL OR s.id = $1)
          AND ($1::text IS NOT NULL OR $5::boolean OR NOT s.is_deleted)
          AND ($6::text IS NULL OR s.owner_type = $6)
          AND ($7::text IS NULL OR COALESCE(s.provider_id, s.provider_model_id, s.project_id, s.project_model_id, s.route_rule_id) = $7)
          AND ($8::text IS NULL OR $8 = ANY(s.derived_hooks))
          AND (
              $2::text IS NULL
              OR strpos(lower(s.id), lower($2)) > 0
              OR strpos(lower(s.slug), lower($2)) > 0
              OR strpos(lower(s.name), lower($2)) > 0
              OR strpos(lower(COALESCE(p.slug, pm.slug, prj.slug, cm.slug, rr.slug, '')), lower($2)) > 0
              OR strpos(lower(COALESCE(p.name, pm.name, prj.name, cm.name, rr.name, '')), lower($2)) > 0
          )
        ORDER BY s.is_deleted ASC, s.updated_at DESC, s.id ASC
        LIMIT $3 OFFSET $4
        ",
    )
    .bind(f.id)
    .bind(f.search)
    .bind(f.limit)
    .bind(f.offset)
    .bind(f.include_deleted)
    .bind(f.owner_type)
    .bind(f.owner_id)
    .bind(f.hook)
    .fetch_all(&mut **tx)
    .await
}

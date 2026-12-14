-- Independent script-driven MCP Routes (`catalog_mcp_routes`)
-- Decouples MCP forwarding mappings and dynamic routing hooks (`onMcpListTools`, `onMcpRoute`)
-- from MCP Endpoints so endpoints remain focused on identity, API keys, and ingress policies.

CREATE TABLE catalog_mcp_routes (
    id TEXT PRIMARY KEY CHECK (id ~ '^mrt_[0-9a-f]{8}$'),
    slug TEXT NOT NULL CHECK (btrim(slug) <> ''),
    position BIGINT NULL CHECK (position >= 0),
    name TEXT NOT NULL CHECK (btrim(name) <> ''),
    icon TEXT NOT NULL DEFAULT 'mcp',
    enabled BOOLEAN NOT NULL DEFAULT TRUE,
    derived_tags TEXT[] NOT NULL DEFAULT '{}'::text[],
    derived_meta JSONB NOT NULL DEFAULT '{}'::jsonb CHECK (jsonb_typeof(derived_meta) = 'object'),
    derived_hooks TEXT[] NOT NULL DEFAULT '{}'::text[],
    derived_bindings JSONB NOT NULL DEFAULT '[]'::jsonb CHECK (jsonb_typeof(derived_bindings) = 'array'),
    is_deleted BOOLEAN NOT NULL DEFAULT FALSE,
    deleted_at TIMESTAMPTZ NULL,
    created_at TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    updated_at TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    CHECK (is_deleted = (deleted_at IS NOT NULL)),
    CHECK (is_deleted = (position IS NULL))
);

CREATE UNIQUE INDEX uq_catalog_mcp_routes_slug_active
    ON catalog_mcp_routes (slug) WHERE NOT is_deleted;
CREATE UNIQUE INDEX uq_catalog_mcp_routes_pos_active
    ON catalog_mcp_routes (position) WHERE NOT is_deleted;

-- Extend catalog_scripts to support `mcp_route`
ALTER TABLE catalog_scripts
    ADD COLUMN mcp_route_id TEXT NULL REFERENCES catalog_mcp_routes(id) ON DELETE RESTRICT;

ALTER TABLE catalog_scripts DROP CONSTRAINT IF EXISTS catalog_scripts_owner_type_check;
ALTER TABLE catalog_scripts ADD CONSTRAINT catalog_scripts_owner_type_check
    CHECK (owner_type IN (
        'provider', 'provider_model', 'project', 'project_model', 'route',
        'mcp_server', 'mcp_tool', 'mcp_endpoint', 'mcp_route'
    ));

ALTER TABLE catalog_scripts DROP CONSTRAINT IF EXISTS catalog_scripts_check;
ALTER TABLE catalog_scripts ADD CONSTRAINT catalog_scripts_check
    CHECK (num_nonnulls(
        provider_id, provider_model_id, project_id, project_model_id, route_rule_id,
        mcp_server_id, mcp_tool_id, mcp_endpoint_id, mcp_route_id
    ) = 1);

ALTER TABLE catalog_scripts DROP CONSTRAINT IF EXISTS catalog_scripts_owner_match_check;
ALTER TABLE catalog_scripts ADD CONSTRAINT catalog_scripts_owner_match_check
    CHECK (
        (owner_type = 'provider' AND provider_id IS NOT NULL) OR
        (owner_type = 'provider_model' AND provider_model_id IS NOT NULL) OR
        (owner_type = 'project' AND project_id IS NOT NULL) OR
        (owner_type = 'project_model' AND project_model_id IS NOT NULL) OR
        (owner_type = 'route' AND route_rule_id IS NOT NULL) OR
        (owner_type = 'mcp_server' AND mcp_server_id IS NOT NULL) OR
        (owner_type = 'mcp_tool' AND mcp_tool_id IS NOT NULL) OR
        (owner_type = 'mcp_endpoint' AND mcp_endpoint_id IS NOT NULL) OR
        (owner_type = 'mcp_route' AND mcp_route_id IS NOT NULL)
    );

CREATE UNIQUE INDEX uq_catalog_scripts_mrt_pos
    ON catalog_scripts (mcp_route_id, position) WHERE mcp_route_id IS NOT NULL AND NOT is_deleted;
CREATE UNIQUE INDEX uq_catalog_scripts_mrt_slug
    ON catalog_scripts (mcp_route_id, slug) WHERE mcp_route_id IS NOT NULL AND NOT is_deleted;

-- Track matched MCP route on MCP request logs
ALTER TABLE mcp_request_logs
    ADD COLUMN mcp_route_id TEXT NULL REFERENCES catalog_mcp_routes(id) ON DELETE RESTRICT;

CREATE INDEX idx_mcp_request_logs_route
    ON mcp_request_logs (mcp_route_id, created_at DESC) WHERE mcp_route_id IS NOT NULL;

-- Migrate any existing legacy endpoint bindings into script-driven MCP routes
DO $$
DECLARE
    ep RECORD;
    route_id TEXT;
    script_id TEXT;
    pos BIGINT := 0;
    bindings_arr JSONB;
    script_code TEXT;
BEGIN
    FOR ep IN
        SELECT DISTINCT e.id, e.slug, e.name, e.icon, COALESCE(e.position, 0) AS ep_pos
        FROM catalog_mcp_endpoints e
        JOIN catalog_mcp_endpoint_bindings b ON b.endpoint_id = e.id
        WHERE NOT e.is_deleted
        ORDER BY COALESCE(e.position, 0) ASC, e.id ASC
    LOOP
        SELECT COALESCE(
            jsonb_agg(
                jsonb_strip_nulls(
                    jsonb_build_object(
                        'endpoints', jsonb_build_array(ep.slug),
                        'server', s.slug,
                        'fallbacks', CASE
                            WHEN fb.slug IS NOT NULL THEN jsonb_build_array(fb.slug)
                            ELSE '[]'::jsonb
                        END,
                        'enabled', b.enabled,
                        'namespacePrefix', b.namespace_prefix,
                        'allowTools', CASE WHEN b.allow_tools IS NOT NULL THEN to_jsonb(b.allow_tools) ELSE NULL END,
                        'denyTools', to_jsonb(b.deny_tools),
                        'readOnlyOnly', b.read_only_only
                    )
                ) ORDER BY b.position ASC, b.id ASC
            ),
            '[]'::jsonb
        )
        INTO bindings_arr
        FROM catalog_mcp_endpoint_bindings b
        JOIN catalog_mcp_servers s ON s.id = b.mcp_server_id
        LEFT JOIN catalog_mcp_servers fb ON fb.id = b.fallback_server_id
        WHERE b.endpoint_id = ep.id;

        IF jsonb_array_length(bindings_arr) > 0 THEN
            route_id := 'mrt_' || substr(md5('migrated-mcp-route:' || ep.id), 1, 8);
            script_id := 'scr_' || substr(md5('migrated-mcp-route-script:' || ep.id), 1, 8);
            script_code := E'export const tags = ["migrated"];\n\nexport const bindings = '
                || jsonb_pretty(bindings_arr)
                || E';\n';

            INSERT INTO catalog_mcp_routes (
                id, slug, position, name, icon, enabled, derived_tags, derived_meta, derived_hooks, derived_bindings
            ) VALUES (
                route_id,
                ep.slug || '-route',
                pos,
                ep.name || ' 路由',
                COALESCE(NULLIF(ep.icon, ''), 'mcp'),
                TRUE,
                ARRAY['migrated']::text[],
                '{}'::jsonb,
                '{}'::text[],
                bindings_arr
            ) ON CONFLICT (id) DO NOTHING;

            INSERT INTO catalog_scripts (
                id, owner_type, mcp_route_id, slug, position, name, enabled, code, derived_tags, derived_meta, derived_hooks
            ) VALUES (
                script_id,
                'mcp_route',
                route_id,
                'route-bindings.ts',
                0,
                '路由绑定声明',
                TRUE,
                script_code,
                ARRAY['migrated']::text[],
                '{}'::jsonb,
                '{}'::text[]
            ) ON CONFLICT (id) DO NOTHING;

            pos := pos + 1;
        END IF;
    END LOOP;
END $$;

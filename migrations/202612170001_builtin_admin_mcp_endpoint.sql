-- Promote Built-in Linguist Admin MCP into a first-class built-in MCP Endpoint (`is_system = TRUE`, `/mcp/linguist-admin`)
-- that ships ready to use out-of-the-box without scripts or manual route wiring, and hide built-in system server
-- `msv_00000000` from user-facing upstream server management and active health probing.

-- 1. Add system protection columns and constraints on `catalog_mcp_endpoints`
ALTER TABLE catalog_mcp_endpoints
    ADD COLUMN IF NOT EXISTS is_system BOOLEAN NOT NULL DEFAULT FALSE;

DO $$
DECLARE
    con_name TEXT;
BEGIN
    FOR con_name IN
        SELECT c.conname
        FROM pg_constraint c
        WHERE c.conrelid = 'catalog_mcp_endpoints'::regclass
          AND c.contype = 'c'
          AND pg_get_constraintdef(c.oid) LIKE '%api_key%'
    LOOP
        EXECUTE format('ALTER TABLE catalog_mcp_endpoints DROP CONSTRAINT %I', con_name);
    END LOOP;
END $$;

ALTER TABLE catalog_mcp_endpoints
    ADD CONSTRAINT chk_catalog_mcp_endpoints_api_key
    CHECK (is_deleted OR is_system OR (api_key IS NOT NULL AND btrim(api_key) <> ''));

ALTER TABLE catalog_mcp_endpoints
    DROP CONSTRAINT IF EXISTS chk_catalog_mcp_endpoints_system_not_deleted;
ALTER TABLE catalog_mcp_endpoints
    ADD CONSTRAINT chk_catalog_mcp_endpoints_system_not_deleted
    CHECK (NOT is_system OR NOT is_deleted);

ALTER TABLE catalog_mcp_endpoints
    DROP CONSTRAINT IF EXISTS chk_catalog_mcp_endpoints_system_slug;
ALTER TABLE catalog_mcp_endpoints
    ADD CONSTRAINT chk_catalog_mcp_endpoints_system_slug
    CHECK (NOT is_system OR slug = 'linguist-admin');

CREATE UNIQUE INDEX IF NOT EXISTS uq_catalog_mcp_endpoints_system
    ON catalog_mcp_endpoints (is_system) WHERE is_system;

-- 2. Idempotent live-database migration for the built-in admin MCP endpoint
DO $$
DECLARE
    sys_ep_id TEXT;
    existing_ep RECORD;
    has_external_binding BOOLEAN := FALSE;
    new_custom_slug TEXT;
    pos_offset BIGINT;
    candidate_id TEXT := 'mep_00000000';
BEGIN
    SELECT id INTO sys_ep_id
    FROM catalog_mcp_endpoints
    WHERE is_system AND NOT is_deleted
    LIMIT 1;

    IF sys_ep_id IS NULL THEN
        SELECT id, slug
        INTO existing_ep
        FROM catalog_mcp_endpoints
        WHERE slug = 'linguist-admin' AND NOT is_deleted
        LIMIT 1;

        IF FOUND THEN
            SELECT (
                EXISTS (
                    SELECT 1
                    FROM catalog_mcp_endpoint_bindings b
                    WHERE b.endpoint_id = existing_ep.id
                      AND b.mcp_server_id <> 'msv_00000000'
                )
                OR EXISTS (
                    SELECT 1
                    FROM catalog_mcp_routes r
                    CROSS JOIN LATERAL jsonb_array_elements(r.derived_bindings) AS decl
                    WHERE NOT r.is_deleted
                      AND (
                          decl->'endpoints' @> jsonb_build_array(existing_ep.id)
                          OR decl->'endpoints' @> jsonb_build_array(existing_ep.slug)
                      )
                      AND COALESCE(decl->>'server', '') NOT IN ('msv_00000000', 'linguist-admin')
                )
            ) INTO has_external_binding;

            IF NOT has_external_binding THEN
                -- Scenario B: In-place promote existing `linguist-admin` endpoint (preserves API keys & telemetry FKs)
                sys_ep_id := existing_ep.id;

                UPDATE catalog_scripts
                SET is_deleted = TRUE,
                    deleted_at = NOW(),
                    position = NULL,
                    updated_at = NOW()
                WHERE mcp_endpoint_id = sys_ep_id AND NOT is_deleted;

                SELECT GREATEST(COALESCE(MAX(position), 0), COUNT(*)) + 1000
                INTO pos_offset
                FROM catalog_mcp_endpoints
                WHERE NOT is_deleted;

                UPDATE catalog_mcp_endpoints
                SET position = position + pos_offset
                WHERE NOT is_deleted AND id <> sys_ep_id;

                UPDATE catalog_mcp_endpoints
                SET is_system = TRUE,
                    icon = 'system',
                    position = 0,
                    derived_tags = '{}'::text[],
                    derived_meta = '{}'::jsonb,
                    derived_hooks = '{}'::text[],
                    updated_at = NOW()
                WHERE id = sys_ep_id;

                WITH ordered AS (
                    SELECT id, ROW_NUMBER() OVER (ORDER BY position ASC, id ASC) AS new_pos
                    FROM catalog_mcp_endpoints
                    WHERE NOT is_deleted AND id <> sys_ep_id
                )
                UPDATE catalog_mcp_endpoints e
                SET position = o.new_pos
                FROM ordered o
                WHERE e.id = o.id;
            ELSE
                -- Scenario C: Existing `linguist-admin` slug serves external upstreams; rename it safely first
                new_custom_slug := 'linguist-admin-custom-' || substr(existing_ep.id, 5);
                IF EXISTS (
                    SELECT 1 FROM catalog_mcp_endpoints
                    WHERE slug = new_custom_slug AND NOT is_deleted
                ) THEN
                    new_custom_slug := 'linguist-admin-' || replace(existing_ep.id, '_', '-');
                END IF;

                UPDATE catalog_mcp_endpoints
                SET slug = new_custom_slug,
                    updated_at = NOW()
                WHERE id = existing_ep.id;
            END IF;
        END IF;

        IF sys_ep_id IS NULL THEN
            -- Scenario A: Fresh DB or production DB where `linguist-admin` slug is free
            IF EXISTS (
                SELECT 1 FROM catalog_mcp_endpoints
                WHERE id = candidate_id AND NOT is_deleted
            ) THEN
                candidate_id := 'mep_' || substr(md5('builtin-linguist-admin-endpoint'), 1, 8);
            END IF;
            sys_ep_id := candidate_id;

            SELECT GREATEST(COALESCE(MAX(position), 0), COUNT(*)) + 1000
            INTO pos_offset
            FROM catalog_mcp_endpoints
            WHERE NOT is_deleted;

            UPDATE catalog_mcp_endpoints
            SET position = position + pos_offset
            WHERE NOT is_deleted AND id <> sys_ep_id;

            INSERT INTO catalog_mcp_endpoints (
                id, slug, position, name, icon, enabled, is_system, api_key, allow_query_token
            ) VALUES (
                sys_ep_id, 'linguist-admin', 0, 'Linguist 管理端 MCP', 'system', TRUE, TRUE, NULL, FALSE
            )
            ON CONFLICT (id) DO UPDATE SET
                slug = 'linguist-admin',
                position = 0,
                name = 'Linguist 管理端 MCP',
                icon = 'system',
                enabled = TRUE,
                is_system = TRUE,
                is_deleted = FALSE,
                deleted_at = NULL,
                derived_tags = '{}'::text[],
                derived_meta = '{}'::jsonb,
                derived_hooks = '{}'::text[],
                updated_at = NOW();

            WITH ordered AS (
                SELECT id, ROW_NUMBER() OVER (ORDER BY position ASC, id ASC) AS new_pos
                FROM catalog_mcp_endpoints
                WHERE NOT is_deleted AND id <> sys_ep_id
            )
            UPDATE catalog_mcp_endpoints e
            SET position = o.new_pos
            FROM ordered o
            WHERE e.id = o.id;
        END IF;
    END IF;
END $$;

-- 3. Exclude system MCP server anchor from active health probing
UPDATE catalog_mcp_servers
SET health_enabled = FALSE,
    updated_at = NOW()
WHERE is_system AND health_enabled;

DELETE FROM mcp_server_health
WHERE mcp_server_id IN (SELECT id FROM catalog_mcp_servers WHERE is_system);

CREATE OR REPLACE FUNCTION sync_mcp_health_target() RETURNS trigger LANGUAGE plpgsql AS $$
BEGIN
    IF NEW.is_system OR NOT NEW.enabled OR NEW.is_deleted OR NOT NEW.health_enabled THEN
        DELETE FROM mcp_server_health WHERE mcp_server_id = NEW.id;
    ELSIF TG_OP = 'INSERT'
       OR NEW.health_mode IS DISTINCT FROM OLD.health_mode
       OR NEW.health_tool_name IS DISTINCT FROM OLD.health_tool_name
       OR NEW.health_tool_args IS DISTINCT FROM OLD.health_tool_args
       OR NEW.transport_type IS DISTINCT FROM OLD.transport_type
       OR NEW.transport_config IS DISTINCT FROM OLD.transport_config
       OR NEW.enabled <> OLD.enabled
       OR NEW.health_enabled <> OLD.health_enabled
       OR NEW.derived_hooks <> OLD.derived_hooks THEN
        DELETE FROM mcp_server_health WHERE mcp_server_id = NEW.id;
        INSERT INTO mcp_server_health (mcp_server_id, next_at)
        VALUES (NEW.id, now() + random() * interval '10 seconds');
    END IF;
    RETURN NEW;
END $$;

UPDATE catalog_state
SET revision = revision + 1,
    updated_at = NOW()
WHERE singleton;

-- Synchronize mcp_server_health targets with catalog_mcp_servers and add global MCP probe mode.

ALTER TABLE mcp_health_settings
    ADD COLUMN IF NOT EXISTS probe_mode TEXT NOT NULL DEFAULT 'server'
    CHECK (probe_mode IN ('server', 'ping', 'list_tools'));

CREATE OR REPLACE FUNCTION sync_mcp_health_target() RETURNS trigger LANGUAGE plpgsql AS $$
BEGIN
    IF NOT NEW.enabled OR NEW.is_deleted OR NOT NEW.health_enabled THEN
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

DROP TRIGGER IF EXISTS sync_mcp_health_target ON catalog_mcp_servers;
CREATE TRIGGER sync_mcp_health_target
    AFTER INSERT OR UPDATE ON catalog_mcp_servers
    FOR EACH ROW EXECUTE FUNCTION sync_mcp_health_target();

INSERT INTO mcp_server_health (mcp_server_id, next_at)
SELECT id, now() + random() * interval '10 seconds'
FROM catalog_mcp_servers
WHERE enabled AND health_enabled AND NOT is_deleted
ON CONFLICT (mcp_server_id) DO NOTHING;

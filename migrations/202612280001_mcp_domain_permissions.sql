-- Per-domain access levels and sensitive API key permissions for Built-in Admin MCP.

ALTER TABLE mcp_admin_settings
    ADD COLUMN model_catalog_access TEXT NOT NULL DEFAULT 'write'
        CHECK (model_catalog_access IN ('off', 'read', 'write')),
    ADD COLUMN mcp_catalog_access TEXT NOT NULL DEFAULT 'write'
        CHECK (mcp_catalog_access IN ('off', 'read', 'write')),
    ADD COLUMN model_telemetry_access TEXT NOT NULL DEFAULT 'write'
        CHECK (model_telemetry_access IN ('off', 'read', 'write')),
    ADD COLUMN mcp_telemetry_access TEXT NOT NULL DEFAULT 'write'
        CHECK (mcp_telemetry_access IN ('off', 'read', 'write')),
    ADD COLUMN core_monitoring_access TEXT NOT NULL DEFAULT 'write'
        CHECK (core_monitoring_access IN ('off', 'read', 'write')),
    ADD COLUMN billing_access TEXT NOT NULL DEFAULT 'write'
        CHECK (billing_access IN ('off', 'read', 'write')),
    ADD COLUMN model_secret_read BOOLEAN NOT NULL DEFAULT FALSE,
    ADD COLUMN model_secret_write BOOLEAN NOT NULL DEFAULT TRUE,
    ADD COLUMN mcp_secret_read BOOLEAN NOT NULL DEFAULT FALSE,
    ADD COLUMN mcp_secret_write BOOLEAN NOT NULL DEFAULT TRUE;

-- Backfill existing installations from the legacy boolean flags.
UPDATE mcp_admin_settings
SET model_catalog_access = CASE
        WHEN NOT allow_model_catalog THEN 'off'
        WHEN allow_write_operations THEN 'write'
        ELSE 'read'
    END,
    mcp_catalog_access = CASE
        WHEN NOT allow_mcp_catalog THEN 'off'
        WHEN allow_write_operations THEN 'write'
        ELSE 'read'
    END,
    model_telemetry_access = CASE
        WHEN NOT allow_model_telemetry THEN 'off'
        WHEN allow_write_operations THEN 'write'
        ELSE 'read'
    END,
    mcp_telemetry_access = CASE
        WHEN NOT allow_mcp_telemetry THEN 'off'
        WHEN allow_write_operations THEN 'write'
        ELSE 'read'
    END,
    core_monitoring_access = CASE
        WHEN NOT allow_core_monitoring THEN 'off'
        WHEN allow_write_operations THEN 'write'
        ELSE 'read'
    END,
    billing_access = CASE
        WHEN NOT allow_billing THEN 'off'
        WHEN allow_write_operations THEN 'write'
        ELSE 'read'
    END,
    model_secret_read = NOT redact_secrets,
    mcp_secret_read = NOT redact_secrets,
    model_secret_write = allow_write_operations,
    mcp_secret_write = allow_write_operations;

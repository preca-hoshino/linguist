-- Granular access scopes and execution permissions for Built-in Linguist Admin MCP.

ALTER TABLE mcp_admin_settings
    ADD COLUMN allow_destructive_operations BOOLEAN NOT NULL DEFAULT TRUE,
    ADD COLUMN allow_code_mode BOOLEAN NOT NULL DEFAULT TRUE,
    ADD COLUMN allow_model_catalog BOOLEAN NOT NULL DEFAULT TRUE,
    ADD COLUMN allow_mcp_catalog BOOLEAN NOT NULL DEFAULT TRUE,
    ADD COLUMN allow_model_telemetry BOOLEAN NOT NULL DEFAULT TRUE,
    ADD COLUMN allow_mcp_telemetry BOOLEAN NOT NULL DEFAULT TRUE,
    ADD COLUMN allow_core_monitoring BOOLEAN NOT NULL DEFAULT TRUE,
    ADD COLUMN allow_billing BOOLEAN NOT NULL DEFAULT TRUE;

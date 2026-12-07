-- Temporary single MCP access token (AEAD-sealed via CatalogSecrets).
ALTER TABLE catalog_state
    ADD COLUMN IF NOT EXISTS mcp_token_encrypted BYTEA NULL,
    ADD COLUMN IF NOT EXISTS mcp_token_updated_at TIMESTAMPTZ NULL;

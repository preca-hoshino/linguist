-- Support 10-minute grace period for rotated project API keys.
ALTER TABLE catalog_projects
    ADD COLUMN IF NOT EXISTS previous_api_key TEXT NULL,
    ADD COLUMN IF NOT EXISTS previous_api_key_expires_at TIMESTAMPTZ NULL;

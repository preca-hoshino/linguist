-- Unity-style Script Inspector persistent configuration, encrypted script secrets, and schema version tracking.

ALTER TABLE catalog_scripts
    ADD COLUMN config JSONB NOT NULL DEFAULT '{}'::jsonb
        CHECK (jsonb_typeof(config) = 'object'),
    ADD COLUMN config_version INTEGER NOT NULL DEFAULT 1
        CHECK (config_version >= 1),
    ADD COLUMN encrypted_secret_config BYTEA NULL,
    ADD COLUMN has_inspector BOOLEAN NOT NULL DEFAULT FALSE;

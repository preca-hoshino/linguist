-- User-uploaded, server-validated WebP icons. IDs are scoped to the custom pack.
CREATE TABLE catalog_custom_icons (
    id TEXT PRIMARY KEY CHECK (id ~ '^[a-z0-9]+(-[a-z0-9]+)*$' AND length(id) <= 64),
    content BYTEA NOT NULL CHECK (octet_length(content) <= 65536),
    width INTEGER NOT NULL CHECK (width BETWEEN 1 AND 128),
    height INTEGER NOT NULL CHECK (height BETWEEN 1 AND 128),
    created_at TIMESTAMPTZ NOT NULL DEFAULT NOW()
);

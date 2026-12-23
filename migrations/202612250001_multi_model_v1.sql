-- Linguist Multi-Model v1 (Pure OpenAI-compatible format):
-- First-class `model_type` (1 type = 1 canonical URL path: chat, rerank, embedding, decision, image),
-- project allowed_model_types, route scope + declarative route_config,
-- and model_type-aware telemetry / daily_model_stats.
-- Fully backward-compatible: all existing rows default to `chat`.

-- 1. Supply-side provider models: model_type
ALTER TABLE catalog_provider_models
    ADD COLUMN IF NOT EXISTS model_type TEXT NOT NULL DEFAULT 'chat';

DO $$
BEGIN
    IF NOT EXISTS (
        SELECT 1 FROM pg_constraint
        WHERE conname = 'chk_catalog_provider_models_model_type'
    ) THEN
        ALTER TABLE catalog_provider_models
            ADD CONSTRAINT chk_catalog_provider_models_model_type
            CHECK (model_type IN ('chat', 'rerank', 'embedding', 'decision', 'image'));
    END IF;
END $$;

CREATE INDEX IF NOT EXISTS idx_catalog_provider_models_type_active
    ON catalog_provider_models (model_type, provider_id)
    WHERE NOT is_deleted;

-- 2. Caller-side project call models: model_type
ALTER TABLE catalog_project_models
    ADD COLUMN IF NOT EXISTS model_type TEXT NOT NULL DEFAULT 'chat';

DO $$
BEGIN
    IF NOT EXISTS (
        SELECT 1 FROM pg_constraint
        WHERE conname = 'chk_catalog_project_models_model_type'
    ) THEN
        ALTER TABLE catalog_project_models
            ADD CONSTRAINT chk_catalog_project_models_model_type
            CHECK (model_type IN ('chat', 'rerank', 'embedding', 'decision', 'image'));
    END IF;
END $$;

CREATE INDEX IF NOT EXISTS idx_catalog_project_models_type_active
    ON catalog_project_models (model_type, project_id)
    WHERE NOT is_deleted;

-- 3. Projects: optional allowed_model_types whitelist (empty = auto-follow enabled call models)
ALTER TABLE catalog_projects
    ADD COLUMN IF NOT EXISTS allowed_model_types TEXT[] NOT NULL DEFAULT '{}'::text[];

-- 4. Route rules: optional model_type scope (NULL = global) + declarative route_config JSONB
ALTER TABLE catalog_route_rules
    ADD COLUMN IF NOT EXISTS model_type TEXT NULL,
    ADD COLUMN IF NOT EXISTS route_config JSONB NULL;

DO $$
BEGIN
    IF NOT EXISTS (
        SELECT 1 FROM pg_constraint
        WHERE conname = 'chk_catalog_route_rules_model_type'
    ) THEN
        ALTER TABLE catalog_route_rules
            ADD CONSTRAINT chk_catalog_route_rules_model_type
            CHECK (model_type IS NULL OR model_type IN ('chat', 'rerank', 'embedding', 'decision', 'image'));
    END IF;

    IF NOT EXISTS (
        SELECT 1 FROM pg_constraint
        WHERE conname = 'chk_catalog_route_rules_route_config_obj'
    ) THEN
        ALTER TABLE catalog_route_rules
            ADD CONSTRAINT chk_catalog_route_rules_route_config_obj
            CHECK (route_config IS NULL OR jsonb_typeof(route_config) = 'object');
    END IF;
END $$;

CREATE INDEX IF NOT EXISTS idx_catalog_route_rules_type_active
    ON catalog_route_rules (model_type, position)
    WHERE NOT is_deleted;

-- 5. Telemetry logs: model_type + route_reason
ALTER TABLE request_logs
    ADD COLUMN IF NOT EXISTS model_type TEXT NOT NULL DEFAULT 'chat',
    ADD COLUMN IF NOT EXISTS route_reason TEXT NULL;

CREATE INDEX IF NOT EXISTS idx_request_logs_model_type_created
    ON request_logs (model_type, created_at DESC, id DESC);

-- 6. Daily aggregates: model_type + sum_total_duration_ms + updated PK
ALTER TABLE daily_model_stats
    ADD COLUMN IF NOT EXISTS model_type TEXT NOT NULL DEFAULT 'chat',
    ADD COLUMN IF NOT EXISTS sum_total_duration_ms DOUBLE PRECISION NOT NULL DEFAULT 0;

DO $$
DECLARE
    pk_name TEXT;
    pk_has_model_type BOOLEAN;
BEGIN
    SELECT c.conname,
           EXISTS (
               SELECT 1
               FROM unnest(c.conkey) AS k(attnum)
               JOIN pg_attribute a ON a.attrelid = c.conrelid AND a.attnum = k.attnum
               WHERE a.attname = 'model_type'
           )
    INTO pk_name, pk_has_model_type
    FROM pg_constraint c
    WHERE c.conrelid = 'daily_model_stats'::regclass
      AND c.contype = 'p'
    LIMIT 1;

    IF pk_name IS NOT NULL AND NOT COALESCE(pk_has_model_type, FALSE) THEN
        EXECUTE format('ALTER TABLE daily_model_stats DROP CONSTRAINT %I', pk_name);
        ALTER TABLE daily_model_stats
            ADD PRIMARY KEY (stat_date, model_type, project_id, provider_id, model_id);
    END IF;
END $$;

CREATE INDEX IF NOT EXISTS idx_daily_model_stats_type_date
    ON daily_model_stats (model_type, stat_date DESC);

-- Linguist v0.3.0: Short-hash immutable primary keys, soft-delete protection, normalized catalog_scripts,
-- deduplicated request_logs / daily_model_stats with strict FK constraints and ID indexes.
-- Non-empty v0.2.x catalogs are preserved untouched for explicit single-transaction `linguist migrate-v3`.

DO $$
DECLARE
    cur_ver INTEGER := 0;
    rev_val BIGINT := 0;
    prov_cnt BIGINT := 0;
    proj_cnt BIGINT := 0;
    route_cnt BIGINT := 0;
    log_cnt BIGINT := 0;
    stat_cnt BIGINT := 0;
BEGIN
    SELECT schema_version, revision INTO cur_ver, rev_val
    FROM catalog_state
    WHERE singleton;

    IF cur_ver >= 3 THEN
        RETURN;
    END IF;

    SELECT count(*) INTO prov_cnt FROM catalog_providers;
    SELECT count(*) INTO proj_cnt FROM catalog_projects;
    SELECT count(*) INTO route_cnt FROM catalog_route_rules;
    SELECT count(*) INTO log_cnt FROM request_logs;
    SELECT count(*) INTO stat_cnt FROM daily_model_stats;

    IF COALESCE(rev_val, 0) = 0
        AND prov_cnt = 0
        AND proj_cnt = 0
        AND route_cnt = 0
        AND log_cnt = 0
        AND stat_cnt = 0
    THEN
        DROP TABLE IF EXISTS daily_model_stats;
        DROP TABLE IF EXISTS request_payloads;
        DROP TABLE IF EXISTS request_logs;
        DROP TABLE IF EXISTS catalog_scripts;
        DROP TABLE IF EXISTS catalog_route_rules;
        DROP TABLE IF EXISTS catalog_project_models;
        DROP TABLE IF EXISTS catalog_projects;
        DROP TABLE IF EXISTS catalog_provider_models;
        DROP TABLE IF EXISTS catalog_providers;
        DROP TABLE IF EXISTS catalog_state;

        CREATE TABLE catalog_state (
            singleton BOOLEAN PRIMARY KEY DEFAULT TRUE CHECK (singleton),
            schema_version INTEGER NOT NULL DEFAULT 3 CHECK (schema_version = 3),
            revision BIGINT NOT NULL DEFAULT 0 CHECK (revision >= 0),
            key_tag BYTEA CHECK (octet_length(key_tag) = 32),
            billing_fx_rates JSONB,
            updated_at TIMESTAMPTZ
        );
        INSERT INTO catalog_state (singleton, schema_version, revision) VALUES (TRUE, 3, 0);

        CREATE TABLE catalog_providers (
            id TEXT PRIMARY KEY CHECK (id ~ '^prv_[0-9a-f]{8}$'),
            slug TEXT NOT NULL CHECK (btrim(slug) <> ''),
            position BIGINT NULL CHECK (position >= 0),
            name TEXT NOT NULL CHECK (btrim(name) <> ''),
            icon TEXT NOT NULL,
            enabled BOOLEAN NOT NULL DEFAULT TRUE,
            encrypted_key BYTEA,
            derived_tags TEXT[] NOT NULL DEFAULT '{}'::text[],
            derived_meta JSONB NOT NULL DEFAULT '{}'::jsonb CHECK (jsonb_typeof(derived_meta) = 'object'),
            derived_hooks TEXT[] NOT NULL DEFAULT '{}'::text[],
            is_deleted BOOLEAN NOT NULL DEFAULT FALSE,
            deleted_at TIMESTAMPTZ NULL,
            created_at TIMESTAMPTZ NOT NULL DEFAULT NOW(),
            updated_at TIMESTAMPTZ NOT NULL DEFAULT NOW(),
            CHECK (is_deleted = (deleted_at IS NOT NULL)),
            CHECK (is_deleted = (position IS NULL))
        );
        CREATE UNIQUE INDEX uq_catalog_providers_slug_active
            ON catalog_providers (slug) WHERE NOT is_deleted;
        CREATE UNIQUE INDEX uq_catalog_providers_pos_active
            ON catalog_providers (position) WHERE NOT is_deleted;

        CREATE TABLE catalog_provider_models (
            id TEXT PRIMARY KEY CHECK (id ~ '^mdl_[0-9a-f]{8}$'),
            provider_id TEXT NOT NULL REFERENCES catalog_providers(id) ON DELETE RESTRICT,
            slug TEXT NOT NULL CHECK (btrim(slug) <> ''),
            position BIGINT NULL CHECK (position >= 0),
            name TEXT NOT NULL CHECK (btrim(name) <> ''),
            icon TEXT NOT NULL,
            enabled BOOLEAN NOT NULL DEFAULT TRUE,
            derived_tags TEXT[] NOT NULL DEFAULT '{}'::text[],
            derived_meta JSONB NOT NULL DEFAULT '{}'::jsonb CHECK (jsonb_typeof(derived_meta) = 'object'),
            derived_hooks TEXT[] NOT NULL DEFAULT '{}'::text[],
            is_deleted BOOLEAN NOT NULL DEFAULT FALSE,
            deleted_at TIMESTAMPTZ NULL,
            created_at TIMESTAMPTZ NOT NULL DEFAULT NOW(),
            updated_at TIMESTAMPTZ NOT NULL DEFAULT NOW(),
            CHECK (is_deleted = (deleted_at IS NOT NULL)),
            CHECK (is_deleted = (position IS NULL))
        );
        CREATE INDEX idx_catalog_provider_models_provider_active
            ON catalog_provider_models (provider_id, is_deleted);
        CREATE INDEX idx_catalog_provider_models_slug_active
            ON catalog_provider_models (provider_id, slug) WHERE NOT is_deleted;
        CREATE UNIQUE INDEX uq_catalog_provider_models_pos_active
            ON catalog_provider_models (provider_id, position) WHERE NOT is_deleted;

        CREATE TABLE catalog_projects (
            id TEXT PRIMARY KEY CHECK (id ~ '^prj_[0-9a-f]{8}$'),
            slug TEXT NOT NULL CHECK (slug ~ '^[A-Za-z0-9_-]+$'),
            position BIGINT NULL CHECK (position >= 0),
            name TEXT NOT NULL CHECK (btrim(name) <> ''),
            icon TEXT NOT NULL,
            enabled BOOLEAN NOT NULL DEFAULT TRUE,
            api_key TEXT NULL,
            derived_tags TEXT[] NOT NULL DEFAULT '{}'::text[],
            derived_meta JSONB NOT NULL DEFAULT '{}'::jsonb CHECK (jsonb_typeof(derived_meta) = 'object'),
            derived_hooks TEXT[] NOT NULL DEFAULT '{}'::text[],
            is_deleted BOOLEAN NOT NULL DEFAULT FALSE,
            deleted_at TIMESTAMPTZ NULL,
            created_at TIMESTAMPTZ NOT NULL DEFAULT NOW(),
            updated_at TIMESTAMPTZ NOT NULL DEFAULT NOW(),
            CHECK (is_deleted = (deleted_at IS NOT NULL)),
            CHECK (is_deleted = (position IS NULL)),
            CHECK (is_deleted OR (api_key IS NOT NULL AND btrim(api_key) <> ''))
        );
        CREATE UNIQUE INDEX uq_catalog_projects_slug_active
            ON catalog_projects (slug) WHERE NOT is_deleted;
        CREATE UNIQUE INDEX uq_catalog_projects_pos_active
            ON catalog_projects (position) WHERE NOT is_deleted;

        CREATE TABLE catalog_project_models (
            id TEXT PRIMARY KEY CHECK (id ~ '^cml_[0-9a-f]{8}$'),
            project_id TEXT NOT NULL REFERENCES catalog_projects(id) ON DELETE RESTRICT,
            slug TEXT NOT NULL CHECK (btrim(slug) NOT IN ('', '*')),
            position BIGINT NULL CHECK (position >= 0),
            name TEXT NOT NULL CHECK (btrim(name) <> ''),
            icon TEXT NOT NULL,
            enabled BOOLEAN NOT NULL DEFAULT TRUE,
            derived_tags TEXT[] NOT NULL DEFAULT '{}'::text[],
            derived_meta JSONB NOT NULL DEFAULT '{}'::jsonb CHECK (jsonb_typeof(derived_meta) = 'object'),
            derived_hooks TEXT[] NOT NULL DEFAULT '{}'::text[],
            is_deleted BOOLEAN NOT NULL DEFAULT FALSE,
            deleted_at TIMESTAMPTZ NULL,
            created_at TIMESTAMPTZ NOT NULL DEFAULT NOW(),
            updated_at TIMESTAMPTZ NOT NULL DEFAULT NOW(),
            CHECK (is_deleted = (deleted_at IS NOT NULL)),
            CHECK (is_deleted = (position IS NULL))
        );
        CREATE UNIQUE INDEX uq_catalog_project_models_slug_active
            ON catalog_project_models (project_id, slug) WHERE NOT is_deleted;
        CREATE UNIQUE INDEX uq_catalog_project_models_pos_active
            ON catalog_project_models (project_id, position) WHERE NOT is_deleted;

        CREATE TABLE catalog_route_rules (
            id TEXT PRIMARY KEY CHECK (id ~ '^rte_[0-9a-f]{8}$'),
            slug TEXT NOT NULL CHECK (btrim(slug) <> ''),
            position BIGINT NULL CHECK (position >= 0),
            name TEXT NOT NULL CHECK (btrim(name) <> ''),
            icon TEXT NOT NULL,
            enabled BOOLEAN NOT NULL DEFAULT TRUE,
            derived_tags TEXT[] NOT NULL DEFAULT '{}'::text[],
            derived_meta JSONB NOT NULL DEFAULT '{}'::jsonb CHECK (jsonb_typeof(derived_meta) = 'object'),
            derived_hooks TEXT[] NOT NULL DEFAULT '{}'::text[],
            is_deleted BOOLEAN NOT NULL DEFAULT FALSE,
            deleted_at TIMESTAMPTZ NULL,
            created_at TIMESTAMPTZ NOT NULL DEFAULT NOW(),
            updated_at TIMESTAMPTZ NOT NULL DEFAULT NOW(),
            CHECK (is_deleted = (deleted_at IS NOT NULL)),
            CHECK (is_deleted = (position IS NULL))
        );
        CREATE UNIQUE INDEX uq_catalog_route_rules_slug_active
            ON catalog_route_rules (slug) WHERE NOT is_deleted;
        CREATE UNIQUE INDEX uq_catalog_route_rules_pos_active
            ON catalog_route_rules (position) WHERE NOT is_deleted;

        CREATE TABLE catalog_scripts (
            id TEXT PRIMARY KEY CHECK (id ~ '^scr_[0-9a-f]{8}$'),
            owner_type TEXT NOT NULL CHECK (owner_type IN ('provider', 'provider_model', 'project', 'project_model', 'route')),
            provider_id TEXT NULL REFERENCES catalog_providers(id) ON DELETE RESTRICT,
            provider_model_id TEXT NULL REFERENCES catalog_provider_models(id) ON DELETE RESTRICT,
            project_id TEXT NULL REFERENCES catalog_projects(id) ON DELETE RESTRICT,
            project_model_id TEXT NULL REFERENCES catalog_project_models(id) ON DELETE RESTRICT,
            route_rule_id TEXT NULL REFERENCES catalog_route_rules(id) ON DELETE RESTRICT,
            slug TEXT NOT NULL CHECK (btrim(slug) <> ''),
            position BIGINT NULL CHECK (position >= 0),
            name TEXT NOT NULL CHECK (btrim(name) <> ''),
            enabled BOOLEAN NOT NULL DEFAULT TRUE,
            code TEXT NOT NULL DEFAULT '',
            derived_tags TEXT[] NOT NULL DEFAULT '{}'::text[],
            derived_meta JSONB NOT NULL DEFAULT '{}'::jsonb CHECK (jsonb_typeof(derived_meta) = 'object'),
            derived_hooks TEXT[] NOT NULL DEFAULT '{}'::text[],
            is_deleted BOOLEAN NOT NULL DEFAULT FALSE,
            deleted_at TIMESTAMPTZ NULL,
            created_at TIMESTAMPTZ NOT NULL DEFAULT NOW(),
            updated_at TIMESTAMPTZ NOT NULL DEFAULT NOW(),
            CHECK (num_nonnulls(provider_id, provider_model_id, project_id, project_model_id, route_rule_id) = 1),
            CHECK (
                (owner_type = 'provider' AND provider_id IS NOT NULL) OR
                (owner_type = 'provider_model' AND provider_model_id IS NOT NULL) OR
                (owner_type = 'project' AND project_id IS NOT NULL) OR
                (owner_type = 'project_model' AND project_model_id IS NOT NULL) OR
                (owner_type = 'route' AND route_rule_id IS NOT NULL)
            ),
            CHECK (is_deleted = (deleted_at IS NOT NULL)),
            CHECK (is_deleted = (position IS NULL))
        );
        CREATE UNIQUE INDEX uq_catalog_scripts_prv_pos ON catalog_scripts (provider_id, position) WHERE provider_id IS NOT NULL AND NOT is_deleted;
        CREATE UNIQUE INDEX uq_catalog_scripts_mdl_pos ON catalog_scripts (provider_model_id, position) WHERE provider_model_id IS NOT NULL AND NOT is_deleted;
        CREATE UNIQUE INDEX uq_catalog_scripts_prj_pos ON catalog_scripts (project_id, position) WHERE project_id IS NOT NULL AND NOT is_deleted;
        CREATE UNIQUE INDEX uq_catalog_scripts_cml_pos ON catalog_scripts (project_model_id, position) WHERE project_model_id IS NOT NULL AND NOT is_deleted;
        CREATE UNIQUE INDEX uq_catalog_scripts_rte_pos ON catalog_scripts (route_rule_id, position) WHERE route_rule_id IS NOT NULL AND NOT is_deleted;
        CREATE UNIQUE INDEX uq_catalog_scripts_prv_slug ON catalog_scripts (provider_id, slug) WHERE provider_id IS NOT NULL AND NOT is_deleted;
        CREATE UNIQUE INDEX uq_catalog_scripts_mdl_slug ON catalog_scripts (provider_model_id, slug) WHERE provider_model_id IS NOT NULL AND NOT is_deleted;
        CREATE UNIQUE INDEX uq_catalog_scripts_prj_slug ON catalog_scripts (project_id, slug) WHERE project_id IS NOT NULL AND NOT is_deleted;
        CREATE UNIQUE INDEX uq_catalog_scripts_cml_slug ON catalog_scripts (project_model_id, slug) WHERE project_model_id IS NOT NULL AND NOT is_deleted;
        CREATE UNIQUE INDEX uq_catalog_scripts_rte_slug ON catalog_scripts (route_rule_id, slug) WHERE route_rule_id IS NOT NULL AND NOT is_deleted;
        CREATE INDEX idx_catalog_scripts_list ON catalog_scripts (is_deleted, owner_type, updated_at DESC);

        CREATE TABLE request_logs (
            id BIGSERIAL PRIMARY KEY,
            request_uid UUID NOT NULL UNIQUE,
            parent_request_uid UUID NULL,
            attempt_index SMALLINT NOT NULL DEFAULT 1,
            created_at TIMESTAMPTZ NOT NULL DEFAULT NOW(),
            project_id TEXT NOT NULL REFERENCES catalog_projects(id) ON DELETE RESTRICT,
            call_model_id TEXT NOT NULL REFERENCES catalog_project_models(id) ON DELETE RESTRICT,
            provider_id TEXT NOT NULL REFERENCES catalog_providers(id) ON DELETE RESTRICT,
            model_id TEXT NOT NULL REFERENCES catalog_provider_models(id) ON DELETE RESTRICT,
            route_rule_id TEXT NULL REFERENCES catalog_route_rules(id) ON DELETE RESTRICT,
            is_stream BOOLEAN NOT NULL DEFAULT FALSE,
            status_code INTEGER NOT NULL,
            upstream_status_code INTEGER,
            upstream_outcome TEXT,
            downstream_status_code INTEGER,
            downstream_outcome TEXT,
            input_tokens BIGINT NOT NULL DEFAULT 0,
            output_tokens BIGINT NOT NULL DEFAULT 0,
            cache_read_tokens BIGINT NOT NULL DEFAULT 0,
            cache_creation_tokens BIGINT NOT NULL DEFAULT 0,
            reasoning_tokens BIGINT NOT NULL DEFAULT 0,
            total_tokens BIGINT NOT NULL DEFAULT 0,
            extra_tokens JSONB NOT NULL DEFAULT '{}'::jsonb,
            ttft_ms DOUBLE PRECISION NOT NULL DEFAULT 0,
            total_duration_ms DOUBLE PRECISION NOT NULL DEFAULT 0,
            generation_duration_ms DOUBLE PRECISION NOT NULL DEFAULT 0,
            decode_tps DOUBLE PRECISION NOT NULL DEFAULT 0,
            e2e_tps DOUBLE PRECISION NOT NULL DEFAULT 0,
            gateway_overhead_ms DOUBLE PRECISION NOT NULL DEFAULT 0,
            routing_ms DOUBLE PRECISION NOT NULL DEFAULT 0,
            attempt_prep_ms DOUBLE PRECISION NOT NULL DEFAULT 0,
            upstream_header_ms DOUBLE PRECISION NOT NULL DEFAULT 0,
            finish_reason VARCHAR(64) NULL,
            reasoning_effort VARCHAR(64) NULL,
            token_source VARCHAR(64) NOT NULL DEFAULT 'upstream_usage',
            script_state JSONB NOT NULL DEFAULT '{}'::jsonb,
            billing_amount NUMERIC,
            billing_currency TEXT,
            billing_status TEXT,
            billing_details JSONB
        );
        CREATE INDEX idx_request_logs_created_at ON request_logs (created_at DESC, id DESC);
        CREATE INDEX idx_request_logs_project_created ON request_logs (project_id, created_at DESC, id DESC);
        CREATE INDEX idx_request_logs_provider_created ON request_logs (provider_id, created_at DESC, id DESC);
        CREATE INDEX idx_request_logs_model_created ON request_logs (model_id, created_at DESC, id DESC);
        CREATE INDEX idx_request_logs_call_model_created ON request_logs (call_model_id, created_at DESC);
        CREATE INDEX idx_request_logs_route_created ON request_logs (route_rule_id, created_at DESC) WHERE route_rule_id IS NOT NULL;
        CREATE INDEX idx_request_logs_parent_attempt ON request_logs (parent_request_uid, attempt_index);
        CREATE INDEX idx_request_logs_errors_created ON request_logs (created_at DESC, id DESC) WHERE status_code >= 400;

        CREATE TABLE request_payloads (
            request_log_id BIGINT PRIMARY KEY REFERENCES request_logs(id) ON DELETE CASCADE,
            error_message TEXT NULL,
            request_headers JSONB NULL,
            request_body JSONB NULL,
            response_body JSONB NULL,
            created_at TIMESTAMPTZ NOT NULL DEFAULT NOW()
        );

        CREATE TABLE daily_model_stats (
            stat_date DATE NOT NULL,
            project_id TEXT NOT NULL REFERENCES catalog_projects(id) ON DELETE RESTRICT,
            provider_id TEXT NOT NULL REFERENCES catalog_providers(id) ON DELETE RESTRICT,
            model_id TEXT NOT NULL REFERENCES catalog_provider_models(id) ON DELETE RESTRICT,
            request_count BIGINT NOT NULL DEFAULT 0,
            success_count BIGINT NOT NULL DEFAULT 0,
            input_tokens BIGINT NOT NULL DEFAULT 0,
            output_tokens BIGINT NOT NULL DEFAULT 0,
            cache_read_tokens BIGINT NOT NULL DEFAULT 0,
            cache_creation_tokens BIGINT NOT NULL DEFAULT 0,
            reasoning_tokens BIGINT NOT NULL DEFAULT 0,
            total_tokens BIGINT NOT NULL DEFAULT 0,
            sum_ttft_ms DOUBLE PRECISION NOT NULL DEFAULT 0,
            sum_generation_duration_ms DOUBLE PRECISION NOT NULL DEFAULT 0,
            updated_at TIMESTAMPTZ NOT NULL DEFAULT NOW(),
            PRIMARY KEY (stat_date, project_id, provider_id, model_id)
        );
        CREATE INDEX idx_daily_model_stats_date ON daily_model_stats (stat_date DESC);
        CREATE INDEX idx_daily_model_stats_project_date ON daily_model_stats (project_id, stat_date DESC);
        CREATE INDEX idx_daily_model_stats_provider_date ON daily_model_stats (provider_id, stat_date DESC);
        CREATE INDEX idx_daily_model_stats_model_date ON daily_model_stats (model_id, stat_date DESC);
    END IF;
END $$;

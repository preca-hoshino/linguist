-- Linguist Dual-Domain Extension: Model + MCP Gateway
-- Adds MCP directory tables (mcp_servers, mcp_tool_overrides, mcp_endpoints, mcp_endpoint_bindings),
-- builtin Linguist Admin MCP seed, capability discovery cache, MCP request logs, daily stats/cost,
-- unified gateway views (daily_gateway_stats_v, daily_gateway_cost_v), MCP health monitoring,
-- and script_execution_logs.domain.

-- 1. MCP Servers (Supply side)
CREATE TABLE catalog_mcp_servers (
    id TEXT PRIMARY KEY CHECK (id ~ '^msv_[0-9a-f]{8}$'),
    slug TEXT NOT NULL CHECK (btrim(slug) <> ''),
    position BIGINT NULL CHECK (position >= 0),
    name TEXT NOT NULL CHECK (btrim(name) <> ''),
    icon TEXT NOT NULL DEFAULT 'plug',
    enabled BOOLEAN NOT NULL DEFAULT TRUE,
    is_system BOOLEAN NOT NULL DEFAULT FALSE,
    transport_type TEXT NOT NULL CHECK (transport_type IN ('streamable_http', 'sse', 'stdio', 'builtin')),
    transport_config JSONB NOT NULL DEFAULT '{}'::jsonb CHECK (jsonb_typeof(transport_config) = 'object'),
    encrypted_credentials BYTEA NULL,
    health_enabled BOOLEAN NOT NULL DEFAULT FALSE,
    health_mode TEXT NOT NULL DEFAULT 'ping' CHECK (health_mode IN ('ping', 'list_tools', 'call_tool')),
    health_tool_name TEXT NULL,
    health_tool_args JSONB NULL,
    derived_tags TEXT[] NOT NULL DEFAULT '{}'::text[],
    derived_meta JSONB NOT NULL DEFAULT '{}'::jsonb CHECK (jsonb_typeof(derived_meta) = 'object'),
    derived_hooks TEXT[] NOT NULL DEFAULT '{}'::text[],
    is_deleted BOOLEAN NOT NULL DEFAULT FALSE,
    deleted_at TIMESTAMPTZ NULL,
    created_at TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    updated_at TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    CHECK (is_deleted = (deleted_at IS NOT NULL)),
    CHECK (is_deleted = (position IS NULL)),
    CHECK (NOT is_system OR NOT is_deleted),
    CHECK ((transport_type = 'builtin') = is_system)
);
CREATE UNIQUE INDEX uq_catalog_mcp_servers_slug_active
    ON catalog_mcp_servers (slug) WHERE NOT is_deleted;
CREATE UNIQUE INDEX uq_catalog_mcp_servers_pos_active
    ON catalog_mcp_servers (position) WHERE NOT is_deleted;

-- Seed built-in Linguist Admin MCP server
INSERT INTO catalog_mcp_servers (
    id, slug, position, name, icon, enabled, is_system, transport_type, transport_config
) VALUES (
    'msv_00000000',
    'linguist-admin',
    0,
    'Linguist 管理端 MCP',
    'terminal',
    TRUE,
    TRUE,
    'builtin',
    '{"builtinKind":"linguist_admin"}'::jsonb
);

-- 2. MCP Tool Overrides (Optional per-tool scripts/overrides)
CREATE TABLE catalog_mcp_tool_overrides (
    id TEXT PRIMARY KEY CHECK (id ~ '^mtl_[0-9a-f]{8}$'),
    mcp_server_id TEXT NOT NULL REFERENCES catalog_mcp_servers(id) ON DELETE RESTRICT,
    slug TEXT NOT NULL CHECK (btrim(slug) <> ''),
    position BIGINT NULL CHECK (position >= 0),
    name TEXT NOT NULL CHECK (btrim(name) <> ''),
    icon TEXT NOT NULL DEFAULT 'wrench',
    enabled BOOLEAN NOT NULL DEFAULT TRUE,
    description TEXT NOT NULL DEFAULT '',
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
CREATE UNIQUE INDEX uq_catalog_mcp_tools_slug_active
    ON catalog_mcp_tool_overrides (mcp_server_id, slug) WHERE NOT is_deleted;
CREATE UNIQUE INDEX uq_catalog_mcp_tools_pos_active
    ON catalog_mcp_tool_overrides (mcp_server_id, position) WHERE NOT is_deleted;

-- 3. MCP Endpoints (Independent downstream HTTP endpoints & API Keys)
CREATE TABLE catalog_mcp_endpoints (
    id TEXT PRIMARY KEY CHECK (id ~ '^mep_[0-9a-f]{8}$'),
    slug TEXT NOT NULL CHECK (slug ~ '^[A-Za-z0-9_-]+$' AND slug NOT IN ('admin', 'health', 'system', 'v1')),
    position BIGINT NULL CHECK (position >= 0),
    name TEXT NOT NULL CHECK (btrim(name) <> ''),
    icon TEXT NOT NULL DEFAULT 'webhook',
    enabled BOOLEAN NOT NULL DEFAULT TRUE,
    api_key TEXT NULL,
    previous_api_key TEXT NULL,
    previous_api_key_expires_at TIMESTAMPTZ NULL,
    allow_query_token BOOLEAN NOT NULL DEFAULT FALSE,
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
CREATE UNIQUE INDEX uq_catalog_mcp_endpoints_slug_active
    ON catalog_mcp_endpoints (slug) WHERE NOT is_deleted;
CREATE UNIQUE INDEX uq_catalog_mcp_endpoints_pos_active
    ON catalog_mcp_endpoints (position) WHERE NOT is_deleted;

-- 4. MCP Endpoint Bindings (1..N direct forwarding mappings)
CREATE TABLE catalog_mcp_endpoint_bindings (
    id TEXT PRIMARY KEY CHECK (id ~ '^meb_[0-9a-f]{8}$'),
    endpoint_id TEXT NOT NULL REFERENCES catalog_mcp_endpoints(id) ON DELETE RESTRICT,
    mcp_server_id TEXT NOT NULL REFERENCES catalog_mcp_servers(id) ON DELETE RESTRICT,
    fallback_server_id TEXT NULL REFERENCES catalog_mcp_servers(id) ON DELETE RESTRICT,
    position BIGINT NOT NULL CHECK (position >= 0),
    enabled BOOLEAN NOT NULL DEFAULT TRUE,
    namespace_prefix TEXT NOT NULL DEFAULT '',
    allow_tools TEXT[] NULL,
    deny_tools TEXT[] NOT NULL DEFAULT '{}'::text[],
    read_only_only BOOLEAN NOT NULL DEFAULT FALSE,
    created_at TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    updated_at TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    CHECK (fallback_server_id IS DISTINCT FROM mcp_server_id)
);
CREATE UNIQUE INDEX uq_catalog_mcp_bindings_server
    ON catalog_mcp_endpoint_bindings (endpoint_id, mcp_server_id);
CREATE UNIQUE INDEX uq_catalog_mcp_bindings_pos
    ON catalog_mcp_endpoint_bindings (endpoint_id, position);

-- 5. Capability Discovery Cache (decoupled from catalog_state.revision)
CREATE TABLE mcp_server_capabilities (
    mcp_server_id TEXT PRIMARY KEY REFERENCES catalog_mcp_servers(id) ON DELETE CASCADE,
    protocol_version TEXT NULL,
    server_info JSONB NULL,
    capabilities JSONB NULL,
    tools_json JSONB NOT NULL DEFAULT '[]'::jsonb,
    resources_json JSONB NOT NULL DEFAULT '[]'::jsonb,
    prompts_json JSONB NOT NULL DEFAULT '[]'::jsonb,
    schema_hash TEXT NOT NULL DEFAULT '',
    synced_at TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    last_error TEXT NULL
);

INSERT INTO mcp_server_capabilities (mcp_server_id, protocol_version, server_info, capabilities, tools_json, schema_hash)
VALUES (
    'msv_00000000',
    '2025-11-25',
    '{"name":"linguist-admin-mcp","version":"0.2.1"}'::jsonb,
    '{"tools":{"listChanged":false}}'::jsonb,
    '[
      {"name":"search","description":"Search Linguist API operations, schemas, and documentation","readOnlyHint":true},
      {"name":"execute","description":"Execute typed operations or sandboxed Code Mode against Linguist","readOnlyHint":false}
    ]'::jsonb,
    'builtin_v1'
);

-- 6. Builtin Admin MCP Settings (sandbox & security details)
CREATE TABLE mcp_admin_settings (
    singleton BOOLEAN PRIMARY KEY DEFAULT TRUE CHECK (singleton),
    enabled BOOLEAN NOT NULL DEFAULT TRUE,
    redact_secrets BOOLEAN NOT NULL DEFAULT TRUE,
    allow_write_operations BOOLEAN NOT NULL DEFAULT TRUE,
    max_concurrency INTEGER NOT NULL DEFAULT 8 CHECK (max_concurrency BETWEEN 1 AND 64),
    cpu_timeout_ms INTEGER NOT NULL DEFAULT 1000 CHECK (cpu_timeout_ms BETWEEN 50 AND 30000),
    wall_timeout_ms INTEGER NOT NULL DEFAULT 15000 CHECK (wall_timeout_ms BETWEEN 500 AND 120000),
    memory_limit_mb INTEGER NOT NULL DEFAULT 64 CHECK (memory_limit_mb BETWEEN 8 AND 512),
    loop_iteration_limit INTEGER NOT NULL DEFAULT 200000 CHECK (loop_iteration_limit >= 1000),
    max_api_calls INTEGER NOT NULL DEFAULT 30 CHECK (max_api_calls BETWEEN 1 AND 500),
    max_output_chars INTEGER NOT NULL DEFAULT 40000 CHECK (max_output_chars BETWEEN 1024 AND 500000),
    updated_at TIMESTAMPTZ NOT NULL DEFAULT NOW()
);
INSERT INTO mcp_admin_settings DEFAULT VALUES;

-- 7. Extend catalog_scripts to support MCP scopes
ALTER TABLE catalog_scripts
    ADD COLUMN mcp_server_id TEXT NULL REFERENCES catalog_mcp_servers(id) ON DELETE RESTRICT,
    ADD COLUMN mcp_tool_id TEXT NULL REFERENCES catalog_mcp_tool_overrides(id) ON DELETE RESTRICT,
    ADD COLUMN mcp_endpoint_id TEXT NULL REFERENCES catalog_mcp_endpoints(id) ON DELETE RESTRICT;

ALTER TABLE catalog_scripts DROP CONSTRAINT IF EXISTS catalog_scripts_owner_type_check;
ALTER TABLE catalog_scripts ADD CONSTRAINT catalog_scripts_owner_type_check
    CHECK (owner_type IN (
        'provider', 'provider_model', 'project', 'project_model', 'route',
        'mcp_server', 'mcp_tool', 'mcp_endpoint'
    ));

ALTER TABLE catalog_scripts DROP CONSTRAINT IF EXISTS catalog_scripts_check;
ALTER TABLE catalog_scripts ADD CONSTRAINT catalog_scripts_check
    CHECK (num_nonnulls(
        provider_id, provider_model_id, project_id, project_model_id, route_rule_id,
        mcp_server_id, mcp_tool_id, mcp_endpoint_id
    ) = 1);

ALTER TABLE catalog_scripts DROP CONSTRAINT IF EXISTS catalog_scripts_check1;
ALTER TABLE catalog_scripts ADD CONSTRAINT catalog_scripts_owner_match_check
    CHECK (
        (owner_type = 'provider' AND provider_id IS NOT NULL) OR
        (owner_type = 'provider_model' AND provider_model_id IS NOT NULL) OR
        (owner_type = 'project' AND project_id IS NOT NULL) OR
        (owner_type = 'project_model' AND project_model_id IS NOT NULL) OR
        (owner_type = 'route' AND route_rule_id IS NOT NULL) OR
        (owner_type = 'mcp_server' AND mcp_server_id IS NOT NULL) OR
        (owner_type = 'mcp_tool' AND mcp_tool_id IS NOT NULL) OR
        (owner_type = 'mcp_endpoint' AND mcp_endpoint_id IS NOT NULL)
    );

CREATE UNIQUE INDEX uq_catalog_scripts_msv_pos ON catalog_scripts (mcp_server_id, position) WHERE mcp_server_id IS NOT NULL AND NOT is_deleted;
CREATE UNIQUE INDEX uq_catalog_scripts_mtl_pos ON catalog_scripts (mcp_tool_id, position) WHERE mcp_tool_id IS NOT NULL AND NOT is_deleted;
CREATE UNIQUE INDEX uq_catalog_scripts_mep_pos ON catalog_scripts (mcp_endpoint_id, position) WHERE mcp_endpoint_id IS NOT NULL AND NOT is_deleted;
CREATE UNIQUE INDEX uq_catalog_scripts_msv_slug ON catalog_scripts (mcp_server_id, slug) WHERE mcp_server_id IS NOT NULL AND NOT is_deleted;
CREATE UNIQUE INDEX uq_catalog_scripts_mtl_slug ON catalog_scripts (mcp_tool_id, slug) WHERE mcp_tool_id IS NOT NULL AND NOT is_deleted;
CREATE UNIQUE INDEX uq_catalog_scripts_mep_slug ON catalog_scripts (mcp_endpoint_id, slug) WHERE mcp_endpoint_id IS NOT NULL AND NOT is_deleted;

-- 8. MCP Request Logs & Payloads
CREATE TABLE mcp_request_logs (
    id BIGSERIAL PRIMARY KEY,
    request_uid UUID NOT NULL UNIQUE,
    parent_request_uid UUID NULL,
    attempt_index SMALLINT NOT NULL DEFAULT 1,
    is_fallback BOOLEAN NOT NULL DEFAULT FALSE,
    created_at TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    mcp_endpoint_id TEXT NULL REFERENCES catalog_mcp_endpoints(id) ON DELETE RESTRICT,
    mcp_server_id TEXT NOT NULL REFERENCES catalog_mcp_servers(id) ON DELETE RESTRICT,
    mcp_tool_id TEXT NULL REFERENCES catalog_mcp_tool_overrides(id) ON DELETE RESTRICT,
    call_kind TEXT NOT NULL CHECK (call_kind IN ('business', 'protocol', 'probe')),
    transport_type TEXT NOT NULL CHECK (transport_type IN ('streamable_http', 'sse', 'stdio', 'builtin')),
    is_stream BOOLEAN NOT NULL DEFAULT FALSE,
    mcp_session_id TEXT NULL,
    protocol_version TEXT NULL,
    jsonrpc_id TEXT NULL,
    rpc_method TEXT NOT NULL,
    tool_name TEXT NULL,
    upstream_tool_name TEXT NULL,
    resource_uri TEXT NULL,
    prompt_name TEXT NULL,
    status_code INTEGER NOT NULL,
    upstream_status_code INTEGER NULL,
    rpc_error_code INTEGER NULL,
    tool_is_error BOOLEAN NOT NULL DEFAULT FALSE,
    error_layer TEXT NULL CHECK (error_layer IN ('transport', 'jsonrpc', 'tool', 'gateway')),
    upstream_outcome TEXT NULL,
    downstream_status_code INTEGER NULL,
    downstream_outcome TEXT NULL,
    request_bytes BIGINT NOT NULL DEFAULT 0,
    response_bytes BIGINT NOT NULL DEFAULT 0,
    stream_event_count INTEGER NOT NULL DEFAULT 0,
    total_duration_ms DOUBLE PRECISION NOT NULL DEFAULT 0,
    gateway_overhead_ms DOUBLE PRECISION NOT NULL DEFAULT 0,
    binding_ms DOUBLE PRECISION NOT NULL DEFAULT 0,
    attempt_prep_ms DOUBLE PRECISION NOT NULL DEFAULT 0,
    session_init_ms DOUBLE PRECISION NOT NULL DEFAULT 0,
    upstream_first_byte_ms DOUBLE PRECISION NOT NULL DEFAULT 0,
    script_state JSONB NOT NULL DEFAULT '{}'::jsonb,
    billing_amount NUMERIC NULL,
    billing_currency TEXT NULL,
    billing_status TEXT NULL,
    billing_details JSONB NULL
);

CREATE INDEX idx_mcp_request_logs_created_at ON mcp_request_logs (created_at DESC, id DESC);
CREATE INDEX idx_mcp_request_logs_endpoint_created ON mcp_request_logs (mcp_endpoint_id, created_at DESC, id DESC) WHERE mcp_endpoint_id IS NOT NULL;
CREATE INDEX idx_mcp_request_logs_server_created ON mcp_request_logs (mcp_server_id, created_at DESC, id DESC);
CREATE INDEX idx_mcp_request_logs_tool_created ON mcp_request_logs (mcp_server_id, upstream_tool_name, created_at DESC) WHERE upstream_tool_name IS NOT NULL;
CREATE INDEX idx_mcp_request_logs_kind_created ON mcp_request_logs (call_kind, created_at DESC, id DESC);
CREATE INDEX idx_mcp_request_logs_parent_attempt ON mcp_request_logs (parent_request_uid, attempt_index);
CREATE INDEX idx_mcp_request_logs_errors ON mcp_request_logs (created_at DESC, id DESC) WHERE error_layer IS NOT NULL;
CREATE INDEX idx_mcp_request_logs_probe_history ON mcp_request_logs (mcp_server_id, created_at DESC) WHERE mcp_endpoint_id IS NULL;

CREATE VIEW business_mcp_request_logs AS
    SELECT * FROM mcp_request_logs WHERE mcp_endpoint_id IS NOT NULL AND call_kind = 'business';

CREATE TABLE mcp_request_payloads (
    request_log_id BIGINT PRIMARY KEY REFERENCES mcp_request_logs(id) ON DELETE CASCADE,
    error_message TEXT NULL,
    request_headers JSONB NULL,
    request_body JSONB NULL,
    response_body JSONB NULL,
    stderr_excerpt TEXT NULL,
    truncated BOOLEAN NOT NULL DEFAULT FALSE,
    created_at TIMESTAMPTZ NOT NULL DEFAULT NOW()
);

CREATE TABLE mcp_endpoint_outcomes (
    request_uid UUID PRIMARY KEY,
    mcp_endpoint_id TEXT NOT NULL REFERENCES catalog_mcp_endpoints(id) ON DELETE RESTRICT,
    created_at TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    outcome TEXT NOT NULL
);
CREATE INDEX idx_mcp_endpoint_outcomes_recent ON mcp_endpoint_outcomes (mcp_endpoint_id, created_at DESC);

-- 9. Daily MCP Stats & Dual-Domain Cost Stats + Unified Views
CREATE TABLE daily_mcp_stats (
    stat_date DATE NOT NULL,
    mcp_endpoint_id TEXT NOT NULL REFERENCES catalog_mcp_endpoints(id) ON DELETE RESTRICT,
    mcp_server_id TEXT NOT NULL REFERENCES catalog_mcp_servers(id) ON DELETE RESTRICT,
    tool_name TEXT NOT NULL DEFAULT '',
    call_count BIGINT NOT NULL DEFAULT 0,
    success_count BIGINT NOT NULL DEFAULT 0,
    transport_error_count BIGINT NOT NULL DEFAULT 0,
    rpc_error_count BIGINT NOT NULL DEFAULT 0,
    tool_error_count BIGINT NOT NULL DEFAULT 0,
    request_bytes BIGINT NOT NULL DEFAULT 0,
    response_bytes BIGINT NOT NULL DEFAULT 0,
    sum_duration_ms DOUBLE PRECISION NOT NULL DEFAULT 0,
    sum_session_init_ms DOUBLE PRECISION NOT NULL DEFAULT 0,
    updated_at TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    PRIMARY KEY (stat_date, mcp_endpoint_id, mcp_server_id, tool_name)
);
CREATE INDEX idx_daily_mcp_stats_date ON daily_mcp_stats (stat_date DESC);
CREATE INDEX idx_daily_mcp_stats_endpoint_date ON daily_mcp_stats (mcp_endpoint_id, stat_date DESC);
CREATE INDEX idx_daily_mcp_stats_server_date ON daily_mcp_stats (mcp_server_id, stat_date DESC);

CREATE TABLE daily_model_cost_stats (
    stat_date DATE NOT NULL,
    project_id TEXT NOT NULL REFERENCES catalog_projects(id) ON DELETE RESTRICT,
    currency TEXT NOT NULL,
    total_amount NUMERIC NOT NULL DEFAULT 0,
    priced_count BIGINT NOT NULL DEFAULT 0,
    unpriced_count BIGINT NOT NULL DEFAULT 0,
    updated_at TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    PRIMARY KEY (stat_date, project_id, currency)
);

CREATE TABLE daily_mcp_cost_stats (
    stat_date DATE NOT NULL,
    mcp_endpoint_id TEXT NOT NULL REFERENCES catalog_mcp_endpoints(id) ON DELETE RESTRICT,
    currency TEXT NOT NULL,
    total_amount NUMERIC NOT NULL DEFAULT 0,
    priced_count BIGINT NOT NULL DEFAULT 0,
    unpriced_count BIGINT NOT NULL DEFAULT 0,
    updated_at TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    PRIMARY KEY (stat_date, mcp_endpoint_id, currency)
);

CREATE VIEW daily_gateway_stats_v AS
    SELECT
        stat_date,
        'model'::text AS domain,
        project_id AS consumer_id,
        provider_id AS supply_id,
        request_count,
        success_count,
        (request_count - success_count) AS error_count,
        sum_generation_duration_ms AS sum_duration_ms
    FROM daily_model_stats
    UNION ALL
    SELECT
        stat_date,
        'mcp'::text AS domain,
        mcp_endpoint_id AS consumer_id,
        mcp_server_id AS supply_id,
        call_count AS request_count,
        success_count,
        (call_count - success_count) AS error_count,
        sum_duration_ms
    FROM daily_mcp_stats;

CREATE VIEW daily_gateway_cost_v AS
    SELECT
        stat_date,
        'model'::text AS domain,
        project_id AS consumer_id,
        currency,
        total_amount,
        priced_count,
        unpriced_count
    FROM daily_model_cost_stats
    UNION ALL
    SELECT
        stat_date,
        'mcp'::text AS domain,
        mcp_endpoint_id AS consumer_id,
        currency,
        total_amount,
        priced_count,
        unpriced_count
    FROM daily_mcp_cost_stats;

-- 10. MCP Health Monitoring
CREATE TABLE mcp_health_settings (
    singleton BOOLEAN PRIMARY KEY DEFAULT TRUE CHECK (singleton),
    enabled BOOLEAN NOT NULL DEFAULT FALSE,
    interval_secs INTEGER NOT NULL DEFAULT 300 CHECK (interval_secs BETWEEN 60 AND 3600),
    degraded_ms INTEGER NOT NULL DEFAULT 3000 CHECK (degraded_ms > 0),
    timeout_ms INTEGER NOT NULL DEFAULT 15000 CHECK (timeout_ms > degraded_ms AND timeout_ms <= 120000)
);
INSERT INTO mcp_health_settings DEFAULT VALUES;

CREATE TABLE mcp_server_health (
    mcp_server_id TEXT PRIMARY KEY REFERENCES catalog_mcp_servers(id) ON DELETE CASCADE,
    next_at TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    lease UUID NULL,
    lease_until TIMESTAMPTZ NULL,
    suspended_at TIMESTAMPTZ NULL,
    reason TEXT NULL,
    script_id TEXT NULL,
    script_name TEXT NULL,
    snapshot JSONB NOT NULL DEFAULT '{}'::jsonb
);
CREATE INDEX idx_mcp_server_health_due ON mcp_server_health (next_at);

-- 11. Extend script_execution_logs with domain
ALTER TABLE script_execution_logs
    ADD COLUMN domain TEXT NOT NULL DEFAULT 'model' CHECK (domain IN ('model', 'mcp'));
CREATE INDEX idx_script_execution_logs_domain_time
    ON script_execution_logs (domain, started_at DESC, invocation_id DESC);

-- Synthetic MCP evaluation dataset. Run only after migrations in a fresh, disposable
-- database named `linguist_mcp_bench` (or another name ending in `_mcp_bench`).
-- This guard deliberately refuses other database names or non-empty benchmark tables.
BEGIN;

DO $$
BEGIN
    IF current_database() !~ '(^|_)mcp_bench$' THEN
        RAISE EXCEPTION 'refusing MCP fixture outside a dedicated *_mcp_bench database';
    END IF;
    IF EXISTS (SELECT 1 FROM catalog_providers)
       OR EXISTS (SELECT 1 FROM catalog_provider_models)
       OR EXISTS (SELECT 1 FROM catalog_projects)
       OR EXISTS (SELECT 1 FROM catalog_project_models)
       OR EXISTS (SELECT 1 FROM catalog_route_rules)
       OR EXISTS (SELECT 1 FROM catalog_scripts)
       OR EXISTS (SELECT 1 FROM request_logs)
       OR EXISTS (SELECT 1 FROM daily_model_stats) THEN
        RAISE EXCEPTION 'MCP fixture requires an empty disposable database';
    END IF;
END;
$$;

INSERT INTO catalog_providers (id, slug, position, name, icon, enabled)
VALUES
    ('prv_00000001', 'Deep-Blue', 0, 'Deep Blue Provider', '', TRUE),
    ('prv_00000002', 'nimbus-east', 1, 'Nimbus East', '', TRUE),
    ('prv_00000003', 'nimbus-west', 2, 'Nimbus West', '', TRUE);

INSERT INTO catalog_provider_models (id, provider_id, slug, position, name, icon, enabled)
VALUES
    ('mdl_00000001', 'prv_00000001', 'deep-blue-chat', 0, 'Deep Blue Chat', '', TRUE),
    ('mdl_00000002', 'prv_00000002', 'nimbus-chat', 0, 'Nimbus', '', TRUE),
    ('mdl_00000003', 'prv_00000003', 'nimbus-chat', 0, 'Nimbus', '', TRUE);

INSERT INTO catalog_projects (id, slug, position, name, icon, enabled, api_key)
VALUES
    ('prj_00000001', 'mcp-bench', 0, 'MCP Benchmark Project', '', TRUE, 'synthetic-benchmark-key-not-a-secret'),
    ('prj_00000002', 'mcp-empty', 1, 'MCP Empty Project', '', TRUE, 'synthetic-empty-project-key-not-a-secret'),
    ('prj_00000003', 'mcp-date-boundary', 2, 'MCP Date Boundary Project', '', TRUE, 'synthetic-date-boundary-key-not-a-secret');

INSERT INTO catalog_project_models (id, project_id, slug, position, name, icon, enabled)
VALUES
    ('cml_00000001', 'prj_00000001', 'default', 0, 'Benchmark Default', '', TRUE),
    ('cml_00000002', 'prj_00000003', 'date-boundary', 0, 'Date Boundary', '', TRUE);

-- Relative rows keep recent-window tasks useful regardless of the date the
-- disposable fixture is reset. The two date-filter rows intentionally stay fixed.
INSERT INTO request_logs (
    request_uid, parent_request_uid, attempt_index, created_at,
    project_id, call_model_id, provider_id, model_id, is_stream, status_code,
    upstream_status_code, upstream_outcome, downstream_status_code, downstream_outcome,
    input_tokens, output_tokens, cache_read_tokens, cache_read_reported, total_tokens,
    token_source, billing_amount, billing_currency, billing_status,
    first_token_observed, ttft_ms, total_duration_ms
)
VALUES
    (
        '10000000-0000-4000-8000-000000000001', NULL, 1, NOW() - INTERVAL '1 hour',
        'prj_00000001', 'cml_00000001', 'prv_00000001', 'mdl_00000001', TRUE, 200,
        200, 'stream_error', 200, 'disconnected',
        90, 12, 0, NULL, 102, 'upstream_usage', NULL, NULL, 'unpriced',
        TRUE, 320, 1400
    ),
    (
        '10000000-0000-4000-8000-000000000002', NULL, 1, NOW() - INTERVAL '2 hours',
        'prj_00000001', 'cml_00000001', 'prv_00000001', 'mdl_00000001', FALSE, 200,
        200, 'success', 200, 'delivered',
        128, 32, 0, TRUE, 160, 'upstream_usage', 0.0100, 'USD', 'priced',
        FALSE, 0, 900
    ),
    (
        '10000000-0000-4000-8000-000000000003', NULL, 1, NOW() - INTERVAL '3 hours',
        'prj_00000001', 'cml_00000001', 'prv_00000001', 'mdl_00000001', FALSE, 200,
        200, 'success', 200, 'delivered',
        64, 16, 0, NULL, 80, 'upstream_usage', NULL, NULL, 'unpriced',
        NULL, 0, 700
    ),
    (
        '10000000-0000-4000-8000-000000000004', NULL, 1, NOW() - INTERVAL '4 hours',
        'prj_00000001', 'cml_00000001', 'prv_00000001', 'mdl_00000001', FALSE, 429,
        429, 'http_error', 429, 'fallback_retry',
        110, 0, 0, FALSE, 110, 'upstream_usage', 0.0100, 'USD', 'priced',
        FALSE, 0, 180
    ),
    (
        '10000000-0000-4000-8000-000000000005', '10000000-0000-4000-8000-000000000004', 2,
        NOW() - INTERVAL '239 minutes',
        'prj_00000001', 'cml_00000001', 'prv_00000001', 'mdl_00000001', FALSE, 200,
        200, 'success', 200, 'delivered',
        110, 40, 8, TRUE, 150, 'upstream_usage', 0.0200, 'EUR', 'priced',
        TRUE, 240, 1100
    ),
    (
        '10000000-0000-4000-8000-000000000006', NULL, 1, NOW() - INTERVAL '5 hours',
        'prj_00000001', 'cml_00000001', 'prv_00000001', 'mdl_00000001', FALSE, 200,
        200, 'success', 200, 'delivered',
        150, 25, 12, TRUE, 175, 'upstream_usage', NULL, NULL, 'unpriced',
        TRUE, 180, 950
    ),
    (
        '10000000-0000-4000-8000-000000000007', NULL, 1, TIMESTAMPTZ '2026-12-02 23:59:59.999+00',
        'prj_00000003', 'cml_00000002', 'prv_00000001', 'mdl_00000001', FALSE, 200,
        200, 'success', 200, 'delivered',
        32, 8, 0, TRUE, 40, 'upstream_usage', NULL, NULL, 'unpriced',
        TRUE, 160, 500
    ),
    (
        '10000000-0000-4000-8000-000000000008', NULL, 1, TIMESTAMPTZ '2026-12-03 00:00:00+00',
        'prj_00000003', 'cml_00000002', 'prv_00000001', 'mdl_00000001', FALSE, 200,
        200, 'success', 200, 'delivered',
        40, 10, 0, FALSE, 50, 'upstream_usage', NULL, NULL, 'unpriced',
        TRUE, 170, 600
    ),
    (
        '10000000-0000-4000-8000-000000000009', NULL, 1, TIMESTAMPTZ '2026-12-05 23:59:59.999+00',
        'prj_00000003', 'cml_00000002', 'prv_00000001', 'mdl_00000001', FALSE, 200,
        200, 'success', 200, 'delivered',
        48, 12, 0, FALSE, 60, 'upstream_usage', NULL, NULL, 'unpriced',
        TRUE, 190, 650
    ),
    (
        '10000000-0000-4000-8000-000000000010', NULL, 1, TIMESTAMPTZ '2026-12-06 00:00:00+00',
        'prj_00000003', 'cml_00000002', 'prv_00000001', 'mdl_00000001', FALSE, 200,
        200, 'success', 200, 'delivered',
        56, 14, 0, FALSE, 70, 'upstream_usage', NULL, NULL, 'unpriced',
        TRUE, 200, 700
    );

-- Overview and top-model views read daily aggregates rather than raw request rows.
-- Aggregate by UTC calendar day so a reset near midnight remains reproducible.
INSERT INTO daily_model_stats (
    stat_date, project_id, provider_id, model_id,
    request_count, success_count, input_tokens, output_tokens,
    cache_read_tokens, total_tokens, sum_ttft_ms, sum_generation_duration_ms
)
SELECT
    (created_at AT TIME ZONE 'UTC')::date,
    project_id,
    provider_id,
    model_id,
    COUNT(*)::BIGINT,
    COUNT(*) FILTER (WHERE status_code >= 200 AND status_code < 300)::BIGINT,
    SUM(input_tokens)::BIGINT,
    SUM(output_tokens)::BIGINT,
    SUM(cache_read_tokens)::BIGINT,
    SUM(total_tokens)::BIGINT,
    SUM(ttft_ms),
    SUM(generation_duration_ms)
FROM request_logs
WHERE (created_at AT TIME ZONE 'UTC')::date >= (NOW() AT TIME ZONE 'UTC')::date - 6
GROUP BY (created_at AT TIME ZONE 'UTC')::date, project_id, provider_id, model_id;

COMMIT;

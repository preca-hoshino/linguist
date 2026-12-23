-- Multi-model observability isolation and chat-only health check enforcement.
-- 1. Rebuild business_request_logs view so model_type and route_reason are exposed.
-- 2. Add daily_model_stats.ttft_count so non-chat requests (ttft_ms = 0) never dilute avg_ttft_ms.
-- 3. Restrict provider health probes strictly to enabled chat models (trigger + existing row cleanup).

CREATE OR REPLACE VIEW business_request_logs AS
SELECT * FROM request_logs WHERE project_id IS NOT NULL;

ALTER TABLE daily_model_stats
    ADD COLUMN IF NOT EXISTS ttft_count BIGINT NOT NULL DEFAULT 0;

UPDATE daily_model_stats d
SET ttft_count = LEAST(sub.cnt, d.request_count)
FROM (
    SELECT
        (created_at AT TIME ZONE 'UTC')::date AS stat_date,
        model_type,
        project_id,
        provider_id,
        model_id,
        COUNT(*) FILTER (
            WHERE first_token_observed IS TRUE OR (model_type = 'chat' AND ttft_ms > 0)
        )::BIGINT AS cnt
    FROM request_logs
    WHERE project_id IS NOT NULL
    GROUP BY 1, 2, 3, 4, 5
) sub
WHERE d.stat_date = sub.stat_date
  AND d.model_type = sub.model_type
  AND d.project_id = sub.project_id
  AND d.provider_id = sub.provider_id
  AND d.model_id = sub.model_id
  AND d.ttft_count = 0;

-- Fallback for historical chat rows whose UTC date differs from local stat_date.
UPDATE daily_model_stats
SET ttft_count = request_count
WHERE model_type = 'chat'
  AND ttft_count = 0
  AND sum_ttft_ms > 0;

-- Disable and clear any existing provider health probe pointing to a non-chat model.
UPDATE catalog_providers p
SET health_enabled = FALSE,
    health_model_id = NULL
FROM catalog_provider_models m
WHERE p.health_model_id = m.id
  AND m.model_type <> 'chat';

-- Keep clear_health_model() aligned with chat-only health probes.
CREATE OR REPLACE FUNCTION clear_health_model() RETURNS trigger LANGUAGE plpgsql AS $$
BEGIN
    IF NEW.is_deleted OR NEW.provider_id <> OLD.provider_id OR NEW.model_type <> 'chat' THEN
        UPDATE catalog_providers
        SET health_enabled = FALSE,
            health_model_id = NULL
        WHERE health_model_id = NEW.id;
    ELSIF NOT NEW.enabled THEN
        UPDATE catalog_providers
        SET health_enabled = FALSE
        WHERE health_model_id = NEW.id AND health_enabled;
    END IF;
    RETURN NEW;
END $$;

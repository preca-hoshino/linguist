-- Configuration belongs to the catalog. Probe observations and leases never bump its revision.
ALTER TABLE catalog_providers
    ADD COLUMN health_enabled boolean NOT NULL DEFAULT false,
    ADD COLUMN health_model_id text REFERENCES catalog_provider_models(id),
    ADD CHECK (NOT health_enabled OR health_model_id IS NOT NULL);
CREATE TABLE health_settings (
    singleton boolean PRIMARY KEY DEFAULT true CHECK (singleton),
    enabled boolean NOT NULL DEFAULT false,
    interval_secs integer NOT NULL DEFAULT 300 CHECK (interval_secs BETWEEN 60 AND 3600),
    degraded_ms integer NOT NULL DEFAULT 5000 CHECK (degraded_ms > 0),
    timeout_ms integer NOT NULL DEFAULT 15000 CHECK (timeout_ms > degraded_ms AND timeout_ms <= 120000),
    prompt text NOT NULL DEFAULT '直接回答1+1是多少，只输出数字，不要解释。',
    expected text NOT NULL DEFAULT '2'
);
INSERT INTO health_settings DEFAULT VALUES;
CREATE TABLE provider_health (
    provider_id text PRIMARY KEY REFERENCES catalog_providers(id),
    next_at timestamptz NOT NULL DEFAULT now(),
    lease uuid,
    lease_until timestamptz,
    suspended_at timestamptz,
    reason text,
    script_id text,
    script_name text,
    snapshot jsonb NOT NULL DEFAULT '{}'
);
CREATE INDEX provider_health_due ON provider_health(next_at);

-- Invalidate outstanding decisions when the target, policy owner or manual switch changes.
CREATE FUNCTION sync_health_target() RETURNS trigger LANGUAGE plpgsql AS $$
BEGIN
    IF NOT NEW.enabled OR NEW.is_deleted OR NOT NEW.health_enabled THEN
        DELETE FROM provider_health WHERE provider_id=NEW.id;
    ELSIF NEW.health_model_id IS DISTINCT FROM OLD.health_model_id OR NEW.enabled <> OLD.enabled
       OR NEW.health_enabled <> OLD.health_enabled OR NEW.derived_hooks <> OLD.derived_hooks THEN
        DELETE FROM provider_health WHERE provider_id=NEW.id;
        INSERT INTO provider_health(provider_id,next_at) VALUES(NEW.id,now()+random()*interval '10 seconds');
    END IF;
    RETURN NEW;
END $$;
CREATE TRIGGER sync_health_target AFTER UPDATE ON catalog_providers FOR EACH ROW EXECUTE FUNCTION sync_health_target();
CREATE FUNCTION clear_health_model() RETURNS trigger LANGUAGE plpgsql AS $$
BEGIN
    IF NEW.is_deleted OR NEW.provider_id <> OLD.provider_id THEN
        UPDATE catalog_providers SET health_enabled=false, health_model_id=NULL WHERE health_model_id=NEW.id;
    ELSIF NOT NEW.enabled THEN
        UPDATE catalog_providers SET health_enabled=false WHERE health_model_id=NEW.id AND health_enabled;
    END IF;
    RETURN NEW;
END $$;
CREATE TRIGGER clear_health_model AFTER UPDATE ON catalog_provider_models FOR EACH ROW EXECUTE FUNCTION clear_health_model();

-- A system call has no project or call model. Keep provider and model foreign keys intact.
ALTER TABLE request_logs ALTER COLUMN project_id DROP NOT NULL, ALTER COLUMN call_model_id DROP NOT NULL,
    ADD CHECK ((project_id IS NULL) = (call_model_id IS NULL));
CREATE INDEX request_logs_probe_history ON request_logs(provider_id, created_at DESC) WHERE project_id IS NULL;
CREATE VIEW business_request_logs AS SELECT * FROM request_logs WHERE project_id IS NOT NULL;
ALTER TABLE script_execution_logs ADD COLUMN decision text;

-- Terminal outcomes not represented by an upstream attempt (local responses, routing errors, cancellations).
CREATE TABLE project_outcomes (
    request_uid uuid PRIMARY KEY, project_id text NOT NULL REFERENCES catalog_projects(id),
    created_at timestamptz NOT NULL DEFAULT now(), outcome text NOT NULL
);
CREATE INDEX project_outcomes_recent ON project_outcomes(project_id,created_at);

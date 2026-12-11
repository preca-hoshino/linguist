-- Independent, bounded-retention metadata for actual script hook invocations.
-- No source code, credentials, request bodies or response payloads are stored.
CREATE TABLE script_execution_logs (
    invocation_id UUID PRIMARY KEY,
    started_at TIMESTAMPTZ NOT NULL,
    completed_at TIMESTAMPTZ NOT NULL,
    status TEXT NOT NULL CHECK (status IN ('completed', 'failed')),
    duration_ms DOUBLE PRECISION,
    script_id TEXT NOT NULL,
    script_name TEXT NOT NULL,
    script_slug TEXT NOT NULL,
    owner_type TEXT NOT NULL,
    owner_id TEXT NOT NULL,
    owner_name TEXT NOT NULL,
    owner_slug TEXT NOT NULL,
    owner_icon TEXT NOT NULL,
    parent_id TEXT,
    parent_name TEXT,
    parent_slug TEXT,
    parent_icon TEXT,
    hook TEXT NOT NULL,
    request_uid UUID,
    error_category TEXT,
    error_message TEXT
);
CREATE INDEX script_execution_logs_time_idx ON script_execution_logs (started_at DESC, invocation_id DESC);
CREATE INDEX script_execution_logs_status_time_idx ON script_execution_logs (status, started_at DESC);
CREATE INDEX script_execution_logs_script_time_idx ON script_execution_logs (script_id, started_at DESC);

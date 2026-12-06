-- Add upstream and downstream outcome columns to request_logs without altering historical rows.
ALTER TABLE request_logs
    ADD COLUMN IF NOT EXISTS upstream_status_code INTEGER,
    ADD COLUMN IF NOT EXISTS upstream_outcome TEXT,
    ADD COLUMN IF NOT EXISTS downstream_status_code INTEGER,
    ADD COLUMN IF NOT EXISTS downstream_outcome TEXT;

-- NULL preserves the unknown state of older telemetry; TRUE means a cache-read
-- counter was explicitly reported by the upstream or overridden by a script.
ALTER TABLE request_logs ADD COLUMN cache_read_reported BOOLEAN;

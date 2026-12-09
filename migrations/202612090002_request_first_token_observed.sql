-- NULL means historical data did not record whether a first token was actually seen.
ALTER TABLE request_logs ADD COLUMN first_token_observed BOOLEAN;

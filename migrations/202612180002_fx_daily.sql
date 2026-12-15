-- Daily published reference rates; amounts remain in their original billing currency.
CREATE TABLE billing_fx_daily (
    source TEXT NOT NULL,
    rate_date DATE NOT NULL,
    base_currency CHAR(3) NOT NULL,
    quote_currency CHAR(3) NOT NULL,
    rate NUMERIC NOT NULL CHECK (rate > 0),
    fetched_at TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    PRIMARY KEY (source, rate_date, base_currency, quote_currency)
);
CREATE INDEX billing_fx_daily_pair_date ON billing_fx_daily (base_currency, quote_currency, rate_date DESC);

-- What the servers cost (decision 0038). Additive: two new tables, no row is touched.
CREATE TABLE cloud_fixed_prices (
    organization_id UUID NOT NULL REFERENCES organizations(id) ON DELETE CASCADE,
    name TEXT NOT NULL,
    monthly_cents BIGINT NOT NULL CHECK (monthly_cents >= 0),
    currency TEXT NOT NULL CHECK (currency ~ '^[A-Z]{3}$'),
    entered_at TIMESTAMPTZ NOT NULL DEFAULT now(),
    PRIMARY KEY (organization_id, name)
);

-- The table Google writes the bill in, and the last thing read from it.
CREATE TABLE cloud_billing_exports (
    organization_id UUID PRIMARY KEY REFERENCES organizations(id) ON DELETE CASCADE,
    export_table TEXT NOT NULL,
    reading JSONB,
    read_at TIMESTAMPTZ,
    tried_at TIMESTAMPTZ,
    problem TEXT
);

-- A credit that Kepler does not let run out (decision 0050). Additive: two new tables, no row is touched.
CREATE TABLE cloud_limits (
    organization_id UUID PRIMARY KEY REFERENCES organizations(id) ON DELETE CASCADE,
    -- What was left when a person wrote it; the count starts from there.
    credit_cents BIGINT NOT NULL CHECK (credit_cents > 0),
    -- Everything stops when this much is left.
    keep_cents BIGINT NOT NULL CHECK (keep_cents >= 0),
    currency TEXT NOT NULL,
    set_at TIMESTAMPTZ NOT NULL DEFAULT now(),
    -- The last time Google was asked and answered.
    checked_at TIMESTAMPTZ,
    tried_at TIMESTAMPTZ,
    reached_at TIMESTAMPTZ,
    -- When the warning was written: until then it is tried again.
    told_at TIMESTAMPTZ,
    problem TEXT,
    CHECK (keep_cents < credit_cents)
);

-- What each machine made by Kepler costs, counted by us.
CREATE TABLE cloud_meters (
    id UUID PRIMARY KEY DEFAULT gen_random_uuid(),
    organization_id UUID NOT NULL REFERENCES organizations(id) ON DELETE CASCADE,
    project TEXT NOT NULL,
    zone TEXT NOT NULL,
    name TEXT NOT NULL,
    -- With the disk, and the disk by itself: a stopped machine goes on paying for it.
    hourly DOUBLE PRECISION NOT NULL CHECK (hourly >= 0),
    disk_hourly DOUBLE PRECISION NOT NULL CHECK (disk_hourly >= 0),
    stop_after_hours INT NOT NULL CHECK (stop_after_hours > 0),
    running BOOLEAN NOT NULL,
    stops_at TIMESTAMPTZ NOT NULL,
    spent DOUBLE PRECISION NOT NULL DEFAULT 0,
    counted_to TIMESTAMPTZ NOT NULL,
    -- When it was last asked for: Google can take minutes to list it.
    asked_at TIMESTAMPTZ NOT NULL,
    gone_at TIMESTAMPTZ
);
CREATE UNIQUE INDEX cloud_meters_one ON cloud_meters (organization_id, project, zone, name) WHERE gone_at IS NULL;

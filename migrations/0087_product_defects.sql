-- The faults a product found in itself, taken by Kepler (decision 0046). Additive: three new tables.
CREATE TABLE product_defect_sources (
    project_id UUID PRIMARY KEY REFERENCES projects(id) ON DELETE CASCADE,
    organization_id UUID NOT NULL REFERENCES organizations(id) ON DELETE CASCADE,
    address TEXT NOT NULL,
    -- The name of the variable. The value is never stored.
    key_variable TEXT NOT NULL CHECK (key_variable LIKE 'KEPLER\_DEFECTS\_KEY%'),
    enabled BOOLEAN NOT NULL DEFAULT false,
    launches_per_day INT NOT NULL DEFAULT 3 CHECK (launches_per_day BETWEEN 1 AND 20),
    asked_at TIMESTAMPTZ,
    problem TEXT
);

CREATE TABLE product_defects (
    id UUID PRIMARY KEY DEFAULT gen_random_uuid(),
    organization_id UUID NOT NULL REFERENCES organizations(id) ON DELETE CASCADE,
    project_id UUID NOT NULL REFERENCES projects(id) ON DELETE CASCADE,
    -- What the product calls it.
    defect_id UUID NOT NULL,
    kind TEXT NOT NULL,
    subject TEXT NOT NULL,
    error_code TEXT NOT NULL,
    version TEXT NOT NULL,
    times BIGINT NOT NULL,
    since TIMESTAMPTZ,
    state TEXT NOT NULL CHECK (state IN
        ('new', 'person', 'planning', 'working', 'saved', 'repaired', 'released', 'lost', 'gone')),
    reason TEXT,
    -- A person said to work on it, whatever its kind.
    allowed BOOLEAN NOT NULL DEFAULT false,
    run_id UUID REFERENCES runs(id) ON DELETE SET NULL,
    commit_id TEXT,
    started_at TIMESTAMPTZ,
    taken_until TIMESTAMPTZ,
    -- What the product has not been told yet, and when to try.
    owes TEXT CHECK (owes IN ('released_back', 'repaired')),
    next_try_at TIMESTAMPTZ,
    created_at TIMESTAMPTZ NOT NULL DEFAULT now(),
    updated_at TIMESTAMPTZ NOT NULL DEFAULT now(),
    UNIQUE (project_id, defect_id)
);

-- Every run that ever worked on a defect. A defect can start again; its old run stays a repair, and its work
-- never reaches the working branch by itself.
CREATE TABLE product_defect_runs (
    run_id UUID PRIMARY KEY REFERENCES runs(id) ON DELETE CASCADE,
    defect_id UUID NOT NULL REFERENCES product_defects(id) ON DELETE CASCADE
);

CREATE INDEX product_defects_organization ON product_defects (organization_id);

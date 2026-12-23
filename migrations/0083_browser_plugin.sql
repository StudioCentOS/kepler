-- The Browser plugin: what agents may do in the browser Kepler opens for them, on which sites, and the
-- cookies of those sites, sealed. Nothing is there until a person opens the page of the plugin.
CREATE TABLE IF NOT EXISTS browser_plugin (
    organization_id UUID PRIMARY KEY REFERENCES organizations(id) ON DELETE CASCADE,
    level TEXT NOT NULL DEFAULT 'look' CHECK (level IN ('look', 'ask', 'act')),
    sites TEXT[] NOT NULL DEFAULT '{}',
    sealed_cookies TEXT,
    updated_at TIMESTAMPTZ NOT NULL DEFAULT now()
);

-- Who set this server up, written once instead of read from the dates: a workspace that signs up later never
-- takes their place when they leave. Additive: a new table with one row, a new column with a default.
CREATE TABLE server_owner (
    id BOOLEAN PRIMARY KEY DEFAULT true CHECK (id),
    organization_id UUID REFERENCES organizations(id) ON DELETE SET NULL,
    user_id UUID REFERENCES users(id) ON DELETE SET NULL,
    named_at TIMESTAMPTZ NOT NULL DEFAULT now()
);

INSERT INTO server_owner (organization_id, user_id)
SELECT o.id,
       (SELECT m.user_id FROM memberships m WHERE m.organization_id = o.id AND m.role = 'owner'
        ORDER BY m.created_at, m.user_id LIMIT 1)
FROM organizations o
WHERE o.id <> '00000000-0000-0000-0000-000000000000'
ORDER BY o.created_at, o.id
LIMIT 1;

-- The first owner of a server without one. A server whose owner left has none, until nobody else is on it and
-- it is set up again.
CREATE FUNCTION kepler_name_server_owner() RETURNS trigger LANGUAGE plpgsql AS $$
BEGIN
    IF EXISTS (SELECT 1 FROM server_owner WHERE organization_id IS NOT NULL OR user_id IS NOT NULL) THEN
        RETURN NULL;
    END IF;
    INSERT INTO server_owner (organization_id, user_id) VALUES (NEW.organization_id, NEW.user_id)
    ON CONFLICT (id) DO UPDATE
        SET organization_id = EXCLUDED.organization_id, user_id = EXCLUDED.user_id, named_at = now()
        WHERE server_owner.organization_id IS NULL AND server_owner.user_id IS NULL
          AND NOT EXISTS (SELECT 1 FROM memberships m WHERE m.user_id <> EXCLUDED.user_id);
    RETURN NULL;
END $$;

CREATE TRIGGER memberships_name_server_owner
    AFTER INSERT ON memberships
    FOR EACH ROW WHEN (NEW.role = 'owner')
    EXECUTE FUNCTION kepler_name_server_owner();

-- The answer was written with the owner's rules in front of it, or after one that was: only Claude goes on.
ALTER TABLE orchestrator_turns ADD COLUMN owner_rules BOOLEAN NOT NULL DEFAULT false;

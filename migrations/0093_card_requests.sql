-- The Roadmap: a card can be a request of the owner. What a request needs beside its card is here: the words it was
-- asked with, who follows it and what closed it. The card keeps the title, the state and the theme (its goal).
--
-- A personal request leaves nothing of itself on the card, which many parts of Kepler read: its title and its theme
-- are only here.
CREATE TABLE IF NOT EXISTS card_requests (
    card_id         UUID PRIMARY KEY REFERENCES project_task_cards(id) ON DELETE CASCADE,
    organization_id UUID NOT NULL REFERENCES organizations(id) ON DELETE CASCADE,
    owner_id        UUID NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    -- The name of the row in the register it was imported from: a second import finds it here.
    reference       TEXT,
    words           TEXT NOT NULL DEFAULT '',
    personal        BOOLEAN NOT NULL DEFAULT false,
    personal_title  TEXT,
    personal_theme  TEXT,
    -- `machine/agent`.
    follower        TEXT,
    followed_at     TIMESTAMPTZ,
    online          BOOLEAN NOT NULL DEFAULT false,
    outcome         TEXT CHECK (outcome IN ('proved', 'ticked', 'double', 'dropped')),
    closed_at       TIMESTAMPTZ,
    closed_by       TEXT,
    proof_saw       TEXT,
    proof_where     TEXT,
    proof_machine   TEXT,
    double_of       UUID REFERENCES project_task_cards(id) ON DELETE SET NULL,
    UNIQUE (organization_id, reference),
    CHECK ((outcome IS NULL) = (closed_at IS NULL)),
    CHECK (outcome IS NULL OR outcome NOT IN ('proved', 'dropped') OR proof_saw IS NOT NULL),
    CHECK (NOT personal OR personal_title IS NOT NULL)
);

CREATE INDEX IF NOT EXISTS card_requests_follower_idx
    ON card_requests (organization_id, follower) WHERE follower IS NOT NULL;

-- When an agent was last heard. Any call it makes to the Roadmap counts, and so does its machine saying it is alive.
CREATE TABLE IF NOT EXISTS roadmap_agents (
    organization_id UUID NOT NULL REFERENCES organizations(id) ON DELETE CASCADE,
    name            TEXT NOT NULL,
    seen_at         TIMESTAMPTZ NOT NULL DEFAULT now(),
    PRIMARY KEY (organization_id, name)
);

-- The agents of a machine sign in to the Roadmap with a token of that machine.
-- Destructive note (decision 0019): the CHECK is replaced by a wider one; every existing row satisfies it.
ALTER TABLE service_tokens DROP CONSTRAINT IF EXISTS service_tokens_role_check;
ALTER TABLE service_tokens ADD CONSTRAINT service_tokens_role_check CHECK (role IN ('runner', 'agent'));

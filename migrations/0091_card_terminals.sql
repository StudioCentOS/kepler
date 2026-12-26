-- The terminal that has a card in its hands. The program that keeps the terminals knows who is alive; Kepler keeps
-- only when it last saw this one at work, to tell a pause from an agent that stopped.
CREATE TABLE IF NOT EXISTS card_terminals (
    card_id UUID PRIMARY KEY REFERENCES project_task_cards(id) ON DELETE CASCADE,
    terminal TEXT NOT NULL,
    worked_at TIMESTAMPTZ NOT NULL DEFAULT now()
);

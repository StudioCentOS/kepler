-- One board for every project: what lives in another product keeps its address there, and a project can be
-- the owner's alone.
ALTER TABLE projects ADD COLUMN IF NOT EXISTS private BOOLEAN NOT NULL DEFAULT false;

-- Finds the card of a work brought in from another product. Not unique: the owner may link a second card
-- to the same GitHub request, and the API keeps one card for each work it brings in.
CREATE INDEX IF NOT EXISTS project_task_cards_source_idx
    ON project_task_cards (project_id, source_provider, source_ref)
    WHERE source_provider IS NOT NULL AND source_ref IS NOT NULL;

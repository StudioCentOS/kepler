-- One board for every project: what lives in another product keeps its address there, and a project can be
-- the owner's alone.
ALTER TABLE projects ADD COLUMN IF NOT EXISTS private BOOLEAN NOT NULL DEFAULT false;

-- The same work of another product is one card, however many times it is brought in.
CREATE UNIQUE INDEX IF NOT EXISTS project_task_cards_source_idx
    ON project_task_cards (project_id, source_provider, source_ref)
    WHERE source_provider IS NOT NULL AND source_ref IS NOT NULL;

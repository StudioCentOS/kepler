-- Goals: an outcome a project works toward, with task cards linked to it. Additive only (decision
-- 0019): one new table and one nullable column. A card without a goal is unchanged, and deleting a
-- goal leaves its cards in place (ON DELETE SET NULL).
CREATE TABLE IF NOT EXISTS project_goals (
    id              UUID PRIMARY KEY DEFAULT gen_random_uuid(),
    organization_id UUID NOT NULL REFERENCES organizations(id) ON DELETE CASCADE,
    project_id      UUID NOT NULL REFERENCES projects(id) ON DELETE CASCADE,
    title           TEXT NOT NULL,
    description     TEXT NOT NULL DEFAULT '',
    status          TEXT NOT NULL DEFAULT 'open' CHECK (status IN ('open', 'done', 'dropped')),
    due_date        TEXT,
    created_by      UUID NOT NULL REFERENCES users(id),
    created_at      TIMESTAMPTZ NOT NULL DEFAULT now(),
    updated_at      TIMESTAMPTZ NOT NULL DEFAULT now()
);

CREATE INDEX IF NOT EXISTS project_goals_project_idx ON project_goals (project_id, created_at);

ALTER TABLE project_task_cards
    ADD COLUMN IF NOT EXISTS goal_id UUID REFERENCES project_goals(id) ON DELETE SET NULL;

CREATE INDEX IF NOT EXISTS project_task_cards_goal_idx ON project_task_cards (goal_id) WHERE goal_id IS NOT NULL;

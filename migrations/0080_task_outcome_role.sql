-- The role an order was written for (its vertical, else its kind), kept with the outcome so the
-- worker model can be chosen per role: a model that is good at tests is not automatically good at
-- a migration. Rows from before this column keep the empty role and still count project-wide.
ALTER TABLE task_model_outcomes ADD COLUMN IF NOT EXISTS role TEXT NOT NULL DEFAULT '';

CREATE INDEX IF NOT EXISTS idx_task_model_outcomes_org_role_model
    ON task_model_outcomes (organization_id, role, worker_model);

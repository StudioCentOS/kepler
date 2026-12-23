-- The branch where accepted work of the project is saved and pushed. Empty means the owner has not
-- chosen one: `dev` where the project has it.
ALTER TABLE projects ADD COLUMN IF NOT EXISTS work_branch TEXT;

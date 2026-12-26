-- Where a project lives: a folder, on a machine the terminals are joined to. No machine means this computer, no
-- folder means it was not said.
ALTER TABLE projects ADD COLUMN IF NOT EXISTS home_machine TEXT;
ALTER TABLE projects ADD COLUMN IF NOT EXISTS home_folder TEXT;

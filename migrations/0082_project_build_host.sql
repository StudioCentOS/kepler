-- The machine where checks of the project that compile Rust run, as `ssh` names it. Empty means this
-- computer.
ALTER TABLE projects ADD COLUMN IF NOT EXISTS build_host TEXT;

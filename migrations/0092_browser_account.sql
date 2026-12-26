-- The account of the er0s browser the agents use; null means the empty browser of Kepler.
ALTER TABLE browser_plugin ADD COLUMN IF NOT EXISTS account TEXT;

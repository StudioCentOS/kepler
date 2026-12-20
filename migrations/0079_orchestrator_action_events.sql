-- The chat turn can now run actions on the server and wait for the owner to confirm the risky ones.
-- Two new event kinds record that: `action_pending` (proposed, waiting) and `action_done` (ran,
-- failed or was dropped). The check on `kind` is widened, never narrowed: every row that exists
-- today still satisfies it, and no row is touched.
ALTER TABLE orchestrator_events DROP CONSTRAINT IF EXISTS orchestrator_events_kind_check;
ALTER TABLE orchestrator_events
    ADD CONSTRAINT orchestrator_events_kind_check
    CHECK (kind IN ('token', 'plan', 'dispatch', 'worker', 'review', 'evidence', 'cost', 'done', 'error', 'action_pending', 'action_done'));

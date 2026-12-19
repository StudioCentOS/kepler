-- Task cards become a real tree: `parent_id` names the parent card (NULL is a root) and `position`
-- orders the children of one parent. Additive (decision 0019): two new columns, one index and one
-- CHECK; no existing row loses data. Deleting a parent deletes its subtree (ON DELETE CASCADE), as
-- deleting a folder does; the interface says how many descendants go before it asks.
--
-- Until now a "sub-card" was an entry of the parent's `dependency_task_ids`. Those entries are turned
-- into parent links once, so no existing sub-card is lost: the oldest card that lists a card as a
-- sub-card becomes its parent, in the same project only, and a card that lists its own parent back
-- is left as a root. `dependency_task_ids` itself is not touched.
ALTER TABLE project_task_cards
    ADD COLUMN IF NOT EXISTS parent_id UUID REFERENCES project_task_cards(id) ON DELETE CASCADE,
    ADD COLUMN IF NOT EXISTS position BIGINT NOT NULL DEFAULT 0;

ALTER TABLE project_task_cards
    DROP CONSTRAINT IF EXISTS project_task_cards_not_own_parent;
ALTER TABLE project_task_cards
    ADD CONSTRAINT project_task_cards_not_own_parent CHECK (parent_id IS NULL OR parent_id <> id);

CREATE INDEX IF NOT EXISTS project_task_cards_parent_idx
    ON project_task_cards (parent_id, position) WHERE parent_id IS NOT NULL;

UPDATE project_task_cards child
   SET parent_id = link.parent
  FROM (
        SELECT DISTINCT ON (dep) dep, parent
          FROM (
                SELECT unnest(p.dependency_task_ids) AS dep, p.id AS parent, p.project_id, p.seq
                  FROM project_task_cards p
               ) listed
         ORDER BY dep, seq
       ) link
 WHERE child.id = link.dep
   AND child.parent_id IS NULL
   AND child.id <> link.parent
   AND child.project_id = (SELECT project_id FROM project_task_cards WHERE id = link.parent)
   AND NOT (link.parent = ANY (child.dependency_task_ids));

-- A longer loop (A under B under C under A) cannot be a tree: its members become roots.
WITH RECURSIVE walk(start_id, up, depth) AS (
    SELECT id, parent_id, 1 FROM project_task_cards WHERE parent_id IS NOT NULL
    UNION ALL
    SELECT w.start_id, c.parent_id, w.depth + 1
      FROM walk w
      JOIN project_task_cards c ON c.id = w.up
     WHERE c.parent_id IS NOT NULL AND w.up <> w.start_id AND w.depth < 1000
)
UPDATE project_task_cards SET parent_id = NULL
 WHERE id IN (SELECT start_id FROM walk WHERE up = start_id);

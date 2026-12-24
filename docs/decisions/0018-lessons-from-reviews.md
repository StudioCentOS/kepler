# 0018: A failed review writes a draft lesson, a person makes it a rule

- **Status:** Accepted, points 1 to 3 amended by [0042](0042-a-lesson-is-proved-by-a-review.md)
- **Date:** 2026-12-12
- **Related:** `0015_create_task_reviews.sql` (reviews), `0019_memory_governance.sql` (status, version,
  reviewer), `0022_lesson_occurrences.sql` (the occurrence table), `0019-migrations-gate.md`,
  `orchestrator/review.rs` (the cold review)

## Context

Every run already ends in a cold review: a worker with read-only hands reads the diff and answers
`OK` or `FAIL <file>:<line> <why>`. The verdict is recorded on `task_reviews`. Nothing reads it back.

That leaves the system unable to learn from its own mistakes. It verifies, then forgets. The useful
loop is small and measured: an error is written down, a person approves the lesson, and the next
reviews show whether the same rule comes back less often. It is not self-modification: no code is
changed and nothing is merged without a person.

The reviewer's notes are model output, which is untrusted text. They may carry control characters,
markdown, links or a sentence addressed to another agent. A note is data about a defect, never an
instruction.

## Decision

1. A failed cold review writes one lesson per distinct `(file, rule)` with `source = 'review'` and
   `status = 'draft'`. The rule is the note with `<file>:<line>` removed, lowercased and capped at
   240 characters; the file is capped at 200; the evidence line at 1000. Control characters become
   spaces and runs of whitespace collapse, so a note is one clean line.
2. Dedup is `(project_id, file_path, rule)` through a unique index partial on
   `source IN ('review', 'review_infra')`. A repeat adds an occurrence and moves `last_seen_at`
   instead of writing a second row. Empty keys are allowed: a review that failed before any code
   could be read is `review_infra`, its own category, with no file and the reason in the rule.
3. A draft never reaches a prompt. The Brain search still returns only `verified` lessons, and
   `update_lesson_status` still refuses verification without a reviewer and a regression test.
   Approval records `approved_at`. Only an owner or an admin can verify or reject: the route reads a
   logged-in session, so a worker or a reviewer agent cannot approve its own proposal.
4. An occurrence is a row keyed by `(lesson, task_review)`. Re-processing the same review is a
   no-op, so a replay after a recovery cannot count one `FAIL` twice.
5. `GET /api/v1/lessons/{lesson_id}/effect` answers whether the lesson holds: occurrences and
   reviews before and after approval, with failures per review for both windows. A window with no
   review reports `null`, not zero. The window starts at the review that first produced the lesson,
   so the first failure is in the numerator and its review is in the denominator.
6. Two denominators are reported: every review of the project, and the reviews that touched the
   lesson's file (`task_reviews.files`). The first is diluted by work on other files; the second is
   the sharper question but its sample is smaller.
7. Manual lessons also start as `draft`. `pending` stays accepted for rows written before this
   change and for older clients.
8. The columns `lessons.occurrences` and `lessons.occurrences_at_approval` are legacy: the code no
   longer reads or writes them, and `0022` leaves them in place because dropping them is destructive
   (`0019`). A later migration removes them with the owner's yes.

## Consequences

- A noisy reviewer can open many drafts, but the dedup keeps one row per rule and file, and the
  occurrence count makes the noise visible instead of silent.
- The lesson text is cleaned and capped but still untrusted. It is read by a person at approval
  time, which is the trust boundary.
- The effect metric is a frequency, not proof. No verified lesson reaches a worker's or a reviewer's
  mandate yet, so a fall after approval can be regression to the mean or a fix written by hand. The
  before window necessarily contains the failure that opened the lesson: that is the baseline, and it
  is why the producing review sits in the denominator. The step that earns the name self-learning is
  injecting the verified lessons (with a size cap) and comparing against a control window; it is a
  separate change, because it alters what agents do.
- Normalization is only lowercase and collapsed whitespace, so `unwrap on none` and `unwrap on a
  none value` stay two rules. Tightening it risks merging rules that are actually different; for now
  the duplicate is visible in the draft list and a person can reject it.
- The file-scoped denominator matches by string equality on the paths the worker reported and the
  path the reviewer wrote. If the two spell the same file differently, the file count is zero and the
  rate is `null`; it never invents a match. The project-wide rate is still there.
- This does not make `daily-self-evolve` honest. That automation still runs an echo, still ignores
  the cron, and still reports `triggered` for a failed worker; its own decision comes next.

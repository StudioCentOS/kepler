# 0027: Two long-lived branches, `dev` and `main`

- **Status:** Accepted
- **Date:** 2026-12-20
- **Amends:** `0014-one-maintainer-merge-rule.md` (where the pull requests land)

## Context

Every pull request landed on `main`, and every agent session left a work branch behind: 119 remote
branches, 65 of them already merged. Nobody could tell which commit had been released, because `main`
was both the place where work integrates and the place where a release is cut. A repository that is
read by outside people needs one branch that always means "released".

## Decision

1. `dev` is the integration branch and the default branch. Every work branch is opened against it and
   merges into it by pull request, with the five CI checks green on a head that contains `dev`.
2. `main` holds released code only. It changes by one pull request from `dev` per release, and the
   release tag is cut on the merge commit ([releasing.md](../releasing.md)).
3. Both branches are protected: pull request required, the CI checks required and up to date, no force
   push, no deletion. The single maintainer still merges their own pull request after the recorded
   self-review of decision 0014.
4. A work branch lives until its pull request merges and is then deleted by GitHub. Nothing else is
   kept on the remote: a branch that is neither `main`, `dev` nor an open pull request is removed.
5. Work that is not ready is kept as an open pull request or a draft, never as a loose remote branch.

## Consequences

- `main` can be deployed at any time and a tag always points into it.
- A release is a reviewable diff (`dev` against `main`), not a moment on a moving branch.
- The cleanup of 2026-12-20 removed 119 remote branches. The 52 that were not merged were first saved
  in a git bundle held by the maintainer outside the repository.

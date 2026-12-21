# Handoff, 2026-12-21 night

Follows [HANDOFF-2026-12-21-sera.md](HANDOFF-2026-12-21-sera.md). Everything not named here still holds.

## State at the end of the session

| Item | State | Proof |
|---|---|---|
| Release | **v0.5.0 published** (Latest), built by the CircleCI `release` job | `gh release view v0.5.0`; the AppImage from the release passes `sha256sum -c` and opens the sign-in |
| Install | `curl -fsSL https://raw.githubusercontent.com/autcir/kepler/main/scripts/install.sh \| sh` installs 0.5.0 | run into a throwaway prefix, package verified and linked |
| `main` | `a2982ec` (#366) | `git log -1 origin/main` |
| `dev` | `be3f7b7` (#365) | `git log -1 origin/dev` |
| Remote branches | only `main` and `dev` | `git ls-remote origin 'refs/heads/*'` |
| Default branch | `dev` | `gh repo view --json defaultBranchRef` |
| Protection of `main` and `dev` | pull request required (no approval), five strict checks, no deletion, no force push | `gh api repos/autcir/kepler/branches/<b>/protection`; the earlier rules are saved outside the repository |
| Open pull requests and issues | none from this session; #367 to #371 were opened by the er0s coordinator and are not started | `gh pr list`, `gh issue list` |
| Production API | built from `a2982ec`, running | sha256 of `/proc/<pid>/exe` equals the built file (`d4825b51…`); `auth/status` 200; no error in the journal |
| Production web | built from `a2982ec` | the served `index.html` names the same bundle as the build (`index-y8I129FW.js`); signed in with GitHub at 1440 and 390 px, empty console |
| Migrations | none ran | `git diff --name-only dd21eb8 a2982ec -- migrations` is empty |
| Local instance | `kepler-api` and `kepler-ui` units started on `a2982ec`; the local database was already at migration 80 | `auth/status` 200 on both ports |

## What shipped tonight

- **Release on CircleCI (#362).** GitHub Actions is off for the repository, so `release.yml` no longer
  runs. The `release` job builds the AppImage and the deb on a `v*` tag; `scripts/release-stage.sh`
  checks the artifacts against the tag and makes the draft. No build attestation: the in-app updater
  refuses these builds, `install.sh` works. See [releasing.md](releasing.md).
- **0.5.0 (#363, #364).**
- **Three run-card defects and the plan card's project (#365, #366).** A refused launch keeps its reason
  on the card; a failed worker reads `exit code 127`, not `Some(127)`; a retried worker reads "Worker
  retried". Checking the first fix at phone width found a worse one: the thread took its project only
  from the sidebar, so with the sidebar closed (always on a phone) **Launch workers** answered "Choose a
  project before launching workers" while the composer named one. Both now read one value.
- **The plist advisory** (GHSA-rwwr-mcmf-whxp, published the same day) failed the `hygiene` job. plist is
  reached only by macOS signing in electron-builder, which Kepler never runs; it is in
  `.osv-accepted.json` with that reason.

## Checked live

- GitHub sign-in on production: the whole OAuth round ends inside Kepler.
- Google sign-in on production: the Google window opens with the right client and return address.
  Finishing it needs a Google account signed in, which only the owner can do.
- Local instance on `a2982ec`: a new account, a project with a local folder attached, and `/swarm` sent
  from the composer. The Orchestrator's model call failed upstream (`404 Function id ... not found` for
  the default local model, then 60 s timeouts for three OpenVidia models from the shell), and Kepler
  showed that reason in the thread. So the run card with real workers (backlog row of the evening) is
  still not tried: it waits for the model provider, not for Kepler. The test account
  `prova-locale@example.test` and its project stay in the local database.

## Left for the owner

- **Google sign-in, last step:** press "Continue with Google" on production and pick the account.
- **`npx kepler`** needs an npm account, and the private continuous copy needs a new private repository:
  both are the owner's decision.

## Still open

- The run card after a `/swarm` launch with real workers, when OpenVidia answers again.
- sqlx 0.8 to 0.9.
- The tickets #367 to #371 from decision 0113 of er0s (Kepler as the software workshop). Not started:
  the order is proposed to the owner first.
- The worktrees of this session under the agent cache are kept: the local hook refuses to remove them.

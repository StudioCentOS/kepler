# 0047: The app on a computer signs in as the person its server belongs to

- **Status:** Accepted
- **Date:** 2026-12-24
- **Follows:** [0043](0043-the-owner-s-rules-stay-in-their-files.md), [0044](0044-one-page-for-every-agent.md), and the map in [#410](https://github.com/autcir/kepler/issues/410)

## Context

The credential of the computer always opened a reserved local account. The page opened the account the person had
signed up with. One server showed two sets of projects, and whichever account had come first was the owner: in the
other one the terminals and the owner's rules were missing, with no word about why.

## Decision

- The credential of the computer opens the account named in `server_owner`, while that person still owns that
  organization and is active.
- Otherwise it opens the reserved local account, so Kepler works on a computer where nobody has signed up.
- Existing data is not moved by a migration: which of two accounts is the right one is for its owner to say.

## Consequences

- The app and the page show the same projects, conversations and terminals.
- Whoever can read the credential, in the runtime folder of the user, acts as the owner. On that computer and account
  they could already read the database and the files. A server that is reached from outside answers 404 on that route.

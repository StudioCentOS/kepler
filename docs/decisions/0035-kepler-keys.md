# 0035: The keys of the servers belong to another account, and a restart asks for a password

- **Status:** Accepted
- **Date:** 2026-12-23
- **Follows:** [0034](0034-kepler-host.md)

## Context

Kepler and the agents it starts run as the same account of the computer. Whatever Kepler can read, an agent
can read, and whatever Kepler can ask, an agent can ask in its place. A key sealed in the vault, or a
service that answers to Kepler alone, would not change that.

## Decision

1. **Another account keeps the keys.** `kepler-keys` is a system account without a login. Its folder,
   `/var/lib/kepler-keys`, opens to nobody else. Each server has its own key and its pinned host key.
2. **One program uses them**, `/usr/lib/kepler/kepler-keys`, owned by root and started by `pkexec`. It
   lists, reads, restarts and adds: it never prints a private key.
3. **The rule of each order is polkit's**, not Kepler's:

   | Order | Who may |
   |---|---|
   | list, status | anybody on the computer |
   | restart | after the password of the person, every time |
   | add a server | after the password of an administrator |

   The window names the server and the service. An agent has the account and not the password.
4. **The page asks first and the computer asks again.** A role that does not govern the organization, and
   the token of an agent, are refused before that.
5. **`scripts/install-keys.sh` sets it up once**, with `sudo`. `--remove` takes the program and the rules
   away and leaves the keys.

## Consequences

- A restart works where a desktop can show the password window. From another device it is refused, and the
  page says why.
- The page offers no way to add a server yet: it is a command in a terminal.
- A password typed on a computer that an agent already watches is not protected by this. Agents that must
  not be trusted that far need an account of their own.

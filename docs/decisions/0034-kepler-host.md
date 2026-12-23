# 0034: Kepler reaches another server through a key that can only ask

- **Status:** Accepted
- **Date:** 2026-12-23
- **Follows:** [0025](0025-cloud-section.md), and the plan in [#390](https://github.com/autcir/kepler/issues/390)

## Context

The Cloud page shows the machine Kepler runs on. To restart a service or read the state of another server,
Kepler needs a way in. A plain SSH key is a shell: who takes the key, or talks a model into using it, has
the server. The reasons and the other ways that were weighed are in
[#392](https://github.com/autcir/kepler/issues/392).

## Decision

1. **`kepler-host` is the only program the key can start.** It is a small binary (`crates/host`) installed
   on the server, with one line in `authorized_keys` for each key:

   ```text
   restrict,command="/usr/local/bin/kepler-host /etc/kepler-host.json" ssh-ed25519 AAAA...
   ```

2. **The orders are a fixed list in the code**: `status` and `restart NAME` today. Backup, release and going
   back are added when each is built. The line that arrives is compared, never given to a shell.
3. **The services are a list on the server**, written by a person. Kepler cannot add to it:

   ```json
   {"services": [{"name": "shop", "unit": "shop.service", "scope": "user"}]}
   ```

   `scope` is `system` when it is left out. Settings that others on the machine can write are refused.
4. **The answer is one line of JSON.** A fact that could not be read is null. A restart says what is true two
   seconds later, not that the order was sent.
5. **No root.** The key belongs to an account of its own. A unit of that account needs nothing more; for a
   system unit a person allows that account to restart that unit, and no other.
6. **One key for each server**, never the key of the build servers.

## Not decided here

Kepler does not hold such a key yet. Before it does, the key must be out of reach of the agents that run
beside the control plane.

# 0050: A cloud credit that does not run out

- **Status:** Accepted
- **Date:** 2026-12-25
- **Follows:** [0031](0031-kepler-plugins.md), [0038](0038-cloud-costs.md)

## Context

A person has a credit on Google Cloud and wants everything off, with a warning, while a chosen part of it is still
there. Google writes what was spent hours later, and its budgets warn but do not stop anything.

## Decision

1. **A person writes what is left now and what to keep.** Kepler counts from there, minute by minute, with the
   prices it showed before each machine was made.
2. **A machine starts only if all it can cost still fits.** That is its price until the hour Google stops it, next to
   what the running ones can still cost. So the credit holds also while Kepler or its computer is off.
   With a credit, a machine without an hour to stop at is refused.
3. **At the part to keep, every running machine of the project of the key is stopped**, also one that Kepler did not make. The
   stop is asked again every minute until none runs, and nothing starts until a person writes a new figure.
4. **The warning goes to the inbox once**, and is written again until it is there.
5. **A minute nobody looked is counted as running.** The count can be higher than the bill, never lower for what it
   counts.
6. **An agent reads the limit and never changes it.** Only owners and admins do.

## Consequences

- Traffic, taxes and public addresses are not on the count. The part to keep is there for them.
- A stopped machine goes on paying for its disk. Kepler counts it and says so, but deleting stays with a person.
- A machine Kepler did not make has no price here: a warning names it, and its cost is not on the count.
- The prices are those shown when the machine was made. If Google changes them, a person writes the figure again.

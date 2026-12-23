# 0038: A cost is written by a person or read from the bill, and an estimate says so

- **Status:** Accepted
- **Date:** 2026-12-23
- **Follows:** [0025](0025-cloud-section.md), and [#399](https://github.com/autcir/kepler/issues/399)

## Decision

1. **A server of your own has a fixed monthly price** that a person writes. The page shows when.
2. **What was spent on Google Cloud is read from the billing export**, a BigQuery table that a person turns on
   once in the Google console. Google has no other place that says it.
3. **It is read at most four times a day and kept**, whoever asks and also after it was disconnected. Each question stops before it reads more than 1 GB. The figure
   carries the last day it covers, and is called old after three days without a new row.
4. **The end of the month is our own estimate**, in the same row but with that word, and never added to a figure
   that was read. With fewer than three days there is none.
5. **Not connected, not readable and a month without rows yet are words, never zero.** When a reading fails the older figure stays, with its
   dates and the reason.
6. **Owners and admins see costs and change them.** An agent cannot change them.

## Consequences

- The key of the organization needs two more rights for this: running queries in its project, and reading the
  dataset of the export. Without them the page says what Google answered.
- The estimate takes the days so far as they were. A machine started yesterday makes it too low.
- The export cannot be read in part, so a very large one passes 1 GB and is refused. The page says so.
- Queries count against the free allowance of BigQuery, and past it they cost money.

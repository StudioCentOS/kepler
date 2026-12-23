# 0031: Parts of Kepler that are plugins

- **Status:** Accepted
- **Date:** 2026-12-23
- **Changes:** [0025](0025-cloud-section.md): Cloud has no fixed line in the sidebar any more

## Context

Decision 0025 gave Cloud a fixed line in the sidebar. Most people who open Kepler never rent a machine,
and the next parts of this kind would each ask for a line of their own. The Market already installs, turns
on, turns off and removes plugins.

## Decision

1. **One Market.** A part of Kepler that not everybody needs is a card of the existing Market, in the group
   "Made by Kepler". There is no second list and no second table: its state is the row of any other plugin.
2. **The code ships with Kepler, the plugin turns it on.** `crates/control-plane/src/plugins.rs` lists the
   parts that are plugins. A card without code, or code without a card, fails a test. Nothing is downloaded
   and nobody else's code runs.
3. **Off means off on the server.** While the plugin is not installed and on, its routes answer 409 with the
   code `plugin_off`, and its line is not in the sidebar. A new organization starts without it.
4. **Turning it off deletes nothing.** Keys, history and rented machines stay. A machine goes on costing
   until somebody stops it.
5. **Cloud is the first.** It makes, starts, stops and deletes Google Cloud machines, with or without a GPU:
   - the price is read from Google's price list, line by line, and what is not counted is named. A machine
     whose price is not found is not made;
   - the server reads the price again when it makes the machine, and refuses if it is above the accepted one;
   - only an owner or an admin changes a machine, with a key stored by the organization. The key of the
     deployment environment only reads;
   - the form proposes a stop after four hours, which Google itself carries out;
   - a delete needs the name written again;
   - an agent cannot do any of this: the three operations are not among its tools.

## Consequences

- An organization that used the Cloud page finds it again after installing the plugin from the Market.
- The next part of this kind is one entry in `plugins.rs`, one card in the catalogue and one line in
  `ownPlugins.ts`.
- Prices are matched on the descriptions of Google's list. If Google renames one, Kepler says it has no
  price and makes nothing.

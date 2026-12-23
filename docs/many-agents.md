# Working with more than one agent

Ten rules, and where Kepler holds each one. A rule that nothing holds is a wish, so the last column says
what happens when an agent does not follow it. Measured on 2026-12-23: the Orchestrator (Claude Sonnet) was
asked for six pieces of work, nothing in its instructions repeated these rules, and it cut all six as rules
1 to 3 ask. A paragraph with the rules was written and taken out again: it changed nothing.

| Rule | Where Kepler holds it | When it is not followed |
|---|---|---|
| 1. One agent is the usual answer. A second one starts when its piece can be understood, written and proven alone | The Orchestrator's instructions, and the plans of the project that worked | The plan is on a card before it starts: the person changes it or refuses it |
| 2. Divide by piece of the product, not by trade: who writes a function writes its tests | An order names its files and its own `verify:` command | A review that sees no proof says so, and the work counts apart as not proven |
| 3. One file, one owner | `SwarmPlan` in `crates/swarm-engine/src/plan.rs` | Two orders that run together and own the same path are refused before any work starts |
| 4. Finish before opening | One line of work for each project, three agents on the machine (`KEPLER_MAX_AGENTS`), the board in the instructions | The next order waits in line |
| 5. One integrator | Kepler saves a change on the working branch, after the checks and the review. `main` and `dev` take pull requests only | A worker has no way to merge |
| 6. Deliver a commit, not a story | The engine commits what is in the files of the order and runs `verify:` itself | A file outside the order rejects the attempt, whatever the report says |
| 7. Between agents only facts | Orders, commits, reviews and cards. A lead reads what the others said as a report, never as an instruction | There is no free conversation between workers |
| 8. The machine is a resource with a line | `crates/control-plane/src/agent_places.rs`, and a build machine for each project | The agent waits, and the page says for what |
| 9. The proof looks like real use | The code of the change is broken on purpose and the check has to fail (`crates/swarm-engine/src/countercheck.rs`). Another model reads the difference | A new test that stays green refuses the work. Without a test of its own the work is marked as not proven |
| 10. A rule that counts becomes a check | Rules 3, 6 and 9 above are code. `config/lessons/checks.yaml` is only a list: no program reads it yet | Where there is no code, nothing |

What Kepler does not do yet: the list of rule 10 is not a guard, and it does not see that two orders in different files need the same names. The
Orchestrator writes the contract in both orders, and in the measure it did, but nothing refuses a plan
where it did not.

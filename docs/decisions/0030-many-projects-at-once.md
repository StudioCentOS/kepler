# 0030: Many projects at work at once

- **Status:** Accepted
- **Date:** 2026-12-22

## Context

Kepler becomes the only place where its owner works on several projects. Choosing a project used to end
work in another one: the terminal panel closed its session when the project changed, the fifth terminal
ended the oldest one of any project, and Stop closed a view while the model went on. Each run counted its
own workers, so three projects together could start more agents than a workstation can hold.

## Decision

1. **The view and the work are separate.** Choosing a project, hiding a panel, reloading or closing the
   page changes what is on screen. Work ends when it finishes or when its owner presses Stop or End.
2. **Nothing with a program in it is ended to make room.** At the limit the new terminal is refused and
   the open ones are listed with their project.
3. **One limit for the machine.** An answer in chat, a worker, a review and an agent opened in a terminal
   each take one of `KEPLER_MAX_AGENTS` places, three by default. The others wait in one line that every
   page shows. An answer goes ahead of the workers, because a person is waiting for it. An ordinary
   command in a terminal takes no place, nor does an agent that waits for its owner.
4. **One unit for each agent.** Where a user's systemd is there, an agent and a terminal run in a unit of
   their own with a memory limit (`KEPLER_AGENT_MEMORY_MAX`, 4 GiB by default, `off` to turn it off). These units end
   with the unit of the server, so no agent goes on alone.
5. **One orchestrator, one lead for each project.** The orchestrator splits work among the projects. The
   lead of a project plans and reviews there, and the owner can open the project and talk to it. Clear
   coding work goes to free models through TeamSwarm; a model paid by use is never chosen. The lead is one
   conversation whose id is the id of the project. The orchestrator writes there with the `tell_lead` action
   and does not wait: its next answer reads where each project stands and what each lead said last. A lead
   cannot write to another lead.
6. **One list of what needs a person**, over all the projects: releases, money, customers and deletions.
   The agents write, test and save on the working branch without asking: the orders of a lead's
   run that pass their check and their review are merged by Kepler into the project's folder, also when
   another order of the run fails, unless they were built on it. It does so only if that is on the
   working branch and clean, then scans that branch for secrets and pushes it: never another branch,
   never by force. The working branch is a setting of the project, chosen by a person: `dev` for one project,
   another name for the next, never `main` or `master`. If the remote does not have it, or the folder is on
   another branch, no work starts and the reason is shown. Kepler does not create it. Work that stays on one machine is shown as not safe. Work that was not accepted is not pushed: it is
   shown as present only on this machine, with its folder, and Kepler never deletes it by itself. Work that
   no check looks at is marked as not proven and never shown as passed: only a test that fails on work broken
   on purpose is a proof, not a compiler or a missing tool. Such work is counted apart, and Kepler itself
   writes its number in every request for a release. The lead hears which
   orders failed and why, at most twice in a row, and corrects them. The list is the Inbox. A lead asks
   with the `ask_owner` action, which waits two weeks; only an owner or an admin of the project answers, for
   that request and once, and the answer starts the lead again. The token of an agent cannot answer, nor
   write in the conversation of a lead. Blocked tasks, waiting sessions and the other approvals stay where
   they are and do not enter the list.

A project joins one at a time. Its present release chain stays until Kepler has done one trial release of
it.

## Acceptance

| # | What must be true | Proof |
|---|---|---|
| 1 | Another project is chosen or the page reloaded, and terminals and answers go on and are found again | `LiveWebTerminal.test.ts`, `liveTurns.test.ts`, and by hand with two projects |
| 2 | A full set of terminals refuses a new one and ends none | `a_full_set_of_terminals_refuses_a_new_one_and_ends_none` |
| 3 | A silent program is not ended | `silence_ends_an_empty_shell_and_never_a_program` |
| 4 | Stop ends the model and its commands on the server | `tests/chat_stop.rs` |
| 5 | A failed or interrupted answer says so at once, also after a reload | `an_answer_says_at_once_whether_it_works_ended_or_failed` |
| 6 | The fourth agent waits in a line that every page shows | `the_fourth_agent_waits_in_a_visible_line_and_a_chat_goes_first`, and by hand |
| 7 | An agent over its memory limit ends alone | by hand, with a unit limited to a small size |
| 8 | A request to the orchestrator about two projects reaches both leads | `a_request_about_two_projects_reaches_both_leads`, and by hand |
| 9 | What needs a person from every project is in one list | `a_request_about_two_projects_reaches_both_leads`, `lists what a lead asks with its project, and sends the answer`, and by hand |
| 10 | A whole day of real work on three projects together loses nothing | [the plan of the day](../proposals/whole-day-on-three-projects.md), then its record |
| 11 | A project can have more than one terminal, each reachable from the panel | `keeps more than one terminal in a project`, and by hand |
| 12 | A terminal is named after the program running in it | `an_agent_in_a_shell_is_told_from_an_ordinary_command`, and by hand |
| 13 | Each project remembers whether its terminal panel is open | `keeps the panel open or closed for each project`, and by hand |
| 14 | A check that does not look at the work refuses it, or marks it as not proven when the work has no test | `a_check_that_stays_green_on_broken_work_refuses_the_task`, `work_that_no_check_looks_at_is_accepted_as_not_proven`, `only_a_failed_test_is_a_proof` |
| 15 | Work that was not accepted is shown with its folder and is still there | `says in which folder work that was not accepted is kept`, and by hand |
| 16 | Work starts only if the working branch of the project is on the remote, and is pushed only there | `a_project_starts_only_when_its_branch_is_on_the_remote_and_in_the_folder`, `the_branch_chosen_for_the_project_wins_and_is_never_made`, `a_project_without_dev_never_works_on_its_default_branch_by_itself`, and by hand |
| 17 | A check that compiles Rust runs on the build machine of the project, where it has one; a project whose setting cannot be read does not start | `a_check_that_compiles_goes_to_the_build_machine_and_the_others_stay`, `a_check_runs_on_the_build_machine_with_the_files_of_the_task` |
| 18 | The build machine is safe from the code it compiles: no network, no files but its own, and no check without the sandbox | `a_build_script_reaches_neither_the_services_nor_the_files_of_the_build_machine`, `without_the_sandbox_nothing_runs` |
| 19 | One order that fails does not hold back the accepted ones, and nothing of it is pushed | `the_review_goes_on_with_another_model_and_unbuilt_rust_stays_here`, `accepted_work_built_on_refused_work_is_not_saved` |
| 20 | A lead hears which of its orders failed and why | `a_failed_order_goes_back_to_the_lead_with_its_reason`, and by hand |
| 21 | A fault of the build machine is said in words and does not cost the worker a try | `a_fault_of_the_build_machine_does_not_send_the_worker_back`, `a_missing_version_of_rust_is_said_in_words` |
| 22 | When a project compiles elsewhere, its agents cannot start the compiler on this computer | `an_agent_cannot_compile_here_when_the_project_compiles_elsewhere` |
| 23 | A run cut off by a restart is ended when the server starts, and the Inbox says which orders and in which folder their work is; a run that another server carries is left alone | `a_run_cut_off_by_a_restart_is_ended_and_says_where_its_work_is` |
| 24 | A file that the check leaves in the copy is not counted as the work of the agent | `files_left_by_the_check_are_not_the_work_of_the_agent` |
| 25 | A worker that dies because the server is told to stop is not recorded as failed: the run stays open and the next server ends it as in 23 | `a_worker_that_dies_because_the_server_stops_is_not_a_failure` |
| 26 | pnpm does not install the packages again in a copy, where they are a link to those of the project | `pnpm_never_installs_again_in_a_copy` |
| 27 | What an agent installs stays in its own copy: the shared folders of a project are copied without taking room, where the disk can do that, and linked elsewhere | `copies_only_listed_gitignored_files_and_links_shared_directories` |
| 28 | Work that changes TypeScript also passes the type check of its project, whatever check the order names; when that check was red before or cannot run, the work is not proven | `work_that_the_type_check_refuses_is_refused_whatever_check_the_order_names` |
| 29 | A no of the reviewer without a reason is no verdict: the next model is asked | `a_no_without_a_reason_is_no_verdict` |
| 30 | An order that changes code and whose check only reads the code does not start | `a_check_that_only_reads_the_code_is_refused` |
| 31 | A reserve reviewer votes only after it judged a right and a wrong work as they are | `only_who_tells_right_from_wrong_judges_both_well`, `the_review_goes_on_with_another_model_and_unbuilt_rust_stays_here` |

## Consequences

- Work can wait: with three long workers a fourth order starts only when one ends.
- An agent opened by hand in a terminal is counted when it prints something. It cannot be made to wait, so
  the machine can pass the limit by the agents a person opens.
- The panes of an external Herdr are not counted. A new one is refused when the places are taken.
- Two servers on one machine have two lines.

# 0048: A worker runs behind a fence it cannot open

- **Status:** Accepted
- **Date:** 2026-12-24
- **Follows:** [0030](0030-many-projects-at-once.md), [0043](0043-the-owner-s-rules-stay-in-their-files.md)

## Context

Workers run commands that a model wrote, with nobody watching. They ran as the person who started Kepler, so each
one could read the keys of that person, change other projects, stop Kepler, or write a git hook that ran later. The
prompt asked them not to. In December 2026 METR published an [assessment of the controls Anthropic puts around its own
agents](https://metr.org/blog/2026-12-22-anthropic-control-assessment/): agents that can change their own limits, and
checks that read only some of what an agent does, were among its main findings.

## Decision

- An OpenCode worker, and the reviewer of its work, run inside `bwrap`. They see the system read-only, the installed
  tools, their own copy to write, the project to read and the network. The rest of the home, the sockets of other
  programs and the processes of the computer are not there.
- Of the keys of the providers it reads one: that of the model it runs. The tools the owner connected to OpenCode are
  not in its settings, because they act as the owner.
- The git folder is read-only. Kepler makes the commits, so a worker does not need it, and a hook or a setting written
  there would run outside the fence.
- The `.env` files at the top of a project read as empty.
- `KEPLER_WORKER_FENCE=on` refuses to start a worker where `bwrap` does not run. Not set, the worker runs open there
  and the server writes a warning. `off` opens it.
- The terminals and the agents a person opens by hand stay open: that person is in front of them.
- A plan a person launches, from its card or in the words of a chat, saves its accepted work on the working branch, as the
  plans of a lead do. Two models compared on one plan still wait in their copies, because only one of them must land.

## Consequences

- The network stays open: the models are there. A worker can still send out what it can read, which is the project.
- `localhost` is part of that network. A program there that asks for no password, such as a browser with its debug port
  open, still obeys a worker. Closing it needs a network of its own with a way out only to the model.
- A provider with a login that renews itself needs the OpenCode database of the user, and that one worker sees that
  folder with its other logins.
- An order that needs a tool from another folder of the home fails, and says that the file is not there.
- Workers of other runtimes are not fenced yet.

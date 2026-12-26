# TeamSwarm: which free model does the work

TeamSwarm measures the free coding models every night and asks them again during the day, so it knows which one
answers now and how well it writes code. Kepler asks it for the model of an order that says `model: auto`.
Everything else stays in Kepler: the order, the copy of the project, the check, the review and the saving.

It is off until the server is told where the tool is:

| Variable | What it does |
| --- | --- |
| `KEPLER_TEAMSWARM_CMD` | Path of `teamswarm.mjs`, or of a command that takes the same options. Node must be on the `PATH` of the server. The Task board also shows its noticeboard. |
| `KEPLER_TEAMSWARM_CHOOSES=1` | Orders with `model: auto` start on the model it names. |
| `KEPLER_TEAMSWARM_ORG` | The one organization that sees the noticeboard. Without it, the first one claimed on the server. |
| `KEPLER_TEAMSWARM_PROJECT` | Shows the noticeboard of one project only. |
| `KEPLER_WORKER_MODEL` | Stays behind the chosen model: it is tried next when that one fails, and it does the work alone when TeamSwarm names none, fails or takes more than ten seconds. |

With `KEPLER_TEAMSWARM_CMD` set, a model whose last probe got no answer is left out of the chat's menu and never
reviews, unless no other reviewer is left. The list is read again every five minutes.

An agent of the team that has a model of its own keeps it. Otherwise an order that names a model keeps that one.

## See that it works

1. `node <path>/teamswarm.mjs --scegli file README.md` prints one model.
2. Ask the lead of a project for a small change. Its order says `model: auto`.
3. When it ends, the report of the order names the model that did the work, as `models=["opencode/…"]`. It is the
   one of step 1, not the one of `KEPLER_WORKER_MODEL`.

When the tool cannot answer, the log of the server says `TeamSwarm chose no model; the configured ones stay` with
the reason.

The free models of one provider often share one limit of requests. When it is reached the provider refuses, and
the models of `KEPLER_WORKER_MODEL` go on.

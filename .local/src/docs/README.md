# Cross-repo doctrine

This directory, deployed as `~/.local/src/docs/`, holds the rules that span more than one repo, one doc per subject. A repo's own doc keeps only its specifics (where its picker lives, its runners, its store accounts) and links to the doc here for the rest, never restating a rule. The knowledge base (`~/.notes/knowledge/`) holds hubs that link to these docs plus what we learned that they do not say.

The front door to the agentic system is `~/.config/agentctl/ARCHITECTURE.md`: the map of every plane, flow and instrument, whose Layers section places each piece on the four layers of an agentic system ([agent-layers.svg](agent-layers.svg) is its picture). Start there for a question about the fleet. Start here for a rule a change must meet.

| Doc | Its one job |
| --- | --- |
| [agent-queue contract](../agent-queue/docs/contract.md) | The main verbs of `agent-queue`, the only writer of the work queue's store, and the guard on dropping the human's work |
| [analysis-streams.md](analysis-streams.md) | The method every analysis stream and cleanup pass follows: baseline, finding, fix at the cause, re-measure, report |
| [api-clients.md](api-clients.md) | How every repo calls a third-party API: one paced client per provider, shared budget, backoff, bounded retries |
| [capabilities.md](capabilities.md) | What an agent does itself and what only the human does, so an ask hands the human only a human-only action |
| [ci.md](ci.md) | CI doctrine for every repo: tiers, the merge gate's budget, what a red gets |
| [cli.md](cli.md) | The one CLI grammar: `kblab <noun> <verb>`, its standard verbs, flags and exits |
| [dashboards.md](dashboards.md) | What a dashboard shows and how to add or change a tab, section or tile (hub, agent-web, waybar, Grafana) |
| [factory.md](factory.md) | The factory definition: stages, routes, workers and merge gates in one file, what a project may change and what the loader refuses |
| [fleet-dispatch contract](../fleet-dispatch/docs/contract.md) | What `fleet-dispatch` does with the queue: run, start, session record, urgent items, fill, reap, fleet workers |
| [fleet-states.md](fleet-states.md) | The session states: buckets, activity, the close verdict (the state document's schema and readers: [fleet-state.md](../fleet/docs/fleet-state.md)) |
| [judges.md](judges.md) | How a judge or scored runner is graded against each lane's ground truth |
| [layout.md](layout.md) | Where code, tooling, config, tests and docs go in a repo; `repo-layout-check` checks it |
| [lifecycle.md](lifecycle.md) | Which step a piece of work is at, from idea to verified, and each step's template and check |
| [machine-mode.md](machine-mode.md) | How much of the workstation background work may use, in four modes |
| [planning.md](planning.md) | What every plan answers, per project type; `agent-queue plan-standard` checks only its Epic, Phases, Chain and Owners rules |
| [priority.md](priority.md) | The four priority words, every scale that keeps its own field, and what is critical per system |
| [release.md](release.md) | What every release is held to across repos: gates, tags and versions, proof of live, rollback, who takes each public step, per store |
| [release-windows.md](release-windows.md) | How versions are numbered and cut, and the release window (sprint) each open version runs as |
| [roles.md](roles.md) | What a role must have before another model may take it: a rung, a checker, a rating, a score, cross-family review, safe routes |
| [rust-advisories.md](rust-advisories.md) | The scheduled Rust dependency advisory scan, its negative control and troubleshooting |
| [rust.md](rust.md) | The rules for the Rust we write, each with its why and the lint or review that enforces it |
| [settings.md](settings.md) | The settings registry, the overrides and windows `settings` lays over each default without a PR, and where the hub shows them |
| [skills.md](skills.md) | What every skill, command and agent file holds to; `skill-drift` checks it |
| [stage-checks.md](stage-checks.md) | How a stages.md Check cell is written and run, its helpers and evidence, and how `--file` files gaps |
| [stages.md](stages.md) | How mature a project is, what each stage must have, and the check that proves it |
| [standards.md](standards.md) | The agent runtime's rules, each invariant or provisional, with the test that fails when it breaks |
| [stores.md](stores.md) | The verbs every list store answers, where a dropped entry lives, and `store-verbs-check` |
| [systems.md](systems.md) | What each part of a project is and the criteria that say it is built to standard |
| [ui.md](ui.md) | How every UI we build looks, web and TUI |

A new doc gets its row here in the same PR; `tests/unit/lsd_index.bats` fails on a doc with no row and on a row with no doc.

# What reads the queue

Which programs read and write the queue, and the views built on it. It describes `.local/src/hub-core/src/queue.rs`, `.local/src/agent-web/` and `.local/src/fleet/src/bench/`.

## How the rest of the system meets the queue

| Part | Reads | Writes |
| --- | --- | --- |
| `agent-queue` | the store ([store.md](store.md)) | the store (the only writer) |
| `fleet-dispatch run`, `reap`, `fill` | the store, board rows (fill only), agent-panel, asks | through `agent-queue`; board rows are started and closed by `notes ptask` |
| `/one-shot` | `AGENT_QUEUE_ITEM`, or the item it adds with `add --running` | `pr:` and done on its item, and a board item's row, through `agent-land --item`, or `agent-queue move done --status ok` when it has no PR |
| The shepherd (`fleet-lead` pass, `shepherd` skill) | the store, `state.json` | `agent-queue add --from shepherd --want human` after planning a task with the human, which files a `#requested` board row (exit 5, [admission.md](admission.md)); `fleet-shepherd check` files the shared-red owner the same way ([doors.md](doors.md)); it never starts a session |
| `fleet-sessions` | `session:` on running and review items | `state.json` |
| `hub-core::queue` | `agent-queue list --json` and `stats --json`, never the files | nothing itself; drop and bump run `agent-queue`. The one typed reader the views share |
| agent-web, hub TUI | `hub-core::queue` | through `agent-queue` |
| `fleet-bench` | `agent-queue stats --json --since` (`queue`, the scorecard's Queue section), `list --json --state active` (`board`, `chain`, `prs`, the sample's session holds) | its own documents |
| `agentctl-briefing` | `hub briefing --md`, which reads the queue for Delivery and Needs you | the briefing |
| Agent boards | | board rows; a row reaches the queue only by promote: `fill` on a timer, or a human (Start on the Board tab, `fleet-dispatch promote`) |

## Views

All of them are views of the store through `hub-core::queue`; adding one never adds a list.

- The Flow tab, agent-web `#flow` and the hub TUI's Flow tab (`hub --once --tab flow`). Its sections are declared in `TABS` of `.local/src/hub-core/src/layout.rs`. `flow` is the rail of the states and arrows of the pipeline, with the picked entry's panel under it. `state` is one table of the items in the state the rail picked, with re-rank on an active row; an item an ask holds is an up next row whose hold names the ask. `candidates` is the agent board's panel, the board rows promote would take next. The other sections are the inbox, the intake `gates` and their `intake` trace, and the dispatch `controls`.
- The Flow tab's actions and feed: each state's `actions` in the pipeline name the action-table rows its rows offer (`.local/src/hub-core/src/action_table/item_rows.rs`: Return to board, Cancel, Back to queue, Reopen, Hold this repo). An ask's answer cards are on Home's Needs you, the one list of asks; Log's Work keeps the finished history. Every change goes through `agent-queue`, and agent-web's SSE `queue` event fires on a recursive notify watch of the queue store (`.local/src/agent-web/src/watcher.rs`). The compose box posts the `item-add` row of `/api/action`.
- The Tasks tab, agent-web `#tasks` (`GET /api/tasks`, hub-core `tasks::all`): every task at every stage as one list of one row type, `tasks::Row`, read over the inbox lines, the board rows and the queue items. A label is a query key, one name each (`LABELS` in `.local/src/hub-core/src/tasks/join.rs`: `project`, `owner`, `stage`, `type`, `area`, `priority`, `tier`, `size`, `epic`, `source`, `worker`, `account`); any other tag is `tag:<x>`. The Flow tab's tables read `GET /api/tasks/{stage}`. Log > Work reads `GET /api/tasks/work`, which is `hub_core::worklog::page`, the page the hub TUI draws too. A view that keeps its own task row type fails hub-core's one-task-type test (`.local/src/hub-core/src/tasks/one_type.rs`).
- agent-web, what a session needs: a running or review row shows its session's pending question (the same dialog card as the Sessions pane, with a reply box and the `approve-plan` action for a plan dialog) and its open asks, answered in place through `/api/send` and `/api/asks/answer`. Open session jumps to the Sessions pane for the transcript. The Sessions list still loads eagerly: the row match (`qAgent` in `.local/src/agent-web/static/queue.js`) needs it.
- agent-web's Sessions > Shepherd pane: the shepherd's transcript and a compose box. `GET /api/shepherd` finds the live pane by the agent-panel `shepherd` tag, which is set only while the `@shepherd` lease is live, and the pane says "No shepherd armed." when there is none.
- `fleet-bench queue [--json]` prints the last `BENCH_QUEUE_DAYS` (7) days: done by outcome, PRs, per day, wait and time to PR. The scorecard's Queue section adds active now, per day, and outcomes by project and by source. The morning briefing carries the `queue` line.
- `fleet-bench requests [--json]` prints the human's urgent requests, a plan chain as one row, then what finished since the last rundown. It heads every shepherd summary, and `fleet-shepherd log --rundown` writes it into each record.
- CLI: `agent-queue list`.

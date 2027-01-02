# The fleet state document

The session states (activity, bucket) and the close verdict are in [fleet-states.md](../../docs/fleet-states.md).

Each sessions tick writes `~/.local/state/fleet/state.json`: `state_doc` in `sessions/tick.rs` builds it, `driver/write.rs` renames it into place. This page is its schema, its readers, and the labels and stages it puts on screen.

## Schema (version 2)

The top-level keys, in the order `state_doc` writes them (pinned by `state_doc_writes_its_keys_in_order_with_the_header_and_vocab` in `sessions/tick.rs`):

| Key | What it holds |
| --- | --- |
| `schema` | 2; bumped when a field changes meaning or is removed |
| `generated_epoch` | when the pass that wrote it started (epoch seconds) |
| `generated_at` | the same, ISO 8601 UTC |
| `host` | the machine that wrote it (`FLEET_HOST`, `this_host` in `fleet-store/src/hosts.rs`), where a session whose `host` is null runs; null when unset |
| `vocab` | `{buckets[], finished[], in_progress[], idle_min}`: the one bucket order (what needs the human first), the buckets whose work is done, the ones at work, and the idle line (`FLEET_IDLE_MIN`) a reader compares a session's `idle_min` to, so no reader keeps its own list |
| `unreadable[]` | sources this pass could not read (agent-panel, a PR store, agent-ask, a run ledger, fleet-bench eta, the overdue rule); facts from them are missing, not false |
| `silent[]` | `{host, why}`: a worker this pass could not read, whose sessions are missing |
| `sessions[]` | one object per live session: the session list's JSON row (`json_row`) plus its eta and overdue verdict |
| `main[]` | `{repo, id, reason, fact, nudged, escalated, owners[], wait_until}`: a NIGHTLY or CHECKOUT row (a default branch whose latest CI run failed, with the sessions whose merge is a suspect, or a deployed checkout off it); `wait_until` is the epoch the shepherd leaves a NIGHTLY row until, else null |
| `shared[]` | `{test, id, reason, fact, nudged, escalated, owners[]}`: a SHARED row, a test red on several branches at once, with the live sessions in those worktrees |
| `asks[]` | pending asks: `{id, project, kind, question (160 chars), task, created, session, claude_session, recommend, judge}`, plus `judge_rule`, `audit_of` and `judge_level` when set (`ask` in `sessions/tick.rs`) |
| `stopped[]` | the dispatch hold that has stood for `DISPATCH_STARVED_MIN`, else empty |
| `counts` | `{bucket: n}` over `sessions[]`, every bucket named and an empty one 0; the shepherd's own pass is not counted |

Adding a field does not bump `schema`. Readers ignore fields they do not know. A fact the pass could not establish is `null`.

### A session object

`json_row` in `sessions/board.rs` writes each row, its keys grouped by `head_fields`, `repo_fields`, `time_fields`, `who_fields` and `tail_fields`; `sessions` in `sessions/tick.rs` adds `eta`, `eta_epoch` and `overdue`. The close verdict adds `pct` and `close` (fleet-states.md).

| Field | What it holds |
| --- | --- |
| `bucket`, `reason` | the stage and why (fleet-states.md) <!-- derived: buckets --> |
| `target`, `pane`, `session_id`, `cwd`, `branch` | where the session runs |
| `close_sent` | the shepherd has claimed its window close; not a nudge, so it never sets `nudged` |
| `blind` | a source its row reads failed this pass (see below) |
| `takeover_paged` | the shepherd paged the human after a failed takeover at its current fact; false once the fact moves on |
| `pr`, `pr_state`, `ci`, `behind`, `conflicts`, `dirty`, `ahead` | its git and PR facts |
| `idle_min`, `age_min` | minutes since its last entry, and since it started |
| `context_tokens`, `context_window` | tokens in context, and the window they fill (agent-panel `context_window`; null for a model it does not know) |
| `plan_file`, `phases_done`, `phases_total`, `next_phase`, `phases`, `finished`, `blockers[]` | its plan; `blockers[]` is every reason `finished` is false, empty when it is true |
| `nudged`, `escalated`, `owners[]`, `dispatch`, `labels[]`, `activity` | what the shepherd and dispatch did, its labels, its activity word |
| `fact` | the key the shepherd nudges once per (see below) |
| `asks`, `parked_asks`, `outside_asks`, `own_asks` | its pending asks, how many of those the human parked, how many of the rest a session outside its item filed (the shepherd does not nudge it about those, and Home lists the ask's row alone), and every unanswered ask it or an earlier session of its item filed, or anyone filed for its item (the ask's `task:`) or about its PR (`about_pr:`) |
| `prs[]` | `{repo, number, state, merged_at}` for each PR its own `gh pr create` or `gh pr merge` printed; `state` null when the repo's list did not reach it |
| `time`, `active_min` | where its minutes went (see below) |
| `compactions`, `topic`, `doing`, `said`, `account` | agent-panel's summary (`topic`), its last tool call (`<Tool>: <description>`, never a Bash command), its last text, clipped |
| `main_red` | true when its repo has a red `main[]` row, false when green, null when unreadable or not in git |
| `item` | `{slug, is, row}` (plus `also`, `at` when set) for the queue item it works, else null |
| `by` | who started it (see below) |
| `project` | the canonical name `agent-core project for-path` gives its cwd |
| `host` | null on this machine, else the worker it runs on |
| `activity_line` | the ACTIVITY column on Fleet and Sessions: `activity` in `sessions/health.rs` names its words and their order |
| `in_plan_mode`, `in_manual_mode`, `attached` | agent-panel's flags: plan mode, Claude's `default` (investigate-only) permission mode, its window is the one a client is looking at |
| `open_job` | what its open background shell waits on, such as `gate`, `queue` (a gate waiting for its landing turn), `test`, `build`, `wait` (an event, such as `journalctl -f`), `hung` (`sessions/waits.rs`) |
| `wait_min`, `wait_repo`, `wait_pr`, `wait_project` | a landing wait: minutes its gate has waited, and the repo, PR and project it lands when not the session's own |
| `phase_runner`, `phase_queued` | the session running the queue item that holds its next phase; whether that item is still queued |
| `wake` | the soonest thing that will wake it by itself, in words ("a one-shot cron <id> at Fri 04:33", "+N more"), else null |
| `quiet_before_min` | null unless `kblab dispatch restore` reopened its pane: the minutes it was quiet when its server was last seen |
| `model`, `harness` | the model id of its last assistant turn (null before one), and the harness running (claude, codex, opencode, agy) |
| `wait_until` | null on a session row |
| `eta`, `eta_epoch` | fleet-bench's expected finish, `HH:MM` today or `Day HH:MM`, with its basis short (`eta_cells` in `sessions/tick.rs`); absent with no estimate |
| `overdue` | null, or the verdict on its open plan phase (see below) |

`project` is the one project name: every reader takes it from the row and none strips `-agent-N` off a name. The same value is the last cell of the `watch.log` lines (`project - -> trader` when a session first appears), which is how the sessions `stages` view and `day-log` name the project of a session that has ended.

`fact` is bucket and reason without a trailing `, carrying on`, plus ` @<branch>` with a PR, an error's ` at <minute>`, and a conflict's merge base (` base <sha12>`) or else an open PR's head (`@<sha12>`). `Fact` in `sessions/tail/mod.rs` builds it; `fact_key` in `shepherd/marks.rs` decides when two facts are the same.

`time` is `{work_min, gate_min, test_min, jobs_min, human_min, parked_min}`, the session's closed gaps classified by `agent-core` `transcript/time_use.rs` with the commands `~/.config/agent-panel/time-use.conf` names. A gap under `WORK_GAP_SECS` (5 minutes) is work; a longer one counts by what was still running, or by what ended it. Parked means nothing ran and leaves the reason open. The open gap is not counted; `idle_min` shows it. `active_min` (`active_min` in `sessions/board.rs`) is the work time the overdue rule and fleet-bench read: work, gate, test and jobs minutes, plus `idle_min` while its open job is a gate, test, build, checkout, subagent or other job; never human or parked minutes.

`blind` is set when a source its row reads failed this pass (the PR store, the run ledger, agent-queue, gh); the source is named in `unreadable`. Its bucket is still computed, so a session whose PR the store could not read reads STALLED. fleet-bench counts a blind STALLED sample as BLIND, never as stalled session-hours, and the shepherd neither nudges nor takes over a blind STALLED row.

`by` is `dispatch`, `resume`, `ask` or `hand`, or null for the shepherd's own pass. It is the queue item's `origin` through `derive_by` (`fleet-store/src/queue/items.rs`), the one map, which `kblab item list --json` also puts on each item; `hand` also covers a session with no item or an item that names no origin. A session whose item went back to the queue reads the item's `last_by`. No reader maps an origin itself.

`overdue` is `{phase, name, age_min, expected_min, limit_min, escalate_min, basis, plan_target}`: a phase that has worked twice its fleet-bench estimate and at least `FLEET_OVERDUE_MIN` (60) minutes of work time, on the session running it. The rule, its age and its exceptions (a queued phase, a landing wait, no base yet) are in the doc comment of `overdue` in `sessions/tick.rs`. No reader compares an ETA to a clock of its own. A runner job's overdue (hub Fleet) is a different rule.

Every run fact (`main[]`, `activity_line`) comes from the run ledger `~/.local/state/ci/runs.jsonl` through `schedules-sync runs`, so it lags a run by up to one sync, and a repo the ledger does not sync has no run facts. fleet-dispatch counts as live no `queue` session, no NEEDS session waiting on the human, no CHAT session in plan mode past the idle line, and no STALLED session with `takeover_paged` (`waits` in `fleet/src/live_sessions.rs`).

### Worker rows

A worker's row has the target `<host>@<server>/<session>:<window>`, so no local session matches it. Its git facts and its wait facts are read on the worker in the same ssh call as its agent-panel rows (`agent-core hosts worker-panel`, `fleet/src/sessions/worker_panel.rs`), so a gate it runs reads WORKING by the same rules as a local one. Its PR comes from this machine's PR store through the clone here, matched by `owner/repo` in any case (a Forgejo clone serves its GitHub mirror's checkout). `behind`, `conflicts` and its plan phases are not read on a worker. A row whose worker sent no git facts, or whose repo has no clone here, is in `unreadable`; a worker that does not answer drops its rows and is named in `silent`, never read as gone.

The same read is published beside the document as `worker-panel.json` (`{at, ttl, rows, silent}`, `panel_doc` in `fleet-store/src/hosts.rs`, each row without `wait`), the one read of the workers' sessions each minute; agent-web looks a worker's session up there and uses ssh only to act on one. A snapshot past its ttl reads as stale, never as an empty answer.

## Readers

| Reader | Reads |
| --- | --- |
| `kblab session list` (`list_view`, `sessions/views.rs`) | `generated_epoch` (past `FLEET_STATE_STALE_SECS` exits 1 naming `--fresh`), `vocab.buckets`, `main`, `shared`, the list columns per session |
| hub-core `session_table::count` (the one session count) | `sessions` less the fleet's own, by bucket and host, and `silent`; `?/?` when unreadable or stale |
| the Sessions card (hub-core `cards::sessions`) | the live rows less the fleet's own and the parked, and `silent` (Missing machines) |
| `claude-acct` (`src/acct/lives.rs:others`, other machines' sessions on an account) | `generated_epoch` and `silent` (stale, or a silent machine: no working cost is published), and per session with a `host`: `account`, `harness`, `activity`, `idle_min`, `model` |
| `fleet-bench sample` (agent-core `fleet_state.rs:fresh`) | `generated_epoch` (stale makes the sample BLOCKED), and per session its progress fields |
| `sessions preflight` (`fleet/src/session_registry/preflight/`) | `vocab`, and per session `session_id`, `cwd`, `project`, `host`, `bucket` |
| hub and agent-web Sessions tab | the whole document, plus the segments of `~/.agent/shepherd/watch.log` (`watch.d/`) for the change feed |
| agent-panel `rows --sort`, the phone widget | `vocab` |
| the shepherd (`kblab shepherd list`), In flight, agent-web `etaText` | `overdue` and `eta` per session; `unreadable` |
| hub-core `capacity`, hub Sessions BY column | `by` per session |
| `day-log` (the live day) | per session PR, CI, plan and project facts; `main` and `asks` |
| tmux fleet view (`fleet/src/fleet_view/`) | `bucket` by `target` |
| tmux window names (`driver/publish.rs`) | `bucket` and `labels`, copied onto each window |
| `hub bar --json` (hub-core `bar.rs`, the waybar chain chips) | the sessions on running queue items |

Runner and watch state are not in the document: each has its own contract file (`~/.local/state/agentctl/<name>/last-outcome`, `~/.local/state/watch-companion/<name>.state`).

## Labels and stages on screen

Labels live in `~/.agent/shepherd/labels/<session id>`, one per line, and nowhere else. The window options are a display copy, never read back as fact. Each tick's sweep (`prune_ledger` in `shepherd/marks.rs`) removes a label file unseen `FLEET_LABEL_GRACE_H` (24) hours, so a reboot that briefly reads no rows keeps a `manual` hold, and a nudge entry or close claim unseen `FLEET_LEDGER_KEEP_D` (14) days. `kblab session label-clear <full id> label=<name>` removes a gone session's label at once.

| To | Do |
| --- | --- |
| Tag a session | `kblab session label-add <who> label=<name>`; `kblab session label-clear` clears it. `<who>` is a target, a tmux session or `self` (the live row in this pane, or `$CLAUDE_CODE_SESSION_ID` outside tmux) |
| See a session's stage and labels in the status bar and the Prefix+w tree | Nothing: each tick sets `@fleet_stage` and `@fleet_labels` on its window and `.tmux.conf`'s `@fleet_fmt` draws them. STALLED red, LANDED and DONE green, PARKED dim, CHAT uncoloured, labels in orange brackets; WORKING and NEEDS print nothing |
| See how many sessions sit in each stage | `hub sessions` (the Sessions tab). The bar's running chip (`.config/waybar/chain.sh`) counts only sessions on running queue items, one hover line per machine (`machine_line` in hub-core `chain.rs`) |
| See the fleet on the phone | The Home Assistant widget shows `hub phone --json`, published as `summary/overview` by `agent-mqtt-publish` |
| See a label change at once | `label` sets the window option itself; a session too new to be in the document gets it at the next tick |

| Problem | Fix |
| --- | --- |
| The agent panel shows no stage or labels, or an ended session's | Run `fleet-sessions store windows` there and read its error; if `~/.local/state/fleet/state.json` is old, check `fleet-state.timer` on the lease holder |
| The phone widget says `<chip>: the chip printed nothing` | Run that chip by hand (`.config/waybar/<chip>.sh`): it crashed or printed no JSON |
| The Sessions card lists Missing machines, its count `-` when no session was read | The lease holder could not read that machine. From the holder (`kblab lease show`), `ssh <host> true`: on `Permission denied`, authorize the holder's key with home-config `authorized_keys_extra`; on a timeout the machine is down or asleep |
| A chain chip reads `?`, its hover `the newest summary/bar is <N>m old` | The lease holder stopped sending the bar: check `agent-mqtt-bar.timer` (`agent-mqtt-publish --bar`, every minute) there |
| A chip hover says `mosquitto_sub is not installed`, or that it cannot reach the broker | Install `mosquitto`, or set `AGENT_MQTT_HOST` in `~/.config/agent-mqtt.env`. Otherwise the broker or network is down, or the laptop is off the LAN |
| The projects chip reads `?` and its hover says no projects document was sent or the newest is old | On the lease holder, `agent-mqtt-publish --full` reads `hub projects --json` every five minutes; `--bar` refreshes it on a new dispatch record each minute. Diff runs repeat the last send. Check `systemctl --user status agent-mqtt-publish.timer agent-mqtt-bar.timer` and run `hub projects --json` there to see its failure |
| The bar's Next count trails dispatch | The minute `--bar` tick refreshes `summary/projects` when `row-state.json` advances past `board.sorted.as_of`. Check both timestamps and the publisher's result on the lease holder. Rows filed since that record show as `unsorted` |
| `N:`, `P:` and `S:` read `?`, or the hover says the rows are not sorted | `row-state.json` is unread or over 60 minutes old. Check that a dispatch pass ran on the lease holder (`fleet-dispatch stopped`); a pass writes it |
| `xN` shows on the Projects chip | N agent rows are stuck, for a reason the hover names (`board_count.rs:group_of`); an agent repairs the row or its gate |
| A row's group looks wrong (it waits, but its gate is met) | The groups are as old as the last dispatch pass. `fleet-dispatch row-state --dry-run --json` on the lease holder says what the next pass will write |
| The bar's inbox or Board count differs from the inbox page | The bar trails by one `agent-mqtt-bar` tick (1 min) plus the notes sync to the lease holder. A longer gap means one of them is broken: compare `hub bar --json` with `kblab board show` there |
| `agent-mqtt-publish.service` fails with `timeout` | Time `agent-mqtt-publish --dry-run`, the snapshot; the rest is one send per message. A slow reader is cut off at `AGENT_MQTT_READER_TIMEOUT` (25s), so a longer run means a slow broker or a held publish lock. Never raise `TimeoutStartSec` |
| `fleet-state.service` times out while load is high | The unit's `CPUWeight=1000` gives the tick its CPU ahead of the agent scopes; check `systemctl --user show fleet-state.service -p CPUWeight`. Never raise `TimeoutStartSec`; `journalctl --user -u fleet-state.service` times each run, and `tests/unit/fleet_state_refresh.bats` pins the unit's steps |
| A tick spends many CPU seconds across Unity worktrees | `dirty_paths` (`fleet/src/checkout_work.rs`) reads dirt with one index reader; check the per-tick CPU in `journalctl --user -u fleet-state.service` |

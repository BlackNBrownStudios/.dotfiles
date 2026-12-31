# The Flow tab, element by element

What each part of agent-web's Flow tab (`#flow`) shows, the question it answers, where its number comes from, how old it can be, and which stall it can show. Read it before changing the rail, and when the page and the fleet disagree. The README's Flow tab row says how the routes fit together; this doc is the per-element map.

Paths are under `.local/src/` and a code ref is `path symbol`, with no line number, so a change elsewhere in the file leaves it right (`tests/unit/flow_doc.bats` checks that the file exists and a line there defines the symbol). The registry is `the pipeline of `~/.config/agentctl/factory/factory.json`` (private repo): only its states and arrows carry a `question`, quoted below; the other questions are this doc's.

## The four clocks

The page mixes four reads of different age, and its "as of" covers only the second.

| Clock | What it feeds | How old it can be | Where |
|---|---|---|---|
| Live queue | the up next, running, on a PR and done counts, the tables below the rail | 60 s (the queue cache, 15 s floor on a `queue` event) | `agent-web/src/queue.rs QUEUE_SECS` |
| The board feed (`notes board --json`: `inbox.total`, `totals.board`) | the inbox and backlog counts, the same figures the bar and the inbox page show | 30 s (the kept feed, cleared on a board write) | `agent-web/src/board.rs KEPT`, hub-core `flow.rs Board` |
| Snapshot `~/.local/state/agentctl/pipeline/pipeline.json` | the stages table, every facts grid, moves grid, problems fold, link counts | 10 min (`fleet-bench sample`), red past 30 min | `hub-core/src/flow.rs STALE_SECS`, read uncached per request at `hub-core/src/pipeline.rs read` |
| The lease holder's MQTT feed | the head line and the verdict lines | 30 s cache over Prometheus; a pass is late after 45 min | `agent-web/src/queue.rs VERDICT_SECS`, `hub-core/src/queue_verdict.rs PASS_LATE_SECS` |
| The synced dispatch store's `pass-steps.jsonl` | the pass line on the dispatch node and the Dispatch now block's last pass | as old as the holder's last pass plus a store sync; the same on every machine | `hub-core/src/pass_health.rs read` |

The browser re-reads `/api/flow` every 60 s (`agent-web/static/queue.js FLOW_REFRESH_MS`), so a line can be one poll older than its clock.

## Elements

Pain is the stall the element can show when it is working; "none" marks a removal candidate for P3 and P4 of plan `nothign-is-running-parallel-shore` (Subtract First).

### Inner tabs: Work and Stats

The tab has two inner tabs (`hub-core/src/layout.rs TABS`), each under the rail, since picking a node or link is how either moves between stages. Work (`#flow`, `#flow/work`) is the picked entry's panel head, `agent-web/static/flow.js railPanel` (title, state pill, question, controls), then the stage table or the panel that replaces it, and the sections below. Stats (`#flow/stats`, `agent-web/static/queue.js qStats`) holds what Work used to show over the table: the head line and the verdict lines (`agent-web/static/flow.js railStats`), the stages table, the picked entry's snapshot figures (`agent-web/static/flow.js railFigures`) and the lanes fold. The verdict lines, the stages table and the lanes fold are described once in hub-core (`hub-core/src/flow/stats.rs`, `hub-core/src/flow/lanes.rs`); agent-web draws them with `agent-web/static/page.js viewParts` and the TUI queue page with `hub-tui/src/pagedraw.rs`, under a STATS heading. The stages and the lanes are read only while Stats shows. The Stats button carries a count of the red and amber lines it holds, red when any is red (`agent-web/static/flow.js railFlagged`), so a held dispatch still shows on Work. A section link (`#flow/candidates`) opens Work and scrolls there; an item link (`#flow/<slug>`) opens the item on Work.

### Header and head line

| Element | Question | Field and writer | Refresh | Pain it shows |
|---|---|---|---|---|
| Head line | Where does work stop or pile up now, why, and who owns the move out? | `Rail.head`, picked by `hub-core/src/flow.rs worst`: a held link or stopped state (red), then a paused link (amber), then the pile, `hub-core/src/flow.rs pile_rank`: the most up-next items the last pass held on one cause against the largest 24h in-out gap of an in-flight state past its bound (a day's ordinary growth is no pile), worded "Bottleneck: on a PR, 24h in 20, out 2: land failed, checks: fast tier (19). Owner: agent-land." The owner is the pipeline `owner` of the arrow out of that state. A verdict line or a past-bound state is said on its own node or link, never as the head; drawn on Stats by `agent-web/static/flow.js railHeadLine` | 60 s poll over the snapshot and the feed | The stage where work piles up, its top cause and the move that drains it (P4). Running and waiting have no arrow owner, so their head names none |
| "as of" age | How old are the snapshot figures? | `Rail.as_of` and `Rail.stale` from `hub-core/src/pipeline.rs as_of_label` and `hub-core/src/flow.rs snapshot_age`; drawn by `agent-web/static/flow.js railAge` | 10 min snapshot | A dead `fleet-bench sample`. It says nothing about the feed or the queue, which have their own clocks |
| Grafana link | Where is the trend? | `agent-web/src/tasks.rs rail` | none | none; a link to the trend |

### Nodes (states)

A node is a pipeline state with a `chip`: inbox, backlog, up next (`queued`), running, on a PR (`review`), done. Up next is only the queued items that can start (`hub-core/src/queue.rs Item::held_by` is the one rule). A queued item something holds (an ask, a date, another item, a named hold) is held: the held chip under the rail lists it, and up next says how many there are; a state with no chip would fold into the one it is said under (`hub-core/src/flow.rs fold_parts`). A node is built by `hub-core/src/flow.rs node` and drawn by `agent-web/static/flow.js railNode`.

| Element | Question (pipeline) | Field and writer | Refresh | Pain it shows |
|---|---|---|---|---|
| Inbox count | Where does a new line wait until intake routes it? | the board feed's `inbox.total` through `hub-core/src/flow.rs Board`, one of `hub-core/src/tasks/join.rs SOURCED` | 30 s (the kept feed) | A pile intake does not route |
| Backlog count | How many rows are open on the agent board, and how many start next? | the board feed's `totals.board` through `hub-core/src/flow.rs Board` | 30 s (the kept feed) | The Waits fact names why; `?` when dispatch's record is old |
| Up next count | Which items can dispatch start as soon as there is room? | the table total, `hub-core/src/tasks/join.rs stage_counts` over the agent-queue items nothing holds | 60 s | Which ones a cause holds: the node's sublines are the last pass's `held` by cause, top `CAUSE_SUBS` (ar-10156; before it, the 9 gate holds and 3 memory holds of 2026-12-17 did not show here) |
| Running count | Which sessions are working now, and how old is the oldest? | `stage_counts` | 60 s | Volume only. ar-10121, 9 h with no PR, showed nowhere: no per-size run budget exists yet to call one past it (P4 left it to a follow-up) |
| On a PR count | Which items wait for their PR to merge, and why do they fail to land? | `stage_counts`; the sublines in its panel name the land failures by cause and link the oldest PR | 60 s | 20 waiting PRs with 19 fast-tier land failures now read as "failed checks: fast tier 19" |
| Done count | What finished today, and how did each one end? | the queue's done today | 60 s | Output falling, if you know the usual |
| Sublines | Is this stage past its bound, and what holds it? | Drawn in the picked state's figures on Stats, never on the rail node (one number and one word); a subline with a place of its own is a link in Work's panel control row. `hub-core/src/flow.rs subs`: "past bound, +N in 24h", up next "N held" and its held causes, running "N stuck", on a PR its land failures by cause (`hub-core/src/flow.rs land_failed_subs`, top `CAUSE_SUBS`, "failed checks: fast tier 19") and its oldest item by its PR, linked, or by its slug with "no PR" (`hub-core/src/flow.rs oldest_pr`, `Sub.href`); drawn by both hubs (`hub-core/src/flow/figures.rs subs`), and in Work's panel as links | 60 s over the snapshot's `score` and the queue | A stage over its p90 bound; why PRs fail to land. The up next count is every item that can start, which is more than one pass has room for |
| Stages table | What moved through each stage in 24h? | A row per node on Stats, under the verdict lines, on the shared table (sortable, `f` view keys): in and out in 24h, wait p50 and p90, work held and its share of the in-flight work, and the top reason work stops there, whole. `hub-core/src/flow/stats.rs stages` via `agent-web/src/flow_lanes.rs get_stats`, drawn by `agent-web/static/queue.js stg`. An unread snapshot is one line saying why, never a table. A land failure is not a reason here: on a PR says it in its sublines (`hub-core/src/flow.rs land_cause`). A figure the snapshot lacks is a blank cell, never a 0. Written by the `*_step` functions in `fleet/src/bench/pipeline/steps.rs` | 10 min (the snapshot), read while Stats shows | In against out shows a pile; a sort by wait p90 puts the slowest stage first |
| Tone | Is this stage stopped or past its bound? | `Node.hot` (the snapshot's `score` past its bound) draws it hot with a "past bound" subline; `hub-core/src/flow.rs node_head` makes a stopped runner the head. Each entry's tone and state word are `hub-core/src/flow/mark.rs Pick::tone` and `Pick::word`, sent on every node and link, so `agent-web/static/flow.js` draws them and works neither out | 60 s | A stopped runner, a stage past its bound |

### Links (arrows)

A link is a pipeline arrow: intake, promote, dispatch, land. Built by `hub-core/src/flow.rs link`, drawn by `agent-web/static/flow.js railLink`.

| Element | Question (pipeline) | Field and writer | Refresh | Pain it shows |
|---|---|---|---|---|
| Intake pill and count | Does triage file each inbox line as a row, join it to its twin, send it to a sheet or drop it? | `Link.count` from the snapshot's `forward` events; `Link.state` from the `#intake/paused` tag | 10 min count, hold per request | Intake paused or idle |
| Promote pill and count | Do board rows pass admission and move to up next as fast as there is room? | count from the snapshot; hold from the `promote` agent-hold resource | 10 min, hold per request | Promote held or slow |
| Dispatch pill and count | What starts an up-next item in a session, and what holds it back? | count from the snapshot; hold from the `dispatch` resource (`#dispatch/off`) | 10 min, hold per request | Only the switch. It read "on" while no pass on ctl-hel1 finished. P2 adds the holder's pass health |
| Land pill and count | Do finished items merge and close, or stall on a red gate? | count from the snapshot; hold from the `land` resource | 10 min, hold per request | Land held. Not why PRs fail to land |
| Hold and Release click | Can I stop this move? | `agent-web/static/flow.js railClick` writes a 4 h hold (`agent-web/static/flow.js RAIL_HOLD`) | on click | none; a control |
| Tone | Is this move held or paused? | `hub-core/src/flow.rs link_head`: "Bottleneck: X held." red, "Bottleneck: X paused." amber, the head over any pile | 60 s | A held or paused switch, nothing else |

### Verdict lines

Read from the lease holder's MQTT topics (`summary_dispatch`, `runner_fleet_dispatch`, `watch_queue_starved`, `summary_shepherd`, the account room reason) in one Prometheus query, `hub-core/src/queue_verdict.rs query`, and judged by `hub-core/src/queue_verdict.rs from_series`. Placed on their node or link by `hub-core/src/flow.rs seat_said`, described by `hub-core/src/flow/stats.rs verdict` (unplaced lines first, each named by its node or link, its cause linked, with its runner's Run now control) and drawn on Stats by `agent-web/static/flow.js railStats` and in the TUI by `hub-tui/src/flowline.rs`.

| Element | Question | Field and writer | Refresh | Pain it shows |
|---|---|---|---|---|
| Starve and pass lines | Is dispatch starting work? | `from_series`: "No dispatch numbers on the feed" with the first link into Prometheus that is down (no mqtt_* series, no agents topic in 20 min, no `cc:agents_topic_live` rule, or no host sent summary_dispatch; the query's `probe` counts, `hub-core/src/queue_verdict/feed_probe.rs`), "Dispatch paused", "The last pass started nothing", "No dispatch pass in {dur}"; the starve wordings at `hub-core/src/queue_verdict.rs starve_says` ("sat ready too long", "stopped over an hour") | 30 s cache, 60 s poll | That nothing starts. Not why: a pass that judged every item held reads like one that started nothing; a pass stopped before its start step shows in the room line below |
| Holder's pass line | Can the lease holder finish a pass? | `hub-core/src/queue_verdict.rs with_pass` over `hub-core/src/pass_health.rs read` of the synced `pass-steps.jsonl`: a stopped pass is "{host}'s last dispatch pass was stopped at {run}, {age} ago" (amber) or "{host}'s last N dispatch passes were stopped before they ended" (red, 2 or more that started nothing, `pass_log::steps_cut`), each naming its slowest step; a stop older than `PASS_LATE_SECS` is stale, an amber "no pass has ended since" line that keeps Run now; a finished one is an ok "Last pass on {host} {age} ago" line; an unread file is "No pass health" | 30 s cache; drawn when Prometheus is unread too | A holder whose unit stops every pass at its 30 min, the step it spent them in, on every machine (ar-10155) |
| "Run fleet-dispatch now" button | Can I kick a pass? | `run` (`hub-core/src/queue_verdict.rs run`) for the `blocked` and `starved` keys | on click | That a hand pass may help. While the holder's last pass was stopped `hub-core/src/queue_verdict.rs with_pass` takes it off every line and says the host cannot finish a pass |
| "The last N pass(es) were stopped before starting anything" (red) | Did passes even reach the start step? | `hub-core/src/queue_verdict.rs cut_line` over `dispatch.passes_cut` while `dispatch.runnable` is over 0, `fleet/src/dispatch/pass_log.rs steps_cut`: one host's newest passes in `pass-steps.jsonl` stopped with `started` 0 | 30 s; the holder's stopped pass line replaces it | Passes stopped in reap for hours (2026-12-17 on ctl-hel1). The old "N could start: a limit holds them" line is gone (P3): `could_start` (`fleet/src/dispatch/headroom.rs now`) is now the count `pick_item` would start, free slots against runnable items less those the last pass recorded held |
| Gate vocabulary | Which gate holds work? | The `.config/fleet-dispatch/gates.tsv` ids, one list: `fleet/src/dispatch/headroom.rs` `held_kind` and the `dispatch.room_held_<id>` facts (`hub-core/src/queue_verdict.rs HELD_FACT`), and `pick_item`'s kinds through `fleet-dispatch/lib/core.sh pass_held` | 30 s | none since P3 deleted the `GATES` list (slots, load, account, assess, other) |
| Flapping, shepherd and account lines | Is a writer undoing reap, are shepherd lines unhandled, has an account no room? | `from_series` | 30 s | Those faults, each on its own line |

### Inbox controls

Hub-core `hub-core/src/flow/inbox.rs` describes the waiting panel: runner state, project switches, partial read errors, columns and triage control markers. `GET /api/tasks/inbox` sends those parts with the filtered task rows and their `detail`. The web draws them through `page.js`; the TUI draws the same parts through `pagedraw.rs`. Each hub retains its approvals and action-table execution.

A click on a waiting line opens it in place: its whole words, the row it was filed as (a link to the row's task page, when the intake record says one was opened), the writer (its `#from/` tag, else who the record says captured it) and source, where it waits, its age, the kept answer, its steps in the intake record and its twins. The steps are `GET /api/log/intake` narrowed to the line's trace id (`intake_review::Line::trace`) over the record's 7 days; the twins are `GET /api/intake/twins`, `notes ptask <p> similar --epic --json` (the shortlist `notes ptask add` checks), read only on open. An outbox line has no project until triage routes it, so it shows no twins and says why.

The inbox panel has Inbox and Dropped views. Edit changes a waiting line's words and preserves its details. Drop moves it into its store's `## Dropped` section with a reason. Dropped shows that saved section, including drops synced from another host; Restore returns a line to its original store. The selected view and its filters stay in the URL.

`GET /api/intake/dropped` reads `notes outbox dropped --json`, `notes inbox dropped --json` (the captures) and each project's `inbox dropped --json` verb with its profile. The shared table uses the `d` query prefix. The read is cached for 60 seconds and cleared by outbox/settings events and intake writes. Failed sources show errors beside the rows that could be read.

Every write uses the existing action table: `outbox-edit`, `inbox-edit`, `outbox-drop`, `inbox-drop`, `outbox-restore`, `inbox-restore` and `captures-restore`. These run the store's CLI with `--exact` and the displayed raw line. Project actions also carry profile and sheet owner. A changed line is refused instead of selecting a different line by a saved position.

| Symptom | Check | Action |
|---|---|---|
| Waiting rows and controls disagree | Check the shared inbox description and the task rows in the same response | Reload; control targets must index that filtered page |
| Edit or Restore says no line matches | Another writer changed or restored the displayed line | Reload the view and choose the current line |
| Dropped lists a source error | The named CLI could not read that store | Run the shown command, fix its reported error, then reload |

### Panels and figures

Picking a node or link opens its panel head on Work (`agent-web/static/flow.js railPanel`) and its figures card on Stats (`agent-web/static/flow.js railFigures`), with the snapshot's age on top. Hub-core describes the figures once (`hub-core/src/flow/figures.rs`: stopped line, question, facts, moves table, problems fold, the age note) and both hubs draw that description: the web through `page.js` (`/api/flow` sends it per entry as `figures`), the terminal through `hub-tui/src/pagedraw.rs`; Dispatch now and the intake panels stay on Work.

| Element | Question | Field and writer | Refresh | Pain it shows |
|---|---|---|---|---|
| Facts grid | What does this stage hold and why? | `hub-core/src/flow.rs state_facts`, `hub-core/src/flow.rs link_facts`, from the snapshot's `why` tallies (`fleet/src/bench/pipeline/steps.rs pass_why`) | 10 min | Held and failed counts with their reasons, the clearest cause text on the page today |
| Held at gates now, Gate waits 24h | Which gates hold work, and for how long? | Held at gates now: `hub-core/src/flow.rs gate_lines` over the last ended pass's `held` (`hub-core/src/pass_health.rs held`), each `pick_item` kind with its cause and count ("hold 9, memory on razer-laptop 3"), written per item by `fleet-dispatch/lib/core.sh pass_held` to `pass-held.tsv` and folded into the pass-steps line. Gate waits 24h: `fleet/src/bench/pipeline/gates.rs gate_rows` over the chain log's `skipped` events | 30 s held, 10 min waits | Only on the dispatch link's panel; the same `held` gives the up-next node its top 3 sublines (`hub-core/src/flow.rs CAUSE_SUBS`) |
| Promote lines | Is promote keeping up? | `hub-core/src/flow.rs promote_lines` | 10 min | Promote stalled, or holding and refusing rows |
| Moves grid | Where does work leave or loop back? | `hub-core/src/flow.rs seat_moves` over the pipeline's loops and exits; described by `hub-core/src/flow/figures.rs moves`, drawn by both hubs | 10 min | Rework and drops. The `capped` exit has no writer left (intake has no daily cap), so it counts 0: a removal candidate in the pipeline |
| Problems fold | What went wrong in 24h? | `hub-core/src/flow.rs problems`, 4 shown (`hub-core/src/flow/figures.rs problem_fold`, drawn by both hubs) | 10 min | Failures by item |
| Stopped line | Is this runner stopped? | `hub-core/src/flow.rs stop_text`, from `fleet-dispatch stopped --json` in the snapshot | 10 min | A runner stopped by hand |
| Dispatch now (`#flow/controls`) | What did the last pass do, under which limits? | `hub-core/src/pass_health.rs last` over the synced `pass-steps.jsonl` (host, run time, outcome and gate, starts, slowest step, stops in a row); limits from `headroom.json`; described by `hub-core/src/flow/controls.rs now`, drawn by both hubs | read while the panel is open; capacity cached 60 s | A pass the unit stopped before it ended, and on which host, on every machine |
| Intake panel | What came in and what intake did with it, per hour? | `hub-core/src/intake_trace.rs hours` via `agent-web/src/intake.rs hours`; described by `hub-core/src/flow/gates.rs hours`, drawn by `agent-web/static/intake.js intakeHours` and the hub TUI | 60 s cache | Intake refusing or not starting work |
| Intake trace (`#flow/intake`, was Log's Intake) | Which steps did each line that came in take? | `hub-core/src/intake_trace.rs read` via `agent-web/src/intake.rs get`; drawn by `agent-web/static/intake.js intakeTrace` under the intake panel | kept per window until an `outbox` event or 60 s | A line the gate refused or left for you, and where a line stopped |

### Below the rail

| Element | Question | Field and writer | Refresh | Pain it shows |
|---|---|---|---|---|
| Stage table | Which items sit in this stage? | `/api/tasks/<stage>`, the same list the count comes from | 60 s | Each item, sortable by age |
| Lanes fold | How long has each item sat? | On Stats, under the figures: `hub-core/src/flow/lanes.rs section` (the fold, its count, its note and the `l` table) via `agent-web/src/flow_lanes.rs get_lanes`, read only while Stats shows | 60 s | The oldest items per stage |
| Backlog candidates | What would promote pick next? | `fleet-dispatch suggest --write`, described once by `hub-core/src/flow/backlog.rs section` and drawn by both hubs: agent-web over the board-joined rows (`agent-web/src/tasks.rs staged`), the hub TUI over the snapshot's own (`hub-core/src/tasks/join.rs candidate_row`) | 1 h cache | none for stalls; a planning view |

## Reading a stall: 2026-12-17

On 2026-12-17 the page read 4 running and 198 up next, and nothing on it said what was wrong. Here is what was true, and which element should have said it.

1. Until 10:36 razer-laptop held the dispatch lease. Every pass started nothing: the 3 items only the holder can run waited on its memory (11 GiB of its 20 GiB slice was leaked /tmp files), and 9 of the 12 runnable items were held by a start gate. The page showed "12 could start: a limit holds them, not the machine", from `could_start`, which counts free slots against runnable items and not what `pick_item` would start. The holds by cause were only in the dispatch panel's Held at gates now, and only on the holder.
2. From about 11:00 the lease sat on ctl-hel1: 4 cores, load 52, rebooting while it was provisioned. Its passes at 11:16 and 12:25 were killed at 1800 s; reap's settle-after alone took 567 s. The dispatch pill read "on". A red "sat ready too long" line offered "Run fleet-dispatch now", which cannot help while the holder cannot finish a pass. The holder's name was only in the promote panel; pass time and stops were nowhere.
3. 20 PRs waited, with 19 land failures on fast-tier checks and 19 that left main's merge queue in 24h. "On a PR" showed them as strip text cut at 44 characters.
4. ar-10121 (the list.sh temp fix) had run 9 h with no PR. No element shows the oldest running item past its budget yet: no per-size run budget exists to measure it against.
5. 98 board rows had no judge verdict, wait p50 7.8 d: the backlog strip said "no verdict yet 98".

To read a stall today: check the "as of" age, then open the dispatch link's panel (Dispatch now reads the synced store, so any machine shows the holder's last pass; Held at gates now still reads the lease holder, `fleet-dispatch hosts --live` names it), then run `fleet-dispatch run --dry-run` there for the per-item holds. P2 to P4 of the plan bring each of those onto the rail on every machine.

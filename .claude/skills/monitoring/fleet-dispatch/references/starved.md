# Steering, starvation and the dispatch numbers

## Steering the fleet onto projects

No project ranks another's work. Two levers steer the fleet, each in one place.

- A row's own priority orders its work: board picks rank by the feed rank (due, priority, age), the queue by `agent-queue list --order` (`.local/src/fleet/src/queue/order.rs`). There is no project ladder: `notes projects --prio` takes only `focus` and `normal`.
- `#prio/focus` turns a project's sprints on and ranks nothing. Set it with `notes projects --prio <p> --set focus` or `P` on the hub Projects tab; `notes projects --prios` lists it; clear it with `--set normal`. A focus always ends: `--set focus` writes a `Focus until:` head line (`--hours`, default 4, at most 24). agent-web's Projects list shows it in its Focus strip.
- `headroom` names the focus projects and how many runnable items they hold; `stats` publishes `focus_projects`.

## The queue order

A `red` item, then `urgent`, then `sprint`, then the human's `#requested` items, then item priority, then the class mix, then age.

- The class mix is `~/.config/fleet-dispatch/classes.json` while `on`: inside each bucket the class furthest under its `share` of the items started in `window_days` goes next (history moves a class at most 20 places), and a class with nothing queued gives its turns to the rest (`order.rs` `mix`).
- A class may name `projects` (matched after `tags` and `from`, before `kinds`) and a `min_live`. While fewer of its items than that run, its first startable item is `short`: it goes ahead of the other classes in its bucket and keeps free run units from later non-urgent items. Why: light fleet work would otherwise fill the units while heavy game work waits for its 2. It starts nothing past the free units.
- `agent-queue mix` shows each class against its share, its live items against `min_live`, and the starved ones (runnable, none started in 3 days). `list` caches each done day's counts under `~/.cache/agent-queue/mix` (`AGENT_QUEUE_MIX_CACHE`); `mix` always reads live.

## `fleet-dispatch starved`

Exit 1, with a `reason:` line naming each branch it tripped on, when for `DISPATCH_STARVED_MIN` (60) minutes:

- a dispatch hold stopped every pass (the runner's `held_since`, ended by any start, so it counts only passes that started nothing);
- an urgent or high queue item was runnable and no run pass started anything; an urgent one from the human trips even under a dispatch hold or load;
- every real pass held its fill on a board behind origin while it had rows to pick (`fill_held_record`);
- board rows no verdict covers waited with no verdict written, the human here or away, except while a start is in the window;
- the pass's row-state record failed to write on the last two passes or more (`row_state_failing`);
- no run pass started anything and more than half the live dispatch sessions read STALLED (`stalled_most`); `kblab session verdicts` gives each one's verdict;
- the last two `unowned.jsonl` records both read above 0, route ran after the first, and some row no move takes is unowned on both (`unowned_streak`);
- a slug sits in two active queue files (`queue_twins`), or a queue item is held on its own row's dead gate (`held_queued`);
- an item is held on an ask no answer can release (cancelled, gone, or answered another way).

What a fleet-lead pass does on a trip is the SKILL.md section "Starved queue".

Exit 2 with `unreadable:` when the open rows could not be read and nothing else trips. Each run writes its branches to `starved.json`, which `stats` publishes as `starve_<branch>` for the hub's starve line. The Sentinel watch `queue-starved` runs it, and its trip reaches the fleet-lead pass as a `watch:` due line.

After the reason, it lists the stuck rows of the last pass's row-state record (`stuck_rows`): rows gated on what can never clear, or that route did not move on two passes in a row. Reap settles answered and cancelled asks first, so what lasts there is a missing ask, a re-posed ask cancelled again, or a human-sheet row. A hand drop that moves a row's work writes `--why "moved: agent rows <id>, <id>"` so gates follow it (`follow_moved_gates`).

`fleet-dispatch stopped [--json]` exits 1 with one line when a hold has stopped every pass for that long: how long, why, what clears it (hub Home and the briefing show it), then one line per held stage.

## Stalled rows

- `fleet-dispatch sprint-stalled` exits 1 naming each agent row of an open sprint that has gone `DISPATCH_STARVED_MIN` with no active item, session, open gate or child, with its last verdict; 2 on a failed read; 0 under a dispatch hold. First sightings are in `~/.agent/dispatch/sprint-stalled.tsv`; the watch `sprint-stalled` runs it. Its owner reads `kblab dispatch list` for each row and fixes what holds it: a stale verdict, a tier no worker takes, or a `#plan` row inbox-plan has not taken. Queuing the row clears it.
- `fleet-dispatch requested-stalled` exits 1 naming each open `#requested` agent row the human asked for that has sat 72 hours (from the row's board date) with no active item, pending gate, open child or hold, leaving out off projects; 2 on a failed read; 0 under a dispatch hold. Each line gives the age, why nothing started it and the last verdict. Its owner starts the row or reports why it cannot. `fleet-bench chain` prints the oldest one's age as `requested_unstarted_h`.

## `fleet-dispatch row-state`

`fleet-dispatch row-state --dry-run [--json]` gives each open agent row its Board contract state (`~/.config/agentctl/QUEUE.md`, Board contract), its group (next, planned, scheduled, human, stuck, started) with the reason, and the owner that moves it; unowned rows first, then counts per state and owner and `board_unowned_rows=N`. It exits 1 above 0, 0 at 0, 2 on a failed read.

- Off the lease holder it runs on the holder, whose checkouts decide which projects dispatch lists. When the hop fails it exits 2 and adds the last pass's count from the synced KPI log (`unowned_last`).
- Each real pass appends its count to `~/.agent/dispatch/unowned.jsonl` after route, so a row the pass moved counts as moved (`unowned_record` in `rowstate.rs`). It is a report: `route` moves the rows.

## `fleet-dispatch stats`

One JSON object for the feed (HA sensor "Dispatch queue", Prometheus): runnable items and the oldest one's age, starts, dones and fails by the hour, reap moves, and items reaped `DISPATCH_FLAP_MOVES` (3) or more times in an hour. To answer "is dispatch moving", read these counts.

- `sprints`: one object per open sprint with `size`, `rows_in`, `rows_out`, `opened`, `due`, `slots` and `days_left`; left out, never `[]`, when the board is unreadable.
- `board_projects`: the agent board per project, `open`, `filed_today`, `closed_today`, `closed_7d` and `days_left` (open over the 7-day shipped average), built in `src/dispatch/stats.rs`.
- `stats --room` prints only `room_slots`, the slots fleet-bench places queue items on, from the copy the holder's pass pushed.

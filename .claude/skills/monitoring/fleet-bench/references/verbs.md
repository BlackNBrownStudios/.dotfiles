# Reading the verbs

Flags and exit codes: `fleet-bench --help`. This file says what each output means and what it leaves out. Every verb here is read-only unless it says it writes.

## Kept reads

`kpi`, `rules` and `ledger`, plain or `--json`, answer from the last run of the same read (`native/kept_run.rs`, under `~/.local/state/fleet-bench/kept/`), since each takes minutes at high load.

- Under ten minutes old it is the answer. Older, up to `BENCH_KEPT_MAX_S` (a day), it still answers while one refresh runs behind. Past that, or with `--live`, the read runs now.
- Each `sample` pass refreshes the read tried longest ago once it is six hours old (`KEEP_S`). Every dotfiles-autopull pass runs `fleet-bench kept-step` too.
- Off the fleet lease holder, `kpi` is the holder's kept answer over ssh, or `unreadable: <why>` with exit 2, never a local recompute. `BENCH_HOLDER_HOP=1` answers here. `ledger` and `rules` read this machine's own sources.
- A terminal gets the age on stderr. Every other option (`--check`, `--at`, `--trend`, `--vitals`, `--new`) runs now.

## Flow of work

- `flow`: phases in against phases out (default 24h): ticked, added and removed by plan edits, plans started. A plan is its file name, so a later session that takes one up `resumed` its phases, and those are not `in`. The last line says `draining N/h` or `not draining`; `--hourly` is the burn-up.
- `throughput` (default 2h): runs/h, editor-hours, merges/h per project, each pool's queue and load per core. A project it could not read is listed on a `merges unread` line. Any slot, hold or pace change states this number before and after.
- `pipeline`: where every item sits, by the stage registry's states (the factory definition's `pipeline`, `~/.config/agentctl/factory`). Per step: WIP, age p50/p90/oldest, in and out over 1h and 24h, from `notes log --steps --json`. Each step and stage carries a `score` (its measure over its bound) and a `verdict` (`ok`, `near` at 0.8, `over` at 1, `-` with no bound).
- The pipeline measure for a step is its age p90 (bounds: `step_age_bound` in `pipeline/snapshot.rs`). For the `dispatch` stage it is how long the runner's hold has stood, against `DISPATCH_STARVED_MIN`. For `intake`, how long inbox-triage has stood stopped, against `INTAKE_STOPPED_MAX_MIN` (360). The `headline` names the worst one, stopped first. The same numbers are the `agent_chain_*` gauges.
- `pipeline --check`: `inbox-age` trips on an inbox line older than `BENCH_INBOX_LATE_MIN` (24h); `chain-lag` on an urgent or high chain's handoff p90 past `HANDOFF_P90_MAX_MIN` (60); `ask-hold` on a queued item a pending ask names with no `ask/<id>` hold tag.
- `queue`: the agent queue over `BENCH_QUEUE_DAYS` (7): items done by outcome, waits (median, p90), time to PR, what could start now. Every number is `agent-queue stats --json`, which owns the store and the formulas; `--json` passes it through.
- `landing`: when a queue item lands, from its project's items of the 7 days before it (`fleet-store/src/queue/landing.rs`). `landing score` (in nightly-measure) scores each project; a project shows a time only at 30 or more items decided and 75 to 95% landed by the 85% time. Hubs draw it as a row's WHEN.
- `waits`: how long a burst's CI jobs waited for a runner (default the dotfiles fast tier, last 2h), from `schedules-sync jobs`. GitHub only, since a Forgejo job never names its runner. It serves ci.md "Queue waits".
- `epics`: per project, ideas to verified; per epic its step, plans, rows, items and PRs, `idle_h` and `blocked_by` (the steps from its head row to the cause). Gathered by `native/epics_run.rs`, computed in `epic_idle.rs`. It gives no date.
- `requests`: see SKILL.md, Where to look.

## CI and repo sections

- `review`: counts the CI runs of every PR session-outcomes lists as merged, from its first commit to merge, into `pr-ci.jsonl`. The window is 24h, or back to `review.last` when older, at most 7 days, so a missed night is counted by the next pass. A PR in a repo the run ledger does not sync (`schedules-sync repos`) is left out with a count; one merged after the ledger's last sync waits for the next pass.
- A repo with a `sections` block on its tracker in `project-map.json` (`repo`, `gate` workflow path, `roots`) also gets every PR merged there, claimed or not, with its sections, gate runs, gate reds and `green_lost` (a green head a later commit replaced).
- `sections`: per section of such a repo over 7 days, most gate hours first: PRs, first-try share, gate reds and minutes per PR, greens lost, and the claiming session's cost per PR. A PR counts in every section it touches, so sections sum past the All PRs row.

## What pays off

All read queue items finished in `BENCH_QUEUE_DAYS` (7) and the `outcome` agent-queue stamped at close (landed, no-pr, unrated, failed, cancelled), never a predicate of their own.

- `models [--by class,role,lane,harness,account,factory]`: per model and run type, by the `model:` dispatch stamped at start. Columns: done, returned, landed, no PR, unrated, failed, landed rate with its Wilson 95% interval, first attempt, escaped per landed (reverted or fixed after merge, over `BENCH_ESCAPE_DAYS`), cost and cost per landed PR, CI red per PR and first pass (from `pr-ci.jsonl`), points per PR. Canary items have their own column. Redo comes from model-lane's log. This is what a lane graduates or demotes on; the demote is `model-lane`'s. `--by` also splits by the item's harness or its sessions' account; `--by harness,account` is the parity scorecard, which adds Ends, tokens per item, hard errors per item and Tested.
  - `--by factory` splits by the hash of the factory definition the item's last start ran on (`factory:`, `unstamped` when none), so it compares cost, rework (escaped) and first pass between versions of the definition; a class or factory split has no Redo or Runs, which model-lane counts per run.
- `skills`: per skill, the items one of whose sessions ran it (a Skill call or a slash command): landed rate, held (no revert), CI red, fixed after fix-ci, reds held. `all items` is the baseline. Most items run `wind-down`, so read a skill against the baseline, never as a grade.
- `sizes`: per size over 28 days, work minutes p50/p75, minutes per weight point and the measured weight; under 10 items reads `too few`. It never changes the `WEIGHTS` in notes-cli; that is the human's decision.
- `sources`: per source in `kblab acct list`: used percent with its provider hold, points (the sum of each 15-minute rise in its weekly used percent), dollars, landed PRs, and the ratios. A source whose points series covers less than the window reads `12.3 (2.6d of 7)`. This is the instrument for burn by source.
- `landed`: a project's items landed in `LANDED_DAYS` (14), tagged by kind, source (the `inflow` rule) and target (`kpi`, `red`, `requested`, `why/<reason>`, `none`), with dollars, held and reds per group.

## Boards

- `board [--json] [--vs FILE] | --tree`: the board-cleanup report. Per board, open agent rows by category (priority, doing with no live item, untriaged, no brief, no points, no epic, older than 14 and 30 days) and `notes doctor --projects` findings. `--vs` prints before and after. `--tree` lists every open row of both lanes as epic trees with who holds each.
- `inflow`: every open agent row of a project attributed to its source (the ingest `origin`, else its `#from/`, else `self-check` or the writer; `pre-log` before the record's first id), then arrivals per day and how they ended.
- `churn`: agent-runtime per day: dotfiles merges, rows filed, closed, dropped, reopened, and follow-ups a session filed itself. `--check` exits 1 when filed beat closed on each of the last 3 complete days (the `runtime-churn` watch), 2 when the chain event log is unreadable. Merges come from `origin/main`, so unfetched merges are missing.
- `room`: whether the boards hold more than `board_days_max` days of work. Information only: no filer holds on it.
- `prio-defaults`: the open rows the last priority pass missed (no priority tag or no `#why/`), by the filer that wrote them. A fix lands at that filer.

## Counts and gates

- `ledger [--check|--unlisted]`: runner confs, timers, files with a direct headless `claude -p` outside agentctl-run (`launches_direct`), verdicts, pending and stale asks (`ASK_STALE_DAYS`, 14), open rows. `--check` fails when runners or timers pass `~/.config/agentctl/ledger-baseline`, or a launch file has no row in PIPELINES.md "Model calls outside agentctl-run". To add a runner or timer, retire one or add a dated baseline line in the same PR; a launch needs its table row.
- `gates`: the gate changes merged in the last 7 days (`gate-guard report`): what passed each (the `gate-change` label, a `review` status, or neither), reviewer fails and reverts. `--file` files the weekly inbox report, which `day-log nightly` does on Sunday nights. A repo in `~/.config/gate-report/repos` it cannot read is named, never skipped.
- `asks [--write]`: every pending ask from `hub needs --json`; `--write` also writes `asks.md` for the briefing. "What is waiting on me" is answered by the table in `comms-standard`, not this.

## Health and reds

- `health [--coverage]`: one row per part of the fleet (the sections and Flows rows of ARCHITECTURE.md, less `~/.config/agentctl/health-exclude`) with the Sentinel watches whose `flows:` names it. A part is ERROR, TRIP, TRIP/Q (under a live quarantine), OK, or UNCOVERED. A stale or unreadable watch counts as ERROR, so a dead Sentinel is never GREEN. Exit 1 on any TRIP or ERROR. `--coverage` lists uncovered parts and `flows:` names that are no part; the `fleet-health-coverage` watch runs it hourly. Tag a watch with `flows: [Part]` in its manifest (`sentinel-manifest parts` lists them).
- `bottleneck [--check stalled|waiting|pools]`: the Bottlenecks table the Scorecard reads. `stalled` (the `fleet-bottleneck` watch) exits 1 on a session stalled unbroken past `stalled_session_hours_max`; `waiting` (`fleet-waiting`) on one waiting on the human past `waiting_session_hours_max`; `pools` (`pool-wait`) on a pool whose mean job queue wait over the last 24h of completed runs passes `pool_wait_mean_minutes_max`. `stalled` skips held, blind and paged sessions; `waiting` skips only held ones. GitHub's own runners are their own pool, `github-hosted`. Exit 2 on a stale sampler, an unset bound or a failed Prometheus query.
- `reds [--json]`: each red fix queued in the last `REDS_DAYS` (7) against what is red now: `queued`, `fixing`, `needs merge`, `fixed`, `still red`, `came back`, `alert route`, `owned`, `cleared`, `cancelled`, `no fix`. A `looping:` line names each red queued again after 2 or more closed items. Its KPIs are `reds_unfixed` and `red_fix_min_p50`. A cleanup hold it cannot read prints `unreadable:` first and makes `reds_unfixed` read `?`.
- `chain [--check] [--kpi <key>]`: the work-chain KPIs counted now (`KPI_CHAIN`, [kpis](kpis.md)). A full count takes minutes, so `--kpi <key>` reuses a count up to `CHAIN_SNAPSHOT_MAX_S` old; `chain --check --kpi <key>` is the probe of that key's `chain-<key>` Sentinel watch. Only a fault KPI (a count a fix clears) gets a watch; a trend KPI shows only here. An unreadable source leaves the KPI `-`, and `--check` then exits 2 naming it, which Sentinel reads as UNKNOWN.

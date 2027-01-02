# A dispatch pass, in order

What `kblab dispatch run` does on the fleet lease holder, and what `kick` does between passes. Constants without a conf key live in `.local/src/fleet/src/dispatch_constants.rs`; conf keys in `~/.config/agentctl/agents/fleet-dispatch.conf`.

## Kick: the event path

- `fleet-dispatch kick` starts the queued items that fit the gates and room, with no reap, triage, judge or board fill. Why: an add or a close should start work in seconds; the timer is too slow for that.
- Events rewrite `~/.agent/dispatch/.wake`: a queue add or close, a hold release, an answered ask that releases items, `store-sync` (a pull of queue changes on the lease holder) and a fleet state write that lowers the live count. `fleet-dispatch-kick.path` then starts the kick unit (`journalctl --user -u agentctl@fleet-dispatch-kick.service`).
- Launches go in waves (`start_round_run`): at most `DISPATCH_LAUNCH_FAIL_RUN` until a start works, then the rest; the whole round at once when the last wave on that host worked within `DISPATCH_LAUNCH_TRUST_S`.
- A wake that lands during a round runs another round, up to `KICK_ROUNDS` (3). A wake the kick never read starts the next kick when it stops (`dispatch_rewake`, the unit's ExecStopPost). A kick stands down while a pass holds the lock (`kick_yields`).
- Event files `agent-queue` writes to `~/.agent/queue/events/` (start an item the human waits on, pull the rows behind an ok close) run through `fleet-dispatch-events.path` and `serve-events` (`src/dispatch/events.rs`).

## The lock

A pass that finds the pass lock taken settles NOOP while the holder is working, and FAILED with a `dispatch-blind` event naming the holder once it has run past `DISPATCH_LOCK_STALE_S`; `coordinate` step 4 says what to do then.

## 1. Reap

Reap settles each item whose session is gone (`fleet-dispatch reap`, `kblab dispatch reap`).

- Gone means its tmux session ended, or agent-panel lists no Claude in it, or none of the hub sessions it lists (`sessions:`) is live. A parked pane, a non-claude agent, an item younger than `DISPATCH_REAP_GRACE` (600 s) and an empty or unreadable panel are never gone. An item in review that handed off awaiting its PR's checks has ended whatever its pane does; on a peer host its own Claude, asked there, says whether that session is closed or, missing in two reaps, is a later shell of the same name and left open.
- A Claude missing from the panel needs a second witness: a reap at least `DISPATCH_REAP_CONFIRM` (120 s) later that also misses it (`reap-miss/<slug>` under `~/.agent/dispatch/`). A live process for one of its session ids (`~/.claude*/sessions/<pid>.json`) overrules both. Why: one missed panel read closed live work.
- An item whose session is gone closes, or moves to `review/` while its PR is open. A queued item whose PRs all merged while a gate held it closes done ok (`queued_merged`, `dispatch/landed.rs`). A session gone by name only, while the item's newest Claude (or its Codex run, on this machine) still runs, was renamed: the item stays running (`run_moved`, `dispatch/settle.rs`).
- An item with no PR whose session pushed work its trunk lacks (`branch:`) goes back to `queued/` with `salvage:`, up to `DISPATCH_FIX_TRIES` times (`takeover_tries:`). That is how a window the shepherd closed reaches a fresh agent.
- A worker (`host:`) that does not answer for `DISPATCH_HOST_DEAD` (1800 s), while this machine still syncs and another lease home cannot reach it either (`peer_lost`), loses its running items: they requeue with `lost: <host> <sessions>` and `salvage:` from the last pushed branch.
- A machine that rebooted loses each running item started before its boot that no reap read live since (`host-live/<slug>`), and each item an OOM kill ended (`oom_killed`, noted `oom-killed on <host>`).
- A waiting Claude (agent-panel `waiting`, an open plan or dialog, a pending ask) stays in `running/`: the wait is a session status.
- A red item (`red` tag) closes ok only once its watch reads OK, and a `fix(unit): <unit> failed` item, `red` tag or not, only once `systemctl --user` no longer lists its unit as failed. One in `review/` with no PR or report left closes in its own unit `fleet-red-close-<slug>` once the Sentinel loop's reading leaves TRIP, so the live recheck never holds the pass. One whose merged fix has not cleared the red in `DISPATCH_ORPHAN_HOURS` goes back to `queued/` for a fresh session, once per merge (`red_retry:`); a second hold on that merge asks the human.
- A false close goes back with `kblab item reopen <slug>`.

### Parked PRs

`own_parked_pr` gives a parked PR with nobody on it an owner, in this order:

- Red checks: a `/fix-ci` item. A red of cancelled or timed-out jobs only, or of jobs that ran no step or failed only on the test-image pull (`PR_CI_PULL_CUT`), first gets its failed jobs rerun once per head (`rerun_tries:`).
- Green: first a headless `kblab land merge` in the transient unit `fleet-land-<slug>` (`headless_land`, GitHub items with no `partial:`, once per head), so no session is spent only to merge. When it stops, its class (`land_stop`, LAND_STOPS in `lib/end-reasons.conf`) decides the next step: a run that ended saying why gets one lander session briefed with that line, a failed start, or another host's run that host does not report live, is started headless once more, and a run that ended saying nothing is the named fault `unknown`. A head that turns green wakes a kick that runs the reap (`dispatch/greenreap.rs`). A headless land waits only while this machine goes down (its `runners.<host>` hold) or under its load; a `dispatch` or fleet-wide `runners` hold leaves it to run, since a green PR is finished work (`settle_tree.rs` `machine_down`, ar-13075).
- A merged PR gets no lander: a landing that ended without recording the merge starts again hourly (`land_merged`; `headless_at:` is its last start) until the stuck item asks the human at `DISPATCH_ORPHAN_HOURS`.
- Green, but its landing ended on a red base (`headless_land: <head> <host> red <base>`): parked with no headless start and no lander while that base reads red, one `hub-cases red-main` read per base a pass, then landed headless (`dispatch/redhold.rs`). A ledger it cannot read holds nothing: the landing reads it again. A new head is not held.
- Green or in conflict with its base, after that: a lander. A green PR in GitHub's merge queue stays parked with no lander (`merge_queue_parked`).
- Out of the merge queue: one the queue dropped on failed checks at that head gets a `/fix-ci` item, and one a person took out stays parked until a person lands it (`taken_out`).
- `DISPATCH_FIX_TRIES` tries of each per head, then one gate ask (`ask_stuck`, options retry or close, keyed by the item's `cause:` tag, else the PR) that parks the item in `queued/` on that ask (`park_on_ask`) until the human answers.
- When two live items share a PR, the one in review, else the older, owns it. Dispatch files no board row about its own items.
- A stranded PR no item names (the `pr-stranded` watch) gets an item `pr-<owner>-<repo>-<N>` from `adopt-prs` after the pass, never twice for one PR. A blocked PR (`pr-blocked`) whose item went back to its board row gets a keeper `pr-<owner>-<repo>-<N>-keep-<head>`, stamped `keeps: <that item>`: it fixes the conflict or red with fix-ci and parks, never lands, since the returned item lands it once its row clears; one per head (ar-12812). A red Forgejo PR gets no fix-ci, as a keeper or as a parked item, while its item's `after:` or its row's `#after/`, `#outbox/` or `#pr/` gate (not one on that PR itself) is open (`dispatch/blocker.rs`, ar-12972); a conflict still does.

### Stuck items and rows

- An item reap cannot settle and nothing will change (a partial landing whose requeued run also ended, a PR its forge cannot read, a done item's row with no merge proof) is logged once per reason and, after `DISPATCH_ORPHAN_HOURS` (72), gets one ask (`reap_stuck`); an open item parks on it at once (`ask_home`). Its marker is `~/.agent/dispatch/stuck/<slug>`.
- An agent-lane row started with no active item naming it follows the newest done item that names it: a merged PR closes it on merge proof, an open PR keeps it started, an ok item with no PR closes it (`agent-queue reclose`). One no done item names, filed as the story row (`item: <slug>`) of an item that works another row, is a second copy and is dropped after `DISPATCH_REAP_GRACE` (`second_story`). Failing that, after `DISPATCH_ORPHAN_ROW_HOURS` (24) it is un-started with a `failed` verdict; first sightings are in `~/.agent/dispatch/orphans.tsv`.
- `DISPATCH_FIX_TRIES` `failed` verdicts since its last `cleared` (or one marked `hold`) put an agent-lane row on its board's decision sheet with a recommendation (`ask_failed_rows`), and reap writes the `cleared` that restarts the count.
- Reap settles each answered decision-sheet line (`settle_sheet_line`) and each other `#ask/` gate answered with another option (`settle_answered_gates`); see [rows.md](rows.md), The decision sheet.
- A PR-wait park (`why=pr`) resumes once the PR store reads its PR merged, closed or red (`unpark_pr_waits`). A pass never resumes a budget, agent or human park, and never parks a running session to make room.

## 2. Gates

Each gate refuses when it cannot read its source. Every closed gate is named in the pass's line, joined by `; `.

- No `dispatch` hold (`agent-hold`), except for a `validate` item (`rows.md`, Stage switches).
- `fleet-assess` not HOLD.
- Load under `DISPATCH_MAX_LOAD` per core: on this machine the lower of the 1-minute load average and the CPU busy over the last minute (a `/proc/stat` delta, iowait counted busy); while the 15-minute load is over the line, the 1-minute load alone. Why: load average lags a spike and counts threads blocked in the kernel. The conf value is the `mid` level; the reserved machine mode (`kblab setting mode`) scales it down (`.config/machine-mode/levels`) and `headroom` prints the level in force.
- `fleet-assess` and load read only this machine, so they hold only a start here; the pass still places items on fleet workers.
- At launch, `kblab acct room` must name an account under its weekly pace, or the item waits.
- A red k3s cluster (`fleet-shepherd infra`) holds only items of a project in `DISPATCH_CLUSTER_PROJECTS`, and a harness that spends the LiteLLM gateway waits while the gateway is down. A nightly red is never a gate: the NIGHTLY row handles it.
- GitHub calls left never hold a start, and no fleet-bench finding holds one. Why: a start hold must name a slot it frees, and those free none.

### Floors and order

No floor goes past load, memory, `fleet-assess`, `agent-hold` or the reserve. Floors only lift the weekly pace refusal, and only order what starts in the free run units.

- The human floor: an urgent item `from: human`, or a fresh ask (an item from a `#requested` row whose `asked:` date is under `DISPATCH_ASK_FRESH_H`, 24 h, old, with `asker` not `agent`), starts on an account refused for its weekly pace alone. So does a ready phase of a plan the human approved, one phase a plan a pass. Why: limits never cut off the human's own work.
- A bare `#requested` is not proof the human asked: promote reads the row's channel from notes' chain event log (rowfacts.rs `asker_record`) into the item's `asker`; only focus, voice, request, meeting or a hand `--want human` read `human`.
- The class floor (`pass_order`): every red first (a tripped watch's first), then the human's urgent items and fresh asks, then items holding a red's `cause:` tag, then ready urgent or high plan phases and validate items (`chain_high` in `.local/src/fleet/src/queue/order.rs`), then `short` items (a class under its `classes.json` `min_live`, which also start past the weekly pace via `short_floor_start`), then queue order.
- No project share and no sprint slots: a sprint's rows rank first and start like any item.
- File locks: work naming a file other live work changes waits on its board row, never in the queue (`.local/src/fleet/src/dispatch/locks.rs`). Promote skips the row (`<row>: waits on file X, which Y changes`); a queued item that becomes blocked goes back at the next reap. A hand start passes every lock (tag `past-files`). An `overlaps:` line holds nothing by itself.
- Holds stop starts, never the queue: the fill still promotes. A BLOCKED pass leads with the projects its main hold covers and ends "N other items wait on run units or machine pace".

### Away

Away comes from `fleet-presence`: no keypress in any tmux client and no desktop input for `AWAY_AFTER_MIN` minutes, on this machine or on any machine that publishes to the store. The desktop counts because the human playing a test build holds no tmux client. Agents do not count: send-keys and paste-buffer leave `client_activity` alone (`tests/ui/fleet_presence.bats`). The human often sits at another machine than the one dispatch runs on, so every stowed machine's `fleet-presence-publish.timer` writes its last input to `presence/<host>` every 2 minutes and store-sync carries it to every peer. A file holds when the input was, not a verdict, so a machine that sleeps ages into away; a source that reads `unread` (usually `hypridle` not running) writes nothing and counts as here. Presence sets no limit on starts; it gates only what `human_here` guards.

## 3. Board fill

- `fill_day` (`fill.rs`) promotes each row the judge picks, one per area, with no count of queue items, once per pass and before the queue pass: `#requested` rows first, then an open sprint's. A dry run queues nothing; a promote hold promotes nothing.
- Committed rows are read every pass too: an agent row whose gates all cleared. A row whose `needs:` asks to start N days after its fix merged trades the cleared `#after/` for an `#at/` (`past_bake`, `promote.rs`).
- A project class whose `min_live` its live and runnable items still miss after the fill is logged as a shortfall (`project_gaps`).
- Candidates: every open row a worker takes, of each project at stage `dev` or later in `DISPATCH_PROFILES` that has a repo in `project-map.json`.

## 4. Judgment

- Every row not judged before goes to a sonnet call, 40 rows a call (`BATCH` in `judging.rs`), each project's best-ranked row in turn so no board starves. A pass makes one call and wakes `agentctl@fleet-promote` for the rest; two failed calls in a row end the calls.
- The judge reads `~/.config/fleet-dispatch/policy.md`. Every verdict lands in `~/.agent/dispatch/verdicts.jsonl` (kept as per-host segments in `verdicts.d/`: read it with `agent-core seglog read`, never `cat` the one path) with the policy rule that decided it (`rule`) and its call (`judge_call`). A row is judged once until its text changes or its rule leaves the policy; an agent-lane `skip` also expires after `DISPATCH_SKIP_TTL_HOURS` (12).
- A policy edit only marks verdicts stale; to re-judge the rows a rule decided, give the changed rule a new id. `workers.json` is not in the key, since picks re-read it every pass.
- A failed call, a reply naming no policy rule, or a row the retry leaves out is an `error` verdict, judged again next pass. An `error` never replaces an earlier verdict.
- The judge also sees each row's near queue items (`judging.rs` `work`: same project, active or landed ok with a PR in the last 14 days) so it can call a row a `duplicate`.
- To change what gets picked, edit the policy: the judge decides from that file.

## 5. Picks

- A pick is a verdict `dispatch`, size S or M, clear and agent-only, naming one `area`, judged no higher a tier than the row counts as, under a rule the policy still defines. Picks re-check tier, size, area and the ceiling in code.
- Never two sessions on one area: an active queue item holds its area until reap closes it.
- Rank: `#requested` first, then an open sprint's row, then a cleanup row (`kinds.json` `cleanup` on `DISPATCH_CLEANUP_PROJECTS`, unless it names shared infrastructure, `DISPATCH_CLEANUP_NOT`), then the project's `#prio/`, then a row whose repo runs on an idle CI pool (`classes.json` `idle_pool`), then `#dueMMDD`, worker order, row priority, kind (`kinds.json` `rank`, a bug first), stage, oldest `#cMMDD`. Each candidate carries a `why`; `fill --dry-run` prints it.

## 6. Launch and outcome

- Each pick starts its session with a brief that opens with its kind's `entry` (`/one-shot <row> ...` for code). See [start.md](start.md).
- A failed launch drops that item for the rest of the pass, which goes on with the items behind it; `DISPATCH_LAUNCH_FAIL_RUN` (3) failures in a row with none started end it. A start whose `wt new` finds no free worktree slot (exit 75) is no failure: the item stays queued and the pass starts no more of that repo on that host.
- The pass publishes WORKED when a session started; BLOCKED when a gate or `agent-hold dispatch` left an item waiting (amber, never a page; `queue-starved` pages); NOOP when nothing was runnable or no run unit was free; FAILED when it could not judge or start its pick. A BLOCKED line counts each cause when more than one held items.
- A WORKED pass a limit stopped while runnable items waited says `under-used: ... <limit> is the limit`. Nothing raises a limit on its own; the human picks it.
- `fleet-dispatch headroom` shows how many could start now and the margin under each limit. It counts each session started in the last `WAKE_SETTLE_MIN` minutes (pace.conf) as a core until the load shows it, since the 1-minute load lags a start. Each real pass leaves the count in `~/.agent/dispatch/headroom.json`; `stats` publishes it as `could_start`, and the waybar Dispatch chip goes amber while it is over 0.

## 7. Timing

A `run` pass ends with one stderr line, `pass steps: reap wait Ns, ... ; Ts in all`, naming each step it reached and its seconds, so a long pass names its slow step. agentctl keeps it in `~/.local/state/agentctl/fleet-dispatch.stderr.log`; a kick prints the same as `kick steps:`.

Tests for each part: `tests/unit/fleet_dispatch/` (the file names follow the part: `_reap*`, `_run_floors*`, `_run_holds*`, `_launch_route*`, `_judge`, `_headroom`).

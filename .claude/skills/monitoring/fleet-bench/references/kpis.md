# KPIs

`kblab bench kpi` prints the table over the last 7 and 28 days (`| KPI | 7d | 28d | threshold | status |`). The definitions are code: windowed KPIs in `.local/src/fleet/src/bench/kpi.rs`, the work-chain ones (`KPI_CHAIN`, marked "now", counted at read time) in `bench/chain.rs` and `bench/native/chain_run.rs`. A row with a null value carries `why`: one starting `unread:` names the reader to check; any other means there was nothing to measure.

## Reading the table

- Windows count human sessions by `updated_epoch` in session-outcomes; headless runner sessions are left out. A ratio over zero is `-` (null in `--json`).
- `kpi --vitals`: the front page, the `BENCH_VITALS` rows in order, each with the question it answers (you, outcome, quality, cost). The hub Scorecard opens with them.
- `kpi --at T` evaluates both windows as of a past time; `--trend N` prints one row a day of the 7d values; `--check ERE` exits 1 when a matching KPI is past its bar (2 when ERE matches none). The outcome rows are the history, so no KPI keeps a store of its own.
- A source that cannot be read leaves the KPI `-` or `?`, never past its bar.

## Bars

Thresholds are data in `KPI_THRESHOLDS` (default `~/.config/agentctl/kpi-thresholds`, private overlay), one `<kpi>_max=` or `<kpi>_min=` line each. A KPI with no line has status `-`, except one whose bar is a constant (`fixed_max` in `kpi.rs`). A bar is no setting: it moves only by a PR to that file, its reason in the comment above the line, and ratchet bars only move down. Readers take the bare lines through `vals::bars` (`settings.md`, "KPI bars, sessions and landing").

## Windowed KPIs

| Key | Value |
|---|---|
| `sessions` | human sessions seen in the window |
| `merged_prs` | `pr-ci.jsonl` rows a session claims, headless sessions included: the fleet's output |
| `revert_rate` | reverted within 7 days / merged |
| `interrupts_per_day` | the human's interrupts a day; a per-session rate would fall as sessions surge |
| `plan_gate_deny_rate` | plan-gate denials / exits. No bar: near 1 the posture is not landing, near 0 the gate may be too easy |
| `cost_per_pr` | session cost / PRs merged |
| `ci_red_per_pr` | red CI runs per session-claimed PR |
| `first_pass_share` | of PRs that ran a gate, the share whose gate never went red; only repos with `sections` count |
| `human_answered_per_day` | asks the human answered one at a time (not in the daily Decisions batch) a day; the `human-decisions` watch reds a breach |
| `close_to_start_p90_s` | p90 seconds from a close that left a start owed (a dispatch `room.jsonl` line showing a runnable item and room) to the next start. Lease holder only, over its tenure (`fleet-lease tenure`) |
| `red_fix_min_p50` | minutes from a red fix queued to merged (`reds`) |
| `unrecorded_model_share` | from `models`: the share of the window's items a model ran with no model recorded |

## Counted now

| Key | Value |
|---|---|
| `runners_bad` | switched-on runners whose last outcome is FAILED or STALLED |
| `failed_unexplained` | FAILED, STALLED or BLOCKED runner lines of the last 24h ending `why: unrecorded` |
| `board_open` | open and started agent rows of the active profile, automation-off projects left out. No bar |
| `board_days` | the weight of those rows over the weight closed with a PR in 7 days, divided by 7: 1 is a board the fleet clears in a day |
| `loop_dark` | finding episodes still firing that reached the human with only pages (`loop`) |
| `points_per_pr` | Claude weekly points over Claude landed PRs (`sources`); a short points series reads `4.67 (2.6d of 7)` |
| `lesson_held_share` | lessons with a sig that held / those that held or recurred |
| `repeat_start_share` | `backs:` tokens (a requeue or return of a started item, `repeats.rs`) over items first started in 7d plus requeue backs; `ledger` splits them as `repeat_starts_<class>`. Max 0.43 (measured 2026-12-30), only moving down |
| `repeat_starts_unclassed` | started-item requeues in 7d with `requeue_cause: unclassed`; max 0 |
| `systems_no_skill` | registry systems no skill names in `metadata.system` (`skill-drift --systems`). Report only |
| `owner_debt`, `unowned` | from `fact-owners count --json`: copies of an owned fact still to remove, and owned files with no Owners row (`unowned_max=0`) |
| `untracked_merged_prs` | PRs merged in `CHAIN_DAYS` (7) that no queue item's `pr` names |
| `board_orphan_started` | started agent rows no active item owns (`row_owned` in `links_rules.rs`), counted only once seen orphaned for `DISPATCH_REAP_GRACE`; `?` while a store sync is behind. One reader (`started` in `orphans.rs`) gives the count kpi, chain and ledger print and the line under the chain table naming the rows |
| `merged_open_rows` | items done with a merge whose row is still open and was not reopened; a parent kept open by its children and epics are left out; `chain` and `chain --kpi merged_open_rows` name each row and its item, and the next reap closes it. Also counted: a review or running item whose every PR merged over an hour ago (`-` when it has no row), a landing that never closed its item; the reap starts that landing again hourly. A red fix its own watch still holds (it reads TRIP or ERROR) is not counted |
| `orphan_request_rows` | open rows whose `#of/` parent is no open row, or that a merged item named as its subject while it worked another row |
| `ownerless_running` | running items with no session, less a review item with an active validate item |
| `next_up_blocked` | open agent rows whose latest dispatch verdict is a `DISPATCH_PLAN_RULES` skip over 24h old |
| `ready_unstarted_h` | while dispatch has room, the hours the oldest `ready` row has stayed ready (sightings in `chain.ready.tsv`); 0 with no room |
| `dry_room_h` | the hours dispatch has had more free run units than work to fill them (the `units` its runnable items take plus the `ready` rows; first seen in `chain.dry.tsv`); 0 while dispatch or the runners are held. Past its bound, `chain --check --kpi dry_room_h` says what the waiting rows wait on and names the asks holding the most. `improve` never picks it: filling the room is no job for a session |
| `done_inline_old` | closed rows past the Done window the nightly sweep has not rolled into `versions/` after its grace |
| `prio_default` | open rows with no priority tag or no `#why/`, filed before the last priority pass started: rows the pass missed. `prio-defaults` lists them by filer |
| `reds_unfixed` | merged red fixes whose red is still or again red (`reds`) and that nothing owns (`reds --json` `owner`: a later item, a board row, `triage`, `watch`, or `proving` until its `proves_at` plus patience); bound 0, its watch routes to fix-red |
| `request_to_live_h` | p50 hours from a human request queued to live (merged, or the first release tag holding it), over `BENCH_LEAD_DAYS` (28) |
| `landed_unverified` | open epics whose every leaf is done, waiting on proof of the outcome; standing epics left out |
| `epic_idle_h` | the most hours an open, unlanded epic with no running item has gone without a move |
| `plan_rows_loose` | open agent rows an approved plan owns no phase for; `reconcile_plans` files a phase for each such row, a held plan's too (ar-12660), so a row counts only once it has been loose for two of its passes, 30 minutes (`planlinks::stuck`, ar-13276) |
| `release_overdue` | projects a day past their target or due date with the version uncut. An alert watch: a trip files one ask |
| `version_tag_drift` | projects whose sheet version is neither their newest vX.Y.Z tag nor a next version above it |
| `doctor_fail` | `FAIL` lines in the last `notes doctor` run, less the stage-gate lines `project-stage-check` owns; `?` past 48 h, by its `# scanned` line |
| `dup_pairs` | instruction pairs two homes restate (`skill-drift --dups`). Bound 0, constant |
| `copy_stock_over` | repo copy counts over their `copy-stock-baseline` line, from the nightly `shape-grow --stock` scan; `?` past 48 h |
| `fn_over_cap` | functions over their `shape-grow` cap; bound `FN_OVER_CAP` in `kpi.rs`, a weekly burn-down |
| `chain_drift` | queue items the chain record and the queue folders place apart; read from the lease holder's record |
| `churn_merges_per_day`, `churn_filed_per_closed`, `churn_reopens_per_day`, `churn_followups_per_pr` | agent-runtime churn over complete days (`churn`). Merges a day has no bar; `revert_rate` bounds their quality |
| `bash_left` | code lines of agent-system bash on origin/main (`tests/lint-port-ratchet.py --bash-left`), beside its start in `.config/port-ratchet/ratio.conf`. Measured, never a bar |
| `code_total` (now) | read beside `bash_left`: code lines of every tracked bash, Python and Rust file on origin/main, by the same lint's `code_line` (comments and blanks out), Rust test files and test modules, tests and links left out. `bash_left` falls when one bash line becomes four of Rust; this one shows it as growth. Printed beside its start (`total` in `.config/port-ratchet/ratio.conf`, 293,083 on 2026-12-17). Measured, never a bar; `?` when the command fails |
| `queue_net_24h` | the queued step's in minus out over 24h: above 0 the queue grows |

The bounds `stalled_session_hours_max`, `waiting_session_hours_max` and `pool_wait_mean_minutes_max` live in the same file but are read only by `bottleneck --check` ([verbs](verbs.md)).


## Watches on chain KPIs

Only a fault KPI, a count one fix clears, has a `chain-<key>` Sentinel watch, routed by `~/.config/agentctl/triage-routes`. A trend KPI (a share, a p90, an age) gets none and shows only in the table. `release_overdue` is the one alert watch.

## Did a change move it

`effect <T | owner/repo#N> [--days N]`: each windowed KPI over the N days (14) before a change against the N days after it, a PR read at its merge time. Improved or regressed when it moved more than `BENCH_EFFECT_FLAT` (10%) in its better direction, flat inside that, pending until the after window ends. Many changes land in any window, so a verdict is a lead, never proof. `fleet-triage retro` applies the same rule to each claim ([triage](triage.md)).

Calls per wake (each API call re-reads the whole context) are counted by `agent-usage wakes --since <window>h --json`.

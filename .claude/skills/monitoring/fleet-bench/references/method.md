# How the numbers are made

State lives in `~/.agent/bench/` (override with `FLEET_BENCH_DIR`). The code is `.local/src/fleet/src/bench/` (sampling and scoring: `native/sample_run.rs`).

## State files

| File | One line per | Fields that matter |
|---|---|---|
| `progress.jsonl` | session per sample | `epoch`, `session_id`, `target`, `project`, `bucket`, `phases_done`, `phases_total`, `finished`, `idle_min`, `context_tokens`, `nudged` |
| `progress.d/<epoch>.jsonl` | the same rows, sealed | `sample` moves `progress.jsonl` here once it passes `BENCH_PROGRESS_SEAL_BYTES` (4 MiB), so a store sync carries only the live tail; readers read the segments in order, then the live file |
| `estimates.jsonl` | session per phase count | `made_epoch`, `eta_epoch` (raw), `per_phase_min`, `basis`; when calibrated also `factor`, `factor_n`, `cal_eta_epoch` |
| `scores.jsonl` | estimate whose session finished | `error_min`, `ratio` (both against the raw ETA), `horizon_min`, `done_bound`; when calibrated also `cal_error_min`, `cal_ratio` |
| `pr-ci.jsonl` | merged PR | `repo`, `number`, `session_id`, `merged_epoch`, `additions`, `deletions`, `ci_runs`, `ci_red` |
| `epic-idle.json` | the last `sample` pass, one document | `at`, `holds` (`ask`, `epic`, `idle_h`): the asks that hold an epic idle past `epic_idle_h_max`; the hub reads it, and past an hour old it is unreadable |
| `review.last` | review pass | one epoch: every merge before it is counted or left out for good |
| `findings.jsonl` | firing finding per sample | `epoch`, `rule`, `scope`, `episode`, `decision_class`, `evidence`, `conclusion`, `cost`, `fact` |
| `responses.jsonl` | act on a finding (`respond`) | `epoch`, `fact`, `actor`, `action`, `ref` |
| `prs.json` | one object | the last good `prs` read; `fleet-dispatch adopt-prs` acts on it for 2 hours, on a PR still at the `head` it names |
| `effect.jsonl` | KPI claim or verdict | written only by `fleet-triage` ([triage](triage.md)) |

## ETAs

- **Phase time.** Each plan file is its own timeline, so a session that starts a new plan does not count the switch as a phase. A phase is measured only when the samples saw both its start and its end, so a session's first phase on the record is never measured. When one sample sees two phases tick, the gap is split evenly. The time includes waiting on the human.
- **ETA** = now + phases left x per-phase minutes. Per-phase is the median measured phase time of the session (`basis: session-median(n)`), else of its project (`project-median(n)`), else 60 (`default`). A median is used only from `BENCH_BASIS_MIN_N` (3) measured phases. A new estimate is written only when the phase count changes, so one estimate stands for each step of a plan and is scored as made.
- **Project** is the tmux target with the server, the window and any `-agent-N` removed, so every `<repo>-agent-*` session shares one project median.
- **Calibration.** Each new estimate gets a factor: the median raw `ratio` over every score of its basis kind (`session-median`, `project-median`, `default`, `shepherd-guess`). It applies once that kind has `BENCH_CAL_MIN_N` (5) scores with a ratio, clamped to `BENCH_CAL_MIN` (0.25) and `BENCH_CAL_MAX` (4). Then `cal_eta_epoch` = made + (raw ETA - made) x factor, and every view shows it, the basis reading for example `project-median(13) x0.3 (n=23)`.
- The factor is fixed when the estimate is made, so a published ETA does not move as later scores land. The raw ETA stays in `eta_epoch` and is what `ratio` is scored against: scoring the calibrated ETA would pull the ratio to 1 and the factor would undo itself.
- **Late.** Once the newest sample is past the ETA, `eta` reads `late 2.4h` and the estimate stays as it was. `eta --json` gives `eta`/`eta_epoch` (as shown), `raw_eta_epoch`, `factor`, `late_min` and `basis`.
- **Finish** is the first sample that reads `finished` (fleet-sessions' DONE conditions). If that was the session's first sample at all, the real finish was earlier, and the score says `done_bound: upper`.
- **Score.** `error_min` = finish - ETA (positive ran long); `ratio` = actual duration / predicted duration; `horizon_min` = how far ahead the ETA looked. A calibrated estimate is also scored as calibrated (`cal_error_min`, `cal_ratio`), so the report shows whether calibration helps, by basis and by horizon (under 2h, 2-8h, over 8h). `accuracy --json` makes the factor and the report's per-basis lines from one function, so they always agree.
- A hand estimate is a line in `estimates.jsonl` with `basis: "shepherd-guess"` and the same fields; it is scored like any other.

## Session hours and CI

- **Hours.** Each sample owns the time until the session's next sample, in that sample's bucket: WORKING, NEEDS (waiting on you) or STALLED. A row the human holds open (label `manual` or `stay`, `shepherd::kept`) or one parked on an active hold (its running item tagged `hold/<resource>`) is HELD, in no hours column. A gap over 20 minutes (two cadences) counts as 20, since a longer gap means the sampler was down.
- `headline` counts the sessions that ran in its 24h window. The live count has one home, fleet-sessions' `state.json` counted by hub-core (`hub-figure sessions_headline`).
- Nudges count each time the shepherd's `nudged` flag turns on. PRs merged, reverts and cost come from the newest session-outcomes line for the `session_id`, `-` until it is observed.
- **CI reds.** Runs on the PR's branch from its first commit (or its opening, if earlier) to its merge. Red is `failure`, `timed_out` or `startup_failure`; `cancelled` is a superseded run and does not count. Runs on the same branch name from an older PR are left out.
- `stats --json` covers a session's whole life; `agentctl-session-outcomes` stores each row as its `delivery`.

## Asks

`asks` keeps the order `hub needs --json` gives and never re-ranks it. Asks with no live session behind them are listed in their own section. "What is waiting on me" is answered by the table in `comms-standard`, not this.

## Findings

Findings are conclusions that want a decision, from rules over counted facts on every machine; `fleet-assess` decides for this workstation alone. Every `sample` evaluates them and appends to `findings.jsonl`; `findings [--open|--json]` prints what is open, worst class first. The rules are `.local/src/fleet/src/bench/findings.rs`.

| Rule | Fires when | Class |
|---|---|---|
| `starved pool:<pool>` | the oldest job waited `finding_pool_wait_s` (3600) with jobs still waiting | shepherd, then human |
| `throughput-drop <project>` | merges/h over 2h under `finding_merge_ratio` of the 24h rate (with at least `finding_merge_floor_h` a hour) while sessions stay live and busy | human |
| `host-overload <host>` | load per core at `finding_host_load_per_core` on 3 samples | report, then human |

- **Starved pool conclusions.** The busy share is read over the slots that can take the waiting jobs (`cc:pool_match_*`, from `hub ci --pool-match`), falling back to the pool's own slots, then to the fleet's for a pool with no slots row. It concludes `labels` (no runner with the labels), `admission` (matching slots full but parked or offline runners shrank the pool), `capacity` (a scale set whose pods are Pending or unregistered) or demand over capacity. `over_capacity` is true only on the last, the read a runner-capacity row answers. A pool whose `cc:pool_slots` is 0 is `off`, class report, never demand.
- **Demand is sessions.** Local runs fall by design once gates move to the pool, so runs/h would read that as demand gone.
- **Episode.** The time a rule first fired for a scope. It outlives a gap up to `finding_clear_min` (60), so one outage is one episode. `fact` is `<rule> <scope> @<episode>`, the key a ledger pages once on. A finding is open while its newest row is inside the clear window.
- **Unread source.** Said on stderr; it files no finding. A pass that read no Prometheus is not recorded, so past the clear window the list prints `no evaluation since ...` instead of `none open`.
- **Thresholds.** Defaults are in the code; a `finding_*=` line in `KPI_THRESHOLDS` overrides one.
- **Replay.** `tests/fixtures/bench-replay-1029/` is one day's outage, read through `BENCH_NOW`, `BENCH_PROM_TSV`, `BENCH_MERGES_TSV` and `BENCH_RUNS_TSV`.

## Responses and the loop

- `respond '<rule> <scope> @<episode>' <actor> <action> [ref]` appends to `responses.jsonl`. Actions: `paged` (the shepherd's escalation writes it), `asked`, `filed-row` (also written by that escalation for a starved pool with `over_capacity`), `cancelled`, `fixed`. A bad fact or action exits 2.
- `loop [--json|--firing]`: each finding episode of the last 7d seen on two samples or more (report class left out), the minutes to its first response that is not a page, and whether it still fires. An episode that reached class human with only pages is `DARK`; the `loop_dark` KPI counts those still firing, and `--firing` prints one sentence each for the briefing's Needs you.

# Section order in Infra, Log and Costs: mockup

Status: proposed, waiting on the human's approval (dashboards.md rule 12). Nothing here is built. `hub-core/src/layout.rs` owns the tabs, inner tabs and section order that ship today; once a shape below is approved, the build PR changes the Day render in agent-web `static/log.js` and the hub TUI's Day (`day.rs`, `logtab.rs`) together (rule 8; `log_folds_are_the_layout` checks them), and deletes this doc and its row in the docs README. Task: ar-6863 (from the human's ask to organize what is inside each view, Infra, Log and Costs first).

Each mockup shows the order agent-web draws today (read from `static/infra.js`, `log.js`, `costs.js` and `layout.rs`, 2026-11-30) with a `<- moves` mark on the parts the proposal changes. Only the order of parts that exist changes: no section, control or fold is added, and no tab name is retired. No move needs a new `layout.rs` section list: Day's two section ids keep their order, and the moves are inside its render.

## The order every inner tab follows

Dashboards.md rules 3, 4 and 7 already say it; the mockups apply it.

```
[ inner | tabs | strip ]       first line, a count beside a tab = its amber sections
tiles or one glance sentence   what the tab answers, counted (rule 6)
red and amber sections         first, wearing their hue, only while there are any (rule 4)
the tables                     summary table first, then the cut tables (rule 7)
charts and history             under the table they explain
folds                          logs, per-row detail, a green list as its count (rule 3)
```

## Infra: "Is the machinery healthy?"

Inner tabs stay: Machines, Runners, Runs, Pipelines, Tests, Jobs. No section moves. Machines already runs figures, Space, the machines table, then Job kinds. Runners already puts what is red first: its head carries the `bad` or `warn` hue and the RED lines (a waiting job no online runner can take, `ci.red`) sit above its table, while Waiting for a runner is the plain list of every queued job and has no hue of its own, so it stays under the CI section.

```
Infra
[ Machines | Runners 2 | Runs | Pipelines | Tests | Jobs ]

MACHINES                                         (unchanged)
  KPIs         headline numbers
  SPACE        cluster cores and memory by class
  MACHINES (9) table: WHERE STATE BUSY CPU LOAD MEM TEMP DISK RUNS NEXT
  JOB KINDS    table: KIND RUNNING WAITING OLDEST DONE 1H / 5H

RUNNERS                                          (unchanged)
  CI           head line, CI POOL, RED lines, FAILED 24H, RUNNERS table
  WAITING FOR A RUNNER (4)   every queued job: WAIT NEEDS CAN RUN ON
  LOCAL        the local Unity gate's failures
```

Open question for the human: Job kinds is a CI figure (jobs running and waiting per pool) that sits on Machines. Moving it to Runners, next to Waiting, would put each CI figure on the CI tab (rule 1). It changes a section's inner tab, so it is listed here and not assumed.

## Log: "What happened?"

Inner tabs stay: Work, Day, Actions, Changes, Rundowns, Judges, Ranked. Work already opens on its table, and Actions, Changes, Rundowns, Judges and Ranked are one record each. Day is the one that moves: its charts come before its first table row.

```
Log
[ Work | Day | Actions | Changes | Rundowns | Judges | Ranked ]

DAY                       [ Previous day ] Mon 2026-11-30 [ Next day ] [ Today ]
  tiles       MERGED  OPEN  WAITING (links to Home)  SPEND (links to Costs)  SESSIONS
  headline    the bench's one counted line
  SESSIONS (12)   table, costliest first                                     <- moves up
  MERGED BY HOUR  one stacked bar per project, busiest first                 <- moves down
  HISTORY         the day picker: recorded days as charts                    <- moves down
  TIMELINE (40)   fold, newest first                                         <- stays last
```

What it fixes: today the first screen of Day is two charts and the table is below the fold. The charts stay under the table they explain (rule 7), and the Timeline fold goes last (rule 3). The cost: History is the day picker (clicking a day's column opens that day), so it moves below Sessions. Previous day, Next day and Today stay in the head, so a past day is still one click away.

## Costs: "How fast are the limits burning, what does the fleet cost, and is each model worth it?"

Inner tabs stay: Spend, Limits, Models, Budget. No section moves. Spend already runs tiles, the spend table with its total row, the history chart, then the cut table and Outcomes; Limits runs Burn (the readings) before Allowance and Consumers; the pace config table, schedule and form moved to the Settings tab (ar-6941). The 2026-11-12 lesson holds: a Costs ask is one figure on the existing table, and a view called cluttered loses its controls before it gains a fold.

```
Costs
[ Spend | Limits 1 | Models | Budget ]

SPEND                                            (unchanged)
  tiles        FLEET 24H, 7D, 30D, DIRECT
  SPEND TABLE  by who / project / harness / account / session, TOTAL row first
  HISTORY      last 30 days, billed bright, estimated dim, a gap for no figure
  CUT TABLE    window and cut pickers, rows by session / model / harness / tool / skill ...
  SECTIONS     outcomes cut, folded to its All PRs headline

LIMITS                                           (unchanged)
  BURN         one row per source: KIND USED RESERVE POOL 5H 5H RESETS $24H
  ALLOWANCE    read-only: in force, what it lets through; a link to Settings to change it
  CONSUMERS
```

Open question for the human: Spend shows two tables of one fact, the spend table and the cut table (rule 2). Merging them changes the data, so it is outside this mockup.

## Moved and removed

Nothing is removed and no name is retired, so `RETIRED` and `cards::ALIASES` do not change.

| Where | Old place | New place | Why |
|---|---|---|---|
| Log > Day, Sessions | After the two charts | Under the tiles | The first screen shows rows first (rule 3) |
| Log > Day, Merged by hour and History | Before Sessions | After Sessions, before Timeline | A trend sits under the table it explains (rule 7) |

## For the human to decide

- Approve the Day move (Sessions first, History picker below it), or keep History at the top.
- Should Job kinds move from Infra > Machines to Infra > Runners?
- Infra's Runs, Pipelines, Tests and Jobs, Log's other inner tabs and Costs' Models and Budget are left alone here: say if any should move too.

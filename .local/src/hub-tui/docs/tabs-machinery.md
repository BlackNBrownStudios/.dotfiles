# hub tabs: the fleet and the machinery

What Sessions, Log, Costs, Scorecard, Settings, Alerts, Infra, Releases and Schedules show. The day's and the work's tabs are in [tabs-work.md](tabs-work.md), the keys in [keys.md](keys.md). Most of these pages are described once in `hub_core` and drawn here by `src/pagedraw.rs` and on agent-web by `static/page.js`, so a word or figure changes in one place.

## Sessions

Inner tabs Sessions, Runners, Shepherd and Lanes.

- Sessions: every live agent session and every parked one, joined to its row in `~/.local/state/fleet/state.json`, then what ended in the last 7 days (`hub_core::session_table`). A header gives the live sessions by kind, dispatch and the shepherd. Rows rank by bucket: NEEDS, STALLED, DONE, LANDED, CHAT, WORKING, PARKED. CTX is how full the context window is, `-` for a model agent-panel does not know.
- Runners: one table of the agentctl runners that have no timer, and the leads (a conf with `TIER=1`). A scheduled runner is a Schedules row, which opens its page here.
- Shepherd: the shepherd's ledger (`hub_core::boards::due`): how many lines are due, which pass holds the lease, then a row per due line.
- Lanes: is each harness and model worth running? One row per lane from `fleet-bench models` (`hub_core::agent_lanes`). A lane with no finished items shows `-`, never 0.

Enter on a session opens its detail (`hub_core::session_page`): queue item, board row, plan, worktree, PR and CI, spend, asks, what it said and its blockers. Each action asks first, then runs the command that owns it: Escape into the pane for interrupt, `claude-acct` for park, unpark and move, `/exit` for stop, `kblab session cancel` for cancel, the plan dialog's own key for approve. A parked row offers only unpark.

A runner's page (`hub_core::fleet::runner::read`) shows its state and next start, 14 days of runs, its status and activity lines, its calls, the block its conf's `DETAIL=` picks (a judge's verdicts are there) and the conf. A run's log is in Infra's Jobs.

## Log

What the machinery and the sessions did. Inner tabs:

- Work: every project's finished agent tasks, and beside them the PRs no task claims (`hub_core::worklog::page`).
- Day: the day's tiles, sessions, merges by hour and timeline, from `~/.agent/daylog/<date>.json`, which `day-log.timer` writes, then HISTORY, the recorded days.
- Actions: the last 24h of what the machinery did, each Sentinel trip followed by where triage sent it (`hub_core::actions::page`).
- Changes: the last day of the shepherd log in `~/.agent/shepherd/watch.d/`, newest first, with sync- and tree-only lines hidden (`hub_core::changes::feed`).

## Costs

What the fleet spent and whether each model is worth it (`hub_core::costs::page`). The window (24h, 7d, 30d) and the cut (session, model, harness, tool, skill, project, runner, kind, work) pick the rows. A source past 36h old turns amber. Inner tabs:

- Spend: the fleet's last 24h, tiles, the spend table by day and group, 30 days as a bar chart (a day with no figure is a gap, never $0), and Sections (`fleet-bench sections --json`).
- Limits: Burn, one row per source (each Claude account, the Codex plan, the gateway keys, the Lazer pool) with its use, reserve and 5h window; Consumers; and CPU per service against the recorded baseline (`hub_core::service_cpu`).
- Tokens: where the tokens go, from the nightly `~/.agent/token-usage/<day>.json`, and what Langfuse sees.
- Budget: what the fleet pays this month in cash, from `agent-usage budget`'s file (`hub_core::budget`). Every other figure on Costs is list price.

Live figures come from `kblab usage cost`'s file, older ones from the nightly token-usage days. The model and harness cuts add `fleet-bench models --json`: landed rate, redo, reverts and dollars per landed PR, queue items only.

## Scorecard

Is the fleet meeting its bars, and where is it held up? The vitals, every KPI past its limit that no vital names, the bottlenecks by hours lost, the queue by project and the models (`hub_core::scorecard::page`). `hub scorecard --md` prints the same page for the briefing.

## Settings

Every value an operator can tune that the fleet reads at run time. Fleet is the whole registry on one table (`hub_core::settings_rows`): value, source, by and since. Switches is each stage's switch, the machine mode and the holds. Read-only: agent-web's Settings or the `settings` CLI writes. The intake and dispatch gates are on Flow's links, a watch's pause on Alerts' Watches.

## Alerts

What is firing, who owns its fix, and is it fixed? (`hub_core::alerts`, drawn from `hub_core::alerts::page`.) Above the inner tabs, a head line gives the state and the read time, and each source that could not be read is an error line.

- Firing: HEALTH, then one table over `cc:red_now`, the sentinel watches that are TRIP or ERROR, runners that are down, stuck CI runs, and every active Alertmanager alert not silenced or inhibited. A rule is one row, with its alert's summary or `(N alerts)`; Enter shows the rule's text and its alerts.
- Fixes: the open fixes worst first, then the settled ones (`fleet-bench reds --json`).
- Watches: every watch from `~/.agent/watches` and its `.state`, a paused or quarantined one flagged.
- History: Sentinel's pages in 7 days.

A row's owner is the queue item fixing that red, matched on the watch or runner name.

## Infra

Is the machinery healthy? (`hub_core::infra`, from Prometheus.) What is red is on Alerts. A count on an inner tab is what needs a look there.

- Machines: cluster tiles, free space, and a row per machine with its cores by owner class, memory and disk; then POOLS. Enter on a machine opens its page: header, runner slots and job pods. A reading it lacks says `no data`.
- CI runners: what runs and waits, the pool in units (1 unit is 1 CI core, `hub_core::jobpods::Units`), what takes them, one row per CI machine, the runners and the queue. A queued job none of our online runners can take is a red line naming the missing label. Taken is requests and real is use, so real can pass taken.
- Runs: 30 days of CI runs from `~/.local/state/ci/runs.jsonl`, which `schedules-sync` writes. Enter on a run reads its jobs, their cost and the failed job's log.
- Pipelines: one row per workflow of each repo: on or off, its schedule, its next run, how the last run went and how it usually goes (`hub_core::pipelines`).
- Tests: each repo's test quarantine by owner row. The suites themselves are only on agent-web.
- Jobs: everything `hub_core::jobs::collect` finds: agentctl runs, user timers, Unity gates, CI and k8s Jobs, with the log under the list. A k8s log is read from Loki through the API server (`CC_KUBE_CONTEXT`, `CC_LOKI_SERVICE`), so Loki needs no ingress and no token.
- Providers: the third-party services the fleet depends on, each green or with its open incidents (`provider-status --json`).

## Releases

What is deployed where, and which builds made it. Apps is one row per app, exceptions first, from `kblab release list --json` (`hub_core::releases::page`), and ends with a count of release runs linked to Infra's Runs. Timeline is how a project's CI and releases moved over a window. Flags points to agent-web, which reads each app's flags.

## Schedules

Everything that runs on its own and why (`hub_core::schedules::page`), one table. Enter opens a row's purpose, insides, what runs before and after it, open triage and runs; an agentctl row opens its runner's page on Sessions.

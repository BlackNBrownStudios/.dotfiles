# hub-tui

`hub`, every hub board as one terminal app (ratatui) with a tab per board. It runs in the `hub:board` window (declared in `.config/tmux-servers/hub.conf`); tmux Prefix i lands on its Home tab, and the waybar load, CI and day chips open it on click. It reads through `hub-core`, the same crate agent-web's tabs use, so the terminal and the browser cannot disagree. Session controls, queue add and priority changes, board writes, project focus and project switches run `hub_core::action_table` rows, the same rows agent-web calls. The table owns their audit lines. `I` on Projects opens the project-switch confirmation before changing intake. Trends live in Grafana; `o` opens the dashboard for the tab you are on.

Install: the installer's `build_local_rust_tools` builds it and links `~/.local/bin/hub`. By hand: `cargo build --release --bin hub` here, then `ln -sf "$(cd .. && pwd)/target/release/hub" ~/.local/bin/hub` (the workspace's one target, `.local/src/target`).

## Usage

```
hub                              the board, on the Home tab
hub --tab costs                  start on another tab (an id from `hub tabs`; a retired name in `hub_core::layout::RETIRED`, such as ci or fleet, lands on its new tab and section: `--tab fleet` opens Sessions > Runners)
hub --once --tab 'sessions runners/inbox-triage'   print one runner's page and exit (`hub_core::links`)
hub --tab 'infra ci'             start on a section or inner tab of Infra; `--tab ci` is the same
hub --tab 'alerts watches'       start on an inner tab of Alerts (firing, fixes, watches, history); Health opens with Firing
hub --popup --tab flow           a floating window (the waybar clicks): Esc with nothing left to close quits
hub tabs                         the landed tabs as id, title and question (control-menu's hub rows)
hub tab log                      ask the running hub to switch tab (the next hub to start takes it when none runs)
hub tab projects agent-runtime   the same, opening one project's rows under its card (what tmux Prefix p sends); a name no card has opens All searched for it
hub --once                       print Overview, Home, Alerts and Infra as plain text at $COLUMNS, then exit
hub --once --tab 'projects NAME' print one project's opened card over its rows, what Enter shows (the tmux Prefix p preview)
hub conversation ID --limit N    print a page of what an ended session said, from the log its harness kept on this machine (`hub_core::conversation`), or null; agent-web asks it of the other machines
hub board --json                 print every sheet's head line and per-row hints (queue state, forecast day, epic rollup) as JSON, each `text` a `hub_core::display::Shown` (`{role, text, full}`, `hub ui-text` grades it), with the annotated rows; nvim draws them as virtual text on a README.md sheet
hub releases page APP VERSION --json   one release in numbers (`hub_core::release_page::report`): totals, each cut's times, runs, jobs and channels; exit 2 when not found
hub releases versions APP [--json]     those totals, one line a version, newest first
hub transcript PATH --uses       the models that answered and the skills it called, counted, as JSON ({skills, models}); the session page runs it on that host for its Model and Skills parts; exit 3 when the file is gone
hub cards --json                 the status cards as the Tilecast widget document agent-web serves at /widget.json, read cold; a reader of the cards' whole numbers (agent-mqtt-publish, hub-figure) takes agent-web's `/widget.json?figures=true`, which answers from kept reads
hub ci [--pods|--json|--pool-match S]   the CI runners section plain (one row per CI machine, the queue by workflow; --pods adds each pod), as JSON, or the rows fleet-bench's starved-pool match reads (jobs waiting S seconds or more)
hub booked --json                what every k3s node owes its pods, CI node or not: {node: {cpu, cpu_alloc, mem, mem_alloc}}, every pod's requests against allocatable, keyed by the cluster's node name (the inventory name); fleet-dispatch's worker room reads it once a pass; exit 1 when Prometheus or kube-state-metrics did not answer
hub scorecard --md | --json     the Scorecard tab's page (`hub_core::scorecard`) as markdown, which the briefing (`agentctl-briefing`, private repo) writes to today's refs and links, or as the page JSON; exit 1 when a fleet-bench read failed, that section saying "unread"
hub --once --tab jobs            print one tab (`jobs` is Infra's jobs table); exit 1 when Prometheus did not answer
```

The tmux keys run `hub tab <name>; tmx goto hub hub:board`. The running hub listens on `~/.local/state/hub/tab.sock` and switches when the request arrives. When no hub is listening, the request is left in `~/.local/state/hub/tab`, `tmx goto` rebuilds the window, and the new hub starts on that tab. Only the first hub binds the socket; a second one still works by its keys.

## Tabs

A new tab or section follows `../docs/dashboards.md`; the tabs, their inner tabs and every retired name are `hub_core::layout`. What each tab shows, its readers and its files: [the day and the work](docs/tabs-work.md), [the fleet and the machinery](docs/tabs-machinery.md). Every key: [keys.md](docs/keys.md).

| Tab | Answers | More |
|---|---|---|
| 1 Overview | Is everything OK? | [Overview](docs/tabs-work.md#overview) |
| 2 Home | What waits on me? | [Home](docs/tabs-work.md#home) |
| 3 Reports | What was filed for me to read? | [Reports](docs/tabs-work.md#reports) |
| 4 Projects | Where is each project? | [Projects](docs/tabs-work.md#projects) |
| 5 Flow | What is queued, running and landing? | [Flow](docs/tabs-work.md#flow) |
| 6 Sessions | What is each agent doing? | [Sessions](docs/tabs-machinery.md#sessions) |
| 7 Log | What happened? | [Log](docs/tabs-machinery.md#log) |
| 8 Costs | What did it cost, and was it worth it? | [Costs](docs/tabs-machinery.md#costs) |
| 9 Settings | What is each value set to? | [Settings](docs/tabs-machinery.md#settings) |
| 0 Alerts | What is firing, and who owns the fix? | [Alerts](docs/tabs-machinery.md#alerts) |
| Infra | Is the machinery healthy? | [Infra](docs/tabs-machinery.md#infra) |
| Releases | What is deployed where? | [Releases](docs/tabs-machinery.md#releases) |
| Schedules | What runs on its own, and why? | [Schedules](docs/tabs-machinery.md#schedules) |
| Tasks, Scorecard (off the bar, Tab reaches them) | Every project's rows; is the fleet meeting its bars? | [Tasks](docs/tabs-work.md#tasks), [Scorecard](docs/tabs-machinery.md#scorecard) |
| Daily (off the bar, `hub --tab daily`) | What is today's note? | [Daily](docs/tabs-work.md#daily) |

## When it reads

Prometheus has no push, so its pages re-read every 60s (`PROM_REFRESH`). Everything else re-reads when its file is written (inotify, and an open is not a write):

- Alerts on a watch's `.state`, Sessions on the agentctl ledger and the shepherd's files, Log on the day log, the fleet state and `~/.agent/shepherd/watch.d/`, Reports' Rundowns on the shepherd's rundowns, Home on `~/.agent/proposals/`.
- Infra's Jobs on the agentctl state dir and each job dir in it, never below, since a job keeps its own tree there, and on the Unity ledger.
- Flow and Home's strip on any `.md` under the queue dir, at most one `agent-queue list` per `MEMO_SECS` however many writes came in. `r` and the hub's own actions read the store at once.

A tab with no file to watch reads when it opens, on `r` and on a tick while shown. Slow reads have their own pace, each a named constant in `app.rs` (`SHEPHERD_STATS_REFRESH`, `DELIVERABLES_REFRESH`, `COSTS_REFRESH`). When a watch cannot be set, the tab bar says "no file watch" and the 60s tick reads those files instead.

## Environment

| Variable | Meaning |
|---|---|
| `CC_PROM_URL`, `CC_ALERTMANAGER_URL`, `CC_GRAFANA_URL` | Read from `~/.config/command-center/env` (private overlay) unless set. `CC_GRAFANA_URL` is a dashboard link; the board links from its base. Every machine with a node exporter has a row, so no list names them |
| `NO_COLOR` | Any non-empty value: no colour; bold and the reversed selection stay |
| `COLUMNS` | Width for `--once` (else the terminal's, else 80) |
| `AGENT_QUEUE_DIR` | The queue dir to watch, as agent-queue reads it (default `~/.agent/queue`); the items themselves always come from `agent-queue` on PATH |

## Tests

`tests/rust.sh` runs `cargo test` for this crate in CI: pages from fixture answers, whole-screen `TestBackend` renders driven by keys, and writes against a fake runner, so no test reaches tmux, claude-acct, agent-queue or notes. Never drive the TUI on the live tmux server; use an isolated one (`tmux -L <name>`), or the container tier.

## Troubleshooting

[troubleshooting.md](docs/troubleshooting.md).

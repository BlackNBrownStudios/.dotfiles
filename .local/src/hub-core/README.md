# hub-core

What the hub boards read and the session actions they offer, as one Rust library that agent-web and the hub TUI (`hub-tui`) both call, so the two surfaces cannot disagree. Everything is synchronous and shells out to the tool that owns the data, except the ask store, which it reads and writes in process through the fleet crate's ask module (`fleet::ask::list` and `fleet::ask::hub`); an async caller wraps it in `spawn_blocking`. One binary: `hub-cases` (`src/bin/hub-cases.rs`) fills the per-case test ledger and reads its flake scores back. The CLI reader of `action_table` is the kblab crate (`.local/src/kblab`, `kblab <noun> <verb>`).

- Build and test: `cargo test` here, or `make -C tests test-rust` for every crate (CI runs it).
- The rules every view follows: `~/.local/src/docs/dashboards.md`. The tabs, inner tabs and section order that ship: `src/layout.rs`.
- Where the hub sits in the agent system: `~/.config/agentctl/ARCHITECTURE.md`, the Observability row of its Layers table.

The Running chip's Machines summary shows each host's note below its machine line when present, including alerts, failure rate, last boot and why it is idle. The note comes from the dispatch snapshot, as in `hub bar --json`.

| Symptom | Check |
|---|---|
| A machine has no note in the Running chip | Compare its `hosts[].note` in `hub bar --json` with the Running node's `chain.nodes[].summary`. A null note adds no line; a stale or unread dispatch snapshot leaves it absent. |

Flow's waiting panel is described by `flow::inbox`: both hubs draw its columns, review lead and control markers. Its control list also supplies the TUI triage menu, including disabled reasons. The review remains `intake_review`; the task view selects the web's page.
Flow's intake panel is described by `flow::gates`: the hours table and the Gates section (a `settings-group` control for the registry rows, then one table of boards whose intake and inbox cells carry `gate-intake` and `gate-inbox` switches). Both hubs draw it; the registry rows stay the Settings tab's own.
Flow's dispatch panel is described by `flow::controls`: Dispatch now (the last pass, its hold, the queue's counts, a Limits table with the binding limit marked, and the projects dispatch leaves waiting, each with a `dispatch-find` control) and the Controls section (a `settings-group` control for the registry rows, then the projects table whose cells carry the `gate-dispatch` switch and the `project-focus` pick, its choices in `Ctl.opts`). Both hubs draw it.

The CI readers separate pool counts and machine rows (`ci`), pipeline triggers, schedules and history (`pipelines`), run tests, artifacts and release channels (`run_page`), and release consistency checks (`release_graph`). The run page checks declared workflows in one helper before loading tests or builds. Case ingestion reads each artifact through `cases/load.rs`; `hub-cases` keeps scoring separate from writing and printing its result. These boundaries preserve the existing outputs and test assertions.

Page figures and states use `view::Tile`; explanatory sentences use `Part::line` or `Part::lines` with `Tone::Plain`. Reader errors use `home_view::errors`, which preserves the full error in a warning tile. The source contract test in `view::sentence_tests` rejects toned line calls and labelled callers so the plain-sentence API migration can land separately.

| Symptom | Check |
|---|---|
| A page shows a small coloured figure or status | Check its hub-core page description. Move the figure or status into a tile; leave explanatory prose as a plain sentence. |

## Writes

Board edits, project focus and switches, and queue add and priority changes run through `action_table::run` in the web and TUI. The `board-write` row uses `tasks::Write` validation and exact row matching; `project-focus` uses `projects::prio_argv`. Each execution writes one audit entry through the action table. The CLI exposes the same rows as `kblab board write` and `kblab project focus`.

| Symptom | Check |
|---|---|
| A board edit fails or appears twice in Log | Check the `board-write` result and the row's current raw text. Callers must use `action_table::run` with an audited context, without adding a second audit entry. |

Ask answer, park and unpark, and proposal accept and reject are action rows too. The web posts them through `/api/action/<row>`. The CLI uses `kblab ask answer <id> answer="<text>"`, `kblab ask park <id>`, `kblab ask release <id>` and `kblab ask accept|reject <id>`. Ask execution preserves caller authority: human calls run in process; agent calls use the guarded backend.

| Symptom | Check |
|---|---|
| An ask answer is refused | Read the row error: the id must name an ask and the answer must be nonempty plain text within 8 KB. Agent calls still need the backend's answer authority. |
| A proposal stays visible after deciding it | Check the action result and refresh Home; proposal writes invalidate the cached list, including a failed write that may have changed the store. |

## Module map

Each module's first `//!` line says what it reads and for which part; this map groups them by the tab they serve. `readme_names_every_module` (`src/lib.rs`) fails when a `pub mod` is missing here or a name here is no module.

| Part | Modules |
|---|---|
| Overview | `vitals`, `money`, `sites` |
| Home | `home`, `home_view`, `opening`, `cards`, `signals`, `pager`, `widget_doc`, `phone`, `bar`, `holder`, `chain`, `briefing`, `parked_asks` |
| Daily and Reports | `focus`, `outbox`, `intake`, `intake_review`, `intake_dropped`, `reports`, `proposals` |
| Log | `actions`, `worklog`, `changes`, `day`, `log_bench`, `intake_trace`, `outcomes`, `audit` |
| Queue | `queue`, `factory`, `item_history`, `queue_verdict`, `jobs`, `holds`, `fleet_switch`, `flow`, `pipeline`, `dispatch_now`, `dispatch_snapshot`, `pass_health` |
| Sessions | `session_table`, `session_page`, `session_actions`, `action_table`, `capacity`, `shepherd`, `transcript`, `conversation`, `fleet`, `agent_lanes` |
| Projects | `projects`, `page`, `epics`, `timeline`, `deliverables`, `departments`, `stages`, `project_releases`, `project_lists`, `project_sprints`, `sprint_page`, `version_page`, `space`, `task_page`, `tasks`, `sheet_view`, `board_flow`, `boards` |
| Releases | `releases`, `release_page`, `release_graph`, `release_lists`, `app_status`, `lanes`, `artifact_store` |
| Alerts | `alerts`, `alertmanager`, `reds`, `fix_owner` |
| Infra: machines and pools | `infra` (its page module describes the Machines inner tab once, drawn by both hubs), `machines`, `machine_page`, `host_now`, `host_history`, `unit_exits`, `pool_page`, `workload`, `jobpods`, `kube_proxy`, `prom` |
| Infra: providers | `providers` |
| Infra: CI | `ci`, `builds`, `job_archive`, `run_detail`, `run_page`, `pipelines`, `junit`, `cases`, `main_green`, `class_history`, `flake`, `flake_read`, `flake_watch`, `quarantine`, `red_main` |
| Costs | `costs`, `burn`, `budget`, `fleet_cost`, `gateway`, `sections`, `service_cpu`, `spend_history`, `spend_work`, `tokens`, `money`, `outbound` |
| Scorecard | `scorecard` (its page module describes the tab once, its front page the `vitals` rows; the markdown drawer in `view` prints it for the briefing) |
| Schedules, Settings | `schedules`, `settings`, `settings_page`, `settings_live`, `settings_rows`, `settings_view`, `stage_switch`, `app_flags` |
| Shared by every part | `layout`, `view`, `display`, `links`, `reading`, `table`, `count_line`, `text`, `vocab`, `plans`, `areas`, `jsonl`, `kept` |

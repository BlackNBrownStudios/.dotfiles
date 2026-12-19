# Architecture

Two projects share this repo: notes-cockpit (below) and [agent-runtime](#agent-runtime). Features and status of both: [overview.md](overview.md).

## Layout

This is a stow repo: its tree mirrors `$HOME`, so the table documents the home tree it deploys. `.local/bin` holds what is on PATH: a one-file command, or a link to a tool's entry point in its subsystem folder `.local/src/<tool>/`, as `.local/src/agent-run/` is (the stow-repo form of layout rule 2); `shape-grow` holds each code file there to `.config/shape-grow/size.conf`, and every fleet tool (`agent-queue`, `agent-land`, `claude-acct`, `fleet-dispatch`, `fleet-shepherd`, `fleet-bench`, `fleet-triage`, `fleet-sessions`) is a folder there since epic ar-6688; `agent-ask` was one until its port to Rust whole (ar-10168). Tests are not colocated: they live in `tests/`. The rules are `~/.local/src/docs/layout.md`.

| Path | Holds |
| --- | --- |
| `.local/` | `bin/` commands on PATH, `lib/` shared shell and Python, `src/` tool sources and the cross-repo docs, `share/` |
| `.config/` | Per-tool config deployed to `~/.config` |
| `.claude/` | Claude Code skills, agents, hooks and path-scoped rules (`.claude/rules` is not stowed) |
| `.codeium/` | Windsurf config |
| `.cursor/` | Cursor MCP config |
| `.aws/` | AWS CLI config (no credentials) |
| `.termux/` | Termux config for the phone |
| `.fonts/` | Bundled font files, left out of stow; `install_fonts` downloads its Nerd Fonts to `~/.local/share/fonts` on its own |
| `.bin/` | One command kept off `.local/bin` (`sysz`) |
| `.githooks/` | The pre-commit leak scan and its token list |
| `.github/` | CI workflows |
| `containers/` | Container image definitions (the fleet agent) |
| `etc/` | System files copied to `/etc` by provisioning |
| `work-machine/` | The work-machine kit, left out of stow: `manifest` lists every path `work-deploy` links on a work machine ([operations/work-machine.md](operations/work-machine.md)) |
| `Media/` | Wallpapers and images |
| `docs/` | These docs |
| `tests/` | The bats suites, their fixtures and helpers, one tier per folder |
| `.bashrc`, `.zshrc`, `.zshenv`, `.zprofile`, `.commonrc`, `.tmux.conf`, `.gitconfig`, `.shellcheckrc`, `.ai-rc` | Shell and tool rc files deployed to `$HOME` |
| `.gitattributes`, `.gitignore`, `.gitmodules`, `.stow-local-ignore` | Git and stow control files |
| `README.md`, `CHANGELOG.md`, `AGENTS.md`, `CLAUDE.md` | Front-door docs; `AGENTS.md` (the repo rules every CLI reads) and `CLAUDE.md` (imports it) are excluded from stow |

# notes-cockpit

What the cockpit is made of and how a key press reaches code. Panel authoring rules: `.local/src/tmux/CONVENTIONS.md`.

## Layers

```
server   one per socket   hub, lab, ...      .config/tmux-servers/<world>.conf, servers.sh (tmx)
  session                                     sessionizer.sh, worktree.sh (wt), editor.sh
    window                                    tags.sh (tmux-tags), window-name.sh
      pane / popup                            panels bound in .tmux.conf
```

- `.tmux.conf` is the one binding table. Every `bind` runs a script under `.local/src/tmux/`, `.local/bin/` or a `tmx` verb. `tests/unit/tmux_keys_doc.bats` keeps it equal to the Keys table in `.local/src/tmux/README.md`.
- `servers.sh` (`tmx`) owns the server layer: `ensure` creates the sessions a manifest declares and are missing, `hop`, `toggle`, `root`, `goto` and `land` move the client, `reload` re-sources `.tmux.conf` on every live world. In a session reached by `goto <host>@<server>` a world key runs on the home machine: the worker records the verb and detaches the client with rc 75, and `land` reads it back and runs it once attached home again.
- `worlds.sh` (`tmux-world`) is the only reader of the manifests. It never asks tmux, so the answer to "where does this directory belong" is the same whether the world is up or not. First match wins: a manifest-named directory, then any linked worktree (the `@agents` world), then the deepest `@repos`, then the caller's own world. Format and rules: `.config/tmux-servers/README.md`.
- `panel-lib.sh` is the floor every panel sources: palette, fzf dialect, geometry classes, `panel_fail` vs `panel_die`, `$TMUX` handling. `_skeleton.sh` is a runnable template.
- `tests/panels.manifest` has one row per `display-popup` bind (key, kind, geometry, path). Closure with `.tmux.conf` is checked both ways, so a panel without a row fails the fast tier.
- Rust parts are separate crates under `.local/src/`: `agent-core` (the session layer, a library with no UI), `agent-panel` (the chooser), `hub-core` (view readers), `hub-tui` (the `hub` binary), `agent-web`, `web-kit`, `project-map`. Every view reads sessions through `agent-core`. The binaries are built into `~/.local/bin` by the installer.
- `muxpoon` (window pins and jump keys) is a bash TPM plugin in its own public repo, here as the `.local/src/muxpoon` submodule. `.tmux.conf` loads it with `run-shell` on the submodule path, so a submodule bump deploys with the dotfiles and TPM is never involved.
- State that outlives a session stays out of this tree: tags are server-lifetime options, and `fleet-dispatch record` keeps the pane map under `~/.agent/dispatch/panes/`.

## Data flow for a key

1. `Prefix+f` matches `bind f` in `.tmux.conf`, which opens `display-popup -E` running `tmx sessionize`, which runs `sessionizer.sh`.
2. The script sources `panel-lib.sh`, builds its rows, and renders them in fzf.
3. On Enter it asks `tmux-world route <dir>` for the world and session, then calls `tmx goto <world> <session>`, which ensures the world and hops the client.

## Tests

Three tiers in `tests/` (`tests/Makefile` is the entry point, `.github/workflows/tests.yml` the CI):

- `unit`: sourced bash functions, no subprocess, no tmux server. Host-safe.
- `integ`: the `$SELF --verb` contract of each script as a subprocess. Host-safe.
- `ui`: real tmux servers driven with real keys. Container only: `make -C tests test-ui` hands off to `tests/docker.sh`, and the tier refuses to run on a real account because a stray `kill-server` would take out live sessions.

## Standards

- Panel rules and the test that enforces each one: `.local/src/tmux/CONVENTIONS.md`, "What is enforced, and where".
- Repo-wide shell rules are checked by `tests/lint.sh` (shellcheck, house rules).
- The shared agent-runtime standards: `.local/src/docs/standards.md`. Stage and system criteria this repo is held to: `.local/src/docs/stages.md`, `.local/src/docs/systems.md`.

# agent-runtime

The map of the whole agentic system, every plane with its one producer, document and views, plus its flows and instruments, is `~/.config/agentctl/ARCHITECTURE.md` (private overlay). Start there; its Layers section places each piece on the four layers of an agentic system, from the model to the infrastructure (picture: `.local/src/docs/agent-layers.svg`). This page is only the code that lives in this repo. Cross-repo doctrine: `.local/src/docs/README.md`.

## One model call

Every headless call goes through `agentctl-run`: conf, agent, scrub, role, route, budget, harness, call log. The steps and the file that owns each: `.local/src/agent-run/docs/contract.md`, "One call, step by step".

## Work to a merged PR

- Want to queue item to done: `~/.config/agentctl/ARCHITECTURE.md`, "Words" (the arrows, loops and exits; the list is `flow.json`), and `~/.config/agentctl/QUEUE.md` for the store; the steps from idea to verified: `.local/src/docs/lifecycle.md`.
- Item to session: `.local/src/fleet-dispatch/docs/contract.md` (`fleet-dispatch start`, the one start path).
- PR to merged: the gates `agent-land` runs, in order, are its header (`.local/bin/agent-land`); the merge proof is `.local/lib/agent-merge-proof.sh`.
- Merged to scored: `.local/src/docs/fleet-states.md`.

## Where it is split

- Public repo: the code above, `routes/subscription.route`, the Rust crates (`agent-core`, `agent-panel`, `agent-web`, `hub-core`, `hub-tui`) and the tests.
- Private overlay: runner confs, roles, the unit template `agentctl@.service`, site routes, prompts and the runbooks. Both are stowed into `$HOME`. A change that touches both is two PRs.
- Runtime state stays out of both trees: `~/.agent/`, `~/.local/state/agentctl/`, `~/.local/state/fleet/`.

## Fleet code

The fleet tools are `agent-queue`, `agent-land`, `agent-ask`, `claude-acct`, `fleet-dispatch`, `fleet-shepherd`, `fleet-bench`, `fleet-triage` and `fleet-sessions`. A tool's code is its entry `.local/src/<tool>/<tool>` (linked from `.local/bin/<tool>`) plus one `lib/<concern>.sh` per concern; `agent-queue`, `agent-land`, `claude-acct`, `fleet-bench` and `fleet-sessions` are being ported to Rust in one crate for all of them, `.local/src/fleet/` with one `[[bin]]` per tool, so `.local/bin/<tool>` links to its build, a front that answers `--version` itself (the crate's and that tool's bash source hashes, exit 3 when the checkout's bash differs) and execs the bash entry for every other verb (plan `plesa-wlak-me-through-expressive-hamster`). Its launch verbs are Rust whole (`src/acct/`: pick, run, scope, link, plans-store, token, token push, token-prefix, setup-token, check tokens; `src/acct/park/`: park, move, unpark, cancel-ci, trust): the binary serves them itself with no skew check, pick ranks the rows the entry's `accounts-json` prints, and the bash calls them as `"$ACCT_BIN/claude-acct" <verb>`. The queue's store core is Rust already (`src/queue/`: the lock and its miss line, finding an item, done lookups, states, moves, the `lock-miss` report, and which live item already owns a row, cause, PR, area or plan phase, and the accounts file for agent-queue's and fleet-dispatch's bash as `accounts` and `account-name`): the bash calls it as `agent-queue store <op>` through one-line wrappers in `lib/core.sh`, and a stale build that predates an op exits 78 naming the rebuild. claude-acct's core is Rust the same way (`src/acct/`: which account and gateway a pid runs under, the live claudes, an account's email, a dir as `accounts` spells it, and the accounts file itself, which agent-core's `account.rs` is the one reader of): the bash calls `claude-acct store <op>` through `acct_store` in its entry, which also tests source (`tests/unit/claude_acct/common.bash` `src`), since `.local/bin/claude-acct` is the front, not a script a shell can source. Its report computations are Rust behind the same `store` ops (`src/acct/report.rs`: `status`, `allowance`, `fleet-line`, `textfile`, `room`, `room-source`, `check-usage`, `check-pace`, `check-underuse`, `cost`, `model-ids`, `gateway-snapshot`), as are the gateway and route probes (`src/acct/route.rs`); `lib/report.sh` keeps only the reading (usage rows, the sources file, Prometheus, the gateway's `/key/info`) and the writing (the textfile), and P82 moves the usage readers. agent-land's plumbing is Rust the same way (`src/land/`: `net-error`, the network error wording it shares with agent-core `forge/api.rs`, `push-why`, `iso-epoch`, `origin-owner` and `branch-worktree`): the entry calls `agent-land store <op>` through `land_store` and one-line wrappers under the old names, holds the rest of the old `lib/core.sh` (die, fail, the queue and network retries, the clone home) above its first step and returns there when sourced, so its tests source the entry path. `agent-ask`, like `fleet-forge` below, is a bin with no bash tool behind it (`--version` says `bash none`): `src/ask/cli.rs` serves every verb in process, on the `Ask` type in agent-core `asks.rs`, the one reader of an ask file, and the shared `.local/lib` files it needs (judge.sh, capabilities.sh, fleet-hosts.sh and the rest) stay bash, sourced one at a time by `sys::bash` in `src/ask/sys.rs`; judge-eval, its one bash reader, calls `agent-ask store <op>` (`setting`, `picks`, `live-rules`). fleet-bench's front holds its pure readers (`src/bench/`), which the bash calls through `bench_store` in its `lib/core.sh`: `store outcomes-newest`, the newest outcome line of each session (`outcomes_newest`, `outcomes_by_session`), and the `board` report's `store board-json`, `board-table`, `board-vs` and `board-tree` over the files `board_reads` gathers (`lib/board.sh`), `lib/sample.sh`'s readers and textfile lines (`store new-estimates`, `new-scores`, `window-stats`, `run-carry` (the sampler's carry of a stall or wait across windows), `live` (`latest_live`, `live_now`), `bench-prom`, `projects-prom`, `after-merge-prom` and `vitals`, in `src/bench/sample.rs` and `src/bench/prom.rs`, the sampler keeping its steps, state files and pushes), and the findings ops `store finding-limits`, `finding-facts`, `finding-rows`, `finding-stamp`, `finding-blind`, `findings-open`, `loop-episodes`, `health-rows` and `health-coverage` (`src/bench/findings.rs`, served from `reds_ops.rs`) over what `lib/findings.sh` gathers from Prometheus, the merges, the progress tail and Sentinel's watch states, and the `review`, `sections` and `prs` counts, `store review-*` (`src/bench/review.rs`, and `src/bench/prs.rs` for `review-prs` and `review-pr-repos`) over the gh, Forgejo and ledger reads `lib/review.sh` gathers, and the red routes (`src/bench/routes.rs`: `store triage-route`, `triage-lookup`, `triage-coverage`, `triage-owned-closed` and the watch readers `watch-row`, `watch-fault`, `watch-title`, `watch-key`, and `triage-settings`, the triage settings' defaults in `routes::SETTINGS`, which fleet-bench evals at start and hub-core's `reds::routes` reads in process), which `lib/routes.sh` wraps under the old function names for reds, chain and fleet-triage, the watch half of the reds (`src/bench/triage.rs`: `store triage-watch-rows`, `triage-watch-keys`, `triage-watch-tripped`, `triage-log-lines`, `triage-routed`, wrapped in `lib/reds.sh`), the rules every watch reader shares (`src/bench/watch.rs`: `store watch-level`, `watch-stale`, `watch-uncovered`, `watch-quarantined`, `watch-paused`), which `.local/lib/sentinel-watch.sh` calls by the binary beside it so agent-mqtt-publish and the tmux fleet view read the same rule (a user-written ERE, such as a route, `TRIAGE_ERR_RE` or a manifest's `fault:`, matches through `src/ere.rs`, libc's POSIX ERE as bash `=~` and GNU sed use it, so the crate takes no regex dependency), and the windowed KPIs' `store kpi-json`, `kpi-table`, `kpi-trend` and `kpi-effect` over the outcome, CI, canary and token rows `lib/kpi.sh` gathers (`src/bench/kpi.rs`, read by kpi, its `--trend`, effect, chain and the scorecard), `store skills-json` and `store landed-json` with their `-table` forms over the done items, outcome, reds, CI, effect and chain event rows `skills_json` and `landed_json` gather (`src/bench/skills.rs`, `src/bench/landed.rs`, and `src/bench/items.rs`, the item helpers they share), `store kpi-live` over the ask, startup, sandbox, pool and churn rows and the comms, judge, owners and parity objects `kpi_live` gathers (`src/bench/live.rs`, `src/bench/churn.rs`), and `store startup` and `store churn`, the two verbs whole (`src/bench/startup.rs`), `store inflow`, the census of a project's open rows and arrivals by source (`src/bench/inflow.rs`; churn and inflow read the chain event log through the one reader in `src/bench/events.rs`), and `store queue-stats`, `queue-line`, `queue-section`, `requests-first` and `requests`, the shaping of `queue`, the scorecard's queue section and `requests` over what `lib/kpi.sh` gathers (`src/bench/queue.rs`, `src/bench/requests.rs`), and the scorecard's sections as store ops (`src/bench/scorecard.rs`: headline, sessions, depth, session time, windows, epics, forecast, wakes, bottleneck and time) over the rows `lib/scorecard.sh` gathers, which keeps the composing, and the models report's `store models-json` over the item, outcome, CI, moved-repo, lane-log, void and session rows `models_json` gathers, with `models-table`, `trainee-pool`, `trainee-pairs` and `parity-kpi` over its JSON (`src/bench/models.rs`); its tests source the entry as `$SUBJECT_SRC` (`tests/unit/fleet_bench/common.bash`), and a CI job with no build runs the entry by path (`ledger.yml`, `gate-guard.yml`). `wt new` copies the main checkout's build into a new worktree when the tree has none that runs (`crate_borrow` in `.local/lib/crate-links.sh`, which warns when the copy does not run either), and a worktree that edits the crate builds its own with `cargo build --release --manifest-path .local/src/fleet/Cargo.toml`; autopull, the installer and CI's `queue-bin` job build it everywhere else; the second line of each lib says what it holds. The lib a function lives in is the tree's own answer (`rg -n '^<name>()' .local/src/<tool>/lib`); the concern map the tools were first split by, with its counts at the base, is plan ar-6688 (`pasted-content-id-e0d8-92-plan-cheerful-stardust`, "Concern map at 24381e1e9"). fleet-sessions' leaves are Rust the same way (`src/sessions/`: the playwright browser plan and reap, the git helpers `repo_slug`, `canonical_remote`, `forge_of`, `default_base` and `fetch_once` with their shared pass cache fill, the PR-train reads `train_of`, `queued_in`, `queue_place`, `landing`, `merge_queued`, `pr_item` and `refused_wait` in `prs.rs`, the PR store files and cells in `prs_store.rs`, the PR proof (`phases_name`, `landed_named`, `validate_hold`) in `proof.rs`, the landing reads of an open PR (`train_lapse`, `critical_of`, `pr_owner`, `pr_wait`, `pr_not_here`) in `landing.rs`, and the shepherd ledger and session labels in `ledger.rs`: `mark`, `escalate`, `nudged`, `escalated`, `release_left`, `label`, `labels_of`, `resolve_sid` and `prune_labels`, which `lib/state.sh` wraps through `ledger_store`, the fact reads that call nothing back in `facts.rs`: `pending_asks`, `asks_for`, `item_asks`, `held_asks`, `handed_asks`, `parked_of`, `heavy_panes`, `restored_panes`, `quiet_before`, `parked_lines` and `store_tops`, one-line wrappers in `lib/core.sh`, the item reads of a row in `items.rs`: `item_of`, `chain_hold`, `dispatch_tag`, `handoff_of` and `row_plan` (the old `item_plan` and `canonical_plan` as one op), wrapped in `lib/core.sh` (P98), main health (`main_state`, `main_health`, `main_blame`), `activity_line`, `remote_panel_lines`, `own_slugs` and `phases_word` in `health.rs` over the streak rule in `src/streaks.rs` (P107), a row's first reads in `row.rs`, over those: its wait (`row-waits`), its item and asks (`row-asks`) and that item's board row, carriers, canary and landed PRs (`row-item`), which `collect_waits`, `collect_asks` and `collect_item` call in place of the asks, item, handoff, canary and lander wrappers (P116), and the views over the state document in `views.rs`: `explain`, `close-view`, `list-view`, `holder-row` (close --self's read of the holder's row) and `worker-view`, which `lib/state.sh` wraps under its old function names, and the bucket classifier in `bucket.rs`: `session_bucket`, `session_finished`, `work_blockers`, `handed_off` and `canary_open`, which `lib/bucket.sh` wraps through `bucket_store`, and the tick's reads in `tick.rs`: `transitions`, `keep_blind`, the eta cells, `overdue_of` and write_state's document (`state-doc`), one-line wrappers in `lib/state.sh` (P99); tick, `pass`, write_state's lock, rename and publish, the close verdict and the facts a bucket reads from the host staying bash): the bash calls `fleet-sessions store <op>` through `sess_store` in its entry, which tests source by the entry path (`.local/src/fleet-sessions/fleet-sessions`), since `.local/bin/fleet-sessions` is the front. `~/.local/state/fleet/state.json` is read by `FleetState` in agent-core `fleet_state.rs`, which `hub-core` and the vocab read through, and by the fleet crate's `views.rs` through `crate::json`, since a FleetState row is a `serde_json::Value`, which prints numbers and orders keys unlike the jq output the views keep (`src/json.rs`); the PR store and its fills (`fills.rs`), the PRs a session or its items hold (`own_prs.rs`) and the handed-on reads (`handed.rs`) read through one pass (`pass.rs`), which `pass_store` in `lib/core.sh` passes the pass's caches and settings to, so `prs.sh` is gone (P105); the pass-bound bash (`collect.sh`) moves with the later phases. `fleet-shepherd` is Rust whole too (`src/shepherd/`, `--version` says `bash none`, P102): `cli.rs` serves every verb in process, `conf.rs` reads its settings (defaults in `src/shepherd/defaults.conf`, the `runner.shepherd.*` settings in its conf over them), `pass.rs` runs a pass or a check under the run lock, `launch.rs` writes the pane's `.pass.sh` and starts it, and `score.rs` scores the last pass; hub-core reads its stats and an item's budget in process through `stats.rs`'s `Reader` (`hub_core::shepherd::read`, `session_page`), so neither hub runs `fleet-shepherd`. `fleet-forge` is the other bin with no bash tool behind it: the CLI over agent-core's `forge` module (the Forgejo client: hosts, the remote a checkout lands on, auth, calls with the proxy retry, paging, PR, statuses and checks), which `origin-repo.sh` and `forge-pr.sh` call through `fleet_forge` one-liners. 

### Rust or bash

Every `.local/src/*/lib/*.sh` has one verdict here and an owner (ar-8548). The rule is epic ar-8003's: a lib that reads or writes a registered store's records (the queue, asks, sessions, bench, the boards) or makes a fleet decision over them moves into a crate, where types and unit tests pay, and its calls to our own tools become calls in the same process. A lib whose work is running outside programs over files no store registers (git trees, tmux, the sandbox, the harness argv, doc text) stays bash: Rust measured 97% subprocess time on agent-panel, so a port buys nothing there. A bash lib whose tool's entry goes is run by the Rust as a program, as `agent-queue glue` is. Measured at 47125ab97e: 101 libs, 31,577 code lines; 78 libs (28,209 lines) go to Rust, 23 (3,368) stay bash. `gungan` is a submodule with its own repo, so its lib is not counted here. Carried by is the open row or outbox line that moves the lib, or `stays` for bash; System is the project-map system that owns the code. A PR that deletes, adds or renames a lib edits its row here: the `Rust or bash` test in `tests/integ/tree_scans.bats` fails a lib this table does not name, or a name with no file.

| Tool | Libs | Verdict | Carried by | System |
| --- | --- | --- | --- | --- |
| `agent-queue` | `holds.sh` | Rust, `src/queue/` | ar-8029 (P9) | dispatch |
| `agent-queue` | `plan.sh` | Rust, `src/queue/`: add --plan is `planadd.rs`; what stays is the phases_resolve call that list, set and move make | plesa-wlak-me-through-expressive-p114 (P114) | dispatch |
| `agent-queue` | `set.sh`, `settle.sh` | Rust, `src/queue/` | plesa-wlak-me-through-expressive-p166 (P166, P167) | dispatch |
| `agent-queue` | `move.sh` | Rust, `src/queue/` | ar-10633 (P162, P163, P168) | dispatch |
| `agent-queue` | `core.sh`, `list.sh`, `flow.sh` | Rust, `src/queue/` | ar-8029 (P9) | dispatch |
| `agent-queue` | `glue.sh` | Bash, run by the Rust hold evaluator as a program: the rbw listing. Its forge read moves onto agent-core's `forge` client | ar-8029 (P9) | dispatch |
| `agent-land` | `forge.sh`, `gates.sh`, `outage.sh`, `redmain.sh` | Rust, `fleet` crate, `src/land/`; forge calls through agent-core `forge` | plesa-wlak-me-through-expressive-hamster P117, P118, P119 | dispatch |
| `agent-land` | `checks.sh`, `item.sh` | Rust, `src/land/` | ar-8091 (P17) | dispatch |
| `agent-land` | `overlay.sh` | Bash: git glue for the private overlay (fetch, worktree, push), run as a program once the entry goes | ar-8091 (P17) | dispatch |
| `claude-acct` | `report.sh` | Rust, `src/acct/`; the usage probe and the Prometheus and gateway reads run curl as a program, as `src/acct/route.rs` does. The source readers are in `src/acct/read.rs` (P90), the usage pass, its caches and the live counts in `src/acct/fetch.rs`, `sources.rs` and `lives.rs` (P120) | outbox P121 (report.sh, the entry) | dispatch |
| `fleet-bench` | `canary.sh`, `canary-harvest.sh`, `board.sh`, `chain.sh`, `core.sh`, `epic-idle.sh`, `findings.sh`, `forecast.sh`, `kpi.sh`, `reds.sh`, `review.sh`, `routes.sh`, `sample.sh`, `scorecard.sh` | Rust, `src/bench/`: the compute is there, and the gathering that stayed bash goes with the entry | ar-8112 (P38) | telemetry |
| `fleet-bench` | `ledger.sh` | Rust, `src/bench/` | outbox P59 (its item closed failed 2026-12-15; ar-8112 waits on it) | telemetry |
| `fleet-triage` | `canary-queue.sh`, `core.sh`, `improve.sh`, `spent-asks.sh`, `triage.sh` | Rust, `src/bench/` beside the routes and reds it acts on | outbox P23 remainder | telemetry |
| `fleet-dispatch` | `core.sh`, `hosts.sh` | Rust, `fleet` crate, new `src/dispatch/` | ar-8098 (P24) | dispatch |
| `fleet-dispatch` | `queue.sh`, `row-facts.sh` | Rust, `src/dispatch/` | ar-8099 (P25) | dispatch |
| `fleet-dispatch` | `fill.sh`, `pace.sh`, `headroom.sh` | Rust, `src/dispatch/` | ar-8100 (P26) | dispatch |
| `fleet-dispatch` | `ladder.sh`, `trainee.sh` | Rust, `src/dispatch/` | ar-8101 (P27) | dispatch |
| `fleet-dispatch` | `launch.sh`, `start.sh` | Rust, `src/dispatch/`; the spawn itself (the tmux window, the harness argv, `sandbox_wrap`) stays a bash program the Rust runs, the most glue of any lib moved (18 outside-program lines per 100) | ar-8102 (P28) | dispatch |
| `fleet-dispatch` | `pass.sh`, `verdicts.sh`, `adopt.sh`, `asks.sh` | Rust, `src/dispatch/` | ar-8103 (P29) | dispatch |
| `fleet-dispatch` | `reconcile.sh`, `restore.sh` | Rust, `src/dispatch/` | ar-8104 (P30) | dispatch |
| `fleet-dispatch` | `settle.sh`, `held-rows.sh` | Rust, `src/dispatch/` | ar-8105 (P31) | dispatch |
| `fleet-dispatch` | `status.sh` | Rust, `src/dispatch/` | ar-8106 (P32) | dispatch |
| `fleet-sessions` | `collect.sh`, `state.sh` | Rust, `src/sessions/` | ar-8093 (P19) the ledger and labels, ar-10159 (P92) the facts leaves, ar-10160 (P93) the state views, ar-10276 (P97) the PR store files, PR proof and validate hold, P100 the landing reads of `prs.sh`, P104 its run ledger reads, P105 the rest of it (`prs.sh` deleted), P98 the item reads of `facts.sh`, P106 its git facts, P107 the rest of it (`facts.sh` deleted), P108 `collect.sh`'s plan reads, P109 its plan-item reads, P99 `state.sh` | sessions |
| `fleet-sessions` | `core.sh` | Rust, `src/sessions/` | P99 `core.sh` and the entry (`bucket.sh` went in ar-8094 (P20) the classifier and ar-10275 (P96) the gatherers) | sessions |
| `inbox-triage` | `ask.sh`, `backlog.sh`, `intake.sh`, `priority.sh` | Rust, notes-cli: the router parses and files board lines, which notes-cli owns, and repeats that parse in jq | outbox: inbox-triage asks and backlog passes in Rust | notes |
| `inbox-triage` | `route.sh`, `rowref.sh`, `seen.sh`, `sizelink.sh`, `self-reload.sh` | Rust, notes-cli | outbox: inbox-triage routing in Rust | notes |
| `agent-run` | `agent.sh`, `budget.sh`, `calls.sh`, `harness.sh`, `role.sh`, `route.sh`, `sandbox.sh`, `scrub.sh` | Bash: the launcher builds one environment and execs the harness; role, route and budget turn conf files into that environment and read no store, and sandbox and harness are glue | stays | dispatch |
| `tmux` | `worktree-archive.sh`, `worktree-done.sh`, `worktree-new.sh`, `worktree-orphans.sh`, `worktree-reap.sh`, `worktree-repo.sh`, `worktree-rows.sh`, `worktree-state.sh` | Bash: git and tmux glue for `wt` (10 to 22 outside-program lines per 100, no store) | stays | dispatch |
| `skill-drift` | `refs.sh`, `run.sh`, `static.sh`, `usage.sh` | Bash: text checks over skill docs | stays | notes |
| `project-map` | `scaffold.sh` | Bash: git and template copies for the bash `project-map add --scaffold` | stays | notes |

### Call edges

The layers are stores < actors < read-only observers: `agent-queue` is the store; `fleet-dispatch`, `agent-land`, `agent-ask`, `claude-acct`, `fleet-shepherd` and `fleet-triage` are actors; `fleet-bench` and `fleet-sessions` are observers. `.config/shape-grow/coupling.conf` holds the layers and the `allow` lines, and an allow line must point down a layer. Today every tool may call `agent-queue`, and nothing else is allowed. `shape-grow` fails a change that adds a call site on any other pair (a call up a layer, across one, or an observer calling an actor); the fix is to call down, or to leave a wake (`dispatch-wake.sh`) for the tool above. `shape-grow --coupling` prints the sites each pair has today.

### Placement and globals

- A new `.local/lib/*.sh` needs two or more tools sourcing it; a helper one tool uses goes in that tool's folder.
- New code for a tool that has a `.local/src/<tool>/` folder goes there; a new `.local/bin/<tool>-*` or `.local/lib/<tool>-*` file for it fails.
- A change may not add an UPPER_CASE write that is not `local` to a tool, outside its conf-load functions (`conf-load` lines in the conf). `shape-grow --coupling` prints the count per tool.
- Fleet bash only shrinks: a change that adds lines of shell code to one of the nine tools fails with `<tool> fleet_bash_lines grew`; comments and blank lines are free. New logic goes in the fleet crate, or the change deletes as many lines of the tool. `shape-grow --coupling` prints the count per tool (`bash <tool> <n>`).

The confs are read at the base commit, so a PR cannot loosen its own check. Only a copy and grown fleet bash have an escape (`Dup: <row> <name>`, `Bash: <row> <tool>` in the PR body, the row open and naming each one: for `Bash:`, the row that carries the tool to Rust); a grown function, file or call site has none, so the fix is the split. The facts the tools share (caller identity, harness readiness, admission, priority) are rows in `.local/src/docs/fleet-states.md` Owners.

### Tool libs block

Each tool entry sources its libs in one block, `# >>> tool libs` to `# <<< tool libs`, kept by hand: a new lib gets its `. "$SPLIT_DIR/lib/<concern>.sh"` line there. `shape-grow` reads the block as one text by design, so its lines are no copy across entries. Every tool is split, so the splitter and its function map are gone (P5 of `what-coudl-we-cut-tidy-fairy`).

agent-queue's block no longer sources its verb libs: `lazy_lib` (`lib/core.sh`) defines a stub for each of their functions that sources the file on its first call, so a start loads only what its verb calls (about 30 ms a start; ar-9957). Its entry loads most shared libs the same way. What a lazy lib must keep (no variable set at load that an earlier file reads, every function stubbed or not called at start): `tests/unit/agent_queue/lazy_libs.bats`. The test picker (`.local/lib/test-pick.sh`) reads a `lazy_lib` line as a source line, with its `{a,b}.sh` groups expanded and its `\` continuations joined, so a lazy lib's change picks the tests that run its verbs (ar-10305).

The entry finds the tool's siblings (`.local/bin`) and `.local/lib` through `SPLIT_BIN`, which the tool libs block sets to `<tool folder>/../../bin`; each tool's own line is `X=${SPLIT_BIN:-<its own dir>}`, a fallback left from the monolith layout, when the tool lived in `.local/bin` itself. The tool's tests move with it to `tests/<tier>/<tool>/` beside a `common.bash` and a `setup_suite.bash` (`tests/unit/suite_home.bats` fails a folder without one); `tests/pick.sh` and `tests/shard.sh` read `<tier>/*.bats` and `<tier>/*/*.bats`, and the shard weights stay keyed `<tier>/<basename>`, so a basename is unique within a tier. `fleet-triage` is not the monolith's split but its second half: the fleet-bench split put its libs in `.local/src/fleet-triage/lib/`, and its entry `.local/src/fleet-triage/fleet-triage` sources the `fleet-bench` entry (its config and measurement helpers) and then its own libs. That is a call up a layer (an actor reading an observer), which stays in the coupling debt until the shared helpers move down.

## Tests

The same tiers as the cockpit (`tests/Makefile`, `.github/workflows/tests.yml`), plus `make -C tests test-rust` for the crates. The runtime's own contract tests are `tests/unit/runner_contract.bats` (no direct `claude -p`), `tests/integ/agent_run_*.bats`, `tests/integ/agentctl_*.bats`, `tests/integ/agent_queue/`, `tests/unit/agent_land/`, `tests/unit/fleet_dispatch/`, `tests/unit/fleet_sessions/` and the doc tests that tie a runbook to the code (`tests/unit/pipelines_doc.bats`, `tests/unit/agent_queue/queue_doc.bats`, `tests/unit/standards_doc.bats`).

## Standards

- Invariants, each with its why and the test that holds it: `.local/src/docs/standards.md` (a headless run goes through `agentctl-run`, one `last-outcome` word per pass, one state document per plane, runners only shrink, no model scores a transcript).
- Stage and system criteria: `.local/src/docs/stages.md`, `.local/src/docs/systems.md`.

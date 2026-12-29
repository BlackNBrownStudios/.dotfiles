# Architecture

Two projects share this repo: notes-cockpit (below) and [agent-runtime](#agent-runtime). Features and status of both: [overview.md](overview.md).

## Layout

This is a stow repo: its tree mirrors `$HOME`, so the table documents the home tree it deploys. `.local/bin` holds what is on PATH: a one-file command, or a link to a tool's entry point in its subsystem folder `.local/src/<tool>/`, as `.local/src/agent-run/` is (the stow-repo form of layout rule 2); `shape-grow` holds each code file there to `.config/shape-grow/size.conf`, and every fleet tool (`agent-queue`, `claude-acct`, `fleet-dispatch`, `fleet-shepherd`, `fleet-bench`, `fleet-triage`) is a folder there since epic ar-6688; `agent-ask`, `agent-land` and `fleet-sessions` were folders until their ports to Rust whole (ar-10168, ar-8091, ar-11061). Tests are not colocated: they live in `tests/`. The rules are `~/.local/src/docs/layout.md`.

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
- PR to merged: the gates `agent-land` runs, in order, are its `--help` (`.local/src/fleet/src/land/usage.txt`); the merge proof is `.local/lib/agent-merge-proof.sh`.
- Merged to scored: `.local/src/docs/fleet-states.md`.

## Where it is split

- Public repo: the code above, `routes/subscription.route`, the Rust crates (`agent-core`, `agent-panel`, `agent-web`, `hub-core`, `hub-tui`) and the tests.
- Private overlay: runner confs, roles, the unit template `agentctl@.service`, site routes, prompts and the runbooks. Both are stowed into `$HOME`. A change that touches both is two PRs.
- Runtime state stays out of both trees: `~/.agent/`, `~/.local/state/agentctl/`, `~/.local/state/fleet/`.

## Fleet code

The fleet tools are `agent-queue`, `agent-land`, `agent-ask`, `claude-acct`, `fleet-dispatch`, `fleet-shepherd`, `fleet-bench`, `fleet-triage` and `fleet-sessions`. A tool's code is its entry `.local/src/<tool>/<tool>` (linked from `.local/bin/<tool>`) plus one `lib/<concern>.sh` per concern; `fleet-bench` and `fleet-dispatch` are being ported to Rust in one crate for all of them, `.local/src/fleet/` with one `[[bin]]` per tool, so `.local/bin/<tool>` links to its build, a front that answers `--version` itself (the crate's and that tool's bash source hashes, exit 3 when the checkout's bash differs) and execs the bash entry for every other verb (plan `plesa-wlak-me-through-expressive-hamster`). `release-state` has a front the same way (`src/release_state/`, plan `telemetry-rollups-in-rust`): its reads run native, `provenance`, `changelog`, `released` and `merged` over the registry and git (git-release.sh's rules, run as git programs, since that lib stays bash for its other callers; `fleet-bench chain`'s release link reads what shipped and what owns a version there too, `version.rs`), `show` and `check` over the snapshot, and the bash entry keeps `refresh`, calling the front for each provenance word, each row's telemetry and the stage and link facts (`facts.rs`, `links.rs`). `agent-usage` has a front the same way (`src/usage/`, plan `telemetry-rollups-in-rust`): `session`, `rows`, `rollup`, `changelog`, `backfill`, `langfuse`, `spend` and `export` run in process, over the session registry, transcripts, Prometheus and Langfuse. The spend check requires a cost-series baseline before comparing its window to the ceiling; export reads live sessions through agent-core and distinguishes idle sessions from missing telemetry. Both checks report unreadable data with exit 2; missing cost or runner series trips export with exit 1. Langfuse reads its configured key file and keeps credentials off process arguments. `agentctl-session-outcomes` is Rust whole (`--version` says `bash none`): `src/session_outcomes/` serves `run`, `lessons`, `rework`, `langfuse`, `headless-rows`, `transcript-reads` and `backfill-harness`, and `src/outcome_rows/` the readers of its store (`worst`, `ran`, `ended`, `card`), which hub-core and agent-ask call in process; fleet-triage's retro reads the lesson sigs and seen markers in `lessons --json --seen`. `agent-queue` is Rust whole (`--version` says `bash none`, P94): `src/queue/front.rs` serves every verb in process over the store core in `src/queue/` (the lock and its miss line, finding an item, done lookups, states, moves, the `lock-miss` report, and which live item already owns a row, cause, PR, area or plan phase, and the accounts file for fleet-dispatch's bash as `accounts` and `account-name`), which the bash tools still call as `agent-queue store <op>`, and a stale build that predates an op exits 78 naming the rebuild; `src/queue/hub.rs` runs the read verbs (`list`, `stats` and `show`, each with `--json`) for hub-core in its own process, which `System` calls before it spawns anything (P10, ar-10139): the verb is the one the binary runs, its lines and refusals kept on the calling thread, so agent-web and the hub TUI spawn no `agent-queue` to read the queue and the Runner fakes in their tests still serve canned output; `src/queue/glue.rs` answers the probes the hold evaluator runs (`agent-queue glue`: a PR's state, list and checkout, the rbw listing, the hand session, a plan's phases), with the roster (`hosts.rs`) and the tools lease (`fleet-lease`) read in process, the ssh hop run as `fleet-host-run`, and the forge reads and `host_creds` run as `.local/bin/forge-pr`, the program form of forge-pr.sh and origin-repo.sh, so those keep their one home in the shared libs. `claude-acct` is Rust whole (`--version` says `bash none`, P121): `src/acct/launch.rs` and `src/acct/park/` serve the launch and park verbs (pick, run, scope, link, plans-store, token, token push, token-prefix, setup-token, check tokens; park, move, unpark, cancel-ci, trust), and `src/acct/cli.rs` the report verbs (status, room, check, textfile, gateway, models, usage-source, cost, accounts-json) over the report computations (`report.rs`), the gateway and route probes (`route.rs`), the source readers (`read.rs`), the usage pass and its caches (`fetch.rs`, `sources.rs`, `lives.rs`) and the core (`core.rs`: which account and gateway a pid runs under, the live claudes, an account's email); prom.sh and prom-textfile.sh stay bash, sourced one at a time, and agent-core's `account.rs` is the one reader of the accounts file. `agent-land` is Rust whole (`--version` says `bash none`, P17): `src/land/run/` is the landing (arguments, the item, the checkout it lands in, the base and its checks, the merge, the record and the after-merge steps), `src/land/gate/` one file per gate, the private overlay's among them, over the forge reads and writes beside them (`pr.rs`, `queue.rs`, `checks.rs`, `open_prs.rs`, `outage.rs`); `agent-land store <op>` answers one of those reads, or runs one gate alone over a landing given as JSON (`store gate`), for the outage worker and the tests, which put a stub in a tool's place with `FLEET_TOOL_STUBS`. `agent-ask`, like `fleet-forge` below, is a bin with no bash tool behind it (`--version` says `bash none`): `src/ask/cli.rs` serves every verb in process, on the `Ask` type in agent-core `asks.rs`, the one reader of an ask file, and the shared `.local/lib` files it needs (capabilities.sh, fleet-hosts.sh and the rest) stay bash, sourced one at a time by `sys::bash` in `src/ask/sys.rs`, while the judge, budget and call ledger reads run in process (`src/judge.rs`, `src/budget.rs`, `src/calls.rs`); judge-eval, its one bash reader, calls `agent-ask store <op>` (`setting`, `picks`, `live-rules`). `judge-eval` has a front of its own (`src/judge_eval/`): `prompts` (what each lane is told and held to) and `calls` (what a run off a lease holder or on a peer reads over ssh) are native, its entry `.local/src/judge-eval/judge-eval` calls the call reads as `judge-eval store <op>` through `je_store`, and the scoring verbs stay bash until they move (plan `telemetry-rollups-in-rust`). fleet-bench's front holds its pure readers (`src/bench/`), which the bash calls through `bench_store` in its `lib/core.sh`: `store outcomes-newest`, the newest outcome line of each session (`outcomes_newest`, `outcomes_by_session`), and the `board` report's `store board-json`, `board-table`, `board-vs` and `board-tree` over the files the native `board` verb gathers (`bench/native/board_run.rs`), `lib/sample.sh`'s readers and textfile lines (`store new-estimates`, `new-scores`, `window-stats`, `run-carry` (the sampler's carry of a stall or wait across windows), `live` (`latest_live`, `live_now`), `bench-prom`, `projects-prom`, `after-merge-prom` and `vitals`, in `src/bench/sample.rs` and `src/bench/prom.rs`, the sampler keeping its steps, state files and pushes), and the findings ops `store finding-limits`, `findings-run` and `loop-episodes` (`src/bench/findings.rs`, served from `reds_ops.rs`) over what `lib/findings.sh` gathers from Prometheus, the merges, the progress tail and Sentinel's watch states, and the `review`, `sections` and `prs` verbs, native whole (`src/bench/native/review.rs` and `src/bench/native/prs.rs` gather the gh, Forgejo, PR store and ledger reads; `src/bench/review.rs` and `src/bench/prs.rs` count and class), which serve scorecard.sh the store op `sections-section`, and the red routes (`src/bench/routes.rs`: `store triage-route`, `triage-lookup`, `triage-coverage` (the SKILL check, the unrouted keys and the closed owned rows, or their count with `--count`) and the watch readers `watch-row`, `watch-fault`, `watch-title`, `watch-key`, and `triage-settings`, the triage settings' defaults in `routes::SETTINGS`, which fleet-bench evals at start and hub-core's `reds::routes` reads in process), which one-line wrappers in `lib/core.sh` keep under the old function names for chain and fleet-triage, the watch half of the reds (`src/bench/triage.rs`: `store triage-watch-rows`, `triage-watch-keys`, `triage-watch-tripped`, `triage-log-lines`, `triage-routed`, wrapped in `lib/reds.sh`), the rules every watch reader shares (`src/bench/watch.rs`: `store watch-level`, `watch-stale`, `watch-uncovered`, `watch-quarantined`), which `.local/lib/sentinel-watch.sh` calls by the binary beside it so agent-mqtt-publish and the tmux fleet view read the same rule (a user-written ERE, such as a route, `TRIAGE_ERR_RE` or a manifest's `fault:`, matches through `src/ere.rs`, libc's POSIX ERE as bash `=~` and GNU sed use it, so the crate takes no regex dependency), and the windowed KPIs' `store kpi-json`, `kpi-table`, `kpi-trend` and `kpi-effect` over the outcome, CI, canary and token rows `lib/kpi.sh` gathers (`src/bench/kpi.rs`, read by kpi, its `--trend`, effect, chain and the scorecard), `store skills-json` and `store landed-json` with their `-table` forms over the done items, outcome, reds, CI, effect and chain event rows the native skills and landed verbs gather (`src/bench/native/reds/gather.rs`, `src/bench/skills.rs`, `src/bench/landed.rs`, and `src/bench/items.rs`, the item helpers they share), `store kpi-live` over the ask, startup, sandbox, pool and churn rows and the comms, judge, owners and parity objects `kpi_live` gathers (`src/bench/live.rs`, `src/bench/churn.rs`), and `store startup` and `store churn`, the two verbs whole (`src/bench/startup.rs`), `store inflow`, the census of a project's open rows and arrivals by source (`src/bench/inflow.rs`; churn and inflow read the chain event log through the one reader in `src/bench/events.rs`), and `store queue-stats`, `queue-line`, `queue-section`, `requests-first` and `requests`, the shaping of `queue`, the scorecard's queue section and `requests` over what `lib/kpi.sh` gathers (`src/bench/queue.rs`, `src/bench/requests.rs`), and the scorecard's sections as store ops (`src/bench/scorecard.rs`: headline, sessions, depth, session time, windows, epics, forecast, wakes, bottleneck and time) over the rows `lib/scorecard.sh` gathers, which keeps the composing, and the models report's `store models-json` over the item, outcome, CI, moved-repo, lane-log, void and session rows `models_json` gathers, with `models-table`, `trainee-pool`, `trainee-pairs` and `parity-kpi` over its JSON (`src/bench/models.rs`); its tests source the entry as `$SUBJECT_SRC` (`tests/unit/fleet_bench/common.bash`), and a CI job with no build runs the entry by path (`ledger.yml`, `gate-guard.yml`). `wt new` copies the main checkout's build into a new worktree when the tree has none that runs (`crate_borrow` in `.local/lib/crate-links.sh`, which warns when the copy does not run either), and a worktree that edits the crate builds its own with `cargo build --release --manifest-path .local/src/fleet/Cargo.toml` (into the workspace's one target, `.local/src/target`); autopull, the installer and CI's `queue-bin` job build it everywhere else; the second line of each lib says what it holds. The lib a function lives in is the tree's own answer (`rg -n '^<name>()' .local/src/<tool>/lib`); the concern map the tools were first split by, with its counts at the base, is plan ar-6688 (`pasted-content-id-e0d8-92-plan-cheerful-stardust`, "Concern map at 24381e1e9"). `fleet-sessions` is Rust whole (`--version` says `bash none`, P268): `src/sessions/verbs.rs` serves every verb in process, `conf.rs` reads its settings (defaults in `src/sessions/defaults.conf`), and `store <op>` (`cli.rs`) is the surface its pass child, its tests and `fleet-close-diff` call. Its modules in `src/sessions/`: the PR-train reads in `prs.rs`, the PR store files and cells in `prs_store.rs`, the PR proof in `proof.rs`, the landing reads of an open PR in `landing.rs`, the shepherd ledger and session labels in `ledger.rs`, the asks, parks and store tops in `facts.rs`, the item reads of a row in `items.rs` (P98), main health in `health.rs` over the streak rule in `src/streaks.rs` (P107), a row's first reads in `row.rs` (P116), the process probes in `probes.rs` (`fleet-worker-panel.sh` keeps its own for a worker's `wait`; P110), the git facts in `gitfacts.rs`, the views over the state document in `views.rs`, the holder's row `close --self` reads in `held.rs`, the bucket classifier in `bucket.rs`, the tick's reads in `tick.rs` (P99), the tick, pass and write in `driver/` (P266) and the close verdict in `close.rs` (P267). The shared `.local/lib` files it needs stay bash, sourced one at a time. `~/.local/state/fleet/state.json` is read by `FleetState` in agent-core `fleet_state.rs`, which `hub-core` and the vocab read through, and by the fleet crate's `views.rs` through `crate::json`, since a FleetState row is a `serde_json::Value`, which prints numbers and orders keys unlike the jq output the views keep (`src/json.rs`); the PR store and its fills (`fills.rs`), the PRs a session or its items hold (`own_prs.rs`) and the handed-on reads (`handed.rs`) read through one pass (`pass.rs`, P105); a row's tail (its bucket, the fact a nudge is keyed on, and its record) is `src/sessions/tail/` (P112), and `src/sessions/collect/` builds every row (P260). `fleet-shepherd` is Rust whole too (`src/shepherd/`, `--version` says `bash none`, P102): `cli.rs` serves every verb in process, `conf.rs` reads its settings (defaults in `src/shepherd/defaults.conf`, the `runner.shepherd.*` settings in its conf over them), `pass.rs` runs a pass or a check under the run lock, `launch.rs` writes the pane's `.pass.sh` and starts it, and `score.rs` scores the last pass; hub-core reads its stats and an item's budget in process through `stats.rs`'s `Reader` (`hub_core::shepherd::read`, `session_page`), so neither hub runs `fleet-shepherd`. `fleet-forge` is the other bin with no bash tool behind it: the CLI over agent-core's `forge` module (the Forgejo client: hosts, the remote a checkout lands on, auth, calls with the proxy retry, paging, PR, statuses and checks), which `origin-repo.sh` and `forge-pr.sh` call through `fleet_forge` one-liners. `agent-core` is a third bin with no bash tool behind it, the shared libs' verbs in one group per lib (`src/core_cli/`): `agent-core proof` serves the runner verdict and outcome writer in `src/proof.rs`, which `.local/lib/agent-proof.sh` wraps one function per verb and fleet-shepherd calls in process (P174), while the lib keeps the verdict vocabulary lines its readers parse. `agent-core pick` is the test picker: `files` judges every test of a tier against one change in one call (`fleet::test_pick`, P214), with its reads (`agent_core::pick`) and per-change state (`agent_core::pick::state`, P213) run in process, and the verbs left for the shell are `uncomment`, `touched` and `trace-sums` (P211), `trace-read` (P212), and `word-re`, `helpers` and `bash-entry` (P213), which `.local/lib/uncomment.sh`'s `pick_core` runs for test-pick.sh, tests/pick.sh and release-state; tests/pick.sh runs the whole tier when that agent-core does not run the verb or the change touches the picker's Rust half (P199).

`fleet`'s `src/links_rules.rs` owns started-row ownership and landed-epic selection for dispatch and bench. Their `store row-owners` and `store landed-epics` calls share those rules in process; `ROW_OWNED_JQ` and `epic-landed.jq` are deleted. A failed board or item read fails the ownership call; bench keeps an unread queue's owned indices null so stale-doing reads unknown.

`agent-core live` (`rows`, `files`, `ids`, `alive`, over `live.rs`), `agent-core transcript` (over `session.rs`) and `agent-core state` (`file`, `stale-secs`, `rows`, `refresh`, over `fleet_state.rs`) replaced the shared libs `live-sessions.sh`, `claude-transcript.sh` and `fleet-state-doc.sh` (P173); a bash tool calls it by the bin dir it already finds its siblings in. `agent-core hosts` (`repo`, `ref`, `stamp`, `inventory`, `fresh`, `fetch`, `list`, `cap`, `ci-only`, `ssh-why`, `run`, `ssh` (the one ssh path, `host_ssh.rs`), `panel-file`, `panel-publish`, `panel-snapshot`, over `fleet/src/hosts.rs`) holds the roster reads of `fleet-hosts.sh`, which keeps the panel walk and thin wrappers for the ssh path (`fleet_host_run`, `_fh_ssh`) and calls agent-core from PATH (P175). `agent-core project` (`canonical`, `of-code`, `codes`, `board`, `slug`, `for-path`, over the `project-map` crate) answers `project-name.sh`'s six name functions, now one-line wrappers that call the agent-core beside the lib, never PATH's; with no registry file the lib answers by the registry-free rules in its `_pn_core`, and with a registry but no build it exits 127 (P177). `agent-core prom` (`q`, `vm`, `range`, `dur`, `label-re`, over agent-core `prom.rs`) and `agent-core telemetry` (`attr`, `launch`, `launch-env`) hold the bodies of `.local/lib/prom.sh` and `.config/shared-hooks/claude-telemetry.sh`, whose functions are one-line wrappers that call the agent-core beside the lib (exit 127 with no build); claude-telemetry.sh keeps its exports and the LAN guard, and is run as a program (`launch-env`, `exec`, `launch`) by claude-acct and the shepherd; fleet-shepherd, fleet-bench, claude-acct and hub-core read Prometheus in process through `agent_core::prom` (P178). `agent-core audit record`, `agent-core machine-mode` (`mode`, `level`, `scale`) and `agent-core capabilities` (`acts`, `keys`), over agent-core's `audit.rs`, `machine_mode.rs` and `capabilities.rs`, answer `audit.sh`, `machine-mode.sh` and `capabilities.sh`, now wrappers that call agent-core from PATH; `audit.sh` keeps its caller-records test, `machine-mode.sh` keeps the machine-mode CLI's own reads of the hours, modes and state files and its `current_mode` and `machine_level` (keep: machine-clock.timer runs on every host, one with no fleet build included; `machine_level.bats` pins them to `agent-core machine-mode mode` and `level`), and on a host with no agent-core the audit line says it was not recorded while `level_scale` exits 127 (P182). `agent-core budget` (over `fleet/src/budget.rs`), `agent-core calls` (over `calls.rs`) and `agent-core judge` (over `judge.rs`) hold the bodies of agent-run's `lib/budget.sh` and `lib/calls.sh` and of `.local/lib/judge.sh`, which keep their data lines (the budget defaults, the ledger caps, the judge's criteria, hard stops and levels) and one-line wrappers; Rust reads those lines and `panel-palette.sh`'s colours through agent-core's `shlib.rs`, so agent-ask and fleet-shepherd source none of them (P176). `agent-core sandbox` (over `fleet/src/sandbox.rs`) replaced agent-run's `lib/sandbox.sh` and `sandbox-hold`, and fleet-dispatch's `harness-ready`, `harness-prep` and `lane-sandbox` verbs (`src/dispatch/ready.rs`) read the same crate (P221b, ar-10945).

### Rust or bash

Every bash file of the agent system has one verdict here and an owner (ar-8548, widened by ar-10973): each `.local/src/*/lib/*.sh`, and each bash file (a `.sh` name or a sh or bash shebang) in `.local/src`, `.local/src/<dir>` (the tool entries and their top-level scripts), `.local/bin`, `.local/lib`, `.claude/hooks` and `.config/shared-hooks`. The rule is epic ar-8003's: a file that reads or writes a registered store's records (the queue, asks, sessions, bench, the boards) or makes a fleet decision over them moves into a crate, where types and unit tests pay, and its calls to our own tools become calls in the same process. A file whose work is running outside programs over files no store registers (git trees, tmux, the harness argv, doc text), or a hook that passes its payload to our tools, stays bash: Rust measured 97% subprocess time on agent-panel, so a port buys nothing there. Glue stays a standalone program the Rust runs, never a sourced lib, as `agent-queue glue` is. A lib that bash callers still source ends in a program block for the Rust (`tmux-pane.sh leave-mode`, `tmux-servers.sh all`, `mem0.sh search`, `dispatch-wake.sh wake`), so it keeps one home; claude-acct, agent-ask and fleet-shepherd source none (`tests/lint-layers.py`). A bash file in those dirs that is not part of the agent system (desktop, installer, product or personal tools) has a row saying so, so a new file is judged once by the PR that adds it. Measured at 7646a9bd6d: 396 files; 115 (35,171 code lines) go to Rust, 206 (19,533) stay bash as glue, 1 (362) goes with its store, and 74 (8,417) are outside the agent system. `gungan` is a submodule with its own repo, so its files are not counted here. The first cell is a tool, naming files in its `lib/`, or a repo dir starting with a dot, naming files under it. Carried by is the open row, plan phase or outbox line that moves the file, or `stays` for bash; each outbox line is a port row filed by ar-10973 under epic ar-8003. System is the project-map system that owns the code. One row names one file, sorted by the first cell, then the file (`LC_ALL=C`), so two PRs that touch different files edit different lines. A PR that deletes, adds or renames one of these files edits its row here: the `Rust or bash` test in `tests/integ/tree_scans.bats` fails a file this table does not name, a name with no file, a file in two rows, a row naming two files, and a row out of order.

<!-- inventory -->
| Tool or dir | Files | Verdict | Carried by | System |
| --- | --- | --- | --- | --- |
| `.claude/hooks` | `codex-item-stop.sh` | Bash: glue, a Claude hook that reads its payload and calls our tools as programs | stays | sessions |
| `.claude/hooks` | `context-budget-guard.sh` | Bash: glue, a Claude hook that reads its payload and calls our tools as programs | stays | notes |
| `.claude/hooks` | `item-first-edit.sh` | Bash: glue, a Claude hook that reads its payload and calls our tools as programs | stays | sessions |
| `.claude/hooks` | `manual-mode-investigate.sh` | Bash: glue, a Claude hook that reads its payload and calls our tools as programs | stays | sessions |
| `.claude/hooks` | `plan-approved.sh` | Rust: plan phase reads and the plan hooks' decisions over the plan store | outbox: the plan hooks and plan-phases.sh in Rust | dispatch |
| `.claude/hooks` | `plan-standard.sh` | Rust: plan phase reads and the plan hooks' decisions over the plan store | outbox: the plan hooks and plan-phases.sh in Rust | dispatch |
| `.claude/hooks` | `pre-stop-checks.sh` | Bash: glue, a Claude hook that reads its payload and calls our tools as programs | stays | sessions |
| `.claude/hooks` | `stop-checks.d/10-git-workflow.sh` | Bash: glue, a Claude hook that reads its payload and calls our tools as programs | stays | sessions |
| `.claude/hooks` | `stop-post.d/80-session-register.sh` | Rust: joins over the session registry, its transcripts and the stores a session starts from | outbox: the session registry readers in Rust | sessions |
| `.claude/hooks` | `stop-post.d/85-sync-plans.sh` | Bash: glue, a Claude hook that reads its payload and calls our tools as programs | stays | dispatch |
| `.claude/hooks` | `stop-post.d/86-empty-wakes.sh` | Rust: joins over the session registry, its transcripts and the stores a session starts from | outbox: the session registry readers in Rust | sessions |
| `.claude/hooks` | `stop-post.d/87-regen-anchor.sh` | Bash: glue, a Claude hook that reads its payload and calls our tools as programs | stays | notes |
| `.claude/hooks` | `stop-post.d/88-ask-filed.sh` | Bash: glue, a Claude hook that reads its payload and calls our tools as programs | stays | sessions |
| `.claude/hooks` | `stop-post.d/89-coord-watch.sh` | Bash: glue, a Claude hook that reads its payload and calls our tools as programs | stays | sessions |
| `.claude/hooks` | `stop-post.d/90-session-spend.sh` | Bash: glue, a Claude hook that reads its payload and calls our tools as programs | stays | telemetry |
| `.claude/hooks` | `stop-post.d/91-item-open.sh` | Bash: glue, a Claude hook that reads its payload and calls our tools as programs | stays | sessions |
| `.claude/hooks` | `stop-post.d/94-self-close.sh` | Bash: glue, a Claude hook that reads its payload and calls our tools as programs | stays | sessions |
| `.claude/hooks` | `stop-post.d/95-wind-down.sh` | Bash: glue, a Claude hook that reads its payload and calls our tools as programs | stays | sessions |
| `.config/shared-hooks` | `anchor-lib.sh` | Bash: glue, a hook or sourced helper that calls our tools as programs or sets env | stays | notes |
| `.config/shared-hooks` | `archive-stale-plans.sh` | Bash: glue, a hook or sourced helper that calls our tools as programs or sets env | stays | dispatch |
| `.config/shared-hooks` | `ask-settle.sh` | Bash: glue, a hook or sourced helper that calls our tools as programs or sets env | stays | sessions |
| `.config/shared-hooks` | `claude-telemetry.sh` | Bash: glue, a hook or sourced helper that calls our tools as programs or sets env | stays | telemetry |
| `.config/shared-hooks` | `compact-prep.sh` | Bash: glue, a hook or sourced helper that calls our tools as programs or sets env | stays | sessions |
| `.config/shared-hooks` | `project-name.sh` | Rust: lessons scoring and the project registry lookups and checks over the sheets and the board | outbox: lessons, quarantine-expiry and the project registry checks in Rust | dispatch |
| `.config/shared-hooks` | `session-preflight.sh` | Rust: joins over the session registry, its transcripts and the stores a session starts from | outbox: the session registry readers in Rust | sessions |
| `.config/shared-hooks` | `worktree-create.sh` | Bash: glue, a hook or sourced helper that calls our tools as programs or sets env | stays | dispatch |
| `.config/shared-hooks` | `worktree-remove.sh` | Bash: glue, a hook or sourced helper that calls our tools as programs or sets env | stays | dispatch |
| `.local/bin` | `agent-agy` | Bash: glue, runs git, gh, tmux, ssh, systemd or our tools as programs, with no store logic | stays | dispatch |
| `.local/bin` | `agent-codex` | Bash: glue, runs git, gh, tmux, ssh, systemd or our tools as programs, with no store logic | stays | dispatch |
| `.local/bin` | `agent-hold` | Rust: the hold and proposal stores and the ask resumes decide over store records | outbox: agent-hold, agent-propose, ask-resume and ask-sweep logic in Rust | sessions |
| `.local/bin` | `agent-mqtt-publish` | Rust: entities built from the runner, watch and queue stores | outbox: agent-mqtt-publish's entities built in Rust | views |
| `.local/bin` | `agent-propose` | Rust: the hold and proposal stores and the ask resumes decide over store records | outbox: agent-hold, agent-propose, ask-resume and ask-sweep logic in Rust | sessions |
| `.local/bin` | `agent-request` | Bash: glue, runs git, gh, tmux, ssh, systemd or our tools as programs, with no store logic | stays | dispatch |
| `.local/bin` | `agent-sms` | Bash: glue, runs git, gh, tmux, ssh, systemd or our tools as programs, with no store logic | stays | sessions |
| `.local/bin` | `agent-voice` | Bash: glue, runs git, gh, tmux, ssh, systemd or our tools as programs, with no store logic | stays | sessions |
| `.local/bin` | `agent-web-exit` | Bash: glue, runs git, gh, tmux, ssh, systemd or our tools as programs, with no store logic | stays | telemetry |
| `.local/bin` | `agent-web-record` | Bash: glue, runs git, gh, tmux, ssh, systemd or our tools as programs, with no store logic | stays | views |
| `.local/bin` | `agentctl` | Rust: kblab fronts the runners and agentctl is retired | ar-10162 | dispatch |
| `.local/bin` | `agentctl-deploy-step` | Bash: glue, runs git, gh, tmux, ssh, systemd or our tools as programs, with no store logic | stays | dispatch |
| `.local/bin` | `agentctl-docs-cleanup` | Bash: glue, runs git, gh, tmux, ssh, systemd or our tools as programs, with no store logic | stays | notes |
| `.local/bin` | `agentctl-inbox-plan` | Rust: plans, routes and cuts over the board lines notes-cli owns | outbox: the inbox runners, wave-roll and release-cut in Rust | notes |
| `.local/bin` | `agentctl-inbox-triage` | Rust: plans, routes and cuts over the board lines notes-cli owns | outbox: the inbox runners, wave-roll and release-cut in Rust | notes |
| `.local/bin` | `agentctl-release-cut` | Rust: plans, routes and cuts over the board lines notes-cli owns | outbox: the inbox runners, wave-roll and release-cut in Rust | dispatch |
| `.local/bin` | `agentctl-steps` | Bash: glue, runs git, gh, tmux, ssh, systemd or our tools as programs, with no store logic | stays | dispatch |
| `.local/bin` | `agentctl-wave-roll` | Rust: plans, routes and cuts over the board lines notes-cli owns | outbox: the inbox runners, wave-roll and release-cut in Rust | notes |
| `.local/bin` | `alertmanager-fleet` | Bash: glue, runs git, gh, tmux, ssh, systemd or our tools as programs, with no store logic | stays | telemetry |
| `.local/bin` | `app-flags` | Bash: not agent system (desktop, installer, product or personal tool) | stays | none |
| `.local/bin` | `apply-windows-configs` | Bash: not agent system (desktop, installer, product or personal tool) | stays | none |
| `.local/bin` | `ask-local` | Bash: glue, runs git, gh, tmux, ssh, systemd or our tools as programs, with no store logic | stays | notes |
| `.local/bin` | `ask-resume` | Rust: the hold and proposal stores and the ask resumes decide over store records | outbox: agent-hold, agent-propose, ask-resume and ask-sweep logic in Rust | sessions |
| `.local/bin` | `ask-sweep` | Rust: the hold and proposal stores and the ask resumes decide over store records | outbox: agent-hold, agent-propose, ask-resume and ask-sweep logic in Rust | sessions |
| `.local/bin` | `aws-rbw-creds` | Bash: not agent system (desktop, installer, product or personal tool) | stays | none |
| `.local/bin` | `battlenet` | Bash: not agent system (desktop, installer, product or personal tool) | stays | none |
| `.local/bin` | `binks-demo` | Bash: not agent system (desktop, installer, product or personal tool) | stays | none |
| `.local/bin` | `bluesky-post` | Bash: not agent system (desktop, installer, product or personal tool) | stays | none |
| `.local/bin` | `boot-cause` | Bash: glue, runs git, gh, tmux, ssh, systemd or our tools as programs, with no store logic | stays | telemetry |
| `.local/bin` | `bose-audio` | Bash: not agent system (desktop, installer, product or personal tool) | stays | none |
| `.local/bin` | `build-run` | Bash: glue, runs git, gh, tmux, ssh, systemd or our tools as programs, with no store logic | stays | dispatch |
| `.local/bin` | `build-scope` | Bash: glue, runs git, gh, tmux, ssh, systemd or our tools as programs, with no store logic | stays | dispatch |
| `.local/bin` | `ci-lost-runner` | Bash: glue, runs git, gh, tmux, ssh, systemd or our tools as programs, with no store logic | stays | dispatch |
| `.local/bin` | `claude-cloud-run` | Bash: glue, runs git, gh, tmux, ssh, systemd or our tools as programs, with no store logic | stays | dispatch |
| `.local/bin` | `control-menu` | Bash: glue, runs git, gh, tmux, ssh, systemd or our tools as programs, with no store logic | stays | views |
| `.local/bin` | `coord-watch` | Rust: joins over the session registry, its transcripts and the stores a session starts from | outbox: the session registry readers in Rust | sessions |
| `.local/bin` | `desk` | Bash: not agent system (desktop, installer, product or personal tool) | stays | none |
| `.local/bin` | `detect-gpu` | Bash: not agent system (desktop, installer, product or personal tool) | stays | none |
| `.local/bin` | `dirty-mains` | Bash: glue, runs git, gh, tmux, ssh, systemd or our tools as programs, with no store logic | stays | dispatch |
| `.local/bin` | `dirty-park` | Bash: glue, runs git, gh, tmux, ssh, systemd or our tools as programs, with no store logic | stays | dispatch |
| `.local/bin` | `discord-post` | Bash: not agent system (desktop, installer, product or personal tool) | stays | none |
| `.local/bin` | `dotfiles-autopull` | Bash: glue, runs git, gh, tmux, ssh, systemd or our tools as programs, with no store logic | stays | dispatch |
| `.local/bin` | `dotfiles-deploy` | Bash: glue, runs git, gh, tmux, ssh, systemd or our tools as programs, with no store logic | stays | dispatch |
| `.local/bin` | `dotfiles-drift` | Bash: glue, runs git, gh, tmux, ssh, systemd or our tools as programs, with no store logic | stays | telemetry |
| `.local/bin` | `event-catalogue` | Bash: not agent system (desktop, installer, product or personal tool) | stays | none |
| `.local/bin` | `firefox-work` | Bash: not agent system (desktop, installer, product or personal tool) | stays | none |
| `.local/bin` | `fleet-agent` | Bash: glue, runs git, gh, tmux, ssh, systemd or our tools as programs, with no store logic | stays | dispatch |
| `.local/bin` | `fleet-assess` | Rust: lease election, the dispatch gate verdict, the start-rate mode and typed settings | outbox: fleet-lease, fleet-assess, machine-mode and settings logic in Rust | dispatch |
| `.local/bin` | `fleet-close-diff` | Rust: joins over the session registry, its transcripts and the stores a session starts from | outbox: the session registry readers in Rust | sessions |
| `.local/bin` | `fleet-failover-drill` | Bash: glue, runs git, gh, tmux, ssh, systemd or our tools as programs, with no store logic | stays | dispatch |
| `.local/bin` | `fleet-host-panel` | Bash: glue, runs git, gh, tmux, ssh, systemd or our tools as programs, with no store logic | stays | dispatch |
| `.local/bin` | `fleet-host-run` | Bash: glue, runs git, gh, tmux, ssh, systemd or our tools as programs, with no store logic | stays | dispatch |
| `.local/bin` | `fleet-lease` | Rust: lease election, the dispatch gate verdict, the start-rate mode and typed settings | outbox: fleet-lease, fleet-assess, machine-mode and settings logic in Rust | dispatch |
| `.local/bin` | `fleet-lease-page-drill` | Bash: glue, runs git, gh, tmux, ssh, systemd or our tools as programs, with no store logic | stays | dispatch |
| `.local/bin` | `fleet-node` | Bash: glue, runs git, gh, tmux, ssh, systemd or our tools as programs, with no store logic | stays | dispatch |
| `.local/bin` | `fleet-presence` | Bash: glue, runs git, gh, tmux, ssh, systemd or our tools as programs, with no store logic | stays | sessions |
| `.local/bin` | `forge-failover` | Bash: glue, runs git, gh, tmux, ssh, systemd or our tools as programs, with no store logic | stays | dispatch |
| `.local/bin` | `forge-pr` | Bash: glue, runs git, gh, tmux, ssh, systemd or our tools as programs, with no store logic | stays | dispatch |
| `.local/bin` | `forgejo-token` | Bash: glue, runs git, gh, tmux, ssh, systemd or our tools as programs, with no store logic | stays | dispatch |
| `.local/bin` | `freerdp-avd-build` | Bash: not agent system (desktop, installer, product or personal tool) | stays | none |
| `.local/bin` | `gate-test-run` | Bash: glue, runs git, gh, tmux, ssh, systemd or our tools as programs, with no store logic | stays | sessions |
| `.local/bin` | `gh` | Bash: glue, runs git, gh, tmux, ssh, systemd or our tools as programs, with no store logic | stays | dispatch |
| `.local/bin` | `gh-app` | Bash: glue, runs git, gh, tmux, ssh, systemd or our tools as programs, with no store logic | stays | dispatch |
| `.local/bin` | `gh-run-chain` | Bash: glue, runs git, gh, tmux, ssh, systemd or our tools as programs, with no store logic | stays | dispatch |
| `.local/bin` | `gh-run-wait` | Bash: glue, runs git, gh, tmux, ssh, systemd or our tools as programs, with no store logic | stays | dispatch |
| `.local/bin` | `git-credential-forgejo` | Bash: glue, runs git, gh, tmux, ssh, systemd or our tools as programs, with no store logic | stays | dispatch |
| `.local/bin` | `git-store-fsck` | Bash: glue, runs git, gh, tmux, ssh, systemd or our tools as programs, with no store logic | stays | dispatch |
| `.local/bin` | `hub-figure` | Bash: glue, runs git, gh, tmux, ssh, systemd or our tools as programs, with no store logic | stays | views |
| `.local/bin` | `hypr-binds` | Bash: not agent system (desktop, installer, product or personal tool) | stays | none |
| `.local/bin` | `karakeep-menu` | Bash: not agent system (desktop, installer, product or personal tool) | stays | none |
| `.local/bin` | `kblab-app` | Bash: not agent system (desktop, installer, product or personal tool) | stays | none |
| `.local/bin` | `kblab-menu` | Bash: not agent system (desktop, installer, product or personal tool) | stays | none |
| `.local/bin` | `keys` | Bash: not agent system (desktop, installer, product or personal tool) | stays | none |
| `.local/bin` | `kit-lock` | Bash: not agent system (desktop, installer, product or personal tool) | stays | none |
| `.local/bin` | `knowledge-retired` | Bash: glue, runs git, gh, tmux, ssh, systemd or our tools as programs, with no store logic | stays | notes |
| `.local/bin` | `laptop-kbd` | Bash: not agent system (desktop, installer, product or personal tool) | stays | none |
| `.local/bin` | `lessons` | Rust: lessons scoring and the project registry lookups and checks over the sheets and the board | outbox: lessons, quarantine-expiry and the project registry checks in Rust | notes |
| `.local/bin` | `machine-mode` | Rust: lease election, the dispatch gate verdict, the start-rate mode and typed settings | outbox: fleet-lease, fleet-assess, machine-mode and settings logic in Rust | dispatch |
| `.local/bin` | `machine-role` | Bash: glue, runs git, gh, tmux, ssh, systemd or our tools as programs, with no store logic | stays | notes |
| `.local/bin` | `mastodon-post` | Bash: not agent system (desktop, installer, product or personal tool) | stays | none |
| `.local/bin` | `mercury-auth-probe` | Bash: not agent system (desktop, installer, product or personal tool) | stays | none |
| `.local/bin` | `mkt` | Bash: not agent system (desktop, installer, product or personal tool) | stays | none |
| `.local/bin` | `mkt-drafts` | Bash: not agent system (desktop, installer, product or personal tool) | stays | none |
| `.local/bin` | `notes-clickup-fetch` | Bash: not agent system (desktop, installer, product or personal tool) | stays | none |
| `.local/bin` | `notes-mirror-shared` | Bash: not agent system (desktop, installer, product or personal tool) | stays | none |
| `.local/bin` | `notes-mobile` | Bash: not agent system (desktop, installer, product or personal tool) | stays | none |
| `.local/bin` | `notes-phone-setup` | Bash: not agent system (desktop, installer, product or personal tool) | stays | none |
| `.local/bin` | `notes-roll` | Bash: glue, runs git, gh, tmux, ssh, systemd or our tools as programs, with no store logic | stays | notes |
| `.local/bin` | `notes-termux-bootstrap` | Bash: not agent system (desktop, installer, product or personal tool) | stays | none |
| `.local/bin` | `notes-version-summary` | Bash: glue, runs git, gh, tmux, ssh, systemd or our tools as programs, with no store logic | stays | notes |
| `.local/bin` | `path-trace` | Bash: glue, runs git, gh, tmux, ssh, systemd or our tools as programs, with no store logic | stays | telemetry |
| `.local/bin` | `phone-backup` | Bash: not agent system (desktop, installer, product or personal tool) | stays | none |
| `.local/bin` | `plan-epic-answer` | Bash: glue, runs git, gh, tmux, ssh, systemd or our tools as programs, with no store logic | stays | dispatch |
| `.local/bin` | `pool-test-failures` | Bash: glue, runs git, gh, tmux, ssh, systemd or our tools as programs, with no store logic | stays | telemetry |
| `.local/bin` | `pr-land` | Bash: glue, runs git, gh, tmux, ssh, systemd or our tools as programs, with no store logic | stays | dispatch |
| `.local/bin` | `profile-apply` | Bash: not agent system (desktop, installer, product or personal tool) | stays | none |
| `.local/bin` | `project-map` | Bash: glue, runs git, gh, tmux, ssh, systemd or our tools as programs, with no store logic | stays | notes |
| `.local/bin` | `project-map-doctor` | Rust: lessons scoring and the project registry lookups and checks over the sheets and the board | outbox: lessons, quarantine-expiry and the project registry checks in Rust | notes |
| `.local/bin` | `project-stage-check` | Rust: lessons scoring and the project registry lookups and checks over the sheets and the board | outbox: lessons, quarantine-expiry and the project registry checks in Rust | notes |
| `.local/bin` | `project-timeline` | Bash: glue, runs git, gh, tmux, ssh, systemd or our tools as programs, with no store logic | stays | views |
| `.local/bin` | `provider-status` | Bash: glue, runs git, gh, tmux, ssh, systemd or our tools as programs, with no store logic | stays | telemetry |
| `.local/bin` | `quarantine-expiry` | Rust: lessons scoring and the project registry lookups and checks over the sheets and the board | outbox: lessons, quarantine-expiry and the project registry checks in Rust | notes |
| `.local/bin` | `rbw-put` | Bash: glue, runs git, gh, tmux, ssh, systemd or our tools as programs, with no store logic | stays | sessions |
| `.local/bin` | `release-legacy-archive` | Bash: glue, runs git, gh, tmux, ssh, systemd or our tools as programs, with no store logic | stays | telemetry |
| `.local/bin` | `repo-layout-check` | Bash: glue, runs git, gh, tmux, ssh, systemd or our tools as programs, with no store logic | stays | dispatch |
| `.local/bin` | `research-pick` | Rust: a scout that ranks facets and files board rows | outbox: the board scouts in Rust | dispatch |
| `.local/bin` | `rgs` | Bash: glue, runs git, gh, tmux, ssh, systemd or our tools as programs, with no store logic | stays | sessions |
| `.local/bin` | `runner-host-dark` | Bash: glue, runs git, gh, tmux, ssh, systemd or our tools as programs, with no store logic | stays | telemetry |
| `.local/bin` | `rustdesk` | Bash: not agent system (desktop, installer, product or personal tool) | stays | none |
| `.local/bin` | `sentry-issues` | Bash: not agent system (desktop, installer, product or personal tool) | stays | none |
| `.local/bin` | `session-snapshot` | Bash: glue, runs git, gh, tmux, ssh, systemd or our tools as programs, with no store logic | stays | sessions |
| `.local/bin` | `sessions` | Rust: joins over the session registry, its transcripts and the stores a session starts from | outbox: the session registry readers in Rust | sessions |
| `.local/bin` | `settings` | Rust: lease election, the dispatch gate verdict, the start-rate mode and typed settings | outbox: fleet-lease, fleet-assess, machine-mode and settings logic in Rust | dispatch |
| `.local/bin` | `skill-deploy` | Bash: glue, runs git, gh, tmux, ssh, systemd or our tools as programs, with no store logic | stays | notes |
| `.local/bin` | `skill-drift` | Bash: glue, runs git, gh, tmux, ssh, systemd or our tools as programs, with no store logic | stays | notes |
| `.local/bin` | `store-reviews` | Bash: not agent system (desktop, installer, product or personal tool) | stays | none |
| `.local/bin` | `store-sales` | Bash: not agent system (desktop, installer, product or personal tool) | stays | none |
| `.local/bin` | `store-sync` | Rust: merge and renumber rules over queue item files | outbox: store-sync's merge and renumber logic in Rust | dispatch |
| `.local/bin` | `store-sync-age` | Bash: glue, runs git, gh, tmux, ssh, systemd or our tools as programs, with no store logic | stays | telemetry |
| `.local/bin` | `sunshine-configure` | Bash: not agent system (desktop, installer, product or personal tool) | stays | none |
| `.local/bin` | `tailnet-key-expiry` | Bash: glue, runs git, gh, tmux, ssh, systemd or our tools as programs, with no store logic | stays | telemetry |
| `.local/bin` | `termux-fleet-onboard` | Bash: glue, runs git, gh, tmux, ssh, systemd or our tools as programs, with no store logic | stays | dispatch |
| `.local/bin` | `termux-lease` | Bash: glue, runs git, gh, tmux, ssh, systemd or our tools as programs, with no store logic | stays | dispatch |
| `.local/bin` | `termux-style` | Bash: not agent system (desktop, installer, product or personal tool) | stays | none |
| `.local/bin` | `timebox-flash` | Bash: not agent system (desktop, installer, product or personal tool) | stays | none |
| `.local/bin` | `timebox-panel` | Bash: not agent system (desktop, installer, product or personal tool) | stays | none |
| `.local/bin` | `token-expiry` | Bash: glue, runs git, gh, tmux, ssh, systemd or our tools as programs, with no store logic | stays | telemetry |
| `.local/bin` | `trivy-criticals` | Bash: not agent system (desktop, installer, product or personal tool) | stays | none |
| `.local/bin` | `user-units-failed` | Bash: glue, runs git, gh, tmux, ssh, systemd or our tools as programs, with no store logic | stays | telemetry |
| `.local/bin` | `vdi` | Bash: not agent system (desktop, installer, product or personal tool) | stays | none |
| `.local/bin` | `vdi-web` | Bash: not agent system (desktop, installer, product or personal tool) | stays | none |
| `.local/bin` | `win-key-task` | Bash: not agent system (desktop, installer, product or personal tool) | stays | none |
| `.local/bin` | `work-deploy` | Bash: glue, runs git, gh, tmux, ssh, systemd or our tools as programs, with no store logic | stays | notes |
| `.local/lib` | `agent-merge-proof.sh` | Bash: glue, a sourced helper over outside programs, paths or conf text, with no store logic | stays | dispatch |
| `.local/lib` | `agent-pane.sh` | Bash: glue, a sourced helper over outside programs, paths or conf text, with no store logic | stays | sessions |
| `.local/lib` | `agent-proof.sh` | Bash: glue, a sourced helper over outside programs, paths or conf text, with no store logic | stays | dispatch |
| `.local/lib` | `agent-store.sh` | Bash: glue, a sourced helper over outside programs, paths or conf text, with no store logic | stays | dispatch |
| `.local/lib` | `agent-units.sh` | Bash: glue, a sourced helper over outside programs, paths or conf text, with no store logic | stays | sessions |
| `.local/lib` | `agent-web-key.sh` | Bash: glue, a sourced helper over outside programs, paths or conf text, with no store logic | stays | views |
| `.local/lib` | `ask-store.sh` | Bash: glue, a sourced helper over outside programs, paths or conf text, with no store logic | stays | sessions |
| `.local/lib` | `audit.sh` | Bash: glue, a sourced helper over outside programs, paths or conf text, with no store logic | stays | telemetry |
| `.local/lib` | `board-keys.sh` | Rust: a Rust twin already holds the rule, so the lib goes with its last bash reader | outbox: delete each shared rule lib with a Rust twin | telemetry |
| `.local/lib` | `build-scope.sh` | Bash: glue, a sourced helper over outside programs, paths or conf text, with no store logic | stays | dispatch |
| `.local/lib` | `caller.sh` | Bash: glue, a sourced helper over outside programs, paths or conf text, with no store logic | stays | sessions |
| `.local/lib` | `capabilities.sh` | Bash: glue, a sourced helper over outside programs, paths or conf text, with no store logic | stays | sessions |
| `.local/lib` | `chain-event.sh` | Bash: glue, a sourced helper over outside programs, paths or conf text, with no store logic | stays | dispatch |
| `.local/lib` | `claude-end.sh` | Rust: a Rust twin already holds the rule, so the lib goes with its last bash reader | outbox: delete each shared rule lib with a Rust twin | telemetry |
| `.local/lib` | `cpu-temp.sh` | Bash: glue, a sourced helper over outside programs, paths or conf text, with no store logic | stays | telemetry |
| `.local/lib` | `crate-links.sh` | Bash: glue, a sourced helper over outside programs, paths or conf text, with no store logic | stays | dispatch |
| `.local/lib` | `dispatch-conf.sh` | Rust: a Rust twin already holds the rule, so the lib goes with its last bash reader | outbox: delete each shared rule lib with a Rust twin | dispatch |
| `.local/lib` | `dispatch-wake.sh` | Bash: glue, a sourced helper over outside programs, paths or conf text, with no store logic | stays | dispatch |
| `.local/lib` | `dotfiles-repos.sh` | Bash: glue, a sourced helper over outside programs, paths or conf text, with no store logic | stays | dispatch |
| `.local/lib` | `edit-tools.sh` | Bash: glue, a sourced helper over outside programs, paths or conf text, with no store logic | stays | sessions |
| `.local/lib` | `end-reasons.sh` | Rust: a Rust twin already holds the rule, so the lib goes with its last bash reader | outbox: delete each shared rule lib with a Rust twin | dispatch |
| `.local/lib` | `exit-codes.sh` | Bash: glue, a sourced helper over outside programs, paths or conf text, with no store logic | stays | dispatch |
| `.local/lib` | `fan-out.sh` | Bash: glue, a sourced helper over outside programs, paths or conf text, with no store logic | stays | dispatch |
| `.local/lib` | `fleet-hosts.sh` | Bash: glue, a sourced helper over outside programs, paths or conf text, with no store logic | stays | dispatch |
| `.local/lib` | `fleet-kubeconfig.sh` | Bash: glue, a sourced helper over outside programs, paths or conf text, with no store logic | stays | dispatch |
| `.local/lib` | `fleet-pulse-roster.sh` | Bash: glue, a sourced helper over outside programs, paths or conf text, with no store logic | stays | views |
| `.local/lib` | `fleet-worker-panel.sh` | Rust, `src/sessions/gitfacts.rs`: the git facts fleet-sessions' Rust sources it for (`dirty_paths`, `unlanded_files`, `ahead_paths`) move there and the panel calls them | are-we-positivel-all-glittery-sutherland P8 | sessions |
| `.local/lib` | `fmt.sh` | Bash: glue, a sourced helper over outside programs, paths or conf text, with no store logic | stays | views |
| `.local/lib` | `forge-pr.sh` | Bash: glue, a sourced helper over outside programs, paths or conf text, with no store logic | stays | dispatch |
| `.local/lib` | `frontmatter.sh` | Rust: a Rust twin already holds the rule, so the lib goes with its last bash reader | outbox: delete each shared rule lib with a Rust twin | dispatch |
| `.local/lib` | `git-locks.sh` | Bash: glue, a sourced helper over outside programs, paths or conf text, with no store logic | stays | dispatch |
| `.local/lib` | `git-release.sh` | Bash: glue, a sourced helper over outside programs, paths or conf text, with no store logic | stays | dispatch |
| `.local/lib` | `gone-units.sh` | Bash: glue, a sourced helper over outside programs, paths or conf text, with no store logic | stays | dispatch |
| `.local/lib` | `harness-projects.sh` | Bash: glue, a sourced helper over outside programs, paths or conf text, with no store logic | stays | dispatch |
| `.local/lib` | `human-ask.sh` | Rust: a Rust twin already holds the rule, so the lib goes with its last bash reader | outbox: delete each shared rule lib with a Rust twin | dispatch |
| `.local/lib` | `inbox-epics.sh` | Rust: plans, routes and cuts over the board lines notes-cli owns | outbox: the inbox runners, wave-roll and release-cut in Rust | notes |
| `.local/lib` | `judge.sh` | Bash: glue, a sourced helper over outside programs, paths or conf text, with no store logic | stays | sessions |
| `.local/lib` | `lab-feed.sh` | Bash: glue, a sourced helper over outside programs, paths or conf text, with no store logic | stays | notes |
| `.local/lib` | `link-menu.sh` | Bash: not agent system (desktop, installer, product or personal tool) | stays | none |
| `.local/lib` | `machine-mode.sh` | Bash: glue, a sourced helper over outside programs, paths or conf text, with no store logic | stays | dispatch |
| `.local/lib` | `machine-role.sh` | Bash: glue, a sourced helper over outside programs, paths or conf text, with no store logic | stays | dispatch |
| `.local/lib` | `main-state.sh` | Bash: glue, a sourced helper over outside programs, paths or conf text, with no store logic | stays | telemetry |
| `.local/lib` | `md-render.sh` | Bash: glue, a sourced helper over outside programs, paths or conf text, with no store logic | stays | notes |
| `.local/lib` | `md-splice.sh` | Bash: glue, a sourced helper over outside programs, paths or conf text, with no store logic | stays | notes |
| `.local/lib` | `mem0.sh` | Bash: glue, a sourced helper over outside programs, paths or conf text, with no store logic | stays | notes |
| `.local/lib` | `origin-repo.sh` | Bash: glue, a sourced helper over outside programs, paths or conf text, with no store logic | stays | dispatch |
| `.local/lib` | `plan-phases.sh` | Rust: plan phase reads and the plan hooks' decisions over the plan store | outbox: the plan hooks and plan-phases.sh in Rust | dispatch |
| `.local/lib` | `post-client.sh` | Bash: not agent system (desktop, installer, product or personal tool) | stays | none |
| `.local/lib` | `pr-ci.sh` | Bash: glue, a sourced helper over outside programs, paths or conf text, with no store logic | stays | sessions |
| `.local/lib` | `priority.sh` | Bash: glue, a sourced helper over outside programs, paths or conf text, with no store logic | stays | notes |
| `.local/lib` | `profile-dir.sh` | Bash: not agent system (desktop, installer, product or personal tool) | stays | none |
| `.local/lib` | `prom-textfile.sh` | Bash: glue, a sourced helper over outside programs, paths or conf text, with no store logic | stays | telemetry |
| `.local/lib` | `prom.sh` | Bash: glue, a sourced helper over outside programs, paths or conf text, with no store logic | stays | telemetry |
| `.local/lib` | `prompt-render.sh` | Bash: glue, a sourced helper over outside programs, paths or conf text, with no store logic | stays | notes |
| `.local/lib` | `row-tags.sh` | Bash: glue, a sourced helper over outside programs, paths or conf text, with no store logic | stays | notes |
| `.local/lib` | `run-types.sh` | Rust: a Rust twin already holds the rule, so the lib goes with its last bash reader | outbox: delete each shared rule lib with a Rust twin | dispatch |
| `.local/lib` | `runners-hold.sh` | Bash: glue, a sourced helper over outside programs, paths or conf text, with no store logic | stays | dispatch |
| `.local/lib` | `say.sh` | Bash: glue, a sourced helper over outside programs, paths or conf text, with no store logic | stays | dispatch |
| `.local/lib` | `scratch.sh` | Bash: glue, a sourced helper over outside programs, paths or conf text, with no store logic | stays | dispatch |
| `.local/lib` | `sentinel-watch.sh` | Bash: glue, a sourced helper over outside programs, paths or conf text, with no store logic | stays | telemetry |
| `.local/lib` | `shepherd-stores.sh` | Bash: glue, a sourced helper over outside programs, paths or conf text, with no store logic | stays | sessions |
| `.local/lib` | `stage-hold.sh` | Bash: glue, a sourced helper over outside programs, paths or conf text, with no store logic | stays | dispatch |
| `.local/lib` | `stat.sh` | Bash: glue, a sourced helper over outside programs, paths or conf text, with no store logic | stays | dispatch |
| `.local/lib` | `stop-hook-context.sh` | Bash: glue, a sourced helper over outside programs, paths or conf text, with no store logic | stays | sessions |
| `.local/lib` | `store-apps.sh` | Bash: not agent system (desktop, installer, product or personal tool) | stays | none |
| `.local/lib` | `store-auth.sh` | Bash: not agent system (desktop, installer, product or personal tool) | stays | none |
| `.local/lib` | `store-remote.sh` | Bash: glue, a sourced helper over outside programs, paths or conf text, with no store logic | stays | dispatch |
| `.local/lib` | `stow-link.sh` | Bash: glue, a sourced helper over outside programs, paths or conf text, with no store logic | stays | dispatch |
| `.local/lib` | `test-pick.sh` | Bash: glue, a sourced helper over outside programs, paths or conf text, with no store logic | stays | dispatch |
| `.local/lib` | `tmux-pane.sh` | Bash: glue, a sourced helper over outside programs, paths or conf text, with no store logic | stays | sessions |
| `.local/lib` | `tmux-servers.sh` | Bash: glue, a sourced helper over outside programs, paths or conf text, with no store logic | stays | sessions |
| `.local/lib` | `triage-routes.sh` | Rust: a Rust twin already holds the rule, so the lib goes with its last bash reader | outbox: delete each shared rule lib with a Rust twin | dispatch |
| `.local/lib` | `uncomment.sh` | Bash: glue, a sourced helper over outside programs, paths or conf text, with no store logic | stays | dispatch |
| `.local/lib` | `unit-stop-reason.sh` | Bash: glue, a sourced helper over outside programs, paths or conf text, with no store logic | stays | sessions |
| `.local/lib` | `waybar-config.sh` | Bash: glue, a sourced helper over outside programs, paths or conf text, with no store logic | stays | views |
| `.local/src` | `profile-switch` | Bash: not agent system (desktop, installer, product or personal tool) | stays | none |
| `.local/src/agent-run` | `agentctl-run` | Bash: glue, runs outside programs or our tools as programs, with no store logic | stays | dispatch |
| `.local/src/agent-usage` | `agent-usage` | Rust, `src/usage/`: `session`, `rows`, `rollup`, `changelog`, `backfill`, `burn`, `tokens`, `langfuse`, `spend`, `export`, `fleet-cost` and `wakes` are native behind the front (`tokens`: [usage and checks](operations/agent-usage-tokens.md)); `burn` scans transcripts and merges peer shards in Rust, and `fleet-cost` prices that scan in process; `budget` and the entry remain for their plan phases | plan telemetry-rollups-in-rust | telemetry |
| `.local/src/agent-web` | `deploy-check` | Bash: glue, runs outside programs or our tools as programs, with no store logic | stays | views |
| `.local/src/agent-web` | `seat-check` | Bash: glue, runs outside programs or our tools as programs, with no store logic | stays | telemetry |
| `.local/src/agent-web` | `shot-time.sh` | Bash: glue, runs outside programs or our tools as programs, with no store logic | stays | views |
| `.local/src/agentctl` | `list.sh` | Bash: glue, runs outside programs or our tools as programs, with no store logic | stays | dispatch |
| `.local/src/agentctl` | `run.sh` | Bash: glue, runs outside programs or our tools as programs, with no store logic | stays | dispatch |
| `.local/src/agentctl` | `skips.sh` | Bash: glue, runs outside programs or our tools as programs, with no store logic | stays | dispatch |
| `.local/src/claude-recall` | `warm.sh` | Bash: glue, runs outside programs or our tools as programs, with no store logic | stays | notes |
| `.local/src/deck` | `deck` | Bash: not agent system (desktop, installer, product or personal tool) | stays | none |
| `.local/src/fleet-bench` | `fleet-bench` | Rust, `src/bench/`: the entry and the top-level scripts go once every verb is native | hamster P255 | telemetry |
| `.local/src/fleet-bench` | `kept.sh` | Rust, `src/bench/`: the sample verbs native | hamster P253 | telemetry |
| `.local/src/fleet-bench` | `progress.sh` | Rust, `src/bench/`: the sample verbs native | hamster P253 | telemetry |
| `.local/src/fleet-bench` | `upsert-rows.sh` | Rust, `src/bench/`: the entry and the top-level scripts go once every verb is native | hamster P255 | telemetry |
| `.local/src/fleet-dispatch` | `canary-return.sh` | Rust, `src/dispatch/`: the entry goes once every verb is native | hamster P239 | dispatch |
| `.local/src/fleet-dispatch` | `epics.sh` | Rust, `src/dispatch/`: the entry goes once every verb is native | hamster P239 | dispatch |
| `.local/src/fleet-dispatch` | `fleet-dispatch` | Rust, `src/dispatch/`: the entry goes once every verb is native | hamster P239 | dispatch |
| `.local/src/fleet-pulse` | `enroll.sh` | Bash: glue, runs outside programs or our tools as programs, with no store logic | stays | telemetry |
| `.local/src/fleet-pulse` | `push.sh` | Bash: glue, runs outside programs or our tools as programs, with no store logic | stays | telemetry |
| `.local/src/fleet-triage` | `fleet-triage` | Rust, `src/bench/`: fleet-triage's libs and entry | hamster P23 | telemetry |
| `.local/src/fzf` | `dbconnect.sh` | Bash: not agent system (desktop, installer, product or personal tool) | stays | none |
| `.local/src/fzf` | `dev.sh` | Bash: not agent system (desktop, installer, product or personal tool) | stays | none |
| `.local/src/fzf` | `history.sh` | Bash: not agent system (desktop, installer, product or personal tool) | stays | none |
| `.local/src/fzf` | `notes-projects.sh` | Bash: not agent system (desktop, installer, product or personal tool) | stays | none |
| `.local/src/git` | `notes-sync-bootstrap.sh` | Bash: not agent system (desktop, installer, product or personal tool) | stays | none |
| `.local/src/installation_scripts` | `base_functions.sh` | Bash: not agent system (desktop, installer, product or personal tool) | stays | none |
| `.local/src/installation_scripts` | `bootstrap.sh` | Bash: not agent system (desktop, installer, product or personal tool) | stays | none |
| `.local/src/installation_scripts` | `brew-audit.sh` | Bash: not agent system (desktop, installer, product or personal tool) | stays | none |
| `.local/src/installation_scripts` | `install.sh` | Bash: not agent system (desktop, installer, product or personal tool) | stays | none |
| `.local/src/installation_scripts` | `packages.conf` | Bash: not agent system (desktop, installer, product or personal tool) | stays | none |
| `.local/src/installation_scripts` | `setup-unity-omnisharp.sh` | Bash: not agent system (desktop, installer, product or personal tool) | stays | none |
| `.local/src/judge-eval` | `judge-eval` | Rust, `src/judge_eval/`: `prompts`, `calls` and the call reads (`store calls`, `calls-where`, `every-node`, `shas`) are native; the scoring verbs, then the entry, go next | telemetry-rollups-in-rust P4 to P6 | telemetry |
| `.local/src/markdown` | `md-export` | Bash: not agent system (desktop, installer, product or personal tool) | stays | none |
| `.local/src/meeting-status` | `build.sh` | Bash: not agent system (desktop, installer, product or personal tool) | stays | none |
| `.local/src/release-state` | `release-state` | Rust, `src/release_state/`: every read verb is native behind the front, and `refresh` and the entry go next | plan telemetry-rollups-in-rust P3 | telemetry |
| `.local/src/store-sync` | `backup-pace.sh` | Bash: glue, runs outside programs or our tools as programs, with no store logic | stays | dispatch |
| `.local/src/store-sync` | `feed-pulled.sh` | Rust: merge and renumber rules over queue item files | outbox: store-sync's merge and renumber logic in Rust | dispatch |
| `.local/src/store-sync` | `fresh.sh` | Bash: glue, runs outside programs or our tools as programs, with no store logic | stays | dispatch |
| `.local/src/store-sync` | `join.sh` | Bash: glue, runs outside programs or our tools as programs, with no store logic | stays | dispatch |
| `.local/src/store-sync` | `merge-ask.sh` | Bash: glue, runs outside programs or our tools as programs, with no store logic | stays | sessions |
| `.local/src/store-sync` | `merge-hold.sh` | Bash: glue, runs outside programs or our tools as programs, with no store logic | stays | sessions |
| `.local/src/store-sync` | `merge-item.sh` | Rust: merge and renumber rules over queue item files | outbox: store-sync's merge and renumber logic in Rust | dispatch |
| `.local/src/store-sync` | `renumber.sh` | Rust: merge and renumber rules over queue item files | outbox: store-sync's merge and renumber logic in Rust | dispatch |
| `.local/src/store-sync` | `turn.sh` | Bash: glue, runs outside programs or our tools as programs, with no store logic | stays | dispatch |
| `.local/src/store-sync` | `twins.sh` | Bash: glue, runs outside programs or our tools as programs, with no store logic | stays | dispatch |
| `.local/src/system` | `storage.sh` | Bash: not agent system (desktop, installer, product or personal tool) | stays | none |
| `.local/src/system` | `system-health-check.sh` | Bash: not agent system (desktop, installer, product or personal tool) | stays | none |
| `.local/src/theme` | `theme-switch` | Bash: not agent system (desktop, installer, product or personal tool) | stays | none |
| `.local/src/tmux` | `_skeleton.sh` | Bash: glue, runs outside programs or our tools as programs, with no store logic | stays | views |
| `.local/src/tmux` | `claude-status.sh` | Bash: glue, runs outside programs or our tools as programs, with no store logic | stays | views |
| `.local/src/tmux` | `close.sh` | Bash: glue, runs outside programs or our tools as programs, with no store logic | stays | sessions |
| `.local/src/tmux` | `editor.sh` | Bash: not agent system (desktop, installer, product or personal tool) | stays | none |
| `.local/src/tmux` | `fleet.sh` | Bash: glue, runs outside programs or our tools as programs, with no store logic | stays | views |
| `.local/src/tmux` | `notes-find.sh` | Bash: not agent system (desktop, installer, product or personal tool) | stays | none |
| `.local/src/tmux` | `panel-layout.sh` | Bash: glue, runs outside programs or our tools as programs, with no store logic | stays | views |
| `.local/src/tmux` | `panel-lib.sh` | Bash: glue, runs outside programs or our tools as programs, with no store logic | stays | views |
| `.local/src/tmux` | `panel-palette.sh` | Bash: glue, runs outside programs or our tools as programs, with no store logic | stays | views |
| `.local/src/tmux` | `pr-viewer.sh` | Bash: glue, runs outside programs or our tools as programs, with no store logic | stays | views |
| `.local/src/tmux` | `projects.sh` | Bash: glue, runs outside programs or our tools as programs, with no store logic | stays | notes |
| `.local/src/tmux` | `questions.sh` | Bash: glue, runs outside programs or our tools as programs, with no store logic | stays | views |
| `.local/src/tmux` | `recent.sh` | Bash: not agent system (desktop, installer, product or personal tool) | stays | none |
| `.local/src/tmux` | `refs.sh` | Bash: not agent system (desktop, installer, product or personal tool) | stays | none |
| `.local/src/tmux` | `scratch.sh` | Bash: glue, runs outside programs or our tools as programs, with no store logic | stays | sessions |
| `.local/src/tmux` | `servers.sh` | Bash: glue, runs outside programs or our tools as programs, with no store logic | stays | sessions |
| `.local/src/tmux` | `sessionizer.sh` | Bash: not agent system (desktop, installer, product or personal tool) | stays | none |
| `.local/src/tmux` | `status-autohide.sh` | Bash: not agent system (desktop, installer, product or personal tool) | stays | none |
| `.local/src/tmux` | `tags.sh` | Bash: not agent system (desktop, installer, product or personal tool) | stays | none |
| `.local/src/tmux` | `wind-down.sh` | Bash: glue, runs outside programs or our tools as programs, with no store logic | stays | sessions |
| `.local/src/tmux` | `window-name.sh` | Bash: not agent system (desktop, installer, product or personal tool) | stays | none |
| `.local/src/tmux` | `worktree.sh` | Bash: glue, runs outside programs or our tools as programs, with no store logic | stays | dispatch |
| `.local/src/tmux` | `worlds.sh` | Bash: glue, runs outside programs or our tools as programs, with no store logic | stays | sessions |
| `agent-run` | `agent.sh` | Bash: the launcher builds one environment and execs the harness; role, route and budget turn conf files into that environment and read no store, and harness is glue | stays | dispatch |
| `agent-run` | `budget.sh` | Bash: the launcher builds one environment and execs the harness; role, route and budget turn conf files into that environment and read no store, and harness is glue | stays | dispatch |
| `agent-run` | `calls.sh` | Bash: the launcher builds one environment and execs the harness; role, route and budget turn conf files into that environment and read no store, and harness is glue | stays | dispatch |
| `agent-run` | `harness.sh` | Bash: the launcher builds one environment and execs the harness; role, route and budget turn conf files into that environment and read no store, and harness is glue | stays | dispatch |
| `agent-run` | `role.sh` | Bash: the launcher builds one environment and execs the harness; role, route and budget turn conf files into that environment and read no store, and harness is glue | stays | dispatch |
| `agent-run` | `route.sh` | Bash: the launcher builds one environment and execs the harness; role, route and budget turn conf files into that environment and read no store, and harness is glue | stays | dispatch |
| `agent-run` | `scrub.sh` | Bash: the launcher builds one environment and execs the harness; role, route and budget turn conf files into that environment and read no store, and harness is glue | stays | dispatch |
| `dotfiles-autopull` | `build-named.sh` | Bash: glue, the installer's `--build` over autopull's own build rounds and locks, with no store | stays | dispatch |
| `fleet-bench` | `core.sh` | Rust, `src/bench/`: the compute is there, and the gathering that stayed bash goes with the entry | ar-8112 (P38) | telemetry |
| `fleet-bench` | `kpi.sh` | Rust, `src/bench/`: the compute is there, and the gathering that stayed bash goes with the entry | ar-8112 (P38) | telemetry |
| `fleet-bench` | `sample.sh` | Rust, `src/bench/`: the compute is there, and the gathering that stayed bash goes with the entry | ar-8112 (P38) | telemetry |
| `fleet-bench` | `scorecard.sh` | Rust, `src/bench/`: the compute is there, and the gathering that stayed bash goes with the entry | ar-8112 (P38) | telemetry |
| `fleet-dispatch` | `adopt.sh` | Rust, `src/dispatch/` | ar-8103 (P29) | dispatch |
| `fleet-dispatch` | `asks.sh` | Rust, `src/dispatch/` | ar-8103 (P29) | dispatch |
| `fleet-dispatch` | `core.sh` | Rust, `fleet` crate, new `src/dispatch/` | ar-8098 (P24) | dispatch |
| `fleet-dispatch` | `fill.sh` | Rust, `src/dispatch/`; the fill (`fill.rs`) and the starved probe (`starved.rs`) already are | ar-8100 (P26) | dispatch |
| `fleet-dispatch` | `headroom.sh` | Rust, `src/dispatch/`; the fill (`fill.rs`) and the starved probe (`starved.rs`) already are | ar-8100 (P26) | dispatch |
| `fleet-dispatch` | `hosts.sh` | Rust, `fleet` crate, new `src/dispatch/` | ar-8098 (P24) | dispatch |
| `fleet-dispatch` | `pace.sh` | Rust, `src/dispatch/`; the fill (`fill.rs`) and the starved probe (`starved.rs`) already are | ar-8100 (P26) | dispatch |
| `fleet-dispatch` | `pass.sh` | Rust, `src/dispatch/` | ar-8103 (P29) | dispatch |
| `fleet-dispatch` | `queue.sh` | Rust, `src/dispatch/` | ar-8099 (P25) | dispatch |
| `fleet-dispatch` | `reconcile.sh` | Rust, `src/dispatch/` | ar-8104 (P30) | dispatch |
| `fleet-dispatch` | `restore.sh` | Rust, `src/dispatch/` | ar-8104 (P30) | dispatch |
| `fleet-dispatch` | `row-facts.sh` | Rust, `src/dispatch/` | ar-8099 (P25) | dispatch |
| `fleet-dispatch` | `settle.sh` | Rust, `src/dispatch/` | ar-8105 (P31) | dispatch |
| `fleet-dispatch` | `start.sh` | Rust, `src/dispatch/`; the launch line (harness, account, sandbox) already is (`routing.rs`, `gateway.rs`, `claude_start.rs`), and the tmux and ssh calls stay outside programs the Rust runs by name | ar-8102 (P28) | dispatch |
| `fleet-dispatch` | `trainee.sh` | Rust, `src/dispatch/`; its ladder verbs went in hamster P220, the ladder gates it shares with a direct run moved here to go with it | ar-8101 (P27), hamster P225 | dispatch |
| `fleet-dispatch` | `verdicts.sh` | Rust, `src/dispatch/` | ar-8103 (P29) | dispatch |
| `fleet-triage` | `canary-queue.sh` | Rust, `src/bench/` beside the routes and reds it acts on | outbox P23 remainder | telemetry |
| `fleet-triage` | `core.sh` | Rust, `src/bench/` beside the routes and reds it acts on | outbox P23 remainder | telemetry |
| `fleet-triage` | `improve.sh` | Rust, `src/bench/` beside the routes and reds it acts on | outbox P23 remainder | telemetry |
| `fleet-triage` | `spent-asks.sh` | Rust, `src/bench/` beside the routes and reds it acts on | outbox P23 remainder | telemetry |
| `fleet-triage` | `triage.sh` | Rust, `src/bench/` beside the routes and reds it acts on | outbox P23 remainder | telemetry |
| `inbox-triage` | `ask.sh` | Rust, notes-cli: the router parses and files board lines, which notes-cli owns, and repeats that parse in jq | outbox: inbox-triage asks and backlog passes in Rust | notes |
| `inbox-triage` | `backlog.sh` | Rust, notes-cli: the router parses and files board lines, which notes-cli owns, and repeats that parse in jq | outbox: inbox-triage asks and backlog passes in Rust | notes |
| `inbox-triage` | `intake.sh` | Rust, notes-cli: the router parses and files board lines, which notes-cli owns, and repeats that parse in jq | outbox: inbox-triage asks and backlog passes in Rust | notes |
| `inbox-triage` | `priority.sh` | Rust, notes-cli: the router parses and files board lines, which notes-cli owns, and repeats that parse in jq | outbox: inbox-triage asks and backlog passes in Rust | notes |
| `inbox-triage` | `route.sh` | Rust, notes-cli | outbox: inbox-triage routing in Rust | notes |
| `inbox-triage` | `rowref.sh` | Rust, notes-cli | outbox: inbox-triage routing in Rust | notes |
| `inbox-triage` | `seen.sh` | Rust, notes-cli | outbox: inbox-triage routing in Rust | notes |
| `inbox-triage` | `self-reload.sh` | Rust, notes-cli | outbox: inbox-triage routing in Rust | notes |
| `inbox-triage` | `sizelink.sh` | Rust, notes-cli | outbox: inbox-triage routing in Rust | notes |
| `inbox-triage` | `vague.sh` | Rust, notes-cli | outbox: inbox-triage routing in Rust | notes |
| `project-map` | `scaffold.sh` | Bash: git and template copies for the bash `project-map add --scaffold` | stays | notes |
| `skill-drift` | `refs.sh` | Bash: text checks over skill docs | stays | notes |
| `skill-drift` | `run.sh` | Bash: text checks over skill docs | stays | notes |
| `skill-drift` | `static.sh` | Bash: text checks over skill docs | stays | notes |
| `skill-drift` | `usage.sh` | Bash: text checks over skill docs | stays | notes |
| `tmux` | `worktree-archive.sh` | Bash: git and tmux glue for `wt` (10 to 22 outside-program lines per 100, no store) | stays | dispatch |
| `tmux` | `worktree-done.sh` | Bash: git and tmux glue for `wt` (10 to 22 outside-program lines per 100, no store) | stays | dispatch |
| `tmux` | `worktree-new.sh` | Bash: git and tmux glue for `wt` (10 to 22 outside-program lines per 100, no store) | stays | dispatch |
| `tmux` | `worktree-orphans.sh` | Bash: git and tmux glue for `wt` (10 to 22 outside-program lines per 100, no store) | stays | dispatch |
| `tmux` | `worktree-reap.sh` | Bash: git and tmux glue for `wt` (10 to 22 outside-program lines per 100, no store) | stays | dispatch |
| `tmux` | `worktree-repo.sh` | Bash: git and tmux glue for `wt` (10 to 22 outside-program lines per 100, no store) | stays | dispatch |
| `tmux` | `worktree-rows.sh` | Bash: git and tmux glue for `wt` (10 to 22 outside-program lines per 100, no store) | stays | dispatch |
| `tmux` | `worktree-state.sh` | Bash: git and tmux glue for `wt` (10 to 22 outside-program lines per 100, no store) | stays | dispatch |

### Call edges

The layers are stores < actors < read-only observers: `agent-queue` and its shared `fleet-store` module are the store layer; `fleet-dispatch`, `agent-land`, `agent-ask`, `claude-acct`, `fleet-shepherd` and `fleet-triage` are actors; `fleet-bench` and `fleet-sessions` are observers. `.config/shape-grow/coupling.conf` holds the layers and the `allow` lines, and an allow line must point down a layer. Today every tool may call `agent-queue`, and nothing else is allowed. `shape-grow` fails a change that adds a call site on any other pair (a call up a layer, across one, or an observer calling an actor); the fix is to call down, or to leave a wake (`dispatch-wake.sh`) for the tool above. A tool of the crate calls another of the crate in its own process: `queue::TOOL.call(&["list", "--json"]).run()` (`src/kept.rs`) gives the exit code, stdout and stderr the spawned program gave, and a test's stub answers it when `FLEET_TOOL_STUBS` names the stub's folder. `fleet-shepherd` calls `agent-queue`, `claude-acct` and `agent-ask` so. `shape-grow --coupling` prints the sites each pair has today. The same layers hold over the Rust: each tool's `module` line in the conf names its dir under `.local/src/fleet/src/`, and `tests/lint.sh` rule 18 (`tests/lint-layers.py`) fails a `crate::<module>` path that names a tool in a higher layer, so the crate splits of epic ar-10964 build without a cycle. The queue imports no actor. The shared `store/` module owns ask and item header writes, caller identity, store sync, account rows and field text; the same layer check covers it. Ask and account actors import these helpers from the store. Both header formats, locks and marker behavior stay unchanged.

A Rust tool runs another crate tool's verb in its own process: `crate::queue::TOOL.call(&["show", slug, "--json"]).run()` (`src/kept.rs`) gives the exit, stdout and stderr the program would have, and `FLEET_TOOL_STUBS=<dir>` puts a test's stub in its place. `fleet-dispatch` makes every queue call this way, and lands by `land/landing.rs`, which runs this checkout's `agent-land` as a child, so a landing's exit and signals stay its own. `fleet-bench` reads on many threads, where that call is not safe, so its reads of the queue, dispatch, `claude-acct` and `agent-ask` are functions in `src/bench/own_reads.rs`; a `BENCH_*_CMD` setting's default names one, and an override is still a program it runs.

The crate runs no program for what std and its own modules do: a wait is `std::thread::sleep`, a time is read by `crate::clock::epoch_of` (every `date -d` form a caller passes), the machine's name is `crate::hosts::host_name`, and a fixed jq filter is code over `crate::json`. jq stays only where the filter is data written in jq's language, in the three files `JQ_DATA` of `tests/lint-layers.py` names. `tests/lint.sh` rule 18 fails a new run of `sleep`, `date`, `uname`, `hostname` or `jq`.

### Placement and globals

- A new `.local/lib/*.sh` needs two or more tools sourcing it; a helper one tool uses goes in that tool's folder.
- New code for a tool that has a `.local/src/<tool>/` folder goes there; a new `.local/bin/<tool>-*` or `.local/lib/<tool>-*` file for it fails.
- A change may not add an UPPER_CASE write that is not `local` to a tool, outside its conf-load functions (`conf-load` lines in the conf). `shape-grow --coupling` prints the count per tool.
- Fleet bash only shrinks: a change that adds lines of shell code to one of the nine tools fails with `<tool> fleet_bash_lines grew`; comments and blank lines are free. New logic goes in the fleet crate, or the change deletes as many lines of the tool. `shape-grow --coupling` prints the count per tool (`bash <tool> <n>`).

The confs are read at the base commit, so a PR cannot loosen its own check. Only a copy and grown fleet bash have an escape (`Dup: <row> <name>`, `Bash: <row> <tool>` in the PR body, the row open and naming each one: for `Bash:`, the row that carries the tool to Rust, and no tool whose `.local/bin` entry at the base is already a Rust front, so agent-land's or fleet-dispatch's new logic goes in the fleet crate); a grown function, file or call site has none, so the fix is the split. The facts the tools share (caller identity, harness readiness, admission, priority) are rows in `.local/src/docs/fleet-states.md` Owners.

### Tool libs block

Each tool entry sources its libs in one block, `# >>> tool libs` to `# <<< tool libs`, kept by hand: a new lib gets its `. "$SPLIT_DIR/lib/<concern>.sh"` line there. `shape-grow` reads the block as one text by design, so its lines are no copy across entries. Every tool is split, so the splitter and its function map are gone (P5 of `what-coudl-we-cut-tidy-fairy`).

The entry finds the tool's siblings (`.local/bin`) and `.local/lib` through `SPLIT_BIN`, which the tool libs block sets to `<tool folder>/../../bin`; each tool's own line is `X=$SPLIT_BIN`, with no fallback (`tests/integ/tree_scans.bats` fails one). The tool's tests move with it to `tests/<tier>/<tool>/` beside a `common.bash` and a `setup_suite.bash` (`tests/unit/suite_home.bats` fails a folder without one); the shards run every `.bats` file under `tests/<tier>/`. `fleet-triage` is not the monolith's split but its second half: the fleet-bench split put its libs in `.local/src/fleet-triage/lib/`, and its entry `.local/src/fleet-triage/fleet-triage` sources the `fleet-bench` entry (its config and measurement helpers) and then its own libs. That is a call up a layer (an actor reading an observer), which stays in the coupling debt until the shared helpers move down.

## Tests

The same tiers as the cockpit (`tests/Makefile`, `.github/workflows/tests.yml`), plus `make -C tests test-rust` for the crates. The runtime's own contract tests are `tests/unit/runner_contract.bats` (no direct `claude -p`), `tests/integ/agent_run_*.bats`, `tests/integ/agentctl_*.bats`, `tests/integ/agent_queue/`, `tests/unit/agent_land/`, `tests/unit/fleet_dispatch/`, `tests/unit/fleet_sessions/` and the doc tests that tie a runbook to the code (`tests/unit/pipelines_doc.bats`, `tests/unit/agent_queue/queue_doc.bats`, `tests/unit/standards_doc.bats`).

## Standards

- Invariants, each with its why and the test that holds it: `.local/src/docs/standards.md` (a headless run goes through `agentctl-run`, one `last-outcome` word per pass, one state document per plane, runners only shrink, no model scores a transcript).
- Stage and system criteria: `.local/src/docs/stages.md`, `.local/src/docs/systems.md`.

Dispatch constants live in `.local/src/fleet/src/dispatch_constants.rs`. The `fleet-dispatch store constants` operation exposes those compiled values to the remaining shell readers; mutable tuning continues through the settings layer.

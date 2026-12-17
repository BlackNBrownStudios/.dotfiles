# Architecture

Two projects share this repo: notes-cockpit (below) and [agent-runtime](#agent-runtime). Features and status of both: [overview.md](overview.md).

## Layout

This is a stow repo: its tree mirrors `$HOME`, so the table documents the home tree it deploys. `.local/bin` holds what is on PATH: a one-file command, or a link to a tool's entry point in its subsystem folder `.local/src/<tool>/`, as `.local/src/agent-run/` is (the stow-repo form of layout rule 2); `shape-grow` holds each code file there to `.config/shape-grow/size.conf`, and every fleet tool (`agent-queue`, `agent-land`, `agent-ask`, `claude-acct`, `fleet-dispatch`, `fleet-shepherd`, `fleet-bench`, `fleet-triage`, `fleet-sessions`) is a folder there since epic ar-6688. Tests are not colocated: they live in `tests/`. The rules are `~/.local/src/docs/layout.md`.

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

The fleet tools are `agent-queue`, `agent-land`, `agent-ask`, `claude-acct`, `fleet-dispatch`, `fleet-shepherd`, `fleet-bench`, `fleet-triage` and `fleet-sessions`. A tool's code is its entry `.local/src/<tool>/<tool>` (linked from `.local/bin/<tool>`) plus one `lib/<concern>.sh` per concern; `agent-queue`, `claude-acct`, `agent-ask`, `fleet-bench` and `fleet-sessions` are being ported to Rust in one crate for all of them, `.local/src/fleet/` with one `[[bin]]` per tool, so `.local/bin/<tool>` links to its build, a front that answers `--version` itself (the crate's and that tool's bash source hashes, exit 3 when the checkout's bash differs) and execs the bash entry for every other verb (plan `plesa-wlak-me-through-expressive-hamster`). Its launch verbs are Rust whole (`src/acct/`: pick, run, scope, link, plans-store, token, token push, token-prefix, setup-token, check tokens; `src/acct/park/`: park, move, unpark, cancel-ci, trust): the binary serves them itself with no skew check, pick ranks the rows the entry's `accounts-json` prints, and the bash calls them as `"$ACCT_BIN/claude-acct" <verb>`. The queue's store core is Rust already (`src/queue/`: the lock and its miss line, finding an item, done lookups, states, moves, the `lock-miss` report, and which live item already owns a row, cause, PR, area or plan phase, and the accounts file for agent-queue's and fleet-dispatch's bash as `accounts` and `account-name`): the bash calls it as `agent-queue store <op>` through one-line wrappers in `lib/core.sh`, and a stale build that predates an op exits 78 naming the rebuild. claude-acct's core is Rust the same way (`src/acct/`: which account and gateway a pid runs under, the live claudes, an account's email, a dir as `accounts` spells it, and the accounts file itself, which agent-core's `account.rs` is the one reader of): the bash calls `claude-acct store <op>` through `acct_store` in its entry, which also tests source (`tests/unit/claude_acct/common.bash` `src`), since `.local/bin/claude-acct` is the front, not a script a shell can source. Its report computations are Rust behind the same `store` ops (`src/acct/report.rs`: `status`, `allowance`, `fleet-line`, `textfile`, `room`, `room-source`, `check-usage`, `check-pace`, `check-underuse`, `cost`, `model-ids`, `gateway-snapshot`), as are the gateway and route probes (`src/acct/route.rs`); `lib/report.sh` keeps only the reading (usage rows, the sources file, Prometheus, the gateway's `/key/info`) and the writing (the textfile), and P82 moves the usage readers. agent-ask's reads (`list`, `count`, `show`, `decision`, `answer-names`, `resumable`), the asks-store ops the bash makes (`store drop`, `parked`, `named-options`, `picks`), the answer state it writes (`store mark-resumed`, `delivery-seen`, `queue-changed`, in `src/ask/state.rs`, through the locked field writer `src/ask/set.rs` that keeps `fm_set`'s rules), the answer verbs (`answer`, `said`, `return`, `cancel`, `released`, `settle-session`; the human's reply is read by `src/ask/reply.rs`) and the delivery verbs (`deliver`, `wait-delivered` in `src/ask/deliver.rs`; `target`, `reopen`, `reopen-on-answer` in `src/ask/reopen.rs`) and `post`, `check`, `card` and `trace` (`src/ask/post.rs`, `check.rs`, `view.rs`, `trace.rs`), which the entry routes to store ops of the same name, are Rust the same way (`src/ask/`, on the `Ask` type in agent-core `asks.rs`, the one reader of an ask file), and the bash entry serves only the other verbs. fleet-bench's front holds its pure readers (`src/bench/`), which the bash calls through `bench_store` in its `lib/core.sh`: `store outcomes-newest`, the newest outcome line of each session (`outcomes_newest`, `outcomes_by_session`), and the `board` report's `store board-json`, `board-table`, `board-vs` and `board-tree` over the files `board_reads` gathers (`lib/board.sh`), `lib/sample.sh`'s readers and textfile lines (`store new-estimates`, `new-scores`, `window-stats`, `run-carry` (the sampler's carry of a stall or wait across windows), `live` (`latest_live`, `live_now`), `bench-prom`, `projects-prom`, `after-merge-prom` and `vitals`, in `src/bench/sample.rs` and `src/bench/prom.rs`, the sampler keeping its steps, state files and pushes), and the findings ops `store finding-limits`, `finding-facts`, `finding-rows`, `finding-stamp`, `finding-blind`, `findings-open`, `loop-episodes` and `health-rows` (`src/bench/findings.rs`) over what `lib/findings.sh` gathers from Prometheus, the merges, the progress tail and Sentinel's watch states, and the `review`, `sections` and `prs` counts, `store review-*` (`src/bench/review.rs`) over the gh, Forgejo and ledger reads `lib/review.sh` gathers, and the red routes (`src/bench/routes.rs`: `store triage-route`, `triage-lookup`, `triage-coverage`, `triage-owned-closed` and the watch readers `watch-row`, `watch-fault`, `watch-title`, `watch-key`, and `triage-settings`, the triage settings' defaults in `routes::SETTINGS`, which fleet-bench evals at start and hub-core's `reds::routes` reads in process), which `lib/routes.sh` wraps under the old function names for reds, chain and fleet-triage, the watch half of the reds (`src/bench/triage.rs`: `store triage-watch-rows`, `triage-watch-keys`, `triage-watch-tripped`, `triage-log-lines`, `triage-routed`, wrapped in `lib/reds.sh`), the rules every watch reader shares (`src/bench/watch.rs`: `store watch-level`, `watch-stale`, `watch-uncovered`, `watch-quarantined`, `watch-paused`), which `.local/lib/sentinel-watch.sh` calls by the binary beside it so agent-mqtt-publish and the tmux fleet view read the same rule (a user-written ERE, such as a route, `TRIAGE_ERR_RE` or a manifest's `fault:`, matches through `src/ere.rs`, libc's POSIX ERE as bash `=~` and GNU sed use it, so the crate takes no regex dependency), and the windowed KPIs' `store kpi-json`, `kpi-table`, `kpi-trend` and `kpi-effect` over the outcome, CI, canary and token rows `lib/kpi.sh` gathers (`src/bench/kpi.rs`, read by kpi, its `--trend`, effect, chain and the scorecard), `store skills-json` and `store landed-json` with their `-table` forms over the done items, outcome, reds, CI, effect and chain event rows `skills_json` and `landed_json` gather (`src/bench/skills.rs`, `src/bench/landed.rs`, and `src/bench/items.rs`, the item helpers they share), `store kpi-live` over the ask, startup, sandbox, pool and churn rows and the comms, judge, owners and parity objects `kpi_live` gathers (`src/bench/live.rs`, `src/bench/churn.rs`), and `store startup` and `store churn`, the two verbs whole (`src/bench/startup.rs`), `store inflow`, the census of a project's open rows and arrivals by source (`src/bench/inflow.rs`; churn and inflow read the chain event log through the one reader in `src/bench/events.rs`), and `store queue-stats`, `queue-line`, `queue-section`, `requests-first` and `requests`, the shaping of `queue`, the scorecard's queue section and `requests` over what `lib/kpi.sh` gathers (`src/bench/queue.rs`, `src/bench/requests.rs`), and the scorecard's sections as store ops (`src/bench/scorecard.rs`: headline, sessions, depth, session time, windows, epics, forecast, wakes, bottleneck and time) over the rows `lib/scorecard.sh` gathers, which keeps the composing, and the models report's `store models-json` over the item, outcome, CI, moved-repo, lane-log, void and session rows `models_json` gathers, with `models-table`, `trainee-pool`, `trainee-pairs` and `parity-kpi` over its JSON (`src/bench/models.rs`); its tests source the entry as `$SUBJECT_SRC` (`tests/unit/fleet_bench/common.bash`), and a CI job with no build runs the entry by path (`ledger.yml`, `gate-guard.yml`). `wt new` copies the main checkout's build into a new worktree when the tree has none that runs (`crate_borrow` in `.local/lib/crate-links.sh`, which warns when the copy does not run either), and a worktree that edits the crate builds its own with `cargo build --release --manifest-path .local/src/fleet/Cargo.toml`; autopull, the installer and CI's `queue-bin` job build it everywhere else; the second line of each lib says what it holds (`tests/unit/fleet_split.bats` fails a mapped lib without it). The lib a function lives in is the tree's own answer (`rg -n '^<name>()' .local/src/<tool>/lib`); `docs/fleet-code.tsv` is the input the first split ran on, measured at 24381e1e9 and not kept current: a function added or moved since has no row, or a stale one. The concern map these were split by, with its counts at the base, is plan ar-6688 (`pasted-content-id-e0d8-92-plan-cheerful-stardust`, "Concern map at 24381e1e9"). fleet-sessions' leaves are Rust the same way (`src/sessions/`: the playwright browser plan and reap, the git helpers `repo_slug`, `canonical_remote`, `forge_of`, `default_base` and `fetch_once` with their shared pass cache fill, the PR-train reads `train_of`, `queued_in`, `queue_depth`, `queue_place` and `re_quote`, and the shepherd ledger and session labels in `ledger.rs`: `mark`, `escalate`, `nudged`, `escalated`, `release_left`, `label`, `labels_of`, `resolve_sid` and `prune_labels`, which `lib/state.sh` wraps through `ledger_store`, and the views over the state document in `views.rs`: `explain`, `close-view`, `list-view`, `holder-row` (close --self's read of the holder's row) and `worker-view`, which `lib/state.sh` wraps under its old function names, tick, `write_state` and the close verdict staying bash): the bash calls `fleet-sessions store <op>` through `sess_store` in its entry, which tests source by the entry path (`.local/src/fleet-sessions/fleet-sessions`), since `.local/bin/fleet-sessions` is the front. `~/.local/state/fleet/state.json` is read by `FleetState` in agent-core `fleet_state.rs`, which `hub-core` and the vocab read through, and by the fleet crate's `views.rs` through `crate::json`, since a FleetState row is a `serde_json::Value`, which prints numbers and orders keys unlike the jq output the views keep (`src/json.rs`); the pass-bound bash (`collect.sh`, the rest of `prs.sh`) moves with the later phases. `fleet-forge` is the crate's one bin with no bash tool behind it: the CLI over agent-core's `forge` module (the Forgejo client: hosts, the remote a checkout lands on, auth, calls with the proxy retry, paging, PR, statuses and checks), which `origin-repo.sh` and `forge-pr.sh` call through `fleet_forge` one-liners. 

### Call edges

The layers are stores < actors < read-only observers: `agent-queue` is the store; `fleet-dispatch`, `agent-land`, `agent-ask`, `claude-acct`, `fleet-shepherd` and `fleet-triage` are actors; `fleet-bench` and `fleet-sessions` are observers. `.config/shape-grow/coupling.conf` holds the layers and the `allow` lines, and an allow line must point down a layer. Today every tool may call `agent-queue`, and nothing else is allowed. `shape-grow` fails a change that adds a call site on any other pair (a call up a layer, across one, or an observer calling an actor); the fix is to call down, or to leave a wake (`dispatch-wake.sh`) for the tool above. `shape-grow --coupling` prints the sites each pair has today.

### Placement and globals

- A new `.local/lib/*.sh` needs two or more tools sourcing it; a helper one tool uses goes in that tool's folder.
- New code for a tool that has a `.local/src/<tool>/` folder goes there; a new `.local/bin/<tool>-*` or `.local/lib/<tool>-*` file for it fails.
- A change may not add an UPPER_CASE write that is not `local` to a tool, outside its conf-load functions (`conf-load` lines in the conf). `shape-grow --coupling` prints the count per tool.

The confs are read at the base commit, so a PR cannot loosen its own check. Only a copy has an escape (`Dup: <row> <name>` in the PR body); a grown function, file or call site has none, so the fix is the split. The facts the tools share (caller identity, harness readiness, admission, priority) are rows in `.local/src/docs/fleet-states.md` Owners.

### Splitting a tool

`fleet-split <tool>` (`.local/bin/fleet-split`) does the split from the function map (`docs/fleet-code.tsv`): it writes `.local/src/<tool>/<tool>` (every top-level line of the monolith in order, plus one generated block that sources the libs), `.local/src/<tool>/lib/<concern>.sh` (function definitions and the comment block above each, in source order), and replaces `.local/bin/<tool>` with a link to the entry. A lib that exists keeps its header line's description. A function the map does not name exits 2 before anything is written. It then proves the split moved nothing: `declare -f` after sourcing the monolith and after sourcing the libs is byte-identical (both run with every top-level command skipped, so a lib that holds a command fails), the monolith's lines outside its functions equal the entry's lines outside the block, and `bash -n` parses every file. `fleet-split --prove <tool> --source <monolith>` reruns the proof on a split that exists (`tests/unit/fleet_split.bats`).

An open PR that edited the monolith is not rebased by hand: its copy is split again.

agent-queue's block no longer sources its verb libs: `lazy_lib` (`lib/core.sh`) defines a stub for each of their functions that sources the file on its first call, so a start loads only what its verb calls (about 30 ms a start; ar-9957). Its entry loads most shared libs the same way. What a lazy lib must keep (no variable set at load that an earlier file reads, every function stubbed or not called at start): `tests/unit/agent_queue/lazy_libs.bats`.

```
git show <pr head>:.local/bin/<tool> >"$TMPDIR/<tool>.old"
fleet-split <tool> --source "$TMPDIR/<tool>.old" --unmapped lib/<concern>.sh
```

`--unmapped` names the lib that takes the functions the PR added; the map file is not updated by it.

The entry finds the tool's siblings (`.local/bin`) and `.local/lib` through `SPLIT_BIN`, which the generated block sets to `<tool folder>/../../bin`; the monolith's own line is `X=${SPLIT_BIN:-<its own dir>}`, so both layouts resolve the same directory. The tool's tests move with it to `tests/<tier>/<tool>/` beside a `common.bash` and a `setup_suite.bash` (`tests/unit/suite_home.bats` fails a folder without one); `tests/pick.sh` and `tests/shard.sh` read `<tier>/*.bats` and `<tier>/*/*.bats`, and the shard weights stay keyed `<tier>/<basename>`, so a basename is unique within a tier. `fleet-triage` is not the monolith's split but its second half: `fleet-split fleet-bench` writes the libs the map sends to `.local/src/fleet-triage/lib/` without sourcing them, and `.local/src/fleet-triage/fleet-triage` is written by hand, sourcing the `fleet-bench` entry (its config and measurement helpers) and then its own libs. That is a call up a layer (an actor reading an observer), which stays in the coupling debt until the shared helpers move down.

## Tests

The same tiers as the cockpit (`tests/Makefile`, `.github/workflows/tests.yml`), plus `make -C tests test-rust` for the crates. The runtime's own contract tests are `tests/unit/runner_contract.bats` (no direct `claude -p`), `tests/integ/agent_run_*.bats`, `tests/integ/agentctl_*.bats`, `tests/integ/agent_queue/`, `tests/unit/agent_land/`, `tests/unit/fleet_dispatch/`, `tests/unit/fleet_sessions/` and the doc tests that tie a runbook to the code (`tests/unit/pipelines_doc.bats`, `tests/unit/agent_queue/queue_doc.bats`, `tests/unit/standards_doc.bats`).

## Standards

- Invariants, each with its why and the test that holds it: `.local/src/docs/standards.md` (a headless run goes through `agentctl-run`, one `last-outcome` word per pass, one state document per plane, runners only shrink, no model scores a transcript).
- Stage and system criteria: `.local/src/docs/stages.md`, `.local/src/docs/systems.md`.

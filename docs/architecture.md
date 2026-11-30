# Architecture

Two projects share this repo: notes-cockpit (below) and [agent-runtime](#agent-runtime). Features and status of both: [overview.md](overview.md).

## Layout

This is a stow repo: its tree mirrors `$HOME`, so the table documents the home tree it deploys. `.local/bin` holds what is on PATH: a one-file command, or a link to a tool's entry point in its subsystem folder `.local/src/<tool>/`, as `.local/src/agent-run/` is (the stow-repo form of layout rule 2); `shape-grow` holds each code file there to `.config/shape-grow/size.conf`, and the fleet tools still flat in `.local/bin` move into folders under epic ar-6688. Tests are not colocated: they live in `tests/`. The rules are `~/.local/src/docs/layout.md`.

| Path | Holds |
| --- | --- |
| `.local/` | `bin/` commands on PATH, `lib/` shared shell and Python, `src/` tool sources and the cross-repo docs, `share/` |
| `.config/` | Per-tool config deployed to `~/.config` |
| `.claude/` | Claude Code skills, agents, hooks and path-scoped rules (`.claude/rules` is not stowed) |
| `.codeium/` | Windsurf config |
| `.cursor/` | Cursor MCP config |
| `.aws/` | AWS CLI config (no credentials) |
| `.termux/` | Termux config for the phone |
| `.fonts/` | Fonts installed into `~/.fonts` |
| `.bin/` | One command kept off `.local/bin` (`sysz`) |
| `.githooks/` | The pre-commit leak scan and its token list |
| `.github/` | CI workflows |
| `containers/` | Container image definitions (the fleet agent) |
| `etc/` | System files copied to `/etc` by provisioning |
| `Media/` | Wallpapers and images |
| `docs/` | These docs |
| `tests/` | The bats suites, their fixtures and helpers, one tier per folder |
| `.bashrc`, `.zshrc`, `.zprofile`, `.commonrc`, `.tmux.conf`, `.gitconfig`, `.shellcheckrc`, `.ai-rc` | Shell and tool rc files deployed to `$HOME` |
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
- Rust parts are separate crates under `.local/src/`: `agent-core` (the session layer, a library with no UI), `agent-panel` (the chooser), `hub-core` (view readers), `hub-tui` (the `hub` binary), `agent-web`, `web-kit`, `project-map`, `muxpoon` (a submodule). Every view reads sessions through `agent-core`. The binaries are built into `~/.local/bin` by the installer.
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

1. A runner's conf names `COMMAND`, `ROLE`, `ROUTE` and `DATA_CLASS`. `agentctl@.service` loads the conf as environment and runs the command.
2. The command calls `agentctl-run` (`.local/src/agent-run/agentctl-run`). With `--agent <name>` it reads the agent's conf first (`lib/agent.sh`), whose role, model, route, data class and harness replace what a parent left in the environment.
3. It scrubs transport variables before the role loads (`lib/scrub.sh`), so an ambient model id cannot satisfy the model-family check.
4. `lib/role.sh` loads the role (`ROLE_WRITE`, `ROLE_TASK`, `ROLE_BASH`, `ROLE_MCP`, `ROLE_APPROVE`). A missing key, an unknown role or a harness that cannot enforce the denials is a refusal, never a default.
5. `lib/route.sh` resolves the route (`routes/` here for the public one, the overlay for the rest) and `lib/budget.sh` checks the caps against `calls.jsonl`.
6. A harness adapter (`harnesses/claude.sh`, `codex.sh`, `agy.sh`, `opencode.sh`, `raw.sh`; `binks.sh` is a stub that refuses) execs the model; codex and agy read the prompt and its headless rule through `lib/harness.sh`. `lib/calls.sh` appends one line to `calls.jsonl`.

## Work to a merged PR

1. `agent-queue add` files an item (and its board row). `fleet-dispatch run` starts the head as an interactive session through `fleet-dispatch start`, the one start path.
2. The session works in a worktree under `~/.worktrees/` and opens a PR.
3. `agent-land <pr>` checks that HEAD contains `origin/<base>`, refuses a PR that grows a function or file past its cap (`.config/shape-grow/size.conf`), adds a copy, or adds a fleet call edge, UPPER write or misplaced file ("Fleet code" below) (`shape-grow`, run by CI where a workflow names it, else by agent-land) unless its body has a `Split:` or `Dup: <row id> <name>...` line whose open or started row names each one, waits for the checks, squash-merges with `--match-head-commit`, proves the merge commit is on the base (`.local/lib/agent-merge-proof.sh`), moves the item to `done/<date>/` and closes the board row.
4. `fleet-sessions` reads the result into the state document; `agentctl-session-outcomes` and `fleet-bench` score it later.

## Where it is split

- Public repo: the code above, `routes/subscription.route`, the Rust crates (`agent-core`, `agent-panel`, `agent-web`, `hub-core`, `hub-tui`) and the tests.
- Private overlay: runner confs, roles, the unit template `agentctl@.service`, site routes, prompts and the runbooks. Both are stowed into `$HOME`. A change that touches both is two PRs.
- Runtime state stays out of both trees: `~/.agent/`, `~/.local/state/agentctl/`, `~/.local/state/fleet/`.

## Fleet code

The 9 fleet tools are `agent-queue`, `agent-land`, `agent-ask`, `claude-acct`, `fleet-dispatch`, `fleet-shepherd`, `fleet-bench`, `fleet-triage` and `fleet-sessions`. A tool's code is `.local/bin/<tool>` plus `.local/src/<tool>/`. Epic ar-6688 (plan `pasted-content-id-e0d8-92-plan-cheerful-stardust`) splits each into one lib file per concern; this section is the map it splits by, measured at 24381e1e9.

### Concerns

One row per concern. The target lib file is where the concern's functions move; `docs/fleet-code.tsv` lists every function (tool, function, target lib file, 1,770 rows) and is what the splitter reads. Facts owned are the `fleet-states.md` Owners rows whose writer is in the concern. Test files counts the bats files (doc tests left out) that name one of the concern's functions or verbs, with the two that name the most.

| Tool | Concern | Target lib file | Functions | Lines | Facts owned | Test files | What it holds |
|---|---|---|---|---|---|---|---|
| agent-queue | core | `.local/src/agent-queue/lib/core.sh` | 24 | 125 | - | 1: `integ/agent_queue/agent_queue_session.bats` | Small helpers every verb shares: die, the caller's session, account and host identity (hand_start, hand_host), the item frontmatter and row readers (fm_body, item_row, item_event, mark_row), slugs, priority ranks, the memo cache and project resolution. |
| agent-queue | item | `.local/src/agent-queue/lib/item.sh` | 34 | 330 | who started an item | 11: `integ/agent_queue/agent_queue_lock.bats`, `integ/agent_queue/agent_queue_session.bats` | The store itself: the queue lock and its miss report (lock-miss), finding an item by slug across the queue and done/, its state, and the index and JSON views (queue_index, items_json, item_json, snap_json, collect) the listings read. |
| agent-queue | gates | `.local/src/agent-queue/lib/gates.sh` | 44 | 622 | - | 10: `integ/agent_queue/agent_queue_holds.bats`, `unit/fleet_sessions/fleet_sessions_prs.bats` | Whether a queued item may start: hold_for and every hold it reads (stacked PRs, after: chains, the desk and human presence, rbw, pending asks, nightly, PR state), the tag checks, and the gate verb with its gate lines and grants. |
| agent-queue | add | `.local/src/agent-queue/lib/add.sh` | 36 | 701 | who owns a piece of work | 13: `integ/agent_queue/agent_queue_add.bats`, `integ/agent_queue/agent_queue_story_row.bats` | The add (new) and start verbs: building the item text, landing-after, weight and start-at-add, plus filing, linking and prioritising its story row on the board (file_story, owners, brief), and backfill-briefs. |
| agent-queue | plan | `.local/src/agent-queue/lib/plan.sh` | 22 | 359 | - | 1: `integ/agent_queue/agent_queue_plan.bats` | add --plan: turning a plan's phases into items with their ranks and takes, the epic and kept gates, phase holds, and phases_resolve (also used by show, set and move). |
| agent-queue | admission | `.local/src/agent-queue/lib/admission.sh` | 22 | 219 | `admission` | 3: `integ/agent_queue/agent_queue_cap.bats`, `unit/fleet_dispatch/fleet_dispatch_reap.bats` | Intake admission and its guards: make_room and admit with their log (the admission verb), board and cap holds, overflow rows, the work-machine and client guards, and job admission. |
| agent-queue | list | `.local/src/agent-queue/lib/list.sh` | 9 | 334 | `item-active` | 4: `integ/agent_queue/agent_queue_order.bats`, `integ/agent_queue/agent_queue_stats.bats` | The read-only listings: list, next, show, mine, mix, ask-holds, human-work and stats. |
| agent-queue | move | `.local/src/agent-queue/lib/move.sh` | 16 | 477 | - | 5: `integ/agent_queue/agent_queue_move.bats`, `integ/agent_queue/agent_queue_session.bats` | claim, move, requeue, handoff and reopen: moving an item between queue states and done/, closing its board row, and stamping its outcome (also backfill-outcome). |
| agent-queue | settle | `.local/src/agent-queue/lib/settle.sh` | 28 | 419 | - | 4: `integ/agent_queue/agent_queue_settle.bats`, `integ/agent_queue/agent_queue_move.bats` | cancel, return, reclose and settle-after: closing an item and settling the after: chain behind it, with the cancel guard and the ask and answer settle steps. |
| agent-queue | set | `.local/src/agent-queue/lib/set.sh` | 12 | 271 | - | 2: `integ/agent_queue/agent_queue_set.bats`, `integ/agent_queue/agent_queue_move.bats` | set, bump, rehome, retask, attribute, credit-of and grant-names: editing an open item's fields, owners, priority, project and row. |
| agent-land | core | `.local/src/agent-land/lib/core.sh` | 9 | 69 | - | 0 | Shared plumbing: usage, die and fail with the land_failed record, aq_retry, land_item_json, and the network-error retry (net_error, net_retry). |
| agent-land | forge | `.local/src/agent-land/lib/forge.sh` | 21 | 194 | - | 0 | The forge adapter, the one place that makes a gh or Forgejo call: the wrappers (gh, gh_read, fj_detect, fj_send), the PR reads and writes (pr_view, pr_edit_body, pr_merge, pr_files), commit statuses, whether .github/workflows runs, branch protection (pr_branch_policy), the cross-repo PR search, the run and check reads, and pr_wait_checks. A gate or step asks it for the fact. |
| agent-land | checks | `.local/src/agent-land/lib/checks.sh` | 19 | 518 | - | 2: `unit/agent_land/agent_land_checks.bats`, `unit/fleet_sessions/fleet_sessions_ci.bats` | The head and checks steps: own_head, waiting for required checks on GitHub or Forgejo (wait_checks, reruns, newer runs, no-checks refusals), the check policy, and catch_up of a branch behind its base. |
| agent-land | gates | `.local/src/agent-land/lib/gates.sh` | 17 | 246 | - | 12: `unit/agent_land/agent_land_gates.bats`, `unit/fleet_sessions/fleet_sessions_ci.bats` | The pre-merge gates: admin origin, workflow, hold, review and the --verdict review record, loose, stack, validate, shape, watch, unlisted-repo and split. |
| agent-land | item | `.local/src/agent-land/lib/item.sh` | 30 | 416 | - | 4: `unit/agent_land/agent_land_item.bats`, `integ/agent_queue/agent_queue_settle.bats` | The item side of a landing: proving the PR is this item's (own_item, own_merged, supersedes_mine, settle_prior), stamping and linking it, then the after-merge steps: deploy, roles, credit, closing board and plan rows, and the --partial marker. |
| agent-ask | core | `.local/src/agent-ask/lib/core.sh` | 30 | 183 | whether an ask is pending | 0 | Shared ask-store helpers: loading and finding asks, the queue waits and holders, field and line drops, the human floor and cancel checks, session lookups (alive, cwd, branch, transcript, live row), named-option parsing, close_ask and is_parked, and usage. |
| agent-ask | post | `.local/src/agent-ask/lib/post.sh` | 17 | 382 | - | 1: `integ/agent_ask/agent_ask_post.bats` | The post verb: form and term checks, human work approval, blockers that join one ask, the gh login ask and its settle, and waiting for the answer. |
| agent-ask | view | `.local/src/agent-ask/lib/view.sh` | 15 | 377 | - | 1: `integ/agent_ask/agent_ask_view.bats` | Rendering and reading asks: render_ask and the story card (card, decision), list, count, the answer route, and trace with its Langfuse lookup. |
| agent-ask | answer | `.local/src/agent-ask/lib/answer.sh` | 17 | 368 | - | 1: `integ/agent_ask/agent_ask_answer.bats` | Taking an answer in: show, answer, said, return, cancel, answer-names and settle-session, with the relay proof, the audit and the judge review of an answer. |
| agent-ask | deliver | `.local/src/agent-ask/lib/deliver.sh` | 23 | 408 | - | 5: `integ/agent_ask/agent_ask_deliver.bats`, `integ/ask_resume.bats` | Getting an answer back to its session: deliver, delivery-seen, wait-delivered, target, reopen, reopen-on-answer, resumable and mark-resumed, plus requeueing waiting items and filing board rows. |
| agent-ask | due | `.local/src/agent-ask/lib/due.sh` | 28 | 390 | - | 1: `integ/agent_ask/agent_ask_due.bats` | Time-driven asks: live answers that land after a delay, rejudging timed-out ones (sweep, assume-due), and park, unpark, expire and recommend. |
| agent-ask | judge | `.local/src/agent-ask/lib/judge.sh` | 24 | 388 | - | 1: `integ/agent_ask/agent_ask_judge.bats` | The judge: judge, precedents, standing and batch, routing an ask by known credentials, capabilities and physical tasks, standing orders, and settling or joining asks by verdict. |
| claude-acct | core | `.local/src/claude-acct/lib/core.sh` | 7 | 35 | - | 13: `unit/claude_acct/claude_acct_launch.bats`, `integ/claude_acct/claude_acct_move.bats` | Shared helpers: usage, the accounts list, each account's email, config dir, env and gateway. |
| claude-acct | usage | `.local/src/claude-acct/lib/usage.sh` | 34 | 595 | - | 14: `unit/claude_acct/claude_acct_sources.bats`, `integ/fleet_shepherd/fleet_shepherd_pass.bats` | Reading every usage source (Claude rate limits, Codex, agy, the gateway routes and budgets) into usage_json and ranking the accounts (scores, best). |
| claude-acct | launch | `.local/src/claude-acct/lib/launch.sh` | 16 | 370 | where a plan lives | 5: `unit/claude_acct/claude_acct_launch.bats`, `integ/claude_acct/claude_acct_move.bats` | Starting a session on an account and its tokens: pick, run, scope, link, plans-store, setup-token, token, token push and token-prefix. |
| claude-acct | report | `.local/src/claude-acct/lib/report.sh` | 11 | 378 | `room-verdict` | 2: `unit/claude_acct/claude_acct_report.bats`, `integ/claude_acct/claude_acct_move.bats` | The read-only reports: status, textfile, gateway, room, models, check and cost. |
| claude-acct | park | `.local/src/claude-acct/lib/park.sh` | 38 | 643 | who parked a session, `accounts` | 25: `unit/claude_acct/claude_acct_park.bats`, `integ/claude_acct/claude_acct_move.bats` | Moving a live session to another account: park, unpark, move and trust, with the process and pane inspection, the refusals, the park ledger and the resume prompt. |
| fleet-dispatch | core | `.local/src/fleet-dispatch/lib/core.sh` | 48 | 291 | the dispatch tuning, `kinds` | 50: `unit/fleet_dispatch/fleet_dispatch_part2.bats`, `unit/fleet_dispatch/fleet_dispatch.bats` | The shared vocabulary every other concern uses: the conf load, say and logline, repo and item lookups, the harness and canary predicates, runnable and next_items, the lease guard and the main verb dispatch (item-tier). |
| fleet-dispatch | row-facts | `.local/src/fleet-dispatch/lib/row-facts.sh` | 54 | 478 | `size-tag`, `priority` | 4: `unit/fleet_dispatch/fleet_dispatch.bats`, `unit/fleet_dispatch/fleet_dispatch_part2.bats` | Reads the facts of each board row (stage, kind, tier, worker, size, sprint, priority, gates, signatures, scope and holds) and emits the eligible rows (candidates, covered). |
| fleet-dispatch | verdicts | `.local/src/fleet-dispatch/lib/verdicts.sh` | 20 | 476 | - | 5: `unit/fleet_dispatch/fleet_dispatch.bats`, `unit/fleet_dispatch/fleet_dispatch_part2.bats` | The judge's model call and its verdict cache, and what a skip does next: exits to the plan inbox or the human sheet and asks on stale skips (report, verdicts, suggest, exits, stale). |
| fleet-dispatch | launch | `.local/src/fleet-dispatch/lib/launch.sh` | 34 | 446 | `harness-ready` | 8: `unit/fleet_bench_reports.bats`, `unit/fleet_dispatch/fleet_dispatch_part2.bats` | Builds one session's launch: model, effort and sandbox flags, harness routing, the gateway and headless launch, and the account and telemetry env (lane-sandbox). |
| fleet-dispatch | start | `.local/src/fleet-dispatch/lib/start.sh` | 40 | 678 | - | 13: `unit/fleet_dispatch/fleet_dispatch_part2.bats`, `unit/fleet_dispatch/fleet_dispatch.bats` | The one start path (start) with its pre-checks, record and item brief, plus job items that run with no model session. |
| fleet-dispatch | trainee | `.local/src/fleet-dispatch/lib/trainee.sh` | 38 | 583 | - | 7: `unit/fleet_dispatch/fleet_dispatch_run_trainee.bats`, `unit/fleet_dispatch/fleet_dispatch_start.bats` | The trainee rung: which rows a trainee may take, its floor start, batch review, patch and reject (trainee-pool, trainee-review, trainee-patch, trainee-reject). |
| fleet-dispatch | ladder | `.local/src/fleet-dispatch/lib/ladder.sh` | 31 | 460 | - | 7: `unit/fleet_dispatch/fleet_dispatch_reap_restore.bats`, `unit/harness_contract.bats` | The ladder's other rungs and run outcomes: direct runs and their landing, provider holds, run ends, the canary close and the rollup of non-landing causes (direct-land, provider-holds, item-end, record-end, backfill-end, canary-close, run-log, run-result, rollup). |
| fleet-dispatch | restore | `.local/src/fleet-dispatch/lib/restore.sh` | 20 | 315 | - | 1: `unit/fleet_dispatch/fleet_dispatch_reap_restore_part2.bats` | Keeps each world's pane record here and on fleet workers and reopens a lost server's conversations (record, restore). |
| fleet-dispatch | settle | `.local/src/fleet-dispatch/lib/settle.sh` | 38 | 725 | - | 8: `unit/fleet_dispatch/fleet_dispatch_reap.bats`, `unit/fleet_dispatch/fleet_dispatch_reap_restore_part2.bats` | Reaps items whose session is gone and settles each item and its board row by its end, PR and asks (reap, row-tries). |
| fleet-dispatch | adopt | `.local/src/fleet-dispatch/lib/adopt.sh` | 12 | 292 | - | 4: `unit/fleet_dispatch/fleet_dispatch_adopt.bats`, `unit/fleet_dispatch/fleet_dispatch_reap.bats` | Owns parked and stranded PRs: CI reruns, regate waits, PR waits, owner items for stranded PRs and second-agent reviews (adopt-prs, validate). |
| fleet-dispatch | queue | `.local/src/fleet-dispatch/lib/queue.sh` | 19 | 438 | - | 4: `unit/fleet_dispatch/fleet_dispatch_run_holds_part2.bats`, `unit/fleet_dispatch/fleet_dispatch_part2.bats` | Picks which queue items a pass starts, in order, including preemption of runner sessions and the per-item start. |
| fleet-dispatch | pass | `.local/src/fleet-dispatch/lib/pass.sh` | 21 | 391 | - | 21: `unit/fleet_dispatch/fleet_dispatch.bats`, `unit/fleet_dispatch/fleet_dispatch_reap.bats` | The pass loop itself: the run and kick verbs, their lock, wake, timing marks and settle record (run, kick). |
| fleet-dispatch | pace | `.local/src/fleet-dispatch/lib/pace.sh` | 72 | 610 | - | 17: `unit/fleet_dispatch/fleet_dispatch_run_holds_part2.bats`, `unit/fleet_dispatch/fleet_dispatch_run_floors_part2.bats` | How many may start and whose: the pace target, live run units, load and machine gates, the project share cap and the reserved floors (red, chain, sprint, ask, human, short, plan). |
| fleet-dispatch | status | `.local/src/fleet-dispatch/lib/status.sh` | 15 | 402 | - | 9: `unit/fleet_dispatch/fleet_dispatch_part2.bats`, `unit/fleet_dispatch/fleet_dispatch.bats` | The read-only watch and report verbs on pace and starvation (headroom, idle-cap, starved, sprint-stalled, requested-stalled, stopped, stats). |
| fleet-dispatch | hosts | `.local/src/fleet-dispatch/lib/hosts.sh` | 25 | 297 | - | 8: `unit/fleet_dispatch/fleet_dispatch_run_harness_part2.bats`, `unit/fleet_dispatch/fleet_dispatch_start.bats` | Fleet worker probing and placement, and the verbs a worker answers for the dispatcher (hosts, harness-ready, kit, harness-prep). |
| fleet-dispatch | reconcile | `.local/src/fleet-dispatch/lib/reconcile.sh` | 14 | 382 | - | 4: `unit/fleet_dispatch/fleet_dispatch_reap_restore_part2.bats`, `unit/fleet_dispatch/fleet_dispatch_reap_restore.bats` | After a reap, reconciles the board with the queue: answered and moved gates, failed-row asks, orphaned starts and plan reconcile. |
| fleet-dispatch | fill | `.local/src/fleet-dispatch/lib/fill.sh` | 23 | 589 | - | 17: `unit/fleet_dispatch/fleet_dispatch.bats`, `unit/fleet_dispatch/fleet_dispatch_part2.bats` | Tops the queue up from the board and promotes rows into it, epic rows included (fill, promote, pull-after). |
| fleet-shepherd | core | `.local/src/fleet-shepherd/lib/core.sh` | 7 | 70 | - | 1: `integ/fleet_shepherd/fleet_shepherd_pass.bats` | Shared plumbing: die, the lease (cmd_lease, write_lease, cmd_holds, tag_pane) and the shepherd log (cmd_log, log_rundown); backs the holds, lease and log subcommands. |
| fleet-shepherd | check | `.local/src/fleet-shepherd/lib/check.sh` | 37 | 568 | - | 1: `integ/fleet_shepherd/fleet_shepherd_check.bats` | What is due and the check pass: the check, due, route, skip, infra, ghost-runs and sweep-cancel subcommands, receipts, skips and the routing table. |
| fleet-shepherd | samples | `.local/src/fleet-shepherd/lib/samples.sh` | 37 | 524 | - | 3: `integ/fleet_shepherd/fleet_shepherd_close.bats`, `integ/ask_hooks.bats` | The checks' acting samples: budget, PR park, takeover, close and shared-row samples, the pane helpers, settle, and the say and budget subcommands. |
| fleet-shepherd | pass | `.local/src/fleet-shepherd/lib/pass.sh` | 35 | 554 | one shepherd pass at a time | 7: `integ/fleet_shepherd/fleet_shepherd_pass.bats`, `ui/shepherd_pass_window.bats` | The scheduled pass in its tmux pane: the run, open, passes, stats and stuck subcommands, launching, scoring, replacing and pricing a pass. |
| fleet-bench | core | `.local/src/fleet-bench/lib/core.sh` | 28 | 196 | - | 2: `unit/fleet_bench.bats`, `unit/fleet_bench_reports.bats` | Shared helpers every concern and fleet-triage call: say, now, the parallel-read and bench_read wrappers, outcome and CI window readers, kv_json, effect_lines, kpi_now, canary_tasks, the Prometheus snapshot readers, usage and main (the subcommand dispatch). |
| fleet-bench | sample | `.local/src/fleet-bench/lib/sample.sh` | 17 | 301 | - | 2: `unit/fleet_bench.bats`, `unit/fleet_bench_reports.bats` | One sampler pass and the live ETA readers: the sample, eta, report and accuracy subcommands, new estimates and scores, and the fleet_bench.prom and fleet_projects.prom window publish. |
| fleet-bench | scorecard | `.local/src/fleet-bench/lib/scorecard.sh` | 27 | 415 | - | 4: `unit/fleet_bench_reports.bats`, `unit/fleet_bench.bats` | The daily scorecard and its own sections: the scorecard, headline, sessions, stats and bottleneck subcommands, with time, depth, session-time, ledger and wakes sections. |
| fleet-bench | review | `.local/src/fleet-bench/lib/review.sh` | 18 | 282 | - | 2: `unit/fleet_bench_reports.bats`, `unit/fleet_bench.bats` | CI history of merged PRs and open PRs: the review, sections and prs subcommands (failed runs before merge, per-section gate reds, the PR and branch store readers). |
| fleet-bench | ledger | `.local/src/fleet-bench/lib/ledger.sh` | 33 | 566 | - | 4: `unit/fleet_bench.bats`, `unit/runner_contract.bats` | The runner and launch ledger and the rule register: the ledger, asks, room and rules subcommands, with launch-table checks and each rule re-measured. |
| fleet-bench | chain | `.local/src/fleet-bench/lib/chain.sh` | 30 | 532 | - | 2: `unit/fleet_bench.bats`, `unit/fleet_bench_reports.bats` | The intake-to-merge chain and its pipeline: the chain, pipeline and prio-defaults subcommands (lead times, chain link counts, inbox and pipeline JSON). |
| fleet-bench | kpi | `.local/src/fleet-bench/lib/kpi.sh` | 51 | 942 | - | 2: `unit/fleet_bench_reports.bats`, `unit/fleet_bench.bats` | KPI values and their breakdowns: the kpi, queue, requests, inflow, churn, startup, effect, models, skills, landed, sources and sizes subcommands. |
| fleet-bench | reds | `.local/src/fleet-bench/lib/reds.sh` | 34 | 432 | - | 1: `unit/fleet_bench.bats` | What is red now, read only: watch, alert, failed-unit, log and red-item rows, the cleanup holds, reds_json and the reds subcommand; fleet-triage sources it for its rows. |
| fleet-bench | routes | `.local/src/fleet-bench/lib/routes.sh` | 7 | 170 | - | 1: `unit/fleet_bench.bats` | The red routes, read only: triage_route and the `triage --route` and `--coverage` readers (triage_coverage, triage_shape, system_note, the watch and alert system ids), which reds and chain read and fleet-triage acts on. |
| fleet-bench | findings | `.local/src/fleet-bench/lib/findings.sh` | 13 | 254 | - | 3: `unit/fleet_bench.bats`, `unit/fleet_bench_reports.bats` | Conclusions over counted facts and what answered them: the findings, respond, loop and health subcommands. |
| fleet-bench | forecast | `.local/src/fleet-bench/lib/forecast.sh` | 20 | 484 | - | 1: `unit/fleet_bench_reports.bats` | Throughput and completion forecasts: the throughput, forecast, vs, flow and epics subcommands, plus the epic scores the sampler records. |
| fleet-bench | canary | `.local/src/fleet-bench/lib/canary.sh` | 24 | 447 | - | 1: `unit/fleet_bench_reports.bats` | The weekly canary eval set and its scoring: the canary list, verify, start, score, verdict, matrix, dream and shepherd subcommands, and the scorecard canary sections. |
| fleet-bench | improve | `.local/src/fleet-triage/lib/improve.sh` | 15 | 192 | - | 2: `unit/fleet_bench_reports.bats`, `unit/fleet_bench.bats` | One KPI past its threshold at a time with a check written first: the improve subcommand (file, claim, list) and the retro verdicts on claims whose PR landed. |
| fleet-bench | triage | `.local/src/fleet-triage/lib/triage.sh` | 38 | 671 | - | 2: `unit/fleet_bench_reports.bats`, `unit/fleet_bench.bats` | Acts on reds: routes each to a fix item, files board rows (board_upsert), promotes a cause that keeps failing to an ask, retires fixed rows; the triage subcommand and its coverage, causes, route and backs modes. |
| fleet-bench | canary-queue | `.local/src/fleet-triage/lib/canary-queue.sh` | 11 | 203 | - | 0 | Queues canary runs: the canary queue and retire subcommands (which lane gets which task this week, the brief, the top-up). |
| fleet-triage | core | `.local/src/fleet-triage/lib/core.sh` | 3 | 20 | - | 0 | The entry's dispatch and usage (triage_main, triage_canary, triage_usage): `fleet-triage triage`, `improve`, `retro` and `canary queue` and `retire`. The three rows above are fleet-bench's in the map (the monolith's functions) and fleet-triage's in the tree. |
| fleet-sessions | core | `.local/src/fleet-sessions/lib/core.sh` | 10 | 93 | - | 10: `unit/fleet_sessions/fleet_sessions_git.bats`, `unit/fleet_sessions/fleet_sessions_ci.bats` | Shared forge and git helpers (repo_slug, canonical_remote, forge_of, default_base, fetch_once, unreadable, blind_row), the lease checks holds and lease_held, and main (the subcommand dispatch). |
| fleet-sessions | bucket | `.local/src/fleet-sessions/lib/bucket.sh` | 42 | 696 | - | 5: `unit/fleet_sessions/fleet_sessions_waits.bats`, `unit/fleet_sessions/fleet_sessions_items.bats` | Decides each session's bucket from its facts: gate and wait detection, wakes, handoffs, work blockers and plan progress (session_bucket, bucket_facts, work_blockers). |
| fleet-sessions | facts | `.local/src/fleet-sessions/lib/facts.sh` | 36 | 458 | - | 2: `unit/fleet_sessions/fleet_sessions_git.bats`, `unit/fleet_sessions/fleet_sessions_ci.bats` | Per-session facts collect reads that are not PRs: asks, panes, git checkout state, main health, queue item and plan, parked lines and remote panels. |
| fleet-sessions | prs | `.local/src/fleet-sessions/lib/prs.sh` | 41 | 405 | - | 4: `unit/fleet_sessions/fleet_sessions_prs.bats`, `unit/fleet_sessions/fleet_sessions_plans.bats` | PR and CI facts per session: the PR store and its refresh, merge trains and queues, gate CI and refused slots, PR waits and holds, and the sessions' PR cells. |
| fleet-sessions | collect | `.local/src/fleet-sessions/lib/collect.sh` | 20 | 496 | - | 2: `integ/fleet_shepherd/fleet_shepherd_close.bats`, `unit/fleet_sessions/fleet_sessions_state.bats` | The full pass that builds one row per session (collect, 61 lines, which calls the 14 `collect_*` helpers one section of the row each), plus the main, nightly, checkout and shared rows. |
| fleet-sessions | state | `.local/src/fleet-sessions/lib/state.sh` | 37 | 685 | an overdue phase, `buckets`, state document age | 7: `unit/fleet_sessions/fleet_sessions_state.bats`, `unit/fleet_sessions/fleet_sessions_bucket.bats` | The state document and everything over it: tick, write_state, json_rows, sessions_prom, the mark, escalate, nudged and label subcommands, and the list, explain and close views. |

Thin coverage, each a test to write before its split: `agent-land` core and `agent-ask` core and `fleet-bench` canary-queue have no test file; `agent-queue` core and plan, `agent-ask` post, view, answer, due and judge, `fleet-dispatch` restore, `fleet-shepherd` core and check and `fleet-bench` reds, forecast and canary have one.

### Call edges

The layers are stores < actors < read-only observers: `agent-queue` is the store; `fleet-dispatch`, `agent-land`, `agent-ask`, `claude-acct`, `fleet-shepherd` and `fleet-triage` are actors; `fleet-bench` and `fleet-sessions` are observers. `.config/shape-grow/coupling.conf` holds the layers and the `allow` lines, and an allow line must point down a layer. Today every tool may call `agent-queue`, and nothing else is allowed. `shape-grow` fails a change that adds a call site on any other pair (a call up a layer, across one, or an observer calling an actor); the fix is to call down, or to leave a wake (`dispatch-wake.sh`) for the tool above. `shape-grow --coupling` prints the sites each pair has today: 94 on 20 pairs at 24381e1e9, the most being `fleet-dispatch -> claude-acct` (21), `fleet-dispatch -> agent-ask` (14) and `fleet-shepherd -> fleet-sessions` (10). The epic's later phases turn them into wakes or downward calls.

### Placement and globals

- A new `.local/lib/*.sh` needs two or more tools sourcing it; a helper one tool uses goes in that tool's folder.
- New code for a tool that has a `.local/src/<tool>/` folder goes there; a new `.local/bin/<tool>-*` or `.local/lib/<tool>-*` file for it fails.
- A change may not add an UPPER_CASE write that is not `local` to a tool, outside its conf-load functions (`conf-load` lines in the conf). The counts at 24381e1e9 (`shape-grow --coupling`): 393 in `fleet-dispatch`, 96 in `agent-queue`, 64 in `fleet-bench`, 26 in `agent-ask`, 15 in `fleet-sessions`, 11 in `claude-acct`, 2 in `fleet-shepherd`, 1 in `agent-land`.

The confs are read at the base commit, so a PR cannot loosen its own check. An escape is a `Split: <row> <key>` line in the PR body, the key being the pair (`fleet-bench->fleet-dispatch`), `upper:<tool>`, or a new file's base name. The facts the tools share (caller identity, harness readiness, admission, priority) are rows in `.local/src/docs/fleet-states.md` Owners.

### Splitting a tool

`fleet-split <tool>` (`.local/bin/fleet-split`) does the split from the concern map (`docs/fleet-code.tsv`): it writes `.local/src/<tool>/<tool>` (every top-level line of the monolith in order, plus one generated block that sources the libs), `.local/src/<tool>/lib/<concern>.sh` (function definitions and the comment block above each, in source order), and replaces `.local/bin/<tool>` with a link to the entry. A function the map does not name exits 2 before anything is written. It then proves the split moved nothing: `declare -f` after sourcing the monolith and after sourcing the libs is byte-identical (both run with every top-level command skipped, so a lib that holds a command fails), the monolith's lines outside its functions equal the entry's lines outside the block, and `bash -n` parses every file. `fleet-split --prove <tool> --source <monolith>` reruns the proof on a split that exists (`tests/unit/fleet_split.bats`).

An open PR that edited the monolith is not rebased by hand: its copy is split again.

```
git show <pr head>:.local/bin/<tool> >"$TMPDIR/<tool>.old"
fleet-split <tool> --source "$TMPDIR/<tool>.old" --unmapped lib/<concern>.sh
```

`--unmapped` names the lib that takes the functions the PR added; their rows go into `docs/fleet-code.tsv` in the same PR.

The entry finds the tool's siblings (`.local/bin`) and `.local/lib` through `SPLIT_BIN`, which the generated block sets to `<tool folder>/../../bin`; the monolith's own line is `X=${SPLIT_BIN:-<its own dir>}`, so both layouts resolve the same directory. The tool's tests move with it to `tests/<tier>/<tool>/` beside a `common.bash` and a `setup_suite.bash` (`tests/unit/suite_home.bats` fails a folder without one); `tests/pick.sh` and `tests/shard.sh` read `<tier>/*.bats` and `<tier>/*/*.bats`, and the shard weights stay keyed `<tier>/<basename>`, so a basename is unique within a tier. Split so far: `agent-land` (ar-6698), `fleet-bench` and `fleet-triage` (ar-6697). `fleet-triage` is not the monolith's split but its second half: `fleet-split fleet-bench` writes the libs the map sends to `.local/src/fleet-triage/lib/` without sourcing them, and `.local/src/fleet-triage/fleet-triage` is written by hand, sourcing the `fleet-bench` entry (its config and measurement helpers) and then its own libs. That is a call up a layer (an actor reading an observer), which stays in the coupling debt until the shared helpers move down.

## Tests

The same tiers as the cockpit (`tests/Makefile`, `.github/workflows/tests.yml`), plus `make -C tests test-rust` for the crates. The runtime's own contract tests are `tests/unit/runner_contract.bats`, `tests/integ/agent_run_*.bats`, `tests/integ/agent_queue/agent_queue_*.bats`, `tests/integ/agentctl_*.bats`, `tests/unit/agent_land/agent_land_*.bats`, `tests/unit/fleet_dispatch/*.bats`, `tests/unit/fleet_sessions/fleet_sessions_*.bats`, `tests/unit/pipelines_doc.bats` and `tests/unit/standards_doc.bats`.

## Standards

- Invariants, each with its why and the test that holds it: `.local/src/docs/standards.md` (a headless run goes through `agentctl-run`, one `last-outcome` word per pass, one state document per plane, runners only shrink, no model scores a transcript).
- Stage and system criteria: `.local/src/docs/stages.md`, `.local/src/docs/systems.md`.

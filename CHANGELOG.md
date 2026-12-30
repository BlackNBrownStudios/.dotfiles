# Changelog

Notable changes to the dotfiles and the agent runtime built on them, newest first. The format follows [Keep a Changelog](https://keepachangelog.com/en/1.1.0/).

- This repo has no release tags. Versions are the agent-runtime lab versions (`~/.notes/lab/projects/current/agent-runtime/versions/<v>.md`), rolled by the lab; a heading here is added when the lab rolls one.
- An entry is one line: what changed for a user of the repo, then its board item and PR, as in the commit subject. Refactors and docs-only edits stay out unless they change behavior.
- Before the first entry below, the history is `git log` and the lab version notes.
- The file is in `.stow-local-ignore`, so it never deploys to `$HOME`.

## [Unreleased]

### Changed

- `fleet-bench kpi`: a `hand_compacted_share` KPI, the hand sessions that compacted over all hand sessions in the nightly token-usage snapshots, lower is better; its threshold is `hand_compacted_share_max` in `kpi-thresholds` (ar-12148).
- The Rust crates under `.local/src` are one Cargo workspace: one `Cargo.lock` and one `target/` (`.local/src/target`), so the `.local/bin` fronts link `../src/target/release/<tool>`; `dotfiles-autopull`, the installer, CI, `tests/rust.sh` and the fleet-agent image build there, and autopull moves a home link from a crate's old `target/release` to the workspace build and deletes that old `target/` once the build is in place; timebox stays its own workspace (ar-10965).
- `agent-usage burn`: merged PRs also count each `landed_by:` pair of a queue item that finished in the window, credited to the session that ran agent-land, deduped by repo name and number across renamed owners and Forgejo hosts, so a session that lands and winds down in one turn is no longer a zero-merge session (ar-9101).
- `hub`, `agent-web`: Infra > Machines' Space names every machine without an owner split: a row with no node inventory reads `no data` in its free, class and other cells (no longer `-`, which reads as none) and `no split` on its second line, and a new line under the table names `no owner reading: <hosts>`, a machine with a split but no `cc:host_owner_cores` (mac-mini), whose other then names no process (ar-8516).
- `schedules-sync`, `hub`, `agent-web`: a GitHub job cancelled or skipped before a runner took it (no runner, no step) prices at 0 minutes, so its queue wait no longer reads as runner-hours; dotfiles' cancelled shell-test hours on 2026-12-09 drop from 682 of 1,473 to 264 of 1,055 (ar-8357).
- `agent-queue`: `add --plan <plan> --phase P<N>[,P<M>]` queues only the named phases, each after the phase above it, so a phase a running session splits off is an item in the same command instead of a line parked in the outbox; every `add --plan` keeps each open phase a live item holds under any slug (a promoted row, a re-queue, a hand add) and queues the rest, and the store's phase owner reads a promoted row's brief on any line of its task (ar-8003).
- `schedules-sync`: `jobs <repo> --run ID` reads a moved GitHub repo's record archived under its old slug, once the run ledger lists the run under the new one (ar-8237).
- `agent-web`, `hub`: a Tasks tab (work site, group Plan, `#tasks`) lists every task at every stage as one table from `GET /api/tasks`, filtered by the shared query (`stage:running project:dotfiles`), each opened row showing the actions `flow.json` allows at its stage; `hub tab tasks` opens Projects' Board (ar-8178).
- `hub`, `agent-web`: Infra > Machines' Space is one table, a row per machine that reports its cores: free cores, a column per owner class from the series' `class` labels (busiest first, eight at most, the rest in other), free memory and disk of total and a runaway owner from `HostOwnerRunaway`; the head adds disk and other's share of the busy cores, amber over 10%; the fixed class list is gone (plan now-tah-twe-have-inherited-galaxy).
- `notes board`, `hub`, waybar: a `doing` row with `run:` in its marker is running and one without it is queued; the feed totals split `doing` (and the agent board) that way, hub carries `board_running`, `board_queued`, `board_waiting` and `board_epics` beside `board_open`, and the bar reads `B:<waiting>/<total>` with the split in its hover (plan i-see-1289-board-harmonic-comet P6, ar-7227).
- `tests.yml`: no run on a push to main; the daily schedule run is main's full suite and saves the caches and shard weights, and `tests/gated.sh` and the `gated` job are deleted (plan ar-7175 P2, ar-7177).
- `hub`, `agent-web`: a CI run shows its class (a column, a filter and the run's header), each job its cost, and a fold totals runs, runner hours and dollars per class over 24 hours and 30 days; a run no rate priced says its minutes, never $0 (ar-6857).
- `hub`, `agent-web`: Sessions' Runners no longer lists a runner with a timer (a scheduled runner is a Schedules row, which opens its page); the leads stay (ar-6872).
- `fix-ci` covers a red CI run on a PR or on main (the nightly, with one owner and one row per cause); `playground-nightly-fix` is deleted, the `playground-nightly` route and `playground-night`'s SKILL point at `fix-ci`, and no `Tests (all)` is started by hand to prove a fix, the next scheduled nightly is the batch proof (ar-5271).
- `fleet-sessions`: the bare call lists from the state document in under a second, its age as the first line, and exits 1 naming `--fresh` and `fleet-state.timer` when the document is over 5 minutes old; `--fresh` is the old full pass; a worker reads the lease holder's pushed rows (ar-4934).
- `plan-standard.sh`, `agent-ask`: the ExitPlanMode gate checks only a plan's epic, phases and chain, and no longer its Sections table (planning.md stays the written standard); `agent-ask post` warns of session terms its `--context` does not define instead of refusing (ar-4712).
- `schedules-sync`, `hub`, `agent-web`: a public Forgejo repo's runs archive their jobs, steps and failed log (a private repo's jobs, no steps), and the run page reads them (ar-3715).
- `agent-queue`, `plan-standard.sh`: a plan phase `(after N)` must name what it consumes, `(after N, M; needs <result>)`; `add --plan` refuses one with no `needs`, a shared-file reason or no parse, and the ExitPlanMode gate runs the same parser through `add --plan --check` (ar-3851).
- `.githooks/pre-push`: a push runs the house rules and shellcheck on the changed shell files, `cargo fmt` and clippy on the picked crates, and refuses a red (the unit bats stay CI only); `tests/lint.sh --only` and `RUST_TESTS=0` back it (prepush-every-repo phase 3, ar-3792).
- `hub`, `agent-web`: Infra, Machines opens with a Space section, the cluster's cores and memory by class (ci, apps, agents, docker, other, free), and a machine's page lists those classes where it had one OTHER and IDLE lump (ar-3694).
- `agent-queue`: `desk_head` reads queued headers in one pass, halving every hub read over agent-queue (ar-2359, #2254).
- `release-state`: a branch is read from the remote it tracks, so a lagging origin mirror no longer skews it (ar-2575, #2248).

### Removed

- `ci-node`, its `ci-node-apply` timer and the `ci.<node>.ENABLED` settings: never used since they shipped; a CI node leaves the pool by `ci_hosts` in home-config, or `kubectl cordon` for a few hours, and the hub drops the `off for CI` state (ar-11036).

### Fixed

- `agent-usage burn` hand_to_compact (the `hand_prompts_to_compact` KPI): a prompt that opens with a pasted block counts as the human's, and a session reads fleet-started from its whole first prompt, so a verify brief whose task line sits past its first 200 characters no longer counts as a hand session; the peer shard is schema 3 (ar-11886).
- A `git init` that a hook's test runs in a scratch dir from a linked worktree no longer makes the main clone bare: the global hook dispatcher drops the `GIT_DIR` git exports to the hook (hc-2397).
- `dotfiles-autopull`, `dotfiles-deploy`: a pull that moves where a Rust tool builds has it built and in place before the checkout switches, or keeps the old head, so `agent-land`, `agent-queue` and `agent-core` no longer dangle; `dotfiles-deploy --check` fails on a tracked tool link with no binary, UNBUILT (ar-11431).
- `fleet-bench prs`: a check counts by its newest run, so a PR whose older run was cancelled by the newer one that passed no longer reads "checks red" in `pr-blocked` (ar-10910).
- `dotfiles-autopull`: a user timer or path unit a pull deletes is stopped before systemd reloads, so it no longer stays failed and pages through `systemd-user-failed` (ar-11101).
- `hub`, `agent-web`, phone widget: the card that counts every open task is titled Tasks, the tab it opens; Board is only the agent board, one figure on the chain, tmux and waybar. The card's id stays `board`, so saved `?cards=` lists keep working (ar-11139).
- `claude-recall stats`: the first default-kinds read after a deploy that changed its code or prefix confs no longer rebuilds the 30-day event cache (9.2s on the lease holder); `dotfiles-autopull` builds it at deploy with the new `stats --warm`, which prints nothing and returns at once when the cache exists (ar-10316).
- `claude-recall` session kinds: a fleet `task` line of `typed-prefixes.conf` counts only at column 0 of the first prompt, so a hand session whose pasted terminal dump or plan wraps an indented `/wind-down` or brief line no longer reads dispatched (11 of 1497 sessions #6069 moved, after-deploy-6069-92bd518-dotfiles).
- `claude-recall` session kinds: a session whose first prompt holds a fleet task line of `typed-prefixes.conf` (a fleet-dispatch brief, now also a canary's `Canary eval`) reads dispatched, not hand, so `agent-usage burn`'s hand_to_compact, `tool-output --kind hand` and the session cards count only sessions a person started (ar-10017).
- `fleet-bench canary start` moves the files HEAD ignored inside a directory the pinned base removes (built Cargo output whose `.gitignore` the base lacks, `.local/src/fleet/target/`) into the worktree's git dir, and the put-back (`canary score`, or a refused start) moves them back, so such a worktree pins instead of refusing; a git repo there, or a submodule's copy, still refuses and moves nothing (ar-9660).
- `fleet-node install` puts Firefox on every fleet node (Arch `firefox`, Debian `firefox-esr`), and `agent-web-shot` and `binks-demo check` start `FIREFOX_BIN`, `firefox` or `firefox-esr`, so they run on the agent-web lease holder (razer-laptop raised FileNotFoundError) and say what to install when none is there (ar-7862).
- agent-web Infra > Machines, Space: on a phone each class shows its cores used and mem used without a tap (it showed only the class name); `agent-web-shot` grows the window by what `#scroll` hides, so a shot holds the whole page below the fold too (ar-7406).
- `schedules-sync`: PyYAML is imported only where a workflow file is parsed, so `sync-prs` (agent-land's PR-store refresh) runs on a host without it and a merged PR no longer reads open to `fleet-sessions close --self` (tr-469).
- `agent-queue`, `fleet-sessions`: a `1b.` sub-phase line takes no place in a plan's numbering and `add --plan` skips it, so adding one no longer makes a queued item read another phase as ticked (ar-1277).
- `agent-queue`: `add --plan` reads `(independent; note)` markers and numbers phases by their `P<N>` label, not their place in the list (ar-1850).
- `agent-queue`: `--since` takes `7d` and `7` as days back, never a silent zero (ar-2430, #2258).
- `agent-queue`: `agent-land`'s item step retries a lock timeout (ar-2422, #2257).
- `fleet-sessions`: three false reads from the 2026-11-14 fleet pass (ar-2426, #2259).
- `shepherd`: a misread or missing plan never draws a close nudge (ar-2368, #2252).
- `dispatch`: starved pages an urgent from:human item that a dispatch hold or load keeps waiting (ar-1432, #2246).
- `notes`: a `--backlog` rewrite title over 80 chars moves to a detail line (ar-2207, #2255).
- `views`: the timebox panel key hint fits, so `q close` shows (ar-1784, #2253).
- `agent-web`: a local sign-in key opens the dashboard when Forgejo is down (ar-2357, #2251).
- `bench`: triage retires a `fix(logs)` row once its error stops recurring (ar-727, #2250).

### Security

- A sandboxed claude lane in a plain clone keeps `.git/commondir` only while it runs, so git honours `core.bare` and `core.worktree` there again (ar-8869, #5564).
- A sandboxed lane in a plain clone is denied `.git/commondir` (ar-2581, #2256).
- A sandboxed codex lane can no longer write the git common dir's hooks and config (ar-2528, #2249).

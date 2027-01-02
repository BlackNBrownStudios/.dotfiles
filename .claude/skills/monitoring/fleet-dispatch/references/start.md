# Starting a session: `fleet-dispatch start` (`kblab item start` for a queued item)

Every session an agent starts goes through `fleet-dispatch start` (`kblab item start` is its queued-item form): a dispatch pass, a session started for a board row, and a reboot restore. The code is `src/dispatch/startrun.rs`; the flags are in `fleet-dispatch --help`.

It opens the session (for a row: re-reads the row, `ptask start`s it, which stamps an id on a row with none, and checks it reads `[/]`), tags it `@dispatch` on its tmux server (the window, for a `--window` start), and records `session: <server>:<name>` on the queue item. That record is the only session ledger `reap` and the fleet state writer read; a bare name means `lab`. The status line shows `dispatch: <project>: <row>`, which the human reads as "an agent started this". A `--resume` of the human's own conversation (its item has no `origin`) gets no tag.

## The fleet lease

- `run`, `reap`, `start`, `fill` and `promote` act only on the machine that holds the fleet lease (`fleet-lease fleet-dispatch`); elsewhere they say why and do nothing. `run` exits 0 there unless no store remote can say who holds the lease or this store is no peer clone (exit 1); the others exit 1.
- `hosts`, `headroom`, `stats`, `starved` and `row-state` run on the holder when called elsewhere (`holder_hop`); a hop ssh cannot make exits 2 with an `unreadable:` line. `hosts` and `headroom` answer from the last pass's snapshot (`hosts.json`, `headroom.json`) while it is under `DISPATCH_KEPT_MIN` old.
- `headroom --live` judges the room now, counting no per-item hold of the last pass, so its count is an upper bound.
- `fleet-dispatch hosts` lists each worker, then the lease holder with its kit, harnesses, missing checkouts and room. `hosts --live` first prints who holds the lease on each remote, and last an `unplaceable:` line for each project with queued items no worker can take, naming the missing clone (home-config `fleet_workers` `fleet_repos`, or the host's `fleet_repos_extra`) or the harness no worker runs. An item no worker takes waits `no checkout here`.

## The forms

- A queue item: `kblab item start <slug>` (`fleet-dispatch start --item <slug> [--model <m>]` to pick the model). It cuts a fresh worktree with `wt new --detach` and moves the item to `running/`.
- A board row (no `kblab item start` form, which takes only a queued item): `fleet-dispatch start --project <p> [--agent] --row <id> --brief <file> [--model <m>] [--now]`. Write the brief first: `/one-shot <task>`, then where the row is and how to record it done. `start` claims the row and promotes it to an item (slug and `from: board:<project>:<id>` from the row's id, priority from the row, high on a bare row) and starts it. Do not start the row yourself first: `start` refuses a row that is not open. A row not on the lane you named is found on the other board.
- A row with a gate not yet clear is refused. `--now`, when the human says start it now, takes a pending `#after/` as clear (the tag comes off), a parent with open children, and a row of a `#dispatch/off` project, each logged; an ask, rbw, hold or dead gate still refuses.
- Queue a row without starting it: `kblab dispatch promote --project <p> (--raw "<line>" | --row <id>)`; `--profile <x>` and `--agent` pass through. `--raw` is what the Board tab's Start runs and refuses a row whose line changed; `--row` is the line `kblab item add --row` prints when it refuses an add without `--running`. Either refuses a row already started.
- Hand promote: the human's own Start (the Board tab, or `start`/`promote` they run) passes the promote hold, logged `human start past the promote hold`. A session or runner promotes by hand only on the human's order (board-cleanup step 7a), and the hold stops it as it stops a pass.
- `promote --restart` (triage's retry of a red) also takes a started row whose own item closed cancelled, failed, or ok with no PR while no live item works it (`startrows.rs` `row_restart`); one whose item records a PR waits for the orphan pass.
- One conversation (no `kblab item start` form): `fleet-dispatch start --project <p> --server <server> --session <name> --cwd <dir> --resume <claude session id> [--item <slug>]`. With `--item` (a running or review item) the item records the new session, and `origin: resume` when a fleet start opened it, so it keeps its model pin. `--row` is refused, and an existing session name is refused unless `--window <name>` opens it as a window of that session. It reopens in the permission mode its transcript last shows.
- A start on a worker: `--host W`.

## Model and harness

- With no `--model`, a Claude start picks the model with `model-lane classify --floor <its worker's floor> --size <its #size/ tag>` on the item's headline, logs the run (here, and under the same id on the worker it starts on) and stamps `lane_run=<id>`; the close reports its outcome. A model-lane failure starts it on opus, unlogged. An explicit `--model` wins and logs nothing. The floor, and any harness, model, effort or role the item does not name itself, come from the worker of its stage in the factory definition (`~/.local/src/docs/factory.md` "How a worker is applied"); a definition that does not load refuses the start and names the fault. Why a floor: a dispatched session lands its own PR.
- Another harness: `--harness claude-lazer|lazer-reserve|opencode|codex` with a `--model` from `~/.config/agentctl/harnesses.json`, or `agent:` and `model:` on the item. Each harness names the source it spends (`source`), and a start asks `kblab acct room --source <name>`. A pinned start logs under model-lane lane `eval`. `~/.local/src/agent-queue/docs/harnesses.md` has the rest.
- Routing (`route_place` in `src/dispatch/route.rs`): a pass starts each item on the first of its model-lane candidates (`candidates` in `lanes.yaml`, in fit order, each fit ordered by its source's rank in `kblab acct room --json`) that has room and may take it. A harness runs only where its kit and login are (`fleet-dispatch hosts`); a pick placed where its harness cannot run moves to the roomiest worker that runs it.
- A harness takes only what its `capabilities` cover (the vocabulary is the map's top-level `capabilities`: `lane_sandbox`, `code_review`, and stack-bound ones such as `unity_gate`).
- A headless harness (`headless` in the map) takes no plan item and no excluded kind of work (`excluded` in fleet-bench's `matrix.json`: deploy, prod, secrets, release, store, Unity editor and play, live host ops; none at all while that file is unreadable). A routed item past the unattended tier ceiling stays on claude unless it is a red, which may go to a harness with `code_review`.
- An item pinned by `agent:` is its own one candidate; `routed: <harness>` marks a routed one, so a requeued item routes again. An item only claude may run is dropped unrouted while no account has room, counted in one `not routed: N queue items claude alone may run` line (`claude_only_skip`, `.local/src/fleet/src/dispatch/kickround.rs`).
- The source's own `reserve` and budget in `~/.config/claude-acct/sources` bound a non-Claude source.

## Session settings

- A queue item's claude start or resume drops the tools in `CLAUDE_AUTO_DROP_TOOLS` (`.local/src/fleet/src/core_cli/telemetry.rs`, default `Workflow,ScheduleWakeup,Artifact`) with `--disallowedTools`. A task that names one of them as a whole word, ultracode or `/loop` keeps every tool. Why: an unattended session almost never calls them and their schemas cost every turn.
- No start sets `CLAUDE_CODE_AUTO_COMPACT_WINDOW`: a dispatched session compacts at the `autoCompactWindow` of `.claude/settings.json`; only a session the human opens takes `.config/claude/hand-settings.json`. The window changes only on the human's word.
- `DISPATCH_SANDBOX_PROFILE` (empty is off) runs every claude start and resume under that lane sandbox profile (`~/.config/agentctl/sandbox/<name>.json`, `fleet-dispatch lane-sandbox` over `src/sandbox.rs`; `DISPATCH_SANDBOX_GH_TOKEN_FILE` is its GitHub token). A missing or malformed profile, or a non-claude harness, refuses the start and the item stays queued. Contract: agent-run `docs/contract.md` "Lane sandbox".

## After the start

- A dispatched session is an ordinary session: the `shepherd` buckets, nudges and escalations apply, and its `/one-shot` records done on its row with proof. If it needs the human it asks in its conversation, files it with `kblab ask add`, and stops.
- Before starting anything by hand, read `kblab hold list` and `fleet-pace`'s pace check as for any new work. A hand start is never refused and holds no run unit.
- Every start, reap and skip is an event on the chain record (`notes log --stage dispatch`); the pass's other lines go to `journalctl --user -t fleet-dispatch`.

## A world server died: `kblab dispatch restore`

- `fleet-dispatch record` runs every minute from `fleet-state.service` and keeps `~/.agent/dispatch/panes/<server>.json` for each world in `.config/tmux-servers/`: every pane's session, window name, cwd and Claude session id. When the server is gone or restarted it pages (`tmux <server> server died`) and renames the record `<server>.lost.json`; a later death merges into a `.lost.json` still there, so a rerun never brings back less.
- `kblab dispatch restore [server=<s>] [--dry-run]` runs `tmx ensure`, then reopens each conversation with `start --resume --window` in its old session. A claude conversation whose item is running gets `RESTORE_PROMPT` and carries on, in batches of the wake budget (`fleet-pace`, "Bulk wakes"); the rest wait on the record under the load hold `restore` until `fleet-restore.service` has room. One whose item waits, or the human's own, comes back at an empty prompt.
- Each reopened pane is tagged `@fleet_restored`, so its close timer runs on from its old quiet (fleet-states.md, the close flow).
- It skips a running conversation and one that wound down on purpose (a `.request` or `.fired` in `~/.agent/spin-down/`), and lists plain shells without reopening them. A missing folder is put back with `wt revive` first; one `wt` cannot put back is only listed.
- All reopened renames the record `<server>.restored.json`; a failure keeps it for a rerun. `--defer` (what `kblab fleet spin-up` runs at boot) writes the owed marker and starts `fleet-restore.service` without waiting; while that unit runs, no pass starts new work.
- Until restore consumes a lost record, reap reads none of its sessions as gone.
- On the lease holder both verbs also run on every other fleet worker as `<verb> --here`, since only a worker can read its own servers. A worker that does not answer keeps its record for next time.

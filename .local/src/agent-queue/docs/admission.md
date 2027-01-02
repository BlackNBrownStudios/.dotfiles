# Admission

What may go into the queue, what may go onto a board, and what pauses or exempts either. The code is `.local/src/fleet/src/queue/{add,addrun,admit,admission,tallies}.rs` (the queue side), `.local/lib/caller.sh` (the shell side of the caller test) and `.local/src/notes-cli/src/{gate,admission}.rs` and `project_tasks/{cause,intake,filing,continues}.rs` (the board side). The board it feeds is [board.md](board.md); the writer classes are in [doors.md](doors.md).

## Admission

Only the board fills the queue. An agent or a script files a board row; dispatch promotes it and starts it under the pace target, load and account room. There is no queue cap and no daily intake quota: every row that passes the intake gate below reaches its board.

- May add: `--running` (a session's record of its own work); the board's own pull, by who calls: kind `dispatch`, kind `land` (agent-land's merge-owed steps), or kind `human` with tool `fleet-dispatch` or tool agent-land; a queue item's landing of an open PR (`land_step`); a plan's phases (`add --plan`); and the human: kind `human` with no `--from` other than `human`.
- The caller is derived, never claimed: `agent-panel caller --json` reads the cgroup and the agent ancestor, and no variable a caller sets admits an add. A caller whose kind cannot be derived (kind `unknown`, as on a host with no `/proc`) is board-only. A headless Claude run (`claude -p`) is kind `machine` and never the human's hand.
- Goes to the board (exit 5, `why: board-only`): every other add. It writes no item, files or keeps a board row with its rank and whole brief in the row's `--detail`, prints `held <slug> -> <board>:<id>` (or `inboxed <slug> -> inbox` when the row waits in the outbox), and `fleet-dispatch fill` promotes it as slots open. The pinned test is `tests/integ/agent_queue/agent_queue_intake.bats`.
- A `--row` without `--running` queues nothing and exits 5 naming `kblab dispatch promote --row <id>`: promote is the only door for a board row.
- A `--from board:<project>:<id>` add with no pull leaves that row where it is and files no second row. `agent-voice send --to new:` and `kblab ask send --queue` read exit 5 as "its words wait on a board row".
- A gated add (one that waits on `#after/`, `#night` or another gate) goes to its row with `why: gated`, and exits 6 when notes refuses the row it would have filed.
- A `--plan` is no board add: from any caller it queues each open phase as an item, each later one held on the phase before it (`after:`), one session a phase, with no row for the whole plan. An add from a `board:` origin that is a plan's row (`add --plan --from board:<project>:<id>`) still queues the plan's chain.
- The human's `--want` starts the item at add unless its priority is normal or low (`starts_at_add`, `waits_turn`), and a human caller in an interactive Claude session starts it too. A headless run's `--want` is refused, and a dispatched session's follow-up goes to the outbox ([doors.md](doors.md)).
- Refused on a work machine (its notes profile is a `clients` one): every add but `--running`, `--dry-run` and `--check`. No dispatcher runs there and home runners never take work, so follow-ups go to the project's own tracker (`add_guard` in `queue/additem.rs`).
- `agent-queue admission [--json | --exemptions]` prints the runnable count, the adds sent to the board and the land steps let in, over 7 days (`HELD_DAYS`): JSON keys `runnable`, `boarded_7d`, `underway_7d`. `--exemptions` prints `admission.json` ("Exemptions are data" below) with each row on or off. Each add sent to the board, and each land step let in, appends one line to `admission.jsonl` in the store.

## The land step

A queue item's session files the landing of a PR that is still open as a land step, work under way rather than a new idea (`land_step` in `queue/admit.rs`).

- The subject starts with the word land (`land`, `Land`, not `landing`), and every PR it names is open: `--pr`, or `owner/repo#N` or a forge URL on the line. A bare `#N` names no repo and disqualifies the add.
- It is logged `why: under-way` and counted once per item as `underway_7d`. Admission row `aq-pull-land-step` carries it.
- Its story row carries origin `agent-queue`, which a paused board takes ("The pause" below).

## Exemptions are data

Every skip of the board-only rule and of the intake gate is a row of `admission.json`: `~/.config/agentctl/admission.json` in the private overlay, with a test copy in `tests/fixtures/admission/`. Both are read through `AGENT_ADMISSION_FILE`.

- A row has an id, layer, who, trigger, what it skips, why, an owner and `active`. The code asks for a row by id, and a row that is absent or `active: false` is no skip. With the file missing every row is off, so a missing table tightens intake and never loosens it.
- Queue ids are `aq-pull-*` (`queue/admission.rs`); board ids are `notes-gate-*`, `notes-pause-*`, `notes-continue`, `notes-cause-*`, `notes-admit-*` and `notes-plan-approved-epic` (`notes-cli/src/admission.rs`). The fixture holds who each row admits and why.
- `tests/unit/agent_queue/admission_table.bats` pins each id the code names to a row and the fixture's rows to the code. The `queue-doc` workflow runs it against the overlay's file.
- A new id's row lands in the overlay first: agent-land holds the public PR that names it until it does (`overlay_gate`, `land/gate/overlay.rs`). A retired id leaves the code and the fixture first.
- `tests/unit/agent_queue/agent_queue_admission.bats` pins the May add bullet above against the code's conditions: a new pull signal fails it until the bullet names it.

## The intake gate

On a gated project (`intake_gated` in the notes config; every board when absent, or `"*"`) a session's row enters the board only as critical work, a plan phase or the human's ask. Everything else is kept in `improvements.md` by `notes improve`. The code is `gate.rs`.

- A session's row, filed by the session itself while inbox-triage is off or by inbox-triage from its outbox line, needs one of: the human's `--want` on a human channel (a `#requested` the session typed is no ask); a `#why/` whose level in `priority-reasons.tsv` is urgent or high, other than `requested` and `quick-fault`; health work as `notes improve --check` judges it (which `notes improve` itself refuses with exit 3); or an epic. Rows `notes-gate-want`, `-why`, `-health` and `-epic` carry these.
- A follow-up whose `#from/<id>` names a row a plan filed, with the reason `epic-turn`, is that phase's session splitting it into passes, and is admitted as the phase was (`split_admits`, `notes-gate-split`). Its polish and a normal `fault` are still kept: such a fault is a phase of its plan (`kblab item plan --phase`) or an improvement.
- A verify pass's gap under its epic (`notes-gate-verify-gap`), the verify row of a landed epic (`notes-gate-verify-check`) and a plan's phase or story row by its carried origin (`notes-gate-hand-tool`) pass as work already on the board.
- The kind check comes first: an agent's CI, test, build, deploy or marketing row is refused whatever its reason. Only `--want`, a carried origin, a landed epic's verify row, a plan phase's pass, shepherd's shared-red row (`notes-gate-shared-red`) and release-cut's release PR row (`notes-gate-release-pr`) pass (`kind_refusal`).
- With `notes-gate-ask` on, a row held on an ask passes both the kind check and this gate (`gate/ask_gate.rs`): the ask is pending, or was answered with an option the row's `#ask/<id>/<option>` gate names. A bare `#ask/<id>` that is already answered does not pass.
- A new watch, check or view on the runtime is no fault: like a runner, it is admitted only when the human asks for it.
- A refusal exits 6 (`EXIT_GATED`) with nothing written. Its text carries `GATE_MARK`, which inbox-triage's `route.sh` reads to keep the line as an improvement, so change the words only with that reader.
- The gate refuses the human nothing: a person at a terminal, a `--want` on a human channel and a carried origin skip the fault test.

## The pause

A project can be paused for intake with notes projects `--intake <name> --set paused` (`--set open` reopens), or from the Projects tab. Its board then takes no new agent row from any writer of new work, and dispatch keeps working the rows already there (`pause_refusal`).

| What passes | Admission row |
| --- | --- |
| The human's `--want` on a human channel (`--want ask` and `--want outbox` are the fleet's own and pass nothing) | `notes-pause-want` |
| A person at a terminal: no claude ancestor, queue item or runner | `notes-pause-person` |
| Work under way: a follow-up of a queue item that is queued, running, in review or done today; a plan's phase; agent-queue's story row; a row `ptask split` writes while closing its parent | `notes-continue` |
| A fault happening now: a `#why/` at level urgent, not `quick-fault` or `requested` (a `#why/` at high still waits) | `notes-pause-urgent` |

- Every other writer exits 6 with nothing written and a refusal that names the pause. Inbox-triage leaves a paused board's line in its inbox until the board reopens.
- The verify row of a landed epic is held by a pause.
- Stopping intake everywhere is the inbox runners' `ENABLED`, not a pause.

## Machine rows and causes

A machine-filed board row carries `--cause <id>`, the stable key of the fault it reports, in the row's marker where no title edit reaches it (`<!-- id:<id> cause:<cause> origin:<writer> -->`).

- The board door refuses a cause or PR a live queue item owns: `agent-queue owner-check` exits 3 with the owning item's line, and every machine caller reads that as a no-op.
- The writer retires the row with notes ptask `retire --origin <writer> --keep <live causes>` once a complete read no longer sees the cause.
- The cause door enforces the first part (`cause_door`): a `ptask add` whose vouched `--origin` names a machine writer and carries no `--cause` exits 1 and writes nothing, so a writer nobody listed is caught too. `tests/ptask_writer.rs` in notes-cli tests it.
- Origins whose rows another record owns pass with none, each by a `notes-cause-*` or `notes-admit-landed` row: a plan's phases, agent-queue's story row, an ask's rows, project-stage-check's PASS closer, comms (critical mail the human closes) and agent-land's record row of a merged PR.
- A person, and a session whose `--origin` is not vouched, are no machine writer. Each writer's cause key is in [doors.md](doors.md).

## Where the intake ledger lives

Each host appends every agent-lane event on a board (`added`, `filed`, `dup`), each improvement kept, each turned-away proposal of an automated writer and each dispatch step to its intake ledger under `~/.agent/intake/<host>/` (one log a day, 8 local days kept: `KEEP_DAYS` in `notes-cli/src/intake_ledger.rs`). The store carries it (`intake` is one of store-sync's `--now` paths), and `notes log` and the daily note's Intake read the whole fleet's rows from it.

agent-queue `return` copies nothing to the row: the row already holds the brief, so a return un-starts the row and closes the item as returned.

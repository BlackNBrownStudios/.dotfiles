# The board and its inbox

How a want reaches a board row and how a row is owned until it becomes a queue item, as the code does it: `.local/src/fleet/src/dispatch/{rowstate_contract,rowstate,rowstate_group,routerows,sheet,inboxplan}.rs`, `.local/src/notes-cli/src/project_tasks/`, `.local/src/notes-cli/src/triage/` and `board_count` in agent-core.

## Inbox

The inbox is what waits for intake, and only that: the outbox (`notes outbox show`, the lines an automated writer's `notes ptask add` leaves when it exits 4, see [Outbox to board](#outbox-to-board)) plus each project sheet's `## Inbox` (what the human typed there, an outbox line routed to its project, `notes ptask <project> inbox`). Reports (`notes report add`) and captures (`notes inbox add`) are not the inbox.

Intake takes each line out. `inbox-triage` files it as a board row or a human sheet row, joins it to its twin (`dup`), drops it (`dropped`), or starts it as a queue item. [doors.md](doors.md) lists the ways in.

Switches (`~/.local/src/docs/settings.md`, Stage switches):

- `#inbox/off` on a project page keeps its `## Inbox` out of every sweep.
- `#intake/paused` on a board stops intake for new wants only. A follow-up of work under way passes it and never waits here ([admission.md](admission.md#the-pause)).

A size L or `#plan` line in a project `## Inbox` is a shaping line, which the board door refuses as one row. It does not wait for intake. Each pass `fleet-dispatch store inbox-plan-items --shape <ERE> --off <projects>` (`dispatch/inboxplan.rs`, run by `exits_pass` in `dispatch/pass.rs` right after route-rows, skipped while promote is held) queues it a one-phase plan:

- The plan is `~/.agent/plans/<project>/inbox-shape-<key>.md`, filed with `agent-queue add --plan --from auto:inbox-shape`. Its one phase is `P1`, size S.
- The item slug is `inbox-shape-<key>`, where key is 10 hex digits of a sha1 over the project and the line's words without its tags. A line whose `<slug>-p1` item exists, in any state, gets no second one, even after a tag is added.
- The session plans the line in S or M phases, queues that plan and takes the line off the Inbox (`ptask <project> inbox drop`).
- A person's own `#plan` line (no `#from/`, no `#go`) is left for `inbox-plan`, which holds it for their review.
- A project switched `inbox off`, or off dispatch, is not read. A refused add removes the plan file and retries next pass.

## Outbox to board

An automated writer's `notes ptask add` writes one `#from/` line to the outbox and exits 4 (`EXIT_INBOXED`), and `agent-queue` prints `inboxed <slug> -> inbox`. `inbox-triage` (`agents/inbox-triage.conf`) reads each line against the ten closest open rows (`SIMILAR_TOP`) and files it as a typed row, joins it to its twin or drops it with a reason. An `#ask` or `#investigate` line is answered into the notes inbox and never becomes a row.

On a gated board the line's row also passes the intake gate ([admission.md](admission.md#the-intake-gate) says which follow-ups it admits). A line the gate refuses (`ptask file` exits 6) is kept as an improvement. The person and the two intake runners never pass through the outbox; every other writer does. Admission to the queue is then the board's, see [admission.md](admission.md).

A blocker line files past the intake gate. It is a line whose `#from/<slug>` an open row is gated on (`agent-queue return <slug> --gate outbox/<slug>`). It files as a row even on an improvement or skip verdict (`blocker_of` in `triage/route.rs`):

- The row enters at `#high` with `#why/blocks-work`, or `#urgent` when the line said so. A line whose own reason is already urgent or high keeps it; only `requested` and `quick-fault` give way.
- Once it files, or a dup verdict joins it to a row, `agent-queue outbox-filed` moves the gated row to `#after/<id>` (the `outbox-filed` verb, [contract.md](contract.md)).

## Board

A project's agent board is the `#owner/agent` rows of its sheet (`notes ptask <project> --owner agent list`; the row format is in notes-cli's [board.md](../../notes-cli/docs/board.md)). A row becomes a queue item by dispatch, by a start by hand, or by a session recording its own work with `--running` ([admission.md](admission.md)). Each pass `fleet-dispatch route` (lease holder only; `--dry-run` to preview) runs `route_rows` over the row-state record and moves rows that have no owner (moves below). Dispatch then picks `ready` rows as room allows.

Groups (`agent_core::board_count`) sort every open row for the counts on the views, seven in all: next, planned, scheduled, stuck, unsorted, started, off. Each row carries one reason key that maps to a group:

| Group | Reasons |
| --- | --- |
| next | none or `queued` (started and queued), a ready row |
| planned | `ask`, `secret`, `held`, `signoff`, `yours`, `project` (waits on you); `row`, `pr`, `file`, `area`, `child`, `plan`, `hold`, `nightly`, `ci`, `outbox` (waits on a thing) |
| scheduled | `date` |
| stuck | `failed`, `judge`, `gate` (a gate that never clears), `unplanned`, `unlisted`, anything else |
| started | a row a live item names |
| off | `off` (its project is off) |
| unsorted | `unsorted` |

A row with several gates shows the first by precedence: `ask`, `secret` (`#rbw/`), `held` (`#hold/row-`, `#hold/human-`), `hold`, `row` (`#after/`), `pr`, `nightly`, `ci`, `outbox` (`KINDS` in `rowstate_group.rs`).

## Board contract

An open agent row is owned: something live will move it. Each open row has exactly one state, decided by one function, `Row::state` (`rowstate_contract.rs`), which `fleet-dispatch row-state` runs. Each state names the owner that moves it, and that owner must be live.

| State | Owner that moves it | Must be live |
| --- | --- | --- |
| started | its queue item and session | a live item (`queued/`, `running/`, `review/`) names the row in `row:` or `takes:` |
| ready | dispatch, when there is room | dispatch lists the row with no gate, off reason, judge skip, area hold or row ahead in its area |
| waits | the thing it waits on: a gate, a file another item is changing, a row ahead of it in its area | each gate can still clear; a file or area wait always is |
| shaping | the shaping item route starts, or the planner | the item; a `#plan` row while `inbox-plan` is on is the planner's |
| parent | its open child rows | at least one child (`#of/<id>`) is open |
| project off | the human, by starting the project | none; a row of an off project is owned by that choice |
| human | the human, or the decision sheet | the project is listed, its kind is on and it has a worker; a sheet row has an open sheet ask |
| skipped | `fleet-triage triage`, via route | the row is keyed and a skip rule maps to a move |
| story | the move `link` | an open item has an unlinked story row |
| none | nobody | never: dispatch lists its project but not the row, or an off reason no state maps |

- Order: the first fit wins, in the order started, not listed, waiting, unread, shaping, held, skipped, else ready. A row no live item names, with open child rows, reads parent. A row whose `#after/` target is not live, or that is in a cycle, is not live (`chain()`).
- Started: a live item names the row. If none does and the row reads `doing`, the row is "started with no live queue item", owned by reap, move `settle`, not live.
- Shaping covers `#plan`, and on a row that is not an epic, size L or XL and no brief. A judge skip by a plan rule, by a human rule whose capability is empty or not a `capabilities.md` key, or by `waits` with no gate it can wait on also shapes. A row that needs shaping and waits on an `#ask/` is human, since the answer decides it.
- Human covers an unlisted project, a kind turned off, no worker, a failed run held, a tier-3 row on the human-merge list (`DISPATCH_T3_SKIP`), and the `#ask`, `#rbw`, `#hold/row-` and `#hold/human-` gates. A failed run and a `#hold/row-<id>` have no ask, so they read unowned.
- Secret: a `#rbw/` row with no open ask naming the entry as a whole word, and no human-answered ask, goes to the decision sheet (rule `rbw`).
- A row in `waits` on a dead gate gets the `ungate` move: a `#after/` on a dropped or never-filed row or a cancelled item, a `#outbox/` line gone, or a `#pr/` closed unmerged. A row in `## Waiting` with a gate that never clears goes to the sheet via `stuck_move`.
- A judge skip maps to a move (`skip_moved`): rule `waits` gates on the first `owner/repo#N` (as `pr/...`) or the first other row id (as `after/<id>`), if the gate fits and the row exists, else shape; plan rules shape; a human rule with a capability key goes to the sheet; a non-key capability shapes with a recommended ask; `compliance` not agent-only with none goes to the sheet; a human rule naming no capability shapes; any other rule leaves the row skipped and unowned.

### Reading and moving rows

- `fleet-dispatch row-state --dry-run [--json]` prints "N of M open agent row(s) have no live owner" and `board_unowned_rows=N`. JSON carries `board_unowned_rows`, `counts`, `rows`, `waiting`. It needs `--dry-run` (else usage, exit 2). Exit 0 at none unowned, 1 above 0, 2 on a read failure.
- The record is `row-state.json` on the lease holder; notes-cli reads the holder's copy and treats one older than 3600 seconds as stale.
- `route_rows` (`routerows.rs`) makes six moves and posts no ask of its own per row: `shape`, `sheet`, `gate`, `ungate`, `link`, `settle`.
- `shape` promotes the row as a shaping item whose slug is the row id. It splits the row into S or M rows (`notes ptask split`), or rewrites it in place when an open row gates `#after/` on it.
- `ungate` drops a dead `#after/`, or gates on the rows that took over the work (`movedgates.rs`), swaps a dead `#outbox/<slug>` for open rows filed `#from/<slug>`, and removes a `#pr/` closed unmerged.
- `link` attaches an open item's unlinked story row. It replaces only a shape or sheet move.

### The decision sheet

- One approval ask (`SHEET_Q`) per board lists the rows that need a human. Options: `recs`, `start-all`, `sheet-all`. There is no leave option, and no ask fleet-dispatch posts offers drop; a drop is a named row, for example `gm-4 drop`, or `notes ptask drop`.
- Each line is gated `#ask/<sheet>/line`. Settling is per line (`sheet_pick`, `sheet_line` in `dispatch/reconcile.rs`): start retags `#ask/<sheet>`; sheet hands the row to the human (`hand_to_human`), with the capability from the line's `(sheet, capability: K)` or the answer key; drop runs `ptask drop --why`; an undecided line, a line named with another word, or a bare `#ask/<sheet>` on a multi-option answer rejoins the next sheet. No bulk option decides a key line; only its own word does.
- A cancelled sheet's rows join the next sheet. Rows of an off or unlisted project, a kind turned off or with no worker are on no sheet.

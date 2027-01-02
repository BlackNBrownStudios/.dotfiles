# The task feed

`kblab board show` prints one object covering every project in every profile: `{"today", "projects", "rows", "done", "totals", "inbox"}`. It is the one shape the board UIs read, and a view only: each call re-reads the sheets and writes nothing. A UI writes back through `ptask` (Writing back, below).

## Projects

A project is `{profile, project, dir, version, open, agent_open, inbox, tiers, automation}`.

- `inbox` is the lines waiting in its sheet's `## Inbox`.
- `agent_open` counts open agent-owned rows, waiting ones included: the tiers line's Open.
- `tiers` is the tiers line in words; the feed's own `tiers` is `totals`' line. notes formats it once and every surface shows those words.
- A project with no rows is still listed, so a UI can offer `add` on it.

## Rows

A row is one open task from a sheet's open version, or from `## Focus` of a profile's today note. Fields: `{profile, project, owner, version, state, priority, tier, requested, id, type, area, size, text, tags, marker, since, filed, sheet, line, raw, details, automation, untriaged, unbriefed, section, rank, due, release_due, parent, weight, closed, prs}`, plus the ones below.

| Field | Meaning |
|---|---|
| `owner` | `human` or `agent`: its `#owner/` tag, else the human; null on a focus row. Not in `tags` |
| `project` | null on a focus row: Focus belongs to the profile, and `notes focus` is its writer |
| `state` | `open` or `doing` (`[/]`) |
| `section` | `epics`, `now`, `next`, `backlog`, `done`, or `waiting` (never in `rows`); null on a focus row |
| `rank` | the sweep's order as one integer, smaller sooner, comparable across sheets: group by `section`, sort by `rank` |
| `due`, `release_due` | `#dueMMDD` as `YYYY-MM-DD`; the `Target:` day when the row is aimed at that version |
| `parent` | the id its `#of/` names |
| `weight` | its `#size/` weight (1 unsized), what a forecast sums |
| `closed`, `prs` | a closed row's `done:` day and the `pr:` tokens of its marker |
| `dup` | the id a dup close was folded into; null otherwise |
| `prio_why` | the slug of its `#why/`; not in `tags` |
| `unready` | on an open agent row the board door would refuse, one reason per rule it fails (`project_tasks::unready`, the door's own check); absent when ready. `kblab item where` reports it |
| `fault` | true when `rank` ranks it as a fault (`src/rank.rs` `FAULT_WHYS`); `fleet-dispatch` reads it |
| `priority` | `urgent`, `high`, `normal` or `low`. An untagged row reads `normal` with `untriaged: true`. An open epic's is its most urgent open row's; with none it is `empty`, ranked as `low` |
| `automation` | false on every row and project of a profile with `automation = false` |
| `tier`, `requested`, `version` | `#tier/N` (1 to 3), `#requested`, the open version |
| `target` | its own `#vX.Y.Z`, null when it ships with the sheet's `version` |
| `mode`, `go`, `ask` | `plan` for a `#plan` row; true for `#go`; true for an `#ask/<id>` gate (the id stays in `tags_cased`) |
| `id`, `type`, `area`, `size` | `id:<code>-<n>`; the split `type(area):` prefix (null when malformed); the size letter |
| `tags` | hashtags no other field carries |
| `marker` | the inner text of `<!-- ... -->` |
| `filed` | the day `ptask file` took it off an inbox; compare with the feed's `today` |
| `group` | an agent row's board group (Totals, below) |

No row carries a ticket id: a ticket is linked from the tracker, never copied into a row.

## Done and closed

- `done` holds closed rows, newest first, never a dropped one: each sheet's `### Done`. `--done-days N` widens it to every row closed in N days, rolled ones included.
- `closed_of` counts every closed row (sheets and every rolled note, never an epic or a dropped row) by the epic its `of/<id>` names, lower-cased.

## Totals and the inbox count

- `totals` carries `open`, `doing`, `human` and `agent`, the counts every Board number shows, and their splits (`Totals` in agent-core's `board_feed.rs`); `open == agent + human`. A row whose project is off or a draft, and an epic, are in no count.
- `totals.board` is the open agent row count every surface prints (`agent_core::board_count`): `open`, and from dispatch's `row-state.json`, `sorted` into `next`, `planned`, `scheduled`, `stuck`, `unsorted` (filed since that record, never counted as `next`) and `started`; all but `started` add up to it. `reasons` say why `planned` and `stuck` rows wait (`board_count::group_of`), `ends_on_you` how many of them end at something that waits on the human (what waits on them is counted once, by Home's Needs you), and `dates` which dated rows start first. `sorted` is null with a `why` when that record is unread or old.
- `inbox` is the one count of what waits on the human, `{total, outbox, sheets, projects, lines}`: the outbox's lines (deduped by text) plus every sheet's `## Inbox`. Captures and reports are not in it. `notes outbox show --json`, the daily page and fleet-bench's inbox WIP read this count (`src/waiting.rs`).

## Flags

| Flag | Adds or replaces |
|---|---|
| `--later` | adds `later`: open task rows aimed past their project's open version, both lanes, with `version` the release aimed at and no `release_due`. Absent without the flag |
| `--waiting` | adds `waiting`: every row in `## Waiting`, both lanes, `section` `waiting`. Absent without the flag |
| `--id <ID>` (repeatable) | prints `{today, rows}` with only those ids, from wherever each sits: open in any version, waiting, closed, dropped, rolled or frozen, live sheets first |
| `--dropped` | prints `{today, rows}` with every row closed undelivered (dropped or dup-closed), sheets and rolled notes, for a reader that holds no id |
| `--epics` | prints `{today, rows, done}` with only epic rows, open and done, no totals or tiers; much faster than the whole feed |
| `--done-days N` | widens `done` |
| `--version vX.Y.Z [--project N]` | not JSON: every row aimed at that release |

`notes inbox-triage --priority` reads `--later` and `--waiting`, so a row has its priority before its release opens or its gate clears.

## Writing back

A UI passes the row's `raw` back to `ptask --exact`, which acts only on the open row whose line is that, byte for byte. If anyone edited, ticked or dropped it since, nothing matches, nothing is written, and the exit code is 1, so the UI refreshes. That is why a UI writes by `raw` and not by id: the id names the row, not the version the UI showed. Two identical open lines on one sheet are refused too.

# The board

A project's sheet (`README.md`) is the queue: what the human asked for and what only they can do, plus the agents' own rows (`#owner/agent`). The full rules for working it are in the `notes-system` skill, "Project board". How a line becomes a row: [intake.md](intake.md). The JSON every board UI reads, and how a UI writes back: [feed.md](feed.md).

## The task row

Every sheet, in every project and both lanes, uses one row format. Projects differ only by registry data.

```
- [ ] fix(fleet-sessions): class a gh gate-wait shell as a gate wait #high #size/s #c1104 <!-- id:ar-142 -->
  Seen agent-10, run 41893820093: the row reads STALLED while its gate runs.
```

| Part | Required | Rule |
|---|---|---|
| `[ ]` `[/]` `[x]` | yes | open, doing (a queue item exists), closed |
| `type(area): title` | agent lane yes; human lane at triage | Types: `feat fix perf refactor docs test chore ci` for work, `release` for a timed build and store upload, `research design legal` for a doc the human reviews, `run decide check` for what only the human can do, `epic` for an outcome made of other rows (human sheet only). A bug is a `fix` row; its severity is its priority. The area is one lowercase kebab word. The title is imperative, at most 80 chars, and becomes the PR title |
| detail lines | no | indented two spaces: evidence, file:line, the human's words. They move with the row |
| priority | exactly one; none on an epic | `#urgent`, `#high`, `#normal` or `#low` (`~/.local/src/docs/priority.md`). An untagged row ranks as `#normal` but is untriaged; `notes inbox-triage --priority` gives it one. An epic ranks as its most urgent open row |
| reason | no | `#why/<slug>`, one slug of `~/.config/inbox-triage/rules/priority-reasons.tsv` (`NOTES_PRIORITY_REASONS` overrides). A slug belongs to one priority, so a mismatched, unknown or second reason is refused. An add bound for the outbox is refused the same way, to its writer; a mismatch already waiting there is filed by triage at the reason's priority. A new row naming a reason and no priority takes the reason's. `ptask add --why` and `ptask tag --why` write both; changing a reasoned row's priority needs a `--why` of the new level |
| created | stamped | `#cMMDD`, by `ptask add` |
| id | stamped | `id:<code>-<n>` in the marker. `code` is `trackers.<name>.code` (2-4 letters, unique). `n` is one past the highest id under the project dir and the high-water in `<project>/.ids`, so an id is never reused. A project with no code gets no id |
| cause | no | `cause:<id> origin:<writer>` in the marker, from `ptask add --cause` (below) |
| size | no | `#size/xs` and `#size/s` weigh 1, `#size/m` 3, `#size/l` 8 (needs a plan), `#size/xl` 21 (epics only). Unsized weighs 1 and is counted unsized. The scale is `epics::WEIGHTS`; the minutes are `~/.config/inbox-size/rubric.md` |
| parent | no | `#of/<id>`, in either lane; up to three levels (epic, story, subtask) |
| owner | no; none is the human | `#owner/human` or `#owner/agent`; identity ignores it, so an owner flip makes no twin. Reader: `agent_sheet::owner_of` |
| `#tier/N` `#vX.Y.Z` `#dueMMDD` | no | tier 1 to 3, the release it is aimed at, a due date |
| `#at/<YYYY-MM-DD>/<HHMM>` `#at/<HHMM>` | no | dispatch starts it no sooner (local time). Until then the feed's `held_until` carries it, the UIs show it `held`, and no total counts it. One reader, `src/at_gate.rs`. A date-only `#at/` holds nothing, so a write that adds one is refused |
| `#requested` | no | the human asked for it, and only the human drops it undelivered. A question for the human is an `agent-ask`, never a row |
| marker | on close | `<!-- ... -->` at the end: `pr:N`, a run id or URL, `unverified: <why>`, `dropped: <why>`, `dup:<id>` |

Task tags (the state tags above, plus `#agent`) go after the title; every other tag is a topic tag (`md::tag_kind`). `notes tags` lists both, and typing `#` in nvim under `~/.notes` offers them.

### Parents and epics

- A row another row names in `#of/` is a parent, read from both lanes and every `versions/` note. Only leaves count: a parent adds nothing to open, done or closed weight. An epic's percent is its leaves' done weight over their total, across versions.
- An untagged epic is in no version, so it neither holds up `--release` nor carries. A childless epic with a `#vX.Y.Z` counts at its own size there.
- `ptask add` and `file` link a typed leaf with no parent to its system's standing epic, `epic(<system>): <system> to standard` (the area must be one of `project-stage-check <name> --list`), filing that epic when missing. `ptask edit --link` does the same for an existing row.
- An open row never sits under a closed one: `add`, `file`, `tag --add of/<id>` and `reopen` put it under the nearest open row above, or unlinked, and say so.
- `ptask done` and `drop` refuse a row with open children unless `--children` settles them (Closing, below). Re-parent with `ptask tag <id> --remove of/<id> --add of/<other>`.

## Sheet layout

Every `ptask` write lays out `## Tasks` in sections; a heading shows only when it has rows, and a hand-moved row goes back to its place on the next write.

| Section | Rows |
|---|---|
| `### Epics` | open `epic(` rows (`ptask <name> epics`; `list` lists tasks), `#new` first, then by system order |
| `### Now` | `[/]` with `run:` in the marker: the queue item runs |
| `### Next up` | `[/]` with no `run:`: the item waits its turn |
| `### Backlog` | open `[ ]` rows with no queue item |
| `### Done`, under `---` | closed in the last `done_days` days, at most `done_max`, newest first |

- An older or dropped closed row rolls into `agent/versions/<open version>.md` under `## Sheet done rows`; `projects --release` freezes it.
- Rank within a section: due date (overdue, today, within 3 days), then priority, then a fault (a `fix(` row or a fault `#why/` of `priority-reasons.tsv`) before other rows of its priority, then `#requested`, then oldest `#c`. A row aimed at the `Target:` version takes the target day as its due date when sooner.
- To pull a row up, tag it `#urgent` or `#dueMMDD`; to move it to Next up, queue it.
- Sizes are `[sheet]` in config: `done_days = 7`, `done_max = 30`, `agent_board_days = 1`, `agent_board_floor = 3`, `sweep_grace_hours = 6`.
- The end-of-write sweep only moves rows, never a row's bytes, so a UI holding `raw` still finds it.

### Waiting

A row held by an `#after/`, `#at/` or `#ask/` gate can wait in `## Waiting`, above `## Tasks`. It counts as open but is out of the work list: `board --json` `rows`, `ptask list` and the sweep read Tasks only, and `board --json --waiting` lists it.

- Every verb that finds a row finds it there too (Tasks first), `add` refuses its twin, and its children keep their epic open. `edit`, `owner`, `promote`, `demote`, `file --dup` and a relane change it in place; `move --project` keeps it waiting. `split` does not take it.
- `start`, `run`, `done` and `drop` move it to the top of Tasks first.
- `ptask <name> wait <id> [--unstart]` parks an open row (the caller judges its gates); `ptask <name> release <id>` moves it back. `agent-queue release-waiting` judges the gates each dispatch pass.
- A missing row: `kblab board show --id <id>` shows `"section": "waiting"`.

### The agent's rows

Every open agent row stays on the sheet, `#low`, size L and later releases included, and dispatch takes them by rank. A row whose project is off or a draft is counted nowhere until the project is on. No budget cuts the board: the sprint is the day's work (at least `agent_board_floor` rows), and dispatch's pace and load gate what starts.

`kblab board open`, `notes doctor`, the hub and agent-web show `Sprint O/C | Open N | Release epics E | Epic backlog B`: the open windows' rows still open over the rows they hold; the open agent rows (never an epic; `tests/fixtures/agent-board.tsv` pins it); the human sheet's feature epics aimed at a release, and not yet aimed.

## The brief

An open agent row a session may take carries a brief in its detail lines. A dispatched session starts from the title plus these.

| Key | Required | Rule |
|---|---|---|
| `goal:` | yes | the outcome in one line |
| `check:` | yes, 1 to 3 | a runnable pass/fail command or an observable state |
| `ctx:` | no | error text, repro, links, symbol names (not `file:line`, which goes stale) |
| `out:` | no | a non-goal or constraint |
| `approach:` | no | a hint |
| `src: inbox-plan <MMDD>` | machine drafts | marks a brief inbox-plan wrote |
| `was:`, `item:` | no | the human's original words; the queue item a story row names |

- Keep it short: the dispatch judge reads the first `DISPATCH_DETAIL_CHARS` (`fleet/src/dispatch_constants.rs`); a write over it warns. A session never rewrites its own row's `check:`; a wrong one is an ask.
- `notes doctor --projects` counts open agent rows with no `goal:` and `check:` as `no brief` (`shape::unbriefed_finding`); a write is never refused for it. Exempt: an epic, a red row triage filed (`check(watch)`, `check(alert)`, `fix(hold)`, `fix(logs)`, `fix(unit)`, a `flipped red` title), an ask row and a story row ending in `item: <slug>`. The same test, `shape::needs_brief`, is the feed's `unbriefed`, which `notes inbox-plan --backfill` selects on.

## Row verbs

Every verb is `notes ptask <name> [--owner agent] <verb>` (scripted: `kblab board write`); `--owner agent` acts on agent-owned rows. A `<query>` is words, the row's id (`ar-142`), or with `--exact` the whole raw line ([feed.md](feed.md), "Writing back"). A query hitting two open rows is refused with their ids. Every verb but `list` and `inbox` holds `<state dir>/ptask.lock`, so no two writers mint one id. Adding and filing: [intake.md](intake.md).

| I want to | Command |
|---|---|
| work a task | `start "<query>"` sets `[/]`; `run` adds `run:MMDD` (a queue item moved to running writes it); `start` on a running row is a requeue; `unstart` sets `[ ]`. None toggles: a second call prints `unchanged` |
| close it | `done "<query>" --proof pr:123`, or `--unverified "<why>"` |
| drop it | `drop "<query>" --why "<why>"`, or `--dup <id>`; the row stays, ticked, with the reason |
| aim it at another release | `move "<query>" --to vX.Y.Z`, `promote`, `demote`; an untagged epic is tagged by `move <id> --to <open version>` |
| move it to another project | `move "<query>" --project <other>`: details and nested rows go with it; open children need `--children <id>` or `--children drop`. A live queue item on it is re-pointed (`agent-queue rehome`) |
| tag it | `tag "<query>" --add=size/s --add=requested --remove=ai`; one size per row; an `after/` naming itself is refused |
| change its text | `edit "<query>" --append "<more>"` or `--text "<new>"`, keeping place, state, dates, priority, size, gate tags, reason and owner unless `--text` types new ones. Both refuse a line break. `--detail "<line>"` adds a detail. `--brief "<text>"` replaces the brief, refused when an open agent row ends unbriefed (unless `--allow-unbriefed`, for copying another record). `--was --text` is the triager's (below) |
| give it an owner | `owner <id> <human\|agent> [--detail LINE]...`: flips `#owner/` in place; to `agent` the row must pass the ready door; re-points a live queue item. Not intake, so no pause, sprint or twin check |
| split it | `split <id> --as "<row>" [--as ...] [--detail "<line>"]...` (below) |
| read one row, or the drops | `show <id>` from the sheet or `agent/versions/`; `dropped [--all] [--json]` as TSV `id, why, text` |
| undo a false close | `reopen <id> --why "<why>"`; an archived row moves back onto its sheet. reopening a landed queue item calls it |
| type some words | `propose -- "<text>"` prints the `type(area): title` row for them; writes nothing |
| parse rows in a script | `notes row parse` (TSV `type area title ok` per stdin line), `notes row types`, `notes row id`. Scripts and prompts call these instead of keeping their own regex |
| tidy a sheet | `sweep` rewrites tags (a closed release's tag goes, `#urgent` aimed later becomes `#high`, an epic's priority goes). `notes projects --sweep [--dry-run]` does every sheet; `notes sheet-sweep <path> [--stdin] [--layout-only]` one file (the nvim save) |
| see one release | `notes board --version vX.Y.Z [--project N]` (behind `kblab board open`): every row aimed at it, open then closed with PRs, plus frozen rows |

### Edits

- `edit --was --text "<row>"`: the text must be `type(area): title`. A title over 80 chars is cut at a word with the whole title on a `full:` line; the old words become a `was:` line; `#requested`, `#tier/N` and `#size/x` carry over unless the new text sets them. A rewrite to its own words writes nothing.
- `edit --text` never makes an `epic(`, and keeps the row's own `#of/` (another parent is `tag`'s job). `move --project` refuses an epic onto the agent board.

### Splitting

`split <id>` closes the open row as `dropped: split -> <ids>` and writes the `--as` rows in its place in one write. Each gets `#from/<id>` and the parent's `#of/` when it names none; later lines of an `--as` value are its brief, and `--detail` lines go under every row. One `--as` is a rewrite in place under a new id.

- When the parent's brief has a phase line (`Phase 9 of the plan <plan>`), each row gets `Phase <N> of the plan <plan>` from the `(P<N>)` in its title. A row with none, or sharing its `(P<N>)` with another row of the split, gets none. agent-land ticks a closed row's phase from that line.
- Every row must pass the ready door, the row grammar and the twin check, or nothing is written. It refuses an epic and a row with open children. The per-project pause passes it, and it records one `split` event.

### Rows keyed by cause

A writer that files rows for causes it watches (a red, a failing check) passes `ptask <name> --owner agent add --origin <writer> --cause <id> "<row>"`. Intake then treats an open row with that cause as the twin whatever its title.

- Each run, `retire --origin <writer> --keep <cause>...` closes that writer's open `[ ]` rows whose cause is no longer live, with `--proof <ref>` or `run:<writer>-<date>`. `--within <prefix>` narrows it; `--dry-run` prints what it would retire. Only the writer itself may retire.
- An older row gets its cause once with `edit <row> --cause <id> --origin <writer>`.
- Before such an add, `agent-queue owner-check` is asked about the cause, any `--pr <owner>/<repo>#<N>` and every row with the same cause. When another live item owns one, the add prints the queue's answer line on stdout, writes nothing and exits 3 (a twin prints nothing there).
- A vouched machine `--origin` with no `--cause` exits 1 (QUEUE.md "Admission"). A person, an unvouched origin and an origin whose rows another record owns (each a `notes-cause-*` row of `admission.json`) pass.

## Closing

Every close says how: `done --proof <ref>` for something checkable, `done --unverified "<why>"` when nothing can be checked, `drop --why` or `--dup <id>` for work that will not be delivered.

- An epic needs proof of its outcome; a PR alone is refused. A `#security` or `#prod-data` row needs `tag:<T>` beside its `pr:` or `commit:`, and T must contain the merge commit, since merged is not released.
- Over open children, `done` or `drop --why` takes `--children drop` (each open row under it closes with the same stamp; one a queue item runs is refused) or `--children <id>` (they move there). `drop --dup <id>` moves them under `<id>`. A child in another project blocks `done`, `drop`, `unfile` and `split` until it is moved or closed there.
- A parent that is not an epic closes itself when its last open child closes, done with `children: <ids>` or dropped when every child was, and so on up, across projects. It stays open when a live queue item holds it, a child elsewhere is open, it is `#requested`, it names a plan's open phases, or it is a red's row.
- A drop with `--why` takes `#after/<id>` off each waiter and names it on stderr; a `split` moves the gate onto the new rows. A `--dup` into work the gate reads as dead is refused.
- Nothing deletes a row: a dropped row stays `[x]` with its reason and leaves with the done rows.
- A row run as a session closes when `kblab land merge` lands its PR (`Task: <id>`), with `pr:N`. Closing an epic's last leaf files nothing; the epic waits for proof (`~/.local/src/docs/lifecycle.md`, "Merged is not done").

## Doctor checks

`notes doctor --projects` writes nothing and prints one line per finding per sheet:

- a priority word no reader knows (`#medium`, `#p0`-`#p3`), two priorities, a retired tag, a `since:` stamp, a tier outside 1 to 3, a done agent row with no proof marker, a `#pts/` tag;
- open rows with a priority and no `#why/`, and untriaged rows;
- an `#of/` naming no row, an open row under a closed parent, an epic with a parent, a loop, a tree deeper than three;
- on the agent board: an `epic(` row, `#size/xl` on a non-epic, rows not in `type(area): title` form, titles over 80, rows with no id, and `no brief`;
- open rows reaching no epic, human rows with no `capability: <key>` line (`~/.local/src/docs/capabilities.md`), a bad or second `#owner/`, and an `owners:` count while any row names none;
- an epic with no open row, and a malformed `Target:` line.

`notes doctor --projects --untyped` lists each untyped open agent row with a proposed row, for one human review; `ptask <name> --owner agent edit --was --text "<row>" -- <id>` applies one.

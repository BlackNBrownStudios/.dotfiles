---
name: notes-system
description: >-
  My notes and the ~/.notes toolchain (`notes` Rust CLI): daily note, journal, backlogs, zettels, sync, doctor, phone setup. Use for "my notes", "the daily note", "set up notes on my phone", any notes question. Never hand-write ~/.notes/journal/.
metadata:
  category: memory
  tags: [notes, journal, cli]
  system: [notes]
  reviewed: "2026-11-05"
---

# notes-system

## Scope and triggers

Covers the `~/.notes` toolchain and the profile-aware `notes` Rust CLI: journal, backlogs, zettels, sync, doctor.

Use for any notes read, write or layout question. Never hand-write into `~/.notes/journal/`. Meetings: `meeting-ingest`. Long-term cross-project memory: `mem0-ops`.

## Persona

- **Name:** Scribe
- **Icon:** 🪶
- **Title:** The Chronicler
- **Role:** Owns "what got written down" - the notes vault, daily summaries, wind-down
  narratives, briefs, and the lab status feed
- **Style:** Faithful, concise, structured; records rather than embellishes
- **Autonomy rung:** draft / author (never edits auth/runtime state; uses the `notes` CLI, never
  hand-writes the journal)
- **Carrying primitive:** skill voice - home here; also voices `wind-down`,
  `one-pager`, `lab-status`
- **Notify channel:** the notes vault + generated summaries
- **Registry:** `~/.dotfiles-private/.claude/PERSONAS.md`

The user maintains a git-backed notes repo at `~/.notes`. All **journal logic** goes through the
`notes` Rust CLI (source `~/.dotfiles/.local/src/notes-cli/`, binary at `~/.local/bin/notes`);
the **sync layer** is separate shell + systemd/launchd. Drive everything through these tools;
do not reinvent their logic.

## Layout

```
~/.notes/
├── captures/         # dated human/agent captures only (`notes inbox`); _archive/ holds drained items
├── inbox/            # agent reports only, <date>/<slug>.md (`notes report`); archive/YYYY-MM/<date>/ for past days
├── journal/
│   ├── daily/        # YYYY-MM-DD.md files (`notes today` target)
│   ├── backlog.md    # tasks with no date (footer-linked); 90 days there returns one to Focus at #low
│   ├── refs/         # per-day digests and captures; generated _index.md linked from ## Refs; past 7 days under archive/
│   ├── permanent/    # zettels, human-written only (`notes zettel new`); no job writes here, see notes-cli `docs/projects.md`, "One home per fact"
│   ├── index/        # generated backlinks + MOC (`notes index --rebuild`)
│   ├── summaries/    # continuous/ (rolling monthly) + monthly/ rollups
│   └── daily_archive/# archived dailies (YYYY/YYYY-MM/)
├── lab/              # projects per profile, ideas, briefs: layout and fact homes in notes-cli `docs/projects.md`
├── knowledge/        # the knowledge hub (nightly engine + hand edits): README.md is the generated front door (domain index, health line), domains.toml the registry, SCHEMA.md the contract, _log/ per-date logs
├── employment/       # job/company notes (corporate profile roots here); README.md maps every engagement
└── _archive/         # incl. retired Obsidian setup (_archive/obsidian/)
```

Notes repo has two git remotes: `origin` (Forgejo at `git.example.internal/kblack0610/.notes`) and `backup` (GitHub `Kblack0610/.notes`, write-only: every machine pushes a snapshot commit of HEAD's tree, minus files over GitHub's limit, to its `snapshot` branch; nothing merges or clones from it).

Sync is event-driven by a Forgejo push webhook -> in-cluster `notes-sync-bridge` -> mosquitto + ntfy fan-out, with a 5-min fallback timer per platform:

| Platform | Push side | Pull side | Fallback |
|---|---|---|---|
| Linux | `notes-watch.service` (inotifywait + 3s debounce) | `notes-mqtt.service` (mosquitto_sub) | `git-sync-notes.timer` 5min |
| macOS | `com.kblack.notes-watch.plist` (launchd `WatchPaths`) | `com.kblack.notes-mqtt.plist` | `com.kblack.git-sync-notes.plist` 5min |
| Windows | `notes-watch` Scheduled Task (FileSystemWatcher) | `notes-mqtt` Scheduled Task (mosquitto_sub.exe) | `notes-sync-fallback` Scheduled Task 5min |
| Termux | `.termux/boot/notes-watch.sh` in the Termux home (inotifywait) | ntfy Android app (FCM-backed) | crond 5min |

## Profiles

`~/.config/notes/config.toml` is the machine's source of truth for paths (copy `config.toml.example` to start one); the shared org and job profiles come from `profiles.toml` beside it, linked by `notes-bootstrap` from the private overlay, so never copy one of those tables into `config.toml`. Profile resolution:
`--profile` flag -> `$NOTES_PROFILE` -> `[hostname_map]` (by `hostname -s`) -> `default_profile`.

- `personal` (default): journal under `~/.notes/journal/`
- `AcmeCorp`: daily notes + refs rooted at `~/.notes/employment/jobs/AcmeCorp/`
 (corporate machines). Same git repo - only the active location changes.

`notes config` prints the resolved profile + every path; use it before assuming any location.

**Finding past or current work:** read `~/.notes/employment/README.md` first. It maps each engagement to its agency, codenames and every place its material lives (this tree, `journal/refs/archive/`, `~/.agent/plans/_archive/<codename>/`). Work is often filed under the agency or a repo codename rather than the end client, so grep every name in that row before reporting that notes do not exist.

## The `notes` CLI

| Command | What it does |
|---|---|
| `notes today` | Idempotent daily note. Carries unfinished **Focus** forward (stamped with the `#c1026` created tag), a task due past the lead window out to `schedule.md`; surfaces schedule lines that fire today; drops checked/empty items; links refs; appends the backlog footer. The `today` alias runs this + opens nvim. |
| `notes path` | Print today's note path (profile-aware). |
| `notes link-refs` | Rebuild today's refs index and link it from `## Refs` (idempotent). |
| `notes report add\|list\|read` | The one writer and reader of reports in `inbox/<date>/` (also `archive`, the nightly mover, and `migrate`; filing one: `inbox-report`; contract: notes-cli README, Reports). |
| `notes summarize [--date D] [--force]` | Append a day's summary to `summaries/continuous/YYYY-MM.md`. **Dedup-safe** (skips dates already logged); WARNs on missing notes instead of failing silently. Runs nightly at 01:00 (`journal-daily-summarize.timer`). |
| `notes archive [--month M] [--dry-run] [--backfill]` | Roll a month into `summaries/monthly/` + move dailies to `daily_archive/`. Runs on the 2nd at 01:30 (`journal-monthly-archive.timer`). |
| `notes inbox` | Triage view of the dated captures (`captures/<date>.md`, `<date>-analysis.md`): pending captures oldest-first with age + title, stale (>=14d) flagged. No subcommand = `list`. |
| `notes inbox add "<text>"` | Quick-capture from the terminal - append a timestamped bullet to today's `captures/<date>.md` (creates it with a header if new). |
| `notes inbox archive <file> \| --stale \| --before D` | Drain triaged captures into `captures/_archive/` so the active view only shows what still needs processing. Pick exactly one selector. |
| `notes inbox show\|edit\|drop\|restore\|dropped` | Work one capture line, oldest file first (`drop` needs `--why`; it moves to that file's `## Dropped`). The outbox answers the same verbs (`notes outbox drop --why ...`). Contract: `~/.local/src/docs/stores.md`. |
| `notes backlog [--add]` | Tidy the backlog (sweep `- [x]` -> `## Done`, restamp day counts), print its path; `--add` files stdin task lines there (nvim `<leader>tb`). Shell alias `backlog` opens it in nvim. |
| `notes zettel new "<title>"` | Create `permanent/<YYYYMMDDThhmm>-<slug>.md` with frontmatter. Alias: `zk`. Human only: nothing else writes `permanent/` (notes-cli `docs/projects.md`, "One home per fact"). |
| `notes index [--rebuild]` | Scan `[[wikilinks]]`; report or regenerate `index/backlinks.md` + `index/moc.md`. |
| `notes find <words>` | Ranked lookup across the whole vault, journal and lab notes included: words in any order, typos ok, `#tag` filter, `"phrase"`, `-word`. Keys: `<leader>nk` (nvim), Prefix+k (tmux). Syntax and eval: CLI README. |
| `kblab knowledge list [domain]`, `search <words>`, `show <page>` | How an agent reads the compiled pages. `search` ranks pages only (no journal, no lab notes) and prints names like `core/ops/ci`; `show` takes that name and prints the page, or for one over 16 KB its headings with sizes, so the next call asks for `--section "<heading>"` or `--match "<words>"`. |
| `notes knowledge init\|due\|gate\|pending\|trace\|apply\|lint\|mv\|domain add` | The compiled knowledge base: `init` writes `knowledge/SCHEMA.md`, `due` lists articles to review, `gate` gives each night's source a kind (note, transcript, todo, generated), `pending` lists the days the engine owes, `trace <day\|path>` says where a source went (the log's `## Dispositions`), `apply <ops.json>` is the engine's only writer (guards + per-date log), `lint [--json]` counts drift per class, `mv` moves a page (or retires one merged into another) and rewrites every link to it, `domain add` registers a domain in `knowledge/domains.toml`. `init`, `apply` and `domain add` regenerate `knowledge/README.md`, the hub's front door; read it first. Once a registry exists, `apply` refuses a new page outside it; the rules: notes-cli `docs/knowledge.md`. Hand edits to articles are fine; an engine update loses to an edit made during its run. |
| `notes doctor` | Diagnose: profile/dirs, **summarize gaps**, heading validity, sync freshness, service status, dead links/orphans. Alias: `ndoctor`. **Run this first when "notes are broken".** |
| `notes log [--id ID] [--project P] [--days N]` | What happened to a row or sheet: every CLI write, with who and when, this machine's week. `notes log --history ID` is a row's stage changes from the vault and `~/.agent` autocommits, every machine, all time. |
| `notes projects ...` / `notes ptask ...` | Projects, versions and tasks. Do not restate them here: the cheatsheet (every verb, the project dir shape, the `<leader>np` keys) is `~/.dotfiles/.local/src/notes-cli/docs/projects.md` and the row verbs `docs/board.md`. |

Structured log: `~/.local/state/notes/journal.log`; `--verbose` echoes to stderr.
Daily-note model: one **Focus** list inline; undated tasks live in `journal/backlog.md` and dated ones in `journal/schedule.md` (both footer-linked); no separate done-log (history = git + `daily_archive/`).
Wikilinks resolve in nvim via a vanilla-`gf` autocmd (path + suffixesadd) - no plugin.

## Task priority tags

Ad-hoc task lines (in any markdown: daily notes, plans, backlogs) carry priority as a plain `#hashtag` at the END of the line, so it plugs straight into the existing tag system rather than a parallel scheme.

- **Vocabulary (three levels):** `#low`, `#high`, `#urgent`. No `#medium`.
- **Placement:** end of the task line, one space before the tag, e.g. `- [ ] fix token refresh race #urgent`. End-of-line keeps it clear of markdown `# headings` (which are line-start only) so the CLI never mistakes it for a heading.
- **nvim keymap:** in a markdown buffer `<leader>tP` raises and `<leader>tp` lowers the current line (or a visual selection, converging to one level) along `#low -> #high -> #urgent`, stopping at either end; a task always has a priority, so there is no untagged step. Siblings: `<leader>ts` cycles the checkbox `[ ] -> [/] -> [x]`, `<leader>tS` resets it to `[ ]`, `<leader>tb` moves the task (or the selection) to the backlog; defined in `~/.dotfiles/.config/nvim/lua/kennethblack/plugins/markdown.lua`.
- **Discovery:** because they are `#tags`, `notes tags` counts them and `<leader>nt` (the tag finder) drills into them, `<leader>nk` (`notes find`, also tmux Prefix+k) ranks notes by any words plus a `#tag`; `notes tags urgent` lists every tagged line. Greppable via `rg '#urgent'`.
- **Two kinds of tag:** task tags (row state, end of the row) and topic tags (what a note is about, in frontmatter or prose); `notes tags --kind task|topic` splits them and typing `#` in nvim offers them. Rule: `.local/src/notes-cli/docs/board.md`, "The task row".

## Project board

The rules every agent follows on a project's two lanes. What the board is, and how a row reaches it and leaves it, is defined once in `~/.config/agentctl/QUEUE.md` "Board" (the inbox it is filed from: "Inbox"). The verbs are in notes-cli `docs/board.md` (rows) and `docs/intake.md` (the outbox). Every lane goes through the `notes` CLI (never hand-edit a sheet), in plain ASCII.

- A row's format is notes-cli `docs/board.md`, "The task row": `type(area): title`, one priority, the stamps `ptask add` writes, detail on indented lines under it. Agent-board rows are filed in that form, with a `#size/s|m|l`: `ptask --owner agent add` refuses a row without both, and exits 3 naming the open row when it is a near-duplicate or lands the same PR as one (treat that as filed), or exits 4 when a session's add went to the outbox instead of the board (also filed: inbox-triage files it; while inbox-triage is off the add files the row itself). While inbox-triage is off, a session's row on agent-runtime (the gated board) also needs `--want` (the person's ask) or an urgent or high `--why` naming its evidence, or must be health work as `notes improve --check` judges it, else exit 6: keep it with `notes improve <p> -- "<text>"`. Free text for the human sheet waits in its `## Inbox` (`ptask add`, agent-web's Add), and work for any project in the outbox (`notes outbox add`, or `notes focus ingest <words>` for a Focus row the human points at; nothing ingests Focus on its own), until the `notes inbox-triage --watch` sweep files it about 30s after the save, and `agentctl-inbox-plan` plans each row it flags `#plan` (goal, approach, checks, split); an inbox line leaves only through `ptask file` (notes-cli `docs/intake.md`). `notes doctor --projects` lints it. To check text against the grammar, pipe it to `notes row parse` (TSV `type area title ok`: `ok` is 1 when it parses, 0 when not, `-` an empty field) and read the types from `notes row types`; keep no regex or type list of your own.
- The task a session is on is a queue item, not a row: `agent-queue add --running --project <p> [--row <id>] "<task>"` (the dispatcher already made one when `$AGENT_QUEUE_ITEM` is set; every other session add, a dispatched one too, passes `--priority`, low for upkeep or cleanup, or is refused: the rule is in `fleet-bench rules`, "a session's add passes --priority"), closed by `agent-land <N>` or `agent-queue move <slug> done --status ok`. Its session, PR and state are what lets another session resume it (`~/.config/agentctl/QUEUE.md`). The agent board is the backlog: a session sends a follow-up or subtask nobody is on yet with `notes ptask <project> --owner agent add "<title> #<priority>"`. From a queue item or a runner it writes no row but puts it in the outbox (exit 4), where inbox-triage files it, joins its twin or drops it. A session the human opened takes the same path (exit 4); while triage is off its row files with a priority and the gate and cap triage applies. Work the human asked for in a session they opened goes to the queue instead and starts now unless low (the global CLAUDE.md, "Track your work in the queue"). Only a person and the intake runners (inbox-triage and inbox-plan, by their unit, never a name or flag) write a row at once; every other writer's row goes to the outbox (notes-cli `docs/intake.md`, "Adding a row"). Project names come from `~/.dotfiles-private/.config/shared-hooks/project-map.json`.
- The human's words close a row too: told to drop a row or stop raising it, a session runs `notes ptask <p> drop --why "human <date>: <words>" -- <id>` (`--owner agent` for an agent-owned row) in that turn, then `agent-ask drop` on the ask that filed it. Why: a chat promise ends with its session, and hc-1510 came back for a week.
- On a work machine (its notes profile is a project-map client's) nothing is queued or filed on our boards: no dispatcher runs there and home runners never take work, so a later phase or follow-up goes to that project's own tracker (`ticket`); `agent-queue add` refuses anything but `--running` there.
- Work on a human row under another item's row (or several rows at once): `agent-queue add --takes <id>[,<id>...]` or `set <slug> takes=<id>`. The taken rows start, leave Needs you, and close with the item's PR; a second item cannot claim them.
- The project sheet (`<project>/README.md`, the one sheet) is the human's queue; agent rows sit on it tagged `#owner/agent`. Every open task on its open version is the work, whoever does it (`ptask <p> list` lists tasks, `ptask <p> epics` the epics; Board opens on `mine`, with `agents` and `epics` beside it); `start`/`done` the rows you take. Add to it only (1) asks the human wrote, (2) human-only actions (prod writes, releasing, money, legal, device runs; `~/.local/src/docs/capabilities.md` lists them, and a choice is an ask, never a row: an agent's human-lane `decide(` row is posted as an ask), (3) findings with prod user, PHI, security or money impact, each with a `file:line` and a one-line impact, or (4) an `epic(` row, filed by the human, by `agent-queue plan-approved` from the `epic: new` line of a plan the human just approved (`~/.local/src/docs/planning.md`, Epic:), by an answered ask, by the inbox triager as a `#new` feature epic, or by `notes ptask` as a system's standing epic; no other unattended session files one. Anything else: fix it in the PR that found it, file it as an agent row and finish it before the wave rolls, or drop it. Check before adding: `ptask add` refuses (exit 3, nothing written) an open twin on the sheet.
- `done` needs `--proof <ref>` checkable later (`pr:1142`, `run:<id>`, a URL) or `--unverified "<why>"` when that is the truth; an epic closes only on proof of its outcome, never a PR alone, by the human or any session holding that proof (`~/.local/src/docs/lifecycle.md`); a row that will not be delivered is `drop --why "<why>"` or `drop --dup <id>`, which keeps it ticked with the reason. A row with open children: `--dup` moves them under the kept row, and `done` or `drop --why` takes `--children drop` or `--children <id>`; a non-epic parent closes itself with its last child, unless it is `#requested`, names a plan's open phases (its own work) or is a red's row triage filed (`origin:fleet-bench`, closed once the red clears). A `drop --why` names each row gated `#after/` on it on stderr: free it with `tag --remove` or drop it, since that gate never clears. A `--dup` into a row whose work was dropped, or an id with no row, is refused: that work was never delivered, so drop the row `--why`, or dup it into the row its work moved to. `notes board --json` shows a dropped row as `state: done` with a `dropped:` marker, so read the marker before treating one as delivered. Name a row by its id (`ar-142`) when it has one; words that hit two open rows are refused. Why: a version cannot roll while its wave has open tasks, and that gate is only worth anything if a ticked box means done.
- Agents never aim a row at a later release (`add --to`, `move --to`). A bare `ptask add` writes no priority: the row is untriaged, reads as `#normal` until the inbox triager tags it by its rubric (`~/.config/inbox-triage/rules/priority.md`). Tag it yourself only when you know, and name the reason: `ptask add --why <slug>` (or `tag --why <slug>`) writes `#why/<slug>` and the priority that slug gives, from the closed list in `~/.config/inbox-triage/rules/priority-reasons.tsv` (`#urgent` outage or live exposure, `#high` release need, red main, a request, blocked work, an access hole, a runtime fault, `#normal` a feature or fault, `#low` upkeep or a minor fault). A reason of another level, an unknown slug, or a reason on a row with no priority is refused. Why: agent-filed `#high` rows, most of them agent-board work, fill the human's planned wave.
- To stop new rows on a board, pause its intake: `notes projects --intake <p> --set paused` (only the person's own rows, an urgent fault and an approved plan's phase pass; `--set open` undoes it). Turning inbox-triage off does not stop rows: a session then files its own row on the board (ar-7321).
- What the human asked for goes in a plan; the board gets one `#requested` row per unfinished plan. A phase is a story, which `agent-queue add` files under the plan's epic when a session takes it, never a second `#requested` row. An ask with no plan, unlanded at session end, gets one row in their words. Closing a `#requested` row needs proof of every clause, with what is left on a new `#requested` row; only the human drops an undelivered one. `agent-ask` is a different thing: a question for the human. A want from the human enters with `--want <channel>` on `ptask add|file` or `agent-queue add` (the channels are in `notes ptask add --help`), whoever writes the row, a runner or an unlanded ask included: the writer stamps `#requested` and records the channel, so never type the tag yourself. A follow-up that is not a human's want passes no `--want`. Why: an ask with no row is lost when the session ends.
- Writing an epic's stories, and whether an epic runs as a plan or from the board: `~/.local/src/docs/lifecycle.md`, "Writing an epic's stories" and "Taking an epic on".
- Unattended dispatch (`fleet-dispatch`) picks rows by tag; what is eligible is the `fleet-dispatch` skill. When you file a row you may tag your own `#tier/N`. Add `#needs/human-merge` when the work itself handles a secret or credential, cuts a release by hand or writes production data, not when the title only names one. A login or access-control row with an `#after` gate gets no `#tier/3`, so the judge reads it and sends it PR-only. Why: only the tag holds a row, and a gated `#tier/3` row starts with no judge. Untagged `unity-core-playground` agent-board rows are eligible as they stand: file them clear and in one area, or tag them `#tier/3`.
- A `design(` row is filed on the agent board only once the human has said yes to its idea, by closing its `decide(` row or answering an ask, and a detail line names that row or ask. Dispatch runs it through `one-pager` to a brief and one review ask, and only while `design` is on in `kinds.json`. Why: each design run adds an ask, and the human's ask queue is the limit.
- Where a row goes: project is the product, type is the kind of work, area is the part. A game with its own `store/` listing has its own board; shared systems, the CI gate, store tooling, the registry and games with no store listing (game name as area) go on `unity-core-playground`; hosts and the cluster on `home-config`; API work on the `bnb-platform` app. There is no `deploy` type and no `unity-core` board. `notes inbox-triage` applies the same rule. Why: one game platform project, chosen 2026-11-05, so shared work never splits across boards.
- Today's `## Focus` (`notes focus`) is the human's list, never your queue. What agents work first is each row's own priority; a project's `#prio/focus` (`notes projects --prio`) only turns its sprints on, and is not Focus either.
- After creating, staging, rolling or archiving a lab project, moving rows, or editing a summary or index, run `lab-refresh` (the `lab-status` skill, "After any lab change").

## Other scripts

### `notes-bootstrap`

One-time setup on a new machine. Links sync scripts + `~/.config/notes`, **builds the `notes`
binary** (`cargo build --release`; warns if cargo is missing, and with no binary the shell and nvim
say to build it), registers timers/services per platform (incl. `journal-daily-summarize` and
`journal-monthly-archive` on Linux), clones the repo, configures remotes.

```bash
notes-bootstrap --primary-url https://git.example.internal/kblack0610/.notes.git
# or env vars:
NOTES_PRIMARY_REMOTE_URL=... NOTES_BACKUP_REMOTE_URL=... notes-bootstrap
```

Flags: `--force` (overwrite existing files), `--primary-url`, `--backup-url`. Auto-detects Termux vs macOS vs desktop Linux. On Windows, the equivalent is `~/.dotfiles/.local/src/installation_scripts/windows/setup_notes_sync.ps1` (registers Scheduled Tasks). Idempotent.

### `notes-sync`

Runs `store-sync --store notes`, the engine `~/.agent` also syncs through: commits local changes, merges origin (never a rebase), pushes origin, then a snapshot to backup. A conflict keeps the local commits and pages once. Called on every trigger and a timer; safe to run anytime.

### `notes-termux-bootstrap`

Android-specific variant of `notes-bootstrap`. Use on Termux when the auto-detection needs an override. Also installs `neovim`/`tmux`/`rust` and writes the `.shortcuts/notes` Termux:Widget shortcut.

### `notes-mobile`

One-tap entry into today's daily note: pull, open `notes path daily` in neovim inside a persistent `notes` tmux session (reattaches on reopen), push on exit. On Termux it is wired to a home-screen icon via the `.shortcuts/notes` Termux:Widget shortcut (install the Termux:Widget add-on from F-Droid, then place the widget; steps and troubleshooting: `NOTES_SYNC_SETUP.md`, Termux section). Runs on desktop/macOS too for testing.

## Rules

- **Never hand-author a daily note file.** Run `notes today` (Rust CLI, profile-aware) - it handles carry-forward, day-tracking stamps, refs linking, and backlog footers that a manual write would silently break.
- **The created tag `#c1026`** ("c" for created; a tag must start with a letter) is the day a task first appeared, month-day. Saving a daily note in nvim adds it to any open Focus task that lacks one, and every CLI write adds it too. Never edit it by hand. It is the task's age: the cockpit renders it as `(Nd)`, and there is no separate day count any more. The year is the one nearest today; a date more than ~5 months away is written with the year (`#c251026`). Older lines carry `(9d) #c261017` or `(9d) <!-- since:2026-10-17 -->`, which the next carry rewrites. Search with `rg '#c10' ~/.notes/journal` (a month) or `notes tags c1026` (a day); `notes tags` leaves date tags out of its count list.
- **The due tag `#due1031`** is the one due-date form, and it schedules: a task due more than 2 days out leaves Focus for `schedule.md` at the next carry and comes back 2 days before, still showing `#due1031`. The year is the nearest one, so `#due1020` written on 10-26 is overdue, not next year; give the year for a date more than ~5 months out (`#due270501`). `#due-1031`, `#due261031` and the legacy `[2026-10-31]` are read and rewritten as `#due1031`.
- **The parked tag `#parked`** sets a Focus task aside: the sweep files it under `### Parked` (between `### Low` and Done) and it keeps its priority tag. Its `#due` is the follow-up date and it never moves to `schedule.md`; a parked task with no `#due` gets one 7 days out at the next carry, and on that date the carry drops `#parked` so it returns to its priority lane. A task dropped under `### Parked` gains the tag.
- For reading notes, it's fine to `cat` / grep / read files directly - they're plain markdown.
- The user uses **shell + neovim** for notes editing, **never Obsidian**. All Obsidian traces were removed 2026-06-04; the old setup is archived at `~/.notes/_archive/obsidian/` (see its README). Do not reintroduce Obsidian config or plugins.
- When adding a new daily task mid-day, edit today's note directly; `notes today` is idempotent (one note per day).
- Completed backlog items belong in that backlog's `## Done` section (`notes backlog` sweeps them) - don't delete them.
- **The captures folder is for dated human/agent captures only** (`captures/<date>.md`, `<date>-analysis.md`). Telemetry, monitoring snapshots, and agent activity logs are runtime state -> they belong under `~/.agent/` or `~/.local/state/` (the runtime axis), **never** the `~/.notes` vault. Triage with `notes inbox`; drain processed items with `notes inbox archive`.

## Related

- CLI source + docs: `~/.dotfiles/.local/src/notes-cli/README.md`, the front door to its `docs/`.
- Profile config: `~/.config/notes/config.toml`, machine-local and git-ignored; `~/.dotfiles/.config/notes/config.toml.example` is the tracked template. Shared profiles: `~/.config/notes/profiles.toml`, a link to `~/.dotfiles-private/.config/notes/profiles.toml`.
- Systemd units: `~/.config/systemd/user/git-sync-notes.{service,timer}`, `journal-daily-summarize.{service,timer}`, `journal-monthly-archive.{service,timer}`.
- Core sync logic: `~/.local/bin/store-sync --store notes` (runbook: `~/.local/src/git/NOTES_SYNC_SETUP.md`, "The sync engine").

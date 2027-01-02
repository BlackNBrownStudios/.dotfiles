# notes

One profile-aware Rust binary that owns the journal, zettelkasten, project-board and knowledge logic of the `~/.notes` vault. It only reads and writes note files. The git and MQTT sync layer is separate (shell plus systemd or launchd). Days go through `agent_core::day` and moments in time through jiff (`moment.rs` owns the RFC 3339 text a stamp carries), so it behaves the same on macOS and Linux.

| Reader | Doc |
|---|---|
| Setting up or finding a project, the lab tree, which file holds which fact | [docs/projects.md](docs/projects.md) |
| Filing, working and closing rows: sheet layout, the task row, the brief | [docs/board.md](docs/board.md) |
| How a line in the outbox or an inbox becomes a row, and how to trace it | [docs/intake.md](docs/intake.md) |
| Building a board UI on `notes board --json` | [docs/feed.md](docs/feed.md) |
| The knowledge hub and its nightly engine | [docs/knowledge.md](docs/knowledge.md) |

## Install

```sh
notes-bootstrap --build-only
```

It runs `cargo build --release`, copies the binary to `~/.local/lib/notes/notes` and links `~/.local/bin/notes` there. A plain `cargo build` deploys nothing, so a branch build never changes the `notes` on PATH. Where this install exists, `dotfiles-autopull` runs it after every landing; elsewhere run it by hand from the main checkout. With no binary built, the `today` alias says to run it.

## Configuration

`~/.config/notes/config.toml` is machine-local and git-ignored; `~/.dotfiles/.config/notes/config.toml.example` is the tracked template. The binary also tries `$NOTES_CONFIG` and `~/.dotfiles/.config/notes/config.toml`, and falls back to a built-in `personal` profile. The org and job profiles every machine shares live in `profiles.toml` beside it, `[profile.<name>]` tables only, linked by `notes-bootstrap` from the private overlay. A profile defined in both files is an error.

The active profile is `--profile`, then `$NOTES_PROFILE`, then `[hostname_map]` (short hostname), then `default_profile`. That is how a work machine roots its daily notes in `employment/jobs/<job>/` while a personal one uses `journal/daily`, in the same repo.

Every path key defaults to the org convention (`daily/`, `refs/`, `backlog.md`, `summaries/`, `daily_archive/`, `permanent/`, `meetings/`, `index/`, `knowledge/`, `captures/`, `projects/current`), so a new org is its `root` plus whatever differs. `personal` overrides them all, because its root is the vault. `notes config` prints the resolved profile and paths.

## Commands

Every command takes `--profile <p>`. `--verbose` echoes the structured log, which is also written to `~/.local/state/notes/journal.log`. Project, board and intake verbs are in the docs above.

| Command | What it does |
|---|---|
| `notes today` | Idempotent daily note: carries open Focus forward, surfaces what the schedule fires, writes `## Projects`, links refs, regenerates the footer and publishes the status pages |
| `notes path` | Today's note path (`nvim "$(notes path)"`); `notes path inbox` prints the reports folder |
| `notes show [<target>] [--json]` | One note: `daily`, `daily:YYYY-MM-DD` or a `[[wikilink]]` target, resolved as the editor's `gf` does, inside the profile root or the vault only. `--json` adds path, title, `hash`, day neighbours and each link with whether it resolves |
| `notes put <target> --base <hash>` | Replace a note with stdin only while its hash is still `<hash>`; a stale base exits 3, prints the note as it is and writes nothing. Refuses a missing note and the outbox |
| `notes link-refs` | Rebuild `refs/<date>/_index.md` and link it from the note's `## Refs` |
| `notes summarize [--date D] [--force]` | Append a day's closed tasks and written sections to the monthly log (dedup-safe, warns on gaps), then run `notes report archive` |
| `notes archive [--month M] [--dry-run] [--backfill]` | Roll a month into its summary and move the dailies to the archive tree; an archived date is never overwritten (a different twin is kept as `<date>.stray.md`) |
| `notes backlog` | Tidy the backlog and print its path; `notes path schedule` prints the scheduled list's |
| `notes backlog --add [--task "<text>"]` | File task lines from stdin (or one `--task`) into the backlog stamped `#bYYMMDD`; refuses prose. `notes today` returns a task stamped 90 or more days ago to Focus at `#low` |
| `notes focus [list\|add\|done\|ingest]` | Today's open `## Focus` items; `add "<text>"` adds one in the lane its tag names; `done <word>` checks off the first match; `ingest <words>` sends a row to the outbox ([intake](docs/intake.md)) |
| `notes focus start\|mv\|ingest --exact -- "<line>"` | Name the row by its whole line, so a row changed since it was read matches nothing |
| `notes focus --all` | Every profile's open Focus items as TSV `profile, file, line, key, text` |
| `notes phone [list [--json]\|add\|done\|undo\|rm\|edit]` | The only writer of today's `## Phone` section; verbs other than `add` match an item's exact text (exit 3 on none) and hold a flock |
| `notes inbox [list\|add\|archive]` | The dated-capture inbox: list pending captures (14 days or older flagged), `add "<text>"` to today's `captures/<date>.md`, archive triaged ones |
| `notes inbox show\|edit\|drop\|restore\|dropped [--exact] <query>` | Work one capture line, as any list store does (`~/.local/src/docs/stores.md`) |
| `notes zettel new "<title>"` | Create `permanent/<id>-<slug>.md` (id `YYYYMMDDThhmm`); only the human writes there |
| `notes index [--rebuild]` | Backlinks and the Map of Content over `permanent/` and `knowledge/` |
| `notes find <words> [-n N] [--json]` | Ranked vault search (below) |
| `notes tags [<name>] [--kind task\|topic]` | Every tag with a count, or the lines carrying one |
| `notes report ...` | Reports (below) |
| `notes doctor` | Config, dirs, summarize gaps, headings, sync freshness, services, dead links, project layout, a stale binary, and the search score |
| `notes config` | The resolved profile and every path |

### Search

`notes find` covers the vault (a profile's `search_dirs` narrows it) minus the machine-written `_log/`, `versions/` and `agent/` dirs. Words are OR-ed and ranked by BM25 over title, tags, path, summary, headings and body, notes holding every word first. A long knowledge page is scored per `## ` section.

- Typos and half words match (`secruity`, `kuber`) from five letters, and `back up` finds `backup`.
- `#tag` filters on a tag or a folder, `"a phrase"` boosts, `-word` excludes.
- Synonyms are data in `<vault>/.search/aliases.toml`.
- Output is `path, line, score, title, snippet`, best first.
- `--eval <file>` scores a query set and prints recall@1, recall@5 and MRR; `notes doctor` runs `.search/eval.tsv` against its `# floor:` line.

In nvim it is `<leader>nk`, in tmux Prefix+k.

## Daily note

One task list, `## Focus`, swept into `### Urgent`, `### High`, `### Normal`, `### Low`, `### Parked` and `### Done` lanes. A bare bullet or plain line becomes an open task, its indented lines stay under it, and a task in no lane files under Low. Inside a lane, a blank line, `---` or a `#### <name>` heading groups rows, and a save keeps each group where you put it. A `#parked` task keeps its priority; its `#due` (7 days out when it has none) returns it to its lane. Completed items move to `## Done` in the same file.

Time-triggered tasks live in `schedule.md`, and the token decides what a line does:

- `[YYYY-MM-DD]` fires once within the lead window and the line is consumed.
- `(every:...)` fires on each matching day and the line stays: `every:fri`, `every:mon,thu`, `every:weekday`, `every:day`, `every:1st`, `every:15th`, `every:last`.
- A surfaced task tagged with a far-future date goes back to the schedule.

The note is written once a day. After `notes today` creates it, only you write it. What changes during the day lives on pages under `<root>/status/`: `watches.md` (Sentinel watches), `comms.md` (mail triage; skipped on a machine with no comms config) and `inbox.md` (the intake page, [intake](docs/intake.md)).

- **Projects:** links to every `#beta` or `#alpha` project in this org and each org in `rollup`.
- **Morning:** the Outbox and Inbox links, the morning briefing's link and "Needs you" items, yesterday's day log, the week's knowledge-engine logs, and the engine's owed days and lint drift when not zero. The briefing headline is the `Briefing:` line under the title.
- **Footer:** one `- Label: [[target]]` per line: the `footer_links` files (default `["backlog", "schedule"]`), both boards, the project index, the knowledge MOC, and the status pages. It carries no counts.

## Reports

A report is `inbox/<date>/<slug>.md` with `kind: report` in its frontmatter, written only by `notes report add`. A file in `refs/<date>/` is a digest (`generated: true`: the briefing, `agents.md`, `shipped.md`) or a capture.

| Command | What it does |
|---|---|
| `notes report add --title <t> --summary <s> --body <file\|-> [--date D] [--slug S] [--needs-you] [--from F]` | File a report, or revise the same slug of the same day in place (marked unread again). Prints `id<TAB>path` |
| `notes report list [--json] [--since D] [--unread\|--all]` | Newest day first; `--all` adds digests and captures; `--json` has a `stream` field |
| `notes report read\|show <id>` | Mark read and print the path, or print the file |
| `notes report edit <id> --to <summary>` | Rewrite the summary |
| `notes report drop <id> --why <reason>`, `restore <id>`, `dropped [--json]` | Take a report off every list with a stamp, put it back, list the dropped |
| `notes report archive [--dry-run]` | Move inbox days before today to `inbox/archive/YYYY-MM/` and refs days over 7 days old to `refs/archive/YYYY/YYYY-MM/` |
| `notes report migrate` | Move reports left in `refs/` into the inbox; `archive` runs it first |

Frontmatter: `kind`, `id` (`<date>-<slug>`), `title`, `summary: |-` (one to five lines), `from` (default `$AGENT_QUEUE_ITEM`), `needs_you`, `created`, `updated`, `read`. Title, summary and body are ASCII. A report is in the stream while it is today's, or unread and under 7 days old. The inbox page's `## Reports` is the one list; `refs/<date>/_index.md` lists digests and your notes only.

## What runs, and when

Everything that touches the vault on its own. Change a trigger and this table in the same PR.

| When | What runs | What it changes |
|---|---|---|
| You open today's note, or run `today` / `notes today` | `notes today` | Creates the note, refreshes Morning and the footer, writes the status pages and board files, then sweeps Focus into its lanes |
| You save a note in nvim | `markdown.lua` save hooks | Stamps new tasks, regroups Focus lanes, dates a box ticked by hand |
| You save `outbox.md` or a project `README.md` | `agentctl@inbox-triage` (`--watch`), after 30 s with no other save | Moves and files lines, republishes `status/inbox.md`, starts the planner when a line waits for it |
| A line waits for the planner | `agentctl@inbox-plan` | Files it as a planned row, or refuses it: a session's refused line leaves the Inbox, yours stays. A malformed plan is asked for once more in the same pass, then refused |
| Any file under `~/.notes` changes | `notes-watch` (3 s), then `notes-sync`; `git-sync-notes.timer` every minute | Commits, merges and pushes the vault; `notes-mqtt` and `notes-ntfy` pull when another machine pushes |
| :00 and :30 | `agentctl@comms` | Mail triage, for `status/comms.md` |
| 06:45 and 18:45 | `agentctl@briefing` | `refs/<date>/briefing.md` and `agents.md` |
| 23:00 | `agentctl@nightly-sync` | Reads recent notes into mem0; writes nothing here |
| 00:30 | `agentctl@knowledge-engine` | Compiles the day into `knowledge/` ([knowledge](docs/knowledge.md)) |
| 01:00 | `journal-daily-summarize` | `notes summarize`, then `notes report archive` |
| 01:15 | `journal-index-rebuild` | `notes index --rebuild` |
| 2nd of the month, 01:30 | `journal-monthly-archive` | `notes archive` |

Live state: `agentctl list` for the runners, `systemctl --user list-timers` for the timers. The `.commonrc` aliases `today`, `backlog`, `co`, `zk` and `ndoctor` call the binary.

## Tests

Unit tests sit beside the code in `src/`, integration tests in `tests/`, and the shell callers' bats under the repo's `tests/`. CI runs them on every PR.

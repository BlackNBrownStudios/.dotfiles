# Projects

The one description of the lab. `~/.notes/lab/README.md`, the `lab-status` skill and the `notes-system` skill link here. Rows on a project's sheet: [board.md](board.md).

## The lab tree

```
~/.notes/lab/
  README.md                                  pointer to this doc
  ideas/                                     `_IDEAS.md` and briefs for ideas with no project yet
  projects/{current,archived}/<name>/        the personal profile
  <org>/projects/{current,archived}/<name>/  an org profile, its area files beside it (backlogs/, log/, schedule.md)
  <org>/practices/<facet>/                   studio-wide procedures, indexed by practices/README.md
  <org>/accounts/<vendor>/                   one folder per vendor account (skill vendor-accounts)
~/.notes/employment/jobs/<job>/projects/{current,archived}/<name>/   a client profile
```

- The projects dir comes from the profile (`notes config` prints it). The folder name is the project name and must be a key in `project-map.json` (`project-map doctor` fails otherwise); `~/.agent/{plans,lessons,sessions,asks}/<name>` use the same name.
- A profile with `automation = false` is left out of every automated pass (sweep, write pass, doctor, migration, triage), and `board --json` and `projects --stats --json` mark its rows and projects `"automation": false`.
- A stage never moves a folder: the stage is the hashtag on the sheet's `Version:` line. Only `projects --archive` moves a folder.
- Each profile has a `projects/index.md`. lab-sync writes its `AUTO` overview; the CLI owns the `## Current` and `## Archived` lanes. A lane entry points at the project's `README.md`, relative to the profile root. Do not hand-edit either half.
- `~/.notes/lab/projects/index.md` rolls up every org, and `board.md` and `agent-board.md` beside it show every project's rows for its open version, read-only (`kblab board open`).

## A project directory

```
current/<name>/
  README.md                the sheet: `Version: vX.Y.Z #<stage>`, the generated `Agents:` line and `Docs:` list, `## Inbox`, `## Tasks`
  summary.md               generated: the STATUS block (lab-status) and the AUTO release feed (lab-sync)
  ideas.md                 the person's own unshaped ideas (`notes outbox idea` moves one there word for word)
  improvements.md          optional: nice-to-haves agents found, written only by `notes improve`
  docs/idea.md             type game only: the pitch
  agent/versions/vX.Y.Z.md notes for a version, and closed rows rolled off the sheet until the release freezes them
  sprints/vX.Y.Z.md        one release window: `## Committed`, and `## Score` once cut
  versions/vX.Y.Z.md       the frozen sheet of a closed version
  docs/                    every other note: briefs, research, design docs, reviews; binaries under docs/assets/
```

- STATUS is a headline, then `Done:`, `Doing:`, `Next:` and `Needs you:` lines (`comms-lint --channel lab-status`). `projects --stats --json` sends the headline as `status` and the lines as `status_parts`.
- Every project carries `README.md`, `summary.md`, `ideas.md`, `versions/` and `docs/`; `notes doctor --projects` reports any other root entry.
- A project's `type` in `project-map.json` adds to that core through `[project_type.<type>]` in `templates/project_types.toml` (a table in `config.toml` replaces it on one machine): `files` it carries and `requires`, the registry facts it needs (only `repo` is checked).
- `projects --new <name>` writes the core and its type's files and never overwrites one, so on an existing project it fills gaps. The name must be registered first.

### improvements.md

`notes improve <project> [--why <why>] -- "<text>"` appends one line; a repeat adds nothing. It refuses with exit 3 what the intake gate admits as health work (~/.local/src/agent-queue/docs/admission.md "Admission"); `--check` asks without writing. A line becomes work with `ptask <name> --owner agent add`. A line leaves only through `notes improve <name> --close "<text>" --proof <pr:owner/repo#N | row:<id> | commit:<sha> | note:<why stale>>`, which removes the one matching line. Past 100 lines a write closes the oldest line with `note:evicted at cap`; when `--check` would refuse that line (board work or a plan file), it goes to the outbox as an `#agent` follow-up first and closes with `note:to the outbox at cap, board work (<why>)`.

### The Docs list

`kblab board open` (so every `notes today`) writes the `Docs:` list under `Agents:`, one link per item, in this order: `docs/idea.md`; the repo docs (a game's `docs/games/<id>.md`, `<id>-story.md` and `<id>-look.md`; an app's or infra project's `README.md`, then its `docs/*.md` and `docs/<dir>/README.md`); `ideas.md`; `improvements.md` when it exists; `summary.md`; then any other `docs/*.md`. A game shows every slot, a missing one as `none yet`. A doc named for a date or a pass is a report and stays off.

Repo docs stay in the repo. `kblab board open` exports them from the checkout's `origin/HEAD` into the vault at `.repos/<checkout>/<path>`, read-only and gitignored, and the list links the export. A checkout with no `origin/HEAD` exports nothing new (`git remote set-head origin -a`). To change one, edit it in a repo worktree and land it; an edit to the export is refused. Rough notes for a repo doc go in the project's `ideas.md` under `Doc notes`, and an agent folds them in on request.

## One home per fact

| Fact | Its one home | Written by |
|---|---|---|
| Name, lab profile, type, repo, path, branch, tracker, release epic, tag glob | `project-map.json` (private dotfiles) `trackers.<name>` | a PR there |
| Stage, version in progress, open rows, rows aimed later | the sheet `README.md` | human, `kblab board write`, `projects` |
| Which forge a repo lands on | the checkout's remotes and `.forgejo/workflows/mirror-to-github.yaml`; `project-map forges` lists them | the PR that flips it |
| Where we are | `summary.md` STATUS | `lab-status` |
| Shipped version | the git tag | the release |
| What shipped, for users | the repo's `CHANGELOG.md` | the release |
| What each closed version did | `versions/vX.Y.Z.md` | `projects --release` |
| How it works: stack, build, ship, runbooks, decisions | the repo's `docs/` | docs-write |
| Pitch, briefs, research, reviews | the project's `docs/` here | human, skills |
| Agent plans, lessons, sessions, asks, queue | `~/.agent/<kind>/<name>` | agents |
| Agent key facts at session start | `~/.agent/anchors/<name>.md` | project-index |
| How we work across projects | its canonical doc; the `knowledge/core/<x>/` hub links it | a PR; the knowledge engine for the hub |
| What we learned, one page per topic | `~/.notes/knowledge/` under a registered domain | the knowledge engine, hand edits |
| Zettels | `journal/permanent/` | the human only (`kblab note zettel-create`) |
| Which knowledge domains exist | `knowledge/domains.toml` | `notes knowledge domain add` |
| What agents may work on | `~/.local/src/agent-queue/docs/doors.md`, "Doors" | `kblab item add`; `kblab land merge` closes the row |
| Release cadence and the human's `Target:` | `~/.local/src/docs/stages.md` | `[release]` in config; `kblab project target` |
| Where a journal source went | the day's `knowledge/_log/` `## Dispositions` | `notes knowledge apply --gate` |

The session preflight reads the anchor, not `summary.md` or the board. To ask an agent for something, add a row to the board.

After creating, staging, releasing or archiving a project, moving rows between projects, or editing a summary or index, run `lab-refresh` (every feed, index and both boards, about 12 s). The CLI runs it in the background after its own project verbs; failures land in `~/.local/log/lab-refresh.log`.

## Project verbs

| I want to | Command |
|---|---|
| see projects | `notes projects`, `--archived`, `notes projects <name>` for its files |
| add a project | `project-map add <name> --type game\|app\|infra --lab <profile>` (plus `--repo <key> --path <dir>` or `--repo-dir <abs>`): registry entry, folder, anchor, `project-map doctor`. `--scaffold` first cuts the code from `.config/project-map/scaffold.json` and ends with `project-stage-check`. Land it with dotfiles-land |
| fill in a missing shape file | `notes --profile <p> projects --new <name>` |
| check every project's shape | `notes doctor --projects` (missing files, required registry facts, loose root notes, a row open twice) |
| set its stage | `projects --stage <name> --set draft\|dev\|alpha\|beta\|prod`; a move up runs `project-stage-check` first. `projects --stages` prints the ladder; `projects --front-page <dir>` the file the tags live on |
| put it on focus | `projects --prio <name> --set focus\|normal [--hours H]` (default 4, at most 24, writes `Focus until:`); focus runs its release windows as sprints and ranks nothing |
| promise a version by a day | `projects --target <name> --set 'v2.1.0 2026-12-15'`, `--set none`, bare to print. Only the human sets one |
| show it under another group | `projects --group <name> --set <profile>\|tooling` |
| move it to another profile | `notes projects --move <name> --to-profile <dest>`: same lifecycle dir and lane; refuses before writing on a clash; links are counted, not rewritten |
| retire it, or bring it back | `projects --archive <name>`, `projects --restore <name>` |
| close a version | `projects --release <name>` (`--patch`, `--minor`, `--major`, `--next vX.Y.Z`, `--carry`) |
| commit a release window | `projects --commit <name> [--hours <h>] [--queue [vX.Y.Z]]` |
| backfill history | `projects --backfill <name> --weekly [--repo <dir>]... [--dry-run]` |
| list past sprints | `projects --sprints <name> [--json]`, one sprint with `--version vX.Y.Z --json` |
| fix an old layout | `projects --migrate <name>` |
| see the roadmap | `projects --roadmap <name> [--json]`, `projects --version-of <name> [--cut]` |
| every project's counts | `projects --stats [<name>] [--json]` |
| where every project lives, no counts | `projects --dirs [<name>] [--json]` |
| one project's STATUS date | `projects --status-date <name>` |
| one project's whole space | `projects <name> --json` |
| pause or open its intake | `notes projects --intake <name> --set paused\|open`; `notes projects --switches` reads them |

### Releases and windows

- `--release` with no level derives the bump: minor when a feature epic closed on proof in the version, else patch (`stages.md`, "Versions"). Done rows go to `agent/versions/<old>.md`; open rows and rows tagged for a later release stay. The frozen note ends in `## PRs`. `agentctl-wave-roll` runs it when a release tag reaches the sheet, or when `--stats --json` says the release is due.
- `--commit` writes the open version's rows that fit its capacity to `## Committed` in `sprints/<version>.md`, once. `--hours <h>` locks a sprint of h hours instead, `#urgent` first; `--queue` locks one behind the last. A focus project sends a new row to the next patch version unless it is tagged `#interrupt`.
- `--backfill --weekly` splits the open agent note into one frozen version per ISO week, dating rows by proof, `done:` or the first commit that shows them checked. It refuses to overwrite a version note.
- `--version-of --cut` prints the number a release with no level cuts; `notes-roll` checks that tag.

### The JSON readers

- `--roadmap` prints one line per version, `version state open done open_weight done_weight unsized_open` (scripts read the first two columns). `--json` adds shipped versions and, per version, its goal, leaf rows, epics and closed epics with proof.
- `--stats` is TSV, what the projects popup reads. `--stats --json` adds each project's dir, version, goal, `progress` (open and done rows and weight, unsized rows, weight filed and closed in 7 and 28 days, `by_kind` by row type), `epics`, `weights`, the STATUS line, and when a `Target:` is set `target_version`, `target_on`, `target_work` and `target_backlog`. It also emits `window` and `last_window`. The hub Projects tab reads it.
- `--sprints --version vX.Y.Z --json` gives the window head, live counts, the frozen `score` once cut, and one row per committed row and interrupt with its `outcome` (delivered, open, carried, dropped).
- `projects <name> --json` is the data behind the Knowledge tab (`hub_core::space`): the `--stats` fields, `waves`, `cadence`, `registry`, `tracker`, `lab`, `repo` (null with no clone), `agent` and `knowledge`. Lists are not capped. Open asks and queue items are joined by hub-core.

## The popup

`Prefix+p`, or `<leader>np` from nvim, lists every profile's projects with stage and open count, and shows the selected project's card and rows. `1`-`9` or Enter opens a project's tasks: `a` adds, `m` moves to another project, `x` checks off (asks for proof), `+`/`-` move a release sooner or later, `o` opens the sheet at the row. On the project list `n` is new, `s` stage, `x` archive, `o` open. `/` searches; Esc steps out. Moving a project between profiles and changing its group are CLI-only.

# Intake

How a line becomes a row. What the inbox is, and the arrow that empties it, is defined once in `~/.config/agentctl/QUEUE.md` "Inbox"; the doors and admission rules in its "Doors" and "Admission". The row format: [board.md](board.md).

## Where lines come from

- **The outbox**, `<vault>/outbox.md` `## Outbox`, linked first in the daily note's Morning: `kblab inbox add "<text>"` or type a line there. Any project.
- **A sheet's `## Inbox`**: `ptask <name> inbox add "<words>"`, agent-web's Add, an outbox line moved there, or typed by hand.
- **Focus**: `kblab note focus-ingest <words>` sends the first matching open Focus row, with its indented lines, to the outbox. Nothing else takes a row out of Focus; a `#p:` left in Focus does nothing.

The tags a line may carry are one table, `md::INTAKE_TAGS`, printed by `kblab inbox tags [--json]`, at the top of a new outbox and in agent-web's legend. A tag can go anywhere on the line.

| Tag | Means |
|---|---|
| `#p:<name>` | the project, moved with no model |
| `#agent` | the agent board (`#owner/agent`) |
| `#ask`, `#investigate` | a question, answered read-only, never routed |
| `#plan` | a plan before work, held for the person's review unless `#go` is beside it |
| `#go` | no review |

## Outbox verbs

| Command | What it does |
|---|---|
| `kblab inbox outbox [--json]` | What waits; `--json` names a look line in `look` and its text in `question` |
| `notes outbox show\|edit\|drop\|restore\|dropped [--exact] <query>` | Work one line as any list store does (`~/.local/src/docs/stores.md`); `drop` needs `--why` |
| `kblab intake outbox-move "<raw>" project=<p>` | Move a line into that sheet's `## Inbox` |
| `notes outbox idea --project <p> -- "<raw>"` | A person's note to self goes word for word to the project's `ideas.md`; refuses a session's line (exit 2) or an unknown project (exit 3) |
| `notes outbox answer -- "<raw>"` | Take a look line out, writing `- HH:MM ask: <question> - <answer>` (answer on stdin) to today's `inbox/<date>.md` |
| `notes outbox split` | Split pasted lists (below) |
| `notes outbox file [--dry-run]` | File the session and runner lines already waiting, while triage is off |
| `notes outbox show --json`, `notes outbox put --base <hash>` | The whole section for an editor; a stale base exits 3 and writes nothing |

Every outbox write shares `.outbox.lock`. A session's follow-up (`#p:` and `#from/`) that twins a waiting session line of the same project and lane joins it at write: its `#from/` goes on that line and `notes log` records `joined`.

## Adding a row

`ptask <name> add "<text> #low"` (`--to vX.Y.Z` aims it later; `--detail "<line>"`, repeatable, writes the brief, keeping indentation and single blank lines). A brief line shaped like a task (`- [ ] step`) is stored escaped, so a checklist in a brief is never a row.

- **Human sheet:** text that is not yet `type(area): title` goes to `## Inbox` for the triager.
- **Agent board:** a row must be `type(area): title`, or nothing is added. It must also pass the ready door (typed, a brief, size S or M, no `#plan`) or the verb exits 4 and the line goes to the Inbox.
- **Twins:** an open row with the same words, or the same `type(area)` and 80% of its title words with the same names (a series ordinal like `pass 9` is a name), exits 3 and names it. So does a row the human dropped, unless the human files it again. `--key <prefix>` narrows twins to the same prefix.
- `--owner <human|agent>` writes `#owner/`. `--want <channel>` (outbox, focus, voice, request, ask, meeting, human) marks a human's want: `#requested` on an agent row, and the channel on the ingest event.
- A `decide(area): title` row from an automated writer is posted with `kblab ask add` instead (detail lines `options:`, `recommend:` or `no-recommend: taste|knowledge`, `why:`, `context:`); a refused post fails the add.
- An `epic(<system>):` from a self-filing writer must name a system id from `project-stage-check <p> --list`.

### Who writes at once

The writer is read from the environment, never a flag.

- **A person at a terminal** (no item, runner or session set) files at once.
- **The intake runners** (`inbox-triage` and `inbox-plan`, known by their unit `agentctl@<name>.service`) file at once.
- **A queue item or runner** (`AGENT_QUEUE_ITEM` or `AGENTCTL_NAME`): a typed add writes no row. The line goes to the outbox as `[#agent ]#p:<project> #from/<writer>[ #want/<channel>] <text>` and the verb exits 4. A twin is refused first (exit 3). Only `--want` writes `#want/`, a typed tag is refused, and triage files a line carrying a human channel as that want (`gate.rs` `carried_want`): the gate passes it and `notes improve` refuses it, so it is never kept in `improvements.md`.
- **A session the human opened** (`CLAUDE_CODE_SESSION_ID`): the same path, `intake::file`. Its `--want` stamps `#requested`.
- **Triage off** (`agentctl enabled inbox-triage` exits 1): nothing reads the outbox, so these writers file the row themselves under triage's checks: twins, `row_findings`, the gate and pause (exit 6), and for a session a priority tag and no standing epic. The event records `why: triage-off`.
- **A keyed add** goes to the outbox once: while a waiting line holds the key, or triage dropped the same incident within 7 days, it exits 4 with `inboxed earlier:`. The incident is the words after the key up to the first `:` or `,`.
- `--origin <name>` counts when it equals `AGENTCTL_NAME` or the parent process is that script, and `--origin plan` when the parent is `agent-queue` with `AQ_ITEM_PLAN` set. A counted origin labels the row and spares a plan's or story row's gate checks; any other is ignored.

### The gate and the pause

- **The intake gate** (QUEUE.md "Admission") holds a self-filed row on a gated project (`intake_gated` in config, `["agent-runtime"]` when absent). The add needs a `--want`, an urgent or high `#why/` other than `requested`, or health work as `notes improve --check` judges it; else it exits 6 with the doors on stderr. Each skip is a row of `admission.json` (`$AGENT_ADMISSION_FILE`, else `~/.config/agentctl/admission.json`), named in `src/admission.rs`; with no readable file nothing is exempt. A row held on an ask (`#ask/<id>`, pending, or answered by the human, after the row's line was captured in the outbox, with an option the gate names) passes this gate and the kind check by `notes-gate-ask` (`src/gate/ask_gate.rs`), never the pause. A judge's or agent's answer, an older one and one whose line has no capture in the record pass nothing; an ask store that cannot be read leaves the line waiting.
- A session's follow-up (`#from/`) is held to the same test, except a phase's session splitting its phase into passes (`gate::split_admits`) and a verify pass's gap under its epic (`gate::verify_gap`).
- **A paused board** (`#intake/paused`) refuses every writer of new work with exit 6. What passes is in `admission.json` (`notes-pause-*`, `notes-continue`): a human channel, a person, a follow-up from a live queue item, a story row, a plan's phase row, a split, and an urgent fault. inbox-triage leaves such a line until the board reopens.
- **Overlap:** a session's or runner's row that shares 25% and 3 title words with an open row a live item works is printed `overlaps <slug>` and recorded; the row files either way.

`similar --epic` prints the open rows, epics and live plans most like an epic (`--json` with a `kind`); a plan's `Overlap:` line is checked against it.

## Working the inbox

| Command | What it does |
|---|---|
| `ptask <name> inbox [--json]` | TSV `path, line, text`; `--json` adds `raw`, `details`, `typed` |
| `ptask <name> [--exact] inbox add\|show\|edit\|drop\|restore\|dropped` | One line, as a list store; `drop` needs `--why` (vague, dup, done, stale, not-work, split, or your words). The sweep rolls old drops into the version note |
| `ptask <name> [--exact] file "<query>" --as "<row>"` | File a line as one or more rows (repeat `--as`; none files a typed line as written), with `--project`, `--owner agent`, `--to`, `--detail`; `--dup <id>` adds it to the row it repeats |
| `ptask split` (no id) | Split the pasted lists in `## Inbox` |

`ptask file` is the one way out of an inbox. It writes the rows in one write per sheet, stamped as an add plus `filed:<date>`, with the human's words as a `was:` line. An `#agent` word files on the agent board.

- It refuses an untyped row, a row doctor would flag, and a `--dup` id with no open row, before writing.
- A row that twins an open row of the destination joins it as `--dup` does, recorded `dup` and printing `twin of open row <id>`. A sibling (a row from the line's own `#from/<item>` in other words) is no twin, nor is a row the line is gated `#after/`.
- A session's fault follow-up under an `#of/` parent joins that parent's open fault row its words match at 35% or more when it names one of the same files or symbols.

**Pasted lists** are split before anything reads them: a line with two or more open checkboxes under it becomes one line per item. Each item takes the heading's `#p:`, `#agent`, `#plan`, `#go` and priority unless it sets its own, and the heading's words as an `under:` line. A typed line or look line stays whole; ticked items and `---` go.

## The triager

`notes inbox-triage` runs one sweep over the outbox and every inbox. Its runner is `--watch` (`inbox-triage.conf`, persistent): a sweep at start, then one after each save of `outbox.md` or a sheet once `INBOX_SWEEP_QUIET` seconds (30) pass. A write during a sweep repeats it, at most `INBOX_TRIAGE_PASSES` times; while the fleet is paused a save waits.

With no model:

- a `#p:<name>` line moves to that inbox, and a typed line files as written;
- an answer line `<id>: <words>` naming an open row moves there and joins it; a `decide` row then closes with `--proof ingest:<date>`;
- a look line is answered by one read-only call (`INBOX_ASK_CMD`, `INBOX_INVESTIGATE_CMD`, at most 8 turns), which lands under **Needs you** as `captured`.

The rest goes to one model call (Opus) that proposes project, lane and rows, a duplicate, a skip, an idea, an improvement or `plan`. It reads an outbox line with its neighbours, and for dups the closest `INBOX_SIMILAR_TOP` rows (`ptask similar`).

- A line it cannot place is asked about: one `kblab ask add --kind gate` offering the likeliest projects and `drop`, at most `INBOX_ASK_PROJECT_MAX` (5) a sweep. `notes inbox-triage --answer <id>` applies the answer.
- A session line (`#agent ... #from/<by>`) never takes the typed path. A skip drops it with a reason, a dup joins its twin, and a filed one never gets `#requested`.
- A session line whose words are an epic is a proposal: `file` adds it with `#new` as inbox-triage, and the line joins the new epic or its open twin.
- A session follow-up that is a nice-to-have by `~/.config/inbox-triage/rules/priority.md` gets the `improvement` verdict: `notes improve` appends it and the line leaves as `dropped`. Only `improvements.md` is written; the person's `ideas.md` never is.
- On an agent-lane file the model also writes a `goal` and a `check`, the brief. A line the door still refuses is left for the planner.
- Every decision keeps how it was made as the event's reason (`#p: tag`, `id answer: <id>`, `typed`, `model: <words>`), and each sweep ends with one `sweep` event with its counts.

A skipped or refused line stays where it was. Its `left` or `refused` event keeps it out of later sweeps until its words change, or once after `notes inbox-triage` itself changes. A line its paused board refused waits for the board to reopen.

The other passes:

- `--priority [--project <p>]` gives each untriaged row on both boards a priority and reason (`ptask tag --why`).
- `--link` puts each open typed leaf with no `#of/` under an open feature epic, a new `#new` one, or its standing epic (`ptask edit --link`). A `--dry-run` keeps its answers in `<state>/inbox-triage/link-<project>.jsonl`, and the apply reuses those for rows still byte for byte the same.

One model call a batch, through `INBOX_TRIAGE_CMD` (default `agentctl-run --agent inbox-triage`), prompt rendered by `fleet::prompt`. Exit 0 ok, 1 a batch or read failed, 75 the budget or the runner's switch stopped it. Code: `src/triage/`.

### Review, then apply

The human's batch path while the runner is off:

- `kblab intake propose` keeps the answer it printed for each waiting line in `intake-<source>.jsonl` beside the backlog cache.
- `--report` prints them with each line's hash, no model call.
- `--change <hash> '<json>'` sets your own answer: `{"rows": [...]}`, `{"project": "<name>"}`, `{"action": "dup", "id": "<row>"}`, `{"action": "skip"}`.
- `kblab intake apply [only=<hash>]` files every kept answer whose line is unchanged, through `ptask file`, with no model.

A later sweep replays a kept answer too. The agent-web Intake view is the human's path over these verbs.

## The planner

`notes inbox-plan [--dry-run] [--project <p>] [--kick] [--backfill [--max <n>]] [--prompt <file>]` (Opus) plans upstream of the board. A line the triager answers `plan`, or one carrying `#plan`, stays in its project's `## Inbox`, recorded `left` with `plan: lane <lane>`, and the sweep kicks the planner (`notes inbox-plan --kick` starts its unit once).

- Per line, oldest first, one model call reads the line, its board's open rows and, read-only, the project's code, and writes the row with `goal:`, `approach:` and `check:` lines and a size. `ptask file --as` files it under the epic the plan names; work of more than one PR becomes rows under it.
- A line the model names the twin of one of those open rows (`twin: <id>`) joins that row through `ptask file --dup` and leaves the Inbox, recorded planned, once the board's own twin check (`project_tasks::twins`) finds that row for the line too; a held line, or a twin the check does not confirm, is never joined.
- A plan it cannot write, or a row the gate refuses, is recorded refused and not asked again until its words change. A session's line refused by the door, the gate and `notes improve`, or briefless (`needs info`), is dropped from the Inbox as `refused: <why>`.
- A line sized L, XL or `#plan` stays for its shaping session (`SHAPE_TAG_ERE`, `lib/board-keys.sh`).
- A line typed `#plan` with no `#go` is filed planned and unsplit, then held: dispatch opens it as a plan-mode session that waits on the person's approval.
- `--backfill` writes only the missing brief keys of the feed's `unbriefed` rows.

### Proving the runners

Both intake runners are refused by `agentctl-run` (exit 75) while `runner.<id>.ENABLED` is no. To prove one: run the deployed script, open a window (`kblab setting set runner.<id>.ENABLED value=yes until=<time>`, ended with `kblab setting end runner.<id>.ENABLED`), and read `notes projects --switches` first.

- `kblab intake propose` is the sweep; `notes inbox-plan --dry-run` the planner; `notes inbox-triage (--priority | --link) --dry-run --project <small board>` the rest, one board at a time, since each call costs budget.
- Dry runs leave answers in the state dir that an apply or the next sweep would write: delete them unless a person reviewed them.
- Then `kblab runner enable <name>`, one runner at a time; no PR is needed.

## The inbox page

`status/inbox.md`, linked under the outbox in Morning; `notes ingest page` republishes it, on the machine that holds the record.

- **Reports:** today's, and unread ones under 7 days old, `(needs you)` first (`report::inbox_lines`). `notes report add` and `read` republish the page.
- **Needs you:** each line still in the outbox (with intake's latest `why:`), each ask intake made with its `kblab ask show`, and today's captures.
- **Decisions for you:** every open `decide(` row on both lanes, urgent then oldest, ten by name.
- **Handled today:** one line counting what intake filed, joined, planned, moved, left and refused, a `dropped today: N` line, and `triage score` from `judge-eval inbox-triage --json`.
- **Waiting in project inboxes:** each sheet with `## Inbox` lines, with the count.
- **Your sheets, changed by sessions:** today's session writes to the human's sheets, newest 10.

Its source is the chain event log `<state_dir>/ingest.jsonl`, one event per move, filing, plan or line left (`notes ingest record --action left|refused|planned` for the runners).

## The record: notes log

`notes log` shows today's verb writes, one line each: action, id, board, lane, writer, words, reason. Filters: `--day`, `--days N`, `--project`, `--id`, `--action`, `--by`, `--item <slug>`, `--json`. The writer is `AGENT_QUEUE_ITEM`, else the session's first 8 characters, else `AGENTCTL_NAME`, else `human`.

- `--trace <words> [--json]` follows one line through the whole record, oldest first; nothing matched exits 1, or with `--json` prints nothing and exits 0.
- Day filters use the reader's local date, including imported events stamped in UTC or another host's timezone. If an evening event has tomorrow's UTC date, read it with today's local `--day`.
- It reads `ingest.jsonl` plus the other hosts' ledgers under `~/.agent/intake/<host>/`.
- Each event has a `stage`: `intake`, `backlog`, and the chain stages `promote`, `queue`, `dispatch` and `land` that shell writers add with `notes ingest record --stage`. The pairs are the factory definition's pipeline (`$AGENT_FACTORY_DIR`, else `~/.config/agentctl/factory`, `src/stages.rs`); any other is refused with exit 2.
- Chain events carry `item`, `session_id`, `pr` and `sha`, so `--item <slug>` reads one item from intake to merge. Intake events carry `key`, the folded words (`agent_core::lines::fold_line`).
- `--steps [--json] [--from T] [--to T]` replays the record into the chain's steps (inbox, backlog, queued, running, review, waiting, done): per step what it holds, in and out over 1h, 6h and 24h, dwell p50 and p90, and for `done` the ok, failed and cancelled split and lead time. `agent-queue stats --flow` and `fleet-dispatch stats` read it.
- `--history <row-id|slug> [--json]` reads one row's stage changes from git alone, every machine's: its sheet line from the vault's autocommits and its queue items from `~/.agent`'s, as TSV `time, source, row or item, stage, host, commit`.

The record holds no hand edits and only this machine's week. For anything else: `git -C ~/.notes log -G "<words>"`.

# Knowledge

`~/.notes/knowledge/` holds what we learned, one page per topic, under a registered domain. Its front door is the generated `knowledge/README.md`. The nightly `agentctl@knowledge-engine` (00:30) compiles the day's sources into it through `notes knowledge apply`, the only writer. Hand edits are fine; an op loses to a human edit made after its run started.

## Domains

`knowledge/domains.toml` is the registry; the rules live in `src/knowledge_registry.rs`. A domain id is its path under `knowledge/`:

- `core/<x>`: how we work, a hub over its canonical doc;
- `subjects/<x>`: a researched field;
- `projects/<lab project>`;
- `references`.

`notes knowledge domain add <id> "<is>" [--alias <a>]... [--canonical <doc>]...` appends the entry, writes the hub `knowledge/<id>/index.md`, and regenerates `SCHEMA.md` and `README.md`. It refuses an id or alias another domain uses.

A hand-edited `repo_docs = ["<checkout>/<glob>", ...]` on an entry routes exported repo docs (`.repos/...`, [projects.md](projects.md)) to the domain: the most specific glob wins, else the project domain the project map names, else the core domain whose `canonical` is nearest. `src/knowledge_hubs.rs` rewrites each hub's `## Repo docs` section from that on `kblab board open` and after `apply`, keeping human lines.

## Reading

| Command | What it does |
|---|---|
| `kblab knowledge list [<domain>] [--json]` | Domains with page counts, or one domain's pages with size and summary (`src/knowledge_read.rs`) |
| `kblab knowledge search <words> [-n N] [--json]` | The `notes find` ranking over `knowledge/` only, 5 by default |
| `kblab knowledge show <page> [--section <heading>] [--match <words>] [--json]` | One page by name, domain, path or `[[link]]`. Over 16 KB (`PAGE_MAX`) it prints the summary and headings with sizes; `--section` prints one (by words or `L45`), `--match` the lines holding the most words. An unknown page exits 1 and names the closest |
| `notes knowledge due [-n N]` | The articles most due for review, oldest `reviewed` first |
| `notes knowledge trace <date\|path> [--json]` | Where a day's sources went, or one source: the matching `## Dispositions` lines, with moves from `_log/moves.tsv`. Exit 1 when no log has it |
| `notes knowledge lint [--json] [--retired <tsv>]` | Read-only drift counts per class (below) |

## The nightly pipeline

1. `notes knowledge pending [--json] [--backfill]` lists the days the engine owes, oldest first: every day from the first nightly log through yesterday with no log. `--backfill` lists the days before that log. A backfill day's log is marked `backfill: true`.
2. `notes knowledge repo-pending [--limit N]` lists exported repo docs routed to a `core/*` or `subjects/*` domain whose hash is not in `knowledge/_log/repo-docs.tsv`, never-read first. The runner adds them to the night's sources (`REPO_DOCS_PER_NIGHT`). A project-routed doc is link-only. A doc the model rejected waits `REJECTED_RETRY_DAYS` (30) before a change makes it pending again.
3. `notes knowledge gate <date> --out <dir>` turns the sources (one `file[TAB label]` per stdin line) into the gate JSON. Each gets a kind (`note`, `transcript`, `todo`, `generated`, `index`, `empty`) and, when the model should see it, the file it reads. A transcript keeps its words without the TUI chrome, the daily note loses Focus and Morning, a source over 16 KB is cut at headings, a mostly-open checklist is a todo, and a repo doc is read as it is with its SHA-256.
4. `notes knowledge apply <ops.json> [--started <unix>] [--dry-run] [--gate <gate.json>] [--retired <tsv>]` validates and writes the batch (below), then writes the date's immutable log `knowledge/_log/YYYY/MM/YYYY-MM-DD.md`. The log is the checkpoint: a date applies once. A batch run by hand, with no `--gate`, must name its `"pass"` (a slug): its log is `YYYY-MM-DD-<pass>.md`, which is no checkpoint, so the nightly still compiles that day.

## What apply checks

- The path is under `knowledge/`, under a registered domain, with a slug that carries no date; frontmatter is there; tags come from `SCHEMA.md`; every vault source an op cites is in `sources`.
- A core page links one of its domain's canonical docs, and a project page is never titled like a core topic.
- An update that drops 10 or more of the page's facts (code spans, fenced lines, `#123` refs, words with a digit, all-capital names), over 10% of them, is refused unless its `dropped` list quotes each removed line with a `why`. So is one that cuts the page under 60% of its bytes and drops over 10% of its facts. A fact another page of the batch gains is kept (`src/knowledge/facts.rs`).
- With `--retired`, an op that adds a line naming a retired host or command as live is refused.
- An op citing an exported repo doc may not land under `projects/*`, and is refused when more than 5 lines of 40 or more characters are copied verbatim.
- A `domain` op registers a domain before the page ops.
- A refused op is logged and the rest applies. A hand-written article is snapshotted to `_log/originals/` the first time it is rewritten.

With `--gate`, the log gets a `## Dispositions` line per source (compiled into which pages, routed to outbox, skipped and why, or rejected), and a todo list's open items go to the outbox once. After the log it regenerates `README.md` and writes each `.repos/` source to the ledger (`path, sha256, date[, rejected]`), except one whose only ops were refused. With no `domains.toml`, the registry rules are off.

## Lint classes

`unregistered`, `dated_slug`, `no_frontmatter`, `unknown_tag`, `near_duplicate_title`, `broken_link`, `oversize` (a page over `PAGE_MAX`, which `show` would cut), `core_no_canonical`, `project_restates_core`, `repo_doc_unrouted`, `hub_link_broken` (a `kblab knowledge show <page>` line in a canonical doc that opens no page), and with `--retired` `retired_host` and `retired_command`. The nightly `docs-cleanup` runner queues its pass on drift. Zero in every class is the goal.

## Moving pages

`notes knowledge mv <from> <to> [--merged]`, or `--map <file>` (one `from<TAB>to[<TAB>merged]` per line), moves a page to its registry path, or with `--merged` retires one already merged into `<to>`.

- It rewrites every `[[knowledge/...]]` and relative link to it under the profile root in one pass, plus `.search/eval.tsv`; code blocks too. `_log/` and `_archive/` are never rewritten.
- Every move is checked and staged before anything is written, so a bad batch changes nothing. `--dry-run` prints the files it would rewrite.
- Each run appends to `knowledge/_log/moves.tsv`, which `trace` reads.
- Run it outside the engine's window: a rewritten page looks edited to a run under way, which then skips its update.

## Generated files

`notes knowledge init [--force]` writes `knowledge/SCHEMA.md`, the article contract, from the template `src/knowledge_schema.md` plus the registry. `knowledge/README.md` (template `src/knowledge_readme.md`) is always regenerated: how a page gets in, the domain index by kind, and one health line (articles, lint drift, the last log). `init`, `apply` and `domain add` regenerate it, and no op may write it.

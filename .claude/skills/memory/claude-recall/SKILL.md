---
name: claude-recall
description: >-
  Find past work: `kblab recall plans` by topic, `claude-recall` over transcripts, `sessions` to list or resume one. Use for "did we finish X", "what did we decide about X", "find the session where we debugged Y", "resume that session". Curated: mem0-ops.
metadata:
  category: memory
  tags: [memory, recall, session]
  system: [sessions, telemetry]
  reviewed: "2026-11-28"
---

# claude-recall

Verbatim search over Claude Code's own session record. Every Code session is
appended to `~/.claude/projects/<encoded-cwd>/<sessionId>.jsonl`; this tool reads
those files directly. No database, no embeddings, no daemon, nothing uploaded.

## Scope and triggers

On-demand pull-recall over the RAW verbatim Claude Code session transcripts (~/.claude/projects/**/*.jsonl) via the `claude-recall` CLI. Use when you need to retrieve something that was actually SAID in a past session but was never distilled into a lesson / wind-down / mem0 / anchor - "what did we decide about X", "find the session where we debugged Y", "what was that command/path/error from last week", "show me that earlier conversation". This is the lossless raw layer BELOW the curated recall stack: lessons/dreams/mem0/anchors are push-based distilled signal injected at SessionStart; this is pull-based verbatim search you invoke on demand. Local-only, no index, no cloud - reads the .jsonl on each call, newest files first. The skill-and-script equivalent of local-claude-chat-history-mcp, reached via Bash instead of a standing MCP so it costs zero session context until used. Do NOT use for curated/summarized recall (that's mem0-ops / lessons / the anchor) or for searching the current live conversation (you already have that in context).

## Past work: plans first

A question about work already done ("did we finish the board cleanup", "is the CI fix in", "what happened to X") starts from the plans that did it, before any fresh measurement. `sessions plans <topic words>` ranks the plans of the last 30 days by title (`--days 0` for all) and prints each one's age, phases done of total, whether it has Results, its epic and its path. Read the top plans' `## Phases` and `## Results`, then the epic's rows, and measure only what they leave open. Query with topic words ("agent-runtime board intake"); the human's own sentence matches poorly. A file-name grep (`ls plans/ | grep`) misses them: most plans are named for a session slug (`pasted-content-id-...`). Why: a status question about the board and CI was answered by measuring from scratch while four plans from that week held the answer (2026-11-28).

## When to reach for it

Use it for the one recall mode the curated stack does NOT cover: **retrieving
something that was said in a past session but never got distilled** into a
lesson, wind-down note, mem0 fact, or anchor. Typical asks:

- "What did we decide about <X> a few weeks back?"
- "Find the session where we debugged <Y> / hit <error>."
- "What was that exact command / path / config value from last week?"
- "Show me the earlier conversation about <topic>."

Do NOT use it for:
- Curated / summarized recall - that's `mem0-ops`, `~/.agent/lessons/`, or the anchor.
- The current live conversation - it's already in your context.

## Where recall sits in the memory stack

| Layer | Shape | Reached by |
|---|---|---|
| lessons / dreams / mem0 / anchor | curated, distilled, **lossy** | pushed at SessionStart (or `mem0-ops` query) |
| plans (`~/.agent/plans/*/`) | what a session set out to do, its Phases and Results | `kblab recall plans <topic>`; the top 3 for the first prompt are pushed |
| **claude-recall (this)** | verbatim, **lossless** | pulled on demand via Bash |

Push-based distilled signal above; pull-based raw transcripts here. Prefer the
curated layer first; drop to raw recall when the distilled note doesn't have it.

## Commands

```bash
# Full-text / regex search across all transcripts (rg-prefiltered, newest files first)
kblab recall search "privacy overlay" --project dotfiles --since 2026-07-01
kblab recall search "TODO|FIXME"  --regex --role assistant --limit 20
kblab recall search "cred expire" -i --context 160        # case-insensitive, wider snippet

# Recent sessions with their auto-titles (most-recent first)
kblab recall list --project brightsign --limit 20

# Print a full session by id or unique prefix (add --thinking to include reasoning)
kblab recall show 15eeee34

# Counts: typed /commands, Skill calls, subagent spawns, intents, repeated prompts
claude-recall stats --days 30                                  # the default kinds, top 20 each
claude-recall stats --kind skill,slash,body,read,script,mention --top 0  # every sign a skill was used (skill-drift)
claude-recall stats --kind intent --origin interactive         # asks a skill should have caught
claude-recall stats --kind prompt --origin interactive --min 3 # skill candidates (3+ sessions)
claude-recall stats --kind agent --by week --json              # agent use per ISO week

# Token use: API usage per response, and the tool output behind it
claude-recall tool-output --by command --days 7                # which Bash commands fill the context
claude-recall tool-output --by filetype --days 2               # which kinds of file reads fill it
claude-recall tool-calls --days 7 --project dotfiles           # what each call costs in responses

# Answers: tool calls before the first reply to each question the human typed (comms-standard)
claude-recall answer-lag --days 3 --over 5
```

Search filters: `--project` (substring on cwd basename), `--branch` (exact
gitBranch), `--since YYYY-MM-DD`, `--role user|assistant`, `--regex`, `-i`,
`--thinking` (include thinking blocks; excluded by default), `--context N`
(snippet width, default 120), `--limit N` (default 20, newest first; `0` = all),
`--all-files` (no mtime skip, no early stop).

## stats: counting what recurs

`stats` is the one counter for "how often": skill-drift, docs-cleanup and the Monday briefing read it, so do not grep transcripts for a count elsewhere.

- SESSIONS is the headline column. A `/loop` that fires a command 200 times in one session is one session.
- `inter` vs `auto`: `turnOrigin` decides where present (`human` is interactive; a /loop fire, a peer message or a task notification is auto); older records fall back to `entrypoint == sdk-cli` and `isMeta`. Interactive is not proof a person typed it: a session fleet-dispatch starts gets its task as an interactive turn.
- A subagent's Skill and Agent calls count toward its parent session; its dispatch prompt is not a typed prompt.
- Prompts: only the first line, only when it opens with a letter or digit (pasted output does not), harness text skipped. Normalised (paths, URLs, SHAs, numbers masked, filler words dropped, first 8 words) and clustered with typo tolerance. Exact repeats are rare, which is why intents exist.
- Intents: `~/.config/claude-recall/intents.tsv` (override with `CLAUDE_RECALL_INTENTS`) maps phrases to the skills that cover them. Each intent row says in how many of its sessions a covering skill actually ran; a low share means the task gets asked for in words and the skill never fires. Tune the phrases there; it is data, not code.
- `CLAUDE_TRANSCRIPTS` (colon-separated) replaces the transcript roots; the bats suite uses it.
- Speed: `stats` keeps each transcript's events in `~/.cache/claude-recall/stats-<shape>.json` (`CLAUDE_RECALL_CACHE`; one file per set of use kinds and skill names) and reads only what a transcript gained since, so a warm run is about 1.5 s over a month of transcripts and the first run about 5 s (worker processes). A change to claude-recall's code or to the prefix confs it reads starts a new cache file, which `dotfiles-autopull` builds at deploy for the default kinds (`stats --warm`, silent; with the file there it adds what transcripts grew since, plus each transcript's project label so a read opens no transcript for one, and writes nothing when none did), and the `recall-warm` agentctl runner runs the same every 15 minutes on the lease holder, so a plain `stats` read after a deploy or an idle stretch is a warm one; another `--kind` set (skill-drift's) still builds its own file on its first read. The cache is a copy: delete it and the next run rebuilds it, with the same counts. The `bypass`, `denied` and `prerow` kinds read afresh.

## tool-output: where the tokens go

`tool-output` is the transcript token counter: it sums `message.usage` per API response (deduplicated by message id) and every tool result's size, so do not write another transcript scanner for token questions. Cost, merged PRs and start context belong to `kblab usage burn`; `agent-usage tokens` joins the two into a nightly snapshot per day (`.claude/hooks/README.md` "Token usage tracking").

- Totals: input, cache write, cache read and output tokens; context per response; tool result chars (about 4 chars a token).
- `carried` weights each tool result by how many later responses re-read it before a compaction drops it. It is the cost a big result really has, since the whole context is re-read on every turn.
- `--by tool|command` ranks what produces output (`command` is the Bash command head, past env, `cd` and wrappers, with git/gh subcommands, and a past `rtk` rewrite counts under the tool it ran). `--by filetype` ranks file reads (Read, and the file a `sed`/`cat`/`head`/`tail` call names) as `<class> .<ext>`, class one of code, prose, config, output, data, other; `--by kind` splits tool output between main sessions and subagents. `--by session` splits tool output by the session that pays for it (a subagent's parent). Two of tool, command, filetype, kind and session, comma-joined (`--by session,tool`), give a row per pair with a two-item key; `agent-usage tokens` allocates cost per tool from that. `--by day|week|project` splits usage over time.
- `--since`/`--until` take a date (a local day, as `kblab usage burn` reads it) or an ISO time (an exact window, any offset); `stats` and `tool-calls` read them the same way (`search --since` still takes a UTC date, and `--by day|week` buckets by UTC day).
- `--kind hand|dispatched|runner|subagent` keeps one session kind before every cut, totals included (`tool-calls`' kinds, classed once per transcript); a subagent thread counts with its parent's kind, so `--kind hand --by command` is a hand session's whole bill, and `--kind subagent` keeps only those threads.
- Repeat `--by` (`--by project --by command --by session,tool`) to fill several cuts from one scan; `--json` then lists them in `by` and maps each to its rows under `rows`. `--top` applies to every cut.
- `long_runs` (JSON) and the text footer list the stretches between compactions that ran `--long-turns` (default 150) responses or more, top 10 by carried cost.
- `cache_write_by_cause` (JSON) splits cache writes: `start` and `subagent_start` (a transcript's first response), `compaction` (the first after one), `idle_expiry` and `prefix_change` (a miss: under half the prior context read back, after a gap past the TTL of the previous write or without one) and `tail` (the turn's own new content). `context_split` splits context into `start` (the transcript's first context), `tool` (tool output since the last compaction) and `conversation` (the rest). `sessions` is responses per main transcript (p50, p90), with one-response print calls counted apart as `single`; `hook_turns` counts Stop feedback and PreToolUse denies.

## tool-calls: what each call costs

`tool-calls` prices calls instead of output. Every response re-sends the context, so a call's `ctx` is the context of the response after it, and a pattern's `ctx` is the responses it caused. It answers how calls are used per session kind and project; a merged-PR count is `kblab usage burn`'s.

- Session kinds: `subagent` (under `subagents/`), `runner` (`sdk-cli`, or a first command of fleet-lead), `dispatched` (a first command of one-shot, or a first prompt with a `task` line of `.config/agent-panel/typed-prefixes.conf` at column 0: a fleet-dispatch brief, a canary eval; an indented one in a pasted dump stays hand), `hand` (the rest).
- `serial` is an upper bound: two adjacent read-only responses, no failure in the first, and the second asks for nothing the first's results showed.
- `repeat` is an exact call in the same compaction stretch; `repeat_unchanged` has no mutating call between.
- `fail` classes the error text; `retry` says whether the next response reran the same input. `exit` is mostly a failed test or grep doing its job, so read `denied`, `hook` and `zsh` for waste.
- `guards` (JSON, text footer for hand sessions) counts the calls a PreToolUse guard denied, per guard and session kind: each kind has `denials` and `sessions` (distinct sessions with a denial) totals and `rows` per guard with the same two plus the `ctx` of the responses after. `.guards["kind:hand"]` is the hand-only read; an unnamed deny reason is one row, "an unnamed guard".
- `bg_wait` bands each background shell by run time and by whether any other work ran before it woke; `bg_short_idle` is the runs under 10 minutes that nothing else used, by command. Its `ctx` is the start ack plus the wake.
- `reads` counts file reads (Read, or sed, cat, head and tail of a path). `locate_then_read` is a read of lines within 40 of a numbered hit that a grep, rg or Grep in an earlier response of the last 8 calls printed: two round trips where one `rg -n -C 40` could locate and print, priced as the read's own response, the one it would save. A list-only or unnumbered grep, Glob, a hit in another file of the same name or one printed before a write to the file, a name only in the pattern or description, a same-response grep, a whole-file read and a range far from every hit are no pair. `reread_same_lines` is a read of lines this stretch already read with no write to the file between (a non-read-only run resets every non-code file; logs, data and /tmp never count); two pages that share only their boundary line (`sed -n 1,40p`, then `40,80p`) are no re-read, a read that prints nothing new is. `hot_target` is files by the responses their reads caused, calls being the sessions that read each. The nightly snapshot keeps the shares as `locate_read_share` and `reread_share`.
- `causes` (JSON; text tables per dimension) cuts `locate_then_read` by session `kind`, `located_by`, `read_shape`, `file_class` and `skill`, and `reread_same_lines` by the last three; the text kind table adds each kind's pairs per read. `nudge_fires` counts reads the locate-read-nudge hook fired on (deleted 2026-12-29, ar-12125, so these nudge counts only read older transcripts) (its `hook_additional_context` attachment names the read), `locate_unnudged` the located reads it did not fire on (the hook off, in report mode, not shipped yet, or missed), `reread_unnudged` the re-reads it did not fire on (it fired on a re-read too, naming the earlier call), and `nudge_before_*` and `nudge_after_*` the reads and located reads among the 20 reads before and after each fire in the same transcript, so the two shares say whether the nudge changes the next calls (later fired reads count, as they are the calls the nudge failed to change; the text prints n/a for an empty side).
- Read triggers: `read_after_compaction` is the first read in a stretch of a file read before the compaction, `read_after_subagent` the first read in a stretch of a file an Agent report (its result or its task notification) named, `read_rule_doc` a read of a doc a rule tells sessions to read (lessons, ARCHITECTURE.md, plans, planning.md, shepherd orders; `RECALL_RULE_DOC_RE`).
- Message ids dedupe across files here, so totals differ slightly from `tool-output`.

## Find, resume or compact a session: the session registry

Every interactive session registers itself, and a headless call that did work, so it can be found and reopened later; `sessions` is the read side.

- **Registry:** `~/.agent/sessions/{project}/sessions.d/`, a log of one JSON row per Stop (`agent-core seglog read ~/.agent/sessions/{project}/sessions.jsonl` prints it whole): `{session_id, project, transcript, resume, first_prompt, edits, head_commit, updated}`, plus `agentctl` (the runner name) on a runner's row and the cost fields when telemetry answered. The newest `updated` of a `session_id` answers for it, and a row stays after its transcript is gone. It is the agent axis, never `~/.notes/captures`.
- **Captured** by the Stop hook's register step (`sessions stop`) at its first Stop for every interactive session, read-only or not, and for a headless `claude -p` call only when it made an edit call, left a dirty git tree, or is an agentctl runner (`AGENTCTL_NAME` set), because a runner still spends. `edits` counts the edit tool calls.

```
sessions list [project] [--all] [-n N]  # registered sessions, newest first (default: current project, 25 rows)
sessions live                       # only the sessions running right now (~/.claude/sessions/<pid>.json)
sessions resume <id|--pick>         # exec claude-acct run -r <id>, on the account cl would pick
```

- `sessions resume` replaces the current process, so run it only when the user wants to switch into that session; for its content, read `.transcript` from the registry line (or `kblab recall show <id>`), selectively.
- An empty `sessions list` means no session that did work was captured in that project yet, or its transcripts were pruned.

## Notes

- Reads `<dir>/projects` of every account in claude-acct's accounts file (`~/.config/claude-acct/accounts`; `claude-acct link` points each at `~/.claude/projects`, so one dir usually holds them all) and of any other `~/.claude*` config dir, any `.pre-share-<date>/projects` copy that link parked (a session also in an earlier dir is read once), and Claude Cowork's `local-agent-mode-sessions` on macOS when that directory exists. `claude-recall roots` prints each dir with its session count.
- Transcripts are per machine: a session that ran on another fleet machine is only in that machine's dirs, so search it there (`ssh <host> claude-recall search ...`). A session missing here is most often that, not a broken reader.
- Filenames ARE session ids; `show` accepts a unique prefix.
- No index means results are always current - a session you closed a minute ago
  is already searchable. Cost is a fresh read each call. `search` reads files newest
  first and skips what cannot match: a file last written before `--since`, and, once
  `--limit` hits are kept, every file older than the oldest of them. A rare term costs
  about 1s over the whole corpus; a common one with `--since` and a small `--limit` stays
  under 5s (21k transcripts, 25 GB). `--all-files` reads every candidate (a restored
  backup whose mtimes are older than its records).
- Script: `~/.dotfiles/.local/bin/claude-recall` (generic, public repo). It
  reads only the local transcript files and never writes them.

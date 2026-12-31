---
name: context-trim
description: >-
  A fixed-context trim pass: measure what loads every turn, cut duplicate, stale and misplaced text, prove no rule or hard scenario was lost, re-measure. Use for "trim the context", "cleanup/trim pass N", "CLAUDE.md is too big". Stale claims: docs-cleanup.
metadata:
  category: ops
  tags: [context, tokens, claude-md, memory, rules, scenarios]
  system: [notes]
  reviewed: "2026-11-07"
---

# Context trim

One pass that makes the text sent on every request smaller without losing a rule. Read `~/.local/src/docs/analysis-streams.md` first: it is the pass. This file adds only the fixed-context parts.

The size of each part comes from `agent-usage burn --json` (`first_request_parts` per start, `every_request_parts` `context_share` across the window); the bytes of each home from `wc -c`. What must survive comes from the rule register, `~/.config/agentctl/rules.jsonl`, read by `fleet-bench rules`. Restated text comes from `skill-drift --dups`. Budgets are the ones `~/.claude/hooks/agent-core context-guard` warns on.

## Scope and triggers

- The human asks for a trim or "cleanup/trim pass N", or a fixed part grows past its budget.
- After a trim lands, to prove what it saved.

Siblings: stale or wrong claims are `docs-cleanup`; a rule the human just gave is `update-rules`; which skills are listed name-only is `skill-drift --overrides`, run in step 4, its `skillOverrides` put in `.claude/settings.json` by PR. Built-in tool schemas and the system prompt are not ours to cut.

## Parts and their homes

| Part (`agent-usage burn`) | Home | How it lands |
|---|---|---|
| `global_claude_md` | `~/.dotfiles-private/.claude/CLAUDE.md` | private PR, `update-rules` |
| `repo_claude_md` | each repo's root `CLAUDE.md` or `AGENTS.md` | one PR in that repo; another repo's is a queue item for it |
| `memory_md` | `~/.claude/projects/*/memory/MEMORY.md` | edit in place, detail into topic files |
| `preflight` | `sessions preflight` output (`.local/src/fleet/src/session_registry/preflight/`) | public PR |
| `agent_listing` | `.claude/agents/*.md` descriptions, both repos | PR per repo |
| `skill_listing` | skill descriptions (`LONGDESC`, `LISTBUDGET`) | PR per repo |

## Hard scenarios

A hard scenario is a situation where a session without the rule's text does something costly or irreversible. It is a register row with a `scenario` field next to the rule's `anchor`, and `fleet-bench rules --scenarios` lists them as ok, stale or absent. Every invariant row carries one.

- A trim may reword a scenario rule, but it changes the row's `anchor` in the same PR and keeps the decision the scenario needs. It never removes a scenario row or its rule; only the human does.
- `fleet-bench rules --check` is green and the `scenarios=` count is unchanged before and after. The private repo's `tests/rules-register.bats` fails a PR that drops the text of any row sourced there.
- Code review reads each scenario whose source the PR touched against the new text: does what is left still decide that situation?
- A cut that finds a rule with no row adds the row first, so the cut is checked.

## Steps

1. **In flight first,** per the method: a home on another session's open branch waits for the next pass.
2. **Baseline.** `agent-usage burn --days 7 --json` into `~/.cache/context-trim/p<N>/`, `wc -c` on every home above, `fleet-bench rules` (the `scenarios=` line) and `fleet-bench rules --check`. <!-- skill-drift: ignore (the pass directory is made on its first save) -->
3. **Cut by cause,** largest part first, in this order:
   - duplicate: the rule already has a home (`skill-drift --dups` names the winner); delete the copy;
   - restated skill: a procedure or description a skill owns; name the skill instead;
   - wrong layer: text that applies to one repo, one subtree or one procedure moves to that repo's CLAUDE.md, a path-scoped `.claude/rules` file, the skill, or a memory topic file;
   - history: incident narratives, dates and superseded wording; the rule says what is true now and git keeps the rest;
   - padding: words that do not change what a session does. A rule keeps its one-line why.
4. **Prove nothing was lost.** Step 2's register commands again, `skill-drift --overrides` after a listing cut, and, after a cut to the global CLAUDE.md, `~/.dotfiles/.config/codex/splice-shared-rules.py --check ~/.dotfiles-private/.config/rulesync-global/.rulesync/rules/overview.md ~/.dotfiles-private/.claude/CLAUDE.md ~/.dotfiles-private/.config/opencode/AGENTS.md` (the worktree copies while the edit is unmerged; given no paths it exits 2). Then the scenario read in "Hard scenarios". A red is fixed by restoring the text, never by editing the row away.
5. **Land,** one part per PR through `dotfiles-land`, `/code-review high` on any PR that touches a scenario rule.
6. **Re-measure.** Bytes per home now; `agent-usage burn` over the same window length once a week of sessions has the change, queued as an `at:` item per the method.
7. **Report** in `~/.notes/lab/projects/current/agent-runtime/docs/context-trim-p<N>.md` per the method, with one table row per part, where each cut moved, and the scenario count before and after. Queue the next pass per the method.

## Do NOT

- Do not cut a rule because it is long; cut what restates, misplaces or pads it.
- Do not delete a memory, lesson or rule outright when it is only misplaced; move it to its narrower home.

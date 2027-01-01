---
name: update-rules
description: >-
  Add, edit or remove AI assistant rules in the right layer (rulesync, CLAUDE.md, AGENTS.md) and sync. Use for "add a rule", "from now on always X", "update CLAUDE.md", "register a new MCP server". Settings and hooks: update-config.
metadata:
  category: authoring
  tags: [rules, claude-md, sync]
  system: [notes]
  reviewed: "2026-10-29"
---

# update-rules

Edit the rule layer with the correct scope, then sync. This skill picks the right file to touch and runs the fan-out.

## Scope and triggers

Covers adding, editing or removing AI assistant rules in the right layer (rulesync, CLAUDE.md, AGENTS.md) and running the sync.

Use for "add a rule", "from now on always X", "update CLAUDE.md", "register a new MCP server". Settings and hooks: `update-config`.

## The one thing that trips everyone up

**The rule CONTENT lives in the PRIVATE overlay. This SKILL lives in the PUBLIC repo.**

`~/.dotfiles-private` holds every global rule file - `CLAUDE.md`, `AGENTS.md`, and the whole rulesync tree. `~/.dotfiles` holds this skill and the sync script. Under `~/.dotfiles/` there are only this repo's own rules: `AGENTS.md`, which `CLAUDE.md` imports.

There is no `~/.dotfiles/.claude/CLAUDE.md` and no `~/.dotfiles/.config/rulesync-global/`. <!-- skill-drift: ignore (this line asserts these paths are ABSENT) -->

Practical consequence: **a rule change plus a skill change is a cross-repo change = two PRs.** Use `dotfiles-land` to route it.

## Quick decision tree

Ask first: **which repos does this rule apply in, and which tools should obey it?** The placement rule (narrowest layer) is in the global CLAUDE.md "Standards" section; never restate a skill there. The size budgets are in `agent-core context-guard`, which warns on the write. Check `wc -c` before and after.

| Scope | Edit | Affects |
|---|---|---|
| All AI tools (Claude + Codex + Gemini + OpenCode + agy) | a section of `~/.dotfiles-private/.claude/CLAUDE.md` that `overview.md` names with a `<!-- shared: <section> -->` marker | Everything: the sync splices the section into its staged copy of `overview.md` |
| Non-Claude tools only | `~/.dotfiles-private/.config/rulesync-global/.rulesync/rules/overview.md` + run sync | Codex, Gemini, OpenCode, agy |
| Claude-only (user-global) | `~/.dotfiles-private/.claude/CLAUDE.md` | Claude Code (symlinked to `~/.claude/CLAUDE.md`) |
| Codex-only (repo root) | `~/.dotfiles-private/AGENTS.md` | Codex CLI (auto-loaded from repo root) |
| One project | `<project>/CLAUDE.md` (or `@AGENTS.md` plus Claude-only lines when the repo has an AGENTS.md) | Only that repo |
| This dotfiles repo | `~/.dotfiles/AGENTS.md` (public, excluded from stow; Claude-only lines in its `CLAUDE.md`) | Sessions of every CLI in `~/.dotfiles` |
| MCP server for Claude | the committed `.mcp.json` of the repo that uses it, or `~/.dotfiles-private/.claude/mcp-optional/<name>.json` for on-demand use (`claude-mcp <name>`) | That repo / sessions that ask for it |
| MCP server for Codex / Gemini / OpenCode / agy | `~/.dotfiles-private/.config/rulesync-global/.rulesync/mcp.json` + run sync | Those tools' MCP configs |

If the user just says "add this rule" without specifying scope, **ask** before editing - the wrong layer creates drift.

## Files and what they own

```
~/.dotfiles-private/                                       # PRIVATE - all rule content
├── AGENTS.md                                              # Codex root (auto-loaded by Codex from repo root)
├── .claude/CLAUDE.md                                      # Claude user-global -> ~/.claude/CLAUDE.md
└── .config/rulesync-global/                               # -> deployed as ~/.config/rulesync-global
    ├── rulesync.jsonc
    └── .rulesync/
        ├── rules/overview.md                              # non-Claude rules + markers for the shared sections of CLAUDE.md
        └── mcp.json                                       # Shared MCP server definitions

~/.dotfiles/                                               # PUBLIC - machinery, no rule content
├── .claude/skills/update-rules/SKILL.md                   # this file
└── .local/src/fleet/src/core_cli/ai_sync/                 # the fan-out: agent-core ai-sync run
```

The sync (`agent-core ai-sync run`) reads `$RULESYNC_ROOT` (default `~/.config/rulesync-global`, the stow symlink to the private tree), stages a copy, and runs `rulesync generate`.

What it writes, and what it explicitly does NOT:

- Writes, under its own `$CODEX_HOME` (default `~/.codex`) and `$GEMINI_HOME` (default `~/.gemini`): `$CODEX_HOME/AGENTS.md`, `$CODEX_HOME/config.toml` (managed block only), `$GEMINI_HOME/GEMINI.md` and `$GEMINI_HOME/settings.json` (only when rulesync emits Gemini output; otherwise it prints "Gemini: skipped"), for agy `$GEMINI_HOME/config/rules/fleet.md`, `$GEMINI_HOME/config/skills.json` (the Claude skill corpus by path) and `$GEMINI_HOME/config/mcp_config.json`, plus `~/.config/opencode/AGENTS.md` and `~/.config/opencode/opencode.json`. Its closing summary lines are the full list. These files exist only once the sync has run on that host, whether or not the CLI is installed: to inspect output without touching a live home, point `CODEX_HOME` and `GEMINI_HOME` at a scratch dir.
- `~/.config/opencode/` is stowed from `~/.dotfiles-private`, so the opencode output is tracked: commit it in the PR that changes the rule. From a worktree, point the sync at it: `RULESYNC_ROOT=<wt>/.config/rulesync-global OPENCODE_HOME=<wt>/.config/opencode`. Why: left uncommitted from 2026-09-25 to 2026-11-02, it sat stale in git and dirty in the main checkout.
- Does NOT write: `~/.claude/CLAUDE.md` (a symlink into `~/.dotfiles-private/.claude/`; editing the private file IS the deploy) or any Claude MCP config.
- `CLAUDE.md` is the one source of the shared sections: never copy one into `overview.md`, add a marker (`tests/unit/rules_shared_block.bats`). From a worktree also set `RULES_CLAUDE_MD=<wt>/.claude/CLAUDE.md`, and commit the regenerated opencode `AGENTS.md` with any change to a shared section: the private pre-commit runs `splice-shared-rules.py --check` on the staged files and blocks the commit until it does.

## Running the sync

```bash
agent-core ai-sync run
```

`agent-core autopull` runs the same sync after a pull that moved one of its inputs, so a merged rule change reaches every tool on every host without a hand run. A hand run from a worktree runs the installed binary: build the branch's `agent-core` first to try an unmerged change to the sync itself.

`rulesync` may not be on PATH. The sync resolves it itself, in order: `$RULESYNC_BIN` (only when set and executable, else it falls through silently) -> `command -v rulesync` -> the installer's default, `.rulesync/bin/rulesync` in the home directory (absent until the install one-liner the sync prints has run; with none of the three a hand run exits 1 and autopull's run skips the rules part). If you invoke rulesync directly (a dry run, say), use the full path or export `RULESYNC_BIN` - a bare `rulesync` fails with "command not found" when it is not on PATH.

If `~/.config/rulesync-global` is absent (a public-only machine with no private overlay), the script prints a notice and skips rather than failing.

## Workflows

### Before any add: subtract first

Every add below starts here (global CLAUDE.md, Subtract First).

1. Find the copies: `skill-drift --dups` lists every line already restated across homes (global and repo CLAUDE.md, AGENTS.md, shared docs, runbooks, skills, roles, lessons, memory, anchors) with the winner by `~/.config/agentctl/instruction-homes.json`; run it before and after the edit and the pair count must not rise. It finds near-verbatim copies only, so also grep the rule's keywords in the repo's `docs/` and the rulesync tree above, which it does not scan.
2. If an existing rule covers it, rewrite that one; do not add a second. If the new rule supersedes or contradicts one, delete the old one in the same commit. A copy in a lower layer becomes a one-line pointer or goes.
3. Record `wc -c` before and after for each file touched. The commit or PR body has a `Removes:` line naming what went, or one line on why nothing could. At a budget (`agent-core context-guard` warns), make room by deleting, never by squeezing wording.

### Add a rule that applies to every AI tool

1. Open `~/.dotfiles-private/.config/rulesync-global/.rulesync/rules/overview.md`.
2. Append to the appropriate section (Operating Model, Workflow Expectations, Verification, Writing Style, Artifact Placement, Infrastructure Questions, Prefer skills, Agent Delegation, Project Mapping, Compact Handoff). Keep it terse - one bullet, with rationale only when non-obvious.
3. Run the sync (above).
4. Claude does not read the overview (the sync skips Claude), so a rule every tool must obey also goes in `~/.dotfiles-private/.claude/CLAUDE.md`, in the same words. Until a sync step generates that block from the overview, the two copies are kept by hand: change both in the same commit.
5. Commit in the **private** repo: `rulesync: add <one-line summary>`.

### Add a Claude-only rule (eval, lessons, plan-mode behavior)

1. Edit `~/.dotfiles-private/.claude/CLAUDE.md`. Live for the next Claude session - no sync (the symlink IS the deploy).
2. If the rule is general enough for the shared layer, prefer the rulesync path above instead.

### Add a Codex-only rule

1. Edit `~/.dotfiles-private/AGENTS.md`. No sync runs against this file - it is the Codex *repo root* file. The sync writes `$CODEX_HOME/AGENTS.md`, a **different** copy generated by rulesync from the shared overview.
2. If the rule should reach Codex's home dir, put it in the rulesync overview instead.

### Add a project-specific rule

1. Use `<project>/CLAUDE.md` (Claude) or `<project>/AGENTS.md` (Codex / others). Don't put project-only rules in the dotfiles layer.
2. For project-specific *corrections* (the kind that come from a user redirect), use `~/.agent/lessons/{project}.md` instead - the SessionStart hook injects a digest of them.

### Register a new MCP server

1. For Claude: add it to the committed `.mcp.json` of the repo that uses it (the rule is in the global CLAUDE.md "Standards"; `enableAllProjectMcpServers` in settings.json approves it). Not `claude mcp add -s user`, and not a `.mcp.json` above the repos either: Claude Code walks up from the cwd, so that too starts the server in every session. A server most sessions do not need goes in `~/.dotfiles-private/.claude/mcp-optional/<name>.json` and loads with `claude-mcp <name>`.
2. For Codex / Gemini / OpenCode: edit `~/.dotfiles-private/.config/rulesync-global/.rulesync/mcp.json` and run the sync.
3. Restart any tool already running to pick up the change.

### A new skill and CLAUDE.md

Skills are not listed in CLAUDE.md: skill descriptions are injected (kept short by `skill-drift --lint`), and that is the index. When a new skill collides with an existing one, each description names the other (for example "Whole app: ui-audit."); CLAUDE.md gets no line. A skill that replaces another deletes the old one in the same PR; there is no "retired" list to keep.

### Remove a rule

1. Locate it - its home is one of the three files (or a project repo):
   ```bash
   grep -n "<keyword>" ~/.dotfiles-private/.claude/CLAUDE.md \
                       ~/.dotfiles-private/AGENTS.md \
                       ~/.dotfiles-private/.config/rulesync-global/.rulesync/rules/overview.md
   ```
2. Remove the bullet, leave neighboring sections untouched.
3. Grep the lower layers (same list as "Before any add") for copies or pointers to it and remove those too, or the copy keeps the rule alive.
4. Run the sync if the file was the rulesync overview or `mcp.json`.

### Audit drift between layers

```bash
# Shared overview vs the Claude file (shared rules must match word for word)
diff -u ~/.dotfiles-private/.config/rulesync-global/.rulesync/rules/overview.md \
        ~/.dotfiles-private/.claude/CLAUDE.md

# Codex root vs the shared overview
diff -u ~/.dotfiles-private/AGENTS.md \
        ~/.dotfiles-private/.config/rulesync-global/.rulesync/rules/overview.md

# Are the generated files stale relative to the source?
agent-core ai-sync run
git -C ~/.codex diff --stat; git -C ~/.gemini diff --stat
```

For drift between the rules and *reality* (paths that moved, retired skills still advertised), that is `skill-drift` and the `docs-cleanup` skill, not this one.

## Style rules for new bullets

- Lead with the imperative or the fact, not throat-clearing.
- Add a `Why:` clause only when the rationale isn't obvious from the rule itself.
- Don't reference today's task / commit / PR - rules outlive incidents.
- Don't duplicate across layers, except the shared-overview copy in the global CLAUDE.md (Claude cannot read the overview).
- Plain ASCII, no hard-wrapping (the house writing style - it is itself one of these rules).

## What this skill does NOT do

- Settings, permissions, hooks, env vars -> `update-config` skill.
- Per-correction lessons -> write directly to `~/.agent/lessons/{project}.md`. The SessionStart hook injects them; no rule-layer change needed.
- User preferences that should ride across projects -> `mem0-ops` skill, not the rule layer.
- Project runbooks -> the project repo's docs, not CLAUDE.md or AGENTS.md.
- Auditing/polishing the skills themselves -> `docs-cleanup` (Skills).

## Verification after a change

- **Shared-layer edits:** the sync script exits 0 and modifies the expected files. Check `git -C ~/.codex diff` and `git -C ~/.gemini diff`.
- **Claude-only edits:** confirm the symlink resolves to the file you edited, so you know the edit is live:
  ```bash
  readlink -f ~/.claude/CLAUDE.md   # -> ~/.dotfiles-private/.claude/CLAUDE.md
  ```
  Then open a new Claude session and check the rule appears in the CLAUDE.md system-reminder block.
- **MCP additions:** list servers in the target tool (`claude mcp list`) and confirm the new one is enumerated.
- **Global CLAUDE.md edits:** `wc -c` is under the budget (`agent-core context-guard` warns on the write when it is not), no larger than before unless the add could not be paid for, and `skill-drift` reports no new `GHOST`.
- **Landing:** rule content is private, this skill is public. `dotfiles-land` splits a cross-repo change into two PRs.

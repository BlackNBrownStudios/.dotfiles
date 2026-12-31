# Codex and opencode config

`sync-ai-global-config.sh` is the one writer of the Codex, opencode, Gemini and agy homes. Run it after changing anything here, in the rulesync source, or in `~/.claude/skills` (`codex-sync` is an alias; the post-commit hook runs it for a commit in the main checkout that changes this script, never in a worktree).

## What each tool gets

| Piece | Claude Code | Codex | opencode | agy |
|---|---|---|---|---|
| Rules | `~/.claude/CLAUDE.md` (stow) | `~/.codex/AGENTS.md`, from rulesync plus the sections spliced from CLAUDE.md | `~/.config/opencode/AGENTS.md`, the same file | `~/.gemini/config/rules/fleet.md`, the same file as an always-on rule |
| Skills | `~/.claude/skills` (stow) | `~/.codex/skills/<name>`, one link per Claude skill (`sync-codex-home.sh`) | reads `~/.claude/skills` itself | `~/.gemini/config/skills.json` declares `~/.claude/skills` |
| Agents and commands | `~/.claude/agents`, `~/.claude/commands` | none: Codex has no agent definitions or command files | mirrored by `sync-opencode-claude-assets.sh` | none |
| Session preflight | SessionStart hook | SessionStart hook in `~/.codex/hooks.json` | `plugins/preflight.ts` (private repo) | none |
| Shell guards (hand_methods, walker-guards: forge, checkout, release, scratch-rm, gh-login, shared-state, block-pip, block-poll, skip; python-write-guard is Claude only) | PreToolUse hooks | PreToolUse `Bash` hooks in `~/.codex/hooks.json` | hand_methods only: `plugins/shell-guards.ts` (private repo) runs it before each shell call and rejects a denied one | none; a fleet run is held by its srt jail |
| Queue item close check | Stop checks | Stop hook `agent-queue codex-stop`: a fleet run whose item is still running with no PR gets one more turn to close it | none | none |
| Stop gate (the git check) | Stop hook `sessions stop` | the same program with `--checks-only`, before `agent-queue codex-stop`: a red check blocks the stop; the post phase (session register, asks, wind-down) is Claude's only | none | none |
| Command denies | `permissions.deny` in settings.json | the same list, twice over: `~/.codex/rules/claude-deny.rules` (`sync-codex-home.sh`), one execpolicy `forbidden` rule per whole-word `Bash(...)` deny, which binds even under `--dangerously-bypass-approvals-and-sandbox` and with hooks untrusted; and the PreToolUse hook `deny-list-guard.py`, which applies every entry with Claude's glob meaning, so the `# narrowed:` and `# skipped:` ones bind too | none | `permissions.deny` in `~/.gemini/antigravity-cli/settings.json`, written by the sync: one `command(<prefix>)` per whole-word `Bash(...)` deny plus `read_file`/`write_file` on the credential files (globbed entries are skipped); the key comes from the binary's settings struct and no live deny has exercised it; a fleet run is also held by its srt jail |
| Other hooks (plan gates, compact-prep, agent-ask settle-hook, edit guards) | yes | none: they read Claude transcripts or Claude-only tools | none | none |
| Model and project docs | settings.json | `config.owned.toml` here: its keys (`model`, `project_doc_fallback_filenames`) head `~/.codex/config.toml` and replace the human's copies; a repo's CLAUDE.md is read only where it has no AGENTS.md | n/a | models in `harnesses.json`; a repo's `GEMINI.md` or `AGENTS.md` only, no CLAUDE.md fallback |
| MCP servers | each repo's `.mcp.json` | user scope, from rulesync (`codex mcp list`) | user scope, from rulesync, translated by the sync from its 1.x map to `opencode.json` `mcp.servers` | `~/.gemini/config/mcp_config.json`, from rulesync in agy's own shape |

`hooks.json` here is the source for `~/.codex/hooks.json`: `$HOME` is filled in, and the sync refuses to write it when a command names a script that is not there (`tests/unit/codex_home_sync.bats`). A pull that changes it renders it (`.githooks/post-merge`). Codex runs a hook only once it is trusted, and a changed `hooks.json` is untrusted again: an interactive `codex` asks, and fleet launches (`fleet-dispatch`) pass `--dangerously-bypass-hook-trust`.

## Troubleshooting

| Symptom | Cause and fix |
|---|---|
| `Codex hooks: not written, these scripts are not there` | A hook in `hooks.json` names a moved or deleted script. Fix the path here; the old `~/.codex/hooks.json` is left in place until then. |
| `Codex rules: ... execpolicy rejects the rendered rules` | A deny entry rendered into a rule Codex cannot parse. The old `claude-deny.rules` stays in place (one bad file would drop every rule); fix the entry in `~/.claude/settings.json` or the translation in `sync-codex-home.sh`. |
| A command Claude denies runs in Codex | Its entry is a `# narrowed:` or `# skipped:` line in `~/.codex/rules/claude-deny.rules` and the hooks are not trusted, so only execpolicy ran (open `codex` once and trust them). A flag after other words (`git push origin --force`) matches neither harness. |
| A skill is missing in Codex | It has no `SKILL.md` at the top of its dir in `~/.claude/skills`, or `~/.codex/skills/<name>` is a real directory (the sync never links over one). |
| `rmcp_client` or `codex_hooks` in `config.toml` | Left by an older sync. The current sync drops both from `[features]`. |
| `codex exec` logs HTTP 401 / `token_expired` at startup | Not an MCP server: a Codex app-server daemon (`codex app-server ... --managed-daemon`) started before the last `codex login` still holds the old token. Restart it (quit and reopen the Codex app, or end that process); agents do not touch auth state. |
| Hooks stopped firing after a sync | `hooks.json` changed, so Codex no longer trusts it. Open `codex` once and trust the hooks; fleet runs bypass trust. |
| `Codex is ignoring N unrecognized configuration settings` | `type` and `description` keys on `[mcp_servers.*]` from rulesync. The sync strips them from the managed block. |

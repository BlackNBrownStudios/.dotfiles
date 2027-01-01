# dotfiles

Rules for this repo only, read by every CLI (Claude through `CLAUDE.md`; Codex, opencode and agy directly). Which layer any other rule goes in, and the sync: the `update-rules` skill.

## Two repos, both stowed

- This public repo (`~/.dotfiles`) and the private overlay (`~/.dotfiles-private`) are both stowed into `$HOME`. The public `.gitignore` (`git check-ignore`) plus a grep for private content decides which repo a file belongs in; `dotfiles-land` routes a change, backed by the leak scan `.githooks/sensitive-tokens.txt` here and the secret scan `.githooks/secret-patterns.txt` there. A change that touches both is two PRs, always.
- Global rule content is private: the global `CLAUDE.md`, the private `AGENTS.md` and the rulesync tree live in `~/.dotfiles-private`.
- Stow links point at the main checkout, so worktree edits are NOT deployed. Run a script by its path inside the worktree, and do not assume the one on PATH is the one you just edited.
- This file, `CLAUDE.md` and `.claude/rules` are in `.stow-local-ignore`: stowed, they would load into every session under `$HOME`.

## Operating model

- Shared rules and MCP definitions for non-Claude tools: `~/.dotfiles-private/.config/rulesync-global/`, fanned out by `agent-core ai-sync run` (it skips Claude by design; `agent-core autopull` runs it when a pull moves one of its inputs).
- Runtime state stays in each tool's home (`~/.codex`, `~/.claude`, `~/.gemini`, `~/.config/opencode`) and in `~/.agent/`, never in this tree.

## Path-scoped rules

- `.claude/rules/agent-runtime.md` (agentctl, fleet-*, budgets, pipelines, outcomes, dream) and `.claude/rules/skill-corpus.md` (skills, commands, agents) load by their `paths:` frontmatter, only in Claude; any other CLI working there reads them first. `tests/unit/claude_rules.bats` checks each glob matches a file.

## Tests: CI is the gate

- An agent session never runs a test suite or compiles Rust on the workstation (`cargo` build, check, clippy, test, run; `cargo fmt` is fine; `remote-build-guard.py` denies the rest): the PR's CI run is the test run, the merge queue runs the full suite, and `kblab land merge` waits for it. One named test file and `tests/lint.sh --changed` may run here to iterate (the `shell-test-harness` skill). Why: agent bats runs held the workstation at load 40 and held dispatch (2026-11-23, ar-4846).

## Hard limits on budgets

- Do not refuse `cl`, a hand start or a running session, or add a deny or a blanket model or effort downgrade; choosing a model per task by `model-lane`, or lowering a lane's budget in its conf, is fine. Why: the human's asks (2026-10-20, 11-01, 11-05): limits never cut off their own work, and every automated call runs on a computed budget. The mechanism: `.claude/rules/agent-runtime.md`.

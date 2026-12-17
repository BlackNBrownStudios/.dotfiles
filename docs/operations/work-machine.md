# Work machine

A work machine carries only a clean core of this repo: shell, editor, terminal, desktop, and a Claude Code config with the core rules and no fleet hooks. Nothing of the private overlay or the agent fleet is linked, run or scheduled there, and Claude runs only under the work organization's login.

## How a machine becomes one

1. Write the role file, which no repo tracks:

   ```sh
   mkdir -p ~/.config/dotfiles
   printf 'DOTFILES_ROLE=work\nCLAUDE_ORG="<work org name, as /status shows it>"\n' > ~/.config/dotfiles/machine.env
   ```

2. Run `~/.dotfiles/.local/bin/work-deploy` to see the plan, then `work-deploy --apply`. It links every row of `work-machine/manifest` and removes every other link into `~/.dotfiles` or `~/.dotfiles-private`. A real file in the way is reported as CONFLICT and left alone.
3. Open a new shell. `cl` and `claude` now start only when `~/.claude.json` is logged in to `$CLAUDE_ORG`.

## What changes on a work machine

| Tool | On a work machine |
|---|---|
| `work-deploy` | the deployer: links the manifest, removes everything else |
| `dotfiles-deploy`, `skill-deploy` | refuse to run (exit 2) and name `work-deploy` |
| `dotfiles-autopull` | pulls only `~/.dotfiles`, then runs `work-deploy --apply --quiet`; no private overlay, skills, Rust builds, runners or timers |
| `cl` | plain `claude` in plan mode on the one logged-in account, bypass in the Shift+Tab cycle; no `claude-acct`, no Lazer |
| Claude hooks | the global config runs only large-read-guard; this repo's own `.claude/settings.json` hooks run when Claude works in `~/.dotfiles`, so the manifest links `.claude/hooks/` and `review-findings` |
| `claude`, `cl` | refuse to start when logged in to another organization, naming both; `auth`, `mcp`, `update`, `doctor` and `--version` always run |

The role is read from `~/.config/dotfiles/machine.env` by `.local/lib/machine-role.sh` (scripts) and `.ai-rc` (the shell). No file means a personal machine, and nothing changes.

## Adding something to a work machine

Add a row to `work-machine/manifest`, land it, and let autopull (or `work-deploy --apply`) link it. The row forms are in `work-deploy --help`. The core Claude files are `.claude/core/CLAUDE.md` and `.claude/core/settings.json`. `tests/unit/claude_core_settings.bats` keeps the core settings' env and deny list in step with `.claude/settings.json`.

## Troubleshooting

| Symptom | Cause and fix |
|---|---|
| `claude: logged in to '<org>', and this work machine runs only '<org>'` | Claude holds another account's login. Run `claude auth login` and pick the work organization, then start again. |
| `dotfiles-deploy: this is a work machine` | Expected. Use `work-deploy`. |
| `CONFLICT ~/<path>` from work-deploy | A real file sits where the manifest wants a link. Move it aside, then `work-deploy --apply`. |

# Work machine

A work machine carries only a clean core of this repo: shell, editor, terminal, desktop, and a Claude Code config with the core rules and no fleet hooks. The fleet's own tools (`tmx`, `wt`, `tmux-tags`, the `/one-shot`, `/go` and `/wind-down` skills and the wind-down hooks) are not linked: the human, 2026-12-29, uses almost none of them there. Nothing of the private overlay or the agent fleet is linked, run or scheduled there, and Claude runs only under the work organization's login.

## How a machine becomes one

1. Write the role file, which no repo tracks:

   ```sh
   mkdir -p ~/.config/dotfiles
   printf 'DOTFILES_ROLE=work\nCLAUDE_ORG="<work org name, as /status shows it>"\n' > ~/.config/dotfiles/machine.env
   ```

2. Run `~/.dotfiles/.local/bin/work-deploy` to see the plan, then `work-deploy --apply`. It pulls `~/.dotfiles` (fast-forward only), links every row of `work-machine/manifest`, and records those links in `~/.config/dotfiles/work-links`; a later run removes a recorded link whose row the manifest dropped. With no record yet, the absolute links into `~/.dotfiles` already in `$HOME` are the record. A real file in the way is reported as CONFLICT and left alone. <!-- skill-drift: ignore (paths on a work machine only) -->
3. Open a new shell. `cl` and `claude` now start only when `~/.claude.json` is logged in to `$CLAUDE_ORG`.

## What changes on a work machine

| Tool | On a work machine |
|---|---|
| `work-deploy` | the deployer, in macOS's own bash 3.2: pulls, links the manifest, removes the links of dropped rows. Each interactive `.zshrc` start runs it with `--apply --quiet` in the background, which tries a pull at most every 6h and appends what it reports (changes, conflicts, a failed pull) to `~/.cache/work-deploy.log` <!-- skill-drift: ignore (paths on a work machine only) --> |
| `dotfiles-deploy`, `skill-deploy` | Rust fronts of the fleet crate, not built there; a build of either refuses to run (exit 2) and names `work-deploy` |
| `dotfiles-autopull`, `rgs` | not linked; `dotfiles-autopull` run from the checkout hands over to the deployer |
| `cl` | plain `claude` in plan mode on the one logged-in account, bypass in the Shift+Tab cycle; no `claude-acct`, no Lazer |
| Claude hooks | `~/.claude/settings.json` is `.claude/settings.json`, this repo's project file, so the same file applies when Claude works in `~/.dotfiles`: it runs large-read-guard and failed-output-note only, and the manifest links those two hooks and `hooklib.py`. The fleet file (`.claude/fleet/settings.json`), its Stop coordinator and the other hooks stay off |
| tmux | `~/.tmux.conf` is `work-machine/tmux.conf`: it sources the shared `.tmux.conf` and unbinds every key and hook that calls a fleet tool (`tmx`, `wt`, `tmux-tags`, the fleet panels), so a bare `tmux` starts the default server and no key errors |
| `/one-shot`, `/go`, `/wind-down`, `tmx`, `wt` | not linked |
| `claude`, `cl` | refuse to start when logged in to another organization, naming both; `auth`, `mcp`, `update`, `doctor` and `--version` always run |

The role is read from `~/.config/dotfiles/machine.env` by `.local/lib/machine-role.sh` (scripts), `.ai-rc` (the shell) and the deploy fronts (`fleet/src/deploy`). No file means a personal machine, and nothing changes.

## A new job

Everything per job is configuration; the skills and tools are the same on every work machine.

1. Write the role file (above), with the new job's `CLAUDE_ORG`.
2. In `~/.dotfiles/.config/notes/config.toml` (machine-local, from `config.toml.example`), add the job's `[profile.<job>]` with its notes root, and a `hostname_map` row mapping this host to it. Check: `notes path` prints a daily note under that root, and `notes projects` lists the job's projects. <!-- skill-drift: ignore (paths on a work machine only) -->
3. `work-deploy --apply`; it exits 2 with `not a work machine` when the role file is wrong.

## Adding something to a work machine

Add a row to `work-machine/manifest`, land it, and let the next shell start (or `work-deploy --apply`) link it. `tests/unit/work_deploy.bats` fails a row that names no path in the checkout. The row forms are in `work-deploy --help`; a directory row may end in `:!<path>` pathspecs that leave files out of it, which is how the fleet's tmux scripts and the wind-down Stop hook stay off. The core Claude files are `work-machine/CLAUDE.md` and the repo's project file `.claude/settings.json`. `tests/unit/claude_core_settings.bats` keeps the core settings in step with the fleet's `.claude/fleet/settings.json`. `tests/unit/work_manifest_calls.bats` fails when a linked shell, settings or tmux file calls a `.local/bin` tool the manifest does not list (guard the call with `command -v`, or leave it out), and `tests/ui/work_tmux.bats` starts tmux on the work config and fails when a key or hook still names one: a new fleet key in `.tmux.conf` needs an `unbind` in `work-machine/tmux.conf`.

## Troubleshooting

| Symptom | Cause and fix |
|---|---|
| `claude: logged in to '<org>', and this work machine runs only '<org>'` | Claude holds another account's login. Run `claude auth login` and pick the work organization, then start again. |
| `dotfiles-deploy: this is a work machine` | Expected. Use `work-deploy`. |
| `CONFLICT ~/<path>` from work-deploy | A real file sits where the manifest wants a link. Move it aside, then `work-deploy --apply`. |
| `pull failed, deploying the checkout as it is` (in its log) | The fast-forward refused (local commits or edits in `~/.dotfiles`) or the network was down. Fix the checkout (`git -C ~/.dotfiles status`), then deploy again with `--apply`. |
| `FAILED to remove ~/<path>` | The link of a dropped row could not be removed, often a directory you cannot write. It stays in the `work-links` record, so fix the cause and the next `--apply` run removes it. |
| A link of a dropped row stays, with no FAILED line | It is not in the `work-links` record (made by hand, or relative). Remove it by hand. |

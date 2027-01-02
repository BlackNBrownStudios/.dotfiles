# Dotfiles

Personal dotfiles managed with GNU Stow. Beyond plain config, this repo also hosts the source-of-truth for a multi-tool agentic shell (Claude / Codex / Gemini / OpenCode), an installer for fresh Linux/macOS/Windows-WSL machines, and a handful of local utilities.

## Layout

The tree mirrors `$HOME`. What each top-level entry holds is the table in [docs/architecture.md](docs/architecture.md#layout), which `tests/lint.sh` checks against the tree.

## Cockpit (tmux)

The tmux cockpit (`.tmux.conf`, `.local/src/tmux/`, `.config/tmux-servers/`) has its own docs: [overview](docs/overview.md), [architecture](docs/architecture.md), [deploy](docs/operations/deploy.md), and the key table in `.local/src/tmux/README.md`.

- Build: nothing for the scripts. The Rust parts (`agent-panel`, `hub`) are built by the installer, or `cargo build --release` in their crate under `.local/src/`.
- Run: `stow --no-folding .`, then `tmx ensure hub` and `tmx hop hub`. `Prefix+r` re-reads the config.
- Test: a PR's CI runs a fixed set (lint, the Rust crates, `tests/broad.txt`, the bats files it edits, `tests/pins.txt`'s files for the paths it changes) and the merge queue runs every test once, and an agent session runs no suite but those (one named file to iterate passes). In your own terminal: `make -C tests bootstrap` once, then `make -C tests test-files FILES="$(tests/pr-files.sh unit origin/main | xargs)"` (the unit files the PR CI runs for the change, host-safe; `test-fast` runs every file). The tmux ui tier runs only in the container: `make -C tests test-ui`.
- Standards: `.local/src/tmux/CONVENTIONS.md` (panel rules, each with the test that enforces it).

## Agent runtime

The agent fleet (`agentctl` runners, `agentctl-run`, `agent-queue`, `fleet-dispatch`, `fleet-sessions`, `agent-land`, `agent-ask`) has its own docs: [overview](docs/overview.md#agent-runtime), [architecture](docs/architecture.md#agent-runtime), [deploy](docs/operations/deploy.md#deploying-agent-runtime). Runner confs and runbooks are in the private overlay, at `~/.config/agentctl/`.

- Build: nothing for the scripts. The views (`agent-web`, `hub`, `agent-panel`) are built by the installer, or `cargo build --release` in their crate under `.local/src/`.
- Run: `stow --no-folding .` in both repos, then `agentctl reload` and `agentctl list`. `agent-hold set runners "<why>"` (from an agent session add `--until "+4 hours"`) stops every oneshot runner on every machine, `agent-hold release runners` lifts it.
- Test: a PR's CI is the test run (an agent session runs at most one named file here). In your own terminal: `make -C tests bootstrap` once, then `make -C tests test-files FILES="$(tests/pr-files.sh unit origin/main | xargs)"` for your change, or `make -C tests test-files FILES=unit/runner_contract.bats` for one file. `make -C tests test-rust` covers the crates.
- Standards: [`.local/src/docs/standards.md`](.local/src/docs/standards.md) (each invariant with the test that holds it).

## Submodules

Tracked in `.gitmodules`:

| Submodule | Path | Description |
|---|---|---|
| [android-suite](https://github.com/Kblack0610/android-suite) | `.local/src/android-suite/` | Android device provisioning and debloating |
| [gungan-speak](https://github.com/Kblack0610/gungan-speak) | `.local/src/gungan/` | Gungan voice / TTS helpers |
| [muxpoon](https://github.com/Kblack0610/muxpoon) | `.local/src/muxpoon/` | tmux plugin: pinned windows, jumped to by key |

(`.claude/` and `.local/src/tmux/` are plain directories, not submodules.)

## Installation

```bash
git clone --recursive https://github.com/BlackNBrownStudios/.dotfiles.git ~/.dotfiles
cd ~/.dotfiles
stow .
```

Already cloned without `--recursive`?

```bash
git submodule update --init --recursive
```

For a full machine bootstrap (packages, dotfiles, AI configs, hooks), use the installer that matches the host:

```bash
~/.dotfiles/.local/src/installation_scripts/install.sh           # autodetect
# or run the OS-specific entry directly:
~/.dotfiles/.local/src/installation_scripts/linux/install_arch.sh
~/.dotfiles/.local/src/installation_scripts/linux/install_debian.sh
~/.dotfiles/.local/src/installation_scripts/linux/install_wsl.sh
~/.dotfiles/.local/src/installation_scripts/mac/install_mac.sh
```

The package catalog is in `installation_scripts/packages.conf`; OS-specific scripts source `base_functions.sh`. See `installation_scripts/README.md`.

### Manual reqs not handled by the installer

- [Floorp](https://floorp.app/en) (Firefox-based browser)
- [Kitty Terminal](https://sw.kovidgoyal.net/kitty/binary/) ([icon](https://github.com/DinkDonk/kitty-icon))
- [Stow](https://formulae.brew.sh/formula/stow)
- [zsh](https://github.com/ohmyzsh/ohmyzsh/wiki/Installing-ZSH) + [oh-my-zsh](https://ohmyz.sh/#install)
- oh-my-zsh plugins (clone into `~/.oh-my-zsh/custom/plugins`):
  [zsh-autosuggestions](https://github.com/zsh-users/zsh-autosuggestions),
  [zsh-syntax-highlighting](https://github.com/zsh-users/zsh-syntax-highlighting)
- [Hack font](https://sourcefoundry.org/hack/) + [Nerd Font Symbols](https://www.nerdfonts.com/font-downloads) (Kitty doesn't need a patched font, symbols-only is enough)
- [Neovim](https://github.com/neovim/neovim/blob/master/INSTALL.md), [tmux](https://github.com/tmux/tmux/wiki), [fzf](https://github.com/junegunn/fzf), [ripgrep](https://github.com/BurntSushi/ripgrep), [lazygit](https://github.com/jesseduffield/lazygit)

After cloning + reqs, run `stow .` to symlink everything into `~`.

## Post-stow setup

Some configs can't be symlinked (random profile names). Run these after stow:

```bash
~/.dotfiles/.config/firefox/install.sh   # Floorp/Firefox bottom tabs + Catppuccin
```

## Updating submodules

```bash
git submodule update --remote --merge                          # all
git submodule update --remote .local/src/android-suite         # one
```

## Shared AI configuration (Claude / Codex / Gemini / OpenCode)

Shared rules and MCP server definitions live once in `.config/rulesync-global/.rulesync/` and fan out to each tool's home directory.

```bash
# install rulesync (one-time)
curl -fsSL https://github.com/dyoshikawa/rulesync/releases/latest/download/install.sh | bash

# sync to ~/.claude, ~/.codex, ~/.gemini, ~/.config/opencode
agent-core ai-sync run
```

Editing rules: change `.config/rulesync-global/.rulesync/rules/overview.md` (canonical) or `AGENTS.md` (Codex root) and re-run the sync. There's also an `update-rules` skill that handles the right-scope-and-sync flow — see "Claude harness" below.

## Claude harness (`.claude/`)

This dir is loaded by Claude Code as the project's harness layer:

- **`.claude/CLAUDE.md`** — workflow rules (plan-first, verification, lessons loop, memory routing).
- **`.claude/agents/`** - subagents, each with an explicit tool ceiling: the generic specialists here (`deep-research-agent`, `technical-writer`, `quality-engineer`, `root-cause-analyst`, `security-engineer`, `compliance-counsel`); the `kb-*` delivery pipeline and `release-coordinator` live in the private overlay. Which ones actually run: `claude-recall stats --kind agent`.
- **`.claude/skills/`** — domain skills invoked by name; the canonical index is the list in `.claude/CLAUDE.md`, which spans both this repo and the private overlay.
- **`.claude/commands/`** - two slash commands, `dream` and the private overlay's `remember`. Everything else is a skill.

  These counts are load-bearing only as a rough orientation — treat `ls ~/.claude/{agents,skills,commands}` as the truth, since the live registry merges this repo with the private overlay.
- **`.claude/hooks/`** - the Stop hook is `sessions stop` (the fleet crate's `stop_hook/`): the git check, then session register, plan sync to `~/.agent/plans/{project}/`, anchor regen, the ask-filed and item checks, and wind-down. Plus PreToolUse guards such as `walker-guards.py` (the Bash guards in one process) and `large-read-guard.py`. Topology and the per-script list: `.claude/hooks/README.md`.
- **`.claude/fleet/settings.json`** - the fleet's Claude settings (permissions, env, hook wiring); a personal machine's `~/.claude/settings.json` links to it by `.stow-local-links`. **`.claude/settings.json`** is this repo's work-safe project file, also the work machine's user settings.

The Claude rules and the Codex `AGENTS.md` are deliberately kept in sync via the rulesync source — don't drift one from the other.

## Keyboards

```bash
qmk setup kblack0610/qmk_firmware -H ~/src/qmk_firmware
```

To type on an external keyboard set on top of the laptop, turn the laptop keyboard off with `laptop-kbd off` (`laptop-kbd on` brings it back): [docs/laptop-keyboard.md](docs/laptop-keyboard.md).

## Filesystem conventions

- `~/src` — source
- `~/dev` — projects
- `~/.local/bin` — scripts
- `~/Media` — music, videos
- `~/tmp` — scratch
- `~/.agent/{plans,lessons,evals}/{project}/` — per-project agent state (separate repo, populated by Claude/Codex hooks)
- `~/.notes/` — shell-driven journal/knowledge repo

Ubuntu-required (created by the OS, kept around):

- `~/Documents`, `~/Downloads`, `~/snap`

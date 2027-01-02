# Dotfiles Installation Scripts

A modular, function-based system for **provisioning** development environments across operating
systems, i.e. taking a fresh machine to a known-good state (packages, dotfiles, services). The
scripts here are the provisioning layer; "bootstrap" refers specifically to the no-clone one-liner
entry points, and "install" to the per-OS setup runs.

## Quick Start

### One-liner remote bootstrap (no clone needed)

Linux / macOS / WSL - installs git if missing, clones to `~/.dotfiles`, picks the right OS installer:

```bash
# Via gh (works through corporate proxies that block raw.githubusercontent.com)
gh api repos/BlackNBrownStudios/.dotfiles/contents/.local/src/installation_scripts/bootstrap.sh \
  --jq '.content' | base64 -d | bash

# Via curl (simpler, no gh auth needed)
curl -fsSL https://raw.githubusercontent.com/BlackNBrownStudios/.dotfiles/main/.local/src/installation_scripts/bootstrap.sh | bash
```

Windows VDI / Win11 - run from PowerShell:

```pwsh
irm https://raw.githubusercontent.com/BlackNBrownStudios/.dotfiles/main/.local/src/installation_scripts/windows/bootstrap.ps1 | iex
```

### Private state (your own machines)

The installers are public-only: they never clone the private overlay or your agent and notes repos. On one of your own machines, after the install and `gh auth login`, run once:

```bash
gh repo clone Kblack0610/.dotfiles-private ~/.dotfiles-private   # if not already there
~/.dotfiles-private/.local/bin/restore-private-state
```

It stows the overlay (`setup_dotfiles_private`), joins `~/.agent` as a peer clone of the store (`store-sync join`, which needs the store deploy key), clones `~/.notes` from Forgejo (keeping any files a session already wrote there; GitHub holds only a write-only snapshot branch, never a clone source), builds the notes CLI, and starts the notes and store sync timers. Credentials (rbw, SOPS key, kubeconfig, Forgejo, the store deploy key) are separate.

### From a checked-out repo

```bash
./install.sh                        # Auto-detect OS
./mac/install_mac.sh                # Or run OS-specific directly
./linux/install_debian.sh
./linux/install_arch.sh
./linux/install_wsl.sh              # ArchWSL - minimal CLI/dev floor, no GUI
./android/install_android.sh
```

### Modules

Every step of an installer's `install_all` belongs to a module (`step <module> <function>`), so you can install only what a machine needs:

```bash
./install.sh --list                     # this OS's modules; * = runs by default
./install.sh --dry-run --with music     # print the steps, install nothing
./install.sh --only music               # just the music rig
./install.sh --with music,streaming     # full install plus two opt-in modules
./install.sh --without printing,mail    # full install minus these
./install.sh --only fleet --skip-steps install_tmux   # drop single steps (function names, `--dry-run` lists them) from what runs
```

Opt-in modules (`INSTALL_OPTIONAL_MODULES` in `packages.conf`: music, streaming, avd, fingerprint, llm, fleet, vm, battlenet, slippi) only run when named. An unknown module name stops the install before anything runs. Running an OS script directly takes the same choices as env vars: `INSTALL_ONLY=music ./linux/install_arch.sh` (also `INSTALL_WITH`, `INSTALL_WITHOUT`, `INSTALL_SKIP_STEPS`, `INSTALL_MODE=list|dry-run`). A step name no installer step has stops the install, as a module name does. The fleet-agent image runs the fleet module in stages with `--skip-steps` and `FLEET_PREBUILT_TOOLS=1` (a tool with a binary already in its `target/release` is linked, not built): `containers/fleet-agent/README.md`. In a git checkout the installer builds no Rust tool itself: `dotfiles-autopull --build` does, at HEAD in autopull's build tree, so a tool a pass already built is only linked, and an uncommitted crate edit is not in the build.

New optional thing? Put its packages in `packages.conf` as `PACKAGES_<NAME>[_<OS>]`, write an `install_<name>` function in the OS installer, add `step <name> install_<name>` to `install_all`, and add the name to `INSTALL_OPTIONAL_MODULES` if it should be opt-in.

### Fleet node

A machine that runs agent sessions is set up by one command, `fleet-node`, the one node definition (Rust, `fleet::node`; a fresh machine with no build yet runs `node-install` from this folder, which is what `install` calls):

```bash
fleet-node install      # runs node-install, the one bootstrap bash: install.sh --yes --only base,fleet,dotfiles: claude, codex, opencode, pnpm and uv, the patched tmux, agent-panel, agent-web, the headless Firefox agent-web-shot drives, the stowed dotfiles
fleet-node signin       # what only you can do here, one line each (a setup token per Claude account, gh, the private overlay, codex where the roster runs it)
fleet-node ready        # can this peer hold the fleet lease: one line per need it lacks (each signin line, a dotfiles checkout behind origin/main or one that is shallow or fetches only some branches, a store remote it cannot reach, a home-k3s call the singleton lanes make that its kubeconfig may not, agent-web, each tool this installer links, the Sentinel dead-man URL, a tool a watch without `lease: tools` runs, total memory under the floor), nothing and exit 0 when none
fleet-node ready claude # exit 0 once every Claude account has a token here; `fleet-dispatch kit` runs it, and a node that fails it drops claude from its kit and takes only the harnesses it still has
```

`--yes` asks nothing: the proceed prompt is answered, the Kubernetes and login-profile prompts take their skip default. Nothing here copies a login: you push each account's token from a machine with rbw unlocked (`claude-acct token push <host>`) and run `gh auth login`, once a node. The `sshkey` module (a hand-signed-in machine's own key) is not part of a node.

## Keeping install files up to date

These scripts are only as good as the package lists behind them. The golden rule:

> **When you `brew install` (or `pacman -S`, `apt install`, ...) something you want on _every_
> machine, add it to the source of truth in the _same commit_.** The provisioning files must
> describe reality, or a fresh machine silently comes up missing tools.

Sources of truth:

- **macOS:** `.config/brewfile/Brewfile` (consumed by `brew bundle` via `mac/install_mac.sh`).
  Formulae use `brew "..."`, GUI apps use `cask "..."`.
- **Linux/cross-OS catalog:** `packages.conf`.

### Detect drift with `brew-audit` (macOS)

Run `brew-audit` (on PATH; logic in `brew-audit.sh`) to compare what's *installed* against what's
*tracked* in the Brewfile:

```bash
brew-audit
```

It reports formulae/casks you have installed but haven't tracked, and whether the Brewfile is fully
installed. It's read-only and exits non-zero when drift is found (so it can gate a hook/CI later).
Reconcile by adding the listed lines to the Brewfile - or, for machine-specific one-offs you do
*not* want on every Mac, leave them in the commented "Untracked on this machine - decide" block at
the bottom of the Brewfile so the audit stays quiet without claiming them as universal.

> Separately, `brew bundle check` / `brew outdated` tell you what's *unupgraded* - that's a
> maintenance concern (run `brew upgrade`), distinct from *drift* (untracked packages).

## Architecture

### Function-Based Override System

The installation system uses a **base + override** pattern, similar to object-oriented inheritance:

```
base_functions.sh          # Base "class" with default implementations
    v
OS-specific scripts        # "Subclasses" that override specific methods
    |-- mac/install_mac.sh
    |-- linux/install_debian.sh
    |-- linux/install_arch.sh
    |-- android/install_android.sh
    `-- windows/bootstrap.ps1         # PowerShell, not Bash - see windows/README.md
```

### Key Benefits

- **No switch statements** - Each OS has its own clean implementation
- **Easy to extend** - Add new functions to base, override where needed
- **DRY principle** - Common logic stays in base_functions.sh
- **Clear structure** - Each function has one purpose, easy to find and modify

An OS script sets `PKG_INSTALL` (its package helper) and `PKG_OS` (its `packages.conf` tag) right after sourcing the base; the two Arch scripts call `use_pacman` instead, which sets the pair for `install_pacman_package`. It finds the base with `source "$SCRIPT_DIR/../base_functions.sh"`. The catalog steps (`install_basics`, `install_tools`, `install_terminal`, `install_gui`, `install_fleet_packages`) then need no override: each is `install_catalog <CATEGORY>`, which installs `PACKAGES_<CATEGORY>` and `PACKAGES_<CATEGORY>_<OS>`. An override that adds to a category calls `install_catalog <CATEGORY> <extra packages>`. `update_system` needs no override either when the OS sets `PKG_REFRESH` and `PKG_UPGRADE` (its refresh and upgrade commands, as Debian and Termux do). `setup_keyd` and `setup_theme` (its targets are `THEME_TARGETS_<OS>` in `packages.conf`) live in the base too, as do the Linux Sunshine steps after the package is in (`configure_sunshine_host <gpu-driver-function>`, `detect_gpu_type`), and `fleet_steps` is the fleet module's step list every OS that runs agent sessions calls from its `install_all`.

## Function Reference

Each OS script can override these base functions:

```bash
# System management
update_system()          # Update package manager (default runs PKG_REFRESH then PKG_UPGRADE)
install_basics()         # Core system tools (install_catalog BASIC)
install_tools()          # Development tools (install_catalog DEV)
install_terminal()       # Terminal enhancements (install_catalog TERMINAL)
install_gui()           # Desktop applications (install_catalog GUI)
install_runtime()        # Language runtimes

# Specific tools
install_zsh()           # Z shell
install_oh_my_zsh()     # Oh My Zsh (usually not overridden)
install_starship()      # Starship prompt (usually not overridden)
install_nvim()          # Neovim
install_tmux()          # Terminal multiplexer
install_kitty()         # Kitty terminal
install_lazygit()       # Git UI
install_fonts()         # Nerd Fonts

# Setup functions
setup_ssh_key()         # This machine's ssh key (module sshkey; git identity is the stowed .gitconfig)
apply_dotfiles()        # Stow dotfiles (usually not overridden)
install_npm_packages()  # NPM global packages

# Main orchestrator
install_all()           # Calls all functions in order; starts with install_core_steps, the steps every OS shares
                        # (an OS adds one inside it by defining pre_update_steps, post_basics_steps or post_zsh_steps)
```

## OS-Specific Notes

### macOS
- Uses Brewfile at `~/.dotfiles/.config/brewfile/Brewfile`
- Installs Homebrew if needed
- `brew-audit` reports installed packages the Brewfile does not track

### Linux (Debian/Arch)
- Package manager specific implementations
- Desktop environment support (Hyprland, waybar, wofi)
- AUR support on Arch

### Android/Termux
- Terminal-only environment
- Limited package availability
- Storage permission setup

### Linux on WSL (ArchWSL)
- Dedicated installer: `linux/install_wsl.sh`. Does **not** reuse the Arch/Debian installers - the WSL path is intentionally narrower (no GUI, no Hyprland, no Sunshine, no keyd, no printing)
- Always clone *inside* WSL into `~/.dotfiles` (native ext4). Cloning on the Windows side onto `/mnt/c/...` causes two well-known pain points:
  - Git for Windows defaults to `core.autocrlf=true`, which rewrites every shell script to CRLF and produces `env: 'bash\r': No such file or directory`. The repo has a `.gitattributes` (`*.sh text eol=lf`) as defense, but it's still cleaner to clone in WSL
  - 9P stat metadata isn't reliable, so every `git status` re-hashes the entire tree ("Refresh index: ...%")
- Runs as root with no `sudo` installed (typical for minimal ArchWSL). The script uses a `SUDO` shim that's empty when `EUID=0` and `sudo` otherwise
- Docker requires systemd in WSL, which means a one-time `wsl --shutdown` from PowerShell after the script writes `/etc/wsl.conf`
- See the **WSL installer walkthrough** section below for what each phase actually does

### Windows (Client VDI / Win11)
- The Windows side runs `windows/bootstrap.ps1` to get scoop, GlazeWM, Windows Terminal, PowerShell profile, etc.
- Configs are *copied* (not symlinked) because Windows symlinks need Developer Mode or admin
- Tuned for the Client 8 GB VDI: `.wslconfig` caps WSL at 4 GB
- The Linux dev environment lives inside WSL and is provisioned by `linux/install_wsl.sh` (see above)
- See `windows/README.md` for the bootstrap one-liner and OneDrive fallback

## WSL Installer Walkthrough (`linux/install_wsl.sh`)

What `install_all` runs, in order, and why each step exists. Most steps come from `base_functions.sh`; the script overrides the ones that need WSL-specific behavior (called out below).

| # | Phase | Source | What it does |
|---|---|---|---|
| 1 | `create_directories` | base | Makes `~/.local/bin`, `~/.config`, `~/dev`, `~/Downloads`, `~/Media/{Pictures,Videos,Music}`. Removes empty default XDG dirs (`~/Documents`, `~/Music`, etc.) so they don't clutter `ls`. |
| 2 | `update_system` | **WSL override** | `pacman -Syu --noconfirm`. On failure, surfaces pacman's stderr and prints the three most common WSL fixes (keyring init, db.lck, archlinux-keyring). |
| 3 | `install_packages` | **WSL override** | Loops over `PACKAGES_WSL` (in `packages.conf`) and pacman-installs each. Skips already-installed; warns on individual failures rather than aborting the whole run. |
| 4 | `install_zsh` | **WSL override** | `chsh -s` to zsh if it isn't already the default. No-op if `$SHELL` already ends in `zsh`. |
| 5 | `install_oh_my_zsh` | base | Curls the OMZ unattended installer; clones `zsh-autosuggestions` and `zsh-syntax-highlighting` into `$ZSH_CUSTOM/plugins/`. |
| 6 | `install_starship` | base | Curls `starship.rs/install.sh` if `starship` isn't on PATH. |
| 7 | `install_rust` | base | Curls `rustup-init` (`-y`) if `rustup` isn't on PATH, even when a distro `rustc` or `cargo` is (it warns with the package's removal command and leaves it). Sources `~/.cargo/env` after install. The one Rust installer: every OS script but Termux runs it as a `dev` step. |
| 8 | `setup_docker` | **WSL override** | Writes `/etc/wsl.conf` with `[boot] systemd=true`, creates the `docker` group, adds `$USER` to it. Enables the docker service if systemd is already running; otherwise warns that `wsl --shutdown` from PowerShell is required first. |
| 9 | `setup_postgres` | **WSL override** | `initdb` into `/var/lib/postgres/data` (UTF-8, `C.UTF-8` locale) as the `postgres` user. Uses `runuser` when running as root, `sudo -iu` otherwise. Does **not** auto-start the service - left for the user. |
| 10 | `setup_ssh_key` | base | Generates `~/.ssh/id_ed25519` if missing (module sshkey; a fleet node skips it). Git identity is the stowed `.gitconfig`. |
| 11 | `install_npm_packages` | base | `npm install -g` each item in `NPM_PACKAGES` (currently `@google/gemini-cli`, `@marp-team/marp-cli`, `@mermaid-js/mermaid-cli`, `@anthropic-ai/sandbox-runtime` pinned, the srt lane sandbox). marp-cli/mermaid-cli are the cross-OS floor for the `deck` CLI (mmdc renders `.mmd` sources) + the marp-slide skill; on macOS the Brewfile provides them instead. |
| 12 | `apply_dotfiles` | **WSL override** | Backs up any non-symlink `~/.bashrc`/`~/.zshrc` to `*.preinstall.bak`, writes a WSL-tailored `.stow-local-ignore` (drops Hyprland/waybar/wofi/kitty/keyd/karabiner/aerospace/launchd/firefox/Code/cups/etc.), then `stow .` from `~/.dotfiles`. Sets `git config core.hooksPath .githooks`. |
| 13 | `setup_ai_memory` | base | Runs `claude-acct plans-store`: links `~/.claude/plans` to `~/.agent/plans/_live`, the one plan store, once store-sync has brought it. |

### Cross-cutting design choices

- **`set -e` at the top**: any unhandled non-zero exit kills the script. Per-package failures inside `install_pacman_package` are handled with `if ... else` so they don't trip `set -e`; system-level failures (e.g. `pacman -Syu`) do trip it, but only after we've printed the error and remediation hints.
- **`SUDO` shim**: `SUDO=""` when `EUID=0`, `SUDO="sudo"` otherwise. Bails early with a clear message if neither root nor sudo is available. Every functional elevation in this script goes through `$SUDO` so the same code path works on minimal ArchWSL (root, no sudo) and on a normal user account.
- **`PACKAGES_WSL`**: single flat space-separated list in `packages.conf`. Intentionally minimal - base-devel, CLI tooling, node/python, docker/postgres, mosquitto/inotify-tools. No GUI or Hyprland. Edit there to add packages.
- **WSL-specific stow ignore**: the override in `apply_dotfiles` is what keeps Hyprland/waybar/wofi/kitty/keyd/etc. from getting stowed into `~/.config/` on a machine that can't use them. If you add a new desktop-only config under `~/.dotfiles/.config/`, add it to this ignore list too.
- **Idempotent**: every step checks for "already done" (package installed, symlink exists, group exists, user already in group, data dir already initialized) and short-circuits. Re-running the script is safe.

### Post-install manual steps

1. From PowerShell: `wsl --shutdown`, then reopen the distro. This applies `/etc/wsl.conf systemd=true` so Docker can start.
2. After WSL restarts: `sudo systemctl start docker` and `sudo systemctl start postgresql` if you need them running.
3. Restart the terminal (or `source ~/.zshrc`) to pick up the new shell config.
4. Add your generated SSH key (`~/.ssh/id_ed25519.pub`) to GitHub/Forgejo.

## Benefits Over Switch Statements

Instead of:
```bash
case "$OS" in
    mac) brew install tool ;;
    debian) apt install tool ;;
    arch) pacman -S tool ;;
esac
```

We have:
```bash
# Each OS defines its own clean implementation
install_tool() {
    brew install tool  # in mac/install_mac.sh
}
```

This approach eliminates complex conditionals and makes each OS implementation self-contained and easy to understand.

## Startup Profiles

The profile system controls how your machine boots - auto-login behavior, Hyprland startup, Sunshine streaming, and more. Profiles are machine-specific, so you can have different configurations for your desktop, laptop, and servers.

### Available Profiles

| Profile   | Auto-login | Hyprland | Sunshine | Use Case                         |
|-----------|------------|----------|----------|----------------------------------|
| desktop   | yes        | yes      | yes      | Full workstation + game streaming|
| laptop    | no         | yes      | no       | Portable, battery-friendly       |
| terminal  | yes        | no       | no       | TTY-only, for server work        |
| secure    | no         | prompt   | no       | Manual login required            |
| headless  | yes        | no       | no       | SSH-only server                  |

### Usage

```bash
# Set a profile (configures autologin, disables display manager if needed)
profile-switch desktop

# List all available profiles with descriptions
profile-switch --list

# Show currently active profile
profile-switch --current
```

### How It Works

1. **Profile Selection**: `profile-switch <name>` creates a symlink at `~/.config/profile/current` pointing to the selected profile
2. **Display Manager**: If autologin is enabled, any active display manager (SDDM, GDM, etc.) is automatically disabled
3. **Getty Autologin**: Configures systemd getty service to auto-login on TTY1
4. **Login Flow**: On boot, getty auto-logs you into TTY1, which runs `.zprofile`
5. **Profile Apply**: `.zprofile` sources `profile-apply`, which reads the current profile and:
   - Sets up Wayland environment variables
   - Detects GPU and configures appropriate drivers
   - Starts Hyprland (if enabled)
   - Starts Sunshine in the background (if enabled)

### Profile Configuration

Profiles are stored in `~/.config/profile/profiles/` and are simple bash files with configuration variables:

```bash
# Example: desktop profile
PROFILE_NAME="desktop"
PROFILE_DESCRIPTION="Full desktop with Hyprland and remote access (Sunshine)"

PROFILE_AUTOLOGIN=true
PROFILE_START_HYPRLAND=true      # true, false, or "ask"
PROFILE_START_SUNSHINE=true
PROFILE_ENABLE_SSH=true
```

### Creating Custom Profiles

1. Copy an existing profile: `cp ~/.config/profile/profiles/desktop ~/.config/profile/profiles/myprofile`
2. Edit the configuration variables as needed
3. Switch to it: `profile-switch myprofile`

### Troubleshooting

**Profile not working after reboot?**
- Check if a display manager is still enabled: `systemctl is-enabled sddm gdm lightdm`
- Verify the current symlink exists: `ls -la ~/.config/profile/current`
- Check getty autologin config: `cat /etc/systemd/system/getty@tty1.service.d/autologin.conf`

**Sunshine not starting?**
- Verify `PROFILE_START_SUNSHINE=true` in your profile
- Check service status: `systemctl --user status sunshine`
- Sunshine starts 3 seconds after Hyprland to allow initialization

**`tests/rust.sh` or the pre-push rust step fails with `rustup: command not found` or a toolchain other than `tests/rust-toolchain`?**
- A distro rust (`pacman -Q rust`, `dpkg -s rustc`) is first on PATH and rustup is missing or not on PATH; a cargo with no rustup cannot honor the pin.
- Check: `command -v rustup` should print `~/.cargo/bin/rustup`, and `rustup which rustc` inside the checkout should name the pinned toolchain.
- Fix: run `install_rust` (it installs rustup when `rustup` is not on PATH); every zsh, an `ssh <node> <command>` one included, gets `~/.cargo/bin` and `~/.local/bin` from `.zshenv`. Removing the distro package is optional.

**`DIGITALOCEAN_ACCESS_TOKEN` or the `TF_VAR_*` Spaces keys are unset after `~/.zshenv` became a link?**
- The tracked `.zshenv` sources `~/.config/secrets/load-secrets.sh` when that file exists; it lives outside both repos, so a fresh machine has none, and a hand-written `~/.zshenv` that sourced it was backed up by `dotfiles-deploy --apply` (under `~/.local/state/dotfiles-deploy/backup/`) or moved to `~/.zshenv.preinstall.bak` by the installer.
- Check: `zsh -c 'echo ${DIGITALOCEAN_ACCESS_TOKEN:+set}'` prints `set`. If not and the loader exists, `dotfiles-deploy --check --only .zshenv` says whether the link is in place and `sops` must be on PATH; if the loader is missing, the machine never had one: it and its `~/.config/secrets/do.env` are hand setup on the workstation, which no installer provisions yet.

**Want to go back to SDDM?**
- Switch to a non-autologin profile: `profile-switch secure`
- Or manually: `sudo systemctl enable sddm`

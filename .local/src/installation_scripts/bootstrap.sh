#!/usr/bin/env bash
# Runs before the clone and the stow, so it cannot source lib/dotfiles-repos.sh (allowlisted in tests/unit/dotfiles_repos_owner.bats).
# bootstrap.sh — Lazer-style one-liner entry point for Linux / macOS / WSL.
#
# Designed to be piped from a fetch tool (no clone required up-front):
#
#   # Via gh (works through corporate proxies that block raw.githubusercontent.com):
#   gh api repos/BlackNBrownStudios/.dotfiles/contents/.local/src/installation_scripts/bootstrap.sh \
#     --jq '.content' | base64 -d | bash
#
#   # Via curl (simpler, no gh auth):
#   curl -fsSL https://raw.githubusercontent.com/BlackNBrownStudios/.dotfiles/main/.local/src/installation_scripts/bootstrap.sh | bash
#
# What this does:
#   1. Installs git via the system package manager if missing.
#   2. Clones the dotfiles to $DOTFILES (default: ~/.dotfiles), or pulls if present.
#   3. exec's install.sh with stdin reattached to /dev/tty so its prompts work.
#
# Idempotent: re-running re-pulls and re-runs the installer.

set -euo pipefail

DOTFILES_REPO="${DOTFILES_REPO:-https://github.com/BlackNBrownStudios/.dotfiles.git}"
CHECKOUT="${DOTFILES:-$HOME/.dotfiles}"

step() { printf '\033[0;34m==> %s\033[0m\n' "$*"; }
warn() { printf '\033[1;33m!!  %s\033[0m\n' "$*" >&2; }
die()  { printf '\033[0;31mxx  %s\033[0m\n' "$*" >&2; exit 1; }

# 1. Ensure git is on PATH.
if ! command -v git &>/dev/null; then
    step "Installing git"
    if   command -v apt    &>/dev/null; then sudo apt update && sudo apt install -y git
    elif command -v pacman &>/dev/null; then sudo pacman -Sy --noconfirm git
    elif command -v brew   &>/dev/null; then brew install git
    elif command -v pkg    &>/dev/null; then pkg install -y git   # termux
    else die "No supported package manager found. Install git manually and re-run."
    fi
fi

# 2. Clone or fast-forward the repo.
if [[ ! -d "$CHECKOUT" ]]; then
    step "Cloning $DOTFILES_REPO -> $CHECKOUT"
    git clone "$DOTFILES_REPO" "$CHECKOUT"
else
    step "Dotfiles already at $CHECKOUT — pulling latest"
    git -C "$CHECKOUT" pull --ff-only || warn "git pull --ff-only failed (local divergence?); continuing with on-disk version"
fi

# 3. Hand off. Reattach stdin to /dev/tty so install.sh's interactive prompts
#    work even when bootstrap was piped in (stdin was the script bytes).
INSTALLER="$CHECKOUT/.local/src/installation_scripts/install.sh"
[[ -f "$INSTALLER" ]] || die "Installer not found at $INSTALLER — bad clone?"

# Args passed to bootstrap.sh (e.g. --no-sudo) are forwarded to install.sh.
# NO_SUDO is also honored via the environment, so the curl one-liner works as:
#   curl -fsSL .../bootstrap.sh | NO_SUDO=1 bash
step "Running $INSTALLER $*"
if [[ -e /dev/tty ]]; then
    exec bash "$INSTALLER" "$@" </dev/tty
else
    # No tty (CI, container without -t). install.sh asks before it installs and
    # reads no answer here, so it cancels; pass --yes to install unattended.
    exec bash "$INSTALLER" "$@"
fi
# Rust or bash: Bash: not agent system (desktop, installer, product or personal tool) | carried by: stays | system: none

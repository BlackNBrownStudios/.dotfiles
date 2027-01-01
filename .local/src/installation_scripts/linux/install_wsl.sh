#!/usr/bin/env bash
# Runs before the stow, so it cannot source lib/dotfiles-repos.sh (allowlisted in tests/unit/dotfiles_repos_owner.bats).

# Arch-on-WSL Installation Script
# Run directly after cloning the repo:
#   ~/.dotfiles/.local/src/installation_scripts/linux/install_wsl.sh
#
# Intentionally minimal: CLI floor + dev tools (node/python/docker/postgres),
# zsh/oh-my-zsh/starship, dotfiles via stow with a WSL-tailored ignore list.
# No GUI/desktop/streaming/printing/keyd — those belong on the Windows host.

set -e

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"

source "$SCRIPT_DIR/../base_functions.sh"
load_config
use_pacman

# Minimal ArchWSL ships as root with no sudo. Make `sudo` a no-op when we're
# already root; require it (and bail clearly) when we aren't.
if [[ $EUID -eq 0 ]]; then
    SUDO=""
else
    if ! command -v sudo >/dev/null 2>&1; then
        log_error "Not running as root and sudo isn't installed. Either run this as root or install sudo first."
        exit 1
    fi
    SUDO="sudo"
fi

update_system() {
    log_section "Updating system packages"
    if ! $SUDO pacman -Syu --noconfirm; then
        log_error "pacman -Syu failed. Common WSL fixes:"
        log_error "  sudo pacman-key --init && sudo pacman-key --populate archlinux"
        log_error "  sudo rm -f /var/lib/pacman/db.lck   # if a previous run was killed"
        log_error "  sudo pacman -Sy archlinux-keyring   # if keyring is stale"
        return 1
    fi
    log_info "System updated"
}

install_packages() {
    log_section "Installing WSL packages"
    install_catalog WSL
}

install_zsh() {
    log_section "Setting Zsh as default shell"

    local zsh_path
    zsh_path="$(command -v zsh)"
    if [[ -z "$zsh_path" ]]; then
        log_error "zsh not in PATH — install_packages must run first"
        return 1
    fi

    if [[ "$SHELL" == *zsh ]]; then
        log_info "Zsh is already the default shell"
        return 0
    fi

    if chsh -s "$zsh_path"; then
        log_info "✓ Default shell changed to zsh (restart terminal to apply)"
    else
        log_warn "chsh failed — run: sudo chsh -s $zsh_path $USER"
    fi
}

# Docker on WSL needs systemd — write /etc/wsl.conf and warn the user that
# `wsl --shutdown` from Windows is required for it to take effect.
setup_docker() {
    log_section "Setting up Docker"

    if ! command -v docker &>/dev/null; then
        log_warn "docker not found — install_packages should have installed it. Skipping."
        return 0
    fi

    if [[ ! -f /etc/wsl.conf ]] || ! grep -q '^systemd=true' /etc/wsl.conf; then
        log_info "Enabling systemd in /etc/wsl.conf"
        $SUDO tee /etc/wsl.conf >/dev/null <<'EOF'
[boot]
systemd=true
EOF
        log_warn "From Windows PowerShell run: wsl --shutdown   (then reopen this distro)"
    fi

    if ! getent group docker >/dev/null; then
        $SUDO groupadd docker
    fi
    if ! id -nG "$USER" | grep -qw docker; then
        $SUDO usermod -aG docker "$USER"
        log_info "Added $USER to docker group (re-login or \`newgrp docker\`)"
    fi

    if pidof systemd &>/dev/null; then
        $SUDO systemctl enable --now docker || log_warn "systemctl enable docker failed"
    else
        log_warn "systemd not active yet — Docker will start after \`wsl --shutdown\`"
    fi
}

# Kernel VM tuning for WSL: keep the working set in RAM so idle sessions don't
# get swapped to the slow VHD and stall on fault-back after a VDI return.
# systemd-sysctl.service re-applies /etc/sysctl.d on every boot.
setup_sysctl() {
    log_section "Applying WSL sysctl tuning"

    local src="$HOME/.dotfiles/etc/sysctl.d/99-wsl-memory.conf"
    local dst="/etc/sysctl.d/99-wsl-memory.conf"

    if [[ ! -f "$src" ]]; then
        log_warn "sysctl source $src not found — skipping"
        return 0
    fi

    if $SUDO install -Dm644 "$src" "$dst"; then
        log_info "Installed $dst"
    else
        log_warn "Failed to install $dst — skipping apply"
        return 0
    fi

    # Apply now without waiting for a reboot. --system reads all of /etc/sysctl.d.
    $SUDO sysctl --system >/dev/null 2>&1 \
        && log_info "✓ sysctl applied (vm.swappiness=$(cat /proc/sys/vm/swappiness))" \
        || log_warn "sysctl --system failed — values apply on next \`wsl --shutdown\`"
}

# initdb the cluster but don't auto-start the service. The user runs postgres
# on demand via `sudo systemctl start postgresql` once systemd is active.
setup_postgres() {
    log_section "Setting up PostgreSQL"

    if ! command -v postgres &>/dev/null; then
        log_warn "postgres not found — skipping initdb"
        return 0
    fi

    local data_dir="/var/lib/postgres/data"
    if [[ -f "$data_dir/PG_VERSION" ]]; then
        log_info "PostgreSQL data dir already initialized"
    else
        log_info "Initializing PostgreSQL data dir at $data_dir"
        if [[ $EUID -eq 0 ]]; then
            runuser -u postgres -- initdb --locale=C.UTF-8 --encoding=UTF8 -D "$data_dir" &>/dev/null \
                && log_info "✓ initdb complete" \
                || log_warn "initdb failed — run manually as the postgres user"
        else
            sudo -iu postgres initdb --locale=C.UTF-8 --encoding=UTF8 -D "$data_dir" &>/dev/null \
                && log_info "✓ initdb complete" \
                || log_warn "initdb failed — run manually as the postgres user"
        fi
    fi

    log_info "Start with: sudo systemctl start postgresql"
}

# WSL-tailored stow ignore: drop everything that's GUI, desktop-only, or
# host-OS-specific. Mirrors apply_dotfiles in base_functions but with WSL's
# subset of ignores.
apply_dotfiles() {
    log_section "Applying dotfiles"

    if ! command -v stow &>/dev/null; then
        log_warn "stow not installed, skipping dotfiles"
        return 0
    fi

    cd ~/.dotfiles

    [[ -f ~/.bashrc && ! -L ~/.bashrc ]] && mv -n ~/.bashrc ~/.bashrc.preinstall.bak
    [[ -f ~/.zshrc  && ! -L ~/.zshrc  ]] && mv -n ~/.zshrc  ~/.zshrc.preinstall.bak
    [[ -f ~/.zshenv && ! -L ~/.zshenv ]] && mv -n ~/.zshenv ~/.zshenv.preinstall.bak

    mkdir -p ~/.config

    stow .

    # Check out git submodules (.local/src/android-suite, gungan) so their symlinks
    # don't dangle. Force HTTPS + gh credential (SSH:22 is blocked on WSL, which
    # hangs the SSH submodule URLs), cap the time, fail-soft.
    timeout 120 git -c url."https://github.com/".insteadOf="git@github.com:" \
        submodule update --init --recursive 2>/dev/null \
        || log_warn "submodule update failed/skipped; run 'git submodule update --init' manually"

    git config core.hooksPath .githooks
    log_info "Git hooks configured"

    deploy_skills

    log_info "Dotfiles applied"
}

install_all() {
    step base       create_directories
    step base       update_system
    step base       install_packages
    step base       install_gitleaks_release

    step shell      install_zsh
    step shell      install_oh_my_zsh
    step shell      install_starship

    step dev        install_rust

    step containers setup_docker
    step base       setup_sysctl
    step dev        setup_postgres

    step sshkey     setup_ssh_key
    step dev        install_npm_packages
    step dotfiles   apply_dotfiles
    step dotfiles   setup_dotfiles_private # attach the private overlay (~/.dotfiles-private) on top
    step dotfiles   setup_ai_memory
}

post_install_notes() {
    log_section "Installation Complete!"
    log_info "Restart your terminal or run: source ~/.zshrc"
    log_warn "From Windows PowerShell run: wsl --shutdown   (to apply systemd in /etc/wsl.conf)"
}

if [[ "${BASH_SOURCE[0]}" == "${0}" ]]; then
    run_install
fi
# Rust or bash: Bash: not agent system (desktop, installer, product or personal tool) | carried by: stays | system: none

#!/usr/bin/env bash
# Runs before the stow, so it cannot source lib/dotfiles-repos.sh (allowlisted in tests/unit/dotfiles_repos_owner.bats).

# Base Installation Functions
# These can be overridden by OS-specific implementations

# Color codes for output, for the installers that source this
# shellcheck disable=SC2034
RED='\033[0;31m'
GREEN='\033[0;32m'
YELLOW='\033[1;33m'
BLUE='\033[0;34m'
NC='\033[0m' # No Color

# log_info, log_ok, log_warn and log_error: the clone's .local/lib/say.sh, which bootstrap.sh has
# cloned before any installer sources this.
# shellcheck source=../../lib/say.sh
. "$(dirname "${BASH_SOURCE[0]}")/../../lib/say.sh"

log_section() {
    echo ""
    echo -e "${BLUE}━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━${NC}"
    echo -e "${BLUE}  $1${NC}"
    echo -e "${BLUE}━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━${NC}"
}

# Load configuration. Resolves packages.conf relative to base_functions.sh's
# own location, not the caller's $SCRIPT_DIR (which each OS installer overwrites
# to point at its own subdirectory before calling load_config).
load_config() {
    local base_dir
    base_dir="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
    local config_file="$base_dir/packages.conf"
    if [[ -f "$config_file" ]]; then
        source "$config_file"
    else
        log_error "packages.conf not found at $config_file"
        return 1
    fi
}

# Resolve a logical package name to the OS-specific name.
# Reads PACKAGE_NAME_<OS> associative array from packages.conf; falls back to
# the input if no override exists.
#   $1 = logical package name (e.g. "fd")
#   $2 = os tag (arch|debian|mac|android|windows)
_resolve_pkg_name() {
    local logical="$1" os="$2"
    local map_var="PACKAGE_NAME_${os^^}"
    if declare -p "$map_var" &>/dev/null && [[ "$(declare -p "$map_var" 2>/dev/null)" == "declare -A"* ]]; then
        local -n _map="$map_var"
        if [[ ${_map[$logical]+x} ]]; then
            echo "${_map[$logical]}"
            return
        fi
    fi
    echo "$logical"
}

# Iterate a logical package list and install each via the OS-specific helper,
# applying naming overrides en route.
#   $1     = installer fn name (install_pacman_package, install_apt_package, ...)
#   $2     = os tag
#   $3..$n = logical package names (typically passed unquoted as "$BASE $EXTRA")
install_package_list() {
    local installer_fn="$1" os="$2"
    shift 2
    local logical resolved
    for logical in "$@"; do
        resolved=$(_resolve_pkg_name "$logical" "$os")
        [[ -z "$resolved" ]] && continue
        "$installer_fn" "$resolved"
    done
}

# Create directory structure
create_directories() {
    log_section "Creating directory structure"

    local dirs=(
        "$HOME/.local/bin"
        "$HOME/.local/share/fonts"
        "$HOME/.config"
        "$HOME/dev"
        "$HOME/Downloads"
        "$HOME/Media/Pictures"
        "$HOME/Media/Videos"
        "$HOME/Media/Music"
    )

    for dir in "${dirs[@]}"; do
        [[ ! -d "$dir" ]] && mkdir -p "$dir"
    done

    # Remove default XDG directories we don't use
    local remove_dirs=(
        "$HOME/Desktop"
        "$HOME/Documents"
        "$HOME/Public"
        "$HOME/Templates"
        "$HOME/Music"
        "$HOME/Pictures"
        "$HOME/Videos"
        "$HOME/Projects"
        "$HOME/~"  # Common mistake from bad tilde expansion
    )

    for dir in "${remove_dirs[@]}"; do
        if [[ -d "$dir" && ! -L "$dir" ]]; then
            # Only remove if empty
            if [[ -z "$(ls -A "$dir" 2>/dev/null)" ]]; then
                rmdir "$dir" 2>/dev/null && log_info "Removed empty $dir"
            else
                log_warn "$dir is not empty, skipping removal"
            fi
        fi
    done

    log_info "Directory structure created"
}

# Each OS installer names its package helper and its packages.conf OS tag right after
# sourcing this file (PKG_INSTALL=install_pacman_package PKG_OS=arch), and the catalog
# steps below then install the same way on every OS.
PKG_INSTALL=""
PKG_OS=""

# install_catalog <CATEGORY> [package...] - PACKAGES_<CATEGORY> and PACKAGES_<CATEGORY>_<OS>
# from packages.conf, plus any packages named here, through this OS's package helper.
install_catalog() {
    local common="PACKAGES_$1" own="PACKAGES_$1_${PKG_OS^^}"
    shift
    if [[ -z "$PKG_INSTALL" ]]; then
        log_info "No default implementation - override in OS-specific file"
        return 0
    fi
    # Unquoted on purpose: each catalog entry is one space-separated string.
    # shellcheck disable=SC2086
    install_package_list "$PKG_INSTALL" "$PKG_OS" ${!common:-} ${!own:-} "$@"
}

# Install basic requirements
install_basics() {
    log_section "Installing basic requirements"
    install_catalog BASIC
}

# An OS whose package manager refreshes its lists and then upgrades sets both commands (each a command
# with its arguments, word-split as written) after sourcing this file; one that does it another way
# overrides update_system.
PKG_REFRESH=""
PKG_UPGRADE=""

# Update system packages
update_system() {
    log_section "Updating system packages"
    if [[ -z "$PKG_REFRESH" ]]; then
        log_info "No default implementation - override in OS-specific file"
        return 0
    fi
    # shellcheck disable=SC2086
    if $PKG_REFRESH &>/dev/null; then
        log_info "Package lists updated"
    fi
    # shellcheck disable=SC2086
    if $PKG_UPGRADE &>/dev/null; then
        log_info "Packages upgraded"
    fi
}

# Install development tools
install_tools() {
    log_section "Installing development tools"
    install_catalog DEV
}

# Install terminal enhancements
install_terminal() {
    log_section "Installing terminal enhancements"
    install_catalog TERMINAL
}

# Install GUI applications
install_gui() {
    log_section "Installing GUI applications"
    install_catalog GUI
}

# The pacman helper Arch and Arch-on-WSL share. install_wsl.sh empties SUDO on a root shell,
# which has no sudo; set here, so an exported SUDO never changes how Arch installs.
SUDO=sudo
use_pacman() { PKG_INSTALL=install_pacman_package PKG_OS=arch; }
install_pacman_package() {
    local package="$1"

    if pacman -Q "$package" &>/dev/null; then
        log_info "$package already installed"
        return 0
    fi

    log_info "Installing $package..."
    if $SUDO pacman -S --noconfirm "$package" &>/dev/null; then
        log_info "✓ $package installed"
    else
        log_warn "✗ Failed to install $package"
    fi
}

# Install language runtimes
install_runtime() {
    log_section "Installing language runtimes"
    log_info "No default implementation - override in OS-specific file"
}

# Install Zsh
install_zsh() {
    log_section "Installing Zsh"
    log_info "No default implementation - override in OS-specific file"
}

# Install Oh My Zsh and plugins
install_oh_my_zsh() {
    log_section "Installing Oh My Zsh"
    
    if [[ ! -d ~/.oh-my-zsh ]]; then
        sh -c "$(curl -fsSL https://raw.github.com/ohmyzsh/ohmyzsh/master/tools/install.sh)" "" --unattended
        log_info "Oh My Zsh installed"
    else
        log_info "Oh My Zsh already installed"
    fi
    
    # Install plugins
    local plugins=(
        "zsh-users/zsh-autosuggestions"
        "zsh-users/zsh-syntax-highlighting"
    )
    
    for plugin_repo in "${plugins[@]}"; do
        local plugin_name="${plugin_repo##*/}"
        local plugin_dir="${ZSH_CUSTOM:-$HOME/.oh-my-zsh/custom}/plugins/$plugin_name"

        if [[ ! -d "$plugin_dir" ]]; then
            log_info "Installing $plugin_name..."
            if git clone "https://github.com/$plugin_repo" "$plugin_dir"; then
                log_info "✓ $plugin_name installed"
            else
                log_error "✗ Failed to install $plugin_name"
            fi
        else
            log_info "$plugin_name already installed"
        fi
    done
}

# Install Starship prompt
install_starship() {
    log_section "Installing Starship Prompt"
    
    if ! command -v starship &>/dev/null; then
        curl -sS https://starship.rs/install.sh | sh -s -- -y
        log_info "Starship installed"
    else
        log_info "Starship already installed"
    fi
}

# Install Nerd Fonts - reads NERD_FONTS from packages.conf
install_fonts() {
    log_section "Installing Nerd Fonts"

    if [[ -z "${NERD_FONTS:-}" ]]; then
        log_warn "NERD_FONTS not defined in packages.conf - skipping"
        return 0
    fi
    local fonts
    read -ra fonts <<<"$NERD_FONTS"

    local version='3.4.0'
    local fonts_dir="${HOME}/.local/share/fonts"
    
    [[ ! -d "$fonts_dir" ]] && mkdir -p "$fonts_dir"
    
    for font in "${fonts[@]}"; do
        local zip_file="${font}.zip"
        local download_url="https://github.com/ryanoasis/nerd-fonts/releases/download/v${version}/${zip_file}"
        
        log_info "Downloading $font font..."
        if wget -q "$download_url" -O "/tmp/${zip_file}"; then
            unzip -o -q "/tmp/${zip_file}" -d "$fonts_dir" && rm "/tmp/${zip_file}"
            log_info "✓ $font installed"
        else
            log_warn "✗ Failed to download $font"
        fi
    done
    
    # Update font cache
    if command -v fc-cache &>/dev/null; then
        fc-cache -fv &>/dev/null
    fi
}

# Install Neovim
install_nvim() {
    log_section "Installing Neovim"
    log_info "No default implementation - override in OS-specific file"
}

# Install tmux
install_tmux() {
    log_section "Installing tmux"
    log_info "No default implementation - override in OS-specific file"
}

# Install Kitty terminal
install_kitty() {
    log_section "Installing Kitty Terminal"
    
    if command -v kitty &>/dev/null; then
        log_info "Kitty already installed"
        return 0
    fi
    
    log_info "No default implementation - override in OS-specific file"
}

# Install Lazygit
install_lazygit() {
    log_section "Installing Lazygit"
    log_info "No default implementation - override in OS-specific file"
}

# Install Kubernetes tools (kubectl, k9s, k3d, helm, stern, kubectx)
install_kubernetes() {
    log_section "Installing Kubernetes tools"
    log_info "No default implementation - override in OS-specific file"
}

# Setup printing (CUPS with network printer discovery)
setup_printing() {
    log_section "Setting up printing (CUPS + network discovery)"
    log_info "No default implementation - override in OS-specific file"
}

# Setup Sunshine game streaming with firewall rules
setup_sunshine() {
    log_section "Setting up Sunshine (game streaming)"
    log_info "No default implementation - override in OS-specific file"
}

# The GPU type detect-gpu reports (amd, nvidia, intel, rpi, or unknown) on stdout; the log goes to stderr.
detect_gpu_type() {
    local gpu_info
    log_info "Detecting GPU for driver installation..."
    if [[ -x "$HOME/.local/bin/detect-gpu" ]]; then
        gpu_info=$("$HOME/.local/bin/detect-gpu" 2>/dev/null || echo "TYPE=unknown")
    else
        log_warn "detect-gpu not available, installing common packages"
        gpu_info="TYPE=unknown"
    fi
    local gpu_type
    gpu_type=$(echo "$gpu_info" | grep "^TYPE=" | cut -d= -f2)
    log_info "Detected GPU type: $gpu_type"
    echo "$gpu_type"
}

# What the Linux Sunshine setups do once the package is in: firewall rules, GPU drivers, the generated
# config, the input group and the user service. $1 names the function that installs this distro's drivers.
configure_sunshine_host() {
    local gpu_drivers="$1"

    # Install and configure UFW
    "$PKG_INSTALL" "ufw"

    # Enable UFW if not already enabled
    if ! sudo ufw status | grep -q "Status: active"; then
        log_info "Enabling UFW..."
        sudo ufw --force enable
    fi

    log_info "Configuring firewall rules for Sunshine..."
    sudo ufw allow 47984/tcp comment 'Sunshine HTTPS'
    sudo ufw allow 47989/tcp comment 'Sunshine HTTP'
    sudo ufw allow 48010/tcp comment 'Sunshine RTSP'
    sudo ufw allow 47998/udp comment 'Sunshine Video'
    sudo ufw allow 47999/udp comment 'Sunshine Control'
    sudo ufw allow 48000/udp comment 'Sunshine Audio'
    sudo ufw allow 48002/udp comment 'Sunshine Mic'
    sudo ufw allow 48010/udp comment 'Sunshine RTSP'

    "$gpu_drivers"

    # Generate configuration using sunshine-configure
    if [[ -x "$HOME/.local/bin/sunshine-configure" ]]; then
        log_info "Generating Sunshine configuration..."
        "$HOME/.local/bin/sunshine-configure"
    else
        log_warn "sunshine-configure not found - run 'stow .local' first, then 'sunshine-configure'"
    fi

    # Add user to input group for input passthrough
    if ! groups "$USER" | grep -q '\binput\b'; then
        log_info "Adding $USER to input group..."
        sudo usermod -aG input "$USER"
    fi

    # Enable Sunshine service for current user
    log_info "Enabling Sunshine service..."
    systemctl --user enable sunshine

    log_info "Sunshine configured"
    log_info "Access web UI at: https://localhost:47990"
    log_info "NOTE: Log out and back in for input group changes to take effect"
    log_info "To reconfigure GPU settings anytime: sunshine-configure"
}

# Install Moonlight game streaming client
install_moonlight() {
    log_section "Installing Moonlight (game streaming client)"
    log_info "No default implementation - override in OS-specific file"
}

# Setup Kubernetes directories and run cluster wizard
setup_kubernetes() {
    log_section "Setting up Kubernetes environment"

    # Create kubeconfig directory for multi-cluster configs
    mkdir -p "$HOME/.kube/clusters"

    # Create k9s directories
    mkdir -p "$HOME/.local/share/k9s/screen-dumps"

    log_info "Kubernetes directories created"

    # Offer to run cluster setup wizard
    # Relative to this file: each OS installer points $SCRIPT_DIR at its own subdirectory.
    local k8s_setup
    k8s_setup="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)/linux/k8s-clusters-setup.sh"
    if [[ -x "$k8s_setup" && "${INSTALL_YES:-}" != 1 ]]; then
        echo ""
        read -p "Run Kubernetes cluster setup wizard? (y/N): " -n 1 -r
        echo ""
        if [[ $REPLY =~ ^[Yy]$ ]]; then
            "$k8s_setup"
        fi
    fi
}

# Install Rust: rustup, the one Rust installer on every OS but Termux. The guard is
# rustup, not rustc or cargo: a distro rust has both but cannot honor
# tests/rust-toolchain, so tests/rust.sh fails on it (razer-laptop, hc-1096).
install_rust() {
    log_section "Installing Rust"

    # A shell that never read .zshrc or .zprofile (a unit, sudo, ssh -c) lacks ~/.cargo/bin:
    # an installed rustup there counts, so it is not installed again over the live toolchain.
    [[ -f "$HOME/.cargo/env" ]] && source "$HOME/.cargo/env"
    if command -v rustup &>/dev/null; then
        log_info "rustup already installed ($(rustup --version 2>/dev/null))"
        return 0
    fi

    # A distro rust stays: other packages may depend on it. ~/.cargo/env puts rustup's
    # proxies first on PATH; removing the package is the human's call.
    if command -v pacman &>/dev/null && pacman -Q rust &>/dev/null; then
        log_warn "Distro package rust is installed; rustup's toolchain shadows it. Remove it with: sudo pacman -R rust"
    elif command -v dpkg &>/dev/null && dpkg -s rustc &>/dev/null; then
        log_warn "Distro package rustc is installed; rustup's toolchain shadows it. Remove it with: sudo apt remove rustc cargo"
    fi

    log_info "Downloading and installing rustup..."
    # pipefail: a failed curl would otherwise feed sh an empty script that exits 0
    if (set -o pipefail; curl --proto '=https' --tlsv1.2 -fsSL https://sh.rustup.rs | sh -s -- -y) &&
        source "$HOME/.cargo/env" && command -v rustup &>/dev/null; then
        log_info "rustup installed ($(rustup --version 2>/dev/null))"
    else
        log_error "Failed to install rustup"
        return 1
    fi
}

# The local Rust tools, one name:relative-source-dir a line: the one list build_local_rust_tools
# builds, and what readers outside the installer read. The dir is the crate's own, never the workspace
# root its binary lands under (.local/src/target/release): home-config's fleet-worker role hashes each dir as its install
# key, and .local/src changes with nearly every merge.
# The list is data, local-rust-tools.list beside this file: fleet-node ready (Rust) and dotfiles-autopull
# read the same file. Exported with the function, which a child bash runs without this file's location.
LOCAL_RUST_TOOLS_LIST="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)/local-rust-tools.list"
export LOCAL_RUST_TOOLS_LIST
local_rust_tools() { cat "$LOCAL_RUST_TOOLS_LIST"; }

# build_tool <name> <build dir> <binary>: its release build, in its turn and its own scope (`agent-core build run`).
# The binary is the crate's own name, which a link of another name (agent-web-exit -> fleet-checks) does not
# share, so a link is built by what it points at. A failure is said and returned; rc 76 when no room came for
# it, and then no later tool is worth a wait of its own.
build_tool() {
    local rc=0
    log_info "Building $1 (cargo build --release --bin $3)..."
    (cd "$2" && "$(installer_agent_core)" build run --need release -- cargo build --release --bin "$3") || rc=$?
    case $rc in
        0) ;;
        76) log_warn "$("$(installer_agent_core)" build why "$rc") past its wait: $1 and the tools after it not built; re-run with memory free." ;;
        *) log_warn "$1 build failed; existing binary (if any) left in place." ;;
    esac
    return "$rc"
}

# installer_agent_core -> the agent-core build_tool runs each build through; DOTFILES_AGENT_CORE names another (tests).
installer_agent_core() { echo "${DOTFILES_AGENT_CORE:-$HOME/.dotfiles/.local/bin/agent-core}"; }

# agent_core_bins <checkout> <verb> [args]: `agent-core bins <verb>` of <checkout>'s own build, built first (one crate, one
# job, as fleet-bootstrap does) when it is missing or predates the verb. Not through dotfiles-autopull --build: that needs
# this answer to know what to build.
agent_core_bins() {
    local d=$1 ac=${DOTFILES_AGENT_CORE:-$1/.local/src/target/release/agent-core}
    shift
    local rc=0
    "$ac" bins "$@" 2>/dev/null || rc=$?
    [ "$rc" -ne 0 ] || return 0
    # Only an agent-core that is missing or lacks the verb (127, 126, 64) is rebuilt; any other exit is an answer it gave.
    [[ $rc =~ ^(64|126|127)$ ]] || return "$rc"
    # shellcheck source=../../lib/machine-role.sh
    (. "$d/.local/lib/machine-role.sh" && ! machine_compiles) 2>/dev/null && { echo "agent_core_bins: no agent-core here answers 'bins $*' and this host compiles nothing; fleet-bootstrap on a host that compiles clears it" >&2; return "$rc"; }
    [ -r "$HOME/.cargo/env" ] && . "$HOME/.cargo/env"
    (cd "$d/.local/src" && cargo build --release -j1 -p fleet --features front --bin agent-core) >&2 || { echo "agent_core_bins: building agent-core failed, so 'bins $*' has no answer" >&2; return 1; }
    "$ac" bins "$@"
}

# Build local Rust tools that live in the dotfiles and symlink them onto PATH.
# Single static binaries, identical on macOS and Linux. Failures are non-fatal so
# the rest of the install proceeds. Mirrors notes-bootstrap's build_notes_cli.
# With names (build_local_rust_tools agent-panel agent-web) it builds just those.
# In a git checkout dotfiles-autopull --build makes the binaries, in the one build tree its passes keep
# warm, so a tool a pass already built at HEAD costs a no-op and not a second compile (ctl-hel1, hc-2333).
# A tree with no .git (the fleet-agent image's snapshot, which no autopull keeps) builds in place; there,
# with FLEET_PREBUILT_TOOLS set, a tool whose binary is already in its target/release is not built: the
# image copies in the binaries a content-keyed earlier build made (containers/fleet-agent/collect-tools.sh),
# so a run compiles only what that build lacks.
# shellcheck disable=SC2120 # names are passed by hand (a PR's After deploy line), not by a caller here
build_local_rust_tools() {
    log_section "Building local Rust tools${*:+: $*}"

    if ! command -v cargo &>/dev/null; then
        log_warn "cargo not found — skipping local Rust tools (install rustup first)"
        return 0
    fi

    mkdir -p "$HOME/.local/bin"

    # A link the checkout tracks into a crate's build (`agent-core bins crate-links`: agent-queue) is stow's to
    # place, so it gets no ln here, only the build it dangles without.
    local name bin how dir names=() bins=() hows=() dirs=() links
    links=$(agent_core_bins "$HOME/.dotfiles" crate-links "$HOME/.dotfiles") || { links=''; log_warn "no crate links listed, so the stow-placed tools (the fronts) are not built; fix agent-core and re-run."; }
    while IFS=$'\t' read -r name bin how dir; do
        [[ $# -eq 0 ]] || [[ " $* " == *" $name "* ]] || continue
        names+=("$name") bins+=("$bin") hows+=("$how") dirs+=("$dir")
    done < <(
        local_rust_tools | while IFS=: read -r name dir; do
            printf '%s\t%s\tln\t%s\n' "$name" "$HOME/.dotfiles/.local/src/target/release/$name" "$HOME/.dotfiles/$dir"
        done
        printf '%s\n' "$links" | while IFS=$'\t' read -r name bin; do
            [[ -n "$name" ]] || continue
            printf '%s\t%s\tstow\t%s\n' "$name" "$bin" "$(agent_core_bins "$HOME/.dotfiles" bin-build-dir "$HOME/.dotfiles" "${bin%/target/release/*}" "${bin##*/}")"
        done
    )
    [[ ${#names[@]} -gt 0 ]] || return 0

    # core: with no .git, the agent-core each build runs through (`agent-core build run`, as dotfiles-autopull's do: its own
    # memory-capped scope, so a build on a fleet node cannot fill the user slice and get a session killed (ctl-hel1,
    # ar-10035), in its turn among the host's builds (ar-10550)). fleet-bootstrap builds it, which on such a tree stops
    # there, at the first tool that needs a build, so prebuilt tools are linked with no cargo run. 'no' (not built, or
    # no room came) builds no later tool and still links the prebuilt ones.
    local by_autopull='' core=''
    if [[ -d "$HOME/.dotfiles/.git" ]]; then
        by_autopull=1
        bash "$HOME/.dotfiles/.local/bin/dotfiles-autopull" --build "${names[@]}" ||
            log_warn "dotfiles-autopull --build did not end every build; existing binaries (if any) left in place."
    fi

    local i
    for i in "${!names[@]}"; do
        name=${names[i]} bin=${bins[i]}
        if [[ -z "$by_autopull" ]] && ! [[ -n "${FLEET_PREBUILT_TOOLS:-}" && -x "$bin" ]]; then
            [[ -n "$core" ]] || { bootstrap_fleet "$HOME/.dotfiles" agent-core; core=$(installer_agent_core); [[ -x "$core" ]] || { log_warn "agent-core is not built, so no local Rust tool is; run fleet-bootstrap once the build is fixed."; core=no; }; }
            [[ "$core" != no ]] || continue
            build_tool "$name" "${dirs[i]}" "${bin##*/}" || { [[ $? -ne 76 ]] || core=no; continue; }
        elif [[ ! -x "$bin" ]]; then
            log_warn "$name has no build; dotfiles-autopull's next pass tries it again."
            continue
        fi
        if [[ "${hows[i]}" == ln ]]; then
            ln -sf "$bin" "$HOME/.local/bin/$name"
            log_info "$name -> ~/.local/bin/$name"
        else
            log_info "$name in place, linked by stow as ~/.local/bin/$name"
        fi
    done
}

# --- fleet: what an agent session runs (fleet-node install) -----------------
# One definition for every node: a native host and the fleet-agent image both
# install through these steps, so their tool versions cannot drift apart.

# The packages the fleet module needs.
install_fleet_packages() {
    log_section "Installing fleet packages"
    install_catalog FLEET
}

# The fleet module's steps, the same on every OS that runs agent sessions.
fleet_steps() {
    step fleet      install_fleet_packages
    step fleet      install_tmux
    step fleet      install_agent_harnesses
    step fleet      install_rust
    step fleet      build_fleet_tools
    step fleet      install_fleet_build_tools
}

# tmux 3.8 with tree-mode-self-kill.patch, built from the release tarball into
# /usr/local, for an OS with no package of it (.local/src/tmux/patched/README.md
# says why; tests/Dockerfile builds it the same way). Skipped once built.
build_tmux_patched_source() {
    local ref=3.8 patch="$HOME/.dotfiles/.local/src/tmux/patched/tree-mode-self-kill.patch"
    local mark=/usr/local/share/tmux-patched/0985de0bc6
    if [[ -e "$mark" ]] && [[ "$(/usr/local/bin/tmux -V 2>/dev/null)" == "tmux $ref" ]]; then
        log_info "tmux $ref (patched) already built"
        return 0
    fi
    # A subshell whose EXIT trap removes the build dir, so a killed install leaves no tarball in a tmpfs /tmp.
    local tmp
    tmp=$(mktemp -d)
    (
        trap 'rm -rf "$tmp"' EXIT
        curl -fsSL -o "$tmp/tmux.tar.gz" "https://github.com/tmux/tmux/releases/download/$ref/tmux-$ref.tar.gz" &&
            tar xf "$tmp/tmux.tar.gz" -C "$tmp" &&
            (cd "$tmp/tmux-$ref" && patch -p1 <"$patch" && ./configure --prefix=/usr/local && make -j"$(nproc)") &&
            (cd "$tmp/tmux-$ref" && sudo make install) &&
            sudo mkdir -p "${mark%/*}" && sudo touch "$mark" &&
            log_info "$(/usr/local/bin/tmux -V) (patched) installed"
    )
    local rc=$?
    [[ $rc -eq 0 ]] || log_error "tmux $ref build failed"
    return "$rc"
}

# Claude Code from its native installer (per user, ~/.local/bin/claude), then
# codex and opencode from npm into ~/.local where the OS packages carry neither, then agy.
install_agent_harnesses() {
    log_section "Installing agent harnesses (claude, codex, opencode, agy)"
    mkdir -p "$HOME/.local/bin"
    if [[ -x "$HOME/.local/bin/claude" ]]; then
        log_info "claude already installed ($("$HOME/.local/bin/claude" --version 2>/dev/null))"
    else
        # pipefail: a failed curl would otherwise feed bash an empty script that exits 0. Three
        # tries with the npm loop's backoff below: the download drops now and then (image run
        # 46116188081, curl 56 mid-transfer).
        local claude_try
        for claude_try in 1 2 3; do
            (set -o pipefail; curl -fsSL https://claude.ai/install.sh | bash) && break
            [[ $claude_try -eq 3 ]] && { log_error "claude install failed"; return 1; }
            log_warn "claude install failed, try $claude_try of 3"
            sleep $((claude_try * ${HARNESS_NPM_BACKOFF_S:-15}))
        done
    fi
    local entry bin pkg try out got failed=0
    for entry in codex:@openai/codex opencode:opencode-ai; do
        bin="${entry%%:*}" pkg="${entry#*:}"
        if command -v "$bin" &>/dev/null; then
            log_info "$bin already installed"
        elif command -v npm &>/dev/null; then
            # Three tries with a growing backoff, then a failed step: the registry drops a fetch now
            # and then, and a warning let the fleet-agent image build on, to fail its smoke 3 min
            # later (runs 45294263315 and 45294498605, ar-5027).
            got=0
            for try in 1 2 3; do
                if out=$(npm install -g --prefix "$HOME/.local" "$pkg" 2>&1); then got=1; break; fi
                [[ $try -eq 3 ]] || { log_warn "$bin install failed (npm $pkg), try $try of 3"; sleep $((try * ${HARNESS_NPM_BACKOFF_S:-15})); }
            done
            # The others still install: the failure is the step's return, after agy.
            [[ $got -eq 1 ]] || { log_error "$bin install failed (npm $pkg): $(tail -n 3 <<<"$out")"; failed=1; continue; }
            log_info "$bin installed"
        else
            log_warn "npm not found, skipping $bin"
        fi
    done
    # agy, Google's Antigravity CLI; one already there is brought up to date (it also self-updates
    # as it runs). Its installer has no flag to leave the shell rc files alone: it always ends in
    # `agy install`, which appends a hard-coded PATH line to each of them and purges aliases there.
    # So it runs under a scratch HOME and only the binary lands in ours (~/.local/bin is on PATH).
    bin="$HOME/.local/bin"
    if [[ -x "$bin/agy" ]]; then
        "$bin/agy" update &>/dev/null && log_info "agy up to date ($("$bin/agy" --version 2>/dev/null))" ||
            log_warn "agy update failed"
        return "$failed"
    fi
    # An if, not a bare command: under the installer's set -e a failed download would end the run.
    local scratch
    scratch=$(mktemp -d)
    if (trap 'rm -rf "$scratch"' EXIT; set -o pipefail; curl -fsSL https://antigravity.google/cli/install.sh | HOME="$scratch" bash -s -- --dir "$bin") &>/dev/null &&
        [[ -x "$bin/agy" ]]; then
        log_info "agy installed ($("$bin/agy" --version 2>/dev/null))"
    else
        log_warn "agy install failed"
    fi
    return "$failed"
}

# pnpm and uv, what the standard fleet_repos build with (personal-sites is a pnpm workspace, trader's
# checks install their pins with uv), and kubectl, which the lease holder's lanes read home-k3s with.
# Arch's catalog carries all three (PACKAGES_FLEET_ARCH); apt carries none, so on Debian and the
# fleet-agent image pnpm comes from npm into ~/.local, uv from its standalone installer into
# ~/.local/bin, told to leave the shell rc files alone (home-config hc-746), and kubectl from
# dl.k8s.io, checked against its published sha256. Unpinned, like codex and opencode: the image tag
# pins what a node runs. Last in fleet_steps, so a failed download fails the install only after the
# session tools are built.
install_fleet_build_tools() {
    log_section "Installing fleet build tools (pnpm, uv, kubectl)"
    mkdir -p "$HOME/.local/bin"
    local bin try out vargs failed=0
    for bin in pnpm uv kubectl; do
        if command -v "$bin" &>/dev/null; then
            log_info "$bin already installed"
            continue
        fi
        if [[ $bin == pnpm ]] && ! command -v npm &>/dev/null; then
            log_error "pnpm install failed: npm not found"
            failed=1
            continue
        fi
        for try in 1 2 3; do
            case $bin in
                pnpm) out=$(npm install -g --prefix "$HOME/.local" pnpm 2>&1) ;;
                uv) out=$( (set -o pipefail; curl -LsSf https://astral.sh/uv/install.sh |
                    UV_INSTALL_DIR="$HOME/.local/bin" UV_NO_MODIFY_PATH=1 sh) 2>&1) ;;
                kubectl) out=$(install_kubectl_release 2>&1) ;;
            esac && [[ -x "$HOME/.local/bin/$bin" ]] && break
            [[ $try -eq 3 ]] || { log_warn "$bin install failed, try $try of 3"; sleep $((try * ${HARNESS_NPM_BACKOFF_S:-15})); }
        done
        if [[ -x "$HOME/.local/bin/$bin" ]]; then
            [[ $bin == kubectl ]] && vargs='version --client' || vargs=--version
            # shellcheck disable=SC2086 # vargs is a word list
            log_info "$bin installed ($("$HOME/.local/bin/$bin" $vargs 2>/dev/null | sed -n 1p))"
        else
            log_error "$bin install failed: $(tail -n 3 <<<"$out")"
            failed=1
        fi
    done
    return "$failed"
}

# The current stable kubectl from dl.k8s.io into ~/.local/bin, moved into place only once its sha256 matches.
install_kubectl_release() {
    local arch ver url sum part="$HOME/.local/bin/.kubectl.part"
    case $(uname -m) in
        x86_64) arch=amd64 ;;
        aarch64 | arm64) arch=arm64 ;;
        *) echo "no kubectl build for $(uname -m)"; return 1 ;;
    esac
    ver=$(curl -fsSL https://dl.k8s.io/release/stable.txt) || return 1
    url="https://dl.k8s.io/release/$ver/bin/linux/$arch/kubectl"
    sum=$(curl -fsSL "$url.sha256") && [ -n "$sum" ] || { echo "could not fetch $url.sha256"; return 1; }
    if curl -fsSL -o "$part" "$url" && echo "$sum  $part" | sha256sum --check --quiet; then
        chmod 755 "$part" && mv "$part" "$HOME/.local/bin/kubectl"
    else
        rm -f "$part"
        return 1
    fi
}

# gitleaks from its latest GitHub release into ~/.local/bin, for an OS whose package predates 8.19
# (Debian, WSL; packages.conf BASIC REQUIREMENTS says what needs it). The tarball is checked against the
# release's checksums file before the binary moves into place. Skipped when gitleaks is already on PATH.
install_gitleaks_release() {
    log_section "Installing gitleaks (upstream release)"
    if command -v gitleaks &>/dev/null; then
        log_info "gitleaks already installed ($(gitleaks version 2>/dev/null))"
        return 0
    fi
    local arch tag ver base asset sum tmp rc=1
    case $(uname -m) in
        x86_64) arch=x64 ;;
        aarch64 | arm64) arch=arm64 ;;
        *) log_error "no gitleaks build for $(uname -m)"; return 1 ;;
    esac
    # The latest-release page redirects to its tag, which needs no API token.
    tag=$(curl -fsSI https://github.com/gitleaks/gitleaks/releases/latest | sed -n 's|^[Ll]ocation: .*/tag/\(v[0-9.]*\).*|\1|p')
    [[ -n "$tag" ]] || { log_error "gitleaks install failed: could not read the latest release tag"; return 1; }
    ver=${tag#v}
    base="https://github.com/gitleaks/gitleaks/releases/download/$tag"
    asset="gitleaks_${ver}_linux_${arch}.tar.gz"
    tmp=$(mktemp -d)
    mkdir -p "$HOME/.local/bin"
    if (
        trap 'rm -rf "$tmp"' EXIT
        sum=$(curl -fsSL "$base/gitleaks_${ver}_checksums.txt" | awk -v a="$asset" '$2 == a {print $1}') && [[ -n "$sum" ]] &&
            curl -fsSL -o "$tmp/$asset" "$base/$asset" &&
            echo "$sum  $tmp/$asset" | sha256sum --check --quiet &&
            tar -xzf "$tmp/$asset" -C "$tmp" gitleaks &&
            install -m 755 "$tmp/gitleaks" "$HOME/.local/bin/gitleaks"
    ); then
        log_info "gitleaks installed ($("$HOME/.local/bin/gitleaks" version))"
        rc=0
    else
        log_error "gitleaks $ver install failed"
    fi
    return "$rc"
}

# Every local Rust tool, not a subset: a node may hold the fleet lease, and the holder runs them all
# (kblab for the action table's rows, hub for hub-needs-page.service's `hub needs --page`; ar-7433).
build_fleet_tools() {
    build_local_rust_tools
}

# This machine's own ssh key, for a machine you sign in to by hand: its own module (sshkey), so a
# fleet node (--only base,fleet,dotfiles) never makes one. Git's identity and credential helper
# are the stowed .gitconfig: writing them here first left a real ~/.gitconfig that stow then
# refused to replace on a clean node.
setup_ssh_key() {
    log_section "SSH key"

    if [[ ! -f ~/.ssh/id_ed25519 ]]; then
        log_info "Generating SSH key..."
        mkdir -p ~/.ssh
        ssh-keygen -t ed25519 -C "kblack0610@gmail.com" -N "" -f ~/.ssh/id_ed25519
        eval "$(ssh-agent -s)" &>/dev/null
        ssh-add ~/.ssh/id_ed25519 &>/dev/null
        log_info "SSH key generated: ~/.ssh/id_ed25519.pub"
    else
        log_info "SSH key already exists"
    fi
}

# Links each submodule path (relative to the checkout, the cwd) as one directory: dotfiles-deploy
# once the fleet crate is built, before that fleet-bootstrap builds it.
link_submodules() {
    local sub only=()
    bootstrap_fleet "$PWD" dotfiles-deploy
    if [ ! -x ./.local/bin/dotfiles-deploy ]; then
        log_warn "dotfiles-deploy is not built, so stow would lay the submodules out per file (ar-6981); not applying"
        return 1
    fi
    for sub; do only+=(--only "$sub"); done
    ./.local/bin/dotfiles-deploy --apply "${only[@]}" \
        || log_warn "a submodule is not one directory link (see the SKIP line above)"
}

# bootstrap_fleet <checkout> <front>: when <front> is not built, run fleet-bootstrap once per install
# (a failed build is not retried by the next caller). Not on a work machine: work-deploy owns its links.
bootstrap_fleet() {
    [ -x "$1/.local/bin/$2" ] || [ -n "${FLEET_BOOTSTRAP_TRIED:-}" ] && return 0
    FLEET_BOOTSTRAP_TRIED=1
    # shellcheck source=../../lib/machine-role.sh
    ! (. "$1/.local/lib/machine-role.sh" && is_work_machine) || return 0
    "$1/.local/bin/fleet-bootstrap" "$1" || log_warn "fleet-bootstrap failed; run it again once the build is fixed"
}

# Links every overlay path that resolves to nothing. Not built yet: dotfiles-autopull attaches
# them after its first build.
attach_overlay_missing() {
    local dd="$HOME/.dotfiles/.local/bin/dotfiles-deploy"
    if [ -x "$dd" ]; then
        "$dd" --apply --missing \
            || log_warn "dotfiles-deploy could not attach every overlay path; run it to see which"
    else
        log_warn "dotfiles-deploy is not built yet; dotfiles-autopull attaches what stow skipped after its build"
    fi
}

# Apply dotfiles with stow
apply_dotfiles() {
    log_section "Applying dotfiles"

    if ! command -v stow &>/dev/null; then
        log_warn "stow not installed, skipping dotfiles"
        return 0
    fi

    cd ~/.dotfiles

    # Remove existing rc files; a physical ~/.zshenv (rustup-init's line, which the tracked one carries) moves aside
    rm -f ~/.bashrc ~/.zshrc
    [[ -f ~/.zshenv && ! -L ~/.zshenv ]] && mv -n ~/.zshenv ~/.zshenv.preinstall.bak

    # A tree with no git (the fleet-agent image copies one commit's files, not a clone) has no
    # submodules to check out and no hooks to run; the rest applies as it does to a clone.
    if [ -e .git ]; then
        # Check out git submodules (.local/src/android-suite, gungan, muxpoon). Force HTTPS +
        # gh credential to survive networks that block SSH:22 (the submodule .gitmodules URLs
        # are git@github.com:), cap the time, fail-soft.
        timeout 120 git -c url."https://github.com/".insteadOf="git@github.com:" \
            submodule update --init --recursive 2>/dev/null \
            || log_warn "submodule update failed/skipped; run 'git submodule update --init' manually"

        # A submodule deploys as ONE directory link. stow lays it out file by file, its .git
        # link then reads the gitfile from the wrong place, and dotfiles-deploy reports MIRROR
        # (ar-6981). Link each before stow runs: stow leaves a directory link it owns alone.
        # One whose $HOME parent is reached through a link is skipped: --only also repairs the
        # fold above a path, and an unfold moves files, which is a hand step, never this one.
        local sub up home subs=()
        home="$(cd -P -- "$HOME" && pwd -P)"
        while read -r _ sub; do
            up="${sub%/*}"
            if [ ! -e "$HOME/$up" ] || [ "$(cd -P -- "$HOME/$up" && pwd -P)" = "$home/$up" ]; then
                subs+=("$sub")
            fi
        done < <(git config -f .gitmodules --get-regexp '\.path$' 2>/dev/null)
        [ "${#subs[@]}" -eq 0 ] || link_submodules "${subs[@]}" || return 1
    fi

    # --no-folding: per-item symlinks so the private overlay (~/.dotfiles-private)
    # can contribute siblings into shared dirs (.claude/skills, .config, ...) without
    # stow tree-folding a whole dir into one symlink and blocking the overlay.
    stow --no-folding .

    if [ -e .git ]; then
        # Configure git to use custom hooks directory (for auto-commit of claude history, etc.)
        git config core.hooksPath .githooks
        log_info "Git hooks configured"
    else
        log_info "~/.dotfiles is not a git checkout: submodules and hooks skipped"
    fi

    deploy_skills

    log_info "Dotfiles applied"
}

# Link every skill in both repos into ~/.claude/skills.
#
# stow deliberately does NOT deploy .claude/skills (it is in .stow-local-ignore
# on both sides). It cannot: stow mirrors the source path, so the categorised
# layout .claude/skills/<category>/<name>/ would land as a nested directory, and
# Claude Code only reads personal skills one level down, at
# ~/.claude/skills/<name>/SKILL.md. skill-deploy flattens category -> name while
# linking, which is the whole reason it owns this tree alone.
#
# Called from BOTH apply_dotfiles and setup_dotfiles_private on purpose. Only
# install_wsl, install_arch, install_mac and the generic install_all call setup_dotfiles_private;
# debian and android call apply_dotfiles only, so hooking just the private path
# would leave those machines with no skills at all. The script is idempotent by
# construction, so running it twice is a no-op, and it links whichever repos
# exist - a public-only machine gets the public half and nothing dangles.
deploy_skills() {
    local sd="$HOME/.dotfiles/.local/bin/skill-deploy"
    bootstrap_fleet "$HOME/.dotfiles" skill-deploy
    [ -x "$sd" ] || { log_warn "skill-deploy is not built; dotfiles-autopull links the skills once it is"; return 0; }
    # Non-fatal: a conflict must not abort an install.
    "$sd" --quiet || log_warn "skill-deploy reported conflicts; run 'skill-deploy --dry-run' to inspect"
}

# Clone + stow the PRIVATE overlay (~/.dotfiles-private) on top of the public repo.
# Optional: a machine is fully functional from the public repo alone. Only clones
# when GitHub auth is available; skips cleanly otherwise. Idempotent.
setup_dotfiles_private() {
    log_section "Applying private dotfiles overlay (optional)"

    if ! command -v stow &>/dev/null; then
        log_warn "stow not installed, skipping private overlay"
        return 0
    fi

    local PRV="$HOME/.dotfiles-private"
    if [ ! -d "$PRV" ]; then
        # Signed in to gh: clone over https with gh as the credential helper. Not `gh repo clone`,
        # which follows the login's git_protocol: a worker whose login chose ssh has no github.com
        # host key or key, and its clone failed (hp-victus, hc-1365).
        if gh auth status &>/dev/null; then
            log_info "Cloning private overlay -> $PRV"
            git -c credential.https://github.com.helper= \
                -c 'credential.https://github.com.helper=!gh auth git-credential' \
                clone https://github.com/Kblack0610/.dotfiles-private.git "$PRV" \
                || { log_warn "Private overlay clone failed; continuing public-only"; return 0; }
        elif ssh -T -o BatchMode=yes -o ConnectTimeout=5 git@github.com 2>&1 | grep -qiE 'success|authenticat'; then
            log_info "Cloning private overlay -> $PRV"
            git clone git@github.com:Kblack0610/.dotfiles-private.git "$PRV" \
                || { log_warn "Private overlay clone failed; continuing public-only"; return 0; }
        else
            log_warn "No GitHub auth; skipping private overlay (public-only machine)"
            return 0
        fi
    fi
    # GitHub is the overlay's mirror and its canonical forge is private, so the clone comes from
    # GitHub and the overlay's own script points origin at that forge, keeping GitHub as `github`.
    if [ -x "$PRV/.local/bin/dotfiles-private-remotes" ]; then
        "$PRV/.local/bin/dotfiles-private-remotes" "$PRV" >/dev/null ||
            log_warn "Could not point $PRV at its canonical forge (dotfiles-private-remotes)"
    fi
    ( cd "$PRV" && git pull --ff-only 2>/dev/null || true )

    # The overlay's pre-commit is its secret scan; a clone does not carry this setting.
    git -C "$PRV" config core.hooksPath .githooks \
        || log_warn "Could not wire the overlay's hooks; its secret scan is off"

    if ( cd "$PRV" && stow --no-folding --target="$HOME" . ); then
        log_info "Private overlay applied"
    else
        log_warn "Private overlay stow reported conflicts (expected on a folded box); reconciling links directly"
    fi

    # stow silently skips any overlay path that a pre-existing (public-pointing)
    # symlink already occupies, so on a folded box it attaches nothing. Link whatever
    # still resolves to nothing - idempotent, a file in $HOME is never replaced.
    attach_overlay_missing

    # Again, now that the private half exists: apply_dotfiles ran before the
    # overlay was cloned, so its pass linked only the public skills.
    deploy_skills
}

# Link ~/.claude/plans to the one plan store, ~/.agent/plans/_live (claude-acct plans-store, the fleet crate's src/acct/link.rs).
# Before store-sync has brought _live it links nothing; the next `cl` links it.
setup_ai_memory() {
    log_section "Linking the Claude plan store"
    "$HOME/.local/bin/claude-acct" plans-store
}

# Install NPM packages — reads NPM_PACKAGES from packages.conf
install_npm_packages() {
    if ! command -v npm &>/dev/null; then
        log_warn "npm not found, skipping npm packages"
        return 0
    fi

    log_section "Installing NPM global packages"

    if [[ -z "$NPM_PACKAGES" ]]; then
        log_warn "NPM_PACKAGES not defined in packages.conf — skipping"
        return 0
    fi

    for package in $NPM_PACKAGES; do
        log_info "Installing $package..."
        if npm install -g "$package" &>/dev/null; then
            log_info "✓ $package installed"
        else
            log_warn "✗ Failed to install $package"
        fi
    done
}

# Install the music production rig (REAPER + plugins). Arch only for now.
install_music() {
    log_section "Installing music production rig"
    log_info "No default implementation - override in OS-specific file"
}

# keyd (key remapping daemon: F12 -> Super layer) with the stowed config. Debian stable has no
# keyd package (Ubuntu 23.10+ universe does): with none installed it says where to get it.
setup_keyd() {
    log_section "Setting up keyd (key remapping)"

    [[ -n "$PKG_INSTALL" ]] && "$PKG_INSTALL" "keyd"
    if ! command -v keyd &>/dev/null; then
        log_warn "keyd not available from the package manager - install from source: https://github.com/rvaiya/keyd"
        return 0
    fi

    local src="$HOME/.dotfiles/.config/keyd/default.conf"
    local dst="/etc/keyd/default.conf"

    if [[ ! -f "$src" ]]; then
        log_warn "keyd source config not found at $src - skipping"
        return 0
    fi

    sudo install -Dm644 "$src" "$dst"
    log_info "Installed keyd config to $dst"

    # The packaged unit never restarts keyd after a crash (hc-2492).
    sudo install -Dm644 "$HOME/.dotfiles/.config/keyd/restart.conf" /etc/systemd/system/keyd.service.d/restart.conf
    sudo systemctl daemon-reload

    sudo systemctl enable --now keyd
    sudo keyd reload &>/dev/null || true
    log_info "keyd enabled and reloaded"
}

# Render theme-switch's generated output: the THEME_TARGETS_<OS> list in packages.conf. Those
# files are NOT tracked -- they are the render of a tracked palette + template, and tracking them
# meant the theme-day/theme-night timers dirtied the repo twice a day. A fresh clone therefore
# has none of them, and sketchybarrc hard-`source`s colors.sh, so it must be rendered at install.
#
# --only the generated targets on purpose: termux is the one TRACKED render (the phone reads it
# over git), it already ships correct, and re-rendering it here would leave a fresh install with
# a dirty tree before first login.
setup_theme() {
    log_section "Rendering theme (generated config)"

    local targets_var="THEME_TARGETS_${PKG_OS^^}"
    local targets="${!targets_var:-}"
    if [[ -z "$targets" ]]; then
        log_warn "$targets_var not defined in packages.conf - skipping"
        return 0
    fi

    local theme_switch="$HOME/.local/bin/theme-switch"
    if [[ ! -x "$theme_switch" ]]; then
        log_warn "theme-switch not found at $theme_switch - skipping"
        log_info "Render later with:  theme-switch <theme> --only $targets"
        return 0
    fi

    # Honour a theme already chosen on this machine; otherwise the daytime
    # default, matching what theme-day.timer applies at 07:00.
    local state="$HOME/.config/theme/current"
    local theme="batman"
    [[ -r "$state" ]] && theme="$(<"$state")"

    log_info "Rendering generated theme files for: $theme"
    "$theme_switch" "$theme" --only "$targets"
}

# Printed after a real (non dry-run) install. OS installers override this to
# add their own manual follow-ups.
post_install_notes() {
    log_section "Installation Complete!"
    log_info "Please restart your terminal or run: source ~/.zshrc"
}

# Modules: every line of install_all is `step <module> <function>`, and the
# INSTALL_ONLY / INSTALL_WITH / INSTALL_WITHOUT / INSTALL_MODE env vars (set
# by install.sh flags) pick which run. INSTALL_SKIP_STEPS (--skip-steps) then drops single
# steps by function name from the selected modules. See README.md "Modules".

# Modules install_all names, in first-seen order, and the steps under each.
declare -ga _INSTALL_MODULES=()
declare -gA _INSTALL_MODULE_STEPS=()

# _csv_has <csv> <item> - true when item is one of the comma-separated values.
_csv_has() {
    [[ ",$1," == *",$2,"* ]]
}

# module_selected <module> - true when the module should run this install.
module_selected() {
    local module="$1"
    if [[ -n "${INSTALL_ONLY:-}" ]]; then
        _csv_has "$INSTALL_ONLY" "$module"
        return
    fi
    _csv_has "${INSTALL_WITHOUT:-}" "$module" && return 1
    _csv_has "${INSTALL_WITH:-}" "$module" && return 0
    local optional="${INSTALL_OPTIONAL_MODULES:-}"
    ! _csv_has "${optional// /,}" "$module"
}

# step <module> <function> - run one install step if its module is selected.
step() {
    local module="$1" fn="$2"
    if [[ -z "${_INSTALL_MODULE_STEPS[$module]+x}" ]]; then
        _INSTALL_MODULES+=("$module")
        _INSTALL_MODULE_STEPS[$module]=""
    fi
    case "${INSTALL_MODE:-run}" in
        list)
            _INSTALL_MODULE_STEPS[$module]+="${_INSTALL_MODULE_STEPS[$module]:+ }$fn"
            return 0
            ;;
        dry-run)
            module_selected "$module" && ! _csv_has "${INSTALL_SKIP_STEPS:-}" "$fn" && printf '  %-12s %s\n' "$module" "$fn"
            return 0
            ;;
    esac
    module_selected "$module" || return 0
    _csv_has "${INSTALL_SKIP_STEPS:-}" "$fn" && return 0
    "$fn"
}

# Collect the module table by walking install_all without running anything.
_collect_modules() {
    _INSTALL_MODULES=()
    _INSTALL_MODULE_STEPS=()
    INSTALL_MODE=list install_all
}

# Fail loudly on a module or step name this OS does not have; a typo must not turn
# `--only musik` into an install that silently does nothing.
validate_module_names() {
    local known
    known=$(IFS=,; echo "${_INSTALL_MODULES[*]}")
    local var name bad=0 module steps
    local all_steps=""
    for module in "${_INSTALL_MODULES[@]}"; do
        steps="${_INSTALL_MODULE_STEPS[$module]}"
        all_steps+="${all_steps:+,}${steps// /,}"
    done
    local IFS=,
    for name in ${INSTALL_SKIP_STEPS:-}; do
        [[ -z "$name" ]] && continue
        if ! _csv_has "$all_steps" "$name"; then
            log_error "Unknown step '$name' (INSTALL_SKIP_STEPS). Available here: $all_steps"
            bad=1
        fi
    done
    unset IFS
    for var in INSTALL_ONLY INSTALL_WITH INSTALL_WITHOUT; do
        local IFS=,
        for name in ${!var:-}; do
            [[ -z "$name" ]] && continue
            if ! _csv_has "$known" "$name"; then
                log_error "Unknown module '$name' (${var}). Available here: $known"
                bad=1
            fi
        done
    done
    return "$bad"
}

print_modules() {
    local module mark
    echo "Modules (* = runs by default; opt-in ones need --with or --only):"
    for module in "${_INSTALL_MODULES[@]}"; do
        mark=" "
        if INSTALL_ONLY="" INSTALL_WITH="" INSTALL_WITHOUT="" module_selected "$module"; then
            mark="*"
        fi
        printf '  %s %-12s %s\n' "$mark" "$module" "${_INSTALL_MODULE_STEPS[$module]}"
    done
}

# Entry point for every OS installer: validate the selection, then list,
# dry-run, or install.
run_install() {
    _collect_modules
    validate_module_names || return 1
    case "${INSTALL_MODE:-run}" in
        list)
            print_modules
            ;;
        dry-run)
            log_section "Dry run: steps that would run"
            INSTALL_MODE=dry-run install_all
            ;;
        *)
            install_all
            post_install_notes
            ;;
    esac
}

# The steps every installer starts with, in order. An OS with a step of its own among them defines the
# hook for that point after sourcing this file: pre_update_steps, post_basics_steps, post_zsh_steps.
run_hook() {
    if declare -F "$1" >/dev/null; then "$1"; fi
}
install_core_steps() {
    step base       create_directories
    run_hook pre_update_steps
    step base       update_system
    step base       install_basics
    run_hook post_basics_steps
    step dev        install_tools
    step shell      install_terminal
    step base       install_runtime

    step shell      install_zsh
    run_hook post_zsh_steps
    step shell      install_oh_my_zsh
    step shell      install_starship

    step dev        install_nvim
    step dev        install_tmux
    step dev        install_lazygit
}

# Main installation orchestrator. Steps run in this order; the module label
# only decides whether a step runs.
install_all() {
    install_core_steps
    step dev        install_kitty
    step dev        install_rust
    step dev        build_local_rust_tools

    fleet_steps

    step containers install_kubernetes
    step containers setup_kubernetes

    step printing   setup_printing

    step desktop    install_gui

    step shell      install_fonts
    step sshkey     setup_ssh_key
    step dev        install_npm_packages
    step dotfiles   apply_dotfiles
    step dotfiles   setup_dotfiles_private
    step dotfiles   setup_ai_memory
}

# Export all functions for overriding
export -f log_info log_ok log_error log_warn log_section
export -f create_directories update_system
export -f install_core_steps
export -f use_pacman detect_gpu_type configure_sunshine_host
export -f install_catalog install_pacman_package
export -f install_basics install_tools install_terminal install_gui install_runtime
export -f install_zsh install_oh_my_zsh install_starship
export -f install_nvim install_tmux install_kitty install_lazygit install_rust local_rust_tools build_local_rust_tools
export -f install_fleet_packages fleet_steps build_tmux_patched_source install_agent_harnesses install_fleet_build_tools install_kubectl_release install_gitleaks_release build_fleet_tools
export -f install_kubernetes setup_kubernetes setup_printing setup_sunshine
export -f install_fonts setup_ssh_key apply_dotfiles setup_dotfiles_private deploy_skills install_npm_packages setup_ai_memory
export -f setup_keyd setup_theme install_music post_install_notes
export -f _csv_has module_selected step _collect_modules validate_module_names print_modules run_install
export -f install_all
export -f _resolve_pkg_name install_package_list
# Rust or bash: Bash: not agent system (desktop, installer, product or personal tool) | carried by: stays | system: none

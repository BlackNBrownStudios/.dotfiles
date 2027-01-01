#!/usr/bin/env bash
# Runs before the stow, so it cannot source lib/dotfiles-repos.sh (allowlisted in tests/unit/dotfiles_repos_owner.bats).

# Arch Linux Installation Functions
# Overrides base functions with Arch-specific implementations

# Get script directory
SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"

# Source base functions
source "$SCRIPT_DIR/../base_functions.sh"

# Load configuration
load_config
use_pacman

# Helper: Install from AUR
install_aur_package() {
    local package="$1"
    
    if ! command -v paru &>/dev/null; then
        install_paru
    fi
    
    if paru -Q "$package" &>/dev/null; then
        log_info "$package already installed"
        return 0
    fi
    
    log_info "Installing $package from AUR..."
    if paru -S --noconfirm "$package" &>/dev/null; then
        log_info "✓ $package installed"
    else
        log_warn "✗ Failed to install $package"
    fi
}

# Install paru AUR helper
install_paru() {
    if command -v paru &>/dev/null; then
        return 0
    fi
    
    log_info "Installing paru AUR helper..."
    cd /tmp
    git clone https://aur.archlinux.org/paru.git
    cd paru
    makepkg -si --noconfirm
    cd ~
    rm -rf /tmp/paru
}

# Override: Update system
update_system() {
    log_section "Updating system packages"
    
    if sudo pacman -Syu --noconfirm &>/dev/null; then
        log_info "System updated"
    fi
}

# Override: Install GUI applications (Hyprland / Wayland stack)
install_gui() {
    log_section "Installing GUI applications"
    install_catalog GUI
    sudo systemctl enable --now bluetooth || log_warn "bluetooth.service not enabled (no bluez or no systemd?)"
}

# Override: Install language runtimes
install_runtime() {
    log_section "Installing language runtimes"
    install_package_list install_pacman_package arch \
        $PACKAGES_RUNTIME $PACKAGES_RUNTIME_ARCH
}

# Override: Install Zsh
install_zsh() {
    log_section "Installing Zsh"

    install_pacman_package "zsh"
    install_pacman_package "zsh-completions"

    # Set as default shell if not already
    local zsh_path
    zsh_path="$(command -v zsh)"

    if [[ -z "$zsh_path" ]]; then
        log_error "zsh not found in PATH"
        return 1
    fi

    # Check if current shell is already zsh
    if [[ "$SHELL" == *zsh ]]; then
        log_info "Zsh is already the default shell"
        return 0
    fi

    log_info "Setting Zsh as default shell..."
    if chsh -s "$zsh_path"; then
        log_info "✓ Default shell changed to zsh (restart terminal to apply)"
    else
        log_error "✗ Failed to change default shell - try running: sudo chsh -s $zsh_path $USER"
    fi
}

# One ssh-agent for shells and systemd user services. .zshrc and
# .config/environment.d/ssh-agent.conf point SSH_AUTH_SOCK at this socket.
setup_ssh_agent() {
    log_section "Enabling the systemd ssh-agent socket"
    systemctl --user enable --now ssh-agent.socket
}

# Override: Install Neovim
install_nvim() {
    log_section "Installing Neovim"
    
    install_pacman_package "neovim"
    
    # Install dependencies
    install_pacman_package "tree-sitter"
    install_pacman_package "ripgrep"
    install_pacman_package "fd"
}

# tmux 3.8 from .local/src/tmux/patched: its README says why and when this goes away.
install_tmux_patched() {
    local dir="$HOME/.dotfiles/.local/src/tmux/patched" out="$HOME/.cache/tmux-pkg"
    # Both the dev and fleet modules install tmux; the second asks and skips.
    if [[ "$(pacman -Q tmux 2>/dev/null)" == "tmux 3.8-1.2" ]]; then
        log_info "tmux 3.8-1.2 (patched) already installed"
        return 0
    fi
    mkdir -p "$out"
    (cd "$dir" && BUILDDIR="$out" PKGDEST="$out" SRCDEST="$out" makepkg -fs --noconfirm) &&
        sudo pacman -U --noconfirm "$out"/tmux-3.8-1.2-*.pkg.tar.zst
}

# Override: Install tmux
install_tmux() {
    log_section "Installing tmux"
    install_tmux_patched
}

# Override: Install Kitty
install_kitty() {
    log_section "Installing Kitty Terminal"
    install_pacman_package "kitty"
}

# Override: Install Lazygit
install_lazygit() {
    log_section "Installing Lazygit"

    # Try official repo first
    if ! install_pacman_package "lazygit"; then
        # Fall back to AUR
        install_aur_package "lazygit"
    fi
}

# Override: Install Kubernetes tools
install_kubernetes() {
    log_section "Installing Kubernetes & Container tools"

    # Container runtime
    install_pacman_package "docker"
    install_pacman_package "docker-compose"

    # Enable docker service
    if command -v docker &>/dev/null; then
        sudo systemctl enable --now docker
        sudo usermod -aG docker "$USER"
        log_info "Docker enabled (re-login required for group membership)"
    fi

    # Core Kubernetes tools
    install_pacman_package "kubectl"
    install_pacman_package "kubectx"      # Context/namespace switcher
    install_pacman_package "k9s"          # Terminal UI
    install_pacman_package "helm"         # Package manager

    # k3d (k3s in Docker) - from AUR
    install_aur_package "k3d"

    # stern (multi-pod log tailing) - from AUR
    install_aur_package "stern"

    # lazydocker for container management
    install_pacman_package "lazydocker"
}

# Override: Setup printing (CUPS with network printer discovery)
# Enables printing to network printers (e.g., Brother MFC-J1360DW) via mDNS/Avahi
setup_printing() {
    log_section "Setting up printing (CUPS + network discovery)"

    # Install CUPS and network discovery packages
    local packages=(
        "cups"
        "cups-pdf"
        "avahi"
        "gvfs-smb"
        "nss-mdns"
    )

    for pkg in "${packages[@]}"; do
        install_pacman_package "$pkg"
    done

    # Enable and start services
    log_info "Enabling CUPS and Avahi services..."
    sudo systemctl enable --now cups
    sudo systemctl enable --now avahi-daemon

    # Configure nsswitch.conf for mDNS hostname resolution
    local nsswitch="/etc/nsswitch.conf"
    if grep -q "mdns_minimal" "$nsswitch"; then
        log_info "mDNS already configured in nsswitch.conf"
    else
        log_info "Configuring mDNS in nsswitch.conf..."
        # Add mdns_minimal [NOTFOUND=return] after mymachines in the hosts line
        # Using perl to avoid sed escaping issues with brackets
        sudo perl -i -pe 's/^(hosts:\s+mymachines)(?!\s+mdns_minimal)/$1 mdns_minimal [NOTFOUND=return]/' "$nsswitch"
        log_info "✓ mDNS configured"
    fi

    # Restart services to apply changes
    sudo systemctl restart avahi-daemon cups

    # Check for discovered printers
    log_info "Checking for network printers..."
    sleep 2
    if command -v avahi-browse &>/dev/null; then
        local printers
        printers=$(avahi-browse -a -t 2>/dev/null | grep -i "_printer\|_ipp" | head -5)
        if [[ -n "$printers" ]]; then
            log_info "Discovered printers:"
            echo "$printers"
        else
            log_warn "No network printers discovered (they may appear later)"
        fi
    fi

    log_info "Printing setup complete"
    log_info "Access CUPS web interface at: http://localhost:631"
}

# Local models: llama-server.service serves Qwen3.5-9B on the headless NVIDIA
# card to the LiteLLM gateway route "local (qwen3.5-9b)", and
# llama-decide.service serves Liquid's d1-2B decision model on CPU to the route
# "decide (d1-2b)". An opt-in module (--with llm) on a machine with an NVIDIA
# GPU; each unit skips where its model is absent.
LOCAL_LLM_MODEL="$HOME/.local/share/llm-models/Qwen3.5-9B-IQ4_XS.gguf"
LOCAL_LLM_URL="https://huggingface.co/unsloth/Qwen3.5-9B-GGUF/resolve/3885219b6810b007914f3a7950a8d1b469d598a5/Qwen3.5-9B-IQ4_XS.gguf"
LOCAL_LLM_SHA256="7e918aeca06c52bcb528ea6b04b4ec957e75ee8c0a73138854c0dfcf371ea429"
LOCAL_DECIDE_MODEL="$HOME/.local/share/llm-models/d1-2B-Q8_0.gguf"
LOCAL_DECIDE_URL="https://huggingface.co/LiquidAI/d1-2B-GGUF/resolve/4a181094d1b6addfaa3a0956f78e7ab2aa406a0c/d1-2B-Q8_0.gguf"
LOCAL_DECIDE_SHA256="073313d92b53b0ac8193db6e906cb3c78a98183d244b15b7b8f5426115c6738c"

# Download one model file to <path> from a pinned <url>, kept only when it
# matches <sha256>. A file already in place is left alone.
fetch_local_model() {
    local path="$1" url="$2" sha="$3" size="$4"
    [[ -f "$path" ]] && return 0
    log_info "Downloading $(basename "$path") (about $size)..."
    mkdir -p "$(dirname "$path")"
    curl -fL --retry 3 -C - -o "$path.part" "$url" || return 1
    if ! echo "$sha  $path.part" | sha256sum -c --quiet; then
        log_error "Model checksum mismatch; removed the download, re-run to fetch it again"
        rm -f "$path.part"
        return 1
    fi
    mv "$path.part" "$path"
}

setup_local_llm() {
    log_section "Setting up the local model (llama-server on NVIDIA)"

    if ! command -v nvidia-smi &>/dev/null; then
        log_info "No NVIDIA GPU: skipping the local model"
        return 0
    fi

    # The CachyOS llama-cpp loads its GPU backend from ggml-cuda (pulls cuda).
    install_pacman_package "llama-cpp"
    install_pacman_package "ggml-cuda"

    fetch_local_model "$LOCAL_LLM_MODEL" "$LOCAL_LLM_URL" "$LOCAL_LLM_SHA256" "5.2 GB" || return 1
    fetch_local_model "$LOCAL_DECIDE_MODEL" "$LOCAL_DECIDE_URL" "$LOCAL_DECIDE_SHA256" "1.8 GB" || return 1

    # The gateway pod reaches it from whichever k3s node it runs on, so the
    # rule is the home LAN (the 192.168 default route; a USB tether may also
    # carry one), not a node list that drifts.
    local lan_dev lan
    lan_dev="$(ip -4 route show default | awk '/ src 192\.168\./ {print $5; exit}')"
    lan="$(ip -4 route show dev "${lan_dev:-none}" scope link proto kernel 2>/dev/null | awk '{print $1; exit}')"
    if [ -z "$lan" ]; then
        log_error "No 192.168 LAN route: the gateway could not reach :8780 or :8781"
        return 1
    fi
    # The servers have no key of their own, so without an active firewall :8780
    # and :8781 are open on every interface. Turning UFW on here could cut off
    # SSH, so stop.
    install_pacman_package "ufw"
    if ! sudo ufw status | grep -q "Status: active"; then
        log_error "UFW is inactive: enable it (allowing SSH first), then re-run --with llm"
        return 1
    fi
    sudo ufw allow from "$lan" to any port 8780 proto tcp comment 'llama-server (LiteLLM local route)'
    sudo ufw allow from "$lan" to any port 8781 proto tcp comment 'llama-decide (LiteLLM decide route)'

    systemctl --user daemon-reload
    systemctl --user enable --now llama-server llama-decide
    log_info "llama-server on :8780, llama-decide on :8781; check: curl -s localhost:8780/health localhost:8781/health"
}

# Override: Setup Sunshine game streaming with GPU auto-detection
setup_sunshine() {
    log_section "Setting up Sunshine (game streaming)"

    # Install sunshine from AUR
    install_aur_package "sunshine"

    configure_sunshine_host install_sunshine_gpu_drivers_arch
}

# Helper: Install GPU-specific drivers for Sunshine on Arch
install_sunshine_gpu_drivers_arch() {
    local gpu_type
    gpu_type=$(detect_gpu_type)

    case "$gpu_type" in
        amd)
            log_info "Installing AMD VAAPI drivers..."
            install_pacman_package "libva-mesa-driver"
            install_pacman_package "mesa"
            install_pacman_package "vulkan-radeon"
            ;;
        nvidia)
            log_info "Installing NVIDIA drivers..."
            # Check if nvidia is already installed (either proprietary or open)
            if ! pacman -Q nvidia &>/dev/null && ! pacman -Q nvidia-open &>/dev/null; then
                log_info "NVIDIA driver not found - installing nvidia package"
                install_pacman_package "nvidia"
                install_pacman_package "nvidia-utils"
            else
                log_info "NVIDIA driver already installed"
            fi
            # Optional: VAAPI support via NVIDIA
            install_aur_package "libva-nvidia-driver" || log_warn "libva-nvidia-driver not installed (optional)"
            ;;
        intel)
            log_info "Installing Intel VAAPI drivers..."
            install_pacman_package "intel-media-driver"
            install_pacman_package "libva-intel-driver"
            install_pacman_package "mesa"
            ;;
        *)
            log_warn "Unknown GPU type ($gpu_type), installing common VA-API packages..."
            install_pacman_package "libva"
            install_pacman_package "mesa"
            ;;
    esac
}

# Override: Install Moonlight game streaming client
install_moonlight() {
    log_section "Installing Moonlight (game streaming client)"

    if command -v moonlight &>/dev/null; then
        log_info "Moonlight already installed"
        return 0
    fi

    # moonlight-qt is in the community repository
    install_pacman_package "moonlight-qt"

    if command -v moonlight &>/dev/null; then
        log_info "✓ Moonlight installed"
        log_info "Pair with Sunshine host using: moonlight pair <host-ip>"
        log_info "Stream games with: moonlight stream <host-ip>"
    else
        log_warn "Moonlight installation failed"
    fi
}

# Ignore a short press of the case power button (a pet steps on it). Reload, never
# restart, logind: a restart ends the graphical session.
setup_power_key() {
    log_section "Setting the power button to ignore a short press"

    local src="$HOME/.dotfiles/etc/systemd/logind.conf.d/50-power-key.conf"
    local dst="/etc/systemd/logind.conf.d/50-power-key.conf"

    if [[ ! -f "$src" ]]; then
        log_warn "logind drop-in not found at $src - skipping"
        return 0
    fi

    sudo install -Dm644 "$src" "$dst"
    sudo systemctl reload systemd-logind
    log_info "Installed $dst and reloaded logind"
}

# Keep the kernel log of a crashed boot: a 2G journal (cachyos-settings caps it at 50M),
# systemd-pstore so a panic's EFI record is saved at the next boot, and the systemd-journal
# group so the fleet reads past boots without root (applies at the next login).
setup_journal() {
    log_section "Keeping crash logs: journal size, pstore, journal group"

    local src="$HOME/.dotfiles/etc/systemd/journald.conf.d/50-journal-size.conf"
    local dst="/etc/systemd/journald.conf.d/50-journal-size.conf"

    if [[ ! -f "$src" ]]; then
        log_warn "journald drop-in not found at $src - skipping"
        return 0
    fi

    sudo install -Dm644 "$src" "$dst"
    sudo systemctl restart systemd-journald
    sudo systemctl enable systemd-pstore
    sudo usermod -aG systemd-journal "$USER"
    log_info "Installed $dst, enabled systemd-pstore, added $USER to systemd-journal (log out and back in for the group)"
}

# A kernel upgraded without a reboot deletes the running kernel's modules, so one not yet
# loaded (xpad, 2026-11-18) fails until the reboot. kernel-modules-hook's pacman hooks keep
# that tree; linux-modules-cleanup.service moves it out at the next boot. install_all runs
# this before update_system, so the first -Syu that upgrades the kernel is covered too.
setup_kernel_modules_hook() {
    log_section "Keeping the running kernel's modules across a kernel upgrade"

    install_pacman_package "kernel-modules-hook"
    # install_pacman_package returns 0 on failure too (it warned already): check the package.
    pacman -Q kernel-modules-hook &>/dev/null || return 0

    if ! sudo systemctl enable linux-modules-cleanup.service; then
        log_warn "Could not enable linux-modules-cleanup.service - old module trees will pile up in /usr/lib/modules"
        return 0
    fi
    log_info "kernel-modules-hook installed, linux-modules-cleanup.service enabled - see .config/kernel-modules-hook/README.md"
}

# Setup fingerprint auth (fprintd + libfprint + PAM)
setup_fingerprint() {
    log_section "Setting up fingerprint auth (fprintd + PAM)"

    # Install the fingerprint service and driver library. libfprint carries the
    # uru4000 driver that backs the DigitalPersona U.are.U reader (05ba:000a).
    install_pacman_package "fprintd"
    install_pacman_package "libfprint"

    # Wire pam_fprintd.so as the FIRST auth line of each target stack, using
    # `sufficient` (not `required`) so a fingerprint succeeds on its own but the
    # password still works as a fallback. Guarded by grep so re-runs never
    # duplicate the line. polkit-1 is only wired if its PAM file exists.
    local pam_targets=("sudo" "sddm" "polkit-1")
    for name in "${pam_targets[@]}"; do
        local file="/etc/pam.d/$name"
        if [[ ! -f "$file" ]]; then
            log_info "PAM stack $name not present — skipping"
            continue
        fi
        if grep -q "pam_fprintd.so" "$file"; then
            log_info "fingerprint already configured in $name"
            continue
        fi
        log_info "Enabling fingerprint auth for $name..."
        # Insert before the first `auth` line in the file.
        sudo sed -i '0,/^auth/s//auth      sufficient  pam_fprintd.so\n&/' "$file"
        log_info "✓ $name wired for fingerprint"
    done

    # Enrollment requires a physical finger, so it can't be automated. Surface
    # the exact command instead of silently skipping it.
    if fprintd-list "$USER" 2>/dev/null | grep -q "Fingerprints for user"; then
        log_info "Fingerprint(s) already enrolled for $USER"
    else
        log_warn "No fingerprint enrolled. Run: fprintd-enroll"
        log_warn "(press and lift your finger repeatedly until enroll-completed)"
    fi

    log_info "Fingerprint setup complete — see .config/fprintd/README.md"
}

# Host side of a Windows 11 VM (libvirt + virt-manager, swtpm for the TPM 2.0
# Windows 11 requires, virtio-win drivers). Opt-in: --with vm. The Windows ISO,
# the install and the license need a human, so they are a log_warn.
VM_IMAGE_DIR=/var/lib/libvirt/images
# On btrfs, copy-on-write fragments a qcow2 image under VM writes. +C only
# applies to files created after it is set, so it goes on the empty dir.
vm_image_dir_nodatacow() {
    $SUDO mkdir -p "$VM_IMAGE_DIR"
    if [[ "$(stat -f -c %T "$VM_IMAGE_DIR")" != btrfs ]]; then
        log_info "$VM_IMAGE_DIR is not on btrfs; nodatacow not needed"
    elif lsattr -d "$VM_IMAGE_DIR" 2>/dev/null | awk '{print $1}' | grep -q C; then
        log_info "$VM_IMAGE_DIR already nodatacow"
    elif [[ -n "$($SUDO ls -A "$VM_IMAGE_DIR")" ]]; then
        log_warn "$VM_IMAGE_DIR has images already; +C would not cover them, leaving it"
    else
        $SUDO chattr +C "$VM_IMAGE_DIR"
    fi
}

setup_windows_vm() {
    log_section "Setting up a Windows VM host (libvirt + virt-manager)"

    local pkg
    for pkg in qemu-full edk2-ovmf libvirt virt-manager virt-install swtpm dnsmasq; do
        install_pacman_package "$pkg"
    done
    install_aur_package "virtio-win"
    # The install helpers only warn on failure (a qemu-full conflict with
    # qemu-desktop, say), so stop here rather than report a host with no hypervisor.
    local missing=()
    for pkg in qemu-full edk2-ovmf libvirt swtpm virtio-win; do
        pacman -Q "$pkg" &>/dev/null || missing+=("$pkg")
    done
    if (( ${#missing[@]} )); then
        log_warn "Windows VM host not set up, missing: ${missing[*]}"
        return 1
    fi

    $SUDO systemctl enable --now libvirtd.socket

    # /etc/group, not this session's groups, so a re-run before re-login is a no-op.
    if getent group libvirt | cut -d: -f4 | tr , '\n' | grep -qx "$USER"; then
        log_info "$USER already in the libvirt group"
    else
        $SUDO usermod -aG libvirt "$USER"
        log_warn "Added $USER to libvirt; log out and back in for virt-manager to use it without sudo"
    fi

    # The default NAT network ships defined but not autostarted.
    if $SUDO virsh -c qemu:///system net-info default 2>/dev/null | grep -q '^Autostart: *yes'; then
        log_info "libvirt default network already autostarts"
    else
        if $SUDO virsh -c qemu:///system net-autostart default; then
            $SUDO virsh -c qemu:///system net-start default 2>/dev/null || true
        else
            log_warn "libvirt default network missing; see Troubleshooting in docs/operations/windows-vm.md"
        fi
    fi

    vm_image_dir_nodatacow

    if $SUDO virsh -c qemu:///system dominfo win11 &>/dev/null; then
        log_info "win11 VM already defined"
    else
        log_warn "No win11 VM yet: download the Windows 11 ISO and run the virt-install command in docs/operations/windows-vm.md"
    fi

    log_info "Windows VM host ready - see docs/operations/windows-vm.md"
}

# Battle.net and World of Warcraft through umu and the CachyOS Proton build. The prefix and
# the launcher install are `battlenet install`, run by hand: it opens a window and sign-in
# is the human's. Runbook: docs/operations/battlenet.md
setup_battlenet() {
    log_section "Setting up Battle.net (umu-launcher + proton-cachyos-slr)"

    local pkgs=(umu-launcher proton-cachyos-slr gamemode lib32-gamemode vulkan-tools lib32-vulkan-radeon)
    local pkg
    for pkg in "${pkgs[@]}"; do
        install_pacman_package "$pkg"
    done
    # The install helpers only warn on failure, so stop here rather than report a ready box.
    local missing=()
    for pkg in "${pkgs[@]}"; do
        pacman -Q "$pkg" &>/dev/null || missing+=("$pkg")
    done
    if (( ${#missing[@]} )); then
        log_warn "Battle.net not set up, missing: ${missing[*]}"
        return 1
    fi

    # gamemoded renices and sets the CPU governor only for members of its group.
    local user=${USER:-$(id -un)}
    if ! getent group gamemode >/dev/null; then
        log_warn "No gamemode group yet (the package makes it); re-run this step after: sudo systemd-sysusers"
    elif getent group gamemode | cut -d: -f4 | tr , '\n' | grep -qx "$user"; then
        log_info "$user already in the gamemode group"
    elif $SUDO usermod -aG gamemode "$user"; then
        log_warn "Added $user to gamemode; log out and back in for it to apply"
    else
        log_warn "Could not add $user to gamemode: sudo usermod -aG gamemode $user"
    fi

    # The repo copy, so a run before stow (a fresh clone) still checks the host.
    local battlenet="$SCRIPT_DIR/../../../bin/battlenet"
    if "$battlenet" doctor; then
        log_info "Battle.net host ready: run 'battlenet install', then 'battlenet run --wow'"
    else
        log_warn "battlenet doctor has failures; fix them, then run 'battlenet install'"
    fi
}

# Slippi (Melee online): the official AppImage, its app menu entry and the GameCube adapter
# rule. The launcher updates itself and downloads its own Dolphin, so an installed one is
# left alone. Runbook: docs/operations/slippi.md
setup_slippi() {
    log_section "Setting up Slippi (Super Smash Bros. Melee online)"

    local pkg
    for pkg in fuse2 jq; do
        install_pacman_package "$pkg"
        # The helper only warns, and without fuse2 the launcher installs but cannot start.
        pacman -Q "$pkg" &>/dev/null || { log_warn "Slippi not set up, missing: $pkg"; return 1; }
    done

    # The repo copy, so a run before stow (a fresh clone) still finds it.
    local rule="$SCRIPT_DIR/../../../../etc/udev/rules.d/51-gcadapter.rules"
    if $SUDO install -Dm644 "$rule" /etc/udev/rules.d/51-gcadapter.rules &&
        $SUDO udevadm control --reload-rules &&
        $SUDO udevadm trigger --subsystem-match=usb --attr-match=idVendor=057e --attr-match=idProduct=0337; then
        log_info "GameCube adapter rule installed"
    else
        log_warn "Could not install the GameCube adapter rule"
        return 1
    fi

    local app="$HOME/Applications/Slippi-Launcher.AppImage"
    if [[ -x "$app" ]]; then
        log_info "Slippi Launcher already installed (it updates itself)"
    else
        install_slippi_appimage "$app" || { log_warn "Slippi Launcher not installed"; return 1; }
        log_info "Slippi Launcher installed: open it from the app menu"
    fi
}

# Download the newest release to $1, checked against the digest GitHub publishes, then make
# the menu entry and icon from the ones inside it. The entry drops --no-sandbox: AppRun adds
# that flag itself on a host that needs it.
install_slippi_appimage() (
    app=$1
    tmp=$(mktemp -d) || exit 1
    trap 'rm -rf "$tmp"' EXIT

    asset=$(curl -fsSL https://api.github.com/repos/project-slippi/slippi-launcher/releases/latest |
        jq -r 'first(.assets[] | select(.name | endswith("x86_64.AppImage"))) | "\(.browser_download_url) \(.digest)"')
    read -r url digest <<<"$asset"
    [[ "$digest" == sha256:* ]] || { echo "no Slippi AppImage with a sha256 digest in the latest release"; exit 1; }

    curl -fsSL -o "$tmp/slippi.AppImage" "$url" &&
        echo "${digest#sha256:}  $tmp/slippi.AppImage" | sha256sum --check --quiet || exit 1
    chmod +x "$tmp/slippi.AppImage"

    cd "$tmp" || exit 1
    ./slippi.AppImage --appimage-extract >/dev/null || exit 1
    icon=usr/share/icons/hicolor/256x256/apps/slippi-launcher.png
    install -Dm644 "squashfs-root/$icon" "$HOME/.local/share/icons/hicolor/256x256/apps/slippi-launcher.png" &&
        sed -i "s|^Exec=AppRun --no-sandbox|Exec=$app|" squashfs-root/slippi-launcher.desktop &&
        install -Dm644 squashfs-root/slippi-launcher.desktop "$HOME/.local/share/applications/slippi-launcher.desktop" &&
        install -Dm755 slippi.AppImage "$app"
)

# Install Tailscale VPN
install_tailscale() {
    log_section "Installing Tailscale VPN"

    install_pacman_package "tailscale"

    # Enable and start the tailscale daemon
    if command -v tailscale &>/dev/null; then
        log_info "Enabling tailscaled service..."
        sudo systemctl enable --now tailscaled

        log_info "✓ Tailscale installed and service enabled"
        log_info "Run 'sudo tailscale up' to authenticate and connect"
    fi
}

# Arch-specific: Install from AUR
install_aur_packages() {
    log_section "Installing AUR packages"

    install_paru

    install_package_list install_aur_package arch $PACKAGES_AUR_ARCH
}

# Override: music production rig. Rig config + guide: the audio repo (~/dev/home/audio).
install_music() {
    log_section "Installing music production rig"

    # paru takes repo and AUR packages alike; neural-amp-modeler-lv2 is AUR-only.
    install_paru
    install_package_list install_aur_package arch \
        $PACKAGES_MUSIC $PACKAGES_MUSIC_ARCH

    # Realtime priority comes from the audio group (limits.d rtprio 99).
    if id -nG "$USER" | grep -qw audio; then
        log_info "$USER already in audio group"
    elif [[ -n "${NO_SUDO:-}" ]]; then
        log_warn "--no-sudo: run 'sudo usermod -aG audio $USER' for realtime audio"
    else
        sudo usermod -aG audio "$USER"
        log_info "Added $USER to audio group (log out and back in)"
    fi
}

# Setup startup profile
setup_profile() {
    log_section "Setting up startup profile"

    local profile_switch="$HOME/.local/bin/profile-switch"
    local profiles_dir="$HOME/.config/profile/profiles"

    # Check if profile-switch exists
    if [[ ! -x "$profile_switch" ]]; then
        log_warn "profile-switch not found - skipping profile setup"
        log_info "Run 'profile-switch <profile>' manually after installation"
        return 0
    fi

    # Check if profiles exist
    if [[ ! -d "$profiles_dir" ]]; then
        log_warn "Profiles directory not found - skipping profile setup"
        return 0
    fi

    # --yes asks nothing, and skip is the default.
    if [[ "${INSTALL_YES:-}" == 1 ]]; then
        log_info "--yes: profile left as it is (run profile-switch <profile> to set one)"
        return 0
    fi
    echo ""
    echo -e "${GREEN}Available profiles:${NC}"
    echo "  1) desktop  - Full desktop with Hyprland + Sunshine (auto-login)"
    echo "  2) laptop   - Laptop mode with Hyprland (auto-login, no Sunshine)"
    echo "  3) terminal - TTY-only, no GUI (auto-login)"
    echo "  4) secure   - Manual login, prompts for Hyprland"
    echo "  5) headless - Server mode, SSH-only (auto-login)"

    echo "  6) Skip     - Don't set a profile now"
    echo ""

    read -p "Select profile [1-6]: " -n 1 -r choice
    echo ""

    local profile=""
    case $choice in
        1) profile="desktop" ;;
        2) profile="laptop" ;;
        3) profile="terminal" ;;
        4) profile="secure" ;;
        5) profile="headless" ;;
        6|*)
            log_info "Skipping profile setup"
            log_info "Run 'profile-switch <profile>' to set one later"
            return 0
            ;;
    esac

    if [[ -n "$profile" ]]; then
        log_info "Setting profile to: $profile"
        "$profile_switch" "$profile"
    fi
}

# rbw 1.15.0 from .local/src/rbw/patched: its README says why and when this goes away.
# vercmp skips it once the installed rbw is this build or newer, so a real 1.15.1 is never
# downgraded. The old agent keeps the old binary and drops the user id, so it is stopped.
install_rbw_patched() {
    local dir="$HOME/.dotfiles/.local/src/rbw/patched" out="$HOME/.cache/rbw-pkg" have want pkg
    want="$(cd "$dir" && source ./PKGBUILD && echo "$pkgver-$pkgrel")"
    have="$(pacman -Q rbw 2>/dev/null | cut -d' ' -f2)"
    if [[ -n "$have" ]] && (( $(vercmp "$have" "$want") >= 0 )); then
        log_info "rbw $have already installed (patched build is $want)"
        return 0
    fi
    mkdir -p "$out"/{build,src,pkg}
    pkg="$(cd "$dir" && PKGDEST="$out/pkg" makepkg --packagelist)"
    (cd "$dir" && BUILDDIR="$out/build" PKGDEST="$out/pkg" SRCDEST="$out/src" makepkg -fs --noconfirm) &&
        sudo pacman -U --noconfirm "$pkg" || return 1
    rm -rf "$out/build"
    rbw stop-agent 2>/dev/null || true
}

# Configure rbw (Rust Bitwarden CLI) against the self-hosted Vaultwarden. The
# `rbw` package comes from PACKAGES_DEV_ARCH, replaced by install_rbw_patched; this points it at
# the right server + account so secrets (e.g. Cloudflare API tokens) can be
# sourced with `rbw get` instead of stale literals in ~/.bash_profile.
# Idempotent: `rbw config set` is safe to re-run.
#
# The server URL is VAULTWARDEN_URL, exported by the private overlay's
# ~/.config/shell/private.sh (the host is a sensitive token, so it cannot live in
# this repo). It is read from the environment first, else from that file's
# `export VAULTWARDEN_URL=` line, without running the file: it is shell init, and
# anything else in it has no business running inside the installer. With neither,
# rbw is left unpointed rather than aimed at a guess.
#
# Login is NOT automated: `rbw login` needs the Vaultwarden master password
# interactively, and the resulting session/device state is exactly the kind of
# ephemeral auth-state we never script. We surface the command instead.
setup_rbw() {
    log_section "Setting up rbw (Bitwarden CLI -> self-hosted Vaultwarden)"
    install_rbw_patched || log_warn "patched rbw build or install failed: rbw add and edit will 422 on Vaultwarden 1.37.4+"

    if ! command -v rbw &>/dev/null; then
        log_warn "rbw not installed, skipping (expected in PACKAGES_DEV_ARCH)"
        return 0
    fi

    local private_env="$HOME/.config/shell/private.sh"
    local vault_url="${VAULTWARDEN_URL:-}"
    if [[ -z "$vault_url" && -r "$private_env" ]]; then
        vault_url="$(sed -n "s/^export VAULTWARDEN_URL=['\"]\{0,1\}\([^'\"]*\)['\"]\{0,1\}\$/\1/p" "$private_env" | tail -n 1)"
    fi
    if [[ -z "$vault_url" ]]; then
        log_warn "VAULTWARDEN_URL is unset and $private_env does not export it; rbw left unconfigured"
        log_warn "Attach the private overlay (setup_dotfiles_private) and re-run: ./install.sh --only secrets"
        return 0
    fi
    local vault_email="${RBW_EMAIL:-kblack0610@gmail.com}"

    rbw config set base_url "$vault_url"
    rbw config set email "$vault_email"
    # 1h unlock; matches the lock_timeout we want for a workstation.
    rbw config set lock_timeout 3600

    log_info "✓ rbw configured for $vault_email @ $vault_url"

    if rbw unlocked &>/dev/null; then
        log_info "rbw already logged in + unlocked"
    else
        log_warn "rbw not logged in. Run:  rbw login   (Vaultwarden master password)"
        log_warn "Then source secrets in shells, e.g.:"
        log_warn "  export CLOUDFLARE_API_TOKEN=\$(rbw get 'Cloudflare API Token')"
    fi

    log_info "rbw setup complete — see .config/rbw/README.md"
}

# Lock down aerc's accounts.conf (it holds mail passwords).
#
# aerc REFUSES to start if accounts.conf is group/world-readable, and it fails in
# the worst possible way: it prints the reason and exits before any TUI is drawn,
# so a tmux session started as `aerc` dies in the same instant and anything that
# switches to it finds nothing. It looks dead. Nothing is logged. That is exactly how
# it presented when Prefix+e still opened mail.
#
# This has to live in the installer rather than in the repo because git records
# only the exec bit — a 0600 file is stored as 100644 and every fresh clone of the
# private overlay recreates it at the umask default. So the mode cannot be
# committed; it can only be re-applied. Idempotent: chmod on an already-0600 file
# is a no-op.
#
# Must run AFTER apply_dotfiles — until stow has linked ~/.config/aerc there is
# nothing to resolve.
setup_aerc() {
    log_section "Securing aerc account credentials"

    if ! command -v aerc &>/dev/null; then
        log_warn "aerc not installed — skipping"
        return 0
    fi

    # Follow the symlink: ~/.config/aerc is stowed from the private overlay, and
    # chmod on the link would change the link's own (meaningless) mode instead.
    local accounts
    accounts="$(readlink -f "$HOME/.config/aerc/accounts.conf" 2>/dev/null)"

    if [[ ! -f "$accounts" ]]; then
        log_warn "No aerc accounts.conf found — skipping (needs the private overlay + apply_dotfiles)"
        return 0
    fi

    chmod 600 "$accounts"
    log_info "✓ aerc accounts.conf is 0600 ($accounts)"
}

# Setup FreeRDP (webview) for Azure Virtual Desktop
# Stock Arch `freerdp` ships WITH_WEBVIEW=OFF, which forces a manual copy-paste
# OAuth flow for Entra ID. This rebuilds the same version WITH_WEBVIEW=ON so the
# AVD login (`/sec:aad`) is a popup window. Reproduces via the reusable build
# script; connection file + interactive login are surfaced as manual steps.
setup_freerdp_avd() {
    log_section "Setting up FreeRDP (webview) for Azure Virtual Desktop"

    # Build dependencies (webkit2gtk-4.1 provides the embedded login browser;
    # libp11 is a freerdp makedep absent from a minimal base-devel).
    install_pacman_package "base-devel"
    install_pacman_package "git"
    install_pacman_package "cmake"
    install_pacman_package "ninja"
    install_pacman_package "webkit2gtk-4.1"
    install_pacman_package "libp11"

    # Build & install freerdp WITH_WEBVIEW=ON. The build script is idempotent -
    # it no-ops if the installed freerdp already carries the webview.
    if command -v sdl-freerdp3 &>/dev/null \
       && sdl-freerdp3 /buildconfig 2>/dev/null | grep -q "WITH_WEBVIEW=ON"; then
        log_info "FreeRDP already built WITH_WEBVIEW=ON"
    elif [[ -x "$HOME/.local/bin/freerdp-avd-build" ]]; then
        log_info "Building FreeRDP with WITH_WEBVIEW=ON (a few minutes)..."
        "$HOME/.local/bin/freerdp-avd-build"
    else
        log_warn "freerdp-avd-build not found - run 'stow .local' first, then 'freerdp-avd-build'"
    fi

    # Per-deployment connection file + first-time Entra ID login cannot be automated.
    log_warn "Manual step: generate your AVD .rdp from the web portal - see ~/.config/freerdp-avd/README.md"
    log_warn "Manual step: first 'vdi' launch does an interactive Entra ID + MFA login"
    log_info "FreeRDP AVD setup complete - launch with: vdi"
}

# Override main installation to include AUR
# Static-check tools for the trader repo (Kblack0610/freqtrade_trading_attempt).
#
# Its package.json runs `python -m mypy` and `python -m ruff`, and the
# local `pnpm typecheck` / `pnpm lint` (a session's validate step) runs those on the
# system python, which ships neither. The pins live in the repo's
# lab/requirements-dev.txt (CI installs the same file), so this reads that file
# instead of copying the versions. The system python is externally managed, so the
# pins go into the user site-packages with uv --target.
#
# Idempotent: skips when the checkout is absent, and installs only when a pin is
# missing or at another version.
setup_trader_checks() {
    log_section "Setting up trader static-check tools (mypy, ruff)"

    local reqs="${TRADER_DIR:-$HOME/dev/crypto/freqtrade_trading_attempt}/lab/requirements-dev.txt"
    if [[ ! -f "$reqs" ]]; then
        log_info "No trader checkout at $reqs - skipping"
        return 0
    fi

    command -v uv &>/dev/null || install_pacman_package uv

    local site
    site=$(python -c 'import site; print(site.getusersitepackages())')

    if python - "$reqs" <<'PY'
import sys
from importlib.metadata import PackageNotFoundError, version

for line in open(sys.argv[1]):
    line = line.split("#")[0].strip()
    if not line:
        continue
    name, _, pin = line.partition("==")
    try:
        if version(name) != pin:
            sys.exit(1)
    except PackageNotFoundError:
        sys.exit(1)
PY
    then
        log_info "trader check pins already installed in $site"
        return 0
    fi

    log_info "Installing $reqs into $site"
    uv pip install --python "$(command -v python)" --target "$site" --upgrade -r "$reqs"
    log_info "trader checks ready - see .config/trader-checks/README.md"
}

# Opt-in modules for one machine's hardware or work apps (packages.conf
# INSTALL_OPTIONAL_MODULES); none runs unless named with --with or --only.
workstation_steps() {
    # Local models: Qwen on the NVIDIA card, d1 on the CPU
    step llm         setup_local_llm
    # Remote desktop (Azure Virtual Desktop via FreeRDP webview)
    step avd         setup_freerdp_avd
    step fingerprint setup_fingerprint
    step vm          setup_windows_vm
    step battlenet   setup_battlenet
}

# Before update_system: its -Syu may upgrade the running kernel
pre_update_steps() {
    step kernelmods  setup_kernel_modules_hook
}
post_zsh_steps() {
    step shell       setup_ssh_agent
}

install_all() {
    install_core_steps
    step dev         install_kitty
    step dev         install_rust

    fleet_steps

    step containers  install_kubernetes
    step containers  setup_kubernetes

    step printing    setup_printing

    # Game streaming
    step streaming   setup_sunshine

    step streaming   install_moonlight

    workstation_steps

    step keyd        setup_keyd
    step powerkey    setup_power_key
    step journal     setup_journal
    step tailscale   install_tailscale

    step desktop     install_gui
    step desktop     install_aur_packages
    step music       install_music

    step shell       install_fonts
    step sshkey      setup_ssh_key
    step dev         install_npm_packages
    step dev         setup_trader_checks
    step dotfiles    apply_dotfiles
    # The private overlay on top; setup_rbw and setup_aerc below read files it links
    step dotfiles    setup_dotfiles_private
    step dotfiles    setup_ai_memory

    # Must come after apply_dotfiles
    step dotfiles    setup_profile

    # Generated theme files (must come after apply_dotfiles -- writes into the
    # stowed config tree, and these are gitignored so a clone lacks them)
    step dotfiles    setup_theme

    # Secrets CLI (rbw -> self-hosted Vaultwarden)
    step secrets     setup_rbw

    # Mail credentials (aerc refuses to start on a lax accounts.conf)
    step mail        setup_aerc

    # Last: it downloads from GitHub, and a failed step ends the run
    step slippi      setup_slippi
}

# Run if executed directly
if [[ "${BASH_SOURCE[0]}" == "${0}" ]]; then
    run_install
fi
# Rust or bash: Bash: not agent system (desktop, installer, product or personal tool) | carried by: stays | system: none

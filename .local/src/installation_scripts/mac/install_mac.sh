#!/usr/bin/env bash
# Runs before the stow, so it cannot source lib/dotfiles-repos.sh (allowlisted in tests/unit/dotfiles_repos_owner.bats).

# macOS Installation Functions
# Overrides base functions with macOS-specific implementations

# Get script directory
SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
BASE_DIR="$(dirname "$SCRIPT_DIR")"

# Source base functions
source "$BASE_DIR/base_functions.sh"

# Load configuration
load_config
PKG_INSTALL=install_brew_package PKG_OS=mac

# macOS-specific variables
BREWFILE_PATH="$HOME/.dotfiles/.config/brewfile/Brewfile"

# Override: Setup Git with macOS Keychain
setup_git() {
    log_section "Configuring Git"

    git config --global user.name "Kenneth"
    git config --global user.email "kblack0610@gmail.com"

    # Use macOS Keychain for credentials (not plaintext store)
    git config --global credential.helper osxkeychain

    # SSH key setup
    mkdir -p ~/.ssh
    chmod 700 ~/.ssh

    if [[ ! -f ~/.ssh/id_ed25519 ]]; then
        log_info "Generating SSH key..."
        ssh-keygen -t ed25519 -C "kblack0610@gmail.com" -N "" -f ~/.ssh/id_ed25519

        # Add to macOS Keychain
        eval "$(ssh-agent -s)" &>/dev/null
        ssh-add --apple-use-keychain ~/.ssh/id_ed25519 2>/dev/null || ssh-add ~/.ssh/id_ed25519

        log_info "SSH key generated: ~/.ssh/id_ed25519.pub"
        log_info "Add this key to GitHub: gh ssh-key add ~/.ssh/id_ed25519.pub"
    else
        log_info "SSH key already exists"
        # Ensure key is in agent
        ssh-add --apple-use-keychain ~/.ssh/id_ed25519 2>/dev/null || true
    fi

    # Authorize workstation's public key for inbound SSH access
    local authorized_keys="$HOME/.ssh/authorized_keys"
    local workstation_key="ssh-ed25519 AAAAC3NzaC1lZDI1NTE5AAAAIM6yTlK3GCzXC2+njcPtTucjwxb53Sb0+JT+TuTD78Jh kblack0610@gmail.com"
    if ! grep -qF "$workstation_key" "$authorized_keys" 2>/dev/null; then
        echo "$workstation_key" >> "$authorized_keys"
        chmod 600 "$authorized_keys"
        log_info "Workstation SSH key added to authorized_keys"
    else
        log_info "Workstation SSH key already authorized"
    fi

    # Authenticate with GitHub CLI if available
    if command -v gh &>/dev/null; then
        if ! gh auth status &>/dev/null; then
            log_info "GitHub CLI not authenticated. Run: gh auth login"
        else
            log_info "GitHub CLI already authenticated"
        fi
    fi
}

# Helper: Install package with brew (idempotent)
install_brew_package() {
    local package="$1"
    if brew list --formula 2>/dev/null | grep -q "^${package}$"; then
        log_info "$package already installed"
        return 0
    fi
    log_info "Installing $package..."
    if brew install "$package" &>/dev/null; then
        log_info "✓ $package installed"
    else
        log_warn "✗ Failed to install $package"
    fi
}

# Install Homebrew if needed
install_homebrew() {
    if ! command -v brew &>/dev/null; then
        log_info "Installing Homebrew..."
        /bin/bash -c "$(curl -fsSL https://raw.githubusercontent.com/Homebrew/install/HEAD/install.sh)"
        
        # Add to PATH for Apple Silicon
        if [[ -f /opt/homebrew/bin/brew ]]; then
            eval "$(/opt/homebrew/bin/brew shellenv)"
        fi
        log_info "Homebrew installed"
    fi
}

# Override: Update system
update_system() {
    log_section "Updating system packages"
    install_homebrew
    
    if brew update &>/dev/null; then
        log_info "Homebrew updated"
    fi
    
    if brew upgrade &>/dev/null; then
        log_info "Packages upgraded"
    fi
}

# Override: Install from Brewfile
install_from_brewfile() {
    if [[ ! -f "$BREWFILE_PATH" ]]; then
        log_warn "Brewfile not found at $BREWFILE_PATH"
        return 1
    fi
    
    log_info "Installing from Brewfile..."
    if brew bundle install --file="$BREWFILE_PATH"; then
        log_info "✓ Brewfile packages installed"
        return 0
    else
        log_warn "Some Brewfile packages failed"
        return 1
    fi
}

# Override: Install basics
# Brewfile is the primary path; if it's missing, fall back to PACKAGES_BASIC
# from the catalog so we still get a usable CLI floor.
install_basics() {
    log_section "Installing basic requirements"

    if [[ -f "$BREWFILE_PATH" ]]; then
        install_from_brewfile
    else
        log_warn "Brewfile not found — falling back to catalog PACKAGES_BASIC"
        # Mac-specific augmentation: a modern bash (the system one is 3.2, with no
        # associative arrays) plus the GNU userland, for shell-script portability.
        # Keep this list in sync with the "GNU userland" block in the Brewfile, which
        # is what the primary path above actually installs.
        install_catalog BASIC bash coreutils findutils gnu-sed
    fi
}

# Override: Install terminal enhancements
install_terminal() {
    log_section "Installing terminal enhancements"
    install_catalog TERMINAL starship zoxide
}

# Override: Install GUI applications
install_gui() {
    log_section "Installing GUI applications"
    
    # These should be in Brewfile, but provide fallback
    # Note: Kitty is installed separately via install_kitty() from source
    local casks=(
        "firefox"
    )
    
    for app in "${casks[@]}"; do
        if ! brew list --cask 2>/dev/null | grep -q "^${app}$"; then
            log_info "Installing $app..."
            brew install --cask "$app" &>/dev/null || log_warn "Failed to install $app"
        fi
    done
}

# Override: Install language runtimes
install_runtime() {
    log_section "Installing language runtimes"
    
    # Node
    if ! command -v node &>/dev/null; then
        log_info "Installing Node.js..."
        brew install node &>/dev/null
    fi
    
    # Python
    if ! command -v python3 &>/dev/null; then
        log_info "Installing Python..."
        brew install python@3.12 &>/dev/null
        brew install uv &>/dev/null
    fi
}

# Override: Install Zsh
install_zsh() {
    log_section "Installing Zsh"
    
    if ! brew list --formula 2>/dev/null | grep -q "^zsh$"; then
        brew install zsh &>/dev/null
        log_info "Zsh installed"
    else
        log_info "Zsh already installed"
    fi
}

# Override: Install Neovim
install_nvim() {
    log_section "Installing Neovim"
    
    if ! brew list --formula 2>/dev/null | grep -q "^neovim$"; then
        brew install neovim &>/dev/null
        log_info "Neovim installed"
    else
        log_info "Neovim already installed"
    fi
}

# Override: Install Kitty
install_kitty() {
    log_section "Installing Kitty Terminal"
    
    if command -v kitty &>/dev/null; then
        log_info "Kitty already installed"
        return 0
    fi
    
    # Install from official source
    log_info "Installing Kitty from official installer..."
    curl -L https://sw.kovidgoyal.net/kitty/installer.sh | sh /dev/stdin
    
    # Create symlinks for easy terminal access
    mkdir -p ~/.local/bin
    ln -sf ~/.local/kitty.app/bin/kitty ~/.local/bin/
    ln -sf ~/.local/kitty.app/bin/kitten ~/.local/bin/
    
    log_info "Kitty installed from source"
}

# Override: Install Lazygit
install_lazygit() {
    log_section "Installing Lazygit"

    if ! brew list --formula 2>/dev/null | grep -q "^lazygit$"; then
        brew install jesseduffield/lazygit/lazygit &>/dev/null
        log_info "Lazygit installed"
    else
        log_info "Lazygit already installed"
    fi
}

# Override: Install node_exporter for homelab monitoring
install_node_exporter() {
    log_section "Installing node_exporter monitoring"

    if ! brew list --formula 2>/dev/null | grep -q "^node_exporter$"; then
        log_info "Installing node_exporter..."
        brew install node_exporter &>/dev/null
        log_info "node_exporter installed"
    else
        log_info "node_exporter already installed"
    fi

    brew services start node_exporter 2>/dev/null
    log_info "node_exporter service started (port 9100)"
}

# Override: Install Kubernetes tools
install_kubernetes() {
    log_section "Installing Kubernetes & Container tools"

    # These should be in Brewfile, but ensure they're installed
    local k8s_tools=(
        "docker"
        "kubectl"
        "kubectx"
        "k9s"
        "k3d"
        "helm"
        "stern"
    )

    for tool in "${k8s_tools[@]}"; do
        if ! brew list --formula 2>/dev/null | grep -q "^${tool}$"; then
            log_info "Installing $tool..."
            brew install "$tool" &>/dev/null
        else
            log_info "$tool already installed"
        fi
    done

    # Docker Desktop needs to be started manually on macOS
    if [[ -d "/Applications/Docker.app" ]]; then
        log_info "Docker Desktop found - start it to enable Docker daemon"
    else
        log_info "Consider installing Docker Desktop from https://docker.com"
    fi
}

# Override: Setup Sunshine game streaming
setup_sunshine() {
    log_section "Setting up Sunshine (game streaming)"

    # Add LizardByte tap and install Sunshine
    if ! brew tap | grep -q "lizardbyte/homebrew"; then
        log_info "Adding LizardByte tap..."
        brew tap lizardbyte/homebrew
    fi

    if ! brew list sunshine &>/dev/null; then
        log_info "Installing Sunshine..."
        brew install lizardbyte/homebrew/sunshine
    else
        log_info "Sunshine already installed"
    fi

    # Start Sunshine service (auto-starts at login)
    if ! brew services list | grep -q "sunshine.*started"; then
        log_info "Starting Sunshine service..."
        brew services start lizardbyte/homebrew/sunshine
    else
        log_info "Sunshine service already running"
    fi

    log_info ""
    log_info "Sunshine installed! Access web UI at: https://localhost:47990"
    log_info ""
    log_info "IMPORTANT - macOS limitations:"
    log_info "  - Gamepads are NOT supported on macOS"
    log_info "  - For system audio: install BlackHole or Soundflower"
    log_info ""
    log_info "Grant permissions in System Settings > Privacy & Security:"
    log_info "  - Screen Recording"
    log_info "  - Accessibility"
}

# Override: Install Moonlight game streaming client
install_moonlight() {
    log_section "Installing Moonlight (game streaming client)"

    if command -v moonlight &>/dev/null || [[ -d "/Applications/Moonlight.app" ]]; then
        log_info "Moonlight already installed"
        return 0
    fi

    # Install Moonlight via Homebrew cask
    log_info "Installing Moonlight..."
    if brew install --cask moonlight; then
        log_info "✓ Moonlight installed"
        log_info "Open Moonlight.app from Applications"
        log_info "Pair with Sunshine host by adding your host IP in the app"
    else
        log_warn "Moonlight installation failed"
    fi
}

# macOS-specific: Configure system defaults
configure_macos_defaults() {
    log_section "Configuring macOS system defaults"

    local defaults_script="$SCRIPT_DIR/macos_defaults.sh"
    if [[ -x "$defaults_script" ]]; then
        "$defaults_script"
    else
        log_warn "macos_defaults.sh not found or not executable"
    fi
}

# Firefox profile files, policies (Tab Keeper, Karakeep) and autoconfig. On a
# brand-new install Firefox has no profile until its first launch, and
# install.sh says so; the step warns instead of failing the run.
setup_firefox() {
    log_section "Setting up Firefox"

    local installer="$HOME/.dotfiles/.config/firefox/install.sh"
    "$installer" || log_warn "Firefox not set up yet: fix the error above (a new Mac: open Firefox once, quit it), then run $installer"
}

# Override main installation for macOS
install_all() {
    # Create structure
    step base       create_directories

    # System updates
    step base       update_system

    # Core installations
    step base       install_basics
    step dev        install_tools
    step shell      install_terminal
    step base       install_runtime

    # Shell setup
    step shell      install_zsh
    step shell      install_oh_my_zsh
    step shell      install_starship

    # Development tools
    step dev        install_nvim
    step dev        install_tmux
    step dev        install_lazygit
    step dev        install_kitty
    step dev        install_rust

    # Kubernetes & Containers
    step containers install_kubernetes

    # Homelab monitoring
    step monitoring install_node_exporter

    # Game streaming
    step streaming  setup_sunshine
    step streaming  install_moonlight

    # GUI applications
    step desktop    install_gui

    # Additional setup
    step shell      install_fonts
    step dotfiles   setup_git
    step dev        install_npm_packages
    step dotfiles   apply_dotfiles
    # The private overlay on top: owners.private (the git hook dispatcher), Firefox's Tab Keeper policy
    step dotfiles   setup_dotfiles_private
    step dotfiles   setup_ai_memory

    # System configuration
    step system     configure_macos_defaults

    # Generated theme files (must come after apply_dotfiles -- writes into the
    # stowed config tree, and these are gitignored so a clone lacks them)
    step dotfiles   setup_theme

    # Firefox policies and profile files (after apply_dotfiles: the private
    # overlay holds the Tab Keeper policy)
    step desktop    setup_firefox
}

post_install_notes() {
    log_section "Installation Complete!"
    log_info "Please restart your terminal or run: source ~/.zshrc"
    log_info ""
    log_info "MANUAL STEPS REQUIRED:"
    log_info "  1. Open AeroSpace from Applications → Grant Accessibility permission"
    log_info "  2. Open Raycast from Applications → Grant Accessibility permission"
    log_info "  3. Open Tailscale and sign in"
    log_info "  4. Log out and back in for all system settings to take effect"
    log_info "  5. Firefox: open it once, quit, run ~/.dotfiles/.config/firefox/install.sh if it was skipped,"
    log_info "     then paste the Tab Keeper config and Karakeep key (.config/firefox/README.md, Tab Keeper)"
}

# Run if executed directly
if [[ "${BASH_SOURCE[0]}" == "${0}" ]]; then
    run_install
fi

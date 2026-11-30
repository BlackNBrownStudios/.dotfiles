#!/usr/bin/env bash

# Android/Termux Installation Functions
# Overrides base functions with Android-specific implementations

# Get script directory
SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
BASE_DIR="$(dirname "$SCRIPT_DIR")"

# Source base functions
source "$BASE_DIR/base_functions.sh"

# Load configuration
load_config
PKG_INSTALL=install_pkg_package PKG_OS=android

# Helper: Install package with pkg
install_pkg_package() {
    local package="$1"
    
    if pkg list-installed 2>/dev/null | grep -q "^${package}/"; then
        log_info "$package already installed"
        return 0
    fi
    
    log_info "Installing $package..."
    if pkg install -y "$package" &>/dev/null; then
        log_info "✓ $package installed"
    else
        log_warn "✗ Failed to install $package"
    fi
}

# Override: Update system
update_system() {
    log_section "Updating system packages"
    
    if pkg update -y &>/dev/null; then
        log_info "Package lists updated"
    fi
    
    if pkg upgrade -y &>/dev/null; then
        log_info "Packages upgraded"
    fi
}

# Override: Install GUI applications
install_gui() {
    # No GUI on Android/Termux
    log_section "Skipping GUI applications (not supported on Termux)"
}

# Override: Install language runtimes
install_runtime() {
    log_section "Installing language runtimes"
    install_package_list install_pkg_package android \
        $PACKAGES_RUNTIME $PACKAGES_RUNTIME_ANDROID

    # Rust comes from Termux's pkg, not rustup (rustup-init binaries are limited on Android)
    if ! command -v cargo &>/dev/null; then
        log_info "Installing Rust..."
        pkg install rust -y &>/dev/null
    fi
}

# Override: Install Zsh
install_zsh() {
    log_section "Installing Zsh"
    
    install_pkg_package "zsh"
    
    # Note: Can't change default shell in Termux easily
    log_info "To use zsh, run 'zsh' or add to .bashrc"
}

# Override: Install Neovim
install_nvim() {
    log_section "Installing Neovim"
    
    install_pkg_package "neovim"
    
    # Install dependencies
    install_pkg_package "ripgrep"
    install_pkg_package "fd"
}

# Override: Install tmux
install_tmux() {
    log_section "Installing tmux"
    install_pkg_package "tmux"
}

# Override: Install Kitty
install_kitty() {
    # Kitty not available on Android
    log_section "Skipping Kitty (not available on Termux)"
}

# Override: Install Lazygit
install_lazygit() {
    log_section "Installing Lazygit"
    install_pkg_package "lazygit"
}

# Override: Install fonts (limited on Android)
install_fonts() {
    log_section "Font installation"
    log_info "Termux uses its own font system - install via Termux:Styling app"
}

# Android-specific: Setup storage access
setup_storage() {
    log_section "Setting up storage access"
    
    if [ ! -d ~/storage ]; then
        log_info "Requesting storage permissions..."
        termux-setup-storage
        log_info "Storage access configured"
    else
        log_info "Storage already configured"
    fi
}

# Android-specific: terminal profile + login shell, so install.sh is the only
# command a new phone needs. Stow holds ~/.termux back (.stow-local-ignore);
# termux-style is its deploy step.
setup_termux() {
    log_section "Termux profile and shell"
    bash ~/.dotfiles/.local/bin/termux-style || log_warn "termux-style failed"

    if [ "$(basename "${SHELL:-}")" != "zsh" ]; then
        chsh -s zsh && log_info "Login shell set to zsh (new sessions)"
    fi
}

# Override main installation for Android
install_all() {
    # Setup Termux-specific
    step base       setup_storage
    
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
    
    # Additional setup
    step sshkey     setup_ssh_key
    step dev        install_npm_packages
    step dotfiles   apply_dotfiles
    step base       setup_termux
}

post_install_notes() {
    log_section "Installation Complete!"
    log_info "Restart Termux (or run 'exec zsh') to land in zsh"
}

# Run if executed directly
if [[ "${BASH_SOURCE[0]}" == "${0}" ]]; then
    run_install
fi

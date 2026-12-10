# Preferred editor for local and remote sessions
if [[ -n $SSH_CONNECTION ]]; then
  export EDITOR='vim'
else
  export EDITOR='nvim'
fi

# .zshenv's tools dirs again, first, before profile-apply runs: /etc/zprofile (macOS path_helper,
# Arch /etc/profile) runs after .zshenv and may put system dirs ahead of them. ~/.cargo/bin before
# the distro's, or a /usr/bin/cargo wins and tests/rust.sh cannot find rustup to honor
# tests/rust-toolchain (hc-1096). Sourced from the tracked .zshenv beside this file (its link
# resolved), so a home whose ~/.zshenv is still rustup's own copy keeps the path in a login shell
# until dotfiles-deploy --apply --only .zshenv links it.
. "${${(%):-%x}:A:h}/.zshenv"
path=($zsh_tool_path $path)

# Profile-based startup (only on TTY, not SSH or existing graphical session)
if [[ -z "$SSH_CONNECTION" && -z "$DISPLAY" && -z "$WAYLAND_DISPLAY" ]]; then
    if [[ -f "$HOME/.local/bin/profile-apply" ]]; then
        source "$HOME/.local/bin/profile-apply"
    fi
fi

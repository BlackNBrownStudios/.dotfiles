# Preferred editor for local and remote sessions
if [[ -n $SSH_CONNECTION ]]; then
  export EDITOR='vim'
else
  export EDITOR='nvim'
fi

# .zshenv's PATH (~/.local/bin, ~/.cargo/bin) again, set before profile-apply runs: /etc/zprofile
# (macOS path_helper, Arch /etc/profile) runs after .zshenv and may put system dirs ahead of it.
# The tracked one beside this file (its link resolved), so a home whose ~/.zshenv is still rustup's
# own copy keeps the path in a login shell until dotfiles-deploy --apply --only .zshenv links it.
. "${${(%):-%x}:A:h}/.zshenv"

# Profile-based startup (only on TTY, not SSH or existing graphical session)
if [[ -z "$SSH_CONNECTION" && -z "$DISPLAY" && -z "$WAYLAND_DISPLAY" ]]; then
    if [[ -f "$HOME/.local/bin/profile-apply" ]]; then
        source "$HOME/.local/bin/profile-apply"
    fi
fi

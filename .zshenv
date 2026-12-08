# Every zsh reads this first, and the one `ssh <node> <command>` starts reads nothing else (it is
# neither a login nor an interactive shell), so the tools path lives here: without it an
# `ssh <node> agentctl ...` found no agentctl (ar-7987). .zprofile lays it again after /etc/zprofile.
# The cargo line is the one rustup-init writes here; with it present rustup leaves this file alone.
[ -f "$HOME/.cargo/env" ] && . "$HOME/.cargo/env"
# ~/.cargo/bin before the distro's, or a /usr/bin/cargo wins and tests/rust.sh cannot find rustup to
# honor tests/rust-toolchain (hc-1096). typeset -U keeps a later prepend from listing a dir twice.
typeset -U path PATH
path=("$HOME/.local/bin" "$HOME/.cargo/bin" $path)

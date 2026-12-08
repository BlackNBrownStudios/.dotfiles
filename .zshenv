# Every zsh reads this first, and the one `ssh <node> <command>` starts reads nothing else (it is
# neither a login nor an interactive shell), so the tools path lives here: without it an
# `ssh <node> agentctl ...` found no agentctl (ar-7987). .zprofile lays it again after /etc/zprofile.
# The cargo line is the one rustup-init writes here; with it present rustup leaves this file alone.
[ -f "$HOME/.cargo/env" ] && . "$HOME/.cargo/env"
# Each tools dir goes first only when PATH lacks it, so a dir the caller put ahead (a test's stubs, a
# worktree's bin) keeps its place. typeset -U keeps a later prepend from listing a dir twice.
typeset -U path PATH
zsh_tool_path=("$HOME/.local/bin" "$HOME/.cargo/bin")
path=(${zsh_tool_path:|path} $path)

# Every zsh reads this first, and the one `ssh <node> <command>` starts reads nothing else (it is
# neither a login nor an interactive shell), so the tools path lives here: without it an
# `ssh <node> agentctl ...` found no agentctl (ar-7987). .zprofile lays it again after /etc/zprofile.
# The cargo line is the one rustup-init writes here; with it present rustup leaves this file alone.
[ -f "$HOME/.cargo/env" ] && . "$HOME/.cargo/env"
# Each tools dir goes first only when PATH lacks it, so a dir the caller put ahead (a test's stubs, a
# worktree's bin) keeps its place. typeset -U keeps a later prepend from listing a dir twice.
typeset -U path PATH
zsh_tool_path=("$HOME/.local/bin" "$HOME/.cargo/bin")
# On a Mac, Homebrew's bin goes ahead of /bin too: an ssh command shell never runs path_helper, and
# /bin/bash is 3.2, which the fleet's bash scripts cannot run (local -A, mapfile; hc-2522).
[[ -d /opt/homebrew/bin ]] && zsh_tool_path+=(/opt/homebrew/bin)
path=(${zsh_tool_path:|path} $path)
# Maestro (mobile UI tests) installs here by hand, on the Macs that run those tests.
[[ -d "$HOME/.maestro/bin" ]] && path+=("$HOME/.maestro/bin")
# A machine that keeps SOPS-encrypted cloud creds (the workstation's DigitalOcean and Spaces keys) has a
# loader at this path, outside both repos; every zsh, agent sessions too, gets them from here. A shell
# that already has the token (a child of one that loaded it, or a caller's own) skips the decrypt.
if [ -z "${DIGITALOCEAN_ACCESS_TOKEN:-}" ] && [ -f "$HOME/.config/secrets/load-secrets.sh" ]; then
  . "$HOME/.config/secrets/load-secrets.sh"
fi
# One ssh-agent for every zsh and the systemd user services: the socket-activated ssh-agent.socket
# (~/.config/environment.d/ssh-agent.conf). It is here, not in .zshrc, because `ssh <node> <command>`
# reads only this file: without it that shell cannot sign with a passphrase-protected key, and each
# refused try trips the far sshd's per-source penalty (ar-10105). Any zsh with no live agent gets it; a live
# one is replaced only in a local interactive shell (a desktop keyring's), so a forwarded agent or one a
# script's caller set (`ssh-agent zsh script`) still wins.
_sys_agent="${XDG_RUNTIME_DIR:-/nonexistent}/ssh-agent.socket"
if [[ -S "$_sys_agent" ]] && [[ ! -S "${SSH_AUTH_SOCK:-}" || ( -o interactive && -z "${SSH_CONNECTION:-}" ) ]]; then
  export SSH_AUTH_SOCK="$_sys_agent"
  unset SSH_AGENT_PID
fi
unset _sys_agent

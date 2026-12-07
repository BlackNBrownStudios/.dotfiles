# shellcheck shell=bash
# tmux-servers.sh - which tmux servers this user has: the one place that walks the socket dir.
# Sourced by panel-lib.sh (so every panel), claude-acct, fleet-sessions, fleet-shepherd,
# fleet-presence and worktree.sh. No `set` options and no globals, so any script may source it.
# The Owners row in .local/src/docs/fleet-states.md forbids a second walk of the dir.

# tmux_socket_dir -- the directory tmux keeps its named sockets in. Read at call time, not source
# time: a caller may set TMUX_TMPDIR after sourcing. It is the dir `tmux -L <name>` resolves
# against, so a name listed here is a name `-L` reaches.
tmux_socket_dir() { printf '%s\n' "${TMUX_TMPDIR:-/tmp}/tmux-$(id -u)"; }

# tmux_servers_all -- the name of every socket in the dir, one per line, answering or not. For a
# caller that probes each server itself (a list that fails on a dead socket skips it).
tmux_servers_all() {
  local dir sock
  dir="$(tmux_socket_dir)"
  [ -d "$dir" ] || return 0
  for sock in "$dir"/*; do
    [ -S "$sock" ] && printf '%s\n' "${sock##*/}"
  done
  return 0
}

# tmux_live_servers -- the servers that answer, by name, one per line. A socket file can outlive
# its server, so only one that answers has-session counts. servers.sh lists worlds with it;
# worktree.sh needs it because a worktree's agent may be running on any of them.
tmux_live_servers() {
  local s
  while IFS= read -r s; do
    tmux -L "$s" has-session 2>/dev/null && printf '%s\n' "$s"
  done < <(tmux_servers_all)
  return 0
}

# tmux_server_scope -- the command words, one per line, that a tmux call which may START a server
# runs under: a systemd scope of its own when the caller runs in a unit (INVOCATION_ID set), else
# none. A server started in a unit's cgroup is killed when that unit stops (KillMode=control-group),
# and every session on it with it: razer's lab server died with each fleet-dispatch run (2026-12-07).
# Words, not a runner, so a caller that execs (no_inherit) or wraps tmux in a function can use it.
tmux_server_scope() { [ -z "${INVOCATION_ID:-}" ] || printf '%s\n' systemd-run --user --scope --quiet --collect; }

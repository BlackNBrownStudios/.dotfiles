# shellcheck shell=bash
# Sourced, never executed (SC2148).
#
# store-remote.sh - how a tool reaches the agent store's two remotes: their URLs (store.env), the
# ssh each one takes, and a git call that cannot hang. store-sync (master) and fleet-lease (the
# lease branch) share it, so both reach origin and backup the same way.

# The agent store's conf and key, unless the sourcing script set its own first (store-sync
# --store notes sets CONF empty on purpose, so a set-but-empty value is kept too).
CONF="${CONF-${STORE_SYNC_CONF:-$HOME/.config/agentctl/store.env}}"
SSH_KEY="${SSH_KEY-${STORE_SYNC_SSH_KEY:-$HOME/.ssh/id_agent_sync}}"
CONNECT_TIMEOUT_S=10

# How long an idle shared ssh connection to a store remote stays open for the next call (ssh_cmd).
MUX_PERSIST_S=60 # mechanism: a connection cache lifetime, not a wait; a call after it connects again
# ServerAlive bounds a shared connection whose link died: the master gives up after 3 missed 3 s probes (9 s,
# under CONNECT_TIMEOUT_S), so a call through it fails as a fresh connect would, never hangs (net's promise).
MUX_ALIVE="-o ServerAliveInterval=3 -o ServerAliveCountMax=3"

# mux_path <identity> -> the ControlPath of the shared ssh connection, one per cgroup and identity: a master lives
# in the cgroup of the call that started it, and systemd kills it with that unit or scope, so only calls in the same
# cgroup share it (INVOCATION_ID is not that: a tmux server a unit starts passes it on to every session it runs).
# The identity is the key ssh_cmd passes with -i, empty for none: %C hashes only host, port and user, and the agent
# and notes stores reach the same git@forge-primary:2222 with different keys, so a notes fetch through the agent
# store's master was refused and every dispatch fill held from 2026-12-15. Both go in one cksum token, so the path
# stays as long as before (a unix socket path holds 107 bytes, and ssh adds a 17-byte temp suffix while it binds).
# Fails with no XDG_RUNTIME_DIR (macOS, cron): /tmp is shared with other users, so each call then connects on its own.
mux_path() {
  local t
  [ -n "${XDG_RUNTIME_DIR-}" ] || return 1
  t=$({ printf '%s\n' "${1-}"; cat /proc/self/cgroup 2>/dev/null; } | cksum) || return 1
  printf '%s/store-ssh-%%C-%s' "$XDG_RUNTIME_DIR" "${t%% *}"
}

# ssh for one remote: the store's deploy key, when this machine has one, only for origin; backup
# (GitHub, an https URL in store.env) answers with gh's token through git's credential helper. -T: a `RequestTTY yes` in ssh_config
# would otherwise print a pseudo-terminal warning on every call. Calls share one connection (ControlMaster):
# the handshake to forge-primary was 1.7 s of a 2.6 s fetch, paid by every queue transition's store-sync
# fresh (razer 2026-12-14, ar-9667). ssh closes inherited fds above 2, so a master that outlives its caller
# holds no queue lock (fd 8); a master gone stale is replaced by the next call, and two first calls at once
# leave one master, the other connecting on its own ("disabling multiplexing" on stderr).
ssh_cmd() {
  local mux id='' c="ssh -T -o BatchMode=yes -o ConnectTimeout=$CONNECT_TIMEOUT_S -o StrictHostKeyChecking=accept-new"
  [ "$1" != origin ] || [ ! -f "$SSH_KEY" ] || id=$SSH_KEY
  ! mux=$(mux_path "$id") || c="$c -o ControlMaster=auto -o ControlPath=$(printf %q "$mux") -o ControlPersist=$MUX_PERSIST_S $MUX_ALIVE"
  [ -z "$id" ] || c="$c -i $(printf %q "$SSH_KEY") -o IdentitiesOnly=yes"
  printf '%s' "$c"
}

# net <remote> <git args...>: a git call that reaches that remote, bounded: ssh has its connect
# timeout, and an https remote gives up after 15 s below 1 byte/s.
net() {
  local r="$1"; shift
  GIT_TERMINAL_PROMPT=0 git -c core.sshCommand="$(ssh_cmd "$r")" \
    -c http.lowSpeedLimit=1 -c http.lowSpeedTime=15 "$@"
}

# store_peer_file -> the marker `store-sync join` writes in $SYNC_DIR when this clone is a peer of the shared
# store; fleet-lease holds no lease without it. SYNC_DIR is the sourcing script's, read at the call.
store_peer_file() { printf '%s/peer' "$SYNC_DIR"; }

# load_conf: STORE_PRIMARY_URL and STORE_BACKUP_URL from store.env, empty when it names none.
load_conf() {
  # shellcheck disable=SC2034 # read by the script that sources this
  STORE_PRIMARY_URL="" STORE_BACKUP_URL=""
  # shellcheck disable=SC1090
  [ ! -r "$CONF" ] || . "$CONF"
}

# shellcheck shell=bash
# Sourced, never executed (SC2148).
#
# store-remote.sh - how a tool reaches the agent store's two remotes: their URLs (store.env), the
# ssh each one takes, and a git call that cannot hang. store-sync (master) uses it; fleet-lease (the
# lease branch) and fleet-node reach the remotes the same way through fleet/src/store_remote.rs.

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

# mux_path -> the ControlPath of the shared ssh connection, one per cgroup: a master lives in the cgroup of the
# call that started it, and systemd kills it with that unit or scope, so only calls in the same cgroup share it
# (INVOCATION_ID is not that: a tmux server a unit starts passes it on to every session it runs). Fails with no
# XDG_RUNTIME_DIR (macOS, cron): /tmp is shared with other users, so each call then connects on its own.
# <key> is the identity the call offers (empty for ssh's default). A master answers with the key that opened
# it, and %C hashes only host, port and user, so the path carries the key too: a Forgejo deploy key opens one
# repo, and the notes fetch riding the agent key's master was refused, which held every dispatch fill from
# 2026-12-15 20:40 (two stores' fresh run at once in stores_fresh).
mux_path() {
  local cg='' k
  [ -n "${XDG_RUNTIME_DIR-}" ] || return 1
  [ ! -r /proc/self/cgroup ] || { cg=$(cksum </proc/self/cgroup) && cg=-${cg%% *}; }
  k=$(printf '%s' "${1-}" | cksum) && k=${k%% *}
  printf '%s/store-ssh-%%C-%s%s' "$XDG_RUNTIME_DIR" "$k" "$cg"
}

# ssh for one remote: the store's deploy key, when this machine has one, only for origin; backup
# (GitHub, an https URL in store.env) answers with gh's token through git's credential helper. -T: a `RequestTTY yes` in ssh_config
# would otherwise print a pseudo-terminal warning on every call. Calls share one connection (ControlMaster):
# the handshake to forge-primary was 1.7 s of a 2.6 s fetch, paid by every queue transition's store-sync
# fresh (razer 2026-12-14, ar-9667). ssh closes inherited fds above 2, so a master that outlives its caller
# holds no queue lock (fd 8); a master gone stale is replaced by the next call, and two first calls at once
# leave one master, the other connecting on its own ("disabling multiplexing" on stderr).
ssh_cmd() {
  local mux key='' c="ssh -T -o BatchMode=yes -o ConnectTimeout=$CONNECT_TIMEOUT_S -o StrictHostKeyChecking=accept-new"
  [ "$1" != origin ] || [ ! -f "$SSH_KEY" ] || key=$SSH_KEY
  ! mux=$(mux_path "$key") || c="$c -o ControlMaster=auto -o ControlPath=$(printf %q "$mux") -o ControlPersist=$MUX_PERSIST_S $MUX_ALIVE"
  [ -z "$key" ] || c="$c -i $(printf %q "$key") -o IdentitiesOnly=yes"
  printf '%s' "$c"
}

# The auto maintenance a commit, merge or fetch starts runs detached, outside store-sync's lock, so it expires
# no reflog: the reflog-expire task, and the gc task's own expiry (the auto task under maintenance.strategy=gc,
# the default before git 2.5x), hold HEAD.lock while they rewrite the reflog (a month of syncs, 77k lines), and
# the timer's commit in that window failed on "cannot lock ref 'HEAD'" (razer-laptop, 2026-12-22 and 12-23,
# ar-11512). store-sync's g and net pass this; its tidy_git_dir runs the task under the lock instead. The agent
# store runs no auto maintenance once `store-sync gc` (store-gc.timer) has turned it off, and that gc passes this too.
NO_DETACHED_EXPIRE=(-c maintenance.reflog-expire.auto=0 -c gc.reflogExpire=never -c gc.reflogExpireUnreachable=never)

# net <remote> <git args...>: a git call that reaches that remote, bounded: ssh has its connect
# timeout, and an https remote gives up after 15 s below 1 byte/s. It inherits none of store-sync's lock fds
# (its g says why): a fetch can start a detached auto gc.
net() {
  local r="$1"; shift
  GIT_TERMINAL_PROMPT=0 git "${NO_DETACHED_EXPIRE[@]}" -c core.sshCommand="$(ssh_cmd "$r")" \
    -c http.lowSpeedLimit=1 -c http.lowSpeedTime=15 "$@" \
    8>&- 9>&- 20>&- 21>&- 22>&- 23>&- 24>&- 25>&- 26>&- 27>&-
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
# Rust or bash: Bash: glue, a sourced helper over outside programs, paths or conf text, with no store logic | carried by: stays | system: dispatch

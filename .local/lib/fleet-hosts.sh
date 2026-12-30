# shellcheck shell=bash
# fleet-hosts.sh - the fleet worker roster and the one ssh path to a worker.
#
#   . fleet-hosts.sh                                   sourced by the bash tools
#   bash fleet-hosts.sh put <name> <path> [<stale>...] fleet_put, for a caller that is no shell (fleet-sessions)
#
# The roster is the home-config Ansible inventory group `fleet_workers` (FLEET_HOSTS_GROUP), the
# same file that provisions them (roles/fleet-worker): no second hosts file. fleet-dispatch places
# sessions on it, wt opens them there, fleet-sessions reads them back. It holds every lease peer,
# the workstation too, so whichever machine holds the fleet lease places on all the others: each
# machine skips only itself (fleet_peer_rows), and its own room is its pace, not its roster row.
#
# Bash only: sourced into zsh (Claude's Bash tool on the workstation) BASH_SOURCE is empty, so the
# project map never loaded and the roster read as empty with no word (ar-7882). Another shell runs
# fleet-host-run, or bash -c.
[ -n "${BASH_VERSION:-}" ] || {
  echo "fleet-hosts.sh: a bash library, sourced from another shell; run fleet-host-run <worker> <cmd>, or bash -c '. fleet-hosts.sh; ...'" >&2
  return 1
}

_fh_lib="$(dirname "$(readlink -f "${BASH_SOURCE[0]}")")"
# shellcheck source=fan-out.sh
declare -F fan_out >/dev/null || . "$_fh_lib/fan-out.sh"   # fan_out, the panel walk's reads at once
: "${FLEET_HOST:=${HOSTNAME%%.*}}"   # this machine's short name
: "${FLEET_HOSTS_GROUP:=fleet_workers}"   # held to hosts.rs DEFAULTS by tests/unit/fleet_hosts.bats; the other roster settings default there only
: "${FLEET_SSH_TIMEOUT:=5}"   # seconds an ssh to a worker may take to connect, and may go silent
: "${FLEET_FETCH_SECS:=20}"   # seconds fleet_roster_fetch may take before the roster stays as last fetched

# The roster reads are Rust, `agent-core hosts <verb>` (.local/src/fleet/src/hosts.rs): the
# inventory's ref and fetch, the YAML parse, the ssh failure reading and the panel document. Each
# function below is a thin wrapper. The roster's settings default in hosts.rs (DEFAULTS); this lib
# keeps FLEET_HOSTS_GROUP and FLEET_FETCH_SECS only because other bash tools read them after sourcing
# it, and passes them in. The one ssh path is Rust too (`agent-core hosts run` and `ssh`, host_ssh.rs); the
# panel walk below keeps running ssh and tmux on a worker.

# _fh_core VERB ARGS... - one `agent-core hosts` call, the roster settings passed by name so an
# unexported one in the caller's shell still reaches it. A checkout with no release build has a
# dangling .local/bin/agent-core: say so and return 127.
_fh_core() {
  command -v agent-core >/dev/null || {
    echo "fleet-hosts: agent-core is not on PATH; build it: cargo build --release --features front --manifest-path ~/.dotfiles/.local/src/fleet/Cargo.toml" >&2
    return 127
  }
  # The ssh path reads these from its environment: a caller's unexported copy (a `local`, fleet_ssh_bound's) reaches it too.
  local -a pass=()
  local v
  for v in FLEET_HOSTS_JSON FLEET_SSH_DEADLINE FLEET_SSH_WEDGED_DIR FLEET_SSH_STDIN FLEET_SSH_TTY; do
    [ -z "${!v+x}" ] || pass+=("$v=${!v}")
  done
  env "${pass[@]}" FLEET_INVENTORY="${FLEET_INVENTORY-}" FLEET_HOSTS_GROUP="$FLEET_HOSTS_GROUP" FLEET_FETCH_SECS="$FLEET_FETCH_SECS" \
    FLEET_SSH_TIMEOUT="$FLEET_SSH_TIMEOUT" FLEET_HOST="$FLEET_HOST" agent-core hosts "$@"
}

# fleet_inventory_repo -> home-config's checkout, from the project map; rc 1 with no word on a
# machine whose map names none (it has no fleet).
fleet_inventory_repo() { _fh_core repo; }

# fleet_roster_ref <checkout> -> its default branch's remote-tracking ref, such as forgejo/master, on
# the remote it lands on, else origin.
fleet_roster_ref() { _fh_core ref "$1"; }

# fleet_inventory -> where the roster is read from: FLEET_INVENTORY, else
# "<checkout> <ref>:ansible/inventory.yml".
fleet_inventory() { _fh_core inventory; }

# fleet_roster_fetch: fetch that ref alone; rc 1, said on stderr, when it fails, and the roster stays
# as last fetched.
fleet_roster_fetch() { _fh_core fetch; }

# fleet_roster_fresh <checkout>: fetch the roster when it is due, one reader at a time under a lock
# beside the stamp, the others reading what it fetched.
fleet_roster_fresh() { _fh_core fresh "$1"; }

# fleet_hosts -> one JSON object a line per host of FLEET_HOSTS_GROUP, in file order: {name, dest,
# port, place, repos, first, harnesses, agent_cpus, local} (each field: hosts.rs `parse`). Nothing
# when the file or group is missing. Read once per shell (FLEET_HOSTS_JSON): a caller that loops over
# it, or runs fleet_host_run in one, calls fleet_hosts >/dev/null first, so the subshells inherit it.
fleet_hosts() {
  local j
  [ -n "${FLEET_HOSTS_JSON+x}" ] || { j=$(_fh_core list) && FLEET_HOSTS_JSON=$j; }
  [ -z "${FLEET_HOSTS_JSON-}" ] || printf '%s\n' "$FLEET_HOSTS_JSON"
}

# fleet_cap_hosts -> one fleet_hosts-shaped line per inventory host, in any group, that sets
# agent_cpus (the cpuset home-config's agent-host-budget role pins agent work to). Read fresh.
fleet_cap_hosts() { _fh_core cap; }

# fleet_ci_only_hosts -> the name of each FLEET_CI_HOSTS_GROUP host that sets no agent_cpus and is no
# fleet worker, one a line: a host that runs CI and no agent work.
fleet_ci_only_hosts() { _fh_core ci-only; }


# fleet_tools_host -> the machine that holds the tools lease: nothing for this machine, else the other
# machine's name; rc 1 when no holder is known. Only a machine `fleet-node tools` passes (rbw, the admin
# cluster contexts, the mounts) takes that lease, so it is where the cluster login and the vault are;
# both reads are local, no network. The fleet lease, which runs dispatch, is no witness: razer-laptop
# holds it first (lease-homes, 2026-12-02) with no rbw and only the fleet-read kubeconfig (ar-7584, ar-7769).
# fleet-dispatch places a needs:cluster item there (lease_why), agent-queue reads an rbw gate there (rbw_listing).
fleet_tools_host() { fleet_lease_host tools; }

# fleet_lease_host <lease> -> the machine that holds <lease> (fleet or tools): nothing for this machine, else the
# other machine's name; rc 1 when no holder is known. Both reads are local, no network.
fleet_lease_host() {
  local h
  fleet-lease held --lease "$1" >/dev/null 2>&1 && return 0
  # A holder named for this machine is its own lapsed record (`held` refused it): no holder is known.
  h=$(fleet-lease holder --lease "$1" 2>/dev/null) && [ -n "$h" ] && [ "$h" != "${FLEET_HOST:-}" ] || return 1
  printf '%s' "$h"
}

# fleet_lease_here [--lease L] -- rc 0 unless another machine holds the lease (`fleet-lease held` exit 1): this
# machine holds it, or no holder is known (exit 2), when no machine has fresher state than this one's. For a
# verb that answers on the holder and must not answer from a stale copy elsewhere (fleet-dispatch reads_here,
# fleet-sessions held.rs on_worker); a read of "this machine holds it" is `fleet-lease held` rc 0, a different question.
# FLEET_LEASE names the command (a test's stub).
fleet_lease_here() {
  local rc=0
  "${FLEET_LEASE:-fleet-lease}" held "$@" >/dev/null 2>&1 || rc=$?
  [ "$rc" != 1 ]
}

# fleet_ssh_why <host> <stderr> -> one line naming why a fleet_host_run to <host> that exited 255 failed,
# read from what it wrote on stderr; rc 0 for a fault on this machine's side (no ssh-agent, a refused
# key, an unknown host key, a roster address it does not resolve), rc 1 for a host down, slow, not on
# the roster, or a failure no ssh line explains, rc 127 with no agent-core. The one reader of ssh's failure text: fleet-node
# peer_reach names only the rc-0 kind, fleet-dispatch holder_hop names any.
fleet_ssh_why() {
  local rc=0
  _fh_core ssh-why "$1" "$2" || rc=$?
  [ "$rc" != 127 ] || printf '%s failed over ssh, and with no agent-core here nothing read why\n' "$1"
  return "$rc"
}

# fleet_host <name> -> that host's roster line; rc 1 when the roster does not list it.
fleet_host() { fleet_hosts | jq -c --arg n "$1" 'select(.name == $n)' 2>/dev/null | grep -m1 .; }

# fleet_host_run <name> <command> [args...] -- run one command on the worker over ssh, each argument quoted, with
# ~/.local/bin first on PATH and a UTF-8 LANG when the worker set none; the command's own exit code comes back, 255
# being ssh's (an unreachable host or a refused key). stdin goes through only with FLEET_SSH_STDIN=1: a remote command
# in a `while read` loop must not eat the loop's input. A call naming this machine ($FLEET_HOST) runs here, never over
# ssh. FLEET_SSH_DEADLINE and FLEET_SSH_WEDGED_DIR: fleet_ssh_bound below. The roster is read once per shell
# (fleet_hosts) and handed to the call, which is host_ssh.rs's.
fleet_host_run() { fleet_hosts >/dev/null; _fh_core run "$@"; }

# fleet_put <name> <path> [<stale path>...] -- stdin: a document the lease holder publishes; written on the
# worker as <path> under its ${XDG_STATE_HOME:-~/.local/state}, renamed into place so no reader there sees
# half of it, then each <stale path> (same root) removed. An empty stdin writes nothing and leaves the
# worker's last copy. The one write path for a document pushed to a peer: fleet-sessions' state.json
# (the fleet crate's src/sessions/driver/publish.rs) and fleet-bench's pipeline.json (the fleet crate's src/bench/native/sample_run.rs). Rc is fleet_host_run's.
fleet_put() {
  local h="$1"; shift
  # shellcheck disable=SC2016 # the worker's shell expands these
  FLEET_SSH_STDIN=1 fleet_host_run "$h" sh -c 'r=${XDG_STATE_HOME:-$HOME/.local/state}; f=$r/$1; shift
    mkdir -p "${f%/*}" && cat > "$f.tmp" && [ -s "$f.tmp" ] && mv -f "$f.tmp" "$f" || { rm -f "$f.tmp"; exit 1; }
    for s; do rm -f "$r/$s"; done' fleet-put "$@"
}

# fleet_host_panel <name> -> that worker's `agent-panel list --json` rows, each with the worker in
# `host`, its target as <host>@<server>/<session>:<window>, which names no tmux server here, so
# nothing aimed at the row lands on a local session that shares its name, and `git`, its checkout's
# facts read on the worker in the same ssh call (origin-repo.sh, for main_checkout, agent-merge-proof.sh, for merge_proof_ref, claude-end.sh, for claude_end, and fleet-worker-panel.sh, sent as text, with this machine's FLEET_GATE_LOGS). The one reader of a
# worker's sessions: fleet-sessions (its pass's remote walk, src/sessions/collect/remote.rs, which runs it as .local/bin/fleet-host-panel
# and publishes what it read) and the walk of the peers when no snapshot is fresh (fleet_panel_row) go through it.
# Rc is the call's: 255 the host did not answer, 3 a read with a gap (its rows still print), any
# other the worker's agent-panel failed and prints no row; 124 the read ran past _FH_PANEL_SECS (a git
# hung on the worker), well inside a minute pass's own 120s (fleet-state.service).
_FH_PANEL_SECS=45
fleet_host_panel() {
  local out rc=0
  out=$(fleet_host_run "$1" timeout "$_FH_PANEL_SECS" bash -c "$(<"$_fh_lib/origin-repo.sh")"$'\n'"$(<"$_fh_lib/agent-merge-proof.sh")"$'\n'"$(<"$_fh_lib/claude-end.sh")"$'\n'"$(<"$_fh_lib/fleet-worker-panel.sh")"$'\n'"${FLEET_GATE_LOGS:+$(printf 'FLEET_GATE_LOGS=%q' "$FLEET_GATE_LOGS")}"$'\nwp_main' fleet-worker-panel 2>/dev/null) || rc=$?
  [ "$rc" -eq 0 ] || [ "$rc" -eq 3 ] || return "$rc"
  jq -c --arg h "$1" 'select(type == "object") | . + {host: $h, target: ($h + "@" + (.target // ""))}' <<<"$out" 2>/dev/null
  return "$rc"
}

# fleet_peer_rows -> fleet_hosts' lines for every host but this machine ($FLEET_HOST), in roster
# order: the hosts a pass places on, probes and reads over ssh, beside what this one does itself.
# fleet_peers -> their names. A caller reading either through <(...) runs `fleet_hosts >/dev/null`
# first, so the roster it caches is read once.
fleet_peer_rows() { fleet_hosts | jq -c --arg me "$FLEET_HOST" 'select(.name != $me)'; }
fleet_peers() { fleet_peer_rows | jq -r .name; }

# fleet_panel_snapshot -> the published document; rc 1 and nothing printed when there is none or it is
# older than its own ttl.
fleet_panel_snapshot() { _fh_core panel-snapshot; }

# _fh_panel_walk <claude session id> [<worker>...] -> the first row of that session among these
# workers (fleet_host_panel), in the order given, asking them all at once so the wait is the slowest
# one's, not the sum. A worker that does not answer adds no row.
_fh_panel_walk() {
  local sid="$1"
  shift
  [ $# -gt 0 ] || return 0
  fleet_hosts >/dev/null
  fan_out 0 fleet_host_panel -- "$@" 2>/dev/null | jq -cn --arg s "$sid" 'first(inputs | select(.session_id == $s))' 2>/dev/null
}

# fleet_panel_row <claude session id> -> the first worker row of that session in roster order, nothing
# when no worker has it. For a caller that already missed it in this machine's own agent-panel.
# It reads the snapshot (fleet_panel_snapshot), so a read costs no ssh; only a worker the snapshot
# names silent is asked, and with no fresh snapshot every peer is. A live session read as gone is
# reopened as a second copy, which costs more than the ssh.
fleet_panel_row() {
  [ -n "${1:-}" ] || return 0
  local doc row names=()
  if doc=$(fleet_panel_snapshot); then
    row=$(jq -c --arg s "$1" --arg me "$FLEET_HOST" 'first(.rows[] | select(.session_id == $s and .host != $me)) // empty' <<<"$doc" 2>/dev/null)
    [ -z "$row" ] || { printf '%s\n' "$row"; return 0; }
    mapfile -t names < <(jq -r --arg me "$FLEET_HOST" '.silent[]? | select(. != $me)' <<<"$doc" 2>/dev/null)
  else
    fleet_hosts >/dev/null
    mapfile -t names < <(fleet_peers)
  fi
  _fh_panel_walk "$1" "${names[@]}"
  return 0
}

# _fh_ssh <dest> [ssh options...] -- <command> [args...] -- the one ssh call to a dest (host_ssh.rs `ssh`): fleet_host_run's
# call, for a caller that has the dest and port (fleet-assess probes a host that is no worker).
_fh_ssh() { _fh_core ssh "$@"; }

# fleet_ssh_bound <secs> -- give this process and every child a FLEET_SSH_DEADLINE of <secs> and a wedged
# dir of their own (host_ssh.rs), each unless the caller set it, as fleet-state.service does. The dir goes at
# exit. For a tool that calls the workers unattended and must return: fleet-dispatch run, kick, hosts and
# record ran with no deadline outside fleet-state's tick and hung on a wedged worker (ar-8767).
fleet_ssh_bound() {
  : "${FLEET_SSH_DEADLINE:=$1}"
  export FLEET_SSH_DEADLINE
  [ -z "${FLEET_SSH_WEDGED_DIR:-}" ] || return 0
  FLEET_SSH_WEDGED_DIR=$(mktemp -d "${TMPDIR:-/tmp}/fleet-ssh-wedged.XXXXXX") || { unset FLEET_SSH_WEDGED_DIR; return 0; }
  export FLEET_SSH_WEDGED_DIR
  trap 'rm -rf "$FLEET_SSH_WEDGED_DIR"' EXIT
}

# _fh_sq <args...> -> each argument in POSIX single quotes, space-separated, which sh, bash and zsh
# all read back literally. Not bash's %q: it leaves a leading = bare, which zsh expands to a
# command's path, so `has-session -t =<name>` exited 1 on a zsh worker and reap read every session
# there as gone (razer-laptop, 2026-11-18).
_fh_sq() {
  local a q="'" out=''
  for a in "$@"; do out+="'${a//$q/$q\\$q$q}' "; done
  printf '%s' "$out"
}

# Run as a program, not sourced.
if [ "${BASH_SOURCE[0]:-}" = "$0" ]; then
  case "${1:-}:$#" in
    put:[3-9]) fleet_put "${@:2}" ;;
    *) echo "usage: fleet-hosts.sh put <name> <path> [<stale path>...]" >&2; exit 2 ;;
  esac
fi
# Rust or bash: Bash: glue, a sourced helper over outside programs, paths or conf text, with no store logic | carried by: stays | system: dispatch

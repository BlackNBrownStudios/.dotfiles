# shellcheck shell=bash
# Sourced, never executed (SC2148).
#
# fleet-hosts.sh - the fleet worker roster and the one ssh path to a worker.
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
: "${FLEET_HOSTS_GROUP:=fleet_workers}"
: "${FLEET_CI_HOSTS_GROUP:=ci_hosts}"   # home-config's group of hosts that run CI
: "${FLEET_SSH_TIMEOUT:=5}"   # seconds an ssh to a worker may take to connect, and may go silent
: "${FLEET_FETCH_SECS:=20}"   # seconds fleet_roster_fetch may take before the roster stays as last fetched
: "${FLEET_ROSTER_MAX_SECS:=900}"   # a roster last fetched longer ago is fetched before it is read: fleet-dispatch's pass cadence
: "${FLEET_ROSTER_RETRY_SECS:=60}"   # after a failed fetch, seconds before a read tries again

# The roster reads are Rust, `agent-core hosts <verb>` (.local/src/fleet/src/hosts.rs): the
# inventory's ref and fetch, the YAML parse, the ssh failure reading and the panel document. Each
# function below is a thin wrapper. This lib keeps the defaults above (other tools read them after
# sourcing it) and passes them in; it keeps the one ssh path too (keep: fleet_host_run, _fh_ssh and
# the panel walk run ssh and tmux on a worker, with a deadline and wedged marks this shell owns).

# _fh_core VERB ARGS... - one `agent-core hosts` call, the roster settings passed by name so an
# unexported one in the caller's shell still reaches it. A checkout with no release build has a
# dangling .local/bin/agent-core: say so and return 127.
_fh_core() {
  command -v agent-core >/dev/null || {
    echo "fleet-hosts: agent-core is not on PATH; build it: cargo build --release --features front --manifest-path ~/.dotfiles/.local/src/fleet/Cargo.toml" >&2
    return 127
  }
  FLEET_INVENTORY="${FLEET_INVENTORY-}" FLEET_HOSTS_GROUP="$FLEET_HOSTS_GROUP" \
    FLEET_CI_HOSTS_GROUP="$FLEET_CI_HOSTS_GROUP" FLEET_FETCH_SECS="$FLEET_FETCH_SECS" \
    FLEET_ROSTER_MAX_SECS="$FLEET_ROSTER_MAX_SECS" FLEET_ROSTER_RETRY_SECS="$FLEET_ROSTER_RETRY_SECS" \
    agent-core hosts "$@"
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
# fleet-sessions on_worker); a read of "this machine holds it" is `fleet-lease held` rc 0, a different question.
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

# _fh_wedge_mark <dest> -> the path of the run's marker for that ssh dest (nothing without a wedged dir): the
# one place its name is built, for _fh_ssh to read and write and fleet_host_wedged to read.
_fh_wedge_mark() { [ -z "${FLEET_SSH_WEDGED_DIR:-}" ] || printf '%s/%s' "$FLEET_SSH_WEDGED_DIR" "$1"; }

# fleet_host_wedged <name> -- rc 0 when this run holds the marker _fh_ssh wrote for that worker's ssh dest:
# a call to it ran past the deadline, and every later call in the run is skipped. The one reader of the
# marker for a caller that places work (fleet-dispatch's host_why). Like _fh_ssh, it reads markers only
# with a positive FLEET_SSH_DEADLINE; rc 1 for a worker not marked, not in the roster, or a run with no wedged dir.
fleet_host_wedged() {
  local dest d=${FLEET_SSH_DEADLINE:-0}   # mechanism: 0 is no deadline, as in _fh_ssh
  [[ $d =~ ^[0-9]+$ ]] && [ "$d" -gt 0 ] || return 1
  [ -d "${FLEET_SSH_WEDGED_DIR:-}" ] && [ -n "$(ls -A "$FLEET_SSH_WEDGED_DIR" 2>/dev/null)" ] || return 1
  dest=$(fleet_host "$1" | jq -r '.dest' 2>/dev/null) && [ -n "$dest" ] && [ -e "$(_fh_wedge_mark "$dest")" ]
}

# fleet_host_run <name> <command> [args...] -- run one command on the worker over ssh, each
# argument quoted, with ~/.local/bin first on PATH and a UTF-8 LANG when the worker set none (a
# non-interactive ssh shell reads no rc file or locale.conf).
# stdin goes through only with FLEET_SSH_STDIN=1: a remote command in a `while read` loop must
# not eat the loop's input. The command's own exit code comes back; 255 is ssh's, an unreachable
# host or a refused key.
# The roster lists this machine too: a call naming it ($FLEET_HOST) runs here (_fh_here), never over
# ssh, which a machine may refuse to itself (razer-laptop has no key for its own login).
fleet_host_run() {
  local w=${1:-} h dest port
  shift
  # Both paths run `env <args>`, which reads a leading NAME=VALUE word as an assignment: a single shell string
  # holding = became one with no command, and env printed the worker's environment, secrets included (ar-9969).
  # A lone bare NAME=VALUE word stays as it is, so the guard below refuses it rather than bash running nothing.
  [ $# -ne 1 ] || [[ $1 != *=* ]] || [[ $1 =~ ^[A-Za-z_][A-Za-z0-9_]*=[^[:space:]\;\&\|]*$ ]] || set -- bash -c "$1"
  _fh_has_cmd "$@" || { echo "fleet-hosts: fleet_host_run <worker> <command> [args...]: no command after the NAME=VALUE words" >&2; return 2; }
  [ "$w" != "$FLEET_HOST" ] || { _fh_here "$@"; return; }
  fleet_hosts >/dev/null
  h=$(fleet_host "$w") || { echo "fleet-hosts: $w is not in $FLEET_HOSTS_GROUP" >&2; return 255; }
  IFS=$'\t' read -r dest port < <(jq -r '[.dest, .port] | @tsv' <<<"$h")
  _fh_ssh "$dest" -p "$port" -- "$@"
}

# fleet_put <name> <path> [<stale path>...] -- stdin: a document the lease holder publishes; written on the
# worker as <path> under its ${XDG_STATE_HOME:-~/.local/state}, renamed into place so no reader there sees
# half of it, then each <stale path> (same root) removed. An empty stdin writes nothing and leaves the
# worker's last copy. The one write path for a document pushed to a peer: fleet-sessions' state.json
# (worker_state_push) and fleet-bench's pipeline.json (pipeline_push). Rc is fleet_host_run's.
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
# worker's sessions: fleet-sessions (which publishes what it read, fleet_panel_publish) and the walk of
# the peers when no snapshot is fresh (fleet_panel_row) go through it.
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

# fleet_panel_file -> where the minute record publishes every worker's rows: worker-panel.json beside
# state.json (FLEET_STATE_FILE, else $XDG_STATE_HOME/fleet), the path agent-web's
# hub_core::boards::worker_panel derives the same way.
fleet_panel_file() { _fh_core panel-file; }

# fleet_panel_publish <ttl secs> [<silent worker>...] -- stdin: the worker rows (fleet_host_panel's
# lines) the minute record just read; the workers named did not answer it. Writes {at, ttl, rows,
# silent} to fleet_panel_file whole, each row without its `wait`.
fleet_panel_publish() { _fh_core panel-publish "$@"; }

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

# _fh_tty -> 0 for an interactive call (FLEET_SSH_TTY=1: tmx goto <host>@<server>, a tmux attach on the
# worker). _fh_stdin -> 0 when a call passes its stdin through: FLEET_SSH_STDIN=1, or an interactive one.
_fh_tty() { [ "${FLEET_SSH_TTY:-0}" = 1 ]; }
_fh_stdin() { [ "${FLEET_SSH_STDIN:-0}" = 1 ] || _fh_tty; }

# _fh_ssh <dest> [ssh options...] -- <command> [args...] -- the one ssh call to a worker. An
# interactive one (_fh_tty) gets a tty and the terminal's stdin.
# FLEET_SSH_DEADLINE (seconds; unset or 0 is none, and a tty call never has one) ends the whole call
# here: ConnectTimeout bounds the connect, banner and key exchange and ServerAlive a dead link, but
# hp-victus, out of memory, kept the link up while its command never returned, and held calls 2 to 50
# min (2026-12-10, ar-646); a caller's `timeout N` runs on the worker, where it never started. A call
# past the deadline reads as a host that did not answer (255). With FLEET_SSH_WEDGED_DIR, a directory
# one run owns (fleet-state.service's RuntimeDirectory, or fleet_ssh_bound's), that host is skipped by every later call in
# the run, so a wedged worker costs one deadline of wall time a run, not one a phase.
_fh_ssh() {
  local dest="$1" opts=() n=-n tty=-T lim=() wedged='' start rc=0 deadline=${FLEET_SSH_DEADLINE:-0}   # mechanism: 0 is no deadline; a unit (fleet-state.service) or a tool's fleet_ssh_bound sets one
  shift
  while [ $# -gt 0 ] && [ "$1" != -- ]; do opts+=("$1"); shift; done
  shift
  ! _fh_stdin || n=''
  if _fh_tty; then tty=-t; deadline=0; fi
  [[ $deadline =~ ^[0-9]+$ ]] || deadline=0
  if [ "$deadline" -gt 0 ]; then
    # --foreground: a FLEET_SSH_STDIN call from a terminal keeps it, and Ctrl-C still reaches ssh.
    lim=(timeout --foreground -k 5 "$deadline")
    wedged=$(_fh_wedge_mark "$dest")
    if [ -n "$wedged" ] && [ -e "$wedged" ]; then
      echo "fleet-hosts: $dest skipped: a call to it ran past ${deadline}s earlier in this run" >&2
      return 255
    fi
  fi
  start=${EPOCHREALTIME/./}
  # -T: a worker call never wants a tty; a `RequestTTY yes` in ssh_config otherwise puts a
  # "Pseudo-terminal will not be allocated" line into every call's output.
  # ServerAlive ends a link that went half-open mid-command (a laptop asleep) in about two timeouts.
  # LANG: a tmux client with no UTF-8 locale prints a -F format's tabs as `_`, so agent-panel parsed
  # no pane and the worker panel read razer-laptop as empty, and an attach draws every glyph as `_`.
  # shellcheck disable=SC2016 # $HOME, $PATH and $LANG are the remote shell's
  "${lim[@]}" ssh $n $tty -o BatchMode=yes -o ConnectTimeout="$FLEET_SSH_TIMEOUT" -o ServerAliveInterval="$FLEET_SSH_TIMEOUT" -o ServerAliveCountMax=2 "${opts[@]}" "$dest" \
    'PATH="$HOME/.local/bin:$PATH" LANG="${LANG:-C.UTF-8}" exec env' "$(_fh_identity "$1")$(_fh_sq "$@")" || rc=$?
  # timeout's 124 (137 after -k) is also what a worker's own `timeout`, or its OOM killer, exits with. No
  # call outlives the deadline without ours firing, so on a microsecond clock one at or past it is ours.
  if [ "$deadline" -gt 0 ] && { [ "$rc" -eq 124 ] || [ "$rc" -eq 137 ]; } &&
     [ $(( ${EPOCHREALTIME/./} - start )) -ge $(( deadline * 1000000 )) ]; then
    echo "fleet-hosts: $dest did not finish in ${deadline}s" >&2
    [ -z "$wedged" ] || { mkdir -p "$FLEET_SSH_WEDGED_DIR" && : > "$wedged"; } 2>/dev/null || :
    return 255
  fi
  return "$rc"
}

# fleet_ssh_bound <secs> -- give this process and every child a FLEET_SSH_DEADLINE of <secs> and a wedged
# dir of their own (_fh_ssh), each unless the caller set it, as fleet-state.service does. The dir goes at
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

# _fh_here <command> [args...] -- fleet_host_run's call on this machine, run as _fh_ssh runs it on a
# worker: ~/.local/bin first on PATH, a UTF-8 LANG when none is set, no stdin unless _fh_stdin, outside
# the caller's tmux client, and the caller's queue identity only for an agent-queue command (_fh_identity).
_fh_here() {
  local drop=(-u TMUX -u TMUX_PANE)   # a login over ssh is in no tmux client
  [ "${1##*/}" = agent-queue ] || drop+=(-u AGENT_QUEUE_ITEM -u CLAUDE_CODE_SESSION_ID)
  if _fh_stdin; then
    env "${drop[@]}" PATH="$HOME/.local/bin:$PATH" LANG="${LANG:-C.UTF-8}" "$@"
  else
    env "${drop[@]}" PATH="$HOME/.local/bin:$PATH" LANG="${LANG:-C.UTF-8}" "$@" </dev/null
  fi
}

# _fh_has_cmd <args...> -- rc 0 when the words name a command after any leading NAME=VALUE ones; rc 1 for
# none (env alone prints the environment), or an empty word or a - flag where the command should be.
_fh_has_cmd() {
  local a
  for a in "$@"; do
    case "$a" in
      *=*) continue ;;
      ''|-*) return 1 ;;
      *) return 0 ;;
    esac
  done
  return 1
}

# _fh_identity <command> -> the caller's queue identity as quoted env assignments, for an agent-queue
# command only, so a worker add files as this session's and its cancel is not refused as the human's
# (ar-5070). Any other command gets none: a forwarded AGENT_QUEUE_ITEM would make a hand
# `fleet-dispatch start` a dispatch pull, and a tmux server the call booted would keep the ids for
# every later window.
_fh_identity() {
  [ "${1##*/}" = agent-queue ] || return 0
  [ -z "${CLAUDE_CODE_SESSION_ID:-}" ] || _fh_sq "CLAUDE_CODE_SESSION_ID=$CLAUDE_CODE_SESSION_ID"
  [ -z "${AGENT_QUEUE_ITEM:-}" ] || _fh_sq "AGENT_QUEUE_ITEM=$AGENT_QUEUE_ITEM"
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

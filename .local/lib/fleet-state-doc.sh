# shellcheck shell=bash
# fleet-state-doc.sh - reading the fleet state document (~/.local/state/fleet/state.json), for
# fleet-sessions (its views), fleet-bench (sample) and fleet-shepherd (state_refresh), so none disagrees about
# when it is stale. Its one writer is fleet-state.service (`fleet-sessions tick`): its timer each minute, its
# path unit on an ask change, and a reader's start (state_refresh).

# STATE_FILE: the document itself, FLEET_STATE_FILE for a test or a second view; the one spelling of its path.
STATE_FILE="${FLEET_STATE_FILE:-${XDG_STATE_HOME:-$HOME/.local/state}/fleet/state.json}"

# state_stale_secs: FLEET_STATE_STALE_SECS from .config/fleet-sessions/state.conf, the one home of
# how old the state document may be (hub-core home.rs includes the same file). No default here: a
# conf without the number prints the fault and -1, which no age is under, so the document reads stale.
state_stale_secs() {
  local conf v
  conf="${FLEET_STATE_CONF:-$(dirname "$(realpath "${BASH_SOURCE[0]}")")/../../.config/fleet-sessions/state.conf}"
  v="$(sed -n '/^FLEET_STATE_STALE_SECS=/{s///p;q;}' "$conf" 2>/dev/null)"
  [[ "$v" =~ ^[0-9]+$ ]] || { echo "FLEET_STATE_STALE_SECS is not set to a number in $conf" >&2; v=-1; }
  printf '%s' "$v"
}

# fleet_state_rows <file> <now epoch>: the document's session rows, one a line. A document older than
# state_stale_secs, or none, prints why to stderr, names fleet-state.timer and fails with status 1, printing
# no row; any other status is a failed read of a fresh document (jq: 2 or 5). fleet-bench sample tells the two apart.
fleet_state_rows() {
  local f=$1 epoch age max
  max="$(state_stale_secs)"
  epoch="$(jq -r '.generated_epoch // empty' "$f" 2>/dev/null)"
  [[ "$epoch" =~ ^[0-9]+$ ]] || { echo "no state document at $f: check fleet-state.timer" >&2; return 1; }
  age=$(( $2 - epoch ))
  [ "$age" -le "$max" ] || { echo "the state document is $((age / 60))m old: check fleet-state.timer" >&2; return 1; }
  jq -c '.sessions[]?' "$f"
}

# state_refresh <file> [since epoch]: have the one writer refresh the document, then check it. It starts
# fleet-state.service (FLEET_STATE_REFRESH is one executable run in its place, for a test; its path may hold spaces), a start that joins a tick already
# running instead of a second pass beside it, and fails, saying why on stderr, when the document is then
# missing or older than state_stale_secs. With since, a document generated before it (a joined tick that
# began before the caller acted) gets one more start, and still before it fails. generated_epoch is whole
# seconds, so a caller passes the second after its act: a tick started in that same second may predate it. A machine without the
# fleet lease skips the unit (its ExecCondition) and reads the copy the holder's last tick pushed it.
# Why: the shepherd's own `--write` passes ran beside the minute tick at about 50 s of CPU each (ar-7540).
state_refresh() {
  local f=$1 since=${2:-0} max epoch try cmd
  cmd=(systemctl --user start fleet-state.service)
  [ -z "${FLEET_STATE_REFRESH:-}" ] || cmd=("$FLEET_STATE_REFRESH")
  max="$(state_stale_secs)"
  for try in 1 2; do
    "${cmd[@]}" || echo "state_refresh: ${cmd[*]} failed (start $try)" >&2
    epoch="$(jq -r '.generated_epoch // empty' "$f" 2>/dev/null)"
    [[ "$epoch" =~ ^[0-9]+$ ]] || { echo "state_refresh: no state document at $f: check fleet-state.service" >&2; return 1; }
    [ $(( $(date +%s) - epoch )) -le "$max" ] ||
      { echo "state_refresh: the state document is $(( ($(date +%s) - epoch) / 60 ))m old: check fleet-state.service" >&2; return 1; }
    [ "$epoch" -lt "$since" ] || return 0
  done
  echo "state_refresh: the state document still predates $since after two starts: check fleet-state.service" >&2
  return 1
}

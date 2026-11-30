# shellcheck shell=bash
# fleet-state-doc.sh - reading the fleet state document (~/.local/state/fleet/state.json), for
# fleet-sessions (its views) and fleet-bench (sample), so the two cannot disagree about when it is stale.
# Its writer is `fleet-sessions --write`: fleet-state.timer each minute, and the shepherd's passes.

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
# state_stale_secs, or none, prints why to stderr, names fleet-state.timer and fails, printing no row.
fleet_state_rows() {
  local f=$1 epoch age max
  max="$(state_stale_secs)"
  epoch="$(jq -r '.generated_epoch // empty' "$f" 2>/dev/null)"
  [[ "$epoch" =~ ^[0-9]+$ ]] || { echo "no state document at $f: check fleet-state.timer" >&2; return 1; }
  age=$(( $2 - epoch ))
  [ "$age" -le "$max" ] || { echo "the state document is $((age / 60))m old: check fleet-state.timer" >&2; return 1; }
  jq -c '.sessions[]?' "$f"
}

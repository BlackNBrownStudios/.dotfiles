# shellcheck shell=bash
# dispatch-conf.sh - the one reading of fleet-dispatch.conf, so every tool agrees on what a key holds:
# fleet-dispatch's dispatch_conf_load sets its keys from dispatch_conf_pairs, and fleet-bench reads a switch with
# dispatch_conf_value. The off list is the project pages' #dispatch/off tags (dispatch_switches, dispatch_switches_off),
# which fleet-dispatch, agentctl-release-cut and fleet-bench read; dispatch_off_project is the one match on it.

# dispatch_conf_pairs <conf> -> one KEY=VALUE line per bare DISPATCH_* line of <conf>, in file order, its quotes
# taken off; a line with a trailing comment sets nothing. Nothing when <conf> cannot be read.
dispatch_conf_pairs() {
  sed -n "s/^\(DISPATCH_[A-Z0-9_]*\)=[\"']\{0,1\}\([^\"']*\)[\"']\{0,1\}[[:space:]]*$/\1=\2/p" "$1" 2>/dev/null
}

# dispatch_conf_value <conf> <key> -> the value <conf> gives <key>, its first line as dispatch_conf_load keeps
# the first; exit 1 when no line sets it
dispatch_conf_value() {
  dispatch_conf_pairs "$1" | awk -v k="$2" 'index($0, k "=") == 1 { print substr($0, length(k) + 2); f = 1; exit } END { exit !f }'
}

# dispatch_switches -- the project pages' tags as `notes projects --switches` prints them (`<project> <field>
# <value>`, tab separated, sorted, a line two profiles share once; DISPATCH_SWITCHES_CMD for a test). A failed read is rc 1, never an empty
# list: the off projects would then all dispatch, or be cut.
dispatch_switches() {
  local out cmd="${DISPATCH_SWITCHES_CMD:-notes projects --switches}"
  # The test seam is one command (a path may hold a space); the default is the word list.
  if [ -n "${DISPATCH_SWITCHES_CMD:-}" ]; then out=$("$DISPATCH_SWITCHES_CMD"); else out=$(notes projects --switches); fi || {
    printf '%s failed, so which projects are off is unknown (the tags #dispatch/off and #dispatch/share/<percent> on their pages)\n' "$cmd" >&2
    return 1
  }
  sort -u <<<"$out"
}

# dispatch_switches_off -> the DISPATCH_OFF_PROJECTS value (space-separated names) from dispatch_switches lines on stdin
dispatch_switches_off() {
  awk -F'\t' '$2 == "dispatch" && $3 == "off" { printf "%s%s", s, $1; s = " " }'
}

# dispatch_off_list -> the DISPATCH_OFF_PROJECTS value: the environment's when it is set (a test, a hand override),
# else the pages' #dispatch/off tags; rc 1 when dispatch_switches cannot read them. agentctl-release-cut and
# fleet-bench's off watches (watch_off, the PR classes) read the list through this.
dispatch_off_list() {
  local sw
  [ -z "${DISPATCH_OFF_PROJECTS+x}" ] || { printf '%s\n' "$DISPATCH_OFF_PROJECTS"; return 0; }
  sw=$(dispatch_switches) || return 1
  dispatch_switches_off <<<"$sw"
}

# dispatch_off_project <list> <project> -> exit 0 when <project> is on <list>, a DISPATCH_OFF_PROJECTS value
# (space-separated names); fleet-dispatch's off_project and agentctl-release-cut both match with this
dispatch_off_project() {
  [[ " $1 " == *" $2 "* ]]
}

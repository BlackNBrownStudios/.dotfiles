# shellcheck shell=bash
# dispatch-conf.sh - the one reading of fleet-dispatch.conf, so every tool agrees on what a key holds:
# fleet-dispatch's dispatch_conf_load sets its keys from dispatch_conf_pairs, and fleet-bench reads a switch with
# dispatch_conf_value; both see a live `dispatch.*` setting ahead of the conf line. The off list is the project
# pages' #dispatch/off tags (dispatch_switches, dispatch_switches_off), which fleet-dispatch, agentctl-release-cut and fleet-bench read; dispatch_off_project is the one match on it.
# The backfill list is the #dispatch/backfill tags (dispatch_switches_backfill): fleet-dispatch alone reads it, and takes those rows only when no other board has one that qualifies.
# The core list is the #dispatch/core tags (dispatch_switches_core): fleet-dispatch alone reads it, and starts only the core rows of those projects (row_off_set, and core_gate_set for an item already queued). agentctl-release-cut and fleet-bench read the off list alone, so a core project counts as on for both.

# shellcheck source=settings.sh
. "$(dirname "$(readlink -f "${BASH_SOURCE[0]}")")/settings.sh"   # settings_overrides, settings_conf_name: the live dispatch.* layer

# dispatch_conf_pairs <conf> -> one KEY=VALUE line per live dispatch.* override (`settings set dispatch.<NAME>`,
# .local/src/docs/settings.md), then one per bare DISPATCH_* line of <conf>, in file order, its quotes taken off;
# a line with a trailing comment sets nothing. A reader keeps the first line of a key, so an override beats
# the conf line, and the conf stays the default. Exit 1, naming the row, on a malformed override (or an
# unreadable registry): the override layer unread would run the conf's numbers as if none were set.
dispatch_conf_pairs() {
  local ov k v
  ov=$(settings_overrides dispatch) || return 1
  while IFS=$'\t' read -r k v; do
    [ -z "$k" ] || printf '%s=%s\n' "$(settings_conf_name "$k")" "$v"
  done <<<"$ov"
  sed -n "s/^\(DISPATCH_[A-Z0-9_]*\)=[\"']\{0,1\}\([^\"']*\)[\"']\{0,1\}[[:space:]]*$/\1=\2/p" "$1" 2>/dev/null
  return 0
}

# dispatch_conf_value <conf> <key> -> the value in force for <key>: its override, else <conf>'s first line, as
# dispatch_conf_load keeps the first; exit 1 when nothing sets it or the override layer cannot be read
dispatch_conf_value() {
  local pairs
  pairs=$(dispatch_conf_pairs "$1") || return 1
  printf '%s\n' "$pairs" | awk -v k="$2" 'index($0, k "=") == 1 { print substr($0, length(k) + 2); f = 1; exit } END { exit !f }'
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

# dispatch_switches_backfill -> the DISPATCH_BACKFILL_PROJECTS value (space-separated names) from dispatch_switches lines on stdin
dispatch_switches_backfill() {
  awk -F'\t' '$2 == "dispatch" && $3 == "backfill" { printf "%s%s", s, $1; s = " " }'
}

# dispatch_switches_core -> the DISPATCH_CORE_PROJECTS value (space-separated names) from dispatch_switches lines on stdin
dispatch_switches_core() {
  awk -F'\t' '$2 == "dispatch" && $3 == "core" { printf "%s%s", s, $1; s = " " }'
}

# dispatch_off_list -> the DISPATCH_OFF_PROJECTS value: the environment's when it is set (a test, a hand override),
# else the pages' #dispatch/off tags; rc 1 when dispatch_switches cannot read them. agentctl-release-cut and
# fleet-bench's off watches (reds.sh reds_watch, the PR classes) read the list through this.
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

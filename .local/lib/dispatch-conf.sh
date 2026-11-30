# shellcheck shell=bash
# dispatch-conf.sh - the one reading of fleet-dispatch.conf, so every tool agrees on what a key holds:
# fleet-dispatch's dispatch_conf_load sets its keys from dispatch_conf_pairs, and fleet-bench and
# agentctl-release-cut read a switch with dispatch_conf_value; dispatch_off_project is the one match on the off list.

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

# dispatch_off_project <list> <project> -> exit 0 when <project> is on <list>, a DISPATCH_OFF_PROJECTS value
# (space-separated names); fleet-dispatch's off_project and agentctl-release-cut both match with this
dispatch_off_project() {
  [[ " $1 " == *" $2 "* ]]
}

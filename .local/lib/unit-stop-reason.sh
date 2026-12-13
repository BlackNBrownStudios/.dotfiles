# shellcheck shell=bash
# unit-stop-reason.sh -- why a planner stopped or restarted a user unit, left for the unit's own stop hook.
# A planner (dotfiles-autopull restart_stale, fleet-lease follow) writes one line to the unit's file just
# before its systemctl call; the unit's ExecStopPost reads it and removes it (agent-web-exit stop). A stop
# with no file is one nobody planned: a crash, an OOM kill, a kill by hand.
#
# The file lives in the machine's runtime dir, not the synced store: the planner and the unit run on one
# host, the file lives for seconds, and a reboot (which stops every unit unplanned) clears it.
# UNIT_STOP_REASON_DIR overrides the directory.

UNIT_STOP_REASON_DIR="${UNIT_STOP_REASON_DIR:-${XDG_RUNTIME_DIR:-${TMPDIR:-/tmp}}/unit-stop-reason}"

# stop_reason_file <unit> -> the path of that unit's reason file.
stop_reason_file() { printf '%s/%s\n' "$UNIT_STOP_REASON_DIR" "$1"; }

# note_stop_reason <unit> <reason>: write the reason. Never fails the caller: a planner still stops the unit.
note_stop_reason() {
  mkdir -p "$UNIT_STOP_REASON_DIR" 2>/dev/null && printf '%s\n' "$2" >"$(stop_reason_file "$1")" 2>/dev/null
  return 0
}

# drop_stop_reason <unit>: remove the reason after a systemctl call that failed, so the next unplanned stop
# is not read as this planned one.
drop_stop_reason() { rm -f "$(stop_reason_file "$1")"; }

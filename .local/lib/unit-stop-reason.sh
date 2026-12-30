# shellcheck shell=bash
# unit-stop-reason.sh -- why a planner stopped or restarted a user unit, left for the unit's own stop hook.
# A planner (agent-core autopull restart, fleet-lease follow; both write through fleet/src/stop_reason.rs) writes one line to the unit's file just
# before its systemctl call; the unit's ExecStopPost reads it and removes it (agent-web-exit stop). A stop
# with no file is one nobody planned: a crash, an OOM kill, a kill by hand.
#
# The file lives in the user's runtime dir, not the synced store: the planner and the unit run on one host,
# and a reboot (which stops every unit unplanned) clears it. A unit with no stop hook keeps its last file
# until then; a reader drops one older than its stop window unread (agent-web-exit REASON_SECS).
# The dir is /run/user/<uid> when XDG_RUNTIME_DIR is unset (cron, ssh), so a planner and a unit always meet,
# never a shared /tmp. UNIT_STOP_REASON_DIR overrides the directory.

UNIT_STOP_REASON_DIR="${UNIT_STOP_REASON_DIR:-${XDG_RUNTIME_DIR:-/run/user/$(id -u)}/unit-stop-reason}"

# stop_reason_file <unit> -> the path of that unit's reason file.
stop_reason_file() { printf '%s/%s\n' "$UNIT_STOP_REASON_DIR" "$1"; }
# Rust or bash: Bash: glue, a sourced helper over outside programs, paths or conf text, with no store logic | carried by: stays | system: sessions

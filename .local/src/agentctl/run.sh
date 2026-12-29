# shellcheck shell=bash
# agentctl run lock and the OnFailure= handler's check. Sourced by .local/bin/agentctl, which defines
# STATE_DIR and the `report` lifecycles (start, stop, missed) that call these.

# _run_lock NAME: hold the runner's run lock until this process exits. `start` and `missed` both
# take it, so a Restart= start cannot seed its run while the last run's handler is finishing it.
# A wait past 10s goes on unlocked: start runs in ExecStartPost, inside the manager's 15s start timeout.
_run_lock() {
    local fd
    mkdir -p "$STATE_DIR/$1" 2>/dev/null || return 0
    exec {fd}>>"$STATE_DIR/$1/run.lock" 2>/dev/null || return 0
    flock -w 10 "$fd" 2>/dev/null || true
}

# _missed_run NAME: true when the OnFailure= handler should finish NAME's run. systemd-oomd kills the
# whole cgroup, ExecStopPost with it, so the stop report never ran and the run stayed PENDING with no
# ledger line (razer briefing 2026-12-12, ar-9313). The handler acts only while the run file still
# names the failed invocation: after a stop that ran, or once a restart started the next run, it does not.
_missed_run() {
    local inv=""
    _run_lock "$1"
    read -r _ inv _ 2>/dev/null < "$STATE_DIR/$1/run" || return 1
    [ -n "${MONITOR_INVOCATION_ID:-}" ] && [ "$inv" = "$MONITOR_INVOCATION_ID" ]
}
# Rust or bash: Bash: glue, runs outside programs or our tools as programs, with no store logic | carried by: stays | system: dispatch

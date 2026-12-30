# shellcheck shell=bash
# agentctl run lock, the OnFailure= handler's check, a run's stop mark and runner_busy. Sourced by .local/bin/agentctl, which defines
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

# _stop_args NAME: the stop report's end of a run's arguments (cmd_start --): the next start writes its own, and a
# skipped one's must not linger. A run started with them is a queued job item's, so its end frees the runner for the
# next job: job_freed (cmd_report's) makes the report wake a kick once the stop is written; a skip ran nothing (ar-12166).
# Then it marks this invocation stopped: past here the unit only reads deactivating until the hook exits (runner_busy).
_stop_args() {
    [ "${SERVICE_RESULT:-}" = exec-condition ] || [ ! -e "$STATE_DIR/$1/args" ] || job_freed=1
    rm -f "$STATE_DIR/$1/args"
    [ -z "${INVOCATION_ID:-}" ] || printf '%s\n' "$INVOCATION_ID" > "$STATE_DIR/$1/stopped" 2>/dev/null || true
}

# runner_busy NAME -> rc 0 while a run of NAME is in flight: active, starting, reloading, or stopping before its stop
# report has run. A unit still deactivating once its stop report wrote this invocation's mark (_report_stop) is free:
# its arguments are gone, and systemd queues a start behind the stop. The wake that report sends starts the next job
# then, which a read of deactivating as busy left to the 15-minute pass (ar-12166 /code-review high).
runner_busy() {
    case "$(unit_state "$1")" in
        active | activating | reloading) return 0 ;;
        deactivating)
            local inv; inv=$(systemd_show "agentctl@${1}.service" InvocationID)
            [ -z "$inv" ] || [ "$(cat "$STATE_DIR/$1/stopped" 2>/dev/null)" != "$inv" ] ;;
        *) return 1 ;;
    esac
}
# Rust or bash: Bash: glue, runs outside programs or our tools as programs, with no store logic | carried by: stays | system: dispatch

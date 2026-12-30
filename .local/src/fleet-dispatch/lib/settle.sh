# shellcheck shell=bash
# fleet-dispatch lib/settle.sh: the reap's bash entry (cmd_reap); the reap itself is fleet src/dispatch/reaploop.rs.
# Function definitions only; the entry point sources it (docs/architecture.md "Fleet code").

# cmd_reap -- `fleet-dispatch reap`: the native reap (reaploop.rs cmd_reap), one at a time under $DIR/.reap, waiting
# up to REAP_WAIT_S for one already running. It settles each item whose session is gone, closes rows, jobs and PRs
# with their proof, and reconciles plans and epics. The steps it timed join PASS_TIMES.
cmd_reap() {
  local m="$DIR/reap-marks.$BASHPID" rc=0 prof=''
  fleet_hosts >/dev/null; run_types_ok && prof=ok
  (walk_env; export PROJECT_MAP_FILE
   with_roster dispatch_store reap --marks "$m" --wait "$REAP_WAIT_S" --watch-wait "$REAP_WATCH_WAIT_S" \
     --orphan-hours "$DISPATCH_ORPHAN_HOURS" --row-hours "$DISPATCH_ORPHAN_ROW_HOURS" --scratch "${SCRATCH:-}" \
     --profiles "$prof" --run-types "$DISPATCH_RUN_TYPES" --harnesses "$HARNESSES" --proc "$DISPATCH_PROC" \
     --parked "$PARKED_DIR" --panes "$PANES" --grace "$DISPATCH_REAP_GRACE" --confirm "$DISPATCH_REAP_CONFIRM" \
     --me "${FLEET_HOST:-}" --max "$MAX_LOAD" --settle-min "$WAKE_SETTLE_MIN" --loadavg "$DISPATCH_LOADAVG" \
     --proc-stat "$DISPATCH_PROC_STAT" --cpus "$DISPATCH_CPUS_ALLOWED" --samples "$DISPATCH_CPU_SAMPLES" \
     --ingest "$NOTES_INGEST" </dev/null) || rc=$?
  [ ! -s "$m" ] || { PASS_TIMES+="${PASS_TIMES:+, }$(<"$m")"; PASS_MARK=$SECONDS; }
  rm -f "$m"
  return "$rc"
}
# Rust or bash: Rust, `src/dispatch/` | carried by: ar-8105 (P31) | system: dispatch

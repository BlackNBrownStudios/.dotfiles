# shellcheck shell=bash
# fleet-dispatch lib/trainee.sh: The trainee rung's shell side: the lanes.yaml trainee block (trainee_load), the store wrapper its ops run under, and the ladder gates a direct run shares with a trainee run (direct_why, ladder_open_why). The row gate and the reject verb are fleet src/dispatch/trainee_{gate,verbs}.rs; the normal route offers trainee pairs (routing.rs), and every run's PR opens by direct-land (direct.rs).
# Function definitions only; the entry point sources it (docs/architecture.md "Fleet code").

# trainee_load -- the trainee block of lanes.yaml (`model-lane trainee`) in TRAINEE_CONF, read once in
# this shell so the store ops that read TRAINEE_CONF reuse it; {} (no trainee lane) when it cannot be read.
trainee_load() {
  [ -z "${TRAINEE_CONF:-}" ] || return 0
  TRAINEE_CONF=$(model-lane trainee 2>/dev/null) && jq -e 'type == "object"' <<<"$TRAINEE_CONF" >/dev/null 2>&1 || TRAINEE_CONF='{}'
}

# route_store <store op> [args] -- an op of the harness route, the ladder gates, a launch, a lease or a placement (fleet
# src/dispatch: routing.rs, source_gate.rs, gateway.rs, claude_start.rs, lease.rs, grants.rs, place.rs, mem.rs, route.rs,
# hostrows.rs) under the settings and the pass's room reads it goes by (the start's settings default in Rust,
# dispatch_constants.rs, so none is exported here). The exports
# stay in the subshell. trainee_store is the same for an op that reads the trainee block (TRAINEE_CONF), which
# trainee_load reads in this shell first.
route_store() {
  (export DISPATCH_KINDS DISPATCH_CLEANUP_PROJECTS DISPATCH_CLEANUP_NOT DISPATCH_PROJECT_MAP PROJECT_MAP_FILE \
     DISPATCH_RUN_TYPES DISPATCH_SANDBOX_PROFILE DISPATCH_SANDBOX_GH_TOKEN_FILE FLEET_DISPATCH_STATE SCRATCH PICK_SHARE \
     ACCT_ROWS ACCT_RC ACCT_DIR GATEWAY_DOWN TRAINEE_CONF \
     FLEET_HOST FLEET_HOSTS_GROUP FLEET_HOSTS_JSON FLEET_SSH_WEDGED_DIR FLEET_SSH_DEADLINE MAX_LOAD WAKE_SETTLE_MIN \
     DISPATCH_HOST_MEM_MIN_PCT DISPATCH_SLICE_BURST_MIB DISPATCH_YOUNG_SESSION_MIB ALERTS_WATCH TRIAGE_WATCH_STATE \
     LANE_CACHE DISPATCH_HARNESSES="$HARNESSES" DISPATCH_LANE_RUNS="$LANE_RUNS" DISPATCH_AGY_RUNS="$AGY_RUNS" \
     DISPATCH_CODEX_SESSIONS="$CODEX_SESSIONS" BENCH_MATRIX="$MATRIX"
   dispatch_store "$@")
}
trainee_store() { trainee_load; route_store "$@"; }

# direct_why <item json> <harness> <model> <verdict> -> why the pair cannot run the item directly, rc 1, or nothing
# (`store direct-why`, source_gate.rs); its diff lands on CI with no review (the direct-land verb, direct.rs).
direct_why() { trainee_store direct-why --verdict "${4:-null}" -- "$2" "$3" <<<"$1"; }

# ladder_counts <harness> -> the rows a ladder run took on the harness (trainee: or direct:) whose run has
# ended and that wait, in review or on an ask, to be landed or sent back; rc 1 when the queue is unreadable.
# A waiting diff spends nothing on its source, so it holds no live slot (trainee-steady-queue P1); the live
# ones are the source's (claude-acct room --source).
ladder_counts() {
  shared_read active-queue active_items | dispatch_store ladder-counts --harness "$1"
}

# ladder_open_why <harness> -> why the harness takes no more ladder rows, rc 1, or nothing (`store ladder-open`, source_gate.rs).
ladder_open_why() { trainee_store ladder-open "$1"; }
# Rust or bash: Rust, `src/dispatch/`; its ladder verbs went in hamster P220, the ladder gates it shares with a direct run moved here to go with it | carried by: ar-8101 (P27), hamster P225 | system: dispatch

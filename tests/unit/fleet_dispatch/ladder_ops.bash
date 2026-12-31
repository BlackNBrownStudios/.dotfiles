# shellcheck shell=bash
# The ladder store ops a pass reads, called as the deleted lib/trainee.sh wrappers called them (P238c).
# direct_why <item json> <harness> <model> [verdict json] -> why a direct run of the item on harness:model is refused, rc 1, or nothing (source_gate.rs).
direct_why() { trainee_load; route_store direct-why --verdict "${4:-null}" -- "$2" "$3" <<<"$1"; }
# ladder_open_why <harness> -> why the harness takes no more ladder rows, rc 1, or nothing (source_gate.rs).
ladder_open_why() { trainee_load; route_store ladder-open "$1"; }
# ladder_counts <harness> -> the ladder rows on the harness whose run ended and that wait to land (ladder.rs).
ladder_counts() { dispatch_store active-items --scratch "${SCRATCH:-}" | dispatch_store ladder-counts --harness "$1"; }
# trainee_queued_pick <harness> <item json lines>, trainee_board_pick <harness> <row json lines> [refused file] (trainee_pool.rs).
trainee_queued_pick() { trainee_load; route_store trainee-queued-pick --harness "$1" <<<"$2"; }
trainee_board_pick() { trainee_load; route_store trainee-board-pick --harness "$1" ${3:+--refused "$3"} <<<"$2"; }
# trainee_harnesses -> the trainee harnesses, least recently started first by LANE_RUNS (trainee.rs).
trainee_harnesses() { trainee_load; { cat "$LANE_RUNS" 2>/dev/null || :; } | dispatch_store trainee-harnesses --conf "$TRAINEE_CONF"; }
# provider_hold_scan -- the pass's scan of ended runs for a provider hold (provscan.rs).
provider_hold_scan() { end_store provider-hold-scan "$PROVIDER_ENDS" || :; }
# trainee_rows -> the open agent rows a trainee draws from, in rank order (trainee_pool.rs).
trainee_rows() {
  load_gates >&2
  (walk_env; export TRIAGE_SPENT_FILE TRIAGE_ROUTES
   printf '%s\x1d\x1d%s' "${GATES_OUT:-}" "${POOL_IDLE:-}" | dispatch_store trainee-rows --today "$DISPATCH_TODAY")
}

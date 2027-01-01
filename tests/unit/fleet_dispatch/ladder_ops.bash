# shellcheck shell=bash
# The ladder store ops a pass reads, called as the deleted lib/trainee.sh wrappers called them (P238c).
# ladder_open_why <harness> -> why the harness takes no more ladder rows, rc 1, or nothing (source_gate.rs).
ladder_open_why() { trainee_load; route_store ladder-open "$1"; }
# ladder_counts <harness> -> the ladder rows on the harness whose run ended and that wait to land (ladder.rs).
ladder_counts() { dispatch_store active-items --scratch "${SCRATCH:-}" | dispatch_store ladder-counts --harness "$1"; }
# provider_hold_scan -- the pass's scan of ended runs for a provider hold (provscan.rs).
provider_hold_scan() { end_store provider-hold-scan "$PROVIDER_ENDS" || :; }

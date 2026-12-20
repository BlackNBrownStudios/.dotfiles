# shellcheck shell=bash
# Sourced by fleet-bench: the rows behind the prio_default KPI, counted by fleet-bench store prio-defaults
# (src/fleet/src/bench/prio.rs, P194). Uses its bench_store, bench_read, with_reads, ingest_path,
# BENCH_BOARD_CMD, PRIO_SAMPLE and PRIO_PASS_GAP.

# prio_defaults [json|text|kv] -> the board's rows still at a default priority, as the counts (json), them for
# a human (text) or chain_counts' prio_default= (kv). json and text print nothing and rc 1 when the board feed
# or the lease holder's chain record cannot be read; kv prints prio_default=?.
prio_defaults() {
  [ -n "${BENCH_READ_CACHE:-}" ] || { with_reads prio_defaults "$@"; return; }
  bench_read $BENCH_BOARD_CMD 2>/dev/null | bench_store prio-defaults --form "${1:-json}" --ingest "$(ingest_path)" --gap "${PRIO_PASS_GAP:-3600}" --sample "$PRIO_SAMPLE" --tz "$(date +%z)"
}

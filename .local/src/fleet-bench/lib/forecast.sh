# shellcheck shell=bash
# fleet-bench lib/forecast.sh: the throughput subcommand (waits, flow, vs, forecast and epics are native: fleet/src/bench/forecast_verbs.rs, fleet/src/bench/native/epics_run.rs).
# Function definitions only; the entry point sources it (docs/architecture.md "Fleet code").

# The before and after any slot, hold or pace change has to state: load and idle are proxies, and the
# outcome is merges per hour and queue wait (dotfiles lessons, 2026-10-30).
cmd_throughput() {
  local from='' to='' snap='null' merges queue='' at=now
  while [ $# -gt 0 ]; do
    case "$1" in
      --from) from=$(throughput_epoch "${2:-}") || return 2; shift 2 ;;
      --to) to=$(throughput_epoch "${2:-}") || return 2; at=''; shift 2 ;;
      *) say "usage: fleet-bench throughput [--from T] [--to T]"; return 2 ;;
    esac
  done
  [ -n "$to" ] || to=$(now)
  [ -n "$from" ] || from=$((to - 7200))
  [ "$to" -gt "$from" ] || { say "--to must be after --from"; return 2; }
  snap=$(prom_snapshot "$to") || snap='null'
  merges=$(merge_rows "$to" "$from")
  # The exporter's own quantiles over the jobs finished in 24h, GitHub's runners' as pool github-hosted (POOL_HOSTED); a fixture has none.
  [ -n "${BENCH_PROM_TSV:-}" ] || queue=$(prom_q "label_replace(github_job_queue_seconds, $POOL_HOSTED)" "$to")
  # Merges and the snapshot grow with the window and the fleet, so they go by file, never an argument (128 KB each).
  # A host with no run ledger (no playground runs there) has its runs unread, never zero failed runs.
  local ledger=missing
  [ -f "$BENCH_RUNS_TSV" ] && [ -r "$BENCH_RUNS_TSV" ] && ledger=read
  bench_store throughput-text --from "$from" --to "$to" --at "$at" --snap <(printf '%s\n' "$snap") \
    --merges <(printf '%s\n' "$merges") --queue <(printf '%s\n' "$queue") --runs <(runs_between "$from" "$to") --ledger "$ledger"
}

# throughput --check [--to T] -> one line on the queue items that closed ok (not jobs) in the 24h to T (now), rc 1
# under finished_items_day_min in KPI_THRESHOLDS, rc 2 when the done items or that bound are unreadable: the probe of
# the Sentinel watch fleet-throughput. The count and the bar are the binary's (`fleet-bench store finished`,
# .local/src/fleet/src/bench/finished.rs). Start failures page through queue-starved (fleet-dispatch starts_failing);
# this reads what finishes. Why: finished items fell 604 -> 290 -> 84 a day over 2026-12-12..14 and nothing paged for 42h (ar-10067).
# The day directories go by finish day, so two days back covers the 24h in any zone.
throughput_check() {
  local to items
  case "$#:${1:-}" in 0:) to=$(now) ;; 2:--to) to=$(throughput_epoch "$2") || return 2 ;; *) say "usage: fleet-bench throughput --check [--to T]"; return 2 ;; esac
  items=$(bench_read $BENCH_DONE_ITEMS_CMD --keys finished,mode,status --since "$(date -d "@$((to - 2 * 86400))" +%F)" 2>/dev/null) || { echo "unreadable: the agent queue's done items (agent-queue list --state done)"; return 2; }
  bench_store finished --now "$to" --limits <(kpi_limits) --items <(printf '%s\n' "$items")
}

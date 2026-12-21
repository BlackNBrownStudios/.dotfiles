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

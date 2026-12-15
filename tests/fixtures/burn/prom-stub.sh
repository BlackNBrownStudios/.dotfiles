# shellcheck shell=bash
# Both metrics stores for the burn fixture: s1 billed $4 and h1 $1 in the window, nothing before it,
# no fits, no gateway. Prometheus's history starts a week ago (PROM_FROM moves it), so the fixture's
# 2026-01-01 window reads VictoriaMetrics. A test takes one store down by redefining vm_q or prom_q.
# Tests point PROM_LIB here.
_bills() {
  local r='[]'
  case "$1" in
    *offset*) ;;
    *agentctl_runner*) r='[{"metric":{"session_id":"s1","model":"claude-opus-5-5"},"value":[0,"4"]},{"metric":{"session_id":"h1","model":"claude-opus-5-5"},"value":[0,"1"]}]' ;;
  esac
  printf '{"status":"success","data":{"result":%s}}' "$r"
}
vm_q() { _bills "$@"; }
prom_q() {
  case "$1" in
    *prometheus_tsdb_lowest_timestamp_seconds*)
      printf '{"status":"success","data":{"result":[{"metric":{},"value":[0,"%s"]}]}}' "${PROM_FROM:-$(($(date +%s) - 7 * 86400))}" ;;
    *) _bills "$@" ;;
  esac
}

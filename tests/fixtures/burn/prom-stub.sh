# shellcheck shell=bash
# Both metrics stores for the burn fixture: s1 billed $4 and h1 $1 in the window, nothing before it,
# no fits, no gateway. Prometheus's history starts a week ago, so the fixture's 2026-01-01 window
# reads VictoriaMetrics. Tests point PROM_LIB here.
vm_q() {
  local r='[]'
  case "$1" in
    *offset*) ;;
    *agentctl_runner*) r='[{"metric":{"session_id":"s1","model":"claude-opus-5-5"},"value":[0,"4"]},{"metric":{"session_id":"h1","model":"claude-opus-5-5"},"value":[0,"1"]}]' ;;
  esac
  printf '{"status":"success","data":{"result":%s}}' "$r"
}
prom_q() {
  case "$1" in
    *prometheus_tsdb_lowest_timestamp_seconds*)
      printf '{"status":"success","data":{"result":[{"metric":{},"value":[0,"%s"]}]}}' "${PROM_FROM:-$(($(date +%s) - 7 * 86400))}" ;;
    *) vm_q "$@" ;;
  esac
}

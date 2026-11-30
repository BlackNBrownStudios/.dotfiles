# shellcheck shell=bash
# chain-check.sh - a chain-<key> watch probe's verdict and evidence: chain_check grades `fleet-bench chain --check`,
# and chain_held adds the line a KPI past its bound carries when the dispatch conf switched off the step that
# clears it. Sourced by fleet-bench (its kpi_past); split out because fleet-bench is at its file cap (shape-grow).

# shellcheck source=../../lib/dispatch-conf.sh
. "$(dirname "${BASH_SOURCE[0]}")/../../lib/dispatch-conf.sh"   # dispatch_conf_value
: "${BENCH_DISPATCH_CONF:=${DISPATCH_CONF:-$HOME/.config/agentctl/agents/fleet-dispatch.conf}}"

# chain_held <chain json> -> one line for each KPI past its bound while the dispatch conf switches off the step
# that clears it, so the evidence names a switch the human holds, not a link that broke: plans_unqueued while
# DISPATCH_PLAN_RECONCILE is anything but 1, the test reconcile_plans makes (ar-6523, red three times while
# reconcile_plans was off for ar-6672). Nothing when the conf cannot be read or does not set the key.
chain_held() {
  local v
  jq -e '.plans_unqueued.status == "past"' <<<"$1" >/dev/null 2>&1 || return 0
  v=$(dispatch_conf_value "$BENCH_DISPATCH_CONF" DISPATCH_PLAN_RECONCILE) && [ "$v" != 1 ] || return 0
  echo "plans_unqueued: reconcile_plans is off (DISPATCH_PLAN_RECONCILE=$v in ${BENCH_DISPATCH_CONF##*/}), so nothing files these plans; turning it back on is the human's call"
}

# chain_check <json> <counts> -> kpi_past, then an `unreadable:` line naming each bounded KPI of
# <json> that <counts> holds no reading of (`<key>=?`, or no `<key>=` line), exit 2: a KPI that
# could not be counted is not one under its bound, and Sentinel reads the line as UNKNOWN (ar-5413).
# A KPI past its bound still exits 1 first. A share over nothing (`<key>=-`) is null in <json> too,
# but read, so it is no unreadable one.
chain_check() {
  local unread
  kpi_past "$1" || { chain_held "$1"; return 1; }
  unread=$(jq -r --arg c "$2" '($c | split("\n") | map(select(test("^[a-z0-9_]+=") and (endswith("=?") | not)) | sub("=.*"; ""))) as $read
    | [to_entries[] | select(.value.bound != null and (.key | IN($read[]) | not)) | .key] | join(" ")' <<<"$1") || unread='?'
  [ -z "$unread" ] || { echo "unreadable: $unread could not be counted"; return 2; }
}

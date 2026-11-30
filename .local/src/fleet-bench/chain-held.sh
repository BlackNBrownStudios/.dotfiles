# shellcheck shell=bash
# chain-held.sh - chain_held: the line a chain KPI's watch evidence carries when the KPI is past its bound because
# the dispatch conf switched off the step that clears it. Sourced by fleet-bench; split out because fleet-bench
# is at its file cap (shape-grow).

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

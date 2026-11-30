# shellcheck shell=bash
# chain-plans.sh - the two plan KPIs of `fleet-bench chain`, counted by chain_plans. Sourced by fleet-bench, whose bench_read and
# BENCH_BOARD_CMD it uses, with plan-phases.sh's readers; split out because fleet-bench is at its file cap (shape-grow).

# chain_plans -> plans_unqueued: the orphans with an open phase that no open row or filing record carries
# (plan_carried), so the count is what reconcile_plans could not file, not the plans it already put on the
# board (ar-6523). An orphan returned for its loose rows alone (a `loose` field, no open phase) is not one:
# plan_rows_loose counts those rows until reconcile_plans gives each a phase. plan_rows_loose: the rows
# plans_loose finds, over every approved plan, a plan with a session too
chain_plans() {
  local orphans rows c n=0 loose plan
  # no orphan needs no board: 0 stands even when the board cannot be read
  if orphans=$(plans_orphaned) && orphans=$(jq -c 'select(has("loose") | not)' <<<"$orphans") \
    && { [ -z "$orphans" ] || rows=$(plan_board_rows "$(bench_read $BENCH_BOARD_CMD 2>/dev/null)" 2>/dev/null); }; then
    while IFS= read -r c; do
      [ -n "$c" ] || continue
      plan=$(jq -r .plan <<<"$c")
      plan_carried "$plan" "$rows" || n=$((n + 1))
    done <<<"$orphans"
    echo "plans_unqueued=$n"
  else echo "plans_unqueued=?"; fi
  if loose=$(plans_loose 2>/dev/null); then echo "plan_rows_loose=$(jq -s 'map(.row) | unique | length' <<<"$loose")"
  else echo "plan_rows_loose=?"; fi
}

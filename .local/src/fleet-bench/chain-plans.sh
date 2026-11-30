# shellcheck shell=bash
# chain-plans.sh - the two plan KPIs of `fleet-bench chain`: chain_plans counts them, chain_capped names under the
# table the boards whose daily cap holds plans out of the count. Sourced by fleet-bench, whose bench_read and
# BENCH_BOARD_CMD it uses, with plan-phases.sh's readers; split out because fleet-bench is at its file cap (shape-grow).

# chain_plans -> plans_unqueued: the orphans with an open phase that no open row or filing record carries
# (plan_carried), so the count is what reconcile_plans could not file, not the plans it already put on the
# board (ar-6523). An orphan returned for its loose rows alone (a `loose` field, no open phase) is not one:
# plan_rows_loose counts those rows until reconcile_plans gives each a phase. Nor is a plan of a project whose
# board's daily cap refused its phases today (plans_capped_today): the cap holding it is the human's, and
# reconcile_plans files it the next day (ask bUy5KI); chain_capped names those boards. plan_rows_loose: the rows
# plans_loose finds, over every approved plan, a plan with a session too
chain_plans() {
  local orphans rows c n=0 loose plan project p
  local -A capped=()
  while IFS= read -r p; do capped[$p]=1; done < <(plans_capped_today)
  # no orphan needs no board: 0 stands even when the board cannot be read
  if orphans=$(plans_orphaned) && orphans=$(jq -c 'select(has("loose") | not)' <<<"$orphans") \
    && { [ -z "$orphans" ] || rows=$(plan_board_rows "$(bench_read $BENCH_BOARD_CMD 2>/dev/null)" 2>/dev/null); }; then
    while IFS= read -r c; do
      [ -n "$c" ] || continue
      plan=$(jq -r .plan <<<"$c"); project=$(jq -r .project <<<"$c")
      [ -z "${capped[$project]-}" ] && ! plan_carried "$plan" "$rows" && n=$((n + 1))
    done <<<"$orphans"
    echo "plans_unqueued=$n"
  else echo "plans_unqueued=?"; fi
  if loose=$(plans_loose 2>/dev/null); then echo "plan_rows_loose=$(jq -s 'map(.row) | unique | length' <<<"$loose")"
  else echo "plan_rows_loose=?"; fi
}

# chain_capped -> one line under the chain table naming each board whose daily cap refused a plan's phases today,
# whose plans chain_plans leaves out of plans_unqueued; nothing when no cap refused one today.
chain_capped() {
  local capped
  capped=$(plans_capped_today | paste -sd, - | sed 's/,/, /g')
  [ -z "$capped" ] || echo "plans_unqueued: leaves out the plans of $capped: the board's daily cap (intake_daily_cap) refused their phases today, so reconcile_plans files them tomorrow"
}

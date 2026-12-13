# shellcheck shell=bash
# chain-plans.sh - the two plan KPIs of `fleet-bench chain`, counted by chain_plans, and the line under the chain table
# naming the old plans plans_unqueued counts. Sourced by fleet-bench, whose bench_read and BENCH_BOARD_CMD it uses, with
# plan-phases.sh's readers; split out because fleet-bench is at its file cap (shape-grow).

: "${BENCH_DISPATCH_CONF:=${DISPATCH_CONF:-$HOME/.config/agentctl/agents/fleet-dispatch.conf}}"   # reap_grace (lib/chain.sh) reads it; set here, where the entry point loads it with the chain

# plans_unfiled -> `<old|-><TAB><plan>` for each orphan with an open phase that no open row or filing record carries
# (plan_carried): old when it was approved before PLAN_CUTOVER_EPOCH, which reconcile_plans never files (only a hand
# `agent-queue add --plan` does), else `-`, a plan reconcile could have filed and did not. An orphan returned for its
# loose rows alone (a `loose` field, no open phase) is not one: plan_rows_loose counts those rows. rc 1 when the plans
# or, with an orphan, the board cannot be read.
plans_unfiled() {
  local orphans rows plan epoch
  orphans=$(plans_orphaned) && orphans=$(jq -r 'select(has("loose") | not) | "\(.epoch // 0 | floor)\t\(.plan)"' <<<"$orphans") || return 1
  [ -n "$orphans" ] || return 0
  rows=$(plan_board_rows "$(bench_read $BENCH_BOARD_CMD 2>/dev/null)" 2>/dev/null) || return 1
  while IFS=$'\t' read -r epoch plan; do
    plan_carried "$plan" "$rows" && continue
    if (( epoch < PLAN_CUTOVER_EPOCH )); then printf 'old\t%s\n' "$plan"; else printf -- '-\t%s\n' "$plan"; fi
  done <<<"$orphans"
}

# chain_plans -> plans_unqueued: every plans_unfiled line, an old plan too, so a plan nothing carries shows red until it
# is filed or its phases are dropped (merry-wondering-gizmo P9; until then a plan reconcile_plans held on purpose was left out).
# plan_rows_loose: the rows plans_loose finds, over every plan approved since PLAN_CUTOVER_EPOCH, a plan with a session too
chain_plans() {
  local unfiled loose
  if unfiled=$(plans_unfiled); then awk 'NF { n++ } END { print "plans_unqueued=" n + 0 }' <<<"$unfiled"
  else echo "plans_unqueued=?"; fi
  if loose=$(plans_loose 2>/dev/null); then echo "plan_rows_loose=$(jq -s 'map(.row) | unique | length' <<<"$loose")"
  else echo "plan_rows_loose=?"; fi
}

# plans_old_note -> one line under the chain table naming up to 8 of the plans plans_unqueued counts that were approved
# before the cutover, which wait on the human's pick (the plan's "never auto-filed": its 11-30 run filed 53 phases at
# once, ar-7060); nothing when there is none or the plans cannot be read
plans_old_note() {
  local unfiled
  unfiled=$(plans_unfiled 2>/dev/null) || return 0
  awk -F'\t' -v d="$(date -d "@$PLAN_CUTOVER_EPOCH" +%F)" '
    $1 == "old" { b = $2; sub(/.*\//, "", b); p[++n] = b }
    END {
      if (!n) exit
      for (i = 1; i <= n && i <= 8; i++) s = s (i > 1 ? ", " : "") p[i]
      print "plans_unqueued: " n " plans approved before " d " wait on the human, who files each (agent-queue add --plan) or drops its phases (- [-]); an agent files none: " s (n > 8 ? ", " n - 8 " more" : "")
    }' <<<"$unfiled"
}

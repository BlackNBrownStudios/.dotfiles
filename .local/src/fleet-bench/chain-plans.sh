# shellcheck shell=bash
# chain-plans.sh - the two plan KPIs of `fleet-bench chain`, counted by chain_plans, and the line under the chain table
# naming the plans plans_unqueued leaves out. Sourced by fleet-bench, whose bench_read and BENCH_BOARD_CMD it uses, with
# plan-phases.sh's readers and dispatch-conf.sh's dispatch_conf_value; split out because fleet-bench is at its file cap (shape-grow).

: "${BENCH_DISPATCH_CONF:=${DISPATCH_CONF:-$HOME/.config/agentctl/agents/fleet-dispatch.conf}}"   # orphan_grace reads it too

# plans_reconcile_off -> the DISPATCH_PLAN_RECONCILE value that switches reconcile_plans off (anything but 1, the test
# reconcile_plans makes); rc 1 when it is on, or the conf cannot be read or does not set it
plans_reconcile_off() {
  local v
  v=$(dispatch_conf_value "$BENCH_DISPATCH_CONF" DISPATCH_PLAN_RECONCILE) && [ "$v" != 1 ] && printf '%s' "$v"
}

# plans_unfiled -> `<held><TAB><plan>` for each orphan with an open phase that no open row or filing record carries
# (plan_carried): held is `off` while reconcile_plans is switched off, `day` or `big` when its last pass today left the
# plan for another day (plan_held_today), else `-`, a plan reconcile could have filed and did not. An orphan returned
# for its loose rows alone (a `loose` field, no open phase) is not one: plan_rows_loose counts those rows. rc 1 when
# the plans or, with an orphan, the board cannot be read.
plans_unfiled() {
  local orphans rows plan why off=
  orphans=$(plans_orphaned) && orphans=$(jq -r 'select(has("loose") | not) | .plan' <<<"$orphans") || return 1
  [ -n "$orphans" ] || return 0
  rows=$(plan_board_rows "$(bench_read $BENCH_BOARD_CMD 2>/dev/null)" 2>/dev/null) || return 1
  plans_reconcile_off >/dev/null && off=1
  while IFS= read -r plan; do
    plan_carried "$plan" "$rows" && continue
    if [ -n "$off" ]; then why=off; else why=$(plan_held_today "$plan") || why=-; fi
    printf '%s\t%s\n' "$why" "$plan"
  done <<<"$orphans"
}

# chain_plans -> plans_unqueued: the plans_unfiled lines no hold of reconcile_plans explains, so the count is what
# reconcile could have filed and did not (ar-6523): a plan it holds on purpose, switched off or left for another day,
# is the human's intake choice working, not a broken link (ask 1cH4iv), and plans_held_note names those.
# plan_rows_loose: the rows plans_loose finds, over every approved plan, a plan with a session too
chain_plans() {
  local unfiled loose
  if unfiled=$(plans_unfiled); then awk -F'\t' '$1 == "-" { n++ } END { print "plans_unqueued=" n + 0 }' <<<"$unfiled"
  else echo "plans_unqueued=?"; fi
  if loose=$(plans_loose 2>/dev/null); then echo "plan_rows_loose=$(jq -s 'map(.row) | unique | length' <<<"$loose")"
  else echo "plan_rows_loose=?"; fi
}

# plans_held_note -> one line under the chain table per hold of reconcile_plans that plans_unqueued leaves plans out
# for, naming up to 8 plans; nothing when none is held or the plans cannot be read
plans_held_note() {
  local unfiled
  unfiled=$(plans_unfiled 2>/dev/null) || return 0
  awk -F'\t' -v v="$(plans_reconcile_off)" -v conf="${BENCH_DISPATCH_CONF##*/}" '
    function few(k,   s, i) { for (i = 1; i <= n[k] && i <= 8; i++) s = s (i > 1 ? ", " : "") p[k, i]; return s (n[k] > 8 ? ", " n[k] - 8 " more" : "") }
    NF && $1 != "-" { b = $2; sub(/.*\//, "", b); p[$1, ++n[$1]] = b }
    END {
      if (n["off"]) print "plans_unqueued: leaves out " n["off"] " plans while reconcile_plans is off (DISPATCH_PLAN_RECONCILE=" v " in " conf "); turning it back on is the human'"'"'s call: " few("off")
      if (n["day"]) print "plans_unqueued: leaves out " n["day"] " plans reconcile_plans left for another day (DISPATCH_PLAN_RECONCILE_DAY): " few("day")
      if (n["big"]) print "plans_unqueued: leaves out " n["big"] " plans with more open phases than a whole DISPATCH_PLAN_RECONCILE_DAY, which file only by hand (agent-queue add --plan): " few("big")
    }' <<<"$unfiled"
}

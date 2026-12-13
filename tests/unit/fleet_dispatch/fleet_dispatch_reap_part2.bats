#!/usr/bin/env bats
# A part of fleet_dispatch_reap.bats (see its header), split so each part fits one pool shard, under tests/shard.sh's SHARD_POOL_SECONDS (ar-9351).
# shard-seconds: 74 (main run 49034096808's per-test JUnit times for these tests; tests/shard.sh reads it until main's table lists this file)
load 'common'
load 'fleet_dispatch_reap'


@test "unpark: a preempt ledger is resumed when the free units fit it beside the urgent item that waits (ar-3467)" {
  # l1 parked: h1 and h2 hold 4 of 6 units, so 2 are free, one for l1 and one for the light urgent item.
  # The negative control, units that fit only the urgent item, is the test above: l2 stays parked.
  five_of_six_units
  park_stub
  ledger game-agent-l1 preempt
  agent-queue add --project game --slug now-one --priority urgent "now one" >/dev/null
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  assert_success
  assert_called 'claude-acct unpark game-agent-l1'
  [ -n "$(qitem running now-one)" ] || fail "the urgent item did not start in the unit l1 left it"
}

@test "unpark: a heavy urgent item keeps both free units, so a preempt ledger stays parked (ar-3467)" {
  five_of_six_units
  park_stub
  ledger game-agent-l1 preempt
  agent-queue add --project game --slug big-one --priority urgent --weight heavy "big one" >/dev/null
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  assert_success
  assert_not_called 'claude-acct unpark'
  [ -n "$(qitem running big-one)" ] || fail "the heavy urgent item did not start in the 2 free units"
}

@test "unpark: an urgent item this machine's load holds keeps no run units, so a preempt ledger is resumed (ar-3467)" {
  # The same 5 of 6 units as "waits while an urgent item is runnable" above, which keeps l2 parked
  # (the negative control): here load holds the urgent item, so it could not take l2's unit.
  six_of_six_units
  ledger game-agent-l2 preempt
  echo "$(( $(nproc) * 2 )).00 1 1 1/1 1" > "$DISPATCH_LOADAVG"
  agent-queue add --project game --slug now-one --priority urgent "now one" >/dev/null
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  assert_success
  assert_output --partial 'unpark keeps no run units for urgent now-one: '
  assert_called 'claude-acct unpark game-agent-l2'
  [ -n "$(qitem queued now-one)" ] || fail "the urgent item started past the load hold"
}

@test "reap queues an approved plan whose session is gone as its phase items, chained by after:, and files it once" {
  # A plan's phases are the queue's from any caller (agent-queue pull_ok): they need no board row (ar-3628 P3).
  unset AGENT_CALLER_FAKE
  stub agent-ask 'echo other-session'
  approved_plan orphan gone-session
  run reconcile_plans
  assert_success
  assert_equal "$(agent-queue list --json --state queued | jq -r '.slug + " " + (.after // "")' | paste -sd,)" 'orphan-p2 ,orphan-p3 orphan-p2'
  grep -q 'filed orphan.md to run its open phases' "$FLEET_DISPATCH_JOURNAL"
  rm -f "$FLEET_DISPATCH_DIR/plans-filed"
  # held with nothing filed (its epic: new proposal waits): not marked filed, so the next pass tries again (ar-5605)
  stub agent-queue 'case "$1" in add) echo "agent-queue: x.md waits on its epic: new proposal in inbox-triage; nothing filed" >&2; exit 5 ;; esac; exit 0'
  run reconcile_plans
  assert_success
  [ ! -e "$FLEET_DISPATCH_DIR/plans-filed" ] || fail "a plan whose add filed nothing is marked filed"
  grep -q 'left orphan.md for next pass: .*nothing filed' "$FLEET_DISPATCH_JOURNAL"
  # a checklist agent-queue refuses, on a project with no board: nothing to file it on, so it is said and not marked
  stub agent-queue 'case "$1" in add) echo "agent-queue: --plan x.md: could not read its Phases checklist: no ## Phases" >&2; exit 1 ;; esac; exit 0'
  run reconcile_plans
  assert_output --partial 'could not file the phases of'
  [ ! -e "$FLEET_DISPATCH_DIR/plans-filed" ] || fail "a refused plan with no fix row is marked filed"
  # with a board, the refusal files one fix(plan) row and marks the plan filed, so the next pass does not retry it (ar-5605)
  jq -n '{trackers: {game: {lab: "game"}}, paths: {}}' > "$DISPATCH_PROJECT_MAP"
  run reconcile_plans
  assert_success
  grep -q "notes ptask game --agent add --why fault fix(plan): orphan: agent-queue refuses its Phases checklist (no  Phases); fix it, then agent-queue add --plan $SANDBOX/orphan.md" "$NOTES_FIXTURE/calls.log"
  grep -qxF "$SANDBOX/orphan.md"$'\t'"2,3" "$FLEET_DISPATCH_DIR/plans-filed"
  rm "$FLEET_DISPATCH_DIR/plans-filed"
  # with a board, agent-queue files each phase as its row (agent_queue_*.bats) and exits 5: filed once, then never again
  stub agent-queue 'case "$1" in add) echo "add $*" >> "$NOTES_FIXTURE/aq-adds"; echo "held orphan-p2 -> game:gm-1"; exit 5 ;; esac; exit 0'
  run reconcile_plans
  assert_success
  grep -q 'filed orphan.md to run its open phases' "$FLEET_DISPATCH_JOURNAL"
  run reconcile_plans
  assert_equal "$(wc -l < "$NOTES_FIXTURE/aq-adds")" 1
  grep -q -- "--plan $SANDBOX/orphan.md --project game --from auto:plans" "$NOTES_FIXTURE/aq-adds"
}

@test "reap files a plan a done item ran one phase of: that item carries none of its open phases (ar-4900)" {
  plan_reconcile_fixture
  # a done item named the plan (the skip that held 84 of 115 orphans on 2026-11-26)
  stub agent-queue 'case "$1 $*" in
*"--state done"*) echo "{\"plan\":\"$HOME/.claude/plans/orphan.md\"}" ;;
add*) echo "add $*" >> "$NOTES_FIXTURE/aq-adds"; echo "held orphan-p2 -> game:gm-1"; exit 5 ;;
esac; exit 0'
  run reconcile_plans
  assert_success
  assert_equal "$(adds)" 1
}

@test "reap files no plan an open row carries; an epic row that names it carries nothing (ar-4900)" {
  plan_reconcile_fixture '[{"type": "feat", "raw": "- [ ] feat(x): orphan P2: two #after/gm-0", "details": []}]'
  run reconcile_plans
  assert_success
  assert_equal "$(adds)" 0
  # named only in a detail line, as agent-queue's phase rows name their plan
  plan_reconcile_fixture '[{"type": "chore", "raw": "- [ ] chore(x): two", "details": ["Phase 2 of the plan /p/orphan.md: two"]}]'
  run reconcile_plans
  assert_equal "$(adds)" 0
  # NEGATIVE CONTROLS: an epic row points at the plan, a longer slug is another plan, and the slug as a
  # plain word or a directory names no plan file
  plan_reconcile_fixture '[{"type": "epic", "raw": "- [ ] epic(x): outcome #plan/orphan", "details": []},
    {"type": "feat", "raw": "- [ ] feat(x): orphan-two P1", "details": ["Phase 1 of the plan /p/orphan-two.md: one"]},
    {"type": "fix", "raw": "- [ ] fix(x): orphan handling", "details": ["see /x/orphan/y and orphan.mdx"]}]'
  run reconcile_plans
  assert_success
  assert_equal "$(adds)" 1
}

@test "reap files nothing for an open row of the epic of a plan whose phases all landed: it is the epic's own row, a phase for it was a twin (ar-6541)" {
  loose_plan
  loose_row ar-91 ar-9 'fix(x): the epic row #normal'
  local before; before="$(cat "$SANDBOX/orphan.md")"
  run reconcile_plans
  assert_success
  assert_equal "$(adds)" 0
  assert_equal "$(cat "$SANDBOX/orphan.md")" "$before"
  run plan_open_loose_rows "$SANDBOX/orphan.md"
  assert_success
  assert_output ''
  # NEGATIVE CONTROL: a plan still working a phase owns the found work under its epic
  printf -- '- [ ] P3 three\n' >> "$SANDBOX/orphan.md"
  run plan_open_loose_rows "$SANDBOX/orphan.md"
  assert_output 'ar-91'
}

@test "reap files nothing for a row a phase or rows: takes, a closed row, another epic's row, or a phase row of the plan (P3 negative controls)" {
  loose_plan '- [x] P1 one\n- [x] P2 close out ar-91 (takes ar-91)'
  loose_row ar-91 ar-9 'fix(x): taken by a phase'
  loose_row ar-92 ar-9 'fix(x): closed' done
  loose_row ar-93 ar-8 'fix(x): another epic'
  loose_row ar-94 ar-9 'fix(x): the chain row of a phase' open '["Phase 2 of the plan /p/orphan.md: two"]'
  loose_row ar-95 ar-9 'check(epics): verify ar-9 the epic'
  loose_row ar-96 ar-9 'fix(x): taken by rows:'
  sed -i 's/^epic: ar-9$/epic: ar-9\nrows: ar-96/' "$SANDBOX/orphan.md"
  local before; before="$(cat "$SANDBOX/orphan.md")"
  run reconcile_plans
  assert_success
  assert_equal "$(adds)" 0
  assert_equal "$(cat "$SANDBOX/orphan.md")" "$before"
  printf -- '- [ ] P3 three\n' >> "$SANDBOX/orphan.md"   # the epic's rows are claimed only while a phase is open
  run plan_open_loose_rows "$SANDBOX/orphan.md"
  assert_success
  assert_output ''
  # the control: with ar-91 no longer taken the same plan has one loose row
  sed -i 's/ (takes ar-91)//' "$SANDBOX/orphan.md"
  run plan_open_loose_rows "$SANDBOX/orphan.md"
  assert_output 'ar-91'
}

@test "a row the plan's item filed, named by #from/<item> in the chain event log, is as loose as an #of/ row (P3)" {
  loose_plan '- [x] P1 one' ''
  sed -i '/^epic:/d' "$SANDBOX/orphan.md"
  stub agent-queue 'case "$*" in
"list --json --state all") echo "{\"slug\":\"item-a\",\"plan\":\"$HOME/.claude/plans/orphan.md\",\"row\":\"ar-90\",\"task\":\"Phase 1 of the plan x\"}" ;;
add*) echo "add $*" >> "$NOTES_FIXTURE/aq-adds"; echo "held orphan-p2 -> game:gm-1"; exit 5 ;;
esac; exit 0'
  loose_row ar-90 '' 'feat(x): the row the item works'
  loose_row ar-92 '' 'fix(x): the item found this'
  loose_row ar-93 '' 'fix(x): nobody filed this'
  printf '%s\n' '{"action":"filed","lane":"agent","id":"ar-92","text":"#agent #from/item-a fix(x): the item found this #size/s"}' > "$NOTES_FIXTURE/log.jsonl"
  run reconcile_plans
  assert_success
  assert_equal "$(adds)" 1
  grep -qxF -- '- [ ] P2 close out ar-92: fix(x): the item found this (takes ar-92)' "$SANDBOX/orphan.md"
  assert_equal "$(grep -c 'close out' "$SANDBOX/orphan.md")" 1
  grep -q 'filed orphan.md a phase for each loose row (ar-92)' "$FLEET_DISPATCH_JOURNAL"
  # a second pass: the row is taken, the plan is carried by its filing record, nothing more is filed
  run reconcile_plans
  assert_equal "$(adds)" 1
  assert_equal "$(grep -c 'takes ar-92' "$SANDBOX/orphan.md")" 1
}

@test "an unreadable board or chain event log: plan_open_loose_rows fails and reconcile_plans files nothing (P3)" {
  loose_plan
  loose_row ar-91 ar-9 'fix(x): the loose one'
  local before; before="$(cat "$SANDBOX/orphan.md")"
  touch "$NOTES_FIXTURE/log.fail"
  run plan_open_loose_rows "$SANDBOX/orphan.md"
  assert_failure
  run reconcile_plans
  assert_success
  assert_equal "$(adds)" 0
  assert_equal "$(cat "$SANDBOX/orphan.md")" "$before"
  # the record reads again, the board does not
  rm "$NOTES_FIXTURE/log.fail"
  stub notes 'case "$1" in board) exit 1 ;; esac; exit 0'
  run plan_open_loose_rows "$SANDBOX/orphan.md"
  assert_failure
  run reconcile_plans
  assert_equal "$(adds)" 0
  assert_equal "$(cat "$SANDBOX/orphan.md")" "$before"
}

#!/usr/bin/env bats
# fleet-dispatch, reap: settling finished, lost and parked sessions by their PRs, plans, verify items and takeovers.
# One of the tests/unit/fleet_dispatch/*.bats files, split so CI shards can spread them;
# the fixtures and setup they share are in common.bash beside it.

load 'common'

@test "reap: a gone session with no PR but its report recorded closes its item ok, not failed" {
  project game beta "$SANDBOX/repos/game"
  agent-queue add --project game --slug d "research(game): which engine"
  stub wt 'echo "game-d"'
  cmd_start --item d >/dev/null
  agent-queue set d report="$SANDBOX/doc.md" ask=abc123
  run cmd_reap
  assert_success
  refute_output --partial 'failed queue item d'
  assert_equal "$(qfield "$(ls "$AGENT_QUEUE_DIR"/done/*/*-d.md)" status)" ok
}

@test "reap: a preempt marker past the rest window is pruned, a fresh one is kept (ar-3470)" {
  mkdir -p "$FLEET_DISPATCH_DIR/preempted"
  touch -d '-90 min' "$FLEET_DISPATCH_DIR/preempted/old"
  touch -d '-10 min' "$FLEET_DISPATCH_DIR/preempted/fresh"
  DISPATCH_PREEMPT_REST=60 run cmd_reap
  assert_success
  assert [ ! -e "$FLEET_DISPATCH_DIR/preempted/old" ]
  assert [ -e "$FLEET_DISPATCH_DIR/preempted/fresh" ]
}

@test "unpark: a preempt ledger is resumed when its units are free and no urgent item waits; a budget park is not" {
  five_of_six_units
  park_stub
  ledger game-agent-l1 preempt
  ledger game-agent-h1 park
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  assert_success
  assert_called 'claude-acct unpark game-agent-l1'
  assert_not_called 'claude-acct unpark game-agent-h1'
}

@test "unpark: a preempt ledger waits while an urgent item is runnable, or while its units are not free" {
  six_of_six_units
  ledger game-agent-l2 preempt
  agent-queue add --project game --slug now-one --priority urgent "now one" >/dev/null
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  assert_not_called 'claude-acct unpark'
  # l2's parked unit was free, so the urgent item started in it and waits no more
  [ -n "$(qitem running now-one)" ] || fail "the urgent item did not start"
  # l2 parked frees its unit, which a new runner session then took: 6 of 6 again
  started_item l3 lab:game-agent-l3 run area-l3
  echo game-agent-l3 >> "$NOTES_FIXTURE/tmux.sessions.lab"
  : > "$NOTES_FIXTURE/calls.log"
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  assert_not_called 'claude-acct unpark'
}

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

@test "reap files an approved plan whose session is gone as its phase rows, queues nothing, and files it once" {
  # dispatch's pass is not a pull: only the board fills the queue (agent-queue pull_ok)
  unset AGENT_QUEUE_PULL
  stub agent-ask 'echo other-session'
  approved_plan orphan gone-session
  # game has no board here: agent-queue files nothing and fails, so the plan is not marked filed
  run reconcile_plans
  assert_success
  assert_equal "$(agent-queue list --json --state queued | jq -r .slug)" ''
  assert_output --partial 'could not file the phases of'
  [ ! -e "$FLEET_DISPATCH_DIR/plans-filed" ] || fail "a plan nothing was filed for is marked filed"
  # held with nothing filed (its epic: new proposal waits): not marked filed, so the next pass tries again (ar-5605)
  stub agent-queue 'case "$1" in add) echo "agent-queue: x.md waits on its epic: new proposal in inbox-triage; nothing filed" >&2; exit 5 ;; esac; exit 0'
  run reconcile_plans
  assert_success
  [ ! -e "$FLEET_DISPATCH_DIR/plans-filed" ] || fail "a plan whose add filed nothing is marked filed"
  grep -q 'left orphan.md for next pass: .*nothing filed' "$FLEET_DISPATCH_DIR/log.md"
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
  grep -q 'filed orphan.md to run its open phases' "$FLEET_DISPATCH_DIR/log.md"
  run reconcile_plans
  assert_equal "$(wc -l < "$NOTES_FIXTURE/aq-adds")" 1
  grep -q -- "--plan $SANDBOX/orphan.md --project game --from auto:plans" "$NOTES_FIXTURE/aq-adds"
}

# plan_reconcile_fixture [rows json] -> an orphaned plan (phase 1 done, 2 and 3 open), a board feed of those rows,
# and an agent-queue whose add records its call and exits 5 with a held line, as a filed plan does.
plan_reconcile_fixture() {
  unset AGENT_QUEUE_PULL
  stub agent-ask 'echo other-session'
  approved_plan orphan gone-session
  jq -c '.[]' <<<"${1:-[]}" > "$NOTES_FIXTURE/board.rows"
  stub agent-queue 'case "$1" in add) echo "add $*" >> "$NOTES_FIXTURE/aq-adds"; echo "held orphan-p2 -> game:gm-1"; exit 5 ;; esac; exit 0'
}
adds() { [ -e "$NOTES_FIXTURE/aq-adds" ] && wc -l < "$NOTES_FIXTURE/aq-adds" || echo 0; }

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

# loose_plan [phases] [epic line] -- the fixture plan, every phase ticked (or the given checklist), with an `epic:` line;
# loose_row <id> <parent> <text> [state] [details json] -- an agent-lane board row, as `notes board --json` gives it
# (a readable, empty ingest record comes with the first row)
loose_plan() {
  plan_reconcile_fixture
  printf '# Plan\n\nepic: %s\n\n## Phases\n\n%b\n' "${2:-ar-9}" "${1:-- [x] P1 one\n- [x] P2 two}" > "$SANDBOX/orphan.md"
  : > "$NOTES_FIXTURE/log.jsonl"
}
loose_row() {
  jq -cn --arg i "$1" --arg p "$2" --arg t "$3" --arg s "${4:-open}" --argjson d "${5:-[]}" \
    '{project: "game", lane: "agent", id: $i, state: $s, type: "fix", parent: $p, text: $t, tags: [], details: $d}' >> "$NOTES_FIXTURE/board.rows"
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

@test "a row the plan's item filed, named by #from/<item> in the ingest record, is as loose as an #of/ row (P3)" {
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
  grep -q 'filed orphan.md a phase for each loose row (ar-92)' "$FLEET_DISPATCH_DIR/log.md"
  # a second pass: the row is taken, the plan is carried by its filing record, nothing more is filed
  run reconcile_plans
  assert_equal "$(adds)" 1
  assert_equal "$(grep -c 'takes ar-92' "$SANDBOX/orphan.md")" 1
}

@test "an unreadable board or ingest record: plan_open_loose_rows fails and reconcile_plans files nothing (P3)" {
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

@test "a loose-row failure leaves a plan with an open phase filed as before; its filing is not held by it (P3)" {
  plan_reconcile_fixture
  touch "$NOTES_FIXTURE/log.fail"
  run reconcile_plans
  assert_success
  assert_equal "$(adds)" 1
}

@test "reap files a plan again only when a phase it did not file is open; an old bare record holds it (ar-4900)" {
  plan_reconcile_fixture
  run reconcile_plans
  run reconcile_plans
  # its rows went (done or dropped) with the same phases open: not filed again
  assert_equal "$(adds)" 1
  # phase 2 landed and the human dropped phase 3's row: 3 was filed once, so it stays dropped
  sed -i 's/^- \[ \] two/- [x] two/' "$SANDBOX/orphan.md"
  run reconcile_plans
  assert_equal "$(adds)" 1
  # a phase added since the filing is open and carried by nothing: filed again, once
  printf -- '- [ ] four\n' >> "$SANDBOX/orphan.md"
  run reconcile_plans
  run reconcile_plans
  assert_equal "$(adds)" 2
  grep -qxF "$SANDBOX/orphan.md"$'\t'"3,4" "$FLEET_DISPATCH_DIR/plans-filed"
  # a record written before ar-4900 names the plan alone: it covers whatever is open
  printf '%s\n' "$HOME/.claude-x/plans/orphan.md" > "$FLEET_DISPATCH_DIR/plans-filed"
  printf -- '- [ ] five\n' >> "$SANDBOX/orphan.md"
  run reconcile_plans
  assert_equal "$(adds)" 2
}

@test "reap records a plan whose open phases all landed unticked, so it is not retried each pass (ar-6523)" {
  plan_reconcile_fixture
  stub agent-queue 'case "$1" in add) echo "add $*" >> "$NOTES_FIXTURE/aq-adds"; echo "agent-queue: every phase of x.md already landed; tick its boxes (nothing was added)" >&2; exit 4 ;; esac; exit 0'
  run reconcile_plans
  assert_success
  refute_output --partial 'could not file the phases of'
  grep -q 'left orphan.md: its open phases (2,3) already landed on items; tick its boxes' "$FLEET_DISPATCH_DIR/log.md"
  grep -qxF "$SANDBOX/orphan.md"$'\t'"2,3" "$FLEET_DISPATCH_DIR/plans-filed"
  run reconcile_plans
  assert_equal "$(adds)" 1
}

@test "a board whose daily cap refused a plan takes none of that project's plans before the next local day (ar-4900)" {
  plan_reconcile_fixture
  approved_plan second gone-too
  stub agent-queue 'case "$1" in add) echo "add $*" >> "$NOTES_FIXTURE/aq-adds"; echo "agent-queue: queued 0 of 2 items from x.md; the board'"'"'s daily cap refused x-p2" >&2; exit 6 ;; esac; exit 0'
  run reconcile_plans
  assert_success
  # the first refusal ends the project's day: the second plan is not tried, nothing is said or marked filed
  assert_equal "$(adds)" 1
  refute_output --partial 'could not file the phases of'
  grep -q "left orphan.md and game's other plans for tomorrow: its board's daily cap is spent (agent-queue: queued 0 of 2" "$FLEET_DISPATCH_DIR/log.md"
  grep -qxF "game"$'\t'"$(date +%F)" "$FLEET_DISPATCH_DIR/plans-capped"
  [ ! -e "$FLEET_DISPATCH_DIR/plans-filed" ] || fail "a capped plan is marked filed"
  run reconcile_plans
  assert_equal "$(adds)" 1
  # a mark from an earlier day holds nothing: the plan is tried again, and the file keeps only today's line
  printf 'game\t2026-01-01\n' > "$FLEET_DISPATCH_DIR/plans-capped"
  run reconcile_plans
  assert_equal "$(adds)" 2
  assert_equal "$(cat "$FLEET_DISPATCH_DIR/plans-capped")" "game"$'\t'"$(date +%F)"
}

@test "a loose row's phase the daily cap refused stays written, and its project is left for the day (ar-4900)" {
  loose_plan '- [x] P1 one' ''
  sed -i '/^epic:/d' "$SANDBOX/orphan.md"
  stub agent-queue 'case "$*" in
"list --json --state all") echo "{\"slug\":\"item-a\",\"plan\":\"$HOME/.claude/plans/orphan.md\",\"row\":\"ar-90\",\"task\":\"Phase 1 of the plan x\"}" ;;
add*) echo "add $*" >> "$NOTES_FIXTURE/aq-adds"; echo "agent-queue: queued 0 of 1 items from x.md; the board'"'"'s daily cap refused x-p2" >&2; exit 6 ;;
esac; exit 0'
  loose_row ar-90 '' 'feat(x): the row the item works'
  loose_row ar-92 '' 'fix(x): the item found this'
  printf '%s\n' '{"action":"filed","lane":"agent","id":"ar-92","text":"#agent #from/item-a fix(x): the item found this #size/s"}' > "$NOTES_FIXTURE/log.jsonl"
  run reconcile_plans
  assert_success
  assert_equal "$(adds)" 1
  grep -qxF -- '- [ ] P2 close out ar-92: fix(x): the item found this (takes ar-92)' "$SANDBOX/orphan.md"
  grep -qxF "game"$'\t'"$(date +%F)" "$FLEET_DISPATCH_DIR/plans-capped"
  [ ! -e "$FLEET_DISPATCH_DIR/plans-filed" ] || fail "a capped loose phase is marked filed"
  refute_output --partial 'filing them left for next pass'
  # the same day: no add, and the written phase is not appended twice
  run reconcile_plans
  assert_equal "$(adds)" 1
  assert_equal "$(grep -c 'close out' "$SANDBOX/orphan.md")" 1
}

@test "plans_orphaned keys a plan by its file name: one approved from two account dirs is one line (ar-6523)" {
  stub agent-ask 'echo other-session'
  stub agent-queue 'true'
  approved_plan orphan gone-session
  jq -nc --arg p "$HOME/.claude-x/plans/orphan.md" --argjson e "$(( $(date +%s) + 1 ))" \
    '{epoch: $e, plan: $p, project: "game", session: "new-session", cwd: "/x"}' >> "$PLAN_LEDGER"
  mkdir -p "$HOME/.claude-x/plans"; ln -s "$SANDBOX/orphan.md" "$HOME/.claude-x/plans/orphan.md"
  run plans_orphaned
  assert_success
  assert_equal "$(grep -c . <<<"$output")" 1
  assert_equal "$(jq -r .plan <<<"$output")" "$HOME/.claude-x/plans/orphan.md"
  # the older approval's session still runs: it holds the plan, whichever approval is newer
  stub agent-ask 'echo gone-session'
  run plans_orphaned
  assert_success
  assert_equal "$output" ''
}

# 2026-11-29: one find a reap reads every transcript written inside PLAN_QUIET_MIN, where one a plan ran 106 times (ar-6530).
@test "plans_orphaned skips a plan whose session wrote its transcript inside PLAN_QUIET_MIN, and reports it once the transcript is older" {
  stub agent-ask 'echo other-session'
  stub agent-queue 'true'
  approved_plan orphan quiet-session
  mkdir -p "$HOME/.claude-x/projects/p"
  touch "$HOME/.claude-x/projects/p/quiet-session.jsonl"
  PLAN_QUIET_MIN=30 run plans_orphaned
  assert_success; assert_output ''
  touch -d '-2 hours' "$HOME/.claude-x/projects/p/quiet-session.jsonl"
  PLAN_QUIET_MIN=30 run plans_orphaned
  assert_success
  assert_equal "$(jq -r .session <<<"$output")" quiet-session
}

@test "reap files nothing when the board cannot be read (ar-4900)" {
  plan_reconcile_fixture
  stub notes 'exit 1'
  run reconcile_plans
  assert_success
  stub notes 'exit 0'
  run reconcile_plans
  stub notes 'echo "{\"today\": \"\"}"'
  run reconcile_plans
  assert_equal "$(adds)" 0
  # NEGATIVE CONTROL: an empty board that reads carries nothing, so the plan is filed
  stub notes 'echo "{\"rows\": []}"'
  run reconcile_plans
  assert_equal "$(adds)" 1
}

@test "reap queues nothing for a live session, a recent transcript, a finished plan or a plan an item names" {
  stub agent-ask 'echo live-session'
  approved_plan live live-session
  approved_plan fresh fresh-session
  mkdir -p "$HOME/.claude-x/projects/p"; : > "$HOME/.claude-x/projects/p/fresh-session.jsonl"
  approved_plan finished gone-session '- [x] one\n- [-] two'
  approved_plan none gone-session 'no checklist here'
  approved_plan named gone-session
  agent-queue add --project game --from shepherd --slug peer "carry on with $SANDBOX/named.md" >/dev/null
  run reconcile_plans
  assert_success
  assert_equal "$(agent-queue list --json --state queued | jq -r .slug)" peer
}

@test "reap reads a queue too big for one argument: plans_orphaned finds the orphan and honours an item that names a plan" {
  stub agent-ask 'echo other-session'
  approved_plan orphan gone-session
  approved_plan named gone-session
  # 600 items of about 1 KB each: past MAX_ARG_STRLEN (128 KB), so --argjson would fail with E2BIG
  stub agent-queue 'pad=$(head -c 1000 /dev/zero | tr "\0" x)
for i in $(seq 600); do printf "{\"slug\":\"i%s\",\"task\":\"%s\"}\n" "$i" "$pad"; done
printf "{\"slug\":\"last\",\"task\":\"carry on with %s/named.md\"}\n" "'"$SANDBOX"'"'
  run plans_orphaned
  assert_success
  assert_equal "$(jq -r .plan <<<"$output")" "$SANDBOX/orphan.md"
}

@test "plans_orphaned skips a superseded plan: its open phases are another plan's now" {
  stub agent-ask 'echo other-session'
  stub agent-queue 'true'
  approved_plan orphan gone-session
  approved_plan gone gone-session
  sed -i '1a\\nSuperseded by #42' "$SANDBOX/gone.md"
  run plans_orphaned
  assert_success
  assert_equal "$(jq -r .plan <<<"$output")" "$SANDBOX/orphan.md"
}

@test "reap acts on nothing when it cannot read the sessions, or when reconcile is off" {
  approved_plan orphan gone-session
  stub agent-ask 'exit 1'
  run reconcile_plans
  assert_equal "$(agent-queue list --json --state queued | jq -r .slug)" ''
  stub agent-ask 'echo other-session'
  DISPATCH_PLAN_RECONCILE=0 run reconcile_plans
  assert_equal "$(agent-queue list --json --state queued | jq -r .slug)" ''
}

@test "reap queues a plan once: a phase that failed or was cancelled does not come back" {
  stub agent-ask 'echo other-session'
  approved_plan orphan gone-session '- [x] one\n- [ ] two (independent)\n- [ ] three (independent)'
  reconcile_plans
  agent-queue cancel orphan-p3 >/dev/null
  agent-queue cancel orphan-p2 >/dev/null
  run reconcile_plans
  assert_success
  assert_equal "$(agent-queue list --json --state queued | jq -r .slug)" ''
}

# epics_fixture <json> -- what `notes projects --stats --json` prints (the notes stub reads it).
epics_fixture() { printf '%s\n' "$1" > "$NOTES_FIXTURE/stats.json"; }

@test "reap queues one verify item per epic whose leaves have all landed, once per landing round" {
  project game beta "$SANDBOX/repos/game"
  jq '.trackers.game += {code: "gm", lab: "bnb"}' "$DISPATCH_PROJECT_MAP" >"$SANDBOX/map.new" && mv "$SANDBOX/map.new" "$DISPATCH_PROJECT_MAP"
  epics_fixture '[{"name": "game", "profile": "bnb", "epics": [
      {"id": "gm-5", "title": "ranked matches", "system": "ui", "open": 0, "done": 3},
      {"id": "gm-6", "title": "still building", "system": "ui", "open": 1, "done": 2},
      {"id": "gm-7", "title": "childless", "system": "", "open": 0, "done": 0},
      {"id": "gm-4", "title": "ui to standard", "system": "ui", "open": 0, "done": 5, "standing": true},
      {"id": "gm-9", "title": "shared login", "system": "ui", "open": 0, "done": 2}]},
    {"name": "game", "profile": "work", "automation": false, "epics": [{"id": "gm-8", "title": "off", "open": 0, "done": 1}]}]'
  # gm-9's last open leaf sits on another project's board, where its own rollup cannot see it
  printf 'k\t%s\n' '- [ ] fix(auth): token refresh #of/gm-9 <!-- id:hc-1 -->' > "$NOTES_FIXTURE/rows.home.agent"
  run reconcile_epics
  assert_success
  assert_equal "$(agent-queue list --json --state queued | jq -r .slug)" 'verify-gm-5-3'
  # its story row is filed under the epic it checks (the real notes: "end to end: the verify row ...")
  # the brief is several lines, so the add is matched across them
  tr '\n' ' ' <"$NOTES_FIXTURE/calls.log" | grep -q -- '--agent add --detail=Verify epic gm-5 .* -- .*#of/gm-5 ' || fail "the verify row names no epic: $(cat "$NOTES_FIXTURE/calls.log")"
  it=$(agent-queue show verify-gm-5-3 --json)
  assert_equal "$(jq -r '[.title, .tags, .from, .priority, .project] | join("|")' <<<"$it")" 'check(epics): verify gm-5 ranked matches|verify|auto:epics|high|game'
  run jq -r .task <<<"$it"
  assert_output --partial 'Verify epic gm-5 on game: "ranked matches".'
  assert_output --partial 'notes --profile bnb ptask game done gm-5 --proof "<evidence>"'
  assert_output --partial 'post one agent-ask'
  # once: the next pass, and one after the item was cancelled, add nothing
  reconcile_epics
  agent-queue cancel verify-gm-5-3 >/dev/null
  reconcile_epics
  assert_equal "$(agent-queue list --json --state queued | jq -r .slug)" ''
  # a gap row landing raises the done count: the next round gets its own check
  epics_fixture '[{"name": "game", "profile": "bnb", "epics": [{"id": "gm-5", "title": "ranked matches", "system": "ui", "open": 0, "done": 4}]}]'
  reconcile_epics
  assert_equal "$(agent-queue list --json --state queued | jq -r .slug)" 'verify-gm-5-4'
  # a hand return keeps the slug spent (negative control); an item the queue cap bumped unrun is
  # queued again, once (ar-5968)
  agent-queue return verify-gm-5-4 --why 'not now' >/dev/null
  reconcile_epics
  assert_equal "$(agent-queue list --json --state queued | jq -r .slug)" ''
  epics_fixture '[{"name": "game", "profile": "bnb", "epics": [{"id": "gm-5", "title": "ranked matches", "system": "ui", "open": 0, "done": 5}]}]'
  reconcile_epics
  agent-queue return verify-gm-5-5 --why 'made room for high x: the queue is at its cap of 30' >/dev/null
  assert_equal "$(agent-queue list --json --state queued | jq -r .slug)" ''
  reconcile_epics
  reconcile_epics
  assert_equal "$(agent-queue list --json --state queued | jq -r .slug)" 'verify-gm-5-5'
}

@test "reap names the daily cap's reason once a pass for the verify adds it held, not 'the reason is above' (ar-6520)" {
  project game beta "$SANDBOX/repos/game"
  epics_fixture '[{"name": "game", "profile": "bnb", "epics": [
      {"id": "gm-5", "title": "ranked matches", "open": 0, "done": 3},
      {"id": "gm-9", "title": "shared login", "open": 0, "done": 2}]}]'
  # agent-queue's story_refused output: the cap's reason, then a last line that only points above
  stub agent-queue '[ "$1" = add ] || exit 1
echo "game has taken its 10 new agent rows for today" >&2
echo "agent-queue: no story row filed on game: game has taken its 10 new agent rows for today" >&2
echo "agent-queue: x is not queued: its board row was refused by the daily cap or the gate (the reason is above)" >&2
exit 6'
  run reconcile_epics
  assert_success
  assert_output --partial 'held the verify of 2 landed epic(s) (gm-5 gm-9): game has taken its 10 new agent rows for today'
  assert_equal "$(grep -c 'held the verify' <<<"$output")" 1
  refute_output --partial 'the reason is above'
  # NEGATIVE CONTROL: any other refusal still names its epic on its own line
  stub agent-queue '[ "$1" = add ] || exit 1
echo "agent-queue: something else broke" >&2; exit 1'
  run reconcile_epics
  assert_output --partial 'could not queue the verify of epic gm-5 on game: agent-queue: something else broke'
  refute_output --partial 'held the verify'
}

# real_epic_board -- the built notes, and a game project whose epic gm-1 has one landed leaf (gm-2):
# sets $board. Skips with no NOTES_BIN, as agent_land_plan_rows.bats's end-to-end cases do.
real_epic_board() {
  [ -n "${NOTES_BIN:-}" ] || skip "NOTES_BIN names no built notes"
  ln -sf "$NOTES_BIN" "$SANDBOX/bin/notes"
  local dir="$HOME/.notes/lab/projects/current/game"
  board="$dir/agent/README.md"
  mkdir -p "$dir/agent" "$HOME/.config/notes"
  : >"$dir/summary.md"
  printf 'vault = "~/.notes"\n[profile.personal]\nroot = "~/.notes/lab"\n' >"$HOME/.config/notes/config.toml"
  printf '%s\n' '# game' '' 'Version: v1.0.0 #beta' '' '## Inbox' '' '## Tasks' '' '- [ ] epic(menu): live menus #size/xl <!-- id:gm-1 -->' >"$dir/README.md"
  printf '%s\n' '# game' '' '## Tasks' '' '- [x] feat(menu): the title screen #size/s #of/gm-1 <!-- id:gm-2 done:2026-11-12 pr:7 -->' >"$board"
  export PROJECT_MAP_FILE="$DISPATCH_PROJECT_MAP" NOTES_CONFIG="$HOME/.config/notes/config.toml" NOTES_NO_LAB_REFRESH=1
  unset NOTES_PROFILE
  project game beta "$SANDBOX/repos/game"
  jq '.trackers.game += {code: "gm", lab: "personal"}' "$DISPATCH_PROJECT_MAP" >"$SANDBOX/map.new" && mv "$SANDBOX/map.new" "$DISPATCH_PROJECT_MAP"
}

@test "end to end: the verify row sits under its epic, and closing it queues no second verify" {
  real_epic_board
  run reconcile_epics
  assert_success
  assert_equal "$(agent-queue list --json --state queued | jq -r .slug)" 'verify-gm-1-1'
  grep -qE -- '^- \[/\] check\(epics\): verify gm-1 live menus .*#of/gm-1 .*id:gm-3' "$board" ||
    fail "the verify row does not link its epic: $(cat "$board")"
  # its row closing adds no leaf: the next pass files nothing
  notes --profile personal ptask game --agent done gm-3 --proof run:1 >/dev/null
  reconcile_epics
  assert_equal "$(agent-queue list --json --state queued | jq -r .slug)" 'verify-gm-1-1'
  # NEGATIVE CONTROL: a gap row under the epic is a leaf, so its landing keys the next verify
  notes --profile personal ptask game --agent add -- 'fix(menu): the back button #size/s #of/gm-1' >/dev/null
  notes --profile personal ptask game --agent done gm-4 --proof pr:8 >/dev/null
  reconcile_epics
  assert_equal "$(agent-queue list --json --state queued | jq -r .slug | paste -sd,)" 'verify-gm-1-1,verify-gm-1-2'
  # and an open verify row never holds its epic: the check closes it on its proof
  grep -qE -- '^- \[/\] check\(epics\): verify gm-1 .*#of/gm-1 .*id:gm-5' "$board" ||
    fail "no open verify row under gm-1: $(cat "$board")"
  run notes --profile personal ptask game done gm-1 --proof run:2
  assert_success
}

@test "reap queues no verify item when it is off or the epics, the board or the queue cannot be read" {
  project game beta "$SANDBOX/repos/game"
  epics_fixture '[{"name": "game", "profile": "bnb", "epics": [{"id": "gm-5", "title": "ranked matches", "open": 0, "done": 3}]}]'
  DISPATCH_EPIC_VERIFY=0 run reconcile_epics
  assert_success
  assert_equal "$(agent-queue list --json --state queued | jq -r .slug)" ''
  epics_fixture 'not json'
  run reconcile_epics
  assert_success
  assert_equal "$(agent-queue list --json --state queued | jq -r .slug)" ''
  # an unread board could hide an open leaf in another project
  epics_fixture '[{"name": "game", "profile": "bnb", "epics": [{"id": "gm-5", "title": "ranked matches", "open": 0, "done": 3}]}]'
  echo 'not json' > "$NOTES_FIXTURE/board.rows"
  run reconcile_epics
  assert_success
  assert_equal "$(agent-queue list --json --state queued | jq -r .slug)" ''
  # negative control: the same fixtures readable queue it
  rm "$NOTES_FIXTURE/board.rows"
  reconcile_epics
  assert_equal "$(agent-queue list --json --state queued | jq -r .slug)" 'verify-gm-5-3'
}

@test "reap fails a board item whose session ended without closing it, un-starts its row, records failed" {
  project game beta "$SANDBOX/repos/game"
  row game human 'fix crash' '- [/] fix crash'
  started_item fix-crash lab:game-agent-1 run '' 'board:game:fix crash'
  run cmd_reap
  assert_success
  grep -qF -- '- [ ] fix crash' "$NOTES_FIXTURE/rows.game.human" || fail "row still started"
  assert_equal "$(jq -r .verdict "$FLEET_DISPATCH_DIR/verdicts.jsonl")" failed
  assert_equal "$(qfield "$(ls "$AGENT_QUEUE_DIR"/done/*/*-fix-crash.md)" status)" failed
}

@test "reap leaves a board item its session closed ok, and its row, alone" {
  project game beta "$SANDBOX/repos/game"
  row game human 'fix crash' '- [x] fix crash'
  started_item fix-crash lab:game-agent-1 run '' 'board:game:fix crash'
  agent-queue move fix-crash done --status ok >/dev/null
  printf 'game-agent-1\n' > "$NOTES_FIXTURE/tmux.sessions.lab"
  run cmd_reap
  assert_not_called 'start'
  # Closed, it holds no slot even while the human reuses its tmux session.
  run live_runs
  assert_output ''
}

@test "reap leaves a live session's item running while it neither waits nor asks" {
  project game beta "$SANDBOX/repos/game"
  started_item fix-crash lab:game-agent-1 run
  printf 'game-agent-1\n' > "$NOTES_FIXTURE/tmux.sessions.lab"
  stub agent-panel 'echo "{\"target\":\"lab/game-agent-1:1\",\"status\":\"busy\"}"'
  stub agent-ask 'exit 0'
  run cmd_reap
  assert_success
  [ -n "$(qitem running fix-crash)" ] || fail "moved a working session's item"
  # 2026-11-04: the weight field after state read as "runningheavy", and every pass re-moved every live item.
  ! grep -q reaped "$FLEET_DISPATCH_DIR/log.md" 2>/dev/null || fail "reaped an item already in its state: $(cat "$FLEET_DISPATCH_DIR/log.md")"
  assert_not_called 'start'
}

# 2026-11-03: a plan item sat in running/ at its plan, and the Overview's "Waiting for you" was empty.
@test "reap moves an item to waiting while its session waits on the human or stopped on a pending ask, and back after" {
  project game beta "$SANDBOX/repos/game"
  started_item p lab:game-agent-1
  started_item q lab:game-agent-2
  started_item r lab:game-agent-3
  started_item s lab:game-agent-4
  printf 'game-agent-%s\n' 1 2 3 4 > "$NOTES_FIXTURE/tmux.sessions.lab"
  stub agent-panel 'for x in 1:waiting 2:idle 3:busy 4:shell; do echo "{\"target\":\"lab/game-agent-${x%:*}:1\",\"status\":\"${x#*:}\"}"; done'
  stub agent-ask 'for n in 2 3 4; do printf "a$n\tgame\t\tpending\tquestion\tq?\ta|b\t\t\t\tb\t2026-11-03\tgame-agent-$n\n"; done'
  run cmd_reap
  assert_success
  [ -n "$(qitem waiting p)" ] || fail "the session at its plan is not waiting"
  [ -n "$(qitem waiting q)" ] || fail "the session stopped on a pending ask is not waiting"
  # carrying on past its ask: busy, or in a shell (agent-panel's own working pair, so a gate never flaps)
  [ -n "$(qitem running r)" ] && [ -n "$(qitem running s)" ] || fail "a session still working past its ask moved to waiting"

  stub agent-panel 'printf "%s\n" "{\"target\":\"lab/game-agent-1:1\",\"status\":\"busy\"}" "{\"target\":\"lab/game-agent-2:1\",\"status\":\"idle\"}"'
  stub agent-ask 'exit 0'
  run cmd_reap
  [ -n "$(qitem running p)" ] && [ -n "$(qitem running q)" ] || fail "an answered session stayed waiting"
}

@test "reap leaves a live session's item in review while it works at its PR, and moves it to waiting only when it asks the human" {
  project game beta "$SANDBOX/repos/game"
  started_item v lab:game-agent-1 '' '' human review
  started_item w lab:game-agent-2 '' '' human review
  sed -i "s/^started: .*/&\nreview: 2026-11-03T11:00:00Z/" "$AGENT_QUEUE_DIR"/review/*-w.md
  printf 'game-agent-%s\n' 1 2 > "$NOTES_FIXTURE/tmux.sessions.lab"
  stub agent-panel 'for x in 1:idle 2:waiting; do echo "{\"target\":\"lab/game-agent-${x%:*}:1\",\"status\":\"${x#*:}\"}"; done'
  stub agent-ask 'exit 0'
  run cmd_reap
  assert_success
  [ -n "$(qitem review v)" ] || fail "a session idle at its PR left review"
  [ -n "$(qitem waiting w)" ] || fail "a session on a PR that asks the human is not waiting"
  stub agent-panel 'for x in 1:idle 2:idle; do echo "{\"target\":\"lab/game-agent-${x%:*}:1\",\"status\":\"${x#*:}\"}"; done'
  run cmd_reap
  assert_success
  [ -n "$(qitem review w)" ] || fail "an answered session on a PR did not go back to review"
}

# 2026-11-21 (ar-4406): an ask a past Claude left pending on a recycled lane moved each agy trainee's
# item review -> waiting, so reap_replays kept its replay open for hours and no batch review saw its diff.
@test "reap never moves a headless harness's item to waiting on a stale ask from its lane, and puts a stuck one back in review" {
  project game beta "$SANDBOX/repos/game"
  jq -n '{harnesses: {agy: {launcher: "agy", headless: true, timeout_min: 30, models: {flash: "flash"}}}}' > "$SANDBOX/harnesses.json"
  HARNESSES="$SANDBOX/harnesses.json"
  started_item t lab:game-agent-1 run '' human review
  started_item u lab:game-agent-2 run '' human waiting
  sed -i 's/^agent: claude$/agent: agy/' "$AGENT_QUEUE_DIR"/review/*-t.md "$AGENT_QUEUE_DIR"/waiting/*-u.md
  sed -i "s/^started: .*/&\nreview: 2026-11-03T11:00:00Z/" "$AGENT_QUEUE_DIR"/waiting/*-u.md
  printf 'game-agent-%s\n' 1 2 > "$NOTES_FIXTURE/tmux.sessions.lab"
  stub agent-panel 'exit 0'
  stub agent-ask 'for n in 1 2; do printf "a$n\tgame\t\tpending\tquestion\tq?\ta|b\t\t\t\tb\t2026-11-02\tgame-agent-$n\t\t\told-sid-$n\n"; done'
  run cmd_reap
  assert_success
  [ -n "$(qitem review t)" ] || fail "a headless item left review on another session's ask"
  [ -n "$(qitem review u)" ] || fail "a headless item stuck in waiting did not go back to review"
}

# 2026-11-05: about a fifth of running items were dead: a shell kept the tmux session after claude
# exited, or a hub-window item had no session of its own, and reap read both as live forever.
@test "reap settles an item whose claude exited though its tmux session lives; a parked pane, a live Codex run and a fresh start are kept" {
  project game beta "$SANDBOX/repos/game"
  started_item gone lab:game-agent-1
  started_item parked lab:game-agent-2
  started_item codex lab:game-agent-3
  sed -i 's/^agent: claude/agent: codex/' "$AGENT_QUEUE_DIR"/running/*-codex.md
  started_item fresh lab:game-agent-4
  sed -i "s/^started: .*/started: $(date -u +%FT%TZ)/" "$AGENT_QUEUE_DIR"/running/*-fresh.md
  started_item kept lab:game-agent-5
  printf 'game-agent-%s\n' 1 2 3 4 5 > "$NOTES_FIXTURE/tmux.sessions.lab"
  mkdir -p "$HOME/.agent/parked"; : > "$HOME/.agent/parked/game-agent-2:1"
  stub agent-panel 'echo "{\"target\":\"lab/game-agent-5:1\",\"status\":\"busy\",\"session_id\":\"s5\"}"'
  stub agent-ask 'exit 0'
  codex_run codex   # its Codex run is live (process_gone has its own test)
  export DISPATCH_REAP_CONFIRM=0   # the second witness has its own test
  run cmd_reap
  run cmd_reap
  assert_success
  [ -n "$(ls "$AGENT_QUEUE_DIR"/done/*/*-gone.md 2>/dev/null)" ] || fail "an item whose claude exited stayed active"
  for k in parked codex fresh kept; do [ -n "$(qitem running "$k")" ] || fail "reaped $k"; done
}

@test "reap: a Codex item whose tmux session a Claude item took over settles once its run is gone, on two reaps (ar-1087)" {
  project game beta "$SANDBOX/repos/game"
  started_item cxgone lab:game-agent-7 && started_item cxlive lab:game-agent-8 && started_item claudeitem lab:game-agent-7
  sed -i 's/^agent: claude/agent: codex/' "$AGENT_QUEUE_DIR"/running/*-cxgone.md "$AGENT_QUEUE_DIR"/running/*-cxlive.md
  printf 'game-agent-%s\n' 7 8 > "$NOTES_FIXTURE/tmux.sessions.lab"
  stub agent-panel 'echo "{\"target\":\"lab/game-agent-7:1\",\"status\":\"busy\",\"session_id\":\"c7\"}"'
  stub agent-ask 'exit 0'
  codex_run cxlive claudeitem   # a process that is not the launcher's would not be listed; the slug decides
  run cmd_reap
  [ -n "$(qitem running cxgone)" ] || fail "one reap is one witness, and it settled"
  grep -q "queue item cxgone's Codex run is not live" "$FLEET_DISPATCH_DIR/log.md" || fail "no miss logged: $(cat "$FLEET_DISPATCH_DIR/log.md")"
  echo $(( $(date +%s) - DISPATCH_REAP_CONFIRM - 1 )) > "$FLEET_DISPATCH_DIR/reap-miss/cxgone"
  run cmd_reap
  assert_success
  [ -n "$(ls "$AGENT_QUEUE_DIR"/done/*/*-cxgone.md 2>/dev/null)" ] || fail "a Codex item whose run is gone stayed active"
  for k in cxlive claudeitem; do [ -n "$(qitem running "$k")" ] || fail "reaped $k"; done
  # pgrep failing cannot tell, and cannot-tell is live (negative control)
  started_item cxblind lab:game-agent-8
  sed -i 's/^agent: claude/agent: codex/' "$AGENT_QUEUE_DIR"/running/*-cxblind.md
  stub pgrep 'exit 3'
  export DISPATCH_REAP_CONFIRM=0
  cmd_reap >/dev/null; cmd_reap >/dev/null
  [ -n "$(qitem running cxblind)" ] || fail "reaped a Codex item on a pgrep that could not read"
  # a listed run whose environment will not read cannot tell either; one that exited (no dir) is skipped
  mkdir -p "$DISPATCH_PROC/4999"; printf 'AGENT_QUEUE_ITEM=x\0' > "$DISPATCH_PROC/4999/environ"; chmod 000 "$DISPATCH_PROC/4999/environ"
  stub pgrep "[ \"\$*\" = \"-u $(id -u) -f agent-codex (run|resume)\" ] || exit 2; echo 4998; echo 4999"
  cmd_reap >/dev/null; cmd_reap >/dev/null
  [ -n "$(qitem running cxblind)" ] || fail "reaped a Codex item on an environment that would not read"
  chmod 600 "$DISPATCH_PROC/4999/environ"
  stub pgrep "[ \"\$*\" = \"-u $(id -u) -f agent-codex (run|resume)\" ] || exit 2; echo 4998"
  cmd_reap >/dev/null; cmd_reap >/dev/null
  [ -z "$(qitem running cxblind)" ] || fail "a run that exited after pgrep listed it kept its item live"
}

@test "reap: a run type that exists only as a profile is watched by its liveness, with no code edit (ar-3937)" {
  project game beta "$SANDBOX/repos/game"
  started_item wgone lab:game-agent-7 && started_item wlive lab:game-agent-8
  sed -i 's/^agent: claude/agent: wombat/' "$AGENT_QUEUE_DIR"/running/*-wgone.md "$AGENT_QUEUE_DIR"/running/*-wlive.md
  printf 'game-agent-%s\n' 7 8 > "$NOTES_FIXTURE/tmux.sessions.lab"
  stub agent-panel 'echo "{\"target\":\"lab/game-agent-7:1\",\"status\":\"busy\",\"session_id\":\"c7\"}"'
  stub agent-ask 'exit 0'
  jq '.run_types.wombat = {kind: "harness", harnesses: ["wombat"], default: false, item_match: "", liveness: "process", process_match: "agent-wombat go", ready_probe: null, judged_by: "none", end_classifier: "none", outside_ends: []}' \
    "$REPO_ROOT/.config/fleet-dispatch/run-types.json" > "$SANDBOX/run-types.json"
  export DISPATCH_RUN_TYPES="$SANDBOX/run-types.json" DISPATCH_PROC="$SANDBOX/proc" DISPATCH_REAP_CONFIRM=0
  mkdir -p "$DISPATCH_PROC/4001"; printf 'AGENT_QUEUE_ITEM=wlive\0' > "$DISPATCH_PROC/4001/environ"
  stub pgrep "[ \"\$*\" = \"-u $(id -u) -f agent-wombat go\" ] || exit 2; echo 4001"
  cmd_reap >/dev/null; cmd_reap >/dev/null
  [ -n "$(ls "$AGENT_QUEUE_DIR"/done/*/*-wgone.md 2>/dev/null)" ] || fail "a wombat item whose run is gone stayed active"
  [ -n "$(qitem running wlive)" ] || fail "reaped a wombat item whose run is live"
  # a profile with liveness none gives reap no witness: the same item is never reaped (negative control)
  started_item wnone lab:game-agent-7
  sed -i 's/^agent: claude/agent: wombat/' "$AGENT_QUEUE_DIR"/running/*-wnone.md
  jq '.run_types.wombat.liveness = "none" | .run_types.wombat.process_match = ""' "$SANDBOX/run-types.json" > "$SANDBOX/rt2.json"
  export DISPATCH_RUN_TYPES="$SANDBOX/rt2.json"
  cmd_reap >/dev/null; cmd_reap >/dev/null
  [ -n "$(qitem running wnone)" ] || fail "reaped an item whose run type has no liveness witness"
}

@test "reap settles a hub-window item once none of its Claude sessions is live, and keeps one whose session is" {
  project game beta "$SANDBOX/repos/game"
  started_item hubgone '' && started_item hublive ''
  sed -i '/^session: *$/d; s/^agent: claude/agent: claude\nsessions: h1 h2/' "$AGENT_QUEUE_DIR"/running/*-hubgone.md
  sed -i '/^session: *$/d; s/^agent: claude/agent: claude\nsessions: h3/' "$AGENT_QUEUE_DIR"/running/*-hublive.md
  stub agent-panel 'echo "{\"target\":\"hub/dotfiles:2\",\"status\":\"idle\",\"session_id\":\"h3\"}"'
  stub agent-ask 'exit 0'
  export DISPATCH_REAP_CONFIRM=0   # the second witness has its own test
  run cmd_reap
  run cmd_reap
  assert_success
  [ -n "$(ls "$AGENT_QUEUE_DIR"/done/*/*-hubgone.md 2>/dev/null)" ] || fail "a hub item with no live session stayed active"
  [ -n "$(qitem running hublive)" ] || fail "reaped a hub item whose session is live"
  grep -q 'reaped h2' "$FLEET_DISPATCH_DIR/log.md" || fail "the log does not name the session: $(cat "$FLEET_DISPATCH_DIR/log.md")"
  stub agent-panel 'exit 0'
  started_item hubblind ''
  sed -i '/^session: *$/d; s/^agent: claude/agent: claude\nsessions: h9/' "$AGENT_QUEUE_DIR"/running/*-hubblind.md
  run cmd_reap
  run cmd_reap
  [ -n "$(qitem running hubblind)" ] || fail "reaped on an empty panel"
}

# PRs #909 and #910: their items recorded no session, so reap never read them. NEGATIVE CONTROL: with
# item_sessions dropping such an item, the merged one stays waiting and nothing is flagged.
@test "reap: an item with no session settles by its PR, and is flagged once when it cannot" {
  pr_item MERGED
  agent-queue move fix-crash waiting >/dev/null
  sed -i '/^session: /d' "$AGENT_QUEUE_DIR"/waiting/*-fix-crash.md
  started_item nopr '' '' '' human waiting
  sed -i '/^session: *$/d' "$AGENT_QUEUE_DIR"/waiting/*-nopr.md
  run cmd_reap
  assert_success
  f=$(ls "$AGENT_QUEUE_DIR"/done/*/*-fix-crash.md)
  assert_equal "$(qfield "$f" status) $(qfield "$f" merged)" "ok $OID"
  assert_output --partial 'closed game: fix crash (queue item fix-crash, PR o/game#12 merged)'
  # No PR: no witness says it ended, so it is never failed, and the flag says what to do.
  [ -n "$(qitem waiting nopr)" ] || fail "moved an item nothing says has ended"
  assert_output --partial 'flagged queue item nopr (no session recorded: nothing watches this item'
  assert_equal "$(qfield "$(qitem waiting nopr)" note)" 'no session recorded: nothing watches this item; agent-queue claim it from a session, or close it'
  run cmd_reap
  refute_output --partial 'flagged queue item nopr'
  run grep -c 'queue item nopr: no session recorded' "$FLEET_DISPATCH_DIR/log.md"
  assert_output 1
  run live_runs
  assert_output ''
  # A claim gives it a witness: from then on it is an ordinary item, flagged no more.
  agent-queue claim nopr --sid live-1 >/dev/null
  stub agent-panel 'echo "{\"target\":\"hub/d:1\",\"status\":\"busy\",\"session_id\":\"live-1\"}"'
  stub agent-ask 'exit 0'
  run cmd_reap
  [ -n "$(qitem running nopr)$(qitem waiting nopr)" ] || fail "a claimed live item closed"
}

@test "reap: an item with no session and an open or closed PR parks or fails on it, flagged while it is open" {
  pr_item OPEN
  sed -i '/^session: /d' "$AGENT_QUEUE_DIR"/running/*-fix-crash.md
  run cmd_reap
  assert_success
  [ -n "$(qitem review fix-crash)" ] || fail "an open PR did not park it in review"
  assert_output --partial 'flagged queue item fix-crash (no session recorded (PR o/game#12)'
  # Parked on its open PR, later passes neither flag it again nor record another reap.
  run cmd_reap
  refute_output --partial 'flagged queue item fix-crash'
  run grep -c 'action reaped --from game --item fix-crash' "$NOTES_FIXTURE/calls.log"
  assert_output 1
  printf 'CLOSED \n' > "$NOTES_FIXTURE/pr.state"
  run cmd_reap
  assert_success
  assert_equal "$(qfield "$(ls "$AGENT_QUEUE_DIR"/done/*/*-fix-crash.md)" status)" failed
  grep -qF -- '- [ ] fix crash' "$NOTES_FIXTURE/rows.game.agent" || fail "the row was not handed back"
  refute_output --partial 'flagged queue item fix-crash'
}

# ar-4551: agent-land records open_pr: before its checks and pr: only on a merge, so a landing that ends unmerged
# leaves a sessionless item with open_pr: alone. NEGATIVE CONTROL: reading only pr:, it is flagged and stays running.
@test "reap: an item with no session and only open_pr: settles by that PR (ar-4551)" {
  pr_item OPEN
  sed -i '/^session: /d; s/^pr: /open_pr: /' "$AGENT_QUEUE_DIR"/running/*-fix-crash.md
  assert_equal "$(agent-queue show fix-crash --json | jq -r '[.pr // "", .open_pr // ""] | join("|")')" "|o/game#12"
  run cmd_reap
  assert_success
  [ -n "$(qitem review fix-crash)" ] || fail "an open_pr: alone did not park it in review"
  assert_equal "$(agent-queue show fix-crash --json | jq -r .pr)" "o/game#12"
  printf 'CLOSED \n' > "$NOTES_FIXTURE/pr.state"
  run cmd_reap
  assert_equal "$(qfield "$(ls "$AGENT_QUEUE_DIR"/done/*/*-fix-crash.md)" status)" failed
}

@test "reap: an open_pr: never replaces the pr: an item already records (ar-4551)" {
  pr_item OPEN
  sed -i '/^session: /d' "$AGENT_QUEUE_DIR"/running/*-fix-crash.md
  agent-queue set fix-crash open_pr=o/game#99 >/dev/null
  run cmd_reap
  assert_success
  assert_equal "$(agent-queue show fix-crash --json | jq -r '[.state, .pr, .open_pr] | join("|")')" "review|o/game#12|o/game#99"
}

@test "reap: an item whose pr: names two PRs reads each one, parks while either is open and records both merges in step (ar-1431)" {
  pr_item OPEN
  sed -i '/^session: /d' "$AGENT_QUEUE_DIR"/running/*-fix-crash.md
  agent-queue set fix-crash 'pr=o/game#12 o/game-private#7' >/dev/null
  # One merged and one closed unmerged: the work did not land, so it fails.
  started_item split ''
  agent-queue set split 'pr=o/game#12 o/game-private#8' >/dev/null
  printf 'CLOSED -\n' > "$NOTES_FIXTURE/pr.8"
  # Each ref answers on its own repo: a -R holding the whole list (a space or a #) is a repo gh cannot read.
  printf 'MERGED %s\n' "$OID" > "$NOTES_FIXTURE/pr.12"; printf 'OPEN -\n' > "$NOTES_FIXTURE/pr.7"
  gh_script 'printf "gh %s\n" "$*" >> "$NOTES_FIXTURE/calls.log"; case "$5" in *" "* | *"#"*) exit 1 ;; esac; cat "$NOTES_FIXTURE/pr.$3"'
  run cmd_reap
  assert_success
  [ -n "$(qitem review fix-crash)" ] || fail "an open second PR did not park it in review"
  refute_output --partial 'could not read PR'
  grep -qF -- '-R o/game-private --json' "$NOTES_FIXTURE/calls.log" || fail "the second PR was not read on its own repo"
  assert_equal "$(qfield "$(ls "$AGENT_QUEUE_DIR"/done/*/*-split.md)" status)" failed
  printf 'MERGED %s\n' 0123abcd > "$NOTES_FIXTURE/pr.7"
  run cmd_reap
  assert_success
  f=$(ls "$AGENT_QUEUE_DIR"/done/*/*-fix-crash.md)
  assert_equal "$(qfield "$f" status)|$(qfield "$f" merged)" "ok|$OID 0123abcd"
}

@test "reap: an item with no session and a report is done; a flag keeps the note it had" {
  started_item withreport '' && started_item noted ''
  agent-queue set withreport report=/tmp/r.md >/dev/null
  agent-queue set noted 'note=waiting on the vendor' >/dev/null
  run cmd_reap
  assert_success
  assert_equal "$(qfield "$(ls "$AGENT_QUEUE_DIR"/done/*/*-withreport.md)" status)" ok
  assert_equal "$(qfield "$(qitem running noted)" note)" 'no session recorded: nothing watches this item; agent-queue claim it from a session, or close it; was: waiting on the vendor'
  run cmd_reap
  refute_output --partial 'flagged queue item noted'
}

@test "reap leaves an item with no session alone inside its start grace" {
  started_item fresh '' '' '' human
  sed -i "/^session: *\$/d; s/^started: .*/started: $(date -u +%FT%TZ)/" "$AGENT_QUEUE_DIR"/running/*-fresh.md
  run cmd_reap
  assert_success
  refute_output --partial 'flagged'
  [ -n "$(qitem running fresh)" ] || fail "moved a fresh item"
}

# 2026-11-07 ar-900: one agent-panel read under load 33 left a live session out, and reap failed an
# urgent item whose re-read a minute later listed it. A miss is one witness; the gone verdict needs a
# second reap, DISPATCH_REAP_CONFIRM seconds or more later, that misses it too.
@test "reap fails a live-looking item only on two misses: one miss keeps it, a sighting between resets it, a quick re-run is no witness" {
  project game beta "$SANDBOX/repos/game"
  started_item flaky lab:game-agent-1 '' '' board:game:gm-7
  sed -i 's/^agent: claude/agent: claude\nsessions: s1\nrow: game:gm-7/' "$AGENT_QUEUE_DIR"/running/*-flaky.md
  printf 'game-agent-1\n' > "$NOTES_FIXTURE/tmux.sessions.lab"
  stub agent-ask 'exit 0'
  miss() { stub agent-panel 'echo "{\"target\":\"lab/other-agent-9:1\",\"status\":\"busy\",\"session_id\":\"s9\"}"'; }
  seen() { stub agent-panel 'echo "{\"target\":\"lab/game-agent-1:1\",\"status\":\"busy\",\"session_id\":\"s1\"}"'; }
  mark="$FLEET_DISPATCH_DIR/reap-miss/flaky"
  # The 09:35 read: a non-empty panel that leaves the session out. One miss is not the verdict.
  miss; run cmd_reap; assert_success
  [ -n "$(qitem running flaky)" ] || fail "one agent-panel miss failed the item"
  [ -s "$mark" ] || fail "the miss was not recorded"
  # A re-run seconds later shares the same load, so it is no second witness.
  run cmd_reap
  [ -n "$(qitem running flaky)" ] || fail "a re-run inside DISPATCH_REAP_CONFIRM counted as a second witness"
  # The next read lists it: the miss is forgotten, and a later single miss starts over.
  seen; run cmd_reap
  [ -n "$(qitem running flaky)" ] && [ ! -e "$mark" ] || fail "a sighting did not clear the miss"
  miss; run cmd_reap
  [ -n "$(qitem running flaky)" ] || fail "a miss after a sighting failed the item"
  # A second miss a reap later (the mark aged past DISPATCH_REAP_CONFIRM) settles it, and its close
  # drops the mark at once, so an item agent-queue reopen puts back starts with no miss on record.
  echo $(( $(date +%s) - DISPATCH_REAP_CONFIRM - 1 )) > "$mark"
  run cmd_reap; assert_success
  [ -n "$(ls "$AGENT_QUEUE_DIR"/done/*/*-flaky.md 2>/dev/null)" ] || fail "two misses a reap apart did not settle the item"
  [ ! -e "$mark" ] || fail "the closed item's mark survived its close"
  # A mark whose slug is no longer active (an item closed some other way) is pruned on a pass that read
  # active items; a pass that read none (the queue may not have been readable) keeps them.
  echo 1 > "$mark"
  run cmd_reap
  [ -e "$mark" ] || fail "a pass that read no active item pruned the marks"
  started_item other lab:game-agent-1
  run cmd_reap
  [ ! -e "$mark" ] || fail "a stale mark survived a reap that read active items"
}

# steam-beta-cut-1106 was failed "session ended" while its Claude worked: agent-panel left it out.
@test "reap keeps an item whose recorded Claude process is running though agent-panel leaves it out, and settles it once the process is gone" {
  project game beta "$SANDBOX/repos/game"
  started_item busy lab:game-agent-1
  sed -i 's/^agent: claude/agent: claude\nsessions: s1 s2/' "$AGENT_QUEUE_DIR"/running/*-busy.md
  printf 'game-agent-1\n' > "$NOTES_FIXTURE/tmux.sessions.lab"
  stub agent-ask 'exit 0'
  stub agent-panel 'echo "{\"target\":\"lab/other-agent-9:1\",\"status\":\"busy\",\"session_id\":\"s9\"}"'
  export DISPATCH_REAP_CONFIRM=0
  tail -f /dev/null >/dev/null 2>&1 3>&- & pid=$!   # sleep is a stub here
  mkdir -p "$HOME/.claude-bnb/sessions"
  jq -nc --argjson p "$pid" '{pid: $p, sessionId: "s2"}' > "$HOME/.claude-bnb/sessions/$pid.json"
  cmd_reap >/dev/null; cmd_reap >/dev/null; cmd_reap >/dev/null
  [ -n "$(qitem running busy)" ] || { kill "$pid"; fail "reaped an item whose Claude process is running"; }
  # procStart is the pid's /proc start time: a match keeps the item, a different one is a reused pid.
  st=$(sed 's/.*) //' "/proc/$pid/stat" | cut -d' ' -f20)
  jq -nc --argjson p "$pid" --arg s "$st" '{pid: $p, sessionId: "s2", procStart: $s}' > "$HOME/.claude-bnb/sessions/$pid.json"
  echo '{"pid": 1' > "$HOME/.claude-bnb/sessions/0.json"   # a half-written file hides no other
  cmd_reap >/dev/null; cmd_reap >/dev/null
  [ -n "$(qitem running busy)" ] || { kill "$pid"; fail "a matching procStart did not keep the item"; }
  jq -nc --argjson p "$pid" '{pid: $p, sessionId: "s2", procStart: "1"}' > "$HOME/.claude-bnb/sessions/$pid.json"
  cmd_reap >/dev/null; cmd_reap >/dev/null
  [ -n "$(ls "$AGENT_QUEUE_DIR"/done/*/*-busy.md 2>/dev/null)" ] || { kill "$pid"; fail "a reused pid kept the item"; }
  rm -f "$FLEET_DISPATCH_DIR"/reap-miss/*
  agent-queue reopen busy --why test >/dev/null
  # A pid file for another session id, or a dead pid, is not this item's Claude.
  jq -nc --argjson p "$pid" '{pid: $p, sessionId: "other"}' > "$HOME/.claude-bnb/sessions/$pid.json"
  cmd_reap >/dev/null; cmd_reap >/dev/null
  [ -n "$(ls "$AGENT_QUEUE_DIR"/done/*/*-busy.md 2>/dev/null)" ] || { kill "$pid"; fail "another session's process kept the item"; }
  kill "$pid"; wait "$pid" 2>/dev/null || true
  rm -f "$FLEET_DISPATCH_DIR"/reap-miss/*
  agent-queue reopen busy --why test >/dev/null
  jq -nc --argjson p "$pid" '{pid: $p, sessionId: "s2"}' > "$HOME/.claude-bnb/sessions/$pid.json"
  cmd_reap >/dev/null; cmd_reap >/dev/null
  [ -n "$(ls "$AGENT_QUEUE_DIR"/done/*/*-busy.md 2>/dev/null)" ] || fail "a dead pid kept the item"
}

# Confirmed gone stays gone: settle_item leaves an item whose PR is open waiting, and it must not
# re-enter the mark-then-confirm cycle, logging a fresh miss and settling half as often.
@test "reap keeps a confirmed miss for an item it parks in review on its open PR" {
  pr_item OPEN
  agent-queue move fix-crash waiting >/dev/null
  sed -i 's/^agent: claude$/agent: claude\nsessions: old-1/' "$AGENT_QUEUE_DIR"/waiting/*-fix-crash.md
  printf 'game-agent-1\n' > "$NOTES_FIXTURE/tmux.sessions.lab"
  stub agent-panel 'echo "{\"target\":\"lab/game-agent-1:1\",\"status\":\"busy\",\"session_id\":\"new-1\"}"'
  stub agent-ask 'exit 0'
  export DISPATCH_REAP_CONFIRM=0
  for _ in 1 2 3 4; do cmd_reap >/dev/null; done
  [ -n "$(qitem review fix-crash)" ] || fail "the item did not park in review"
  [ -e "$FLEET_DISPATCH_DIR/reap-miss/fix-crash" ] || fail "the confirmed mark was dropped"
  run grep -c 'is not on agent-panel' "$FLEET_DISPATCH_DIR/log.md"
  assert_output 1
}

@test "reap moves nothing when it cannot read the sessions or the asks" {
  project game beta "$SANDBOX/repos/game"
  started_item p lab:game-agent-1 '' '' human waiting
  printf 'game-agent-1\n' > "$NOTES_FIXTURE/tmux.sessions.lab"
  stub agent-panel 'exit 1'
  stub agent-ask 'exit 0'
  run cmd_reap
  [ -n "$(qitem waiting p)" ] || fail "moved an item on an unreadable agent-panel"
  stub agent-panel 'echo "{\"target\":\"lab/game-agent-1:1\",\"status\":\"busy\"}"'
  stub agent-ask 'exit 1'
  run cmd_reap
  [ -n "$(qitem waiting p)" ] || fail "moved an item on an unreadable agent-ask"
}

@test "reap reads the server from the item: a live session on default is kept, one gone from it is settled" {
  project game beta "$SANDBOX/repos/game"
  row game human 'fix crash' '- [/] fix crash'
  started_item fix-crash default:game-agent-1 run '' 'board:game:fix crash'
  printf 'game-agent-1\n' > "$NOTES_FIXTURE/tmux.sessions.default"
  stub agent-panel 'exit 0'; stub agent-ask 'exit 0'
  run cmd_reap
  [ -n "$(qitem running fix-crash)" ] || fail "reaped a session live on the server its item names"
  assert_not_called 'start'

  # The same name live on lab only is not this session.
  : > "$NOTES_FIXTURE/tmux.sessions.default"
  printf 'game-agent-1\n' > "$NOTES_FIXTURE/tmux.sessions.lab"
  run cmd_reap
  [ -z "$(qitem running fix-crash)" ] || fail "kept an item whose session is gone from its server"
  grep -qF -- '- [ ] fix crash' "$NOTES_FIXTURE/rows.game.human" || fail "row still started"
}

@test "reap: a recorded session restore has not reopened yet is not reaped, until restore consumes its record (ar-2140)" {
  project game beta "$SANDBOX/repos/game"
  export DISPATCH_REAP_CONFIRM=0   # the second witness has its own test
  row game human 'fix crash' '- [/] fix crash'
  started_item fix-crash lab:game-agent-1 run '' 'board:game:fix crash'
  started_item other lab:game-agent-2 run
  # A hub item records no tmux session, only the Claude that works it.
  started_item hub-work '' run
  sed -i 's/^agent: claude$/agent: claude\nsessions: conv-hub/' "$AGENT_QUEUE_DIR"/running/*-hub-work.md
  mkdir -p "$FLEET_DISPATCH_DIR/panes"
  jq -n '{server: "lab", instance: "1 1", panes: [{session: "game-agent-1", window: "w", cwd: "/x", claude: "conv-1"}]}' \
    > "$FLEET_DISPATCH_DIR/panes/lab.lost.json"
  jq -n '{server: "hub", instance: "2 2", panes: [{session: "dotfiles", window: "h", cwd: "/x", claude: "conv-hub"}]}' \
    > "$FLEET_DISPATCH_DIR/panes/hub.lost.json"
  # A record that will not read holds every session of its server.
  started_item odd default:game-agent-5 run
  : > "$NOTES_FIXTURE/tmux.sessions.default"
  echo '{"server": "default", "pan' > "$FLEET_DISPATCH_DIR/panes/default.lost.json"
  # A miss from before the death is no witness once the record holds the item.
  mkdir -p "$FLEET_DISPATCH_DIR/reap-miss" && date +%s > "$FLEET_DISPATCH_DIR/reap-miss/hub-work"
  stub agent-panel 'echo "{\"target\":\"lab/game-agent-9:1\",\"status\":\"busy\",\"session_id\":\"someone-else\"}"'
  stub agent-ask 'exit 0'
  run cmd_reap; run cmd_reap
  assert_success
  [ -n "$(qitem running fix-crash)" ] || fail "reaped a session its lost record still owes a reopen"
  grep -qF -- '- [/] fix crash' "$NOTES_FIXTURE/rows.game.human" || fail "un-started the row of a session owed a reopen"
  [ -n "$(qitem running hub-work)" ] || fail "reaped a hub conversation its lost record still owes a reopen"
  [ ! -e "$FLEET_DISPATCH_DIR/reap-miss/hub-work" ] || fail "kept a miss mark while the record held the item"
  [ -n "$(qitem running odd)" ] || fail "an unreadable lost record let reap settle its server's session"
  # Negative control: a session no record holds is gone as before.
  [ -z "$(qitem running other)" ] || fail "kept a gone session no lost record holds"

  # Restore consumed the records: a session still missing now is gone.
  mv "$FLEET_DISPATCH_DIR/panes/lab.lost.json" "$FLEET_DISPATCH_DIR/panes/lab.restored.json"
  mv "$FLEET_DISPATCH_DIR/panes/hub.lost.json" "$FLEET_DISPATCH_DIR/panes/hub.restored.json"
  run cmd_reap; run cmd_reap
  [ -z "$(qitem running fix-crash)" ] || fail "kept a gone session after restore finished"
  [ -z "$(qitem running hub-work)" ] || fail "kept a gone hub conversation after restore finished"
}

@test "tier3 gate: a cleanup row ranks first and promotes high, a feat or a deps bump merges behind the same gate, an L row goes to inbox-plan" {
  pr_lane_ready
  row agent-runtime agent 'drop the dead timer' '- [ ] chore(timer): drop the dead timer #tier/3 #low'
  row agent-runtime agent 'prune the hooks' '- [ ] refactor(hooks): prune the dead hooks #tier/3'
  row agent-runtime agent 'add a panel' '- [ ] feat(panel): add a timer panel #tier/3'
  # A chore that bumps a dependency is shared infrastructure (DISPATCH_CLEANUP_NOT), not cleanup.
  row agent-runtime agent 'bump jq' '- [ ] chore(deps): bump jq to 1.8 #tier/3'
  pr_lane_verdict 'drop the dead timer' timer; pr_lane_verdict 'prune the hooks' hooks false L; pr_lane_verdict 'add a panel' panel; pr_lane_verdict 'bump jq' jq

  fill --dry-run --json
  # Cleanup ranks first (its #low lifted to high); every S or M tier-3 row is the one gate's.
  assert_equal "$(jq -r 'select(.state == "ready" and .worker == "tier3") | .key' <<<"$output" | paste -sd, -)" 'drop the dead timer,bump jq,add a panel'
  DISPATCH_PER_PASS=5 fill
  assert_success
  f=$(agent-queue list --json --state queued | jq -r 'select(.title | test("drop the dead timer")) | .slug')
  [ -n "$f" ] || fail "the cleanup row was not queued"
  run agent-queue show "$f" --json
  assert_equal "$(jq -r '"\(.tags) | \(.priority) | \(.hold // "")"' <<<"$output")" 'cleanup tier3 | high | '
  run item_brief "$output"
  refute_output --partial -- '--pr-only'
  assert_output --partial 'agent-land refuses a tier-3 PR without that line'
  assert_output --partial 'Merge with agent-land'
  # The L row the judge skipped is neither started nor queued: skip_exits sends it to inbox-plan.
  [ "$(state_of 'prune the hooks')" = '- [ ]' ] || fail "an L cleanup row was started"
  assert_equal "$(pr_lane_keys)" 'add a panel,bump jq'
  g=$(agent-queue list --json --state queued | jq -r 'select(.title | test("add a timer panel")) | .slug')
  run item_brief "$(agent-queue show "$g" --json)"
  refute_output --partial -- '--pr-only'
  assert_output --partial 'agent-land refuses a tier-3 PR without that line'
}

@test "tier3 gate: a tier-3 cleanup pick ranks as a day pick does, and a focus project adds nothing" {
  pr_lane_ready
  focus_on agent-runtime
  row agent-runtime agent 'drop the dead timer' '- [ ] chore(timer): drop the dead timer #tier/3'
  pr_lane_verdict 'drop the dead timer' timer
  run t3_picks "$(t3_rows '')"
  assert_success
  assert_equal "$(jq -r .why <<<"$output")" 'cleanup, tier3, #normal, alpha'
}

@test "reap closes a queue item whose session ended: ok with a PR, failed without; a closed one is left alone" {
  project game beta "$SANDBOX/repos/game"
  agent-queue add --project game --slug a "do a"
  agent-queue add --project game --slug b "do b"
  agent-queue add --project game --slug c "do c"
  stub wt 'echo "game-$WT_N"'
  for s in a b c; do WT_N=$s cmd_start --item "$s" >/dev/null; done
  agent-queue set a pr=12 merged=0123abcd
  agent-queue move c done --status ok
  printf 'game-c\n' > "$NOTES_FIXTURE/tmux.sessions.lab"
  run cmd_reap
  assert_success
  assert_output --partial 'failed queue item b'
  assert_equal "$(qfield "$(ls "$AGENT_QUEUE_DIR"/done/*/*-a.md)" status)" ok
  assert_equal "$(qfield "$(ls "$AGENT_QUEUE_DIR"/done/*/*-b.md)" status)" failed
}

@test "reap: a waiting item with no ask, PR or report goes back to queued once; one with an ask, or in review, stays parked (ar-5661)" {
  project game beta "$SANDBOX/repos/game"
  started_item idle lab:game-agent-2 run '' auto:epics waiting
  started_item blocked lab:game-agent-1 run '' human waiting
  started_item parked lab:game-agent-3 run '' human review
  id=$(agent-ask post --project game --task blocked --options 'a=keep it|b=drop it' 'which API?')
  agent-queue set blocked "note=waiting for the human to answer ask $id" lane_run=trial-1 >/dev/null
  stub model-lane 'echo "model-lane $*" >> "$NOTES_FIXTURE/calls.log"'

  run cmd_reap
  assert_success
  refute_output --partial 'failed queue item'
  assert_output --partial 'requeued queue item idle (game-agent-2 ended: waiting with no ask, PR or report)'
  [ -n "$(qitem queued idle)" ] || fail "a waiting item with no ask was not requeued"
  assert_equal "$(qfield "$(qitem queued idle)" note)" 'session game-agent-2 ended: waiting with no ask, PR or report; requeued'
  grep -q 'reaped game-agent-2: session gone, queue item idle requeued: waiting with no ask, PR or report' "$FLEET_DISPATCH_DIR/log.md"
  # NEGATIVE CONTROLS: a pending ask with no row keeps the item waiting and its note; a review item with no PR stays in review.
  assert_equal "$(agent-queue show blocked --json | jq -r .state)" waiting
  assert_equal "$(qfield "$(qitem waiting blocked)" note)" "waiting for the human to answer ask $id"
  assert_equal "$(agent-queue show parked --json | jq -r .state)" review
  assert_equal "$(qfield "$(qitem review parked)" note)" 'session game-agent-3 ended; review without a PR'
  assert_not_called 'model-lane'
  mtime=$(stat -c %y "$(qitem waiting blocked)")
  dispatch_event() { echo "$*" >> "$NOTES_FIXTURE/events.log"; }

  # Its requeued run ends waiting again: it stays parked, with one row, and is not requeued a second time.
  agent-queue move idle running >/dev/null
  agent-queue move idle waiting >/dev/null
  # The requeue dropped its session: (cmd_move), and its next run records it again.
  agent-queue set idle session=lab:game-agent-2 >/dev/null
  : > "$NOTES_FIXTURE/calls.log"
  run cmd_reap
  assert_success
  run cmd_reap
  assert_success
  assert_equal "$(agent-queue show idle --json | jq -r .state)" waiting
  assert_equal "$(grep -c 'twice ended waiting with no ask, PR or report' "$NOTES_FIXTURE/calls.log")" 1
  assert [ ! -e "$NOTES_FIXTURE/events.log" ]
  assert_equal "$(stat -c %y "$(qitem waiting blocked)")" "$mtime"
  assert_equal "$(agent-queue show parked --json | jq -r .state)" review
}

# 2026-11-13 (ar-2267): consoles-p3 was closed status:failed while queued on an unanswered ask (OBAJTo);
# an item already queued must stay queued, not fail when its former session ends.
@test "reap: a queue item held on an unanswered ask stays queued, not failed (ar-2267)" {
  project game beta "$SANDBOX/repos/game"
  id=$(agent-ask post --project game --options 'a=yes|b=no' 'ship it?')
  started_item held lab:game-agent-1 '' '' human queued
  agent-queue set held ask="$id" >/dev/null

  run settle_item held game-agent-1
  assert_success
  refute_output --partial 'failed queue item'
  assert_equal "$(agent-queue show held --json | jq -r .state)" queued
}

@test "reap: a gone session's merged PR closes the item ok with merged:, and its started row on merge proof" {
  pr_item MERGED
  run cmd_reap
  assert_success
  assert_output --partial 'closed game: fix crash (queue item fix-crash, PR o/game#12 merged)'
  f=$(ls "$AGENT_QUEUE_DIR"/done/*/*-fix-crash.md)
  assert_equal "$(qfield "$f" status) $(qfield "$f" merged)" "ok $OID"
  run grep -F 'ptask game --agent done fix crash' "$NOTES_FIXTURE/calls.log"
  assert_output "notes --profile bnb ptask game --agent done fix crash --proof pr:o/game#12 commit:${OID:0:12}"
  # The reap and the settle are on the chain log, as the runner's own writes.
  run grep -o 'stage dispatch --action [a-z]* --from game --item fix-crash.* -- .*' "$NOTES_FIXTURE/calls.log"
  assert_output - <<OUT
stage dispatch --action reaped --from game --item fix-crash --why item was running --by fleet-dispatch -- session game-agent-1 gone
stage dispatch --action settled --from game --item fix-crash --id fix crash --pr o/game#12 --sha $OID --by fleet-dispatch -- row closed on merge proof
OUT
}

@test "reap: a merged PR's row stays open while another open item names it, and closes once none does (ar-4657)" {
  pr_item MERGED
  # An ask's resume item shares the asking item's row (ask-resume asking_row).
  started_item asker '' '' '' 'board:game:fix crash' queued
  run cmd_reap
  assert_success
  refute_output --partial 'closed game'
  assert_equal "$(qfield "$(ls "$AGENT_QUEUE_DIR"/done/*/*-fix-crash.md)" status)" ok
  run grep -c 'ptask game --agent done fix crash' "$NOTES_FIXTURE/calls.log"
  assert_output 0
  # A --repeat rerun on the row keeps the slug, and is still another item: told apart by its file.
  local done_it; done_it=$(agent-queue show fix-crash --json)
  rm "$AGENT_QUEUE_DIR"/queued/*-asker.md
  started_item fix-crash '' '' '' 'board:game:fix crash' queued
  run close_row fix-crash '' "$done_it"
  assert_success
  refute_output --partial 'closed game'
  # Negative control: with no other item on the row, the same close takes it.
  rm "$AGENT_QUEUE_DIR"/queued/*-fix-crash.md
  run close_row fix-crash '' "$done_it"
  assert_success
  assert_output --partial 'closed game: fix crash (queue item fix-crash, PR o/game#12 merged)'
}

@test "reap: a merged PR whose commit is not on origin/main closes the item but never the row" {
  pr_item MERGED 0123456789abcdef0123456789abcdef01234567
  run cmd_reap
  assert_success
  refute_output --partial 'closed game'
  assert_equal "$(qfield "$(ls "$AGENT_QUEUE_DIR"/done/*/*-fix-crash.md)" status)" ok
  run grep -c 'ptask .* done ' "$NOTES_FIXTURE/calls.log"
  assert_output 0
  grep -q 'row left started, no merge proof' "$FLEET_DISPATCH_DIR"/log.md || fail "no reason logged"
  # ar-2897: every later pass found the same and logged it again; now once, and no row yet
  run close_row fix-crash
  run close_row fix-crash
  assert_equal "$(grep -c 'row left started, no merge proof' "$FLEET_DISPATCH_DIR"/log.md)" 1
  assert_not_called 'notes --profile bnb ptask game --agent add'
}

# A close notes refuses was a bare "failed" line on every pass that never said why (ucp-2587).
@test "reap: a close notes refuses logs its error once, row left started" {
  pr_item MERGED
  echo 'error: fix crash has 2 open child row(s) (gm-7, gm-8); finish them first' > "$NOTES_FIXTURE/ptask.done.fail"
  run cmd_reap
  assert_success
  refute_output --partial 'closed game'
  assert_equal "$(qfield "$(ls "$AGENT_QUEUE_DIR"/done/*/*-fix-crash.md)" status)" ok
  grep -qF 'closing game row fix crash failed: fix crash has 2 open child row(s) (gm-7, gm-8)' "$FLEET_DISPATCH_DIR"/log.md || fail "no reason logged: $(cat "$FLEET_DISPATCH_DIR"/log.md)"
  run close_row fix-crash
  run close_row fix-crash
  assert_equal "$(grep -c 'closing game row fix crash failed' "$FLEET_DISPATCH_DIR"/log.md)" 1
  assert_not_called 'notes --profile bnb ptask game --agent add'
  grep -qF -- '- [/] fix crash' "$NOTES_FIXTURE/rows.game.agent" || fail "row moved"
  # The error changing (a child closed) is the same fact: no new line.
  echo 'error: fix crash has 1 open child row(s) (gm-8); finish them first' > "$NOTES_FIXTURE/ptask.done.fail"
  run close_row fix-crash
  assert_equal "$(grep -c 'closing game row fix crash failed' "$FLEET_DISPATCH_DIR"/log.md)" 1
  # Past the orphan window it reaches the agent board as a red once.
  DISPATCH_ORPHAN_HOURS=0
  run close_row fix-crash
  run close_row fix-crash
  assert_equal "$(grep -c 'ptask game --agent add chore(board): dispatch cannot close game row fix crash' "$NOTES_FIXTURE/calls.log")" 1
  # Once notes accepts the close, the row closes and the stuck marker goes.
  assert [ -e "$FLEET_DISPATCH_DIR/stuck/fix-crash" ]
  rm "$NOTES_FIXTURE/ptask.done.fail"
  run close_row fix-crash
  assert_output --partial 'closed game: fix crash'
  assert [ ! -e "$FLEET_DISPATCH_DIR/stuck/fix-crash" ]
  grep -qF -- '- [x] fix crash' "$NOTES_FIXTURE/rows.game.agent" || fail "row not closed"
}

@test "reap: a gone session's open PR moves its item to review once, row untouched" {
  pr_item OPEN
  run cmd_reap
  assert_output --partial 'review queue item fix-crash (PR o/game#12 open'
  assert_equal "$(agent-queue show fix-crash --json | jq -r .state)" review
  run cmd_reap
  refute_output --partial 'review queue item'
  assert_equal "$(agent-queue show fix-crash --json | jq -r .state)" review
  grep -qF -- '- [/] fix crash' "$NOTES_FIXTURE/rows.game.agent" || fail "row moved"
}

# 2026-11-08 to 11-10: fix-traefik's home-config PR was open on Forgejo, and every reap pass asked gh,
# which sees only the GitHub mirror, and logged "could not read" (270 lines).
@test "reap: a Forgejo-canonical repo's PR is read from its Forgejo API, never gh: merged closes the item and row" {
  fj_item merged success
  run cmd_reap
  assert_success
  assert_output --partial 'closed game: fix crash (queue item fix-crash, PR o/game#12 merged)'
  f=$(ls "$AGENT_QUEUE_DIR"/done/*/*-fix-crash.md)
  assert_equal "$(qfield "$f" status) $(qfield "$f" merged)" "ok $OID"
  run grep -c '^gh pr view' "$NOTES_FIXTURE/calls.log"
  assert_output 0
  grep -qx 'https://git.example.test/api/v1/repos/o/game/pulls/12' "$NOTES_FIXTURE/fj.urls" || fail "Forgejo not asked"
  run grep -c sekret-token "$NOTES_FIXTURE/fj.urls"
  assert_output 0
  # every read, the checks too, carries the token on stdin, and rbw is asked once
  run grep -vc 'header = "Authorization: token sekret-token"' "$NOTES_FIXTURE/fj.auth"
  assert_output 0
  grep -q '/commits/1111111111111111111111111111111111111111/statuses' "$NOTES_FIXTURE/fj.auth" || fail "checks not read"
  run grep -c 'rbw get forgejo_repo_admin' "$RBW_FIXTURE/calls.log"
  assert_output 1
}

@test "reap: a Forgejo PR open parks its item in review, then its red check gets a fix-ci owner; closed fails it" {
  fj_item open success
  run cmd_reap
  assert_output --partial 'review queue item fix-crash (PR o/game#12 open'
  # a warning is a pass, as Forgejo's combined state reads it: a lander, never fix-ci
  jq -c '.[0].status = "warning"' "$NOTES_FIXTURE/fj.status" > "$NOTES_FIXTURE/s" && mv "$NOTES_FIXTURE/s" "$NOTES_FIXTURE/fj.status"
  run cmd_reap
  refute_output --partial 'fix-ci'
  assert_output --partial 'land queue item fix-crash (PR o/game#12 green at 111111111111, try 1 of 2)'
  agent-queue move fix-crash running >/dev/null; agent-queue set fix-crash session=lab:game-agent-1 >/dev/null; agent-queue move fix-crash review >/dev/null
  jq -cn '[{id: 2, status: "failure", context: "checks / test"}, {id: 1, status: "success", context: "checks / lint"}]' > "$NOTES_FIXTURE/fj.status"
  run cmd_reap
  assert_output --partial 'fix-ci queue item fix-crash (PR o/game#12 red at 111111111111, try 1 of 2)'
  agent-queue move fix-crash running >/dev/null; agent-queue set fix-crash session=lab:game-agent-1 >/dev/null
  fj_pr closed
  run cmd_reap
  assert_output --partial 'failed queue item fix-crash (PR o/game#12 closed unmerged)'
}

@test "reap: a Forgejo PR on a host not listed is never asked (no token leaves) and the item is left; a bare pr: needs its Item stamp" {
  fj_item merged success
  SO_FORGEJO_HOSTS=git.other.test run cmd_reap
  assert_equal "$(agent-queue show fix-crash --json | jq -r .state)" running
  [ ! -e "$NOTES_FIXTURE/fj.urls" ] || fail "an unlisted host was called"
  grep -q 'queue item fix-crash left: could not read PR o/game#12' "$FLEET_DISPATCH_DIR"/log.md || fail "no reason logged"
  # a bare number is read from the project's checkout, and only a PR whose body stamps the item counts
  agent-queue set fix-crash pr=12 >/dev/null
  fj_pr merged "$OID" 'Item: other-item'
  run cmd_reap
  assert_equal "$(agent-queue show fix-crash --json | jq -r .state)" running
  fj_pr merged
  run cmd_reap
  assert_equal "$(qfield "$(ls "$AGENT_QUEUE_DIR"/done/*/*-fix-crash.md)" status)" ok
}

# 2026-11-29: a headless run parked its item in review on a red PR, its pane the replay viewer, and
# reap read that live pane as the owner, so no fix-ci came for 4 days (ar-4101, ar-4026, #3557).
@test "reap: a headless run's red PR parked in review on its replay gets a fix-ci owner and the replay closes; a live pane with no replay mark, or a report with no PR, keeps it" {
  pr_item OPEN
  printf '%s\n' '{"harnesses": {"paid": {"launcher": "opencode", "sandbox": "pub"}}}' > "$SANDBOX/harnesses.json"
  HARNESSES="$SANDBOX/harnesses.json"
  stub tmux-close 'echo "tmux-close $*" >> "$NOTES_FIXTURE/calls.log"'
  stub agent-panel 'exit 0'
  sed -i 's/^agent: claude/agent: paid/' "$AGENT_QUEUE_DIR"/running/*-fix-crash.md
  fix_ended 1111111111111111111111111111111111111111 FAIL
  echo game-agent-1 > "$NOTES_FIXTURE/tmux.sessions.lab"
  # NEGATIVE CONTROL: the same live pane with no replay record or mark is a session that may still own it.
  run cmd_reap
  assert_success
  assert_equal "$(agent-queue show fix-crash --json | jq -r .state)" review
  mkdir -p "$FLEET_DISPATCH_DIR/replay"
  printf 'lab\tgame-agent-1\t\n' > "$FLEET_DISPATCH_DIR/replay/fix-crash@game-agent-1"
  echo fix-crash > "$NOTES_FIXTURE/tmux.option.game-agent-1.@headless"
  run cmd_reap
  assert_success
  assert_output --partial 'fix-ci queue item fix-crash (PR o/game#12 red at 111111111111, try 1 of 2)'
  assert_equal "$(agent-queue show fix-crash --json | jq -r .state)" queued
  assert_called "tmux-close -L lab session game-agent-1"
  [ ! -e "$FLEET_DISPATCH_DIR/replay/fix-crash@game-agent-1" ] || fail "the replay's record outlived its close"
  # NEGATIVE CONTROL: a report-only run parked in review (no PR) on its replay waits for its review, never closed ok.
  started_item rep lab:game-agent-rep '' '' human review
  sed -i 's/^agent: claude/agent: paid/' "$AGENT_QUEUE_DIR"/review/*-rep.md
  agent-queue set rep report=/tmp/rep.md >/dev/null
  printf 'lab\tgame-agent-rep\t\n' > "$FLEET_DISPATCH_DIR/replay/rep@game-agent-rep"
  echo rep > "$NOTES_FIXTURE/tmux.option.game-agent-rep.@headless"
  echo game-agent-rep >> "$NOTES_FIXTURE/tmux.sessions.lab"
  run cmd_reap
  assert_success
  assert_equal "$(agent-queue show rep --json | jq -r .state)" review
  assert_not_called "tmux-close -L lab session game-agent-rep"
}

# 2026-11-09: 16 of 20 PRs parked in review were red and nothing restarted them.
@test "reap: a red PR parked in review gets a fix-ci owner twice per head, then one agent row, no page (ar-4765); a new head starts again" {
  local h1=1111111111111111111111111111111111111111 h2=2222222222222222222222222222222222222222
  pr_item OPEN
  run cmd_reap
  assert_output --partial 'review queue item fix-crash'
  # checks still running or none: it stays parked, no owner
  for ci in PENDING NONE; do
    fix_ended "$h1" "$ci"
    run cmd_reap
    assert_success
    assert_equal "$(agent-queue show fix-crash --json | jq -r .state)" review
  done
  fix_ended "$h1" FAIL
  agent-queue set fix-crash mode=plan >/dev/null
  run cmd_reap
  assert_success
  assert_output --partial "fix-ci queue item fix-crash (PR o/game#12 red at ${h1:0:12}, try 1 of 2)"
  assert_equal "$(agent-queue show fix-crash --json | jq -r '[.state, .fix_tries, .mode] | join("|")')" "queued|1 $h1|oneshot"
  # its brief is the fix, on the PR's own branch, and it never merges
  run item_brief "$(agent-queue show fix-crash --json)"
  assert_line --index 0 '/fix-ci o/game#12'
  assert_output --partial 'gh pr checkout 12 -R o/game'
  assert_output --partial 'fix-ci try 1 of 2'
  assert_output --partial 'run agent-queue move fix-crash review'
  refute_output --partial 'Run agent-land in the foreground'
  echo '{"harnesses": {"opencode": {"headless": true}}}' > "$SANDBOX/h.json"; HARNESSES=$SANDBOX/h.json
  run item_brief "$(agent-queue show fix-crash --json)" opencode
  assert_line --index 0 'Read ~/.claude/skills/fix-ci/SKILL.md and follow it for PR o/game#12.'
  # the fix session pushed and it is red again: the second try
  fix_ended "$h2" FAIL
  run cmd_reap
  assert_output --partial 'try 2 of 2'
  # spent: one #red #escalate row on the project's agent board, the item left parked on its PR.
  # NEGATIVE CONTROL: before ar-4765 this was a human-sheet row and a page.
  fix_ended "$h2" FAIL
  run cmd_reap
  assert_output --partial 'agent row for queue item fix-crash (PR o/game#12 red after 2 fix-ci tries, on the game board)'
  assert_equal "$(agent-queue show fix-crash --json | jq -r '[.state, .fix_human] | join("|")')" "review|$h2 fix"
  assert_called "notes --profile bnb ptask game --agent add fix(ci): PR o/game#12 is red at ${h2:0:12} after 2 fix-ci tries; fix it or close it (queue item fix-crash) #red #escalate #size/s"
  run cmd_reap
  refute_output --partial 'fix-crash'
  assert_equal "$(grep -c 'ptask game --agent add fix(ci)' "$NOTES_FIXTURE/calls.log")" 1
  assert_equal "$(grep -c 'ptask game add' "$NOTES_FIXTURE/calls.log")" 0
  assert_equal "$(grep -c 'agent-notify' "$NOTES_FIXTURE/calls.log")" 0
  # a push moved the head and it is red: the count starts again
  fix_ended "$h1" FAIL
  run cmd_reap
  assert_output --partial 'try 1 of 2'
  assert_equal "$(agent-queue show fix-crash --json | jq -r '[.state, .fix_human // ""] | join("|")')" "queued|"
}

# 2026-11-25: #3516, #3538 and #3576 read red with every job cancelled at ~617s on starved runners. fix-ci
# may not rerun a timeout and found nothing to fix, so each spent two tries and sat escalated.
@test "reap: a PR red on runner timeouts only gets its failed jobs rerun once per head, no fix try; still cut after it, fix-ci" {
  local h1=1111111111111111111111111111111111111111 h2=2222222222222222222222222222222222222222
  pr_item OPEN
  run cmd_reap
  fix_ended "$h1" INFRA MERGEABLE 101,102
  run cmd_reap
  assert_success
  assert_output --partial "rerun queue item fix-crash (PR o/game#12 red at ${h1:0:12} on runner timeouts, run 101 102)"
  assert_called "gh run rerun 101 --failed -R o/game"
  assert_called "gh run rerun 102 --failed -R o/game"
  assert_equal "$(agent-queue show fix-crash --json | jq -r '[.state, .rerun_tries, .fix_tries // "", .pr_owner // ""] | join("|")')" "review|1 $h1||"
  # the rerun runs: still parked
  fix_ended "$h1" PENDING
  run cmd_reap
  assert_equal "$(agent-queue show fix-crash --json | jq -r .state)" review
  # NEGATIVE CONTROL: cut again at the same head, the code may hang, so it is fix-ci's red and no second rerun
  fix_ended "$h1" INFRA MERGEABLE 103
  run cmd_reap
  assert_output --partial "fix-ci queue item fix-crash (PR o/game#12 red at ${h1:0:12}, try 1 of 2)"
  refute_output --partial 'rerun queue item'
  assert_equal "$(grep -c 'gh run rerun 103' "$NOTES_FIXTURE/calls.log")" 0
  # an item already escalated at a head, as the 2026-11-25 three were, still gets that head's one rerun
  agent-queue set fix-crash "fix_human=$h2 fix" "fix_tries=2 $h2" >/dev/null
  fix_ended "$h2" INFRA MERGEABLE 104
  run cmd_reap
  assert_output --partial "rerun queue item fix-crash (PR o/game#12 red at ${h2:0:12} on runner timeouts, run 104)"
  assert_called "gh run rerun 104 --failed -R o/game"
}

# 2026-11-29: 21 of the last 40 playground heads given a fix-ci try were red only on the merge gate's
# "re-gate: main changed" line (#3227 spent 7), which the train's next gate clears and no fix can (ar-6427).
@test "reap: a PR red only on the merge gate's re-gate waits on the gate with no fix try, read once a head; past the wait, fix-ci" {
  local h1=1111111111111111111111111111111111111111
  pr_item OPEN
  run cmd_reap
  regate_gh
  ann 51 're-gate: main changed Assets/A.cs that EditMode depends on since run 9 tested abc123'
  fix_ended "$h1" FAIL MERGEABLE 7 51
  run cmd_reap
  assert_success
  refute_output --partial 'fix-ci queue item'
  assert_equal "$(agent-queue show fix-crash --json | jq -r '[.state, .fix_tries // "", .pr_owner // "", (.regate_wait | split(" ") | [.[0], .[2]] | join(" "))] | join("|")')" "review|||$h1 51"
  assert_equal "$(agent-queue show fix-crash --json | jq -r .note)" "PR o/game#12 waits on the merge gate's re-gate at ${h1:0:12}: red only on main moving under its green gate; fix-ci takes it after 12h"
  # the next pass reads the stamp, not the annotations, and says nothing again
  run cmd_reap
  assert_equal "$(grep -c 'check-runs/51/annotations' "$NOTES_FIXTURE/calls.log")" 1
  assert_equal "$(agent-queue show fix-crash --json | jq -r '[.state, .fix_tries // ""] | join("|")')" 'review|'
  # the gate ran again and main had moved again: a new job, the same wait
  local t; t=$(agent-queue show fix-crash --json | jq -r '.regate_wait | split(" ")[1]')
  ann 61 're-gate: main changed Assets/B.cs that EditMode depends on since run 10 tested abc124'
  fix_ended "$h1" FAIL MERGEABLE 8 61
  run cmd_reap
  assert_equal "$(agent-queue show fix-crash --json | jq -r '[.state, .regate_wait] | join("|")')" "review|$h1 $t 61"
  # NEGATIVE CONTROL: a wait past DISPATCH_REGATE_HOURS (a member the train dropped) is fix-ci's
  agent-queue set fix-crash "regate_wait=$h1 $(($(date +%s) - 13 * 3600)) 61" >/dev/null
  run cmd_reap
  assert_output --partial "fix-ci queue item fix-crash (PR o/game#12 red at ${h1:0:12}, try 1 of 2)"
}

@test "reap: a re-gate red beside a real failure, or a real red alone, still spends a fix-ci try" {
  local h1=1111111111111111111111111111111111111111 h2=2222222222222222222222222222222222222222
  pr_item OPEN
  run cmd_reap
  regate_gh
  # NEGATIVE CONTROL: the gate line is a re-gate, and a test job is red too
  ann 51 're-gate: main changed Assets/A.cs that EditMode depends on since run 9 tested abc123' 'a Checks job ended failure'
  ann 52 'Expected 3 but was 4'
  fix_ended "$h1" FAIL MERGEABLE 7 51,52
  run cmd_reap
  assert_output --partial "fix-ci queue item fix-crash (PR o/game#12 red at ${h1:0:12}, try 1 of 2)"
  assert_equal "$(agent-queue show fix-crash --json | jq -r .regate_wait)" "$h1 - 51,52"
  # NEGATIVE CONTROL: a real test red, no gate line at all
  ann 53 'Expected 3 but was 4'
  fix_ended "$h2" FAIL MERGEABLE 8 53
  run cmd_reap
  assert_output --partial "fix-ci queue item fix-crash (PR o/game#12 red at ${h2:0:12}"
}

# ucp-486 and ucp-486-finish-landing both named #2127 (set pr= is never refused) and each got an owner.
@test "reap: two items parked on one PR get one owner, the one queued first; the other stays in review, said once" {
  local h1=1111111111111111111111111111111111111111
  pr_item OPEN
  run cmd_reap
  started_item twin lab:game-agent-1 '' '' human review
  agent-queue set twin pr=o/game#12 >/dev/null
  fix_ended "$h1" FAIL
  run cmd_reap
  assert_output --partial "fix-ci queue item fix-crash (PR o/game#12 red at ${h1:0:12}, try 1 of 2)"
  refute_output --partial 'fix-ci queue item twin'
  assert_equal "$(agent-queue show twin --json | jq -r '[.state, .fix_tries // "", .note] | join("|")')" 'review||PR o/game#12 is worked by queue item fix-crash'
  run cmd_reap
  refute_output --partial 'fix-ci queue item twin'
  assert_equal "$(grep -c 'queue item twin: PR o/game#12 red .*, left to queue item fix-crash' "$LOG")" 1
  # NEGATIVE CONTROL: on a PR of its own, the twin gets its owner
  agent-queue set twin pr=o/game#13 >/dev/null
  run cmd_reap
  assert_output --partial 'fix-ci queue item twin (PR o/game#13'
}

@test "reap: a spent PR whose agent board refuses the row keeps its old stamp, so the next pass files it" {
  local h1=1111111111111111111111111111111111111111
  pr_item OPEN
  run cmd_reap
  touch "$NOTES_FIXTURE/refuse.game"
  for _ in 1 2 3; do fix_ended "$h1" FAIL; run cmd_reap; done
  assert_output --partial 'agent row for queue item fix-crash (PR o/game#12 red after 2 fix-ci tries, not filed: the game board did not take the row (notes exit 1))'
  assert_equal "$(agent-queue show fix-crash --json | jq -r '.fix_human // ""')" ""
  rm "$NOTES_FIXTURE/refuse.game"
  fix_ended "$h1" FAIL; run cmd_reap
  assert_output --partial 'agent row for queue item fix-crash (PR o/game#12 red after 2 fix-ci tries, on the game board)'
  assert_equal "$(agent-queue show fix-crash --json | jq -r .fix_human)" "$h1 fix"
  fix_ended "$h1" FAIL; run cmd_reap
  refute_output --partial 'fix-crash'
}

# ar-4229 (2026-11-23): its green PR got a lander while ask yaEAMh, which an earlier run of it posted with no --task, held the merge.
@test "reap: a green parked PR whose run posted an untagged ask gets no lander: the item goes back to its row behind that ask (ar-4892)" {
  local h1=1111111111111111111111111111111111111111 it id x
  pr_item OPEN
  agent-queue claim fix-crash --sid run-2 >/dev/null
  run cmd_reap
  assert_output --partial 'review queue item fix-crash (PR o/game#12 open'
  # NEGATIVE CONTROL: an untagged ask from a session that never ran it, or its run's ask filed for another task, holds nothing
  x=$(CLAUDE_CODE_SESSION_ID=else-9 agent-ask post --project game --options 'a=yes|b=no' 'something else?')
  o=$(CLAUDE_CODE_SESSION_ID=run-2 agent-ask post --project game --task other-x --options 'a=yes|b=no' 'about other-x?')
  it=$(agent-queue show fix-crash --json)
  run item_ask fix-crash "$it"
  assert_success
  assert_output ''
  # One open question per session (#990): the other-x ask closes before the run asks its own.
  agent-ask cancel "$o" superseded >/dev/null
  # Its run's own untagged ask holds it, on whatever project the run filed it (yaEAMh was home-config, its item agent-runtime).
  id=$(CLAUDE_CODE_SESSION_ID=run-2 agent-ask post --project tools --options 'land=land it|close=close it' 'land or close o/game#12?')
  run item_ask fix-crash "$it"
  assert_output "$id=land+close"
  # An ask the item names (ask:) still comes before an untagged one.
  run item_ask fix-crash "$(jq --arg x "$x" '.ask = $x' <<<"$it")"
  assert_output "$x=a+b"
  fix_ended "$h1" PASS
  run cmd_reap
  assert_success
  assert_output --partial "returned queue item fix-crash to its board row behind ask $id"
  refute_output --partial 'land queue item fix-crash'
}

# ar-2589: #2182's fix-ci tries were spent on a superseded red at 4bbda5c; that head read green and sat in review, ownerless.
@test "reap: a head whose fix-ci tries were escalated and then reads green gets a lander, once its land tries are its own" {
  local h1=1111111111111111111111111111111111111111
  pr_item OPEN
  run cmd_reap
  for _ in 1 2 3; do fix_ended "$h1" FAIL; run cmd_reap; done
  assert_output --partial 'agent row for queue item fix-crash (PR o/game#12 red after 2 fix-ci tries'
  fix_ended "$h1" PASS
  run cmd_reap
  assert_output --partial "land queue item fix-crash (PR o/game#12 green at ${h1:0:12}, try 1 of 2)"
  assert_equal "$(agent-queue show fix-crash --json | jq -r '[.state, .pr_owner, .fix_human] | join("|")')" "queued|land|$h1 fix"
  run item_brief "$(agent-queue show fix-crash --json)"
  refute_output --partial '/fix-ci'
  # its lands spent at that head too: one more row, then quiet on either color
  fix_ended "$h1" PASS; run cmd_reap
  fix_ended "$h1" PASS; run cmd_reap
  assert_output --partial 'agent row for queue item fix-crash (PR o/game#12 green after 2 land tries'
  assert_equal "$(agent-queue show fix-crash --json | jq -r .fix_human)" "$h1 fix land"
  for ci in PASS FAIL; do
    fix_ended "$h1" "$ci"; run cmd_reap
    refute_output --partial 'fix-crash'
  done
  # a stamp from before it named owners (the head alone, as #2182's was) still quiets only the spent owner
  local h2=2222222222222222222222222222222222222222
  agent-queue set fix-crash "fix_human=$h2" "fix_tries=2 $h2" land_tries= >/dev/null
  fix_ended "$h2" FAIL; run cmd_reap
  refute_output --partial 'fix-crash'
  fix_ended "$h2" PASS; run cmd_reap
  assert_output --partial "land queue item fix-crash (PR o/game#12 green at ${h2:0:12}, try 1 of 2)"
  # its lander carries the stamp written out, so the hub reads its owners as this pass did
  assert_equal "$(agent-queue show fix-crash --json | jq -r .fix_human)" "$h2 fix"
  fix_ended "$h2" PASS; run cmd_reap
  fix_ended "$h2" PASS; run cmd_reap
  assert_output --partial 'agent row for queue item fix-crash (PR o/game#12 green after 2 land tries'
  assert_equal "$(agent-queue show fix-crash --json | jq -r .fix_human)" "$h2 fix land"
}

# One case table for the rule, read by hub-core's queue::fix_human_escalated test too, so the hub cannot diverge from dispatch.
@test "fix_human_escalated: every row of tests/fixtures/fix-human-stamp.tsv" {
  local n=0 bad='' stamp owner head want case got out
  while IFS=$'\t' read -r stamp owner head want case; do
    [ "$stamp" != - ] || stamp=''
    if out=$(fix_human_escalated "$stamp" "$owner" "$head"); then got=yes; else got=no; fi
    [ "$got" = "$want" ] || bad="$bad'$stamp' $owner at $head -> $got (want $want): $case"$'\n'
    # own_parked_pr keeps a stamp for this head by its printed owners, and clears one for another head
    if [ "${stamp%% *}" = "$head" ]; then want=owners; else want=none; fi
    [ -n "$out" ] && got=owners || got=none
    [ "$got" = "$want" ] || bad="$bad'$stamp' $owner at $head printed $got (want $want): $case"$'\n'
    n=$((n + 1))
  done < <(grep -v '^#' "$REPO_ROOT/tests/fixtures/fix-human-stamp.tsv" | grep -v '^$')
  [ "$n" -ge 14 ] || fail "the fixture lost its rows: $n"
  [ -z "$bad" ] || fail "$bad"
}

# 2026-11-12: 26 items sat in review, 11 of them on green PRs nobody was asked to merge.
@test "reap: a green PR parked in review gets a lander twice per head, then one agent row; red and green keep their own counts" {
  local h1=1111111111111111111111111111111111111111 h2=2222222222222222222222222222222222222222
  pr_item OPEN
  run cmd_reap
  assert_output --partial 'review queue item fix-crash'
  fix_ended "$h1" PASS
  run cmd_reap
  assert_success
  assert_output --partial "land queue item fix-crash (PR o/game#12 green at ${h1:0:12}, try 1 of 2)"
  assert_equal "$(agent-queue show fix-crash --json | jq -r '[.state, .land_tries, .pr_owner, .mode, .fix_tries // ""] | join("|")')" "queued|1 $h1|land|oneshot|"
  # its brief decides it: land through agent-land, close with a reason, or ask; never fix-ci
  run item_brief "$(agent-queue show fix-crash --json)"
  assert_line --index 0 --partial 'Its PR o/game#12 is open and green at 111111111111'
  assert_output --partial 'ingest-prs/SKILL.md'
  assert_output --partial 'agent-land 12 --repo o/game --item fix-crash'
  assert_output --partial 'fleet-dispatch item-tier fix-crash'
  assert_output --partial 'never deleting the branch'
  refute_output --partial '/fix-ci'
  # the lander pushed a base merge and it went red: fix-ci owns that head, on its own count
  fix_ended "$h2" FAIL
  run cmd_reap
  assert_output --partial "fix-ci queue item fix-crash (PR o/game#12 red at ${h2:0:12}, try 1 of 2)"
  assert_equal "$(agent-queue show fix-crash --json | jq -r '[.pr_owner, .land_tries] | join("|")')" "fix|1 $h1"
  run item_brief "$(agent-queue show fix-crash --json)"
  assert_line --index 0 '/fix-ci o/game#12'
  # green again and the lander ended without landing, twice: one agent row, then quiet
  fix_ended "$h2" PASS
  run cmd_reap
  assert_output --partial 'land queue item fix-crash (PR o/game#12 green at 222222222222, try 2 of 2)'
  fix_ended "$h2" PASS
  run cmd_reap
  assert_output --partial 'agent row for queue item fix-crash (PR o/game#12 green after 2 land tries, on the game board)'
  assert_called "notes --profile bnb ptask game --agent add chore(review): PR o/game#12 is green at ${h2:0:12} after 2 land tries; land it"
  run cmd_reap
  refute_output --partial 'fix-crash'
  assert_equal "$(agent-queue show fix-crash --json | jq -r .state)" review
  # a pushed red head: both counts start again, so its green after fix-ci gets a lander, not a second row
  fix_ended 3333333333333333333333333333333333333333 FAIL
  run cmd_reap
  assert_output --partial 'fix-ci queue item fix-crash (PR o/game#12 red at 333333333333, try 1 of 2)'
  fix_ended 4444444444444444444444444444444444444444 PASS
  run cmd_reap
  assert_output --partial 'land queue item fix-crash (PR o/game#12 green at 444444444444, try 1 of 2)'
}

# ar-3741: a PR in conflict with its base runs no checks, so it read NONE and sat in review with no owner.
@test "reap: takeover: a PR in conflict with its base gets a lander told to merge the base in, whatever its checks read" {
  local h1=1111111111111111111111111111111111111111
  pr_item OPEN
  stub model-lane 'echo "model-lane $*" >> "$NOTES_FIXTURE/calls.log"; echo "{\"dispatch_model\":\"opus\"}"'
  run cmd_reap
  # mergeable, checks not finished: still parked, no owner
  fix_ended "$h1" "NONE MERGEABLE"
  run cmd_reap
  assert_equal "$(agent-queue show fix-crash --json | jq -r .state)" review
  fix_ended "$h1" "NONE CONFLICTING"
  agent-queue set fix-crash lane_run=r-cfl >/dev/null
  run cmd_reap
  assert_success
  assert_output --partial "land queue item fix-crash (PR o/game#12 in conflict with its base at ${h1:0:12}, try 1 of 2)"
  # A conflict is the run's own: it rates redo, with its cause (ar-4725).
  assert_called 'model-lane outcome r-cfl redo --cause conflict'
  assert_equal "$(agent-queue show fix-crash --json | jq -r '[.state, .pr_owner, .land_tries] | join("|")')" "queued|land|1 $h1 conflict"
  run item_brief "$(agent-queue show fix-crash --json)"
  assert_line --index 0 --partial 'Its PR o/game#12 is open and in conflict with its base at 111111111111'
  assert_output --partial 'merge its base into its branch and resolve the conflicts'
  assert_output --partial 'agent-land 12 --repo o/game --item fix-crash'
  refute_output --partial 'open and green'
  # red and in conflict: the conflict first, on the lander's count
  fix_ended "$h1" "FAIL CONFLICTING"
  run cmd_reap
  assert_output --partial "land queue item fix-crash (PR o/game#12 in conflict with its base at ${h1:0:12}, try 2 of 2)"
  fix_ended "$h1" "FAIL CONFLICTING"
  run cmd_reap
  assert_output --partial 'agent row for queue item fix-crash (PR o/game#12 in conflict with its base after 2 land tries'
  assert_called "notes --profile bnb ptask game --agent add chore(review): PR o/game#12 is in conflict with its base at ${h1:0:12} after 2 land tries; land it"
}

# takeover_item -- a running item on a gone session with no PR, whose Stop hook pushed branch work to
# origin at a commit main lacks (WORK); BASE is main's head. The branch is gone from the checkout.
takeover_item() {
  g() { git -C "$SANDBOX/repos/game" -c user.name=t -c user.email=t@t "$@"; }
  git init -q --bare "$SANDBOX/origin.git"
  git -c init.defaultBranch=main init -q "$SANDBOX/repos/game"
  g commit -q --allow-empty -m base
  g remote add origin "$SANDBOX/origin.git"
  g push -q origin HEAD:main
  BASE=$(g rev-parse HEAD)
  g checkout -q -b work
  g commit -q --allow-empty -m work
  g push -q origin work
  WORK=$(g rev-parse HEAD)
  g checkout -q main
  g branch -q -D work
  project game beta "$SANDBOX/repos/game"
  started_item tk lab:game-agent-1
  agent-queue set tk "branch=work@$WORK" >/dev/null
}

@test "reap: takeover: an item with no PR whose session pushed work its trunk lacks is requeued from that branch twice, then fails" {
  takeover_item
  stub model-lane 'echo "model-lane $*" >> "$NOTES_FIXTURE/calls.log"; echo "{\"dispatch_model\":\"opus\"}"'
  agent-queue set tk lane_run=r-tk >/dev/null
  run cmd_reap
  assert_success
  assert_output --partial "takeover queue item tk (branch work at ${WORK:0:12}, try 1 of 2)"
  assert_called 'model-lane outcome r-tk redo --cause takeover'
  assert_equal "$(agent-queue show tk --json | jq -r '[.state, .salvage, .takeover_tries] | join("|")')" "queued|work@$WORK|1"
  assert_equal "$(agent-queue show tk --json | jq -r .note)" "session game-agent-1 ended with its work on branch work at ${WORK:0:12}, not on origin/main; requeued from it (takeover 1 of 2)"
  run item_brief "$(agent-queue show tk --json)"
  assert_output --partial "left its unfinished work on branch work at $WORK on origin"
  # the taker ended too without closing it: the second try, then it fails as before
  for _ in 2 3; do
    agent-queue move tk running >/dev/null
    agent-queue set tk session=lab:game-agent-1 >/dev/null
    run cmd_reap
  done
  assert_output --partial 'failed queue item tk'
  assert_equal "$(agent-queue show tk --json | jq -r .takeover_tries)" 2
  grep -q "queue item tk requeued from branch work at ${WORK:0:12} (takeover 2 of 2)" "$FLEET_DISPATCH_DIR"/log.md || fail "second takeover not logged"
}

@test "reap: takeover: a branch with nothing to land, or one its checkout cannot fetch, fails the item as before" {
  takeover_item
  agent-queue set tk "branch=work@$BASE" >/dev/null
  started_item gone lab:game-agent-2
  agent-queue set gone "branch=gone@0123456789abcdef0123456789abcdef01234567" >/dev/null
  run cmd_reap
  assert_success
  assert_output --partial 'failed queue item tk'
  assert_output --partial 'failed queue item gone'
  refute_output --partial 'takeover queue item'
}

# branch_item <state> [head] -- takeover_item's item `tk`, whose session pushed branch `work` and opened PR
# o/game#7 from it without recording it; the gh stub lists PRs 3 (closed) and 7 (<state>, at <head>, default the
# pushed sha) by that head and reads #7 as <state>.
branch_item() {
  takeover_item
  printf '%s %s\n' "$1" "$WORK" > "$NOTES_FIXTURE/pr.state"
  stub gh 'printf "gh %s\n" "$*" >> "$NOTES_FIXTURE/calls.log"
case "$*" in
"pr list --head work --state all --json number,url,state,headRefOid") echo "[{\"number\":3,\"url\":\"https://github.com/o/game/pull/3\",\"state\":\"CLOSED\",\"headRefOid\":\"'"$WORK"'\"},{\"number\":7,\"url\":\"https://github.com/o/game/pull/7\",\"state\":\"'"$1"'\",\"headRefOid\":\"'"${2:-$WORK}"'\"}]" ;;
"pr list"*) echo "[]" ;;
*) [ -s "$NOTES_FIXTURE/pr.state" ] && cat "$NOTES_FIXTURE/pr.state" ;;
esac'
}

@test "reap: a session that opened a PR from its pushed branch and never recorded it settles by that PR, not by a takeover" {
  branch_item OPEN
  run cmd_reap
  assert_success
  assert_output --partial 'review queue item tk (PR o/game#7 open'
  refute_output --partial 'takeover queue item'
  assert_equal "$(agent-queue show tk --json | jq -r '[.state, .pr] | join("|")')" "review|o/game#7"
  grep -qF "its branch's PR o/game#7 recorded" "$FLEET_DISPATCH_DIR"/log.md || fail "recorded PR not logged"
  assert_equal "$(grep -c 'action reaped --from game --item tk' "$NOTES_FIXTURE/calls.log")" 1
}

@test "reap: the branch's merged PR closes the item ok with merged:" {
  branch_item MERGED
  git -C "$SANDBOX/repos/game" push -q origin "$WORK:refs/heads/main"
  run cmd_reap
  assert_equal "$(agent-queue show tk --json | jq -r '[.state, .status, .pr, .merged] | join("|")')" "done|ok|o/game#7|$WORK"
}

@test "reap: a PR at an older head than the branch's pushed work is no proof for it: the work is taken over" {
  branch_item MERGED 0123456789abcdef0123456789abcdef01234567
  run cmd_reap
  assert_output --partial "takeover queue item tk (branch work at ${WORK:0:12}"
  assert_equal "$(agent-queue show tk --json | jq -r '.pr // ""')" ""
}

@test "reap: a PR closed unmerged is no proof for the branch's work either: it is taken over, not failed" {
  branch_item CLOSED
  run cmd_reap
  assert_output --partial "takeover queue item tk (branch work at ${WORK:0:12}"
  assert_equal "$(agent-queue show tk --json | jq -r '.pr // ""')" ""
}

@test "reap: a branch no PR was opened from still takes over, and a Forgejo checkout is not read through gh" {
  branch_item OPEN
  stub gh 'printf "gh %s\n" "$*" >> "$NOTES_FIXTURE/calls.log"; echo "[]"'
  run cmd_reap
  assert_output --partial "takeover queue item tk (branch work at ${WORK:0:12}"
  assert_equal "$(agent-queue show tk --json | jq -r '.pr // ""')" ""
  mkdir -p "$SANDBOX/repos/game/.forgejo/workflows"; : > "$SANDBOX/repos/game/.forgejo/workflows/mirror-to-github.yaml"
  : > "$NOTES_FIXTURE/calls.log"
  run branch_pr "$(agent-queue show tk --json)"
  assert_failure
  assert_not_called 'gh pr list'
}

# fj_branch_item -- branch_item's `tk` on a Forgejo-canonical checkout; fj_list <PR json>... sets what its API lists (page 1).
fj_branch_item() {
  branch_item OPEN
  mkdir -p "$SANDBOX/repos/game/.forgejo/workflows"; : > "$SANDBOX/repos/game/.forgejo/workflows/mirror-to-github.yaml"
  git -C "$SANDBOX/repos/game" remote add forgejo https://git.example.test/o/game.git
  export SO_CURL=curl-fj SO_FORGEJO_HOSTS=git.example.test
  printf 'sekret-token' > "$RBW_FIXTURE/forgejo_repo_admin"
  stub curl-fj 'url=${*: -1}; printf "%s\n" "$url" >> "$NOTES_FIXTURE/fj.urls"; cat >/dev/null
case "$url" in */pulls\?state=all*) cat "$NOTES_FIXTURE/fj.list" ;; *) exit 22 ;; esac'
  : > "$NOTES_FIXTURE/calls.log"
}
fj_list() { printf '[%s]' "$(IFS=,; echo "$*")" > "$NOTES_FIXTURE/fj.list"; }
# fj_pr_json <number> <merged> <state> <head ref> <sha> -- one PR of Forgejo's list
fj_pr_json() {
  jq -cn --argjson n "$1" --argjson m "$2" --arg st "$3" --arg r "$4" --arg s "$5" \
    '{number: $n, merged: $m, state: $st, head: {ref: $r, sha: $s}, base: {repo: {full_name: "o/game"}}}'
}

@test "reap: a Forgejo checkout's branch PR is read from the forge's API through so_branch_prs, not gh (ar-6862)" {
  fj_branch_item
  fj_list "$(fj_pr_json 3 false closed work "$WORK")" "$(fj_pr_json 7 true closed work "$WORK")" "$(fj_pr_json 8 false open other "$WORK")"
  run branch_pr "$(agent-queue show tk --json)"
  assert_success
  assert_output "o/game#7"
  assert_not_called 'gh pr list'
  grep -q 'git.example.test/api/v1/repos/o/game/pulls?state=all' "$NOTES_FIXTURE/fj.urls" || fail "the forge's PR list was not read"
}

@test "reap: branch_pr finds no PR (none, closed only, an older head) and says so by failing, never a PR called null#null (ar-6862)" {
  fj_branch_item
  fj_list "$(fj_pr_json 3 false closed work "$WORK")" "$(fj_pr_json 4 false open work 0123456789abcdef0123456789abcdef01234567)"
  run branch_pr "$(agent-queue show tk --json)"
  assert_failure
  assert_output ""
  fj_list
  run branch_pr "$(agent-queue show tk --json)"
  assert_failure
  assert_output ""
  stub gh 'echo "[]"'
  rm -rf "$SANDBOX/repos/game/.forgejo"
  run branch_pr "$(agent-queue show tk --json)"
  assert_failure
  assert_output ""
}

@test "reap: a Forgejo PR whose branch was deleted after the merge reads head.ref as refs/pull/N/head and still matches by its head sha (ar-6862)" {
  fj_branch_item
  fj_list "$(fj_pr_json 7 true closed refs/pull/7/head "$WORK")"
  run branch_pr "$(agent-queue show tk --json)"
  assert_success
  assert_output "o/game#7"
}

@test "reap: a green PR parked in review whose validate item is live gets no lander; that item's session lands it (ar-1689)" {
  local h1=1111111111111111111111111111111111111111
  pr_item OPEN
  run cmd_reap
  started_item validate-fix-crash-11111111 "" "" "" auto:validate queued
  agent-queue set fix-crash validate=validate-fix-crash-11111111 >/dev/null
  fix_ended "$h1" PASS
  run cmd_reap
  assert_success
  refute_output --partial 'land queue item fix-crash'
  assert_equal "$(agent-queue show fix-crash --json | jq -r .state)" review
  # once it is done, a green PR with nobody on it gets its lander again
  agent-queue cancel validate-fix-crash-11111111 --why test >/dev/null
  fix_ended "$h1" PASS
  run cmd_reap
  assert_output --partial "land queue item fix-crash (PR o/game#12 green at ${h1:0:12}, try 1 of 2)"
}

@test "reap: a green PR parked in review with pr_owner human gets no lander, a red one still gets fix-ci (ar-6896)" {
  local h1=1111111111111111111111111111111111111111
  pr_item OPEN
  run cmd_reap
  agent-queue set fix-crash pr_owner=human >/dev/null
  fix_ended "$h1" PASS
  run cmd_reap
  assert_success
  refute_output --partial 'land queue item fix-crash'
  assert_equal "$(agent-queue show fix-crash --json | jq -r .state)" review
  # red: fix-ci owns it, and its own landing parks it for the human again (agent-land workflow_gate)
  fix_ended "$h1" FAIL
  run cmd_reap
  assert_output --partial 'fix-ci queue item fix-crash'
}

@test "a task that merely names an .md file outside plans/ makes no plan a candidate; a backslash in a title survives; a plan with no Phases section is left alone (P3 review)" {
  loose_plan '- [x] P1 one' ''
  sed -i '/^epic:/d' "$SANDBOX/orphan.md"
  stub agent-queue 'case "$*" in
"list --json --state all") echo "{\"slug\":\"item-a\",\"plan\":\"\",\"row\":\"ar-90\",\"task\":\"update docs/orphan.md\"}" ;;
add*) echo "add $*" >> "$NOTES_FIXTURE/aq-adds"; echo "held orphan-p2 -> game:gm-1"; exit 5 ;;
esac; exit 0'
  loose_row ar-92 '' 'fix(x): the item found this'
  printf '%s\n' '{"action":"filed","lane":"agent","id":"ar-92","text":"#agent #from/item-a fix(x): the item found this"}' > "$NOTES_FIXTURE/log.jsonl"
  run plan_open_loose_rows "$SANDBOX/orphan.md"
  assert_success
  assert_output ''
  # the control: the same task naming the plan under plans/ makes it a candidate
  stub agent-queue 'case "$*" in
"list --json --state all") echo "{\"slug\":\"item-a\",\"plan\":\"\",\"row\":\"ar-90\",\"task\":\"Phase 1 of the plan /h/.claude/plans/orphan.md: x\"}" ;;
esac; exit 0'
  run plan_open_loose_rows "$SANDBOX/orphan.md"
  assert_output 'ar-92'
  # a backslash in the text is kept, one line, and the file keeps its blank last line
  printf '# Plan\n\n## Phases\n\n- [x] P1 one\n\n' > "$SANDBOX/bs.md"
  plan_phase_append "$SANDBOX/bs.md" 'P2 close out ar-1: C:\new\temp (takes ar-1)'
  grep -qxF -- '- [ ] P2 close out ar-1: C:\new\temp (takes ar-1)' "$SANDBOX/bs.md"
  assert_equal "$(wc -l < "$SANDBOX/bs.md")" 7
  # no ## Phases section: plans_orphaned does not return the plan for its loose rows
  loose_plan
  sed -i '/^## Phases/,$d;/^epic:/d' "$SANDBOX/orphan.md"
  : > "$NOTES_FIXTURE/board.rows"
  loose_row ar-92 '' 'fix(x): the item found this'
  printf '%s\n' '{"action":"filed","lane":"agent","id":"ar-92","text":"#agent #from/item-a fix(x): the item found this"}' > "$NOTES_FIXTURE/log.jsonl"
  run reconcile_plans
  assert_equal "$(adds)" 0
}

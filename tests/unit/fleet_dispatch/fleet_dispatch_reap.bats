#!/usr/bin/env bats
# fleet-dispatch, reap: parked sessions, the plans a gone session leaves, the verify items of landed epics, and the end-to-end board join.
# One of the tests/unit/fleet_dispatch/*.bats files, split so CI shards can spread them (ar-6688);
# the fixtures and setup they share are in common.bash beside it.
# shard-seconds: 70 (estimated at 2 s a test; tests/shard.sh reads it until main's table lists this file)

load 'common'

# plan_reconcile_fixture [rows json] -> an orphaned plan (phase 1 done, 2 and 3 open), a board feed of those rows,
# and an agent-queue whose add records its call and exits 5 with a held line, as a filed plan does.
plan_reconcile_fixture() {
  unset AGENT_CALLER_FAKE
  stub agent-ask 'echo other-session'
  approved_plan orphan gone-session
  jq -c '.[]' <<<"${1:-[]}" > "$NOTES_FIXTURE/board.rows"
  stub agent-queue 'case "$1" in add) echo "add $*" >> "$NOTES_FIXTURE/aq-adds"; echo "held orphan-p2 -> game:gm-1"; exit 5 ;; esac; exit 0'
}

adds() { [ -e "$NOTES_FIXTURE/aq-adds" ] && wc -l < "$NOTES_FIXTURE/aq-adds" || echo 0; }

# loose_plan [phases] [epic line] -- the fixture plan, every phase ticked (or the given checklist), with an `epic:` line;
# loose_row <id> <parent> <text> [state] [details json] -- an agent-lane board row, as `notes board --json` gives it
# (a readable, empty chain event log comes with the first row)
loose_plan() {
  plan_reconcile_fixture
  printf '# Plan\n\nepic: %s\n\n## Phases\n\n%b\n' "${2:-ar-9}" "${1:-- [x] P1 one\n- [x] P2 two}" > "$SANDBOX/orphan.md"
  : > "$NOTES_FIXTURE/log.jsonl"
}

loose_row() {
  jq -cn --arg i "$1" --arg p "$2" --arg t "$3" --arg s "${4:-open}" --argjson d "${5:-[]}" \
    '{project: "game", owner: "agent", id: $i, state: $s, type: "fix", parent: $p, text: $t, tags: [], details: $d}' >> "$NOTES_FIXTURE/board.rows"
}

# epics_fixture <json> -- what `notes projects --stats --json` prints (the notes stub reads it).
epics_fixture() { printf '%s\n' "$1" > "$NOTES_FIXTURE/stats.json"; }

# real_epic_board -- the built notes, and a game project whose epic gm-1 has one landed leaf (gm-2):
# sets $board. Skips with no NOTES_BIN, as agent_land_plan_rows.bats's end-to-end cases do.
real_epic_board() {
  [ -n "${NOTES_BIN:-}" ] || skip "NOTES_BIN names no built notes"
  ln -sf "$NOTES_BIN" "$SANDBOX/bin/notes"
  # A hand start: dispatch's pull is admitted, and the real notes files the rows as the person's (a runner's go to the outbox).
  export AGENT_CALLER_FAKE='{"kind":"human","tool":"fleet-dispatch"}'
  local dir="$HOME/.notes/lab/projects/current/game"
  board="$dir/README.md"
  mkdir -p "$dir" "$HOME/.config/notes"
  : >"$dir/summary.md"
  printf 'vault = "~/.notes"\n[profile.personal]\nroot = "~/.notes/lab"\n' >"$HOME/.config/notes/config.toml"
  printf '%s\n' '# game' '' 'Version: v1.0.0 #beta' '' '## Inbox' '' '## Tasks' '' '- [ ] epic(menu): live menus #size/xl <!-- id:gm-1 -->' \
    '- [x] feat(menu): the title screen #size/s #of/gm-1 #owner/agent <!-- id:gm-2 done:2026-11-12 pr:7 -->' >"$board"
  export PROJECT_MAP_FILE="$DISPATCH_PROJECT_MAP" NOTES_CONFIG="$HOME/.config/notes/config.toml" NOTES_NO_LAB_REFRESH=1
  unset NOTES_PROFILE
  project game beta "$SANDBOX/repos/game"
  jq '.trackers.game += {code: "gm", lab: "personal"}' "$DISPATCH_PROJECT_MAP" >"$SANDBOX/map.new" && mv "$SANDBOX/map.new" "$DISPATCH_PROJECT_MAP"
}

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

@test "reap: a gone session with a report and an open PR waiting on its validate item parks it in review, not done (ar-8576)" {
  project game beta "$SANDBOX/repos/game"
  agent-queue add --project game --slug d "research(game): which engine"
  agent-queue add --project game --slug validate-d-abc12345 "review d" >/dev/null
  stub wt 'echo "game-d"'
  cmd_start --item d >/dev/null
  agent-queue set d report="$SANDBOX/doc.md" open_pr=o/game#12 validate=validate-d-abc12345 >/dev/null
  run cmd_reap
  assert_success
  assert_equal "$(agent-queue show d --json | jq -r .state)" review
  assert_equal "$(agent-queue show d --json | jq -r .note)" "session game-d ended; report $SANDBOX/doc.md and its open PR waits on its validate item's verdict, whose agent-land closes it"
}

@test "reap: red items with a report whose cause triage still lists park in review on one list read a pass, and close ok once it clears (ar-9813)" {
  project game beta "$SANDBOX/repos/game"
  for s in 1 2; do
    stub wt "echo game-r$s"
    agent-queue add --project game --slug "r$s" --tags "red cause:c0ffee0$s" "fix(runner): gc is FAILED" >/dev/null
    cmd_start --item "r$s" >/dev/null
    agent-queue set "r$s" report="$SANDBOX/doc.md" >/dev/null
  done
  printf 'red cause:c0ffee01\tgc\nred cause:c0ffee02\tci\n' > "$NOTES_FIXTURE/causes"
  stub fleet-triage 'echo "fleet-triage $*" >> "$NOTES_FIXTURE/triage.log"; cat "$NOTES_FIXTURE/causes"'
  run cmd_reap
  assert_success
  for s in r1 r2; do assert_equal "$(agent-queue show "$s" --json | jq -r .state)" review; done
  assert_equal "$(agent-queue show r1 --json | jq -r .note)" "session game-r1 ended; report $SANDBOX/doc.md and its cause is still red, so it stays in review until that clears"
  # NEGATIVE CONTROL for the cost: two parked items, one read of the list
  assert_equal "$(grep -c -- '--causes' "$NOTES_FIXTURE/triage.log")" 1
  : > "$NOTES_FIXTURE/causes"
  run cmd_reap
  for s in r1 r2; do assert_equal "$(agent-queue show "$s" --json | jq -r '[.state, .status] | join("|")')" 'done|ok'; done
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
  run_room 4   # the memory the two parked sessions left
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  assert_success
  assert_called 'claude-acct unpark game-agent-l1'
  assert_not_called 'claude-acct unpark game-agent-h1'
}

@test "unpark: a preempt ledger waits while an urgent item is runnable, or while its units are not free" {
  six_of_six_units
  ledger game-agent-l2 preempt
  run_room 1   # the memory l2 left
  agent-queue add --project game --slug now-one --priority urgent "now one" >/dev/null
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  assert_not_called 'claude-acct unpark'
  # l2's parked unit was free, so the urgent item started in it and waits no more
  [ -n "$(qitem running now-one)" ] || fail "the urgent item did not start"
  # l2 parked frees its unit, which a new runner session then took: 6 of 6 again
  started_item l3 lab:game-agent-l3 run area-l3
  echo game-agent-l3 >> "$NOTES_FIXTURE/tmux.sessions.lab"
  run_room 0
  : > "$NOTES_FIXTURE/calls.log"
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  assert_not_called 'claude-acct unpark'
}

@test "unpark: a preempt ledger is resumed when the free units fit it beside the urgent item that waits (ar-3467)" {
  # l1 parked: h1 and h2 hold 4 units and 2 are free, one for l1 and one for the light urgent item.
  # The negative control, units that fit only the urgent item, is the test above: l2 stays parked.
  five_of_six_units
  park_stub
  ledger game-agent-l1 preempt
  run_room 2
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
  run_room 2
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
  run_room 1   # the memory l2 left
  echo "$(( $(nproc) * 2 )).00 1 1 1/1 1" > "$DISPATCH_LOADAVG"
  agent-queue add --project game --slug now-one --priority urgent "now one" >/dev/null
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  assert_success
  assert_output --partial 'unpark keeps no run units for urgent now-one: '
  assert_called 'claude-acct unpark game-agent-l2'
  [ -n "$(qitem queued now-one)" ] || fail "the urgent item started past the load hold"
}

# P6 (ar-9812): a fix(plan) row carries its plan's cause, so the pass that finds the plan no orphan closes it; a row
# whose plan the pass did not judge (no unheld ledger line names it) stays, as does one whose plan is still an orphan.
@test "reap: a fix(plan) row retires once its plan is no orphan; one for a plan the pass did not judge stays (P6)" {
  unset AGENT_CALLER_FAKE
  stub agent-ask 'echo other-session'
  stub agent-queue 'case "$1" in add) echo "agent-queue: --plan x.md: could not read its Phases checklist: no ## Phases" >&2; exit 1 ;; esac; exit 0'
  jq -n '{trackers: {game: {lab: "game"}}, paths: {}}' > "$DISPATCH_PROJECT_MAP"
  approved_plan orphan gone-session
  printf '%s\t%s\n' fix-orphan '- [ ] fix(plan): orphan: refused <!-- id:gm-1 cause:plan:orphan origin:fleet-dispatch -->' \
    fix-other '- [ ] fix(plan): other: refused <!-- id:gm-2 cause:plan:other origin:fleet-dispatch -->' > "$NOTES_FIXTURE/rows.game.agent"
  run reconcile_plans
  assert_success
  # still an orphan: its row stays, and the row of a plan no ledger line names is never judged
  run grep -c '^fix-[a-z]*.- \[ \]' "$NOTES_FIXTURE/rows.game.agent"
  assert_output 2
  sed -i 's/^- \[ \]/- [x]/' "$SANDBOX/orphan.md"
  run reconcile_plans
  assert_success
  grep -q '^fix-orphan.- \[x\]' "$NOTES_FIXTURE/rows.game.agent" || fail "the fix(plan) row of a finished plan stayed open"
  grep -q '^fix-other.- \[ \]' "$NOTES_FIXTURE/rows.game.agent" || fail "a row whose plan the pass did not judge was closed"
}

@test "reap queues an approved plan whose session is gone as its phase items, chained by after:, and files it once" {
  # A plan's phases are the queue's from any caller (agent-queue pull_ok): they need no board row (ar-3628 P3).
  unset AGENT_CALLER_FAKE
  stub agent-ask 'echo other-session'
  # phase three names two, so it waits on it; an unmarked line would wait on nothing (ar-10422)
  approved_plan orphan gone-session '- [x] one\n- [ ] two\n- [ ] three (after 2; needs two)'
  run reconcile_plans
  assert_success
  assert_equal "$(agent-queue list --json --state queued,held | jq -r '.slug + " " + (.after // "")' | paste -sd,)" 'orphan-p2 ,orphan-p3 orphan-p2'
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
  grep -q "notes ptask game --owner agent add --why fault fix(plan): orphan: agent-queue refuses its Phases checklist (no  Phases); fix it, then agent-queue add --plan $SANDBOX/orphan.md" "$NOTES_FIXTURE/calls.log"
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
  grep -qxF -- '- [ ] P2 close out ar-92: fix(x): the item found this (takes ar-92) (independent)' "$SANDBOX/orphan.md"
  assert_equal "$(grep -c 'close out' "$SANDBOX/orphan.md")" 1
  grep -q 'filed orphan.md a phase for each loose row (ar-92)' "$FLEET_DISPATCH_JOURNAL"
  # a second pass: the row is taken, the plan is carried by its filing record, nothing more is filed
  run reconcile_plans
  assert_equal "$(adds)" 1
  assert_equal "$(grep -c 'takes ar-92' "$SANDBOX/orphan.md")" 1
}

# in_flight_loose_plan -- a plan with an open phase whose chain is in flight (an active item names it), and an open
# #of/<its epic> row nothing takes: the 12 loose rows of 2026-12-11 (ar-9122).
in_flight_loose_plan() {
  loose_plan '- [x] P1 one\n- [ ] P2 two'
  stub agent-queue 'case "$*" in
"list --json --state active"|"list --json --state all") echo "{\"slug\":\"item-a\",\"plan\":\"$SANDBOX/orphan.md\",\"row\":\"ar-90\",\"task\":\"Phase 2 of the plan x\"}" ;;
add*) echo "add $*" >> "$NOTES_FIXTURE/aq-adds"; echo "held orphan-p3 -> game:gm-1"; exit 5 ;;
esac; exit 0'
  loose_row ar-91 ar-9 'fix(x): found under the epic'
}

@test "reconcile_plans takes the loose row of a plan with an open phase and its chain in flight, once (ar-9122)" {
  in_flight_loose_plan
  run plans_loose
  assert_output --partial '"row":"ar-91"'
  run reconcile_plans
  assert_success
  assert_equal "$(adds)" 1
  grep -qxF -- '- [ ] P3 close out ar-91: fix(x): found under the epic (takes ar-91) (independent)' "$SANDBOX/orphan.md"
  grep -q 'filed orphan.md a phase for each loose row (ar-91)' "$FLEET_DISPATCH_JOURNAL"
  # the KPI reads 0: nothing is loose after the pass
  run plans_loose
  assert_success
  assert_output ''
  # a second pass: the item still carries the chain, the row is taken, nothing more is filed
  run reconcile_plans
  assert_equal "$(adds)" 1
  assert_equal "$(grep -c 'takes ar-91' "$SANDBOX/orphan.md")" 1
}

@test "reconcile_plans files nothing on a plan_carried with no answer or a ledger that does not parse, and says each (P264 review)" {
  plan_reconcile_fixture
  # the carried op killed: exit 137 is no answer, never "nothing carries it"
  printf '#!/usr/bin/env bash\n[ "$2" != plan-carried ] || exit 137\nexec %q "$@"\n' "$_PP_AQ" > "$SANDBOX/aq-dies"
  chmod +x "$SANDBOX/aq-dies"
  _PP_AQ="$SANDBOX/aq-dies" run reconcile_plans
  assert_success
  assert_output --partial 'the plan op plan-carried failed (exit 137)'
  assert_equal "$(adds)" 0
  cp "$PLAN_LEDGER" "$PLAN_LEDGER.whole"
  printf '{"epoch": \n' >> "$PLAN_LEDGER"   # a torn append
  run reconcile_plans
  assert_success
  assert_output --partial 'the plan ledger: not JSON'
  assert_equal "$(adds)" 0
  # NEGATIVE CONTROL: the ledger whole and the op answering, the same pass files it
  mv "$PLAN_LEDGER.whole" "$PLAN_LEDGER"
  run reconcile_plans
  assert_equal "$(adds)" 1
}

@test "reconcile_plans leaves the loose rows of a plan its session holds: the file unchanged, nothing filed (ar-9122)" {
  in_flight_loose_plan
  stub agent-ask 'echo gone-session'
  local before; before="$(cat "$SANDBOX/orphan.md")"
  run reconcile_plans
  assert_success
  assert_equal "$(adds)" 0
  assert_equal "$(cat "$SANDBOX/orphan.md")" "$before"
  # NEGATIVE CONTROL: the session gone, the same pass takes the row
  stub agent-ask 'echo other-session'
  run reconcile_plans
  assert_equal "$(adds)" 1
  grep -q '(takes ar-91)' "$SANDBOX/orphan.md"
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
  grep -q 'left orphan.md: its open phases (2,3) already landed on items; tick its boxes' "$FLEET_DISPATCH_JOURNAL"
  grep -qxF "$SANDBOX/orphan.md"$'\t'"2,3" "$FLEET_DISPATCH_DIR/plans-filed"
  run reconcile_plans
  assert_equal "$(adds)" 1
}

# 2026-12-08: the switch and the day cap only rationed old plans; filing at approval leaves none (merry-wondering-gizmo P9).
@test "reconcile_plans files every orphan approved since the cutover in one pass, with no day cap; one approved before it never" {
  plan_reconcile_fixture
  approved_plan big gone-big '- [ ] one\n- [ ] two\n- [ ] three\n- [ ] four\n- [ ] five\n- [ ] six\n- [ ] seven'
  approved_plan old gone-old '- [x] one\n- [ ] two'
  PLAN_CUTOVER_EPOCH=$(( $(date +%s) - 3600 ))
  jq -c --argjson t "$PLAN_CUTOVER_EPOCH" 'if (.plan | endswith("/old.md")) then .epoch = $t - 60 else . end' \
    "$PLAN_LEDGER" > "$PLAN_LEDGER.new" && mv "$PLAN_LEDGER.new" "$PLAN_LEDGER"
  run reconcile_plans
  assert_success
  # big's 7 phases and orphan's 2 go in the same pass: no day budget holds either
  assert_equal "$(adds)" 2
  grep -q -- "--plan $SANDBOX/big.md " "$NOTES_FIXTURE/aq-adds"
  grep -q -- "--plan $SANDBOX/orphan.md " "$NOTES_FIXTURE/aq-adds"
  run grep -c -- "--plan $SANDBOX/old.md " "$NOTES_FIXTURE/aq-adds"
  assert_output 0
  [ ! -e "$FLEET_DISPATCH_DIR/plans-held" ] || fail "a pass wrote the retired plans-held record"
  # the next pass: both carried by their filing records, old still never filed
  run reconcile_plans
  assert_equal "$(adds)" 2
  # NEGATIVE CONTROL: the same plan approved at the cutover is filed
  PLAN_CUTOVER_EPOCH=$(( PLAN_CUTOVER_EPOCH - 60 ))
  run reconcile_plans
  assert_equal "$(adds)" 3
  grep -q -- "--plan $SANDBOX/old.md " "$NOTES_FIXTURE/aq-adds"
}

# ar-11546: an old plan only the human files still has the phases its taken rows closed ticked, so plans_unqueued
# counts only the plans with work left.
@test "reconcile_plans ticks each open phase of an orphan whose every taken row closed done, an old plan too (ar-11546)" {
  unset AGENT_CALLER_FAKE
  stub agent-ask 'echo other-session'
  approved_plan orphan gone-session '- [ ] P1 one, takes gm-5\n- [ ] P2 two (takes gm-6)\n- [ ] P3 three (takes gm-7)\n- [ ] P4 four (takes gm-5) (takes gm-8)\n- [ ] P5 five'
  export PLAN_CUTOVER_EPOCH=$(( $(date +%s) + 3600 ))
  row() { jq -cn --arg i "$1" --arg s "$2" --arg c "$3" --arg m "$4" --argjson p "$5" \
    '{project: "game", owner: "agent", id: $i, state: $s, closed: (if $c == "" then null else $c end), dup: null, marker: $m, prs: $p, text: "fix: x", tags: []}'; }
  { row gm-5 done 2026-12-20 'id:gm-5 done:2026-12-20 pr:o/r#12' '["o/r#12"]'
    row gm-6 done 2026-12-19 'id:gm-6 done:2026-12-19 children: gm-9' '[]'
    row gm-7 done '' 'id:gm-7 dropped: human: not wanted' '[]'
    row gm-8 open '' 'id:gm-8' '[]'; } > "$NOTES_FIXTURE/board.rows"
  # NEGATIVE CONTROL: a board that cannot be read ticks nothing
  echo 'locked' > "$NOTES_FIXTURE/board.id.fail"
  run reconcile_plans
  assert_success
  run grep -c '^- \[ \]' "$SANDBOX/orphan.md"
  assert_output 5
  rm "$NOTES_FIXTURE/board.id.fail"
  run reconcile_plans
  assert_success
  grep -qxF -- '- [x] P1 one, takes gm-5 (o/r#12)' "$SANDBOX/orphan.md" || fail "a phase whose row landed a PR stayed open: $(cat "$SANDBOX/orphan.md")"
  grep -qxF -- '- [x] P2 two (takes gm-6) (no PR: row gm-6)' "$SANDBOX/orphan.md" || fail "a phase whose row closed done with no PR stayed open"
  # a dropped row, a row still open beside a closed one, and a phase that takes no row stay open
  grep -qxF -- '- [ ] P3 three (takes gm-7)' "$SANDBOX/orphan.md" || fail "a phase whose row was dropped was ticked"
  grep -qxF -- '- [ ] P4 four (takes gm-5) (takes gm-8)' "$SANDBOX/orphan.md" || fail "a phase with a row still open was ticked"
  grep -qxF -- '- [ ] P5 five' "$SANDBOX/orphan.md" || fail "a phase that takes no row was ticked"
  grep -q 'ticked phase 1 of orphan.md: the rows it takes (gm-5) closed (o/r#12)' "$FLEET_DISPATCH_JOURNAL"
  # the old plan itself is still never filed
  [ -z "$(agent-queue list --json --state queued,held)" ] || fail "a plan approved before the cutover was filed"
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
  assert_equal "$(agent-queue list --json --state queued,held | jq -r .slug)" peer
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

@test "reap acts on nothing when it cannot read the sessions" {
  approved_plan orphan gone-session
  stub agent-ask 'exit 1'
  run reconcile_plans
  assert_equal "$(agent-queue list --json --state queued,held | jq -r .slug)" ''
  # NEGATIVE CONTROL: the sessions read, so the orphan is filed
  stub agent-ask 'echo other-session'
  run reconcile_plans
  assert_equal "$(agent-queue list --json --state queued,held | jq -r .slug | sort | paste -sd,)" 'orphan-p2,orphan-p3'
}

@test "reap queues a plan once: a phase that failed or was cancelled does not come back" {
  stub agent-ask 'echo other-session'
  approved_plan orphan gone-session '- [x] one\n- [ ] two (independent)\n- [ ] three (independent)'
  reconcile_plans
  agent-queue drop orphan-p3 >/dev/null
  agent-queue drop orphan-p2 >/dev/null
  run reconcile_plans
  assert_success
  assert_equal "$(agent-queue list --json --state queued,held | jq -r .slug)" ''
}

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
  assert_equal "$(agent-queue list --json --state queued,held | jq -r .slug)" 'verify-gm-5-3'
  # its story row is filed under the epic it checks (the real notes: "end to end: the verify row ...")
  # the brief is several lines, so the add is matched across them
  grep -q -- '--owner agent add --detail=Verify epic gm-5 .* -- .*#of/gm-5 ' <<<"$(tr '\n' ' ' <"$NOTES_FIXTURE/calls.log")" || fail "the verify row names no epic: $(cat "$NOTES_FIXTURE/calls.log")"
  it=$(agent-queue show verify-gm-5-3 --json)
  assert_equal "$(jq -r '[.title, .tags, .from, .priority, .project] | join("|")' <<<"$it")" 'check(epics): verify gm-5 ranked matches|verify needs:lease|auto:epics|high|game'
  run jq -r .task <<<"$it"
  assert_output --partial 'Verify epic gm-5 on game: "ranked matches".'
  # a count of started or unowned rows is row-state's, not a hand match of item: slugs (ar-8725)
  assert_output --partial 'fleet-dispatch row-state --dry-run --json'
  assert_output --partial 'notes --profile bnb ptask game done gm-5 --proof "<evidence>"'
  assert_output --partial 'post one agent-ask'
  # a file kept as proof goes in the evidence store, which the pass makes (ar-9787)
  assert_output --partial "saved as ${AGENT_STORE_DIR:-$HOME/.agent}/evidence/gm-5-<what>-<date>-<time>.<ext>, its path named in the proof."
  assert [ -d "${AGENT_STORE_DIR:-$HOME/.agent}/evidence" ]
  # each gap row the verify files carries both brief lines, or the board's ready check keeps it in the Inbox (ar-8313)
  assert_output --partial 'ptask game --owner agent add --detail "goal: <the outcome that gap must reach>" --detail "check: <a command or observable state that proves it>" -- "fix(<area>): <gap>'
  assert_output --partial 'Every gap row carries both the goal: and the check: line'
  # once: the next pass, and one after the item was cancelled, add nothing
  reconcile_epics
  agent-queue drop verify-gm-5-3 >/dev/null
  reconcile_epics
  assert_equal "$(agent-queue list --json --state queued,held | jq -r .slug)" ''
  # a gap row landing raises the done count: the next round gets its own check
  epics_fixture '[{"name": "game", "profile": "bnb", "epics": [{"id": "gm-5", "title": "ranked matches", "system": "ui", "open": 0, "done": 4}]}]'
  reconcile_epics
  assert_equal "$(agent-queue list --json --state queued,held | jq -r .slug)" 'verify-gm-5-4'
  # a returned item keeps the slug spent
  agent-queue return verify-gm-5-4 --why 'not now' >/dev/null
  reconcile_epics
  assert_equal "$(agent-queue list --json --state queued,held | jq -r .slug)" ''
}

@test "reap queues no verify item when the evidence store does not resolve, never one with an empty brief (ar-9787)" {
  project game beta "$SANDBOX/repos/game"
  jq '.trackers.game += {code: "gm", lab: "bnb"}' "$DISPATCH_PROJECT_MAP" >"$SANDBOX/map.new" && mv "$SANDBOX/map.new" "$DISPATCH_PROJECT_MAP"
  epics_fixture '[{"name": "game", "profile": "bnb", "epics": [{"id": "gm-5", "title": "ranked matches", "system": "ui", "open": 0, "done": 3}]}]'
  jq 'del(.stores.evidence)' "$REPO_ROOT/.config/agent-stores/stores.json" >"$SANDBOX/stores.json"
  AGENT_STORES_REGISTRY="$SANDBOX/stores.json" run reconcile_epics
  assert_failure
  assert_output --partial 'the evidence store did not resolve'
  assert_equal "$(agent-queue list --json --state queued,held | jq -r .slug)" ''
}

@test "reap queues one verify for an epic two rollups list, on its home project, however many passes run (ar-8037)" {
  project game beta "$SANDBOX/repos/game"
  jq '.trackers.game += {code: "gm", lab: "bnb"}' "$DISPATCH_PROJECT_MAP" >"$SANDBOX/map.new" && mv "$SANDBOX/map.new" "$DISPATCH_PROJECT_MAP"
  # the playground's rollup lists the game epic it holds leaves of, with its own count, and comes first
  # (bar-93 on 2026-12-06: shape-city done 4, unity-core-playground done 1, queued as verify-bar-93-4 and -1)
  epics_fixture '[{"name": "playground", "profile": "bnb", "epics": [{"id": "gm-5", "title": "ranked matches", "system": "ui", "open": 0, "done": 1}]},
    {"name": "game", "profile": "bnb", "epics": [{"id": "gm-5", "title": "ranked matches", "system": "ui", "open": 0, "done": 3}]}]'
  run reconcile_epics
  assert_success
  reconcile_epics
  assert_equal "$(agent-queue list --json --state queued,held | jq -r .slug)" 'verify-gm-5-4'
  it=$(agent-queue show verify-gm-5-4 --json)
  assert_equal "$(jq -r .project <<<"$it")" game
  run jq -r .task <<<"$it"
  assert_output --partial 'notes --profile bnb ptask game done gm-5 --proof "<evidence>"'
  # a leaf landing in either rollup raises the summed count: the next round gets its one check
  epics_fixture '[{"name": "playground", "profile": "bnb", "epics": [{"id": "gm-5", "title": "ranked matches", "system": "ui", "open": 0, "done": 2}]},
    {"name": "game", "profile": "bnb", "epics": [{"id": "gm-5", "title": "ranked matches", "system": "ui", "open": 0, "done": 3}]}]'
  agent-queue drop verify-gm-5-4 >/dev/null
  reconcile_epics
  assert_equal "$(agent-queue list --json --state queued,held | jq -r .slug)" 'verify-gm-5-5'
  # the home rollup still holding a leaf open holds it, however landed the playground's reads; a childless
  # home listing (no leaves of its own there) does not, and the verify is still the home's: its epic row is there
  agent-queue drop verify-gm-5-5 >/dev/null
  epics_fixture '[{"name": "playground", "profile": "bnb", "epics": [{"id": "gm-5", "title": "ranked matches", "system": "ui", "open": 0, "done": 4}]},
    {"name": "game", "profile": "bnb", "epics": [{"id": "gm-5", "title": "ranked matches", "system": "ui", "open": 2, "done": 3}]}]'
  reconcile_epics
  assert_equal "$(agent-queue list --json --state queued,held | jq -r .slug)" ''
  epics_fixture '[{"name": "playground", "profile": "bnb", "epics": [{"id": "gm-5", "title": "ranked matches", "system": "ui", "open": 0, "done": 6}]},
    {"name": "game", "profile": "bnb", "epics": [{"id": "gm-5", "title": "ranked matches", "system": "ui", "open": 1, "done": 0, "childless": true}]}]'
  reconcile_epics
  assert_equal "$(agent-queue list --json --state queued,held | jq -r .slug)" 'verify-gm-5-6'
  assert_equal "$(agent-queue show verify-gm-5-6 --json | jq -r .project)" game
  # an automation-off home is the epic's home still: the playground's rollup never takes its verify
  agent-queue drop verify-gm-5-6 >/dev/null
  epics_fixture '[{"name": "playground", "profile": "bnb", "epics": [{"id": "gm-5", "title": "ranked matches", "system": "ui", "open": 0, "done": 1}]},
    {"name": "game", "profile": "bnb", "automation": false, "epics": [{"id": "gm-5", "title": "ranked matches", "system": "ui", "open": 0, "done": 3}]}]'
  reconcile_epics
  assert_equal "$(agent-queue list --json --state queued,held | jq -r .slug)" ''
}

# died <slug> [<note>]: the item closed failed with settle_item's died note (or <note>).
died() {
  agent-queue move "$1" done --status failed >/dev/null
  agent-queue set "$1" "note=${2:-session game-agent-3 ended before it closed the item}" >/dev/null
}

@test "reap queues an epic's verify again when its session died, DISPATCH_FIX_TRIES runs in all (ar-7592)" {
  project game beta "$SANDBOX/repos/game"
  jq '.trackers.game += {code: "gm", lab: "bnb"}' "$DISPATCH_PROJECT_MAP" >"$SANDBOX/map.new" && mv "$SANDBOX/map.new" "$DISPATCH_PROJECT_MAP"
  epics_fixture '[{"name": "game", "profile": "bnb", "epics": [
      {"id": "gm-5", "title": "ranked matches", "system": "ui", "open": 0, "done": 3},
      {"id": "gm-6", "title": "lobby", "system": "ui", "open": 0, "done": 2}]}]'
  reconcile_epics
  assert_equal "$(agent-queue list --json --state queued,held | jq -r .slug | sort | paste -sd,)" 'verify-gm-5-3,verify-gm-6-2'
  # gm-5's session died: its next try has its own slug; gm-6 failed for another reason and stays spent
  # (negative control), as does a died note that is only an older run's (`was:`)
  died verify-gm-5-3 'session game-agent-3 ended before it closed the item (end_reason: stopped)'
  died verify-gm-6-2 'PR o/r#1 closed unmerged; session game-agent-4 ended; was: session game-agent-4 ended before it closed the item'
  reconcile_epics
  assert_equal "$(agent-queue list --json --state queued,held | jq -r .slug)" 'verify-gm-5-3-t2'
  run agent-queue show verify-gm-6-2-t2 --json
  assert_failure
  assert_equal "$(jq -r '[.title, .from] | join("|")' <<<"$(agent-queue show verify-gm-5-3-t2 --json)")" 'check(epics): verify gm-5 ranked matches|auto:epics'
  # the same pass again adds nothing: the try is queued
  reconcile_epics
  assert_equal "$(agent-queue list --json --state queued,held | jq -r .slug)" 'verify-gm-5-3-t2'
  # DISPATCH_FIX_TRIES (2) runs died: the slug is spent until the done count moves
  died verify-gm-5-3-t2
  reconcile_epics
  assert_equal "$(agent-queue list --json --state queued,held | jq -r .slug)" ''
  DISPATCH_FIX_TRIES=3 reconcile_epics
  assert_equal "$(agent-queue list --json --state queued,held | jq -r .slug)" 'verify-gm-5-3-t3'
}

@test "reap checks an epic again when its verify closed ok and no gap it filed is live, DISPATCH_FIX_TRIES runs in all (ar-6520)" {
  project game beta "$SANDBOX/repos/game"
  jq '.trackers.game += {code: "gm", lab: "bnb"}' "$DISPATCH_PROJECT_MAP" >"$SANDBOX/map.new" && mv "$SANDBOX/map.new" "$DISPATCH_PROJECT_MAP"
  epics_fixture '[{"name": "game", "profile": "bnb", "epics": [
      {"id": "gm-5", "title": "ranked matches", "system": "ui", "open": 0, "done": 3},
      {"id": "gm-6", "title": "lobby", "system": "ui", "open": 0, "done": 2},
      {"id": "gm-7", "title": "rank cards", "system": "ui", "open": 0, "done": 4},
      {"id": "gm-8", "title": "replays", "system": "ui", "open": 0, "done": 1},
      {"id": "gm-9", "title": "shared login", "system": "ui", "open": 0, "done": 2}]}]'
  stub agent-ask 'cat "$NOTES_FIXTURE/asks" 2>/dev/null'
  reconcile_epics
  assert_equal "$(agent-queue list --json --state queued,held | jq -r .slug | sort | paste -sd,)" 'verify-gm-5-3,verify-gm-6-2,verify-gm-7-4,verify-gm-8-1,verify-gm-9-2'
  # each check closed ok and left its epic open; gm-5's gaps all closed unlanded, while gm-6's waits in the
  # outbox, gm-7's in another project's Inbox (routed by its #p:) and gm-8 on an open ask; gm-9's was
  # cancelled by hand. An ask naming verify-gm-5-3 does not name gm-5.
  for s in verify-gm-5-3 verify-gm-6-2 verify-gm-7-4 verify-gm-8-1; do agent-queue move "$s" done --status ok >/dev/null; done
  agent-queue drop verify-gm-9-2 >/dev/null
  printf '7\tfix(ui): lobby join button #p:game #of/gm-6\n' > "$NOTES_FIXTURE/outbox"
  echo '- fix(ui): rank card missing #p:home #of/gm-7' > "$NOTES_FIXTURE/inbox.home"
  printf 'Ab12Cd\tgame\tbnb\tpending\tquestion\tClose epic gm-8 as it is?\nEf34Gh\tgame\tbnb\tpending\tquestion\tWhy did verify-gm-5-3 end?\n' > "$NOTES_FIXTURE/asks"
  reconcile_epics
  assert_equal "$(agent-queue list --json --state queued,held | jq -r .slug)" 'verify-gm-5-3-t2'
  run jq -r .task <<<"$(agent-queue show verify-gm-5-3-t2 --json)"
  assert_output --partial 'Verify epic gm-5 on game'
  assert_output --partial 'The last one (verify-gm-5-3) closed with the epic open'
  assert_output --partial 'Do not file a closed gap again'
  # its close/refile/drop ask carries a resume that queues the chosen action (ar-11605: c97dYi and HPsNAy were
  # answered refile with none, and both epics sat in landed_unverified); ask-resume runs it as `<cmd> "$1"`
  local resume; resume=$(sed -n "s/.*--resume 'run: \(.*\)'\$/\1/p" <<<"$output")
  [ -n "$resume" ] || fail "the second check's brief names no run: resume"
  stub agent-ask '[ "$1 $2" = "answer-names Xy12Zw" ] && echo refile'
  bash -c "$resume"' "$1"' ask-resume Xy12Zw
  run jq -r '[.title, .from] | join("|")' <<<"$(agent-queue show gm-5-refile-xy12zw --json)"
  assert_output 'check(epics): refile epic gm-5, the answer to ask Xy12Zw|auto:epics'
  run jq -r .task <<<"$(agent-queue show gm-5-refile-xy12zw --json)"
  assert_output --partial 'ask Xy12Zw was answered refile'
  assert_output --partial 'notes --profile bnb ptask game --owner agent add'
  agent-queue drop gm-5-refile-xy12zw >/dev/null
  stub agent-ask 'cat "$NOTES_FIXTURE/asks" 2>/dev/null'
  # a first check's brief carries no such line (NEGATIVE CONTROL for the line above)
  run jq -r .task <<<"$(agent-queue show verify-gm-5-3 --json)"
  refute_output --partial 'second check'
  # DISPATCH_FIX_TRIES (2) runs closed ok: gm-5 is spent until its done count moves; a failed read of the asks
  # holds the others, as a live gap would
  agent-queue move verify-gm-5-3-t2 done --status ok >/dev/null
  rm "$NOTES_FIXTURE/outbox" "$NOTES_FIXTURE/inbox.home" "$NOTES_FIXTURE/asks"
  stub agent-ask 'exit 1'
  reconcile_epics
  assert_equal "$(agent-queue list --json --state queued,held | jq -r .slug)" ''
  # an answered ask whose resume has not run yet still holds its epic: a check queued first would own the row
  # its resume adds to (ar-11605)
  stub agent-ask '[ "$1" != resumable ] || printf "Ab12Cd\tgame\trun: echo Epic gm-6 on game | agent-queue add --epic gm-6\trefile\n"'
  reconcile_epics
  assert_equal "$(agent-queue list --json --state queued,held | jq -r .slug | sort | paste -sd,)" 'verify-gm-7-4-t2,verify-gm-8-1-t2'
  # their gaps gone too, each gets its second check; the cancelled gm-9 stays spent
  stub agent-ask 'true'
  reconcile_epics
  assert_equal "$(agent-queue list --json --state queued,held | jq -r .slug | sort | paste -sd,)" 'verify-gm-6-2-t2,verify-gm-7-4-t2,verify-gm-8-1-t2'
}

# spent_asks -- the asks epic-spent-ask posted (dispatch/epicask.rs), one `<id> <status> <kind> <epic> <question>` line each.
spent_asks() { agent-ask list --all | awk -F'\t' 'index($6, "Epic gm-") == 1 && $6 ~ /has no check left/ { split($6, w, " "); print $1, $4, $5, w[2], $6 }'; }

@test "reap asks the human once about a landed epic whose checks are spent and whose gaps are gone (ar-11579)" {
  project game beta "$SANDBOX/repos/game"
  jq '.trackers.game += {code: "gm", lab: "bnb"}' "$DISPATCH_PROJECT_MAP" >"$SANDBOX/map.new" && mv "$SANDBOX/map.new" "$DISPATCH_PROJECT_MAP"
  epics_fixture '[{"name": "game", "profile": "bnb", "epics": [
      {"id": "gm-5", "title": "ranked matches", "system": "ui", "open": 0, "done": 3},
      {"id": "gm-6", "title": "lobby", "system": "ui", "open": 0, "done": 2},
      {"id": "gm-7", "title": "rank cards", "system": "ui", "open": 0, "done": 4},
      {"id": "gm-8", "title": "replays", "system": "ui", "open": 0, "done": 1}]}]'
  reconcile_epics
  # NEGATIVE CONTROL: a check still queued is no spent one
  assert_equal "$(spent_asks)" ''
  # gm-5's check was cancelled; gm-6's closed ok with its gap live in the outbox; gm-7's was returned by hand with no row to start it;
  # gm-8's ran DISPATCH_FIX_TRIES (2) times, each closed ok with no gap live
  agent-queue drop verify-gm-5-3 >/dev/null
  agent-queue move verify-gm-6-2 done --status ok >/dev/null
  printf '7\tfix(ui): lobby join button #p:game #of/gm-6\n' > "$NOTES_FIXTURE/outbox"
  agent-queue return verify-gm-7-4 --why 'not now' >/dev/null
  agent-queue move verify-gm-8-1 done --status ok >/dev/null
  run reconcile_epics
  assert_success
  refute_output --partial 'could not ask'
  # gm-7's return left no row to start it and no gap live, so its next try is queued (ar-11962); gm-8 has a try left too
  assert_equal "$(agent-queue list --json --state queued,held | jq -r .slug | sort | paste -sd,)" 'verify-gm-7-4-t2,verify-gm-8-1-t2'
  # only the cancelled gm-5 is spent with nothing live: gm-6's gap waits, gm-7 and gm-8 have a try left
  assert_equal "$(spent_asks | awk '{ print $4 }')" 'gm-5'
  agent-queue move verify-gm-8-1-t2 done --status ok >/dev/null
  run reconcile_epics
  assert_success
  refute_output --partial 'could not ask'
  run spent_asks
  assert_equal "$(cut -d' ' -f2-4 <<<"$output" | sort | paste -sd,)" 'pending question gm-5,pending question gm-8'
  assert_equal "$(grep -c 'Epic gm-5 (3 leaves landed) has no check left' <<<"$output")" 1
  assert_equal "$(grep -c 'Epic gm-8 (1 leaves landed) has no check left' <<<"$output")" 1
  # its resume carries each answer out, and its context names the last check
  id=$(awk '/gm-8/ { print $1 }' <<<"$output")
  run agent-ask show "$id"
  assert_output --partial 'notes --profile bnb ptask game done gm-8 --proof'
  assert_output --partial 'notes --profile bnb ptask game drop gm-8 --why'
  assert_output --partial 'agent-queue show verify-gm-8-1-t2 --json'
  # once: a pass with the ask open adds none, nor one after it closed, until the done count moves
  reconcile_epics
  agent-ask drop "$id" 'answered elsewhere' >/dev/null
  reconcile_epics
  assert_equal "$(spent_asks | wc -l)" 2
  # a gap landing raises the done count: its check is queued, and no ask
  epics_fixture '[{"name": "game", "profile": "bnb", "epics": [{"id": "gm-8", "title": "replays", "system": "ui", "open": 0, "done": 2}]}]'
  reconcile_epics
  assert_equal "$(agent-queue list --json --state queued,held | jq -r .slug | sort | paste -sd,)" 'verify-gm-7-4-t2,verify-gm-8-2'
  assert_equal "$(spent_asks | wc -l)" 2
}

@test "epic_gaps_live finds a gap early in a large outbox with SIGPIPE ignored and logs nothing (ar-9637)" {
  # With SIGPIPE ignored (the agentctl unit did so until ar-10085) a writer piped into grep -q got EPIPE once grep left on its
  # match, logged "Broken pipe", and pipefail read the live gap as none.
  local -A seen=([inboxes]='' [inbox]='' [asks]='')
  seen["outbox "]=$'7\tfix(ui): lobby join button #p:game #of/gm-6\n'"$(seq -f 'filler line %06g' 1 20000)"
  ( trap '' PIPE; set -o pipefail; epic_gaps_live '' gm-6 ) 2>"$BATS_TEST_TMPDIR/err" || fail "a live gap read as none: $(cat "$BATS_TEST_TMPDIR/err")"
  [ ! -s "$BATS_TEST_TMPDIR/err" ] || fail "it logged: $(cat "$BATS_TEST_TMPDIR/err")"
  # NEGATIVE CONTROL: an epic no line names has no live gap
  ! ( trap '' PIPE; set -o pipefail; epic_gaps_live '' gm-60 ) || fail "gm-60 read as live"
}

@test "reap: a game with a playtest.md files no playtest row, the lane is retired (ar-7223)" {
  project game beta "$SANDBOX/repos/game"
  mkdir -p "$SANDBOX/lab/game" && : > "$SANDBOX/lab/game/playtest.md"
  epics_fixture '[{"name": "game", "profile": "bnb", "dir": "'"$SANDBOX/lab/game"'", "epics": [{"id": "gm-5", "title": "hub", "system": "ui", "open": 0, "done": 3}]}]'
  reconcile_epics
  run jq -r .task <<<"$(agent-queue show verify-gm-5-3 --json)"
  assert_success
  # NEGATIVE CONTROL: the verify item was queued, so an empty task cannot pass the refutes
  assert_output --partial 'Verify epic gm-5 on game'
  refute_output --partial 'playtest'
  assert_output --partial 'post one agent-ask'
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

@test "end to end: the verify row sits under its epic, and closing it queues no second verify" {
  real_epic_board
  run reconcile_epics
  assert_success
  assert_equal "$(agent-queue list --json --state queued,held | jq -r .slug)" 'verify-gm-1-1'
  grep -qE -- '^- \[/\] check\(epics\): verify gm-1 live menus .*#of/gm-1 .*id:gm-3' "$board" ||
    fail "the verify row does not link its epic: $(cat "$board")"
  # its row closing adds no leaf: the next pass files nothing
  notes --profile personal ptask game --owner agent done gm-3 --proof run:1 >/dev/null
  reconcile_epics
  assert_equal "$(agent-queue list --json --state queued,held | jq -r .slug)" 'verify-gm-1-1'
  # NEGATIVE CONTROL: a gap row under the epic is a leaf, so its landing keys the next verify
  notes --profile personal ptask game --owner agent add --detail 'goal: the menu returns to the screen before it' --detail 'check: the menu test passes' -- 'fix(menu): the back button #size/s #of/gm-1' >/dev/null
  notes --profile personal ptask game --owner agent done gm-4 --proof pr:8 >/dev/null
  reconcile_epics
  assert_equal "$(agent-queue list --json --state queued,held | jq -r .slug | paste -sd,)" 'verify-gm-1-1,verify-gm-1-2'
  # and an open verify row never holds its epic: the check closes it on its proof
  grep -qE -- '^- \[/\] check\(epics\): verify gm-1 .*#of/gm-1 .*id:gm-5' "$board" ||
    fail "no open verify row under gm-1: $(cat "$board")"
  run notes --profile personal ptask game done gm-1 --proof run:2
  assert_success
}

@test "reap queues no verify item when the epics, the board or the queue cannot be read" {
  project game beta "$SANDBOX/repos/game"
  epics_fixture 'not json'
  run reconcile_epics
  assert_success
  assert_equal "$(agent-queue list --json --state queued,held | jq -r .slug)" ''
  # an unread board could hide an open leaf in another project
  epics_fixture '[{"name": "game", "profile": "bnb", "epics": [{"id": "gm-5", "title": "ranked matches", "open": 0, "done": 3}]}]'
  echo 'not json' > "$NOTES_FIXTURE/board.rows"
  run reconcile_epics
  assert_success
  assert_equal "$(agent-queue list --json --state queued,held | jq -r .slug)" ''
  # negative control: the same fixtures readable queue it
  rm "$NOTES_FIXTURE/board.rows"
  reconcile_epics
  assert_equal "$(agent-queue list --json --state queued,held | jq -r .slug)" 'verify-gm-5-3'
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
  # no ## Phases section: the plan owns no loose row, so the KPI counts none and the pass files none (ar-11056)
  loose_plan
  sed -i '/^## Phases/,$d;/^epic:/d' "$SANDBOX/orphan.md"
  : > "$NOTES_FIXTURE/board.rows"
  loose_row ar-92 '' 'fix(x): the item found this'
  printf '%s\n' '{"action":"filed","lane":"agent","id":"ar-92","text":"#agent #from/item-a fix(x): the item found this"}' > "$NOTES_FIXTURE/log.jsonl"
  run plan_open_loose_rows "$SANDBOX/orphan.md"
  assert_success
  assert_output ''
  run reconcile_plans
  assert_equal "$(adds)" 0
}

# 2026-12-09: 55 of 80 failed closes with no end_reason were the died close: a session gone with no PR and no
# transcript item_end could read (ar-8380).
@test "reap: a session gone with no PR and no transcript closes its item failed with end_reason stopped (ar-8380)" {
  project game beta "$SANDBOX/repos/game"
  started_item lost-pane lab:game-agent-1
  run cmd_reap
  assert_success
  assert_output --partial 'failed queue item lost-pane (game-agent-1 ended without closing it, end_reason stopped)'
  f=$(ls "$AGENT_QUEUE_DIR"/done/*/*-lost-pane.md)
  assert_equal "$(qfield "$f" status) $(qfield "$f" end_reason)" 'failed stopped'
  assert_equal "$(qfield "$f" note)" 'session game-agent-1 ended before it closed the item (end_reason: stopped)'
}

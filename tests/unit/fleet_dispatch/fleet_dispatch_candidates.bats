#!/usr/bin/env bats
# fleet-dispatch, which rows and queue items are candidates, the row gates, and the skip exits.
# One of the tests/unit/fleet_dispatch/*.bats files, split so CI shards can spread them (ar-6688);
# the fixtures and setup they share are in main.bash beside it.

load 'main'

@test "candidates: stage decides which projects dispatch: a prod project's row is judged, an off project's is refused with the off-list reason, a draft's is not read" {
  board_workers
  mkdir -p "$SANDBOX/repos/web" "$SANDBOX/repos/fin" "$SANDBOX/repos/sketch"
  project webapp prod "$SANDBOX/repos/web"
  project finance beta "$SANDBOX/repos/fin"
  project sketch draft "$SANDBOX/repos/sketch"
  export DISPATCH_OFF_PROJECTS=finance
  row webapp agent 'web fix' '- [ ] fix(api): the login redirect loops'
  row finance agent 'fin fix' '- [ ] fix(ledger): the totals are off'
  row finance agent 'fin ci' '- [ ] ci(ledger): cache the test deps #tier/3'
  row sketch agent 'sketch row' '- [ ] fix(ui): the button is off'
  off='no worker covers finance: it is on DISPATCH_OFF_PROJECTS, so its rows stay with the human'

  OFF_SAY=1 run --separate-stderr cmd_candidates
  assert_success
  assert_equal "$(jq -r '"\(.key)=\(.worker)"' <<<"$output" | paste -sd,)" 'web fix=board'
  assert_equal "$stderr" "fleet-dispatch: $off"
  # Judged: the next judge call gets the prod row, never a finance row, from the day or the tier-3 path.
  run --separate-stderr unjudged_rows
  assert_equal "$(jq -r .key <<<"$output" | paste -sd,)" 'web fix'
  # Only the command and a pass's judge read say it (OFF_SAY), so the many reads of one pass log it once.
  assert_equal "$stderr" ''
  # suggest lists each finance row with the off-list reason, never auto.
  run --separate-stderr cmd_suggest --json
  assert_equal "$(jq -r 'select(.project == "finance") | "\(.key)=\(.auto)/\(.blocked | join("; "))"' <<<"$output" | paste -sd,)" \
    "fin fix=false/$off,fin ci=false/$off"
  run cmd_covered
  assert_output 'webapp'
  # Negative control: with no off list, finance dispatches like any project at its stage.
  OFF_SAY=1 DISPATCH_OFF_PROJECTS='' run --separate-stderr cmd_candidates
  assert_equal "$(jq -r .key <<<"$output" | sort | paste -sd,)" 'fin fix,web fix'
  assert_equal "$stderr" ''
}

@test "row gates: a #rbw/ row waits on the board while rbw lacks it, the human's Start too; once listed it is promoted unjudged, the gate on its item and off its row" {
  project game beta "$SANDBOX/repos/game"
  gate_rbw
  row game agent ga-1 "- [ ] fix(game): wire the keys $T #rbw/infra/x <!-- id:ga-1 -->"
  run cmd_candidates
  assert_success
  assert_output ''
  run cmd_suggest --json
  assert_equal "$(jq -r 'select(.key == "ga-1") | .blocked | join("; ")' <<<"$output")" 'waits on rbw infra/x (not in rbw yet)'
  run cmd_promote --project game --agent --raw "- [ ] fix(game): wire the keys $T #rbw/infra/x <!-- id:ga-1 -->"
  assert_failure
  assert_output --partial 'skip game: ga-1 waits on rbw infra/x (not in rbw yet)'
  run grep -c 'ptask game --owner agent --exact start' "$NOTES_FIXTURE/calls.log"
  assert_output 0

  printf 'infra\tx\n' > "$NOTES_FIXTURE/rbw.list"
  rm -f "$NOTES_FIXTURE/rbw.calls"
  GATES_LOADED=''; load_gates   # as cmd_run does, once a pass
  DRY=0 JUDGE_RC='' fill_day
  # Committed work: no judge call and no verdict, yet it is queued.
  run grep -c 'judge called' "$NOTES_FIXTURE/calls.log"
  assert_output 0
  [[ " $(item_tags ga-1) " == *" rbw/infra/x "* ]]
  run grep -c 'ptask game --owner agent tag --remove rbw/infra/x ga-1' "$NOTES_FIXTURE/calls.log"
  assert_output 1
  assert_equal "$(cut -f2 "$NOTES_FIXTURE/rows.game.agent")" "- [/] fix(game): wire the keys $T <!-- id:ga-1 -->"
  # One rbw list for the whole pass, however many reads of the board it made.
  run grep -c '^rbw list' "$NOTES_FIXTURE/rbw.calls"
  assert_output 1
}

@test "promote: a queued row writes the promote stage's promoted step; a row that waits writes none (ar-7246)" {
  project game beta "$SANDBOX/repos/game"
  gate_rbw
  # NEGATIVE CONTROL: a row its gate holds is not promoted, so the chain log has no promote step for it.
  run cmd_promote --project game --agent --raw "- [ ] fix(game): wire the keys $T #rbw/infra/x <!-- id:ga-1 -->"
  assert_failure
  run grep -c 'ingest record --stage promote' "$NOTES_FIXTURE/calls.log"
  assert_output 0
  row game agent ga-2 "- [ ] fix(game): the door $T <!-- id:ga-2 -->"
  GATES_LOADED=''; load_gates
  promote "$(jq -cn '{profile: "bnb", project: "game", owner: "agent", key: "ga-2"}')" '' 'fix(game): the door' >/dev/null
  run grep -F 'ingest record --stage promote' "$NOTES_FIXTURE/calls.log"
  assert_output 'notes ingest record --stage promote --action promoted --from game --id ga-2 --item ga-2 --to queued --by fleet-dispatch -- fix(game): the door'
}

@test "row gates: a #hold/ row whose id or epic the hold grants is a candidate and promotes; an ungranted one waits (ar-5237)" {
  project game beta "$SANDBOX/repos/game"
  export AGENT_HOLD_DIR="$HOME/.agent/holds"
  # The real agent-hold over setup's always-clear stub: the copied agent-queue calls the one beside it.
  ln -sf "$REPO_ROOT/.local/bin/agent-hold" "$SANDBOX/bin/agent-hold"
  agent-hold set critical --kind resource --by coordinator "lockdown" >/dev/null
  agent-hold grant critical ga-1 ga-50 >/dev/null
  row game agent ga-1 "- [ ] fix(game): granted by its id $T #hold/critical <!-- id:ga-1 -->"
  row game agent ga-2 "- [ ] fix(game): granted by its epic $T #hold/critical #of/ga-50 <!-- id:ga-2 -->"
  row game agent ga-3 "- [ ] fix(game): granted nothing $T #hold/critical <!-- id:ga-3 -->"
  run cmd_candidates
  assert_success
  assert_equal "$(jq -r .key <<<"$output" | sort | paste -sd' ')" 'ga-1 ga-2'
  run cmd_suggest --json
  [ -n "$(jq -r 'select(.key == "ga-3") | .blocked | join("; ")' <<<"$output")" ]
  run cmd_promote --project game --agent --raw "- [ ] fix(game): granted nothing $T #hold/critical <!-- id:ga-3 -->"
  assert_failure
  assert_output --partial 'skip game: ga-3 waits on'
  GATES_LOADED=''; load_gates
  DRY=0 JUDGE_RC='' fill_day
  # The item keeps the gate, and agent-queue reads the same grant at its start.
  [[ " $(item_tags ga-1) " == *" hold/critical "* ]]
  [[ " $(item_tags ga-2) " == *" hold/critical "* ]]
  run ls "$AGENT_QUEUE_DIR"/*/*-ga-3.md
  assert_failure
}

@test "pull-after promotes the open rows gated #after/<id>, that row counted clear: high starts at once, normal and low wait their turn, another pending gate holds" {
  project game beta "$SANDBOX/repos/game"
  gate_rbw
  row game agent ga-1 "- [/] feat(game): the map first <!-- id:ga-1 -->"
  row game agent ga-2 "- [ ] feat(game): then its doors $T #high #after/ga-1 <!-- id:ga-2 -->"
  row game agent ga-3 "- [ ] feat(game): the paint $T #low #after/ga-1 <!-- id:ga-3 -->"
  row game agent ga-4 "- [ ] feat(game): the keys $T #after/ga-1 #rbw/infra/x <!-- id:ga-4 -->"
  row game agent ga-5 "- [ ] feat(game): unrelated $T <!-- id:ga-5 -->"
  row game agent ga-7 "- [ ] feat(game): the sounds $T #normal #after/ga-1 <!-- id:ga-7 -->"
  # The human's own row is not pulled: a cleared gate commits an agent row only.
  row game human gh-9 "- [ ] feat(game): the human's row $T #high #after/ga-1 <!-- id:gh-9 -->"
  run cmd_pull_after ga-1
  assert_success
  assert_output --partial "pull-after ga-1: ga-3 is low priority, so a pass starts it in its turn"
  assert_output --partial "pull-after ga-1: ga-7 is normal priority, so a pass starts it in its turn"
  assert_equal "$(grep -o 'start steps for ga-[0-9]*' <<<"$output" | paste -sd,)" 'start steps for ga-2'
  assert_equal "$(agent-queue list --state queued,held,running --json | jq -r .slug | sort | paste -sd,)" "ga-2,ga-3,ga-7"
  assert_output --partial "skip game: ga-4 waits on rbw infra/x"
  # The row it could not queue is in the log, which outlives the closing session's stderr; ga-2 is not.
  run grep -c 'pull-after ga-1: row ga-4 was not queued: skip game: ga-4 waits on rbw infra/x' "$FLEET_DISPATCH_JOURNAL"
  assert_output 1
  run grep -c 'row ga-2 was not queued' "$FLEET_DISPATCH_JOURNAL"
  assert_output 0
  run grep -c 'ptask game --owner agent tag --remove after/ga-1 ga-2' "$NOTES_FIXTURE/calls.log"
  assert_output 1
  # Negative controls: no id is usage; under the dispatch hold (it stops starts only) a high row is queued
  # and not started; under the promote hold nothing is pulled.
  run cmd_pull_after
  assert_failure 2
  row game agent ga-6 "- [ ] feat(game): the roof $T #high #after/ga-1 <!-- id:ga-6 -->"
  stub agent-hold '[ "$2" = dispatch ] && { echo "held: dispatch since 2026-12-01T09:00 by human: audit"; exit 1; }; exit 0'
  run cmd_pull_after ga-1
  assert_success
  assert_equal "$(agent-queue list --state queued,held --json | jq -r 'select(.slug == "ga-6") | .slug')" ga-6
  refute_output --partial 'start steps for'
  row game agent ga-8 "- [ ] feat(game): the porch $T #high #after/ga-1 <!-- id:ga-8 -->"
  stub agent-hold '[ "$2" = promote ] && { echo "held: promote since 2026-12-01T09:00 by human: audit"; exit 1; }; exit 0'
  run cmd_pull_after ga-1
  assert_success
  assert_output --partial "pull-after ga-1: promote is held, so the rows after it stay on the board (promote since 2026-12-01T09:00 by human: audit)"
  [ -z "$(agent-queue list --state queued,held --json | jq -r 'select(.slug == "ga-8") | .slug')" ]
}

@test "pull-after: a row whose needs: line asks N days after its fix merged waits on #at/ that long after the fix's close, and starts once it passes (ar-9405)" {
  project game beta "$SANDBOX/repos/game"
  row game agent ga-1 "- [/] fix(game): the fix <!-- id:ga-1 -->"
  row game agent ga-2 "- [ ] check(game): two days of runs $T #high #after/ga-1 <!-- id:ga-2 -->"
  row game agent ga-3 "- [ ] feat(game): the doors $T #high #after/ga-1 <!-- id:ga-3 -->"
  board_row game agent ga-2 '["high", "after/ga-1"]' '["needs: the fix merged, and start no sooner than 2 days after its merge"]'
  board_row game agent ga-3 '["high", "after/ga-1"]' '["needs: the fix merged"]'
  # The fix's item closed ok an hour ago, on a whole minute so the tag's minute is exact.
  local fin at
  fin=$(date -u -d '-1 hour' +%Y-%m-%dT%H:%M:00Z)
  at=$(date -d "@$(( $(date -d "$fin" +%s) + 2 * 86400 ))" +%Y-%m-%d/%H%M)
  started_item ga-1 x:y "" "" human done/2026-12-01
  sed -i "/^---\$/i status: ok\nfinished: $fin" "$(qitem done/2026-12-01 ga-1)"
  # --queue-only: what is queued is the point here; a high row would start, its gate met by the ok close.
  run cmd_pull_after --queue-only ga-1
  assert_success
  assert_output --partial "skip game: ga-2 waits until #at/$at: its needs: line asks that long after ga-1 merged"
  # The #at/ takes the cleared #after/'s place on the row; the row is not queued. A row with no such line is.
  run grep -c "ptask game --owner agent tag --add at/$at --remove after/ga-1 ga-2" "$NOTES_FIXTURE/calls.log"
  assert_output 1
  assert_equal "$(awk -F'\t' '$1 == "ga-2" { print $2 }' "$NOTES_FIXTURE/rows.game.agent")" "- [ ] check(game): two days of runs $T #high #at/$at <!-- id:ga-2 -->"
  assert_equal "$(agent-queue list --state queued,held --json | jq -r .slug | paste -sd,)" ga-3
  # A pass while that time is ahead skips it on the #at/ (the feed fixture is static: it is told the row's tags now).
  local needs='["needs: the fix merged, and start no sooner than 2 days after its merge"]'
  : > "$NOTES_FIXTURE/board.rows"; board_row game agent ga-2 "[\"high\", \"at/$at\"]" "$needs"
  GATES_LOADED=''; load_gates
  run promote "$(jq -cn '{profile: "bnb", project: "game", owner: "agent", key: "ga-2"}')" "" task
  assert_failure
  assert_output --partial "skip game: ga-2 waits on at ${at:0:10}T${at:11:2}:${at:13:2}"
  [ -z "$(qitem queued ga-2)" ] || fail "ga-2 was queued before its #at/"
  # Once it has passed the row is queued, with no second wait.
  sed -i "s|#at/$at|#at/2026-01-01/0000|" "$NOTES_FIXTURE/rows.game.agent"
  : > "$NOTES_FIXTURE/board.rows"; board_row game agent ga-2 '["high", "at/2026-01-01/0000"]' "$needs"
  GATES_LOADED=''; load_gates
  run promote "$(jq -cn '{profile: "bnb", project: "game", owner: "agent", key: "ga-2"}')" "" task
  assert_success
  [ -n "$(qitem queued ga-2)" ] || fail "ga-2 was not queued once its #at/ passed"
  # A fix that closed more than N days ago leaves nothing to wait for: the row is queued at once.
  row game agent ga-4 "- [ ] check(game): runs since $T #high #after/ga-1 <!-- id:ga-4 -->"
  board_row game agent ga-4 '["high", "after/ga-1"]' '["needs: 2 days after the fix merged"]'
  sed -i "s/^finished: .*/finished: $(date -u -d '-3 days' +%Y-%m-%dT%H:%M:%SZ)/" "$(qitem done/2026-12-01 ga-1)"
  GATES_LOADED=""
  run cmd_pull_after --queue-only ga-1
  assert_success
  refute_output --partial 'ga-4 waits until'
  [ -n "$(qitem queued ga-4)" ] || fail "ga-4 was not queued"
  # N is base 10: 08 days from a close 3 days ago is still ahead. A gate with no ok close leaves no wait.
  row game agent ga-5 "- [ ] check(game): a week of runs $T #high #after/ga-1 <!-- id:ga-5 -->"
  board_row game agent ga-5 '["high", "after/ga-1"]' '["needs: start 08 days after its merge"]'
  row game agent ga-9 "- [x] fix(game): by hand <!-- id:ga-9 -->"
  row game agent ga-6 "- [ ] check(game): no close to count from $T #high #after/ga-9 <!-- id:ga-6 -->"
  board_row game agent ga-6 '["high", "after/ga-9"]' '["needs: start 2 days after its merge"]'
  GATES_LOADED=""
  run cmd_pull_after --queue-only ga-1
  assert_output --regexp 'skip game: ga-5 waits until #at/[0-9]{4}-[0-9]{2}-[0-9]{2}/[0-9]{4}: '
  run cmd_pull_after --queue-only ga-9
  [ -n "$(qitem queued ga-6)" ] || fail "ga-6 was not queued: $output"
}

@test "a pass pulls the rows after a row closed with no queue item, as an ok close does, and only once (ar-4129)" {
  project game beta "$SANDBOX/repos/game"
  row game agent ga-1 "- [/] feat(game): the map first <!-- id:ga-1 -->"
  row game agent ga-2 "- [ ] feat(game): then its doors $T #low #after/ga-1 <!-- id:ga-2 -->"
  row game agent ga-8 "- [/] feat(game): the walls <!-- id:ga-8 -->"
  row game agent ga-9 "- [ ] feat(game): then its roof $T #low #after/ga-8 <!-- id:ga-9 -->"
  mkdir -p "$FLEET_DISPATCH_DIR"
  # The first pass records what waits; nothing has cleared, so nothing is pulled (pass.rs pass_prelude, restorepull.rs).
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  assert_equal "$(sort "$AFTER_PENDING" | paste -sd,)" "ga-1,ga-8"
  [ -z "$(agent-queue list --json)" ] || fail "a pass with nothing cleared queued $(agent-queue list --json)"
  # ga-1 is closed by hand (no item ran pull_after); ga-8 is still open: the negative control.
  notes ptask game --owner agent done ga-1
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  assert_equal "$(agent-queue list --json | jq -r .slug | paste -sd,)" "ga-2"
  assert_equal "$(cat "$AFTER_PENDING")" "ga-8"
  # The next pass does not pull ga-1 again.
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  refute_output --partial "pull-after ga-1"
}

@test "pull-after leaves an off project's rows on its board: DISPATCH_OFF_PROJECTS holds past an ok close" {
  project game beta "$SANDBOX/repos/game"
  row game agent ga-1 "- [/] feat(game): the map first <!-- id:ga-1 -->"
  row game agent ga-2 "- [ ] feat(game): then its doors $T #high #after/ga-1 <!-- id:ga-2 -->"
  DISPATCH_OFF_PROJECTS=game run cmd_pull_after ga-1
  assert_success
  refute_output --partial 'start steps for'
  [ -z "$(agent-queue list --state queued,held --json)" ]
  run grep -c 'pull-after ga-1: row ga-2 was not queued: skip game: ga-2: no worker covers game: it is on DISPATCH_OFF_PROJECTS' "$FLEET_DISPATCH_JOURNAL"
  assert_output 1
  # Negative control: back on, the same close queues and starts it.
  DISPATCH_OFF_PROJECTS='' run cmd_pull_after ga-1
  assert_equal "$(grep -o 'start steps for ga-[0-9]*' <<<"$output" | paste -sd,)" 'start steps for ga-2'
}

@test "a hand promote leaves an off project's row on its board, and only start --now takes it (ar-7273)" {
  project game beta "$SANDBOX/repos/game"
  row game agent ga-1 "- [ ] fix(game): wire the keys $T <!-- id:ga-1 -->"
  DISPATCH_OFF_PROJECTS=game run cmd_promote --project game --agent --raw "- [ ] fix(game): wire the keys $T <!-- id:ga-1 -->"
  assert_failure
  assert_output --partial 'skip game: ga-1: no worker covers game: it is on DISPATCH_OFF_PROJECTS'
  run grep -c 'ptask game --owner agent --exact start' "$NOTES_FIXTURE/calls.log"
  assert_output 0
  [ -z "$(agent-queue list --state queued,held --json)" ]
  # start --now is the human's word past the switch, and the log says so.
  export DISPATCH_OFF_PROJECTS=game
  START_NOW=1 run promote '{"profile": "bnb", "project": "game", "owner": "agent", "key": "ga-1"}' '' 'fix(game): wire the keys'
  assert_success
  assert_equal "$(agent-queue list --state queued,held --json | jq -r .slug)" ga-1
  run grep -c 'human start past #dispatch/off: game ga-1' "$FLEET_DISPATCH_JOURNAL"
  assert_output 1
}

@test "promote --raw finds a row aimed past the open release, as triage's every-release board read does (ar-7282)" {
  # store-sync-fresh's red row carried #v0.3.1 past the open v0.3.0: triage read it on every release, promote
  # only on the open one, so each pass refused it as changed and the trip sat 7h paged with no item (2026-12-01).
  project game beta "$SANDBOX/repos/game"
  echo v2.0.0 > "$NOTES_FIXTURE/later.version"
  row game agent ga-1 "- [ ] fix(game): the watch is red $T #v2.0.0 <!-- id:ga-1 -->"
  # NEGATIVE CONTROL: the open-release listing (what candidates read) leaves the later row out.
  run notes --profile bnb ptask game --owner agent list
  refute_output --partial 'id:ga-1'
  run cmd_promote --project game --agent --raw "- [ ] fix(game): the watch is red $T #v2.0.0 <!-- id:ga-1 -->"
  assert_success
  refute_output --partial 'not on the game agent board as given'
  assert_equal "$(agent-queue list --state queued,held --json | jq -r .slug)" ga-1
  # --row goes through the same row_line, so a later row given by its id promotes too.
  row game agent ga-2 "- [ ] fix(game): the other watch $T #v2.0.0 <!-- id:ga-2 -->"
  run cmd_promote --project game --agent --row ga-2
  assert_success
  assert_equal "$(agent-queue list --state queued,held --json | jq -r .slug | sort | paste -sd,)" ga-1,ga-2
}

@test "pull-after --queue-only queues the rows gated on the closed row and starts none" {
  project game beta "$SANDBOX/repos/game"
  row game agent ga-1 "- [/] feat(game): the map first <!-- id:ga-1 -->"
  row game agent ga-2 "- [ ] feat(game): then its doors $T #high #after/ga-1 <!-- id:ga-2 -->"
  run cmd_pull_after --queue-only ga-1
  assert_success
  assert_equal "$(agent-queue list --state queued,held --json | jq -r .slug | paste -sd,)" "ga-2"
  refute_output --partial 'start steps for'
}

@test "pull-after starts every high row gated on the closed row, though a start reads stdin" {
  # Every row gated on the closed one is read, whatever a start reads from stdin (chain-after-stuck).
  project game beta "$SANDBOX/repos/game"
  row game agent ga-1 "- [/] feat(game): the map first <!-- id:ga-1 -->"
  row game agent ga-2 "- [ ] feat(game): then its doors $T #high #after/ga-1 <!-- id:ga-2 -->"
  row game agent ga-3 "- [ ] feat(game): the paint $T #low #after/ga-1 <!-- id:ga-3 -->"
  row game agent ga-4 "- [ ] feat(game): then its roof $T #high #after/ga-1 <!-- id:ga-4 -->"
  run cmd_pull_after ga-1
  assert_success
  assert_equal "$(grep -o 'start steps for ga-[0-9]*' <<<"$output" | paste -sd,)" 'start steps for ga-2,start steps for ga-4'
  assert_equal "$(agent-queue list --state queued,held,running --json | jq -r .slug | sort | paste -sd,)" "ga-2,ga-3,ga-4"
}

@test "row gates: #ask/<id> holds until the ask is answered, the judge's answer too, and the cleared ask goes onto the item" {
  project game beta "$SANDBOX/repos/game"
  row game agent ga-1 "- [ ] feat(game): ship it $T #ask/a1 <!-- id:ga-1 -->"
  gate_ask a1 pending
  run cmd_candidates
  assert_output ''
  run cmd_suggest --json
  assert_equal "$(jq -r 'select(.key == "ga-1") | .blocked | join("; ")' <<<"$output")" 'waits on ask a1 (pending)'
  gate_ask a1 answered judge
  DRY=0 JUDGE_RC='' fill_day
  [[ " $(item_tags ga-1) " == *" ask/a1 "* ]]
}

@test "row gates: a gate read that fails starts no board row, and says so" {
  project game beta "$SANDBOX/repos/game"
  row game agent ga-1 "- [ ] fix(game): plain $T <!-- id:ga-1 -->"
  verdict game agent ga-1 dispatch
  stub agent-queue 'exit 1'
  run all_open
  assert_output --partial 'agent-queue gate --all failed (exit 1), so no board row starts this pass'
  refute_output --partial '"key"'
}

@test "picks and the tier-3 gate leave a keyed KPI_BOARD row to triage_promote when its route queues it; an unrouted red or a lesson guard still picks (ar-7445)" {
  echo '{"board": {"max_tier": 3}}' > "$DISPATCH_WORKERS"
  project game beta "$SANDBOX/repos/game"
  row game agent gf-1 "- [ ] fix(unit): agentctl@release-window.service failed: exit-code; fix with fleet-runners: read the unit journal $T <!-- id:gf-1 -->"
  row game agent gf-2 "- [ ] fix(runner): release-window is STALLED: 2026-12-03 why: 1 failed $T <!-- id:gf-2 -->"
  row game agent gf-3 "- [ ] fix(hold): liveness-x went red $T <!-- id:gf-3 -->"
  row game agent gf-4 "- [ ] fix(logs): comms error 0123abcd: boom $T <!-- id:gf-4 -->"
  row game agent gf-5 "- [ ] check(red): watch puck is red $T <!-- id:gf-5 -->"
  row game agent gf-6 "- [ ] check(lesson): guard 0123abcd: lesson recurred $T <!-- id:gf-6 -->"
  row game agent gf-7 "- [ ] fix(unit): agentctl@x.service failed: exit-code #tier/3 <!-- id:gf-7 -->"
  row game agent gf-8 "- [ ] check(red): runner foo is red $T <!-- id:gf-8 -->"
  row game agent gf-9 "- [ ] feat(x): plain work $T <!-- id:gf-9 -->"
  : > "$NOTES_FIXTURE/board.rows"
  for i in 1 2 3 4 5 6 7 8 9; do board_row game agent "gf-$i" '[]' '[]'; done
  # 2026-12-03: triage reopened the closed unit row while ar-5746 held its cause, and the fill queued it untagged
  for i in 1 2 3 4 5 6 8 9; do verdict game agent "gf-$i" dispatch; done
  verdict game agent gf-7 dispatch S 3
  # the route table (fleet/src/triage_files.rs): an agent route for every keyed row but the runner red and the lesson guard
  export TRIAGE_ROUTES="$SANDBOX/triage-routes"
  printf '%s\tagent\t-\tfix it\t-\n' '^fix\((unit|runner|hold|logs)\): ' '^check\(red\): watch ' > "$TRIAGE_ROUTES"
  export KPI_BOARD=game
  run picks "$(all_open)" 9
  assert_success
  assert_equal "$(jq -r .key <<<"$output" | sort | paste -sd,)" 'gf-6,gf-8,gf-9'
  run t3_taken
  assert_success
  assert_output ''
  # negative control: on a board triage does not file on, the fill is each row's only promoter
  export KPI_BOARD=agent-runtime
  run picks "$(all_open)" 9
  assert_success
  assert_equal "$(jq -r .key <<<"$output" | sort | paste -sd,)" 'gf-1,gf-2,gf-3,gf-4,gf-5,gf-6,gf-8,gf-9'
  run t3_taken
  assert_success
  assert_equal "$(jq -r .key <<<"$output" | paste -sd,)" 'gf-7'
  # an unreadable route table: triage_promote queues none of them, so the fill still may
  export KPI_BOARD=game TRIAGE_ROUTES="$SANDBOX/no-such-routes"
  run picks "$(all_open)" 9
  assert_success
  assert_equal "$(jq -r .key <<<"$output" | sort | paste -sd,)" 'gf-1,gf-2,gf-3,gf-4,gf-5,gf-6,gf-8,gf-9'
}

@test "row-state: every skip rule in the shipped policy maps to exactly one move (shape, sheet or gate)" {
  one_exit() {
    local r n bad=''
    for r in $(agent-core judge rules "$1"); do
      [ "$r" != fits ] && [ "$r" != legal-pr ] && [ "$r" != auth-pr ] || continue   # the dispatch rules: no skip, so no exit
      n=0
      [[ " $DISPATCH_PLAN_RULES " != *" $r "* ]] || n=$((n + 1))
      [[ " $DISPATCH_HUMAN_RULES " != *" $r "* ]] || n=$((n + 1))
      [ "$r" != waits ] || n=$((n + 1))
      [ "$n" = 1 ] || bad+=" $r"
    done
    [ -z "$bad" ] || { echo "no single exit:$bad"; return 1; }
  }
  run one_exit "$REPO_ROOT/.config/fleet-dispatch/policy.md"
  assert_success
  # negative control: a rule with no exit is caught
  cp "$REPO_ROOT/.config/fleet-dispatch/policy.md" "$SANDBOX/p.md"; echo '- (new-rule) a new skip' >> "$SANDBOX/p.md"
  run one_exit "$SANDBOX/p.md"
  assert_failure
  assert_output 'no single exit: new-rule'
}

@test "verdicts: the latest verdict per row, plan true on a skip by a DISPATCH_PLAN_RULES rule (fleet-bench next_up_blocked)" {
  plan_fixture
  run "$REPO_ROOT/.local/bin/fleet-dispatch" verdicts
  assert_success
  assert_equal "$(jq -r 'select(.plan) | .key' <<<"$output" | sort | paste -sd,)" 'ga-1,ga-3,ga-5,ga-7,gh-1'
  # negative controls: a design skip and a dispatch are no split's to make
  assert_equal "$(jq -r 'select(.plan | not) | .key' <<<"$output" | sort | paste -sd,)" 'ga-2,ga-4'
  DISPATCH_PLAN_RULES=bundle run "$REPO_ROOT/.local/bin/fleet-dispatch" verdicts
  assert_equal "$(jq -r 'select(.plan) | .key' <<<"$output" | paste -sd,)" 'ga-7'
}

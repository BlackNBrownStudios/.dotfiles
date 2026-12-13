#!/usr/bin/env bats
# A part of fleet_dispatch_candidates.bats (see its header), split so each part fits one pool shard, under tests/shard.sh's SHARD_POOL_SECONDS (ar-9351).
# shard-seconds: 84 (main run 49034096808's per-test JUnit times for these tests; tests/shard.sh reads it until main's table lists this file)
load 'main'


@test "a pass pulls the rows after a row closed with no queue item, as an ok close does, and only once (ar-4129)" {
  project game beta "$SANDBOX/repos/game"
  row game agent ga-1 "- [/] feat(game): the map first <!-- id:ga-1 -->"
  row game agent ga-2 "- [ ] feat(game): then its doors $T #low #after/ga-1 <!-- id:ga-2 -->"
  row game agent ga-8 "- [/] feat(game): the walls <!-- id:ga-8 -->"
  row game agent ga-9 "- [ ] feat(game): then its roof $T #low #after/ga-8 <!-- id:ga-9 -->"
  mkdir -p "$FLEET_DISPATCH_DIR"
  # The first pass records what waits; nothing has cleared, so nothing is pulled.
  GATES_LOADED=''; load_gates; pull_closed_after
  assert_equal "$(sort "$AFTER_PENDING" | paste -sd,)" "ga-1,ga-8"
  [ -z "$(agent-queue list --state queued --json)" ]
  # ga-1 is closed by hand (no item ran pull_after); ga-8 is still open: the negative control.
  notes ptask game --agent done ga-1
  GATES_LOADED=''; load_gates; pull_closed_after
  assert_equal "$(agent-queue list --state queued --json | jq -r .slug | paste -sd,)" "ga-2"
  assert_equal "$(cat "$AFTER_PENDING")" "ga-8"
  # The next pass does not pull ga-1 again.
  GATES_LOADED=''; load_gates; run pull_closed_after
  refute_output --partial "pull-after ga-1"
}

@test "pull-after leaves an off project's rows on its board: DISPATCH_OFF_PROJECTS holds past an ok close" {
  project game beta "$SANDBOX/repos/game"
  row game agent ga-1 "- [/] feat(game): the map first <!-- id:ga-1 -->"
  row game agent ga-2 "- [ ] feat(game): then its doors $T #high #after/ga-1 <!-- id:ga-2 -->"
  cmd_start() { echo "start $*" >> "$NOTES_FIXTURE/started"; }
  DISPATCH_OFF_PROJECTS=game run cmd_pull_after ga-1
  assert_success
  [ ! -e "$NOTES_FIXTURE/started" ]
  [ -z "$(agent-queue list --state queued --json)" ]
  run grep -c 'pull-after ga-1: row ga-2 was not queued: skip game: ga-2: no worker covers game: it is on DISPATCH_OFF_PROJECTS' "$FLEET_DISPATCH_JOURNAL"
  assert_output 1
  # Negative control: back on, the same close queues and starts it.
  DISPATCH_OFF_PROJECTS='' run cmd_pull_after ga-1
  assert_equal "$(cat "$NOTES_FIXTURE/started")" "start --item ga-2"
}

@test "a hand promote leaves an off project's row on its board, and only start --now takes it (ar-7273)" {
  project game beta "$SANDBOX/repos/game"
  row game agent ga-1 "- [ ] fix(game): wire the keys $T <!-- id:ga-1 -->"
  DISPATCH_OFF_PROJECTS=game run cmd_promote --project game --agent --raw "- [ ] fix(game): wire the keys $T <!-- id:ga-1 -->"
  assert_failure
  assert_output --partial 'skip game: ga-1: no worker covers game: it is on DISPATCH_OFF_PROJECTS'
  run grep -c 'ptask game --agent --exact start' "$NOTES_FIXTURE/calls.log"
  assert_output 0
  [ -z "$(agent-queue list --state queued --json)" ]
  # start --now is the human's word past the switch, and the log says so.
  DISPATCH_OFF_PROJECTS=game START_NOW=1 run cmd_promote --project game --agent --raw "- [ ] fix(game): wire the keys $T <!-- id:ga-1 -->"
  assert_success
  assert_equal "$(agent-queue list --state queued --json | jq -r .slug)" ga-1
  run grep -c 'human start past #dispatch/off: game ga-1' "$FLEET_DISPATCH_JOURNAL"
  assert_output 1
}

@test "a hand promote queues the row once its project is back on (negative control for ar-7273)" {
  project game beta "$SANDBOX/repos/game"
  row game agent ga-1 "- [ ] fix(game): wire the keys $T <!-- id:ga-1 -->"
  DISPATCH_OFF_PROJECTS='' run cmd_promote --project game --agent --raw "- [ ] fix(game): wire the keys $T <!-- id:ga-1 -->"
  assert_success
  assert_equal "$(agent-queue list --state queued --json | jq -r .slug)" ga-1
}

@test "promote --raw finds a row aimed past the open release, as triage's every-release board read does (ar-7282)" {
  # store-sync-fresh's red row carried #v0.3.1 past the open v0.3.0: triage read it on every release, promote
  # only on the open one, so each pass refused it as changed and the trip sat 7h paged with no item (2026-12-01).
  project game beta "$SANDBOX/repos/game"
  echo v2.0.0 > "$NOTES_FIXTURE/later.version"
  row game agent ga-1 "- [ ] fix(game): the watch is red $T #v2.0.0 <!-- id:ga-1 -->"
  # NEGATIVE CONTROL: the open-release listing (what candidates read) leaves the later row out.
  run rows bnb game agent
  assert_output ''
  run row_line bnb game agent ga-1
  assert_output "- [ ] fix(game): the watch is red $T #v2.0.0 <!-- id:ga-1 -->"
  run cmd_promote --project game --agent --raw "- [ ] fix(game): the watch is red $T #v2.0.0 <!-- id:ga-1 -->"
  assert_success
  refute_output --partial 'not on the game agent board as given'
  assert_equal "$(agent-queue list --state queued --json | jq -r .slug)" ga-1
  # --row goes through the same row_line, so a later row given by its id promotes too.
  row game agent ga-2 "- [ ] fix(game): the other watch $T #v2.0.0 <!-- id:ga-2 -->"
  run cmd_promote --project game --agent --row ga-2
  assert_success
  assert_equal "$(agent-queue list --state queued --json | jq -r .slug | sort | paste -sd,)" ga-1,ga-2
}

@test "pull-after --queue-only queues the rows gated on the closed row and starts none" {
  project game beta "$SANDBOX/repos/game"
  row game agent ga-1 "- [/] feat(game): the map first <!-- id:ga-1 -->"
  row game agent ga-2 "- [ ] feat(game): then its doors $T #high #after/ga-1 <!-- id:ga-2 -->"
  cmd_start() { echo "start $*" >> "$NOTES_FIXTURE/started"; }
  run cmd_pull_after --queue-only ga-1
  assert_success
  assert_equal "$(agent-queue list --state queued --json | jq -r .slug | paste -sd,)" "ga-2"
  [ ! -e "$NOTES_FIXTURE/started" ]
}

@test "pull-after starts every high row gated on the closed row, though a start reads stdin" {
  # Every row gated on the closed one is read, whatever a start reads from stdin (chain-after-stuck).
  project game beta "$SANDBOX/repos/game"
  row game agent ga-1 "- [/] feat(game): the map first <!-- id:ga-1 -->"
  row game agent ga-2 "- [ ] feat(game): then its doors $T #high #after/ga-1 <!-- id:ga-2 -->"
  row game agent ga-3 "- [ ] feat(game): the paint $T #low #after/ga-1 <!-- id:ga-3 -->"
  row game agent ga-4 "- [ ] feat(game): then its roof $T #high #after/ga-1 <!-- id:ga-4 -->"
  cmd_start() { cat >/dev/null; echo "start $*" >> "$NOTES_FIXTURE/started"; }
  run cmd_pull_after ga-1
  assert_success
  assert_equal "$(paste -sd, "$NOTES_FIXTURE/started")" "start --item ga-2,start --item ga-4"
  assert_equal "$(agent-queue list --state queued --json | jq -r .slug | sort | paste -sd,)" "ga-2,ga-3,ga-4"
}

@test "row gates: cleared gates commit an agent row only, the human's row still needs its verdict, and a gated row keeps its verdict's area" {
  echo '{"fleet": {"max_tier": 1}}' > "$DISPATCH_WORKERS"
  project game beta "$SANDBOX/repos/game"
  # at/0000 is past at any hour, so both rows' gates are clear.
  row game human gh-1 "- [ ] feat(game): the human's row $T #at/0000 <!-- id:gh-1 -->"
  row game agent ga-2 "- [ ] feat(game): the agent's row $T #at/0000 <!-- id:ga-2 -->"
  run cmd_candidates
  assert_equal "$(jq -r '"\(.lane) \(.key) \(.gated)"' <<<"$output" | sort | paste -sd,)" 'agent ga-2 true,human gh-1 null'
  run unjudged_rows
  assert_equal "$(jq -r .key <<<"$output")" gh-1
  # A skip verdict does not hold committed work, but the area it names does.
  verdict game agent ga-2 skip S 1 wilds
  started_item other-work lab:game-agent-3 run wilds
  run picks "$(all_open)" 2
  assert_output ''
  agent-queue move other-work done --status ok >/dev/null
  run picks "$(all_open)" 2
  assert_equal "$(jq -r '"\(.key) \(.area)"' <<<"$output")" 'ga-2 wilds'
}

@test "row owner (ar-7683): cleared gates commit an #owner/agent row on the human sheet; an #owner/human row on the agent board is judged, never picked, never a tier-3 row" {
  echo '{"fleet": {"max_tier": 1}}' > "$DISPATCH_WORKERS"
  project game beta "$SANDBOX/repos/game"
  row game human gh-1 "- [ ] feat(game): the agent's row on the sheet $T #owner/agent #at/0000 <!-- id:gh-1 -->"
  row game agent ga-2 "- [ ] feat(game): the human's row on the board $T #owner/human #at/0000 <!-- id:ga-2 -->"
  run cmd_candidates
  assert_equal "$(jq -r '"\(.lane) \(.key) \(.gated) \(.owner)"' <<<"$output" | sort | paste -sd,)" 'agent ga-2 null human,human gh-1 true agent'
  run unjudged_rows
  assert_equal "$(jq -r .key <<<"$output")" ga-2
  # NEGATIVE CONTROL: with both rows judged skip, only the agent's committed row is picked
  verdict game human gh-1 skip
  verdict game agent ga-2 skip
  run picks "$(all_open)" 2
  assert_equal "$(jq -r .key <<<"$output")" gh-1
  # a tier-3 row the human owns is no tier-3 pick; untagged, the same row is
  row game agent ga-3 "- [ ] feat(game): the human's tier-3 row #owner/human #tier/3 <!-- id:ga-3 -->"
  row game agent ga-4 "- [ ] feat(game): the agent's tier-3 row #tier/3 <!-- id:ga-4 -->"
  run t3_rows ''
  assert_equal "$(jq -r .key <<<"$output" | paste -sd,)" ga-4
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
  DRY=0 JUDGE_RC='' fill_day 2
  [[ " $(item_tags ga-1) " == *" ask:a1 "* ]]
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

@test "picks: a triage red row's unclear skip still picks; a plain row's unclear skip holds it (ar-5240)" {
  echo '{"fleet": {"max_tier": 1}}' > "$DISPATCH_WORKERS"
  project game beta "$SANDBOX/repos/game"
  row game agent gr-1 "- [ ] check(watch): game-nightly tripped since 2026-11-24, expected: green $T <!-- id:gr-1 -->"
  row game agent gr-2 "- [ ] fix the nightly somehow $T <!-- id:gr-2 -->"
  : > "$NOTES_FIXTURE/board.rows"
  board_row game agent gr-1 '[]' '[]'; board_row game agent gr-2 '[]' '[]'
  # ar-2957 (2026-11-24): the judge read the nightly red as open-ended, and its third verdict named no area.
  skipv gr-1 unclear 'open-ended nightly red' false; skipv gr-2 unclear 'vague' false
  jq -c 'if .key == "gr-1" then .area = "" else . end' "$FLEET_DISPATCH_DIR/verdicts.jsonl" > "$SANDBOX/v" && mv "$SANDBOX/v" "$FLEET_DISPATCH_DIR/verdicts.jsonl"
  # negative control: the plain row's unclear skip holds it; the red row starts, as its own area
  run picks "$(all_open)" 5
  assert_success
  assert_equal "$(jq -r '"\(.key)=\(.area)"' <<<"$output" | paste -sd,)" 'gr-1='
  # suggest lists what picks starts: the red row as dispatch, the plain row as a judge skip
  run cmd_suggest --json
  assert_success
  assert_equal "$(jq -r '"\(.key)=\(.verdict)"' <<<"$output" | sort | paste -sd,)" 'gr-1=dispatch,gr-2=skip'
  # an unclear red row that also needs the human is not a dispatch: picks skips it and suggest says skip
  jq -c 'if .key == "gr-1" then .agent_only = false else . end' "$FLEET_DISPATCH_DIR/verdicts.jsonl" > "$SANDBOX/v" && mv "$SANDBOX/v" "$FLEET_DISPATCH_DIR/verdicts.jsonl"
  run picks "$(all_open)" 5
  assert_success
  assert_output ''
  run cmd_suggest --json
  assert_equal "$(jq -r 'select(.key == "gr-1") | .verdict' <<<"$output")" skip
}

@test "picks, t3_ready and suggest leave a triage red on KPI_BOARD to triage_promote; one on any other board still picks (ar-6096)" {
  echo '{"fleet": {"max_tier": 3}}' > "$DISPATCH_WORKERS"
  project game beta "$SANDBOX/repos/game"
  row game agent gr-1 "- [ ] check(watch): game-gate-budget tripped since 2026-11-16, expected: x $T <!-- id:gr-1 -->"
  row game agent gr-3 "- [ ] check(watch): game-gate-spread tripped since 2026-11-16, expected: x $T <!-- id:gr-3 -->"
  row game agent gr-5 "- [ ] check(alert): game Disk firing since 2026-11-25 $T <!-- id:gr-5 -->"
  : > "$NOTES_FIXTURE/board.rows"
  board_row game agent gr-1 '[]' '[]'; board_row game agent gr-3 '[]' '[]'; board_row game agent gr-5 '[]' '[]'
  # 2026-11-30: the judge read the owned red as a dispatch, and the fill queued it with no cause tag
  verdict game agent gr-1 dispatch; verdict game agent gr-3 dispatch S 3; verdict game agent gr-5 dispatch
  export KPI_BOARD=game
  run picks "$(all_open)" 5
  assert_success
  assert_output ''
  run t3_ready "$(all_open)"
  assert_success
  assert_output ''
  run cmd_suggest --json
  assert_success
  assert_equal "$(jq -r 'select(.key == "gr-1") | .blocked | join(";")' <<<"$output")" 'fleet-bench triage queues it'
  # negative control: on a board triage does not file on, the fill is the row's only promoter
  export KPI_BOARD=agent-runtime
  run picks "$(all_open)" 5
  assert_success
  assert_equal "$(jq -r .key <<<"$output" | sort | paste -sd,)" 'gr-1,gr-5'
  run t3_ready "$(all_open)"
  assert_success
  assert_equal "$(jq -r .key <<<"$output" | paste -sd,)" 'gr-3'
}

@test "picks, t3_ready and suggest leave a red filed as written (#from/fleet-bench first) to triage_promote; an unrouted keyed one still picks (ar-8987)" {
  echo '{"fleet": {"max_tier": 3}}' > "$DISPATCH_WORKERS"
  project game beta "$SANDBOX/repos/game"
  # 2026-12-11: the fill queued this alert row without its cause tag, so triage reopened it after its fix landed
  row game agent gt-1 "- [ ] #agent #from/fleet-bench check(alert): NodeDiskLow asus-laptop firing $T <!-- id:gt-1 -->"
  row game agent gt-2 "- [ ] #from/fleet-bench check(watch): game-gate-spread tripped since 2026-11-16, expected: x $T <!-- id:gt-2 -->"
  row game agent gt-3 "- [ ] #from/fleet-bench fix(hold): liveness-x went red $T <!-- id:gt-3 -->"
  row game agent gt-4 "- [ ] #from/fleet-bench check(lesson): guard 0123abcd: lesson recurred $T <!-- id:gt-4 -->"
  : > "$NOTES_FIXTURE/board.rows"
  for i in 1 2 3 4; do board_row game agent "gt-$i" '[]' '[]'; done
  verdict game agent gt-1 dispatch; verdict game agent gt-2 dispatch S 3; verdict game agent gt-3 dispatch; verdict game agent gt-4 dispatch
  # the route table queues the hold row (triage_queued_json reads it by its key) and not the lesson guard
  export TRIAGE_ROUTES="$SANDBOX/triage-routes"
  printf '%s\tagent\t-\tfix it\t-\n' '^fix\(hold\): ' > "$TRIAGE_ROUTES"
  export KPI_BOARD=game
  run picks "$(all_open)" 5
  assert_success
  assert_equal "$(jq -r .key <<<"$output" | paste -sd,)" 'gt-4'
  run t3_ready "$(all_open)"
  assert_success
  assert_output ''
  run cmd_suggest --json
  assert_success
  assert_equal "$(jq -r 'select(.key == "gt-1" or .key == "gt-2" or .key == "gt-3") | .blocked | join(";")' <<<"$output" | sort -u)" 'fleet-bench triage queues it'
  # negative control: on a board triage does not file on, the fill is each row's only promoter
  export KPI_BOARD=agent-runtime
  run picks "$(all_open)" 5
  assert_success
  assert_equal "$(jq -r .key <<<"$output" | sort | paste -sd,)" 'gt-1,gt-3,gt-4'
  run t3_ready "$(all_open)"
  assert_success
  assert_equal "$(jq -r .key <<<"$output" | paste -sd,)" 'gt-2'
}

@test "picks and t3_ready leave a keyed KPI_BOARD row to triage_promote when its route queues it; an unrouted red or a lesson guard still picks (ar-7445)" {
  echo '{"fleet": {"max_tier": 3}}' > "$DISPATCH_WORKERS"
  project game beta "$SANDBOX/repos/game"
  row game agent gf-1 "- [ ] fix(unit): agentctl@release-window.service failed: exit-code; fix with fleet-runners: read the unit journal $T <!-- id:gf-1 -->"
  row game agent gf-2 "- [ ] fix(runner): release-window is STALLED: 2026-12-03 why: 1 failed $T <!-- id:gf-2 -->"
  row game agent gf-3 "- [ ] fix(hold): liveness-x went red $T <!-- id:gf-3 -->"
  row game agent gf-4 "- [ ] fix(logs): comms error 0123abcd: boom $T <!-- id:gf-4 -->"
  row game agent gf-5 "- [ ] check(red): watch puck is red $T <!-- id:gf-5 -->"
  row game agent gf-6 "- [ ] check(lesson): guard 0123abcd: lesson recurred $T <!-- id:gf-6 -->"
  row game agent gf-7 "- [ ] fix(unit): agentctl@x.service failed: exit-code $T <!-- id:gf-7 -->"
  row game agent gf-8 "- [ ] check(red): runner foo is red $T <!-- id:gf-8 -->"
  row game agent gf-9 "- [ ] feat(x): plain work $T <!-- id:gf-9 -->"
  : > "$NOTES_FIXTURE/board.rows"
  for i in 1 2 3 4 5 6 7 8 9; do board_row game agent "gf-$i" '[]' '[]'; done
  # 2026-12-03: triage reopened the closed unit row while ar-5746 held its cause, and the fill queued it untagged
  for i in 1 2 3 4 5 6 8 9; do verdict game agent "gf-$i" dispatch; done
  verdict game agent gf-7 dispatch S 3
  # the route table (lib/triage-routes.sh): an agent route for every keyed row but the runner red and the lesson guard
  export TRIAGE_ROUTES="$SANDBOX/triage-routes"
  printf '%s\tagent\t-\tfix it\t-\n' '^fix\((unit|runner|hold|logs)\): ' '^check\(red\): watch ' > "$TRIAGE_ROUTES"
  export KPI_BOARD=game
  run picks "$(all_open)" 9
  assert_success
  assert_equal "$(jq -r .key <<<"$output" | sort | paste -sd,)" 'gf-6,gf-8,gf-9'
  run t3_ready "$(all_open)"
  assert_success
  assert_output ''
  # negative control: on a board triage does not file on, the fill is each row's only promoter
  export KPI_BOARD=agent-runtime
  run picks "$(all_open)" 9
  assert_success
  assert_equal "$(jq -r .key <<<"$output" | sort | paste -sd,)" 'gf-1,gf-2,gf-3,gf-4,gf-5,gf-6,gf-8,gf-9'
  run t3_ready "$(all_open)"
  assert_success
  assert_equal "$(jq -r .key <<<"$output" | paste -sd,)" 'gf-7'
  # an unreadable route table: triage_promote queues none of them, so the fill still may
  export KPI_BOARD=game TRIAGE_ROUTES="$SANDBOX/no-such-routes"
  run picks "$(all_open)" 9
  assert_success
  assert_equal "$(jq -r .key <<<"$output" | sort | paste -sd,)" 'gf-1,gf-2,gf-3,gf-4,gf-5,gf-6,gf-8,gf-9'
}

@test "human lane: the board worker judges a human row, so a human row is a candidate; an epic on it is never judged (ar-7225)" {
  board_workers
  project game beta "$SANDBOX/repos/game"
  # no #worker tag: the board worker is the only one that may take them
  row game human gh-1 "- [ ] feat(game): the human's row <!-- id:gh-1 -->"
  row game human gh-2 "- [ ] epic(game): the whole season #high <!-- id:gh-2 -->"
  row game agent ga-1 "- [ ] feat(game): the agent's row <!-- id:ga-1 -->"
  run cmd_candidates
  assert_success
  assert_equal "$(jq -r '"\(.lane):\(.key):\(.worker)"' <<<"$output" | sort | paste -sd,)" 'agent:ga-1:board,human:gh-1:board'
  # negative control: a worker pinned to the agent lane (the old workers.json) leaves the human row out
  jq '.board.lane = "agent"' "$DISPATCH_WORKERS" > "$SANDBOX/workers-pinned.json"
  DISPATCH_WORKERS="$SANDBOX/workers-pinned.json" run cmd_candidates
  assert_equal "$(jq -r '"\(.lane):\(.key)"' <<<"$output" | sort | paste -sd,)" 'agent:ga-1'
}

@test "row-state: every skip rule in the shipped policy maps to exactly one move (shape, sheet or gate)" {
  one_exit() {
    local r n bad=''
    for r in $(judge_rules "$1"); do
      [ "$r" != fits ] && [ "$r" != legal-pr ] || continue   # the dispatch rules: no skip, so no exit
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
  run cmd_verdicts
  assert_success
  assert_equal "$(jq -r 'select(.plan) | .key' <<<"$output" | sort | paste -sd,)" 'ga-1,ga-3,ga-5,ga-7,gh-1'
  # negative controls: a design skip and a dispatch are no split's to make
  assert_equal "$(jq -r 'select(.plan | not) | .key' <<<"$output" | sort | paste -sd,)" 'ga-2,ga-4'
  DISPATCH_PLAN_RULES=bundle run cmd_verdicts
  assert_equal "$(jq -r 'select(.plan) | .key' <<<"$output" | paste -sd,)" 'ga-7'
}

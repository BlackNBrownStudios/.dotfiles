#!/usr/bin/env bats
# fleet-dispatch, a `run` pass against its floors: the human floor, the sprint and ask rows it promotes first, and the
# gates every start obeys. What a floor, a gate and the starved read decide is tested in Rust beside them (fleet
# src/dispatch: marks.rs, pace.rs, load.rs, starved.rs); these run the verb. Setup and fixtures: common.bash.

load 'common'

# plan_queued <name> <checklist> [agent-queue add flags] -- the plan's open phases queued as the human
# queues an approved plan (agent-queue add --plan), slugs <name>-p<n>.
plan_queued() {
  local name=$1 body=$2; shift 2
  printf '# %s\n\n## Phases\n\n%b\n' "$name" "$body" > "$SANDBOX/$name.md"
  agent-queue add --plan "$SANDBOX/$name.md" --project game --priority high "$@" >/dev/null
}

# A machine with every run unit held: urgent and high items alike wait for room (ar-2832).
full_fleet() {
  project game beta "$SANDBOX/repos/game"
  run_room 0
}

# pace_shut -- run units free, but the one account is refused for its weekly pace alone:
# only the human floor starts.
pace_shut() {
  project game beta "$SANDBOX/repos/game"
  run_room 6
  acct alt:pace:/home/u/.claude-personal
}


# 2026-11-10: four urgent from:human items sat 2h with 11 run units free, the only account 4 points over
# its weekly pace. The human's rule: limits never cut off their own work.
@test "human floor: an urgent item from the human and a ready phase of an approved plan start on an account past its pace alone; a plain high one and an agent's do not" {
  pace_shut
  stub wt 'echo "wt $* :: $WT_NEW_CMD" >> "$NOTES_FIXTURE/calls.log"; echo "game-agent-1"'
  agent-queue add --project game --slug lo --priority high "plain high" >/dev/null
  agent-queue add --project game --slug ag --priority urgent --from shepherd "agent urgent" >/dev/null
  # Negative control: nothing queued is the human's own, so the weekly pace holds every item.
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  assert_output --partial 'over its weekly pace'
  assert_not_called 'wt new'
  agent-queue add --project game --slug hu --priority urgent "human urgent" >/dev/null
  plan_queued pa '- [ ] one'
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  assert_success
  assert_output --partial 'started queue item hu on the human floor, past the weekly pace'
  assert_output --partial 'started queue item pa-p1 on the human floor, past the weekly pace: a ready phase of a plan the human approved'
  refute_output --partial 'started queue item lo'
  refute_output --partial 'started queue item ag'
  assert_called 'CLAUDE_CONFIG_DIR=/home/u/.claude-personal claude --model'
  assert_equal "$(outcome)" WORKED
}


# 2026-11-20: at load 29.6 to 77 on 28 cores the load gate held every approved plan phase for a day,
# so the human chose a floor of 2 plan starts past load, as reds have (ask GwQIYE a).
@test "floors obey load: over DISPATCH_MAX_LOAD a red, an open sprint's urgent row and an approved plan phase all wait; under it the red starts before a plain item" {
  project game beta "$SANDBOX/repos/game"
  acct alt:ok:/home/u/.claude-personal
  export DISPATCH_MAX_LOAD=1
  stub wt 'echo "wt $* :: $WT_NEW_CMD" >> "$NOTES_FIXTURE/calls.log"; echo "game-agent-1"'
  jq -nc '[{project: "game", queued: false, tasks: [{id: "sp-urg", state: "open"}]}]' > "$NOTES_FIXTURE/board.sprints"
  agent-queue add --project game --slug p --priority high "plain p" >/dev/null
  agent-queue add --project game --slug sp-urg --priority urgent --tags sprint --from board:game:sp-urg "sprint, urgent" >/dev/null
  plan_queued pa '- [ ] one'
  agent-queue add --project game --slug r --tags 'red cause:ab12' "fix r" >/dev/null
  echo "$(( $(nproc) * 2 )).00 1 1 1/1 1" > "$DISPATCH_LOADAVG"
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  assert_success
  assert_output --partial 'over the'
  refute_output --partial 'started queue item'
  assert_not_called 'wt new'
  # Negative control: the load under the line, the red goes first and the plain item waits for the next start.
  echo '0.10 0.10 0.10 1/1 1' > "$DISPATCH_LOADAVG"
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  assert_success
  assert_equal "$(grep -o 'started queue item [a-z0-9-]*' <<<"$output" | awk 'NR<=1')" 'started queue item r'
  refute_output --partial 'started queue item p '
}


@test "sprint tag sync: a queued item loses sprint when its row leaves the sprint or it closes, gains sprint when it joins, and keeps tags if the board read fails" {
  full_fleet
  agent-queue add --project game --slug sp-left --priority urgent --tags "sprint foo" --from board:game:sp-left "left sprint" >/dev/null
  agent-queue add --project game --slug sp-closed --priority high --tags sprint --from board:game:sp-closed "sprint closed" >/dev/null
  agent-queue add --project game --slug sp-joined --priority urgent --from board:game:sp-joined "joined sprint" >/dev/null
  # sp-joined is in the open sprint; sp-left and sp-closed are not.
  jq -nc '[{project: "game", queued: false, tasks: [{id: "sp-joined", state: "open"}]}]' > "$NOTES_FIXTURE/board.sprints"
  assert_equal "$(qfield "$(qitem queued sp-closed)" tags)" "sprint"
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  assert_success
  assert_output --partial 'queue item sp-closed: removed sprint tag (game:sp-closed left the open sprint)'
  assert_output --partial 'queue item sp-left: removed sprint tag'
  assert_equal "$(qfield "$(qitem queued sp-joined)" tags)" "sprint"
  refute_output --partial 'started queue item sp-left'
  assert_equal "$(qfield "$(qitem queued sp-left)" tags)" "foo"
  assert_equal "$(qfield "$(qitem queued sp-closed)" tags)" ""
  # When the board read fails, sync_sprint_tags leaves existing sprint tags untouched.
  agent-queue set sp-closed tags=sprint >/dev/null
  stub notes 'exit 1'
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  assert_success
  assert_equal "$(qfield "$(qitem queued sp-closed)" tags)" "sprint"
  # An empty read that exits 0 is a failed one too.
  stub notes 'exit 0'
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  assert_success
  refute_output --partial 'removed sprint tag'
  assert_equal "$(qfield "$(qitem queued sp-closed)" tags)" "sprint"
}


@test "sprint rows: an urgent sprint row still on the board is promoted ahead of the queue pass with the rest, and with every run unit held it does not start" {
  full_fleet
  row game human sp-1 "- [ ] fix(game): boss soft-locks #urgent $T <!-- id:sp-1 -->"
  verdict game human sp-1 dispatch S 1 boss
  # A row off the sprint is promoted in the same pass, without the sprint tag.
  row game human sp-2 "- [ ] fix(game): menu flicker #urgent $T <!-- id:sp-2 -->"
  verdict game human sp-2 dispatch S 1 menu
  jq -nc '[{project: "game", queued: false, tasks: [{id: "sp-1", state: "open"}]}]' > "$NOTES_FIXTURE/board.sprints"
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  assert_success
  assert_output --partial 'promoted 2 row(s) ahead of the queue pass'
  assert_output --partial 'run units held, none free'
  [ -n "$(qitem queued sp-1)" ] || fail "the open sprint's row was not queued"
  grep -q '^tags:.*sprint' "$(qitem queued sp-1)" || fail "the sprint row's item has no sprint tag"
  [ -n "$(qitem queued sp-2)" ] || fail "the promote did not queue the off-sprint row"
  ! grep -q '^tags:.*sprint' "$(qitem queued sp-2)" || fail "the off-sprint row was queued as a sprint row"
  refute_output --partial 'started queue item sp-1'
}


# ar-3471: the human floor only saw a QUEUED fresh ask, and the board fill does not run behind
# a gate or a full target, so a #requested row asked today sat on the board. the pass's one promote queues it first.
@test "ask floor: a #requested row asked inside DISPATCH_ASK_FRESH_H is queued and starts past the weekly pace; an old one, an agent's and a plain one wait" {
  pace_shut
  export DISPATCH_NOTES_INGEST="$SANDBOX/ingest.jsonl"
  stub wt 'echo "wt $* :: $WT_NEW_CMD" >> "$NOTES_FIXTURE/calls.log"; echo "game-agent-1"'
  row game human old-ask "- [ ] fix(game): an old ask #requested since:$(date -d '-3 days' +%F) $T <!-- id:old-ask -->"
  row game human agent-ask "- [ ] fix(game): an agent follow-up #requested since:$(date +%F) $T <!-- id:agent-ask -->"
  row game human plain "- [ ] fix(game): no ask since:$(date +%F) $T <!-- id:plain -->"
  jq -cn '{id: "agent-ask", action: "added", want: "human", by: "agent", session_id: "s-1"}' > "$DISPATCH_NOTES_INGEST"
  for k in old-ask agent-ask plain; do verdict game human "$k" dispatch S 1 "$k"; done
  # Negative control: none is a fresh ask of the human's, so the human floor starts none and the weekly pace holds the pass; the promote queued all three.
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  assert_output --partial 'promoted 3 row(s) ahead of the queue pass'
  # Each item carries its row's own date, which the floor reads: a pass also promotes week-old rows (review of #2589).
  grep -q "^asked: $(date -d '-3 days' +%F)$" "$(qitem queued old-ask)" || fail "the item has no asked: from its row: $(cat "$(qitem queued old-ask)")"
  assert_not_called 'wt new'
  row game human new-ask "- [ ] fix(game): a new ask #requested since:$(date +%F) $T <!-- id:new-ask -->"
  verdict game human new-ask dispatch S 1 new-ask
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  assert_success
  assert_output --partial 'promoted 1 row(s) ahead of the queue pass'
  assert_output --partial 'started queue item new-ask on the human floor, past the weekly pace'
  refute_output --partial 'started queue item old-ask'
  refute_output --partial 'started queue item agent-ask'
  refute_output --partial 'started queue item plain'
}


@test "memory room: with none here an item places on a worker or waits, and a red no worker may run waits too (ar-7433 P6)" {
  project game beta "$SANDBOX/repos/game"
  acct main:ok
  # Half a session above the 20% floor.
  printf 'MemTotal: 10485760 kB\nMemAvailable: 2621440 kB\n' > "$DISPATCH_MEMINFO"
  agent-queue add --project game --slug hi --priority high "plain high" >/dev/null
  # No worker takes it, so it waits rather than start here past the memory room.
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  assert_success
  refute_output --partial 'started queue item hi'
  assert_not_called 'wt new'
  # A worker with room takes it.
  worker '2.0 16 1 50' true
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  assert_success
  assert_output --partial 'started queue item hi on razer-laptop'
  assert_called "wt new --host razer-laptop --server lab --detach -c $SANDBOX/repos/game :: AGENT_QUEUE_ITEM=hi"
  # A red stays on this machine (host_agent), and it waits for its memory as any start here does.
  agent-queue add --project game --slug r1 --tags 'red cause:a' "fix r1" >/dev/null
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  assert_success
  refute_output --partial 'started queue item r1'
  # With that room, the red still waits for an account under its weekly pace, and for fleet-assess.
  printf 'MemTotal: 10485760 kB\nMemAvailable: 3670016 kB\n' > "$DISPATCH_MEMINFO"
  acct main:pace
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  assert_success
  assert_output --partial 'over its weekly pace'
  refute_output --partial 'started queue item r1'
  acct main:ok
  stub fleet-assess '[ "$1" = --watch-probe ] && exit 1; [ "$1" = --github ] && echo "github: 4000/5000 REST calls left, resets 13:00"; exit 0'
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  assert_success
  assert_output --partial 'fleet-assess says HOLD'
  refute_output --partial 'started queue item r1'
  stub fleet-assess '[ "$1" = --github ] && echo "github: 4000/5000 REST calls left, resets 13:00"; exit 0'
  # NEGATIVE CONTROL: with room for a session here, the red starts here, never on the worker.
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  assert_success
  assert_output --partial 'started queue item r1'
  run grep -c 'host razer-laptop.*AGENT_QUEUE_ITEM=r1' "$NOTES_FIXTURE/calls.log"
  assert_output 0
}

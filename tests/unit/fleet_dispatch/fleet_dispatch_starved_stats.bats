#!/usr/bin/env bats
# fleet-dispatch, what a pass starts, what holds a waiting item (starved, stopped) and the stats verb.
# One of the tests/unit/fleet_dispatch/*.bats files, split so CI shards can spread them (ar-6688);
# the fixtures and setup they share are in main.bash beside it.

load 'main'

@test "a queue item runs /one-shot in bypass mode, a tier3 item behind the red-fix gate, a plan item in plan mode" {
  project game beta "$SANDBOX/repos/game"
  stub wt 'printf "%s\n" "$WT_NEW_CMD" >> "$NOTES_FIXTURE/cmds.log"; echo "game-agent-1"'
  agent-queue add --project game --slug a "do a"
  agent-queue add --project game --slug n --tags tier3 "do n"
  agent-queue add --project game --slug p --mode plan "plan p"
  for s in a n p; do cmd_start --item "$s" >/dev/null || fail "start $s"; done
  mask_sid "$NOTES_FIXTURE/cmds.log"
  run cat "$NOTES_FIXTURE/cmds.log"
  assert_line --index 0 --partial "AGENT_QUEUE_ITEM=a ${LAUNCH_ENV}env -u CLAUDE_CONFIG_DIR claude --model opus --disallowedTools Workflow,ScheduleWakeup,Artifact --session-id SID --permission-mode bypassPermissions"
  assert_output --partial '/one-shot do a'
  assert_output --partial '/one-shot do n'
  refute_output --partial -- '--pr-only'
  assert_output --partial 'This is tier 3 (harness or tooling)'
  assert_output --partial "AGENT_QUEUE_ITEM=p ${LAUNCH_ENV}env -u CLAUDE_CONFIG_DIR claude --model opus --disallowedTools Workflow,ScheduleWakeup,Artifact --session-id SID --permission-mode plan --allow-dangerously-skip-permissions"
  refute_output --partial '/one-shot plan p'
  # An item with no board row still names itself in its PR body, and names no Task line.
  assert_output --partial 'The PR body carries the line "Item: a".'
}

@test "starved: an urgent or high item runnable over the limit with no run start in that time fails and names it; holds, low, new, a recent run start and a dispatch hold do not, a hand start does not clear it" {
  local old new ago2h
  old=$(date -u -d '-2 hours' +%Y-%m-%dT%H:%M:%SZ); new=$(date -u -d '-5 minutes' +%Y-%m-%dT%H:%M:%SZ)
  ago2h=$(date -d '-2 hours' '+%Y-%m-%d %H:%M')
  queued_item fresh urgent "$new"
  queued_item low-old low "$old"
  # A dated tag a day out: an at:HH:MM tag is past its time for part of every day.
  queued_item tagged-old high "$old" "at:$(date -d '+1 day' +%Y-%m-%dT%H:%M)"
  queued_item after-old urgent "$old" '' never-done
  run cmd_starved
  assert_success
  assert_output ''
  queued_item stuck high "$old"
  . "$HOME/.local/lib/agent-proof.sh"; mkdir -p "$(proof_state_dir)/fleet-dispatch"
  [[ "$(proof_state_dir)" == "$HOME"/* || "$(proof_state_dir)" == "$SANDBOX"/* ]]   # never the live state dir
  echo '[t] outcome=NOOP load 30 on 24 cores is over the 0.7 pace' > "$(proof_state_dir)/fleet-dispatch/activity.log"
  run starved_run
  assert_failure
  assert_line --index 0 --regexp '^reason: urgent or high items sat ready over 60 min with no start'
  assert_output --partial 'stuck (high'
  assert_output --partial 'last pass: [t] outcome=NOOP load 30'
  # The run records its branch for stats, the hub's starve line.
  jq -e '.starve_item == 1 and .starve_hold == 0 and .starve_rows == 0' "$STARVED_REC"
  refute_output --partial 'fresh'
  refute_output --partial 'low-old'
  refute_output --partial 'tagged-old'
  refute_output --partial 'after-old'
  # A queue the passes are moving is not starved: a run start in the window clears it; a
  # redispatch or a hand start does not, since neither proves the run pass works.
  mkdir -p "$FLEET_DISPATCH_DIR"
  dispatch_started now x resume
  run cmd_starved
  assert_failure
  dispatch_started "$ago2h" other run
  run cmd_starved
  assert_failure
  assert_output --partial "last run start: $ago2h"
  dispatch_started '-10 minutes' other2 hand
  run cmd_starved
  assert_failure
  dispatch_started '-10 minutes' other3 run
  run cmd_starved
  assert_success
  sed -i '/"stage":"dispatch"/d' "$NOTES_FIXTURE/log.jsonl"
  # The load gates are fleet-thermal's alarm, so they hold rather than starve; any other gate trips.
  run cmd_starved
  assert_failure
  echo '30.00 30.00 30.00 1/1 1' > "$DISPATCH_LOADAVG"
  run cmd_starved
  assert_success
  assert_output --partial 'held by load (load 30.00 on'
  echo '0.10 0.10 0.10 1/1 1' > "$DISPATCH_LOADAVG"
  stub fleet-assess '[ "$1" = --watch-probe ] && exit 1; [ "$1" = --github ] && echo "github: 4000/5000 REST calls left, resets 13:00"; exit 0'
  run cmd_starved
  assert_success
  assert_output --partial 'held by load (fleet-assess says HOLD)'
  # Load plus any other closed gate is not held by load: it still starves.
  echo '30.00 30.00 30.00 1/1 1' > "$DISPATCH_LOADAVG"
  acct main:pace
  run cmd_starved
  assert_failure
  echo '0.10 0.10 0.10 1/1 1' > "$DISPATCH_LOADAVG"
  acct main:ok
  stub fleet-assess '[ "$1" = --github ] && echo "github: 4000/5000 REST calls left, resets 13:00"; exit 0'
  acct main:pace
  run cmd_starved
  assert_failure
  assert_output --partial 'stuck (high'
  acct main:ok
  stub agent-hold 'exit 1'
  run cmd_starved
  assert_success
  assert_output --partial 'dispatch is held'
}

# 2026-11-10: four human urgent items sat 2h behind an account over its weekly pace while floor
# starts kept `starved` silent: a run start in the window cleared everything.
@test "starved: an urgent item no pass started is named even when a run pass started another item in the window" {
  local old; old=$(date -u -d '-2 hours' +%Y-%m-%dT%H:%M:%SZ)
  mkdir -p "$FLEET_DISPATCH_DIR"
  dispatch_started '-10 minutes' other run
  # Negative control: a high item the same fresh run start covers is not starved.
  queued_item moving high "$old"
  run cmd_starved
  assert_success
  assert_output ''
  queued_item stuck urgent "$old"
  acct main:pace
  run cmd_starved
  assert_failure
  assert_output --partial 'stuck (urgent'
  # A fresh urgent item is not yet starved.
  rm "$AGENT_QUEUE_DIR"/queued/*-stuck.md
  queued_item new-urgent urgent "$(date -u -d '-5 minutes' +%Y-%m-%dT%H:%M:%SZ)"
  run cmd_starved
  assert_success
}

# 2026-12-03: no finding holds a start (ar-7493), so the probe names none, firing or unreadable.
@test "starved names no finding: a firing finding or unreadable findings hold no item" {
  local old; old=$(date -u -d '-2 hours' +%Y-%m-%dT%H:%M:%SZ)
  queued_item stuck high "$old"
  acct main:pace
  findings "$(finding starved host)"
  run cmd_starved
  assert_failure
  assert_output --partial "stuck (high, queued $old)"
  refute_output --partial 'held by finding'
  stub fleet-bench 'exit 1'
  run cmd_starved
  assert_failure
  assert_output --partial "stuck (high, queued $old)"
  refute_output --partial 'findings unreadable'
}

# 2026-11-10: the same four sat 4h, 2h of it under a dispatch hold that read as "nothing is starved" (ar-1432).
@test "starved: neither a dispatch hold nor load clears an urgent item from the human; an agent's urgent and a fresh one still read as held" {
  local old; old=$(date -u -d '-2 hours' +%Y-%m-%dT%H:%M:%SZ)
  stub agent-hold 'echo "held: dispatch since 2026-11-10T09:00:00-0800 by binks: load 72.9; no new sessions"; exit 1'
  # Negative controls: an agent's urgent item and a fresh human one wait on the hold by design.
  queued_item agents urgent "$old"
  sed -i 's/^from: human/from: shepherd/' "$AGENT_QUEUE_DIR/queued/20261103-100000-agents.md"
  queued_item fresh urgent "$(date -u -d '-5 minutes' +%Y-%m-%dT%H:%M:%SZ)"
  run cmd_starved
  assert_success
  assert_output --partial 'dispatch is held'
  queued_item mine urgent "$old"
  run cmd_starved
  assert_failure
  assert_output --partial "dispatch is held (agent-hold dispatch) by binks: load 72.9; no new sessions; the human's urgent items wait on it"
  assert_output --partial 'mine (urgent from the human'
  refute_output --partial 'agents'
  refute_output --partial 'fresh'
  # Load alone holds the agent's urgent item; the human's still trips.
  stub agent-hold 'exit 0'
  echo '30.00 30.00 30.00 1/1 1' > "$DISPATCH_LOADAVG"
  rm "$AGENT_QUEUE_DIR"/queued/*-mine.md
  run cmd_starved
  assert_success
  assert_output --partial 'held by load'
  # An item with no from: line is the human's (agent-queue's default), and the load verdict is named.
  queued_item mine urgent "$old"
  sed -i '/^from: /d' "$AGENT_QUEUE_DIR/queued/20261103-100000-mine.md"
  run cmd_starved
  assert_failure
  assert_output --partial "held by load (load 30.00 on"
  assert_output --partial "the human's urgent items wait on it"
  assert_output --partial 'mine (urgent from the human'
}

# ar-7870: an urgent row the project share cap holds, while passes start others, reads as a deliberate
# hold, like agent-hold, so queue-starved stays quiet on it instead of paging the human's own cap.
@test "starved: an urgent row the project share cap holds is a deliberate hold, not starved" {
  local old; old=$(date -u -d '-2 hours' +%Y-%m-%dT%H:%M:%SZ)
  project game beta "$SANDBOX/repos/game"
  project app beta "$SANDBOX/repos/app"
  # one started item on each side in the window: game 1 of 2 = 50% against its 30% cap, full
  agent-queue add --project game --slug h-game-1 "done game" >/dev/null
  agent-queue move h-game-1 running >/dev/null
  agent-queue move h-game-1 done --status ok >/dev/null
  agent-queue add --project app --slug h-app-1 "done app" >/dev/null
  agent-queue move h-app-1 running >/dev/null
  agent-queue move h-app-1 done --status ok >/dev/null
  export DISPATCH_PROJECT_SHARE=game:30
  # an urgent board row of the capped project, queued past the starved limit
  queued_item stuck-urgent urgent "$old"
  sed -i 's/^from: human/from: board:game:stuck-urgent/' "$AGENT_QUEUE_DIR/queued/20261103-100000-stuck-urgent.md"
  # No run start in the window: the cap's let-go should have started it, so it starves.
  run cmd_starved
  assert_failure
  assert_output --partial 'stuck-urgent (urgent'
  # A pass started another item in the window: the cap holds it on purpose.
  dispatch_started '-10 minutes' other run
  run cmd_starved
  assert_success
  assert_output --partial 'held by the project share cap, a deliberate hold, not starved: stuck-urgent (game)'
  refute_output --partial 'runnable over'
  # Beside an uncapped project's urgent row, that one still starves and the held one is not listed with it.
  queued_item app-urgent urgent "$old"
  sed -i 's/^from: human/from: board:app:app-urgent/; s/^project: game/project: app/' "$AGENT_QUEUE_DIR/queued/20261103-100000-app-urgent.md"
  run cmd_starved
  assert_failure
  assert_output --partial 'app-urgent (urgent'
  refute_output --partial 'stuck-urgent (urgent'
  rm "$AGENT_QUEUE_DIR/queued/20261103-100000-app-urgent.md"
  # Negative control: the cap off, the same urgent row starves.
  DISPATCH_PROJECT_SHARE='' run cmd_starved
  assert_failure
  assert_output --partial 'stuck-urgent (urgent'
}

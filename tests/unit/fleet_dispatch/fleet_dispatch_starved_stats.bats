#!/usr/bin/env bats
# fleet-dispatch, what a pass starts, what holds a waiting item (starved, stopped) and the stats verb.
# One of the tests/unit/fleet_dispatch/*.bats files, split so CI shards can spread them (ar-6688);
# the fixtures and setup they share are in main.bash beside it.
# shard-seconds: 41 (estimated from the 162 s its source file measured over 102 tests; tests/shard.sh reads it until main's table lists this file)

load 'main'
bats_require_minimum_version 1.5.0

@test "a queue item runs /one-shot in bypass mode, a tier3 item behind the red-fix gate, a plan item in plan mode" {
  project game beta "$SANDBOX/repos/game"
  stub wt 'printf "%s\n" "$WT_NEW_CMD" >> "$NOTES_FIXTURE/cmds.log"; echo "game-agent-1"'
  agent-queue add --project game --slug a "do a"
  agent-queue add --project game --slug n --tags tier3 "do n"
  agent-queue add --project game --slug p --mode plan "plan p"
  for s in a n p; do cmd_start --item "$s" >/dev/null || fail "start $s"; done
  mask_sid "$NOTES_FIXTURE/cmds.log"
  run cat "$NOTES_FIXTURE/cmds.log"
  assert_line --index 0 --partial "AGENT_QUEUE_ITEM=a AGENT_QUEUE_SID=SID ${LAUNCH_ENV}env -u CLAUDE_CONFIG_DIR claude --model opus --disallowedTools Workflow,ScheduleWakeup,Artifact --session-id SID --permission-mode bypassPermissions"
  assert_output --partial '/one-shot do a'
  assert_output --partial '/one-shot do n'
  refute_output --partial -- '--pr-only'
  assert_output --partial 'This is tier 3 (harness or tooling)'
  assert_output --partial "AGENT_QUEUE_ITEM=p AGENT_QUEUE_SID=SID ${LAUNCH_ENV}env -u CLAUDE_CONFIG_DIR claude --model opus --disallowedTools Workflow,ScheduleWakeup,Artifact --session-id SID --permission-mode plan --allow-dangerously-skip-permissions"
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

@test "starved: a high item behind a fleet at its pace target is held, not starved, whatever gate is closed; one under it, a stale count, an urgent item or a standing hold starves" {
  local old; old=$(date -u -d '-2 hours' +%Y-%m-%dT%H:%M:%SZ)
  queued_item stuck high "$old"
  acct main:pace
  export ACCT_FLEET_CAP=3
  fleet_state 3
  run cmd_starved
  assert_success
  assert_output --partial 'held by a full fleet (3 live sessions, the pace target is 3)'
  # Negative control: one under the target the account gate binds, and the item starves.
  fleet_state 2
  run cmd_starved
  assert_failure
  assert_output --partial 'stuck (high'
  # A stale fleet state document reads no live count, so it holds nothing here.
  fleet_state 3 30
  run cmd_starved
  assert_failure
  assert_output --partial 'stuck (high'
  # A red item behind a full fleet starves: no floor starts it there, so its wait pages.
  queued_item stuck-red high "$old" 'red cause:ab'
  run cmd_starved
  assert_failure
  assert_output --partial 'stuck-red (high, red'
  rm "$AGENT_QUEUE_DIR"/queued/*-stuck-red.md
  fleet_state 3
  # A fresh ask behind a full fleet starves too: it may preempt like an urgent item (runs_now, ar-3468).
  queued_item stuck-ask high "$old" requested
  sed -i "s/^queued: /asked: $(date +%F)\nqueued: /" "$AGENT_QUEUE_DIR"/queued/*-stuck-ask.md
  run cmd_starved
  assert_failure
  assert_output --partial 'stuck-ask (high, ask'
  # Negative control: asked before DISPATCH_ASK_FRESH_H, it is a high item and the full fleet holds it.
  sed -i "s/^asked: .*/asked: $(date -d '-3 days' +%F)/" "$AGENT_QUEUE_DIR"/queued/*-stuck-ask.md
  run cmd_starved
  assert_success
  rm "$AGENT_QUEUE_DIR"/queued/*-stuck-ask.md
  # A standing hold still trips at a full fleet, led by its Stopped line.
  fleet_state 3
  hold_for 125 'no account has room; main is the closest, 5 points over its weekly pace, queue item stuck waits'
  run cmd_starved
  assert_failure
  assert_line --index 0 --partial 'Dispatch stopped 2h05m: no account has room'
  rm "$HOME/.local/state/agentctl/fleet-dispatch/held_since"
  # An urgent item may preempt a runner session at a full fleet, so it still starves.
  queued_item hot urgent "$old"
  run cmd_starved
  assert_failure
  assert_output --partial 'hot (urgent'
}

@test "starved: a hold standing the limit trips it, led by the Stopped line, and a run start does not clear it; a younger hold or none does not" {
  queued_item fresh low "$(date -u -d '-5 minutes' +%Y-%m-%dT%H:%M:%SZ)"
  acct main:pace
  hold_for 30 'no account has room; main is the closest, 5 points over its weekly pace, queue item fresh waits'
  run cmd_starved
  assert_success
  assert_output ''
  hold_for 125 'no account has room; main is the closest, 5 points over its weekly pace, queue item fresh waits'
  mkdir -p "$FLEET_DISPATCH_DIR"
  dispatch_started '-10 minutes' other3 run
  run starved_run
  assert_failure
  # The reason line leads, naming the branch, so the page says what tripped; the Stopped line follows.
  assert_line --index 0 --regexp '^reason: dispatch stopped over 60 min'
  assert_line --index 1 'Dispatch stopped 2h05m: no account has room; main is the closest, 5 points over its weekly pace. Clears when an account is back under its pace.'
  # A hold by load alone is fleet-thermal's alarm, as before.
  acct main:ok
  echo '30.00 30.00 30.00 1/1 1' > "$DISPATCH_LOADAVG"
  run cmd_starved
  assert_success
  assert_output --partial 'held by load'
  # Negative control: no hold, and the same run start clears it.
  echo '0.10 0.10 0.10 1/1 1' > "$DISPATCH_LOADAVG"
  acct main:pace
  rm "$HOME/.local/state/agentctl/fleet-dispatch/held_since"
  run cmd_starved
  assert_success
}

# ar-7280: a project-scoped hold names its projects in the lead and no longer ends "every queue item waits".
@test "held_short and pass_gate: a lead naming projects keeps them in the Stopped line, the gate tally drops them" {
  local why='cluster for home-config: hc-1 (infra: k3s nodes red, and this is cluster work), no item waits on run units or machine pace'
  assert_equal "$(held_short "$why")" 'cluster for home-config: hc-1'
  assert_equal "$(held_short 'cluster for game: fix-game (infra: k3s nodes red), 3 other items wait on run units or machine pace')" 'cluster for game: fix-game'
  assert_equal "$(held_short 'cluster for game: fix-game (x), 1 other item waits on run units or machine pace')" 'cluster for game: fix-game'
  assert_equal "$(pass_gate "$why")" 'cluster'
  # More than three projects are cut to three and a count.
  local c; c=$(printf 'cluster\tinfra red\ta\ncluster\tinfra red\tb\ncluster\tinfra red\tc\ncluster\tinfra red\td\ncluster\tinfra red\te\n')
  [[ "$(held_pass_why 0 5 0 0 0 "$c" 'x')" == "cluster for a, b, c, 2 more: x" ]] || fail "the lead read: $(held_pass_why 0 5 0 0 0 "$c" x)"
  assert_equal "$(held_waits 'every queue item waits' "$c")" 'no item waits on run units or machine pace'
  assert_equal "$(held_waits 'every queue item waits' "$(printf 'units\trun units\tx\n')")" 'every queue item waits'
  assert_equal "$(pass_gate 'cluster for game, app: fix-game (x), every queue item waits')" 'cluster'
}

@test "stopped: a hold names its items without their causes, a long reason is cut at a clause, --json carries the line and the whole reason" {
  hold_for 90 'cluster: hc-7 (infra: k3s nodes red), hc-8 (infra: k3s nodes red), 5 more, every queue item waits'
  run cmd_stopped
  assert_failure
  assert_output 'Dispatch stopped 1h30m: cluster: hc-7, hc-8, 5 more. Clears when fleet-shepherd infra reads the k3s cluster green.'
  hold_for 3000 'no account has room; bnb is the closest, 98% of its week used, inside the last 15% kept for the human, and a great many more words that will not fit, runs out Fri 10:35 at this rate, queue item x waits'
  run cmd_stopped
  assert_failure
  [ "${#output}" -le 160 ] || fail "${#output} characters: $output"
  assert_output --partial 'Dispatch stopped 2d2h: no account has room; bnb is the closest, 98% of its week used'
  run cmd_stopped --json
  jq -e '.runner == "fleet-dispatch" and (.line | startswith("Dispatch stopped 2d2h")) and (.since | type == "number")' <<<"$output"
  # NEGATIVE CONTROL for the cut: the line is cut to 160, why is the whole reason, past the cut (ar-4985)
  run jq -r '.why, .clears' <<<"$output"
  assert_line 'no account has room; bnb is the closest, 98% of its week used, inside the last 15% kept for the human, and a great many more words that will not fit'
  assert_line 'Clears when an account is back under its pace'
}

@test "stopped: the human's agent-hold reads as held with its own reason and how to release it" {
  hold_for 120 'held (agent-hold dispatch) by dotfiles: human: until the next queue is set up, queue item x waits'
  run cmd_stopped
  assert_failure
  assert_output 'Dispatch stopped 2h00m: held by dotfiles: human: until the next queue is set up. Clears with agent-hold release dispatch.'
}

@test "stopped: every pass note ahead of the gate is dropped, and a judge budget stop alone clears at its reset" {
  hold_for 90 'could not judge the new rows (stopped at its budget); tagged 1 for a plan; no account has room; bnb is the closest, 4 points over its weekly pace, queue item x waits'
  run cmd_stopped
  assert_failure
  assert_output 'Dispatch stopped 1h30m: no account has room; bnb is the closest, 4 points over its weekly pace. Clears when an account is back under its pace.'
  hold_for 90 'could not judge the new rows (the retry for 3 left-out row(s) stopped at its budget); no account has room; bnb is the closest'
  run cmd_stopped
  assert_failure
  assert_output 'Dispatch stopped 1h30m: no account has room; bnb is the closest. Clears when an account is back under its pace.'
  hold_for 90 'budget: could not judge the new rows (stopped at its budget); tagged 1 for a plan; no new row to judge'
  run cmd_stopped
  assert_failure
  assert_output "Dispatch stopped 1h30m: budget: could not judge the new rows; no new row to judge. Clears when dispatch-judge's daily budget resets."
}

# 2026-11-06 (P3 live): with every account full and another source open, gate names no account, so each pass
# fleet-assess held too read "held by load" and queue-starved cleared five times under one hold.
@test "starved: an account hold under a load hold still starves while another source has room" {
  queued_item stuck high "$(date -u -d '-2 hours' +%Y-%m-%dT%H:%M:%SZ)"
  route_ready
  srcs codex:ok:5
  HARNESSES=$DISPATCH_HARNESSES   # the sourced script read it before route_ready set it
  stub fleet-assess '[ "$1" = --watch-probe ] && exit 1; [ "$1" = --github ] && echo "github: 4000/5000 REST calls left, resets 13:00"; exit 0'
  hold_for 125 'no account has room; alt is the closest, 4 points over its weekly pace'
  run gate
  assert_output 'fleet-assess says HOLD'
  run cmd_starved
  assert_failure
  assert_line --index 0 --partial 'Dispatch stopped 2h05m: no account has room'
  # Negative control: an account with room, and the same load hold is fleet-thermal's alarm.
  acct alt:ok:/home/u/.claude-personal
  run cmd_starved
  assert_success
  assert_output --partial 'held by load (fleet-assess says HOLD)'
}

@test "stats: starve_<branch> is what the last starved run tripped on, left out with no record" {
  queued_item one high "$(date -u -d '-5 minutes' +%Y-%m-%dT%H:%M:%SZ)"
  rm -f "$STARVED_REC"
  run dispatch_stats
  assert_equal "$(jq -c '[.starve_hold, .starve_item, .starve_rows, .starve_unjudged, .starve_low]' <<<"$output")" '[null,null,null,null,null]'
  mkdir -p "${STARVED_REC%/*}"
  local rec='"starve_hold":0,"starve_item":0,"starve_rows":13,"starve_unjudged":0,"starve_low":1}'
  echo "{\"ts\":$(date +%s),$rec" > "$STARVED_REC"
  run dispatch_stats
  assert_equal "$(jq -c '[.starve_hold, .starve_item, .starve_rows, .starve_unjudged, .starve_low]' <<<"$output")" '[0,0,13,0,1]'
  jq -e 'has("ts") | not' <<<"$output"
  # A record older than twice DISPATCH_STARVED_MIN (another host's, or a watch that stopped) is left out, and so is a
  # broken one, while the rest of stats stands.
  echo "{\"ts\":$(( $(date +%s) - DISPATCH_STARVED_MIN * 121 )),$rec" > "$STARVED_REC"
  run dispatch_stats
  assert_equal "$(jq -c '[.starve_rows, .low_water != null]' <<<"$output")" '[null,true]'
  echo '{"ts":' > "$STARVED_REC"
  run dispatch_stats
  assert_equal "$(jq -c '[.starve_rows, .low_water != null]' <<<"$output")" '[null,true]'
  # NEGATIVE CONTROL: a run that passes records every branch 0.
  run starved_run
  assert_success
  assert_equal "$(jq -c '[.starve_hold, .starve_item, .starve_rows, .starve_unjudged, .starve_low]' "$STARVED_REC")" '[0,0,0,0,0]'
}

@test "stats: held_s is how long the hold has stood, 0 with none" {
  queued_item one high "$(date -u -d '-5 minutes' +%Y-%m-%dT%H:%M:%SZ)"
  run dispatch_stats
  assert_equal "$(jq -c .held_s <<<"$output")" 0
  hold_for 90 'fleet-assess says HOLD, queue item one waits'
  run dispatch_stats
  jq -e '.held_s >= 5400 and .held_s < 5500' <<<"$output"
}

# 2026-11-05: 220 rows sat unjudged since 11-02 while every pass stopped at held queue items.
@test "starved: board rows nobody judged that long trip it, the human here or away; a recent judge or a full fleet does not" {
  game_ready
  rm -f "$FLEET_DISPATCH_DIR/verdicts.jsonl"
  local p; for p in 'away 90 tmux' 'away 10 tmux' 'here 0 tmux'; do
    stub fleet-presence "echo '$p'"
    run cmd_starved
    assert_failure
    assert_output --partial '1 board rows unjudged, none judged since never'
  done
  # A fleet at its pace target never reaches the fill, so the rows wait on sessions finishing.
  acct main:pace
  export ACCT_FLEET_CAP=3
  fleet_state 3
  run cmd_starved
  assert_success
  refute_output --partial 'unjudged'
  # Negative control: one under the target, and the same rows starve.
  fleet_state 2
  run cmd_starved
  assert_failure
  assert_output --partial '1 board rows unjudged'
  # A judge inside the window: the board is turning.
  verdict game human 'fix crash on load' dispatch
  rm -f "$FLEET_DISPATCH_DIR/verdicts.jsonl"; mkdir -p "$FLEET_DISPATCH_DIR"; : > "$FLEET_DISPATCH_DIR/verdicts.jsonl"
  run cmd_starved
  assert_success
  # An old judge and an unjudged row: starved again.
  local judged; judged=$(date -d '-2 hours' '+%Y-%m-%d %H:%M')
  touch -d "$judged" "$FLEET_DISPATCH_DIR/verdicts.jsonl"
  run cmd_starved
  assert_failure
  assert_output --partial "1 board rows unjudged, none judged since ${judged% *}"
}

@test "starved: a board item counts from when it was queued, the human here or away" {
  local old
  old=$(date -u -d '-2 hours' +%Y-%m-%dT%H:%M:%SZ)
  board_item gm-1 "$old"
  local p; for p in 'here 0 tmux' 'away 5 tmux' 'away - none'; do
    stub fleet-presence "echo '$p'"
    run cmd_starved
    assert_failure
    assert_output --partial 'gm-1 (high'
  done
}

@test "starved: runnable under the low water with a row a pass would pick and no run start in twice the limit trips it; a recent start, low water 0 or nothing to pick does not" {
  game_ready
  stub fleet-presence 'echo "here 0 tmux"'
  run cmd_starved
  assert_failure
  assert_output --partial 'runnable 0 under the low water 3 with no run start since'
  assert_output --partial '1 board row(s) a pass would pick'
  DISPATCH_LOW_WATER=0 run cmd_starved
  assert_success
  # A run start 90 minutes ago: past the item limit but inside twice it, so the top-up is turning.
  mkdir -p "$FLEET_DISPATCH_DIR"
  dispatch_started '-90 min' x run
  run cmd_starved
  assert_success
  sed -i '/"stage":"dispatch"/d' "$NOTES_FIXTURE/log.jsonl"
  # Nothing a pass would pick: the row was judged a skip.
  verdict game human 'fix crash on load' skip
  run cmd_starved
  assert_success
}

# 2026-12-08: 33 passes in a row held their fill on a board behind origin while the queue's own items still started,
# so the low water branch never tripped and the queue drained to 5 (plan why-th-fuck-is-polymorphic-llama P2).
@test "starved: a fill held on every pass over the limit with a row to pick trips it, run starts or not; a shorter or old run of held passes, or nothing to pick, does not" {
  local now lim n first last
  now=$(date +%s) lim=$(( DISPATCH_STARVED_MIN * 60 ))
  game_ready
  stub fleet-presence 'echo "here 0 tmux"'
  # A run start in the window clears the item and low water branches, so only the fill can trip.
  dispatch_started '-5 min' x run
  run cmd_starved
  assert_success
  # Each held pass adds one and keeps the run's first time; a fresh pass ends the run.
  FRESH_BOARD=no fill_held_record; FRESH_BOARD=no fill_held_record
  read -r n first last < "$FILL_HELD_REC"
  assert_equal "$n" 2
  [ "$first" -le "$last" ] || fail "the run's first pass is after its last: $first $last"
  # Held only since inside the limit: not yet.
  run cmd_starved
  assert_success
  # Held since before the limit, the last pass now: it trips, run start or not.
  echo "5 $(( now - lim - 60 )) $now" > "$FILL_HELD_REC"
  run starved_run
  assert_failure
  assert_line --index 0 "reason: the fill held on every pass over $DISPATCH_STARVED_MIN min on a board behind origin, with rows to pick"
  assert_output --partial 'the fill held on 5 passes in a row since'
  assert_output --partial '1 board row(s) a pass would pick wait unpromoted'
  assert_equal "$(jq -c '[.starve_fill, .starve_low, .starve_item]' "$STARVED_REC")" '[1,0,0]'
  # A held pass carries that run on.
  FRESH_BOARD=no fill_held_record
  read -r n first last < "$FILL_HELD_REC"
  assert_equal "$n $first" "6 $(( now - lim - 60 ))"
  # A pass that read no board (a promote hold) leaves the run as it is; one whose board was fresh ends it.
  FRESH_BOARD='' fill_held_record
  assert_equal "$(cut -d' ' -f1-2 "$FILL_HELD_REC")" "6 $(( now - lim - 60 ))"
  FRESH_BOARD=yes fill_held_record
  assert_equal "$(cut -d' ' -f1 "$FILL_HELD_REC")" 0
  run cmd_starved
  assert_success
  # A run whose last pass is over the limit old neither trips nor carries on: the next held pass is the first.
  echo "9 $(( now - 3 * lim )) $(( now - lim - 60 ))" > "$FILL_HELD_REC"
  run cmd_starved
  assert_success
  FRESH_BOARD=no fill_held_record
  assert_equal "$(cut -d' ' -f1 "$FILL_HELD_REC")" 1
  # NEGATIVE CONTROL: held long enough, but nothing to pick (the row was judged a skip).
  echo "5 $(( now - lim - 60 )) $now" > "$FILL_HELD_REC"
  run cmd_starved
  assert_failure
  verdict game human 'fix crash on load' skip
  run cmd_starved
  assert_success
}

@test "stats: the low water and whether runnable is under it" {
  local new
  new=$(date -u -d '-5 minutes' +%Y-%m-%dT%H:%M:%SZ)
  queued_item one high "$new"
  mkdir -p "$FLEET_DISPATCH_DIR"
  run dispatch_stats
  assert_success
  assert_equal "$(jq -c '{low_water, under_low_water}' <<<"$output")" '{"low_water":3,"under_low_water":1}'
  DISPATCH_LOW_WATER=1 run dispatch_stats
  assert_equal "$(jq -c '.under_low_water' <<<"$output")" 0
  # The water is DISPATCH_LOW_WATER as set, with no cap under it (2026-12-06).
  DISPATCH_LOW_WATER=500 run dispatch_stats
  assert_equal "$(jq -c '{low_water, under_low_water}' <<<"$output")" '{"low_water":500,"under_low_water":1}'
}

@test "stats: moves that follow a session, a start or the session's own park are not a flap; reap making one move twice is" {
  mkdir -p "$FLEET_DISPATCH_DIR"
  # 11-10: a hand session asked, was answered, asked again, was answered: reap held it queued on the ask each time, and the answer started it again.
  queue_moved "-50 min" asked running queued
  dispatch_started "-40 min" asked resume
  queue_moved "-30 min" asked running queued
  dispatch_started "-20 min" asked resume
  # Something other than a start put it back in running between reap's moves to queued.
  queue_moved "-45 min" undone running queued
  queue_moved "-35 min" undone running queued
  queue_moved "-25 min" undone running queued
  # A redispatch start sets running, and the session parking itself in review is its own move.
  queue_moved "-48 min" restarted running queued
  dispatch_started "-44 min" restarted resume
  queue_moved "-38 min" restarted running queued
  dispatch_started "-33 min" restarted resume
  queue_moved "-42 min" parked review running
  queue_moved "-32 min" parked running review
  queue_moved "-22 min" parked review running
  run dispatch_stats
  assert_success
  assert_equal "$(jq -c '[.reaped_1h, .flapping_items, .flapping]' <<<"$output")" '[10,1,["undone"]]'
}

@test "stats: runnable work and its age, reap moves in the last hour, flapping items" {
  local old new
  old=$(date -u -d '-2 hours' +%Y-%m-%dT%H:%M:%SZ); new=$(date -u -d '-5 minutes' +%Y-%m-%dT%H:%M:%SZ)
  queued_item stuck urgent "$old"
  queued_item low-new low "$new"
  queued_item after-old urgent "$old" '' never-done   # held by its after:, so not runnable
  mkdir -p "$FLEET_DISPATCH_DIR"
  dispatch_started "-120 min" old run
  queue_moved "-110 min" old running queued
  dispatch_started "-40 min" a run
  dispatch_started "-30 min" b hand
  dispatch_started "-20 min" c resume
  for m in 45 30 15; do queue_moved "-$m min" b running queued; done
  queue_moved "-10 min" a running queued
  queue_moved "-5 min" z running done
  run dispatch_stats
  assert_success
  assert_equal "$(jq -c '[.runnable, .runnable_urgent]' <<<"$output")" '[2,1]'
  # ar-2310: the starved verdict is the queue-starved watch's; recomputing it here cost 18s.
  jq -e 'has("starved") | not' <<<"$output"
  assert_equal "$(jq -c '[.reaped_1h, .flapping_items, .flapping]' <<<"$output")" '[5,1,["b"]]'
  # The oldest runnable item is the 2h one, give or take the test's own runtime.
  jq -e '.oldest_runnable_s >= 7190 and .oldest_runnable_s <= 7300 and .oldest_urgent_s == .oldest_runnable_s' <<<"$output"
  jq -e '.last_run_start_epoch != null' <<<"$output"
  # The whole queue rides along, as agent-queue counts it: 3 queued, and no hold count: gated work is a board row.
  assert_equal "$(jq -c '[.queued, .running, has("held"), has("held_after")]' <<<"$output")" '[3,0,false,false]'
  # Only numbers, booleans and the one list, so mqtt2prom keeps every fact it needs.
  assert_equal "$(jq -c '[to_entries[] | select(.value | type == "string")] | length' <<<"$output")" 0
}

@test "stats: passes_cut counts the newest passes stopped having started nothing, and a pass that started one ends the run" {
  mkdir -p "$FLEET_DISPATCH_DIR"
  run dispatch_stats
  assert_success
  assert_equal "$(jq -c .passes_cut <<<"$output")" 0
  # 2026-12-17: passes on the failover host ran out their 30 min in reap and started nothing.
  printf '%s\n' \
    '{"ts":"t1","host":"a","secs":250,"stopped":false,"steps":"reap wait 0s, queue (0 started) 20s","started":0}' \
    '{"ts":"t2","host":"b","secs":1800,"stopped":true,"steps":"reap wait 2s, reap sessions 558s","started":0}' \
    '{"ts":"t3","host":"b","secs":1800,"stopped":true,"steps":"reap wait 7s, reap rows 51s","started":0}' > "$PASS_STEPS_LOG"
  run dispatch_stats
  assert_success
  assert_equal "$(jq -c .passes_cut <<<"$output")" 2
  # NEGATIVE CONTROL: a pass stopped inside its queue step, before the step's mark, that started 3 cuts nothing.
  printf '%s\n' '{"ts":"t4","host":"b","secs":1800,"stopped":true,"steps":"reap wait 2s, floors 1s","started":3}' >> "$PASS_STEPS_LOG"
  run dispatch_stats
  assert_success
  assert_equal "$(jq -c .passes_cut <<<"$output")" 0
}

# ar-5886: the flow by the hour is the chain record's (notes log --steps), not agent-queue's own replay.
@test "stats: added, started and done by the hour and failed_24h come from notes log --steps; an unreadable record leaves them out, never 0" {
  queued_item one high "$(date -u -d '-5 minutes' +%Y-%m-%dT%H:%M:%SZ)"
  mkdir -p "$FLEET_DISPATCH_DIR"
  notes() {
    [ "$*" = "log --steps --json" ] || { command notes "$@"; return; }
    jq -nc '{steps: [{step: "queued", in_1h: 1, in_6h: 2, in_24h: 3}, {step: "running", in_1h: 4, in_6h: 5, in_24h: 6},
      {step: "done", in_1h: 7, in_6h: 8, in_24h: 9, done_ok: 6, done_failed: 2, done_cancelled: 1}]}'
  }
  run dispatch_stats
  assert_success
  assert_equal "$(jq -c '[.added_1h, .added_6h, .added_24h, .started_1h, .started_6h, .started_24h, .done_1h, .done_6h, .done_24h, .failed_24h]' <<<"$output")" '[1,2,3,4,5,6,7,8,9,2]'
  # The queue's own counts still ride along beside it.
  assert_equal "$(jq -r .queued <<<"$output")" 1
  # NEGATIVE CONTROL: no record, no flow keys, and the rest of stats still reads.
  notes() { [ "$*" = "log --steps --json" ] && return 1; command notes "$@"; }
  run dispatch_stats
  assert_success
  assert_equal "$(jq -c '[has("done_1h"), has("added_24h"), has("failed_24h"), .runnable]' <<<"$output")" '[false,false,false,1]'
}

@test "stats: a queue bigger than one argument may be still reads (the real one was 361 KB)" {
  local new i body
  new=$(date -u -d '-5 minutes' +%Y-%m-%dT%H:%M:%SZ)
  body=$(head -c 2000 /dev/zero | tr '\0' x)
  for i in $(seq 1 80); do queued_item "big-$i" low "$new"; printf '%s\n' "$body" >> "$AGENT_QUEUE_DIR/queued/20261103-100000-big-$i.md"; done
  mkdir -p "$FLEET_DISPATCH_DIR"
  [ "$(agent-queue list --json --state queued | wc -c)" -gt 131072 ] || skip "agent-queue list --json no longer carries the body"
  run dispatch_stats
  assert_success
  assert_equal "$(jq -r .runnable <<<"$output")" 80
}

@test "stats: runnable_urgent counts only urgent items a start would take: a gateway agent's is, high ones and chained ones are not" {
  local old
  old=$(date -u -d '-3 hours' +%Y-%m-%dT%H:%M:%SZ)
  queued_item urgent-ok urgent "$old"
  queued_item urgent-chained urgent "$old" '' never-done
  queued_item high-a high "$old"
  queued_item high-b high "$old"
  queued_item urgent-gateway urgent "$old"
  sed -i 's/^agent: claude$/agent: opencode/' "$AGENT_QUEUE_DIR"/queued/*-urgent-gateway.md
  export DISPATCH_STARVED_MIN=100000
  mkdir -p "$FLEET_DISPATCH_DIR"
  run dispatch_stats
  assert_success
  assert_equal "$(jq -c '[.runnable_urgent, .runnable_high]' <<<"$output")" '[2,2]'
  jq -e '.oldest_urgent_s >= 10790 and .oldest_urgent_s <= 10900 and .oldest_high_s >= 10790 and .oldest_high_s <= 10900' <<<"$output"
  # No urgent item a start would take: none counted and no age, not the high ones' age.
  rm "$AGENT_QUEUE_DIR"/queued/*-urgent-ok.md "$AGENT_QUEUE_DIR"/queued/*-urgent-gateway.md
  run dispatch_stats
  assert_equal "$(jq -c '[.runnable_urgent, .runnable_high, .oldest_urgent_s]' <<<"$output")" '[0,2,null]'
  jq -e '.oldest_high_s >= 10790' <<<"$output"
  # A fresh ask counts as urgent and not as high, since it runs now as one does (runs_now, ar-3468).
  sed -i "s/^queued: /asked: $(date +%F)\ntags: requested\nqueued: /" "$AGENT_QUEUE_DIR"/queued/*-high-a.md
  run dispatch_stats
  assert_equal "$(jq -c '[.runnable_urgent, .runnable_high]' <<<"$output")" '[1,1]'
}

@test "promote: the promoted row leaves the candidates snapshot at once, every other row stays" {
  project game beta "$SANDBOX/repos/game"
  row game human 'urgent one' '- [ ] urgent one #urgent <!-- id:gm-7 -->'
  mkdir -p "${CANDIDATES%/*}"
  printf '%s\n' '{"project":"game","owner":"human","key":"gm-7"}' '{"project":"game","owner":"agent","key":"gm-7"}' \
    '{"project":"game","owner":"human","key":"gm-8"}' > "$CANDIDATES"
  touch -d '2026-11-09 08:07' "$CANDIDATES"
  run promote "$(jq -cn '{profile: "bnb", project: "game", owner: "human", key: "gm-7"}')" "" task
  assert_success
  assert_equal "$(jq -r '.owner + ":" + .key' "$CANDIDATES" | paste -sd' ')" "agent:gm-7 human:gm-8"
  assert_equal "$(date -r "$CANDIDATES" +%H:%M)" 08:07   # `as of` stays the pass's time
}

@test "stats: Board is the agent board from notes board totals, whatever else the totals carry; an unreadable or older board leaves them out, never 0" {
  queued_item one high "$(date -u -d '-5 minutes' +%Y-%m-%dT%H:%M:%SZ)"
  mkdir -p "$FLEET_DISPATCH_DIR"
  notes() { echo '{"rows":[{"owner":"agent","state":"open"}],"totals":{"open":4,"doing":1,"human":1,"agent":2,"playtest":1,"backlog":3,"sprint":{"open":5,"committed":9}}}'; }
  run dispatch_stats
  assert_success
  assert_equal "$(jq -c '[.board_agent, has("board_backlog")]' <<<"$output")" '[2,false]'
  # Sprints are per project (the projects chip), and all-lane totals live on the hub: not on the feed.
  assert_equal "$(jq -c '[has("board_total"), has("board_sprint_open")]' <<<"$output")" '[false,false]'
  notes() { echo '{"rows":[{"owner":"agent","state":"open"}]}'; }
  run dispatch_stats
  assert_success
  assert_equal "$(jq -c 'has("board_agent")' <<<"$output")" false
  notes() { return 1; }
  run dispatch_stats
  assert_success
  assert_equal "$(jq -c 'has("board_agent")' <<<"$output")" false
}

@test "stats: board_projects is each project's open agent rows, filed and shipped today and days left; the keys sum to board_agent, no shipped row leaves days_left null, no today leaves the key out" {
  queued_item one high "$(date -u -d '-5 minutes' +%Y-%m-%dT%H:%M:%SZ)"
  mkdir -p "$FLEET_DISPATCH_DIR"
  notes() {
    echo '{"today":"2026-11-30","totals":{"open":5,"agent":4},
      "rows":[{"owner":"agent","project":"ops","state":"open","filed":"2026-11-30","since":null},
              {"owner":"agent","project":"ops","state":"doing","filed":null,"since":"2026-11-20"},
              {"owner":"agent","project":"game","state":"open","filed":null,"since":"2026-11-01"},
              {"owner":"agent","project":null,"state":"open"},
              {"owner":"human","project":"ops","state":"open","filed":"2026-11-30"}],
      "done":[{"owner":"agent","project":"ops","state":"done","filed":"2026-11-30","closed":"2026-11-30","prs":["o/r#1"]},
              {"owner":"agent","project":"ops","state":"done","filed":null,"since":"2026-11-10","closed":"2026-11-24","prs":["o/r#2"]},
              {"owner":"agent","project":"ops","state":"done","closed":"2026-11-30","prs":[],"dup":"ops-1"},
              {"owner":"human","project":"game","state":"done","closed":"2026-11-30","prs":["o/r#3"]}]}'
  }
  run dispatch_stats
  assert_success
  assert_equal "$(jq -c '.board_projects' <<<"$output")" '{"-":{"open":1,"filed_today":0,"closed_today":0,"closed_7d":0,"days_left":null},"game":{"open":1,"filed_today":0,"closed_today":0,"closed_7d":0,"days_left":null},"ops":{"open":2,"filed_today":2,"closed_today":1,"closed_7d":2,"days_left":7}}'
  assert_equal "$(jq -c '(.board_projects | map(.open) | add) == .board_agent' <<<"$output")" true
  # No row shipped in the window: days_left is null, the counts stay.
  notes() { echo '{"today":"2026-11-30","totals":{"open":1,"agent":1},"rows":[{"owner":"agent","project":"ops","state":"open"}],"done":[{"owner":"agent","project":"ops","state":"done","closed":"2026-11-28","prs":[]}]}'; }
  run dispatch_stats
  assert_success
  assert_equal "$(jq -c '.board_projects.ops' <<<"$output")" '{"open":1,"filed_today":0,"closed_today":0,"closed_7d":0,"days_left":null}'
  # No `today` (an older notes) leaves the key out, so a reader shows -, never 0.
  notes() { echo '{"totals":{"open":1,"agent":1},"rows":[{"owner":"agent","project":"ops","state":"open"}]}'; }
  run dispatch_stats
  assert_success
  assert_equal "$(jq -c '[has("board_agent"), has("board_projects")]' <<<"$output")" '[true,false]'
}

@test "stats: sprints is one object per open sprint, with size, rows in and out and days left; a queued one is not listed, no due day or slots is null, an unreadable board leaves it out, never []" {
  queued_item one high "$(date -u -d '-5 minutes' +%Y-%m-%dT%H:%M:%SZ)"
  mkdir -p "$FLEET_DISPATCH_DIR"
  notes() {
    echo '{"today":"2026-11-27","totals":{"open":4,"agent":2},"sprints":[
      {"project":"game","version":"v1","committed":5,"done":2,"due":"2026-11-30","opened":"2026-11-25","queued":false,"slots":3,"uncommitted":["gm-9"],"tasks":[]},
      {"project":"web","version":"v2","committed":3,"done":0,"due":"2026-12-10","opened":"2026-12-01","queued":true,"uncommitted":[],"tasks":[]},
      {"project":"ops","version":"v3","committed":1,"done":1,"due":null,"opened":"2026-11-20","queued":false,"uncommitted":[],"tasks":[]}]}'
  }
  run dispatch_stats
  assert_success
  assert_equal "$(jq -c '.sprints' <<<"$output")" '[{"project":"game","version":"v1","size":5,"rows_in":1,"rows_out":2,"opened":"2026-11-25","due":"2026-11-30","slots":3,"days_left":3},{"project":"ops","version":"v3","size":1,"rows_in":0,"rows_out":1,"opened":"2026-11-20","due":null,"slots":null,"days_left":null}]'
  # No `today`, or a due day that is not a plain date, costs only that sprint's days_left: the totals stay.
  notes() { echo '{"totals":{"open":4,"agent":2},"sprints":[{"project":"game","version":"v1","committed":5,"done":2,"due":"2026-11-30T10:00","opened":"2026-11-25","queued":false,"uncommitted":[],"tasks":[]}]}'; }
  run dispatch_stats
  assert_success
  assert_equal "$(jq -c '[.board_agent, .sprints[0].size, .sprints[0].days_left]' <<<"$output")" '[2,5,null]'
  # A board without sprints, or one that fails, leaves the key out: a reader shows -, never 0.
  notes() { echo '{"today":"2026-11-27","totals":{"open":4,"agent":2}}'; }
  run dispatch_stats
  assert_success
  assert_equal "$(jq -c '[has("board_agent"), has("sprints")]' <<<"$output")" '[true,false]'
  notes() { return 1; }
  run dispatch_stats
  assert_success
  assert_equal "$(jq -c 'has("sprints")' <<<"$output")" false
}

@test "stats fails, saying so, when the queue is unreadable" {
  stub agent-queue 'exit 1'
  run dispatch_stats
  assert_failure
  assert_line 'runnable: agent-queue list failed'
  assert_line '{"error":"agent-queue unreadable"}'
}

@test "stats, starved, headroom, hosts and row-state off the fleet lease holder answer from the holder in one hop; a holder named for this machine says no holder is known; the hop, the holder and no holder known answer here" {
  sandbox_fleet razer-laptop 3
  local verb
  # stats --room makes no hop: it reads the copy the holder pushed (part5, ar-8965).
  for verb in stats starved 'headroom --json' 'hosts --live' 'row-state --dry-run --json'; do
    # shellcheck disable=SC2086 # the verb and its flag are two words
    FLEET_LEASE_STUB_RC=1 FLEET_LEASE_STUB_HOLDER=razer-laptop run "$REPO_ROOT/.local/bin/fleet-dispatch" $verb
    assert_failure 3
    assert_output 'did its own'
  done
  run cat "$NOTES_FIXTURE/calls.log"
  assert_line --index 0 --partial "'env' 'FLEET_DISPATCH_HOP=1' 'fleet-dispatch' 'stats'"
  assert_line --index 1 --partial "'env' 'FLEET_DISPATCH_HOP=1' 'fleet-dispatch' 'starved'"
  assert_line --index 2 --partial "'env' 'FLEET_DISPATCH_HOP=1' 'fleet-dispatch' 'headroom' '--json'"
  assert_line --index 3 --partial "'env' 'FLEET_DISPATCH_HOP=1' 'fleet-dispatch' 'hosts' '--live'"
  # row-state too: a worker lists only the projects it has a checkout of (hp-victus read 73 unowned rows to the holder's 1, ar-9000).
  assert_line --index 4 --partial "'env' 'FLEET_DISPATCH_HOP=1' 'fleet-dispatch' 'row-state' '--dry-run' '--json'"
  FLEET_HOST=box FLEET_LEASE_STUB_RC=1 FLEET_LEASE_STUB_HOLDER=box run "$REPO_ROOT/.local/bin/fleet-dispatch" starved
  assert_failure 2
  assert_output --partial 'starved: no fleet lease holder known'
  # No holder known answers here, like the hop itself and the holder.
  FLEET_LEASE_STUB_RC=2 run "$REPO_ROOT/.local/bin/fleet-dispatch" stats --room
  assert_success
  # The negative controls: the hop itself, and the holder, read their own numbers and call no one.
  FLEET_DISPATCH_HOP=1 FLEET_LEASE_STUB_RC=1 FLEET_LEASE_STUB_HOLDER=razer-laptop run "$REPO_ROOT/.local/bin/fleet-dispatch" stats --room
  assert_success
  run "$REPO_ROOT/.local/bin/fleet-dispatch" stats --room
  assert_success
  [ "$(wc -l < "$NOTES_FIXTURE/calls.log")" = 5 ] || fail "an answer here called a peer: $(cat "$NOTES_FIXTURE/calls.log")"
}

# hp-victus logs in to no peer, so its hop to razer-laptop was a publickey refusal and rc 255 (after #5620, 2026-12-11).
@test "a hop whose ssh fails (rc 255) is rc 2 and an unreadable: line naming the holder and why, for every hopping verb; any other rc of the hop passes through" {
  sandbox_fleet razer-laptop 255
  local verb
  for verb in stats starved 'headroom --json' 'hosts --live' 'row-state --dry-run --json'; do
    # shellcheck disable=SC2086 # the verb and its flag are two words
    FLEET_LEASE_STUB_RC=1 FLEET_LEASE_STUB_HOLDER=razer-laptop run "$REPO_ROOT/.local/bin/fleet-dispatch" $verb
    assert_failure 2
    assert_line --index 0 'did its own'
    assert_line --index 1 "unreadable: ${verb%% *} answers on the fleet lease holder, and razer-laptop failed over ssh, and no ssh line says why (rc 255)"
    # Only row-state adds a last-pass line; with no KPI record it names that there is none.
    if [ "${verb%% *}" = row-state ]; then assert_line --index 2 "no last-pass count either: $FLEET_DISPATCH_DIR/unowned.jsonl has no usable record"
    else refute_output --partial 'last-pass'; refute_output --partial 'last pass'; fi
  done
  # A worker with no ssh to the holder still gets a count: the newest record of the holder's synced KPI log (verify-ar-4364 on hp-victus, ar-9268).
  mkdir -p "$FLEET_DISPATCH_DIR"
  printf '%s\n' '{"ts":"2026-12-01T00:00:00Z","board_unowned_rows":9,"over":true}' \
    "{\"ts\":\"$(date -u -d '-20 minutes' +%Y-%m-%dT%H:%M:%SZ)\",\"board_unowned_rows\":4,\"over\":true}" '{"ts":"2026-12-' > "$FLEET_DISPATCH_DIR/unowned.jsonl"
  # A torn last append is passed over for the newest whole record.
  FLEET_LEASE_STUB_RC=1 FLEET_LEASE_STUB_HOLDER=razer-laptop run "$REPO_ROOT/.local/bin/fleet-dispatch" row-state --dry-run --json
  assert_failure 2
  assert_line --index 2 --regexp "^last pass: board_unowned_rows=4 at [0-9T:Z-]+, (19|20|21) min ago, above its bar \(the synced KPI log $FLEET_DISPATCH_DIR/unowned.jsonl\)\$"
  # A record past DISPATCH_STARVED_MIN says stale; one whose ts does not parse says its age is unknown, never 0 min.
  echo '{"ts":"2026-12-01T00:00:00Z","board_unowned_rows":9,"over":false}' > "$FLEET_DISPATCH_DIR/unowned.jsonl"
  FLEET_LEASE_STUB_RC=1 FLEET_LEASE_STUB_HOLDER=razer-laptop run "$REPO_ROOT/.local/bin/fleet-dispatch" row-state --dry-run --json
  assert_line --index 2 --regexp '^last pass: board_unowned_rows=9 at 2026-12-01T00:00:00Z, [0-9]+ min ago, stale \(the synced KPI log '
  echo '{"ts":"2026-12-01T00:00:00.5+01:00","board_unowned_rows":9}' > "$FLEET_DISPATCH_DIR/unowned.jsonl"
  FLEET_LEASE_STUB_RC=1 FLEET_LEASE_STUB_HOLDER=razer-laptop run "$REPO_ROOT/.local/bin/fleet-dispatch" row-state --dry-run --json
  assert_line --index 2 --partial 'board_unowned_rows=9 at 2026-12-01T00:00:00.5+01:00, age unknown (the synced KPI log '
  # A refused login is named as one (fleet_ssh_why), after ssh's own line; with no ssh-agent answering
  # (ssh-add -l rc 2) it names the agent, the workstation's fault on 2026-12-17 (ar-10105).
  printf '#!/usr/bin/env bash\necho "kb@razer-laptop: Permission denied (publickey)." >&2\nexit 255\n' > "$SANDBOX/bin/ssh"
  printf '#!/bin/sh\nexit 2\n' > "$SANDBOX/bin/ssh-add" && chmod +x "$SANDBOX/bin/ssh-add"
  FLEET_LEASE_STUB_RC=1 FLEET_LEASE_STUB_HOLDER=razer-laptop run "$REPO_ROOT/.local/bin/fleet-dispatch" stats
  assert_failure 2
  assert_line --index 0 'kb@razer-laptop: Permission denied (publickey).'
  assert_line --index 1 "unreadable: stats answers on the fleet lease holder, and razer-laptop refuses this machine's ssh login, and this shell reaches no ssh-agent (SSH_AUTH_SOCK), so a passphrase-protected key cannot sign; an unprotected key needs authorizing there: home-config authorized_keys_extra (rc 255)"
  sandbox_fleet razer-laptop 1
  FLEET_LEASE_STUB_RC=1 FLEET_LEASE_STUB_HOLDER=razer-laptop run "$REPO_ROOT/.local/bin/fleet-dispatch" row-state --dry-run --json
  assert_failure 1
  assert_output 'did its own'
}

# holder_hop keeps the hop's stderr for fleet_ssh_why on fd 3 plumbing: a hop that ssh did not fail keeps its rc,
# its stdout on stdout and its stderr on stderr, with no unreadable: line (validate-ar-9360).
@test "a hop that exits 0, 1 or 2 keeps its rc, its stdout on stdout and its stderr on stderr" {
  sandbox_fleet razer-laptop 0
  local rc
  for rc in 0 1 2; do
    printf '#!/usr/bin/env bash\n[[ "$*" == *192.0.2.40* ]] || exit 255\necho "holder out"\necho "holder err" >&2\nexit %s\n' "$rc" > "$SANDBOX/bin/ssh"
    FLEET_LEASE_STUB_RC=1 FLEET_LEASE_STUB_HOLDER=razer-laptop run --separate-stderr "$REPO_ROOT/.local/bin/fleet-dispatch" stats
    assert_equal "$status" "$rc"
    assert_output 'holder out'
    assert_equal "$stderr" 'holder err'
  done
}

# validate-ar-8107-225b6ad6 sat in two queued files for 4h on 2026-12-08: agent-queue refused every op on it, so no
# pass could start it, and starved read the queue as moving since passes started other items (fix-queue-twin-item-write).
@test "starved: a slug in two active queue files trips, names both files and records starve_twin, under a dispatch hold too" {
  queued_item ok-one high "$(date -u -d '-5 minutes' +%Y-%m-%dT%H:%M:%SZ)"
  run starved_run
  assert_success
  jq -e '.starve_twin == 0' "$STARVED_REC"
  queued_item twin high "$(date -u -d '-5 minutes' +%Y-%m-%dT%H:%M:%SZ)"
  mkdir -p "$AGENT_QUEUE_DIR/running"
  cp "$AGENT_QUEUE_DIR/queued/20261103-100000-twin.md" "$AGENT_QUEUE_DIR/running/20261103-100040-twin.md"
  run starved_run
  assert_failure
  assert_line --index 0 --regexp '^reason: .*a queue item in two active files, which no pass can start'
  assert_output --partial "twin is one item in 2 active files: $AGENT_QUEUE_DIR/queued/20261103-100000-twin.md $AGENT_QUEUE_DIR/running/20261103-100040-twin.md"
  refute_output --partial 'ok-one is one item'
  jq -e '.starve_twin == 1 and .starve_item == 0' "$STARVED_REC"
  # A dispatch hold clears no twin: no pass starts it once the hold lifts either.
  stub agent-hold 'exit 1'
  run starved_run
  assert_failure
  # The probe alone said nothing starved, so the twin replaces that body and is the last line triage files under.
  refute_output --partial 'so nothing is starved'
  [[ "${lines[-1]}" == 'twin is one item in 2 active files'* ]]
  # Negative control: one copy gone, nothing trips.
  rm "$AGENT_QUEUE_DIR/running/20261103-100040-twin.md"
  run starved_run
  assert_success
  jq -e '.starve_twin == 0' "$STARVED_REC"
}

# ar-9357 (from the ar-5747 review): a row_state_write that failed every pass left stuck_rows and unowned_streak no
# record younger than DISPATCH_STARVED_MIN, so starved went quiet an hour in and stayed quiet.
@test "starved: a row-state record that fails to write two passes in a row trips at the pass, under a dispatch hold too; one failure, a stale count or a written record do not (ar-9357)" {
  queued_item ok-one high "$(date -u -d '-5 minutes' +%Y-%m-%dT%H:%M:%SZ)"
  local rec="${ROW_STATE%.json}.fail.json"
  cmd_row_state() { printf 'row-state: reading the boards\nunreadable: notes ptask failed (exit 3)\n'; return 2; }
  run row_state_write
  assert_failure
  assert_output --partial 'row-state: unreadable: notes ptask failed (exit 3)'
  # NEGATIVE CONTROL: one failed pass is no page; the next may write.
  run starved_run
  assert_success
  jq -e '.starve_rowstate == 0' "$STARVED_REC"
  run row_state_write
  assert_failure
  assert_equal "$(jq -c '[.n, .why]' "$rec")" '[2,"unreadable: notes ptask failed (exit 3)"]'
  run starved_run
  assert_failure
  assert_line --index 0 --regexp '^reason: .*the row-state record failed to write on every pass, so no stuck row can be named'
  assert_line --regexp '^row-state: the record failed to write on 2 passes in a row since [0-9-]{10} [0-9:]{5}, the latest: unreadable: notes ptask failed \(exit 3\)$'
  # The probe alone said nothing starved, so this replaces that body, and its last line reads the same every pass of the run.
  refute_output --partial 'nothing is starved'
  assert_equal "${lines[-1]}" 'the pass row-state record fails to write on every pass, so starved cannot name stuck or unowned board rows (fleet-dispatch row-state --dry-run says why)'
  jq -e '.starve_rowstate == 1' "$STARVED_REC"
  # The run keeps its first pass's time as more passes fail.
  local since; since=$(jq .since "$rec")
  run row_state_write
  assert_equal "$(jq -c "[.n, .since == $since]" "$rec")" '[3,true]'
  # A dispatch hold writes no record either.
  stub agent-hold 'exit 1'
  run starved_run
  assert_failure
  assert_output --partial 'failed to write on 3 passes in a row'
  # A count older than DISPATCH_STARVED_MIN is no page (a dispatch that stopped is stopped_line's), and the next failure starts over.
  touch -d "-$(( DISPATCH_STARVED_MIN + 1 )) min" "$rec"
  run starved_run
  refute_output --partial 'failed to write'
  run row_state_write
  assert_equal "$(jq .n "$rec")" 1
  # A file the record cannot be written to fails the pass the same way, and keeps the record before.
  echo '{"rows":[]}' > "$ROW_STATE"
  cmd_row_state() { echo '{"rows":[],"board_unowned_rows":0}'; }
  mkdir "$ROW_STATE.$$"
  run row_state_write
  assert_failure
  assert_output --partial "row-state: could not write $ROW_STATE"
  assert_equal "$(jq .n "$rec")" 2
  assert_equal "$(cat "$ROW_STATE")" '{"rows":[]}'
  rmdir "$ROW_STATE.$$"
  # A record written ends the run.
  run row_state_write
  assert_success
  [ ! -e "$rec" ] || fail "a written record left the failure count"
  run starved_run
  refute_output --partial 'failed to write'
}

# 2026-12-12 and 13: a guessed 90 s start deadline failed 264 starts while some still went, so no branch tripped
# (plan plsea-look-at-all-composed-chipmunk P5).
@test "starved: run passes that failed more starts than they made in the window trip it, run starts or not; one failure, as many made, old failures or a torn line do not" {
  local p now old cut
  . "$HOME/.local/lib/agent-proof.sh"
  p="$(proof_state_dir)/fleet-dispatch/passes.jsonl"; mkdir -p "${p%/*}"
  now=$(date -Is) old=$(date -Is -d "@$(( $(date +%s) - DISPATCH_STARVED_MIN * 60 - 60 ))")
  cut=$(( $(date +%s) - DISPATCH_STARVED_MIN * 60 ))
  f() { printf '{"ts":"%s","outcome":"FAILED","gate":"a start failed","started":0,"floor":false}\n' "$1"; }
  w() { printf '{"ts":"%s","outcome":"WORKED","gate":"","started":1,"floor":false}\n' "$1"; }
  # The 2026-12-12 shape: three starts failed and one went in the window, and a torn line is skipped.
  { w "$now"; f "$now"; f "$now"; f "$now"; printf '{"ts":"%s","outcome":"FAI\n' "$now"; } > "$p"
  run starved_run
  assert_failure
  assert_line --index 0 --partial "run passes failed more starts than they made over $DISPATCH_STARVED_MIN min"
  assert_equal "$(jq -c .starve_failing "$STARVED_REC")" 1
  run starts_failing "$cut"
  assert_output "run passes failed 3 start(s) and made 1 in the last $DISPATCH_STARVED_MIN min (the failures: agentctl logs fleet-dispatch, grep \"could not start\")"
  # NEGATIVE CONTROLS: one failure alone, and old failures (one written under another offset, which reads as
  # later text than the cut but is still old) beside as many made, do not trip.
  f "$now" > "$p"
  run starts_failing "$cut"
  assert_output ''
  { f "$old"; f "$old"; f "$(TZ=Pacific/Kiritimati date -Is -d "$old")"; w "$now"; f "$now"; } > "$p"
  run starts_failing "$cut"
  assert_output ''
}

# 2026-12-15: idle landers left by the forgejo outage held about 30 of 39 slots and dispatch at its target started
# nothing, with no red (plan plsea-look-at-all-composed-chipmunk P5).
@test "starved: a fleet at its pace target with most live dispatch sessions STALLED trips it; a few STALLED, hand sessions or a fleet under its target do not" {
  acct main:pace
  export ACCT_FLEET_CAP=39
  # stalled_at <live> <stalled> [<by>]: fleet_state's live sessions all started by <by>, the first <stalled> of them STALLED.
  stalled_at() {
    fleet_state "$1"
    # bounded: a test fixture value
    jq -c --argjson n "$2" --arg by "${3:-dispatch}" '.sessions |= [.[] | if (.target | startswith("hub/s:"))
        then . + {by: $by} + (if (.target | ltrimstr("hub/s:") | tonumber) < $n then {bucket: "STALLED"} else {} end) else . end]' \
      "$FLEET_STATE_FILE" > "$FLEET_STATE_FILE.tmp" && mv "$FLEET_STATE_FILE.tmp" "$FLEET_STATE_FILE"
  }
  stalled_at 39 20
  run starved_run
  assert_failure
  assert_line --index 0 --partial 'dispatch at its pace target with most of its live sessions STALLED'
  assert_output --partial 'dispatch is at its pace target (39 live sessions, the target is 39) with 20 of its 39 live dispatch sessions STALLED'
  assert_equal "$(jq -c .starve_stalled "$STARVED_REC")" 1
  # NEGATIVE CONTROLS: 2 of 39 STALLED, the same 20 started by hand, and 20 of 38 under the target do not trip.
  stalled_at 39 2
  run starved_run
  assert_success
  refute_output --partial 'STALLED'
  assert_equal "$(jq -c .starve_stalled "$STARVED_REC")" 0
  stalled_at 39 20 hand
  run starved_run
  assert_success
  refute_output --partial 'STALLED'
  stalled_at 38 20
  run starved_run
  assert_success
  refute_output --partial 'STALLED'
}

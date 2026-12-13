#!/usr/bin/env bats
# A part of fleet_dispatch_starved_stats.bats (see its header), split so each part fits one pool shard, under tests/shard.sh's SHARD_POOL_SECONDS (ar-9351).
# shard-seconds: 81 (main run 49034096808's per-test JUnit times for these tests; tests/shard.sh reads it until main's table lists this file)
load 'main'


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

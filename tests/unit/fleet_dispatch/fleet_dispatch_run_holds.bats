#!/usr/bin/env bats
# fleet-dispatch, a `run` pass against holds: held and idle machines, preemption, parked and busy sessions.
# One of the tests/unit/fleet_dispatch/*.bats files, split so CI shards can spread them;
# the fixtures and setup they share are in common.bash beside it.
# One of two files, split so CI shards can spread them (the other is fleet_dispatch_run_holds_part2.bats): as one file it was
# a shard by itself (ar-5740). The setup and fixtures both use are in fleet_dispatch_run_holds.bash beside it.

load 'fleet_dispatch_run_holds'

# 2026-11-23: a failing cluster-janitor watch turned the k3s domain red and the machine-wide gate held every
# start, Unity included (ar-4889). Only a DISPATCH_CLUSTER_PROJECTS item waits on it now.
@test "a red or unreadable k3s cluster holds only cluster work: a home-config item waits and says why, a game item starts" {
  project game beta "$SANDBOX/repos/game"
  project home-config beta "$SANDBOX/repos/home-config"
  stub fleet-shepherd 'echo "infra: k3s nodes red"'
  agent-queue add --project home-config --slug fix-hc --priority high "fix the cluster janitor" >/dev/null
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  assert_output --partial 'cluster for home-config: fix-hc (infra: k3s nodes red, and this is cluster work (DISPATCH_CLUSTER_PROJECTS))'
  assert_not_called 'wt new'
  agent-queue add --project game --slug fix-game --priority low "fix the game" >/dev/null
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  assert_success
  assert_output --partial 'started queue item fix-game'
  refute_output --partial 'started queue item fix-hc'
  [ -n "$(qitem queued fix-hc)" ] || fail "the home-config item left the queue on a red cluster"
}

# ar-4554 (ask eUUTE6): hc-1103 waited 435m behind NotReady k3s nodes and tripped queue-age, which the
# node watch had already reported.
@test "an item another red holds records it as its outside hold, so it has no ready; once that red clears it is ready from then, with no hold either way" {
  project home-config beta "$SANDBOX/repos/home-config"
  stub fleet-shepherd 'echo "infra: k3s nodes red"'
  agent-queue add --project home-config --slug fix-hc --priority high "fix the cluster janitor" >/dev/null
  sed -i 's/^queued: .*/queued: 2026-01-01T00:00:00Z/' "$(qitem queued fix-hc)"
  # The negative control: findings that cannot be read change no mark.
  stub fleet-bench 'exit 1'
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  [ "$(agent-queue list --json --state queued 2>/dev/null | jq -r 'select(.slug == "fix-hc") | .ready')" = 2026-01-01T00:00:00Z ] || fail "unread findings marked the item"
  findings
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  assert_success
  run bash -c "agent-queue list --json --state queued 2>/dev/null | jq -c 'select(.slug == \"fix-hc\") | [.outside_hold, .ready, .hold]'"
  assert_output '["cluster infra: k3s nodes red",null,null]'
  # Held now by this machine's load alone: the outside hold clears and ready starts at the clear.
  stub fleet-shepherd 'exit 0'
  echo "$(( $(nproc) * 2 )).00 1 1 1/1 1" > "$DISPATCH_LOADAVG"
  stub fleet-assess '[ "$1" = --watch-probe ] && exit 1; [ "$1" = --github ] && echo "github: 4000/5000 REST calls left, resets 13:00"; exit 0'
  export DISPATCH_RUN_FLOOR=0 DISPATCH_RED_FLOOR=0
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  assert_success
  [ -n "$(qitem queued fix-hc)" ] || fail "fix-hc started; this step needs it held by load"
  run bash -c "agent-queue list --json --state queued 2>/dev/null | jq -c 'select(.slug == \"fix-hc\") | [.outside_hold, (.ready == .outside_cleared and .ready > \"2026-01-01T00:00:00Z\"), .hold]'"
  assert_output '["",true,null]'
  # Marked again, stats holds it too, and once it starts before a pass clears the mark it is ready at its start.
  agent-queue set fix-hc outside_hold="cluster infra: k3s nodes red" >/dev/null
  run bash -c "agent-queue stats --json 2>/dev/null | jq -c '.sitting | [.runnable, .held_by.cluster]'"
  assert_output '[0,1]'
  agent-queue move fix-hc running >/dev/null
  run bash -c "agent-queue list --json --state running 2>/dev/null | jq -r 'select(.slug == \"fix-hc\") | .ready == .started'"
  assert_output true
}

# ar-5793 (ask wkvV3B): ar-5373 waited 114m at 34-49 live against a target of 25, and tripped chain-lag (ar-4436).
# chain_phase <slug> <priority> -- <slug> queued behind a closed item, a plan phase of its own plan.
chain_phase() {
  local b="${1%-p1}"
  agent-queue add --project game --slug "$b-one" --priority high --from session "$b phase one" >/dev/null
  agent-queue move "$b-one" running >/dev/null; agent-queue move "$b-one" done --status ok >/dev/null
  printf '# %s\n\n## Phases\n\n- [ ] two\n' "$b" > "$SANDBOX/$b.md"
  agent-queue add --plan "$SANDBOX/$b.md" --project game --priority "$2" --from session --after "$b-one" >/dev/null
}

@test "chain floor: a fleet past its pace target starts the ready urgent and high plan phases up to DISPATCH_CHAIN_FLOOR, the urgent first; a plain --after follow-up waits" {
  project game beta "$SANDBOX/repos/game"
  export DISPATCH_TARGET_AWAY=6 DISPATCH_CHAIN_FLOOR=2 DISPATCH_RED_FLOOR=0 DISPATCH_PER_PASS=3
  fleet_state 8
  chain_phase pc-p1 high
  chain_phase pd-p1 high
  chain_phase pe-p1 urgent
  agent-queue add --project game --slug follow-game --from session --after pc-one "a follow-up" >/dev/null
  # Negative control first: no chain floor, the full fleet starts nothing.
  DISPATCH_CHAIN_FLOOR=0 run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  assert_output --partial 'at 8 live sessions, the away pace target is 6, starting nothing'
  assert_not_called 'wt new'
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  assert_success
  assert_output --partial 'pace target: 8 live sessions, the away pace target is 6; ready urgent or high plan phases and validate items start on the chain floor (DISPATCH_CHAIN_FLOOR=2)'
  assert_output --partial 'on the chain floor, past the pace target: an urgent or high plan phase or validate item'
  # Two slots, the queue's order: the urgent phase first.
  assert_equal "$(grep -c 'started queue item .* on the chain floor' <<<"$output")" 2
  assert_equal "$(grep -o 'started queue item [a-z0-9-]*' <<<"$output" | head -n 1)" 'started queue item pe-p1'
  [ -n "$(qitem queued follow-game)" ] || fail "a plain --after follow-up started past a full target"
  assert_equal "$(outcome)" WORKED
}

@test "chain floor: a live session the floor started takes a slot, and the floor holds at DISPATCH_CHAIN_FLOOR; a low phase waits" {
  project game beta "$SANDBOX/repos/game"
  export DISPATCH_TARGET_AWAY=6 DISPATCH_CHAIN_FLOOR=1 DISPATCH_RED_FLOOR=0 DISPATCH_PER_PASS=3
  fleet_state 8
  started_item l1 "lab:game-agent-l1" run "area-l1"
  sed -i '/^mode:/a share_door: chain floor' "$AGENT_QUEUE_DIR"/running/*-l1.md
  printf 'game-agent-l1\n' > "$NOTES_FIXTURE/tmux.sessions.lab"
  chain_phase pc-p1 high
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  assert_output --partial 'at 8 live sessions, the away pace target is 6, starting nothing'
  assert_not_called 'wt new'
  # Negative control: the floor's session gone, the slot is free and pc-p1 starts on it.
  : > "$NOTES_FIXTURE/tmux.sessions.lab"
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  assert_output --partial 'started queue item pc-p1 on the chain floor'
  # A low phase is no chain item: it waits behind the full target.
  chain_phase pf-p1 low
  DISPATCH_CHAIN_FLOOR=2 run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  refute_output --partial 'started queue item pf-p1'
}

@test "chain floor: a chain session a normal pass started (door gated) takes no slot" {
  project game beta "$SANDBOX/repos/game"
  export DISPATCH_TARGET_AWAY=6 DISPATCH_CHAIN_FLOOR=1 DISPATCH_RED_FLOOR=0
  fleet_state 8
  started_item l1 "lab:game-agent-l1" run "area-l1"
  sed -i '/^mode:/a share_door: gated\nafter: lp-one\nplan: /p/lp.md' "$AGENT_QUEUE_DIR"/running/*-l1.md
  printf 'game-agent-l1\n' > "$NOTES_FIXTURE/tmux.sessions.lab"
  chain_phase pc-p1 high
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  assert_output --partial 'started queue item pc-p1 on the chain floor'
}

@test "chain floor: an account refused for its weekly pace alone takes a chain start, one refused for another reason does not" {
  project game beta "$SANDBOX/repos/game"
  export DISPATCH_TARGET_AWAY=6 DISPATCH_CHAIN_FLOOR=2 DISPATCH_RED_FLOOR=0
  fleet_state 8
  chain_phase pc-p1 high
  acct alt:reserve:/home/u/.claude-personal
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  refute_output --partial 'on the chain floor'
  assert_not_called 'wt new'
  acct alt:pace:/home/u/.claude-personal
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  assert_output --partial 'started queue item pc-p1 on the chain floor'
}

@test "chain floor: DISPATCH_PER_PASS caps the starts of a pass below DISPATCH_CHAIN_FLOOR" {
  project game beta "$SANDBOX/repos/game"
  export DISPATCH_TARGET_AWAY=6 DISPATCH_CHAIN_FLOOR=2 DISPATCH_RED_FLOOR=0 DISPATCH_PER_PASS=1
  fleet_state 8
  chain_phase pc-p1 high
  chain_phase pd-p1 high
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  assert_equal "$(grep -c 'started queue item .* on the chain floor' <<<"$output")" 1
}

@test "chain floor: a validate item behind its author starts past a full target, a high one with no validate tag waits" {
  project game beta "$SANDBOX/repos/game"
  export DISPATCH_TARGET_AWAY=6 DISPATCH_CHAIN_FLOOR=1 DISPATCH_RED_FLOOR=0
  fleet_state 8
  agent-queue add --project game --slug au --priority high --from session "author" >/dev/null
  agent-queue move au running >/dev/null; agent-queue move au done --status ok >/dev/null
  agent-queue add --project game --slug plain-high --priority high --from session --after au "plain" >/dev/null
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  assert_output --partial 'at 8 live sessions, the away pace target is 6, starting nothing'
  agent-queue add --project game --slug validate-au --priority high --tags validate --from auto:validate --after au "check(validate): au" >/dev/null
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  assert_output --partial 'started queue item validate-au on the chain floor'
  [ -n "$(qitem queued plain-high)" ] || fail "a plain high --after follow-up started past a full target"
}

@test "chain floor: the gates hold it: agent-hold stops a chain start past a full target" {
  project game beta "$SANDBOX/repos/game"
  export DISPATCH_TARGET_AWAY=6 DISPATCH_CHAIN_FLOOR=2 DISPATCH_RED_FLOOR=0
  fleet_state 8
  chain_phase pc-p1 high
  stub agent-hold 'echo "held: dispatch since now by test: gate"; exit 1'
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  refute_output --partial 'on the chain floor'
  assert_not_called 'wt new'
}

@test "under DISPATCH_RUN_FLOOR a run start goes past the weekly pace, and says so" {
  game_ready
  room_on_floor
  stub wt 'echo "wt $* :: $WT_NEW_CMD" >> "$NOTES_FIXTURE/calls.log"; echo "game-agent-1"'
  export DISPATCH_RUN_FLOOR=2
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  assert_success
  assert_output --partial 'on the run floor (DISPATCH_RUN_FLOOR=2)'
  assert_called 'CLAUDE_CONFIG_DIR=/home/u/.claude-personal claude --model'
  assert_equal "$(outcome)" WORKED
}

# 2026-11-05/06: every account over its pace held dispatch for a day, and each run-floor start
# cleared the only alarm. The hold is what stopped; a floor start goes past it without ending it.
# 2026-11-26/27 (ar-4387): 43 run-floor starts went past an account hold over 4h and none ended it, so the
# Stopped line counted from the first BLOCKED pass of the night. A hold says passes are stopped: a start ends it.
@test "a run-floor start ends the hold, the next BLOCKED pass starts a new one, and BLOCKED passes alone keep the first" {
  local d="$HOME/.local/state/agentctl/fleet-dispatch" t0
  two_items
  export DISPATCH_PER_PASS=1 DISPATCH_RUN_FLOOR=0
  acct "main:pace::5 points over its weekly pace (17% used, 7% of its week gone, 5 points of slack)"
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  assert_equal "$(outcome)" BLOCKED
  [ -s "$d/held_since" ] || fail "a BLOCKED pass left no held_since"
  echo "$(( $(date +%s) - 13 * 3600 - 30 ))" > "$d/held_since"
  # Negative control: with no start, a BLOCKED pass keeps the hold's first pass, so it still grows.
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  assert_equal "$(outcome)" BLOCKED
  run "$REPO_ROOT/.local/bin/fleet-dispatch" stopped
  assert_failure
  assert_output 'Dispatch stopped 13h00m: no account has room; main is the closest, 5 points over its weekly pace. Clears when an account is back under its pace.'
  room_on_floor
  export DISPATCH_RUN_FLOOR=2
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  assert_output --partial 'started queue item fix-game on the run floor'
  assert_equal "$(outcome)" WORKED
  [ ! -e "$d/held_since" ] || fail "a run-floor start left the hold standing"
  run "$REPO_ROOT/.local/bin/fleet-dispatch" stopped
  assert_success
  assert_output ''
  t0=$(date +%s)
  export DISPATCH_RUN_FLOOR=0
  acct "main:pace::5 points over its weekly pace"
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  assert_equal "$(outcome)" BLOCKED
  [ "$(cat "$d/held_since")" -ge "$t0" ] || fail "the BLOCKED pass after a start kept the old hold: $(cat "$d/held_since") < $t0"
  run "$REPO_ROOT/.local/bin/fleet-dispatch" stopped
  assert_success
  assert_output ''
}

# 2026-11-06 (P3 live): the pass's own fleet-triage triage reported NOOP under AGENTCTL_NAME=fleet-dispatch,
# which ended the hold at the top of every pass, so the Stopped line never reached its threshold.
@test "the pass's fleet-triage triage reports under its own name and leaves the hold standing" {
  local d="$HOME/.local/state/agentctl/fleet-dispatch"
  two_items
  export AGENTCTL_NAME=fleet-dispatch DISPATCH_PER_PASS=1 DISPATCH_RUN_FLOOR=0
  stub fleet-triage '[ "$1" = triage ] || exit 0; . "$HOME/.local/lib/agent-proof.sh"; proof_outcome "${AGENTCTL_NAME:-fleet-bench}" NOOP "every row already current"'
  acct "main:pace::5 points over its weekly pace"
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  assert_equal "$(outcome)" BLOCKED
  echo "$(( $(date +%s) - 2 * 3600 - 30 ))" > "$d/held_since"
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  assert_equal "$(outcome)" BLOCKED
  run "$REPO_ROOT/.local/bin/fleet-dispatch" stopped
  assert_failure
  assert_output --partial 'Dispatch stopped 2h00m: no account has room'
  grep -q 'every row already current' "$HOME/.local/state/agentctl/fleet-bench/activity.log" || fail "triage's outcome went nowhere"
  ! grep -q 'every row already current' "$d/activity.log" || fail "triage reported as fleet-dispatch"
}

@test "a blind finding holds nothing: a reader's gap is not a fault" {
  game_ready
  findings "$(finding blind merges:unity-core-playground-agent-40-b)" '{"rule":"blind","scope":"sampler"}'
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  assert_success
  assert_output --partial 'started game-agent-1'
}

@test "a starved pool holds only the items whose repo waits in it, and the pass starts the next one" {
  two_items
  findings "$(finding starved pool:unity '["game"]')"
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  assert_success
  assert_output --partial 'started game-agent-1: app: fix-app'
  [ -n "$(qitem queued fix-game)" ] || fail "the held item stays queued"
}

@test "a pool starved on labels holds nothing: a held session would not free it" {
  two_items
  # 2026-11-05: a frame sweep pinned to one host starved pool:other, and dispatch held the repo for 7h.
  findings "$(finding starved pool:other '["game"]' labels)" "$(finding starved pool:unity '["game"]' labels)"
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  assert_success
  assert_output --partial 'started game-agent-1: game: fix-game'
}

@test "a pool that is off holds nothing: no session starting or not changes its slots" {
  two_items
  # ar-7201: Unity at maxRunners 0 starves pool:unity for good, so a hold on it would never lift.
  findings "$(finding starved pool:unity '["game"]' off)"
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  assert_success
  assert_output --partial 'started game-agent-1: game: fix-game'
}

@test "a pool starved on capacity still holds its repo's items" {
  two_items
  findings "$(finding starved pool:unity '["game"]' capacity)"
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  assert_success
  assert_output --partial 'started game-agent-1: app: fix-app'
  [ -n "$(qitem queued fix-game)" ] || fail "the held item stays queued"
}

@test "a pool starved on admission holds its repo's items as capacity does" {
  two_items
  # ar-3132: withheld or offline runners shrank the pool, so another session's gate would queue too.
  findings "$(finding starved pool:unity '["game"]' admission)"
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  assert_success
  assert_output --partial 'started game-agent-1: app: fix-app'
  [ -n "$(qitem queued fix-game)" ] || fail "the held item stays queued"
}

# 2026-11-22: the hold kept urgent ucp-3033 queued 100 min while 25 other items started (ar-3172).
@test "an urgent item goes past a pool starved on capacity, one a pass; a high one and another finding still hold" {
  project game beta "$SANDBOX/repos/game"
  project app beta "$SANDBOX/repos/app"
  agent-queue add --project game --slug fix-game --priority high "fix the game"
  agent-queue add --project game --slug urgent-1 --priority urgent "first urgent"
  agent-queue add --project game --slug urgent-2 --priority urgent "second urgent"
  findings "$(finding starved pool:unity '["game"]' capacity)"
  # Room for three starts, so only the one-a-pass rule keeps urgent-2 queued.
  export DISPATCH_PER_PASS=3
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  assert_success
  assert_output --partial ': game: urgent-1'
  assert_output --partial 'urgent, it went past the finding starved pool:unity (one a pass)'
  [ -n "$(qitem queued urgent-2)" ] || fail "a second urgent item waits for the next pass"
  [ -n "$(qitem queued fix-game)" ] || fail "the high item stays held"
  # A finding other than a starved pool holds the urgent item too.
  findings "$(finding starved host)"
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  assert_success
  refute_output --partial ': game: urgent-2'
  [ -n "$(qitem queued urgent-2)" ] || fail "another finding holds an urgent item"
}

# 2026-11-24: 30 to 45 unity-core-playground PRs sat in the landing queue, waits passed 3h, and dispatch kept
# starting the repo's items (ar-5306); the human's answer (ask xxrlO7) was to hold them while it is over 15.
@test "a landing queue over DISPATCH_LANDING_QUEUE_MAX holds its repo's items but an urgent or red one, and they start again at the max" {
  two_items
  export DISPATCH_LANDING_QUEUE_MAX=15
  landing_rows game 12 16
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run --dry-run
  assert_output --partial 'queue item fix-game waits: landing queue game 16 PRs over 15'
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  assert_success
  assert_output --partial 'started game-agent-1: app: fix-app'
  [ -n "$(qitem queued fix-game)" ] || fail "the held item stays queued"
  # An urgent item goes past it: gate-line.py seats an urgent PR ahead of the queue.
  agent-queue add --project game --slug urgent-1 --priority urgent "fix the gate"
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  assert_success
  assert_output --partial 'started queue item urgent-1'
  [ -n "$(qitem queued fix-game)" ] || fail "the high item stays held"
  # So does a red one: the red on main is often why the queue backs up.
  agent-queue add --project game --slug red-1 --priority high --tags red "fix main"
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  assert_success
  assert_output --partial 'started queue item red-1'
  [ -n "$(qitem queued fix-game)" ] || fail "the plain high item stays held"
  # At the max it no longer holds.
  landing_rows game 15
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  assert_success
  assert_output --partial 'started queue item fix-game'
}

@test "negative control: with DISPATCH_LANDING_QUEUE_MAX empty or 0 a deep landing queue holds nothing" {
  two_items
  landing_rows game 40
  for max in '' 0; do
    run env DISPATCH_LANDING_QUEUE_MAX="$max" "$REPO_ROOT/.local/bin/fleet-dispatch" run --dry-run
    assert_output --partial 'would start queue item fix-game'
    refute_output --partial 'landing queue game'
  done
}

# 2026-11-05: held unity items kept every pass off the board for 7h, so the rows filed to fix the
# hold never started.
@test "every queue item a finding holds sends the pass on to the board, and an unheld row starts" {
  held_game_app_row
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  assert_success
  assert_output --partial 'finding firing for game: fix-game (starved pool:unity), no item waits on run units or machine pace'
  assert_output --partial 'queued app: '
  assert_output --partial 'started game-agent-1: app: '
  assert_equal "$(outcome)" WORKED
  [ -n "$(qitem queued fix-game)" ] || fail "the held item stays queued"
}

# 2026-11-28 (ar-5767): 26 of 29 queued items were unity-core-playground rows the fill promoted while
# starved pool:unity and the repo's landing queue held them, so the queue sat at the admission cap.
@test "the fill leaves a row a firing finding would hold on the board, promotes the rest, and takes it once the finding clears" {
  project game beta "$SANDBOX/repos/game"
  project app beta "$SANDBOX/repos/app"
  row game human 'fix game crash' "- [ ] fix game crash #high $T"
  verdict game human 'fix game crash' dispatch
  row app human 'fix app crash' "- [ ] fix app crash #high $T"
  verdict app human 'fix app crash' dispatch
  findings "$(finding starved pool:unity '["game"]')"
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  assert_success
  assert_output --partial 'fill: finding firing: fix game crash (starved pool:unity), every board row it holds waits'
  assert_output --partial 'queued app: '
  refute_output --partial 'queued game: '
  [ -z "$(agent-queue list --json 2>/dev/null | jq -r 'select(.project == "game") | .slug')" ] || fail "the held game row was queued"
  # A landing queue over its max holds the repo's rows the same way, but an urgent one.
  findings
  export DISPATCH_LANDING_QUEUE_MAX=15
  landing_rows game 16
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run --dry-run
  assert_output --partial 'fill: finding firing: fix game crash (landing queue game 16 PRs over 15)'
  refute_output --partial 'would queue: game'
  # Negative control: with nothing firing the row is promoted.
  landing_rows game 15
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run --dry-run
  refute_output --partial 'every board row it holds waits'
  assert_output --partial 'would queue: game'
}

# 2026-11-28 (ar-4554): the landing-queue finding held 19 unity-core-playground items in queued/ 5h and more,
# and the queued age p90 read 667m against its 420m bound (watch queue-age): the fill kept new rows back,
# but nothing returned the items queued before the finding began.
@test "a board item a firing finding has held DISPATCH_STARVED_MIN goes back to its row; a fresh, a red or a handed-off one stays" {
  project game beta "$SANDBOX/repos/game"
  row game human 'fix crash on load' "- [ ] fix crash on load #high $T"
  verdict game human 'fix crash on load' dispatch
  row game human 'fix crash on save' "- [ ] fix crash on save #high $T"
  verdict game human 'fix crash on save' dispatch
  row game human 'fix crash on quit' "- [ ] fix crash on quit #high $T"
  verdict game human 'fix crash on quit' dispatch
  DISPATCH_PER_PASS=0 run "$REPO_ROOT/.local/bin/fleet-dispatch" fill
  assert_success
  local old fresh red hand=hand-it
  old=$(agent-queue list --json --state queued 2>/dev/null | jq -r 'select(.title | test("load")) | .slug')
  fresh=$(agent-queue list --json --state queued 2>/dev/null | jq -r 'select(.title | test("save")) | .slug')
  red=$(agent-queue list --json --state queued 2>/dev/null | jq -r 'select(.title | test("quit")) | .slug')
  [ -n "$old" ] && [ -n "$fresh" ] && [ -n "$red" ] || fail "the fill queued no item for each row"
  agent-queue add --project game --slug "$hand" --from board:game:gm-98 "finish the handed-off fix" >/dev/null
  sed -i '0,/^queued: .*/s//&\nhandoff: 1 of 2, batch branch unpushed/' "$(qitem queued "$hand")"
  sed -i 's/^queued: .*/queued: 2026-01-01T00:00:00Z/' "$(qitem queued "$old")" "$(qitem queued "$red")" "$(qitem queued "$hand")"
  export DISPATCH_STARVED_MIN=60 DISPATCH_TARGET_AWAY=0
  # The negative control: with nothing firing nothing goes back.
  findings
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  refute_output --partial 'to its board row'
  [ -n "$(qitem queued "$old")" ] || fail "an item went back with no finding firing"
  # Tagged red only now: with nothing firing, the red floor would have started it.
  agent-queue set "$red" tags=red >/dev/null
  findings "$(finding starved pool:unity '["game"]' capacity)"
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  assert_output --partial "returned queue item $old to its board row: the finding starved pool:unity"
  [ -z "$(agent-queue list --json --state active 2>/dev/null | jq -r --arg s "$old" 'select(.slug == $s) | .slug')" ] || fail "the held item stayed in the queue"
  [ -n "$(qitem queued "$fresh")" ] || fail "the item held under DISPATCH_STARVED_MIN left the queue"
  # A red item and a handed-off one are the share cap's exemptions (share_passes): they stay queued.
  refute_output --partial "returned queue item $red"
  refute_output --partial "returned queue item $hand"
  [ -n "$(qitem queued "$red")" ] || fail "the red item went back to its row"
  [ -n "$(qitem queued "$hand")" ] || fail "the handed-off item went back to its row"
  # What stays queued records the finding as its outside hold, so the queued age skips it (ar-4554).
  [ "$(agent-queue list --json --state queued 2>/dev/null | jq -r --arg s "$red" 'select(.slug == $s) | "\(.outside_hold) \(.ready)"')" = "finding starved pool:unity null" ] || fail "the red item kept its ready behind the finding"
}

@test "a pass past held queue items that starts no board row either is BLOCKED by the hold, never NOOP" {
  held_game_app_row
  # No row qualifies: the hold still names the pass.
  : > "$NOTES_FIXTURE/rows.app.human"
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  assert_success
  assert_output --partial 'finding firing for game: fix-game (starved pool:unity), no item waits on run units or machine pace'
  assert_not_called 'wt new'
  assert_equal "$(outcome)" BLOCKED
}

# ar-3991: a throughput drop names no stage that binds, so a hold on it starves the merges it waits
# on. It holds nothing; a pool that binds on capacity still holds the items of its repo.
@test "a throughput drop holds no queue item, while a pool starved on capacity still holds its repo's" {
  two_items
  export DISPATCH_PER_PASS=1
  findings "$(finding throughput-drop game)"
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  assert_success
  refute_output --partial 'finding firing'
  assert_output --partial 'started queue item fix-game'
  assert_equal "$(outcome)" WORKED
  # Negative control: the same drop beside a pool starved on capacity for the game repo holds the next game item.
  agent-queue add --project game --slug fix-game-2 --priority high "fix it again"
  findings "$(finding throughput-drop game)" "$(finding starved pool:unity '["game"]' capacity)"
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run --dry-run
  assert_output --partial 'queue item fix-game-2 waits: starved pool:unity'
  refute_output --partial 'throughput-drop'
}

@test "run starts past a finding that stopped firing, or one that is not a shared fault" {
  game_ready
  stub fleet-bench "jq -cn --argjson e \$(( \$(date +%s) - 21 * 60 )) '{rule: \"starved\", scope: \"pool:unity\", epoch: \$e}'
    jq -cn --argjson e \$(date +%s) '{rule: \"host-overload\", scope: \"mac-studio\", epoch: \$e}'"
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  assert_success
  assert_output --partial 'started game-agent-1'
}

@test "run publishes BLOCKED when a finding holds every queue item" {
  project game beta "$SANDBOX/repos/game"
  agent-queue add --project game --slug fix-game "fix the game" >/dev/null
  stub fleet-bench '[ "$1" = findings ] && echo "{\"rule\":\"starved\",\"scope\":\"host\"}"; exit 0'
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  assert_output --partial 'no item waits on run units or machine pace'
  assert_equal "$(outcome)" BLOCKED
}

@test "an urgent heavy item that does not fit holds the free unit: a lower light item does not take it (ar-1348)" {
  five_of_six_units
  agent-queue add --project game --slug big-urgent --priority urgent --weight heavy "big urgent"
  agent-queue add --project game --slug small-high --priority high --weight light "small high"
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  assert_success
  assert_output --partial 'wait for urgent big-urgent'
  assert_not_called 'wt new'
  assert_equal "$(outcome)" NOOP
  [ -n "$(qitem queued small-high)" ] || fail "the light item started past the urgent heavy one"
  [ -n "$(qitem queued big-urgent)" ] || fail "the urgent heavy item left the queue"
}

@test "an urgent heavy item that can never fit the run units holds nothing back" {
  project game beta "$SANDBOX/repos/game"
  export DISPATCH_TARGET_AWAY=1
  agent-queue add --project game --slug big-urgent --priority urgent --weight heavy "big urgent"
  agent-queue add --project game --slug small-high --priority high --weight light "small high"
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  assert_success
  [ -n "$(qitem running small-high)" ] || fail "the light item waited for an urgent item that cannot fit"
}

@test "preempt: at 6 of 6 units an urgent item parks the low runner session and starts in the same pass" {
  six_of_six_units
  assert_equal "$(live_units)" 6
  agent-queue add --project game --slug now-one --priority urgent "now one" >/dev/null
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  assert_success
  assert_called 'claude-acct park lab/game-agent-l2 --why preempt --for now-one'
  assert_not_called 'claude-acct park lab/game-agent-l1'
  [ -n "$(qitem running now-one)" ] || fail "the urgent item did not start after the park"
  assert_equal "$(outcome)" WORKED
  grep -q 'preempted l2 (lab/game-agent-l2) for urgent now-one' "$FLEET_DISPATCH_DIR/log.md" || fail "no preempted log line"
  [ -f "$FLEET_DISPATCH_DIR/preempted/l2" ] || fail "no preempt marker for l2: the rest window reads it (ar-3470)"
}

@test "preempt: at the pace target with run units free, an urgent item still parks a runner session and starts; a high one waits" {
  six_of_six_units
  export DISPATCH_TARGET_AWAY=10
  fleet_state 10
  agent-queue add --project game --slug later-one --priority high "later one" >/dev/null
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  assert_success
  assert_output --partial 'at 10 live sessions, the away pace target is 10, starting nothing'
  assert_not_called 'claude-acct park'
  agent-queue add --project game --slug now-one --priority urgent "now one" >/dev/null
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  assert_success
  assert_called 'claude-acct park lab/game-agent-l2 --why preempt --for now-one'
  [ -n "$(qitem running now-one)" ] || fail "the urgent item waited behind the pace target"
  [ -n "$(qitem queued later-one)" ] || fail "the high item started past the pace target"
}

@test "preempt: a heavy urgent item among light sessions parks one a pass, lowest priority first, and starts once two are free" {
  project game beta "$SANDBOX/repos/game"
  export DISPATCH_TARGET_AWAY=2
  started_item l1 lab:game-agent-l1 run area-l1
  started_item l2 lab:game-agent-l2 run area-l2
  sed -i 's/^priority: high/priority: low/' "$AGENT_QUEUE_DIR"/running/*-l1.md
  printf 'game-agent-l1\ngame-agent-l2\n' > "$NOTES_FIXTURE/tmux.sessions.lab"
  park_stub
  agent-queue add --project game --slug big-now --priority urgent --weight heavy "big now" >/dev/null
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  assert_success
  assert_called 'claude-acct park lab/game-agent-l1 --why preempt --for big-now'
  assert_not_called 'claude-acct park lab/game-agent-l2'
  [ -n "$(qitem queued big-now)" ] || fail "the heavy item started in one freed unit"
  # The next pass resumes nothing while big-now waits, parks l2 and starts it.
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  assert_success
  assert_not_called 'claude-acct unpark'
  assert_called 'claude-acct park lab/game-agent-l2 --why preempt --for big-now'
  [ -n "$(qitem running big-now)" ] || fail "the heavy item did not start once two units were free"
}

@test "preempt: a busy victim is not parked, nothing starts, and the next pass tries it again" {
  six_of_six_units
  agent-queue add --project game --slug now-one --priority urgent "now one" >/dev/null
  touch "$NOTES_FIXTURE/park.refuse"
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  assert_success
  assert_output --partial 'preempt waits: l2: busy mid-turn'
  refute_output --partial 'no runner session to park'
  assert_not_called 'wt new'
  assert_equal "$(outcome)" NOOP
  [ -n "$(qitem queued now-one)" ] || fail "the urgent item left the queue"
  # one park a pass: each victim in line was tried once, the low one first
  assert_equal "$(grep -c 'claude-acct park' "$NOTES_FIXTURE/calls.log")" 4
  rm -f "$NOTES_FIXTURE/park.refuse"
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  assert_success
  [ -n "$(qitem running now-one)" ] || fail "the urgent item did not start once the victim's turn ended"
}

@test "preempt: with no urgent item, a full fleet parks nothing (negative control)" {
  six_of_six_units
  agent-queue add --project game --slug later-one --priority high "later one" >/dev/null
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  assert_success
  assert_output --partial 'at 6 of 6 run units'
  assert_not_called 'claude-acct park'
  assert_equal "$(outcome)" NOOP
}

@test "preempt: a hand-started session is never a victim, however low its priority" {
  project game beta "$SANDBOX/repos/game"
  export DISPATCH_TARGET_AWAY=1
  started_item run1 lab:game-agent-run1 run area-run1
  started_item hand1 lab:game-agent-hand1 hand area-hand1
  sed -i 's/^priority: high/priority: low/' "$AGENT_QUEUE_DIR"/running/*-hand1.md
  printf 'game-agent-run1\ngame-agent-hand1\n' > "$NOTES_FIXTURE/tmux.sessions.lab"
  park_stub
  agent-queue add --project game --slug now-one --priority urgent "now one" >/dev/null
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  assert_success
  assert_not_called 'claude-acct park lab/game-agent-hand1'
  assert_called 'claude-acct park lab/game-agent-run1 --why preempt --for now-one'
}

@test "preempt: a fresh ask at high priority parks the low runner session and starts; an old ask parks nothing" {
  six_of_six_units
  agent-queue add --project game --slug old-ask --priority high --tags requested "old ask" >/dev/null
  agent-queue set old-ask "asked=$(date -d '-2 days' +%F)" >/dev/null
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  assert_success
  assert_not_called 'claude-acct park'
  agent-queue add --project game --slug new-ask --priority high --tags requested "new ask" >/dev/null
  agent-queue set new-ask "asked=$(date +%F)" >/dev/null
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  assert_success
  assert_called 'claude-acct park lab/game-agent-l2 --why preempt --for new-ask'
  [ -n "$(qitem running new-ask)" ] || fail "the fresh ask did not start after the park"
  [ -n "$(qitem queued old-ask)" ] || fail "the old ask started on the units the park freed"
  grep -q 'preempted l2 (lab/game-agent-l2) for ask new-ask' "$FLEET_DISPATCH_DIR/log.md" || fail "no preempted log line"
}

@test "preempt: a session running a fresh ask is never a victim, nor one preempted under DISPATCH_PREEMPT_REST ago" {
  project game beta "$SANDBOX/repos/game"
  export DISPATCH_TARGET_AWAY=2
  started_item a1 lab:game-agent-a1 run area-a1
  sed -i 's/^priority: high/priority: low/' "$AGENT_QUEUE_DIR"/running/*-a1.md
  agent-queue set a1 "asked=$(date +%F)" tags=requested >/dev/null
  started_item r1 lab:game-agent-r1 run area-r1
  sed -i 's/^priority: high/priority: low/' "$AGENT_QUEUE_DIR"/running/*-r1.md
  printf 'game-agent-a1\ngame-agent-r1\n' > "$NOTES_FIXTURE/tmux.sessions.lab"
  park_stub
  # r1 was parked for an urgent item 10 minutes ago: its marker, never a log line, holds the rest (ar-3470)
  mkdir -p "$FLEET_DISPATCH_DIR/preempted"
  touch -d '-10 min' "$FLEET_DISPATCH_DIR/preempted/r1"
  agent-queue add --project game --slug now-one --priority urgent "now one" >/dev/null
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  assert_success
  assert_output --partial 'preempt spares r1'
  assert_not_called 'claude-acct park'
  # Negative control: past the rest, r1 is a victim again; the ask never is.
  DISPATCH_PREEMPT_REST=5 run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  assert_success
  assert_called 'claude-acct park lab/game-agent-r1 --why preempt --for now-one'
  assert_not_called 'claude-acct park lab/game-agent-a1'
}

@test "preempt: with only urgent runner sessions live, nothing is parked and the pass says no runner session" {
  project game beta "$SANDBOX/repos/game"
  export DISPATCH_TARGET_AWAY=1
  started_item u1 lab:game-agent-u1 run area-u1
  sed -i 's/^priority: high/priority: urgent/' "$AGENT_QUEUE_DIR"/running/*-u1.md
  echo game-agent-u1 > "$NOTES_FIXTURE/tmux.sessions.lab"
  park_stub
  agent-queue add --project game --slug now-one --priority urgent "now one" >/dev/null
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  assert_success
  assert_output --partial 'preempt: no runner session to park for urgent now-one'
  assert_not_called 'claude-acct park'
  [ -n "$(qitem queued now-one)" ] || fail "the urgent item started past the run units"
}

@test "preempt: DISPATCH_PREEMPT=0 parks nothing, and a dry run names the victim without parking it" {
  six_of_six_units
  agent-queue add --project game --slug now-one --priority urgent "now one" >/dev/null
  DISPATCH_PREEMPT=0 run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  assert_output --partial 'at 6 of 6 run units'
  assert_not_called 'claude-acct park'
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run --dry-run
  assert_output --partial 'would preempt l2 (lab/game-agent-l2) for urgent now-one'
  assert_not_called 'claude-acct park'
  [ -n "$(qitem queued now-one)" ] || fail "a dry run started the urgent item"
}

@test "tier3 gate: a run pass promotes no tier-3 row past a shut account gate or a full queue: only the day fill under the gates pulls it" {
  pr_lane_ready
  project game beta "$SANDBOX/repos/game"
  for n in 1 2 3 4; do agent-queue add --project game --slug "work-$n" --priority high "work $n" >/dev/null; done
  acct
  row agent-runtime agent 'wt done never reaps' '- [ ] wt done never reaps (worktree.sh:213) #tier/3'
  pr_lane_verdict 'wt done never reaps' wt

  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  assert_equal "$(pr_lane_keys)" ''
  assert_equal "$(outcome)" BLOCKED
  assert_not_called 'wt new'
}

@test "a start routed past the account hold ends it: the Stopped line counts no start" {
  local d="$HOME/.local/state/agentctl/fleet-dispatch"
  route_ready
  srcs codex:ok:5
  mkdir -p "$d"; echo "$(( $(date +%s) - 3 * 3600 - 30 ))" > "$d/held_since"; printf 'no account has room; alt is the closest, 4 points over its weekly pace' > "$d/held_why"
  run "$REPO_ROOT/.local/bin/fleet-dispatch" stopped
  assert_failure
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  assert_output --partial 'started queue item fix-menu on codex'
  assert_equal "$(outcome)" WORKED
  [ ! -e "$d/held_since" ] || fail "a start past the account hold left it standing"
  run "$REPO_ROOT/.local/bin/fleet-dispatch" stopped
  assert_success
  assert_output ''
}

@test "a red past the ceiling routes only to a harness that can hold the red-fix gate" {
  route_ready
  srcs codex:ok:1 reserve:ok:20
  export DISPATCH_CLEANUP_PROJECTS=game
  agent-queue add --project game --slug red-sweep --priority urgent --tags 'red cause:ab12' "fix the dead sweep" >/dev/null
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  assert_success
  assert_output --partial 'started queue item red-sweep on lazer-reserve (sonnet)'
  assert_not_called 'agent-codex'
}

@test "run places a light queue item on a fleet worker when this machine is over its load pace" {
  game_ready
  worker '2.0 16 1 50'
  echo "$(( $(nproc) * 2 )).00 1 1 1/1 1" > "$DISPATCH_LOADAVG"
  agent-queue add --project game --slug fix-menu --priority high "Fix the menu sides" >/dev/null
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  assert_success
  assert_output --partial 'on razer-laptop'
  # The worker links its own account dirs first, so its pane opens on the prompt, not a first-run screen.
  local link wtnew
  link=$(grep -n "exec env 'claude-acct' 'link'" "$NOTES_FIXTURE/calls.log" | head -1 | cut -d: -f1)
  wtnew=$(grep -n '^wt new --host razer-laptop' "$NOTES_FIXTURE/calls.log" | head -1 | cut -d: -f1)
  [ -n "$link" ] && [ "$link" -lt "$wtnew" ] || fail "claude-acct link did not run on the worker before wt new (link=$link wt=$wtnew)"
  # Its trust prompt is answered on the worker, whose tmux holds the pane, not on this machine.
  grep -qF "exec env 'claude-acct' 'trust' 'lab' '=game-agent-1:' 'bypass permissions on'" "$NOTES_FIXTURE/calls.log" || fail "claude-acct trust did not run on the worker"
  ! grep -q '^claude-acct trust' "$NOTES_FIXTURE/calls.log" || fail "claude-acct trust ran on this machine for a worker pane"
  assert_called "wt new --host razer-laptop --server lab --detach -c $SANDBOX/repos/game :: AGENT_QUEUE_ITEM=fix-menu"
  f=$(qitem running fix-menu)
  [ -n "$f" ] || fail "fix-menu is not running"
  assert_equal "$(qfield "$f" host) $(qfield "$f" session)" 'razer-laptop lab:game-agent-1'
  # Its @dispatch mark goes to the worker's tmux, not this machine's.
  assert_called 'ssh -n -T -o BatchMode=yes -o ConnectTimeout=5 -o ServerAliveInterval=5 -o ServerAliveCountMax=2 -p 22 kb@192.0.2.26 PATH="$HOME/.local/bin:$PATH" LANG="${LANG:-C.UTF-8}" exec env '\''tmux'\'' '\''-L'\'' '\''lab'\'' '\''set-option'\'''
  # The start reaches origin, then the worker's store pulls it and reads it running, so a close there
  # moves running to done instead of a stale queued copy (a rename/rename that stopped razer-laptop's
  # sync, ar-3439).
  local push pull check
  push=$(grep -n '^store-sync --now$' "$NOTES_FIXTURE/calls.log" | head -1 | cut -d: -f1)
  pull=$(grep -n '^systemd-run --user --wait --quiet --collect store-sync$' "$NOTES_FIXTURE/calls.log" | head -1 | cut -d: -f1)
  check=$(grep -nF "exec env 'agent-queue' 'show' 'fix-menu'" "$NOTES_FIXTURE/calls.log" | head -1 | cut -d: -f1)
  [ -n "$push" ] && [ -n "$pull" ] && [ -n "$check" ] && [ "$wtnew" -lt "$push" ] && [ "$push" -lt "$pull" ] && [ "$pull" -lt "$check" ] ||
    fail "the start was not pushed, pulled on the worker and read back there in that order (wt=$wtnew push=$push pull=$pull check=$check)"
  refute_output --partial 'a close there before its next sync conflicts'
}

# ar-5022: each pass ends in one passes.jsonl line, {ts, outcome, gate, started, floor}, so fleet-bench never
# reads activity.log's words. The gate is held_short once, here, at the writer.
last_pass() { tail -n 1 "$HOME/.local/state/agentctl/fleet-dispatch/passes.jsonl" | jq -c 'del(.ts)'; }

@test "pass record: a held pass writes its gate, started 0 and no floor (ar-5022)" {
  local d="$HOME/.local/state/agentctl/fleet-dispatch"
  two_items
  export DISPATCH_RUN_FLOOR=0
  acct "main:pace::5 points over its weekly pace (17% used, 7% of its week gone, 5 points of slack)"
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  assert_equal "$(outcome)" BLOCKED
  [ "$(wc -l < "$d/passes.jsonl")" = 1 ] || fail "$(cat "$d/passes.jsonl")"
  assert_equal "$(last_pass)" '{"outcome":"BLOCKED","gate":"no account has room","started":0,"floor":false}'
  jq -e '.ts | test("^20[0-9]{2}-[0-9]{2}-[0-9]{2}T")' "$d/passes.jsonl" >/dev/null || fail "no ISO ts: $(cat "$d/passes.jsonl")"
  # NEGATIVE CONTROL: a dry run is no pass and writes no record
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run --dry-run
  [ "$(wc -l < "$d/passes.jsonl")" = 1 ] || fail "a dry run wrote a record: $(cat "$d/passes.jsonl")"
}

@test "pass record: a pass at the pace target writes the gate 'at the pace target' (ar-5022)" {
  six_of_six_units
  export DISPATCH_TARGET_AWAY=10
  fleet_state 10
  agent-queue add --project game --slug later-one --priority high "later one" >/dev/null
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  assert_success
  assert_equal "$(last_pass | jq -r '[.gate, .started, .floor] | @tsv')" "$(printf 'at the pace target\t0\tfalse')"
}

@test "pass record: a start on the run floor writes started 1 and floor true (ar-5022)" {
  game_ready
  room_on_floor
  stub wt 'echo "game-agent-1"'
  export DISPATCH_RUN_FLOOR=2
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  assert_success
  assert_equal "$(last_pass)" '{"outcome":"WORKED","gate":"","started":1,"floor":true}'
}

@test "pass record: a start with room under the pace writes floor false, the negative control of the floor start (ar-5022)" {
  game_ready
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  assert_success
  assert_equal "$(last_pass)" '{"outcome":"WORKED","gate":"","started":1,"floor":false}'
}

@test "pass record: a start that failed writes FAILED with the gate 'a start failed' (ar-5022)" {
  game_ready
  stub wt 'exit 1'
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  assert_failure
  assert_equal "$(last_pass)" '{"outcome":"FAILED","gate":"a start failed","started":0,"floor":false}'
}

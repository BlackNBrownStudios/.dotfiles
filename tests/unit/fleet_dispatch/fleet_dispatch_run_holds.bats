#!/usr/bin/env bats
# fleet-dispatch, a `run` pass against holds: held and idle machines, preemption, parked and busy sessions.
# One of the tests/unit/fleet_dispatch/*.bats files, split so CI shards can spread them;
# the fixtures and setup they share are in common.bash beside it.
# One of six files (fleet_dispatch_run_holds.bats, then _part2 to _part6), split so CI shards can spread them: as one file it was
# a shard by itself (ar-5740, ar-8405). The setup and fixtures all use are in fleet_dispatch_run_holds.bash beside it.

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
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  assert_success
  run bash -c "agent-queue list --json --state queued 2>/dev/null | jq -c 'select(.slug == \"fix-hc\") | [.outside_hold, .ready, .hold]'"
  assert_output '["cluster infra: k3s nodes red",null,null]'
  # Held now by this machine's load alone: the outside hold clears and ready starts at the clear.
  stub fleet-shepherd 'exit 0'
  echo "$(( $(nproc) * 2 )).00 1 1 1/1 1" > "$DISPATCH_LOADAVG"
  stub fleet-assess '[ "$1" = --watch-probe ] && exit 1; [ "$1" = --github ] && echo "github: 4000/5000 REST calls left, resets 13:00"; exit 0'
  export DISPATCH_RED_FLOOR=0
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

@test "chain floor: a fleet past its pace target starts the ready urgent and high plan phases up to DISPATCH_CHAIN_FLOOR, the urgent first; a plain --after follow-up waits" {
  project game beta "$SANDBOX/repos/game"
  export ACCT_FLEET_CAP=6 DISPATCH_CHAIN_FLOOR=2 DISPATCH_RED_FLOOR=0 DISPATCH_PER_PASS=3
  fleet_state 8
  chain_phase pc-p1 high
  chain_phase pd-p1 high
  chain_phase pe-p1 urgent
  agent-queue add --project game --slug follow-game --from session --after pc-one "a follow-up" >/dev/null
  # Negative control first: no chain floor, the full fleet starts nothing.
  DISPATCH_CHAIN_FLOOR=0 run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  assert_output --partial 'at 8 live sessions, the pace target is 6, starting nothing'
  assert_not_called 'wt new'
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  assert_success
  assert_output --partial 'pace target: 8 live sessions, the pace target is 6; ready urgent or high plan phases and validate items start on the chain floor (DISPATCH_CHAIN_FLOOR=2)'
  assert_output --partial 'on the chain floor, past the pace target: an urgent or high plan phase or validate item'
  # Two slots, the queue's order: the urgent phase first.
  assert_equal "$(grep -c 'started queue item .* on the chain floor' <<<"$output")" 2
  assert_equal "$(grep -o 'started queue item [a-z0-9-]*' <<<"$output" | head -n 1)" 'started queue item pe-p1'
  [ -n "$(qitem queued follow-game)" ] || fail "a plain --after follow-up started past a full target"
  assert_equal "$(outcome)" WORKED
}

@test "chain floor: a live session the floor started takes a slot, and the floor holds at DISPATCH_CHAIN_FLOOR; a low phase waits" {
  project game beta "$SANDBOX/repos/game"
  export ACCT_FLEET_CAP=6 DISPATCH_CHAIN_FLOOR=1 DISPATCH_RED_FLOOR=0 DISPATCH_PER_PASS=3
  fleet_state 8
  started_item l1 "lab:game-agent-l1" run "area-l1"
  sed -i '/^mode:/a share_door: chain floor' "$AGENT_QUEUE_DIR"/running/*-l1.md
  printf 'game-agent-l1\n' > "$NOTES_FIXTURE/tmux.sessions.lab"
  chain_phase pc-p1 high
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  assert_output --partial 'at 8 live sessions, the pace target is 6, starting nothing'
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
  export ACCT_FLEET_CAP=6 DISPATCH_CHAIN_FLOOR=1 DISPATCH_RED_FLOOR=0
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
  export ACCT_FLEET_CAP=6 DISPATCH_CHAIN_FLOOR=2 DISPATCH_RED_FLOOR=0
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
  export ACCT_FLEET_CAP=6 DISPATCH_CHAIN_FLOOR=2 DISPATCH_RED_FLOOR=0 DISPATCH_PER_PASS=1
  fleet_state 8
  chain_phase pc-p1 high
  chain_phase pd-p1 high
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  assert_equal "$(grep -c 'started queue item .* on the chain floor' <<<"$output")" 1
}

@test "chain floor: a validate item behind its author starts past a full target, a high one with no validate tag waits" {
  project game beta "$SANDBOX/repos/game"
  export ACCT_FLEET_CAP=6 DISPATCH_CHAIN_FLOOR=1 DISPATCH_RED_FLOOR=0
  fleet_state 8
  agent-queue add --project game --slug au --priority high --from session "author" >/dev/null
  agent-queue move au running >/dev/null; agent-queue move au done --status ok >/dev/null
  agent-queue add --project game --slug plain-high --priority high --from session --after au "plain" >/dev/null
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  assert_output --partial 'at 8 live sessions, the pace target is 6, starting nothing'
  agent-queue add --project game --slug validate-au --priority high --tags validate --from auto:validate --after au "check(validate): au" >/dev/null
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  assert_output --partial 'started queue item validate-au on the chain floor'
  [ -n "$(qitem queued plain-high)" ] || fail "a plain high --after follow-up started past a full target"
}

@test "chain floor: the gates hold it: agent-hold stops a chain start past a full target" {
  project game beta "$SANDBOX/repos/game"
  export ACCT_FLEET_CAP=6 DISPATCH_CHAIN_FLOOR=2 DISPATCH_RED_FLOOR=0
  fleet_state 8
  chain_phase pc-p1 high
  stub agent-hold 'echo "held: dispatch since now by test: gate"; exit 1'
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  refute_output --partial 'on the chain floor'
  assert_not_called 'wt new'
}

# 2026-11-05/06: every account over its pace held dispatch for a day, and each floor start
# cleared the only alarm. The hold is what stopped; a floor start goes past it without ending it.
# 2026-11-26/27 (ar-4387): 43 floor starts went past an account hold over 4h and none ended it, so the
# Stopped line counted from the first BLOCKED pass of the night. A hold says passes are stopped: a start ends it.
@test "a floor start ends the hold, the next BLOCKED pass starts a new one, and BLOCKED passes alone keep the first" {
  local d="$HOME/.local/state/agentctl/fleet-dispatch" t0
  two_items
  export DISPATCH_PER_PASS=1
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
  agent-queue add --project game --slug hu --priority urgent "human urgent" >/dev/null
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  assert_output --partial 'started queue item hu on the human floor'
  assert_equal "$(outcome)" WORKED
  [ ! -e "$d/held_since" ] || fail "a floor start left the hold standing"
  run "$REPO_ROOT/.local/bin/fleet-dispatch" stopped
  assert_success
  assert_output ''
  t0=$(date +%s)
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
  export AGENTCTL_NAME=fleet-dispatch DISPATCH_PER_PASS=1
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

# 2026-12-01: starved pool:unity held every game row on the board from 20:41 while the fleet ran under its pace target (the human: block none).
@test "a starved pool on any bind holds no item and no board row: the pass promotes and starts game work" {
  project game beta "$SANDBOX/repos/game"
  agent-queue add --project game --slug fix-game --priority high "fix the game" >/dev/null
  row game human 'fix game crash' "- [ ] fix game crash #high $T"
  verdict game human 'fix game crash' dispatch
  local b
  for b in '' labels off capacity admission; do
    findings "$(finding starved pool:unity '["game"]' "$b")"
    run "$REPO_ROOT/.local/bin/fleet-dispatch" run --dry-run
    assert_output --partial 'would start queue item fix-game'
    refute_output --partial 'starved pool:unity'
  done
  # A pool that names no repos holds nothing either. The pass queues the game row and starts game work.
  export DISPATCH_PER_PASS=1
  findings "$(finding starved pool:unity)"
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  assert_success
  assert_output --partial 'started game-agent-1: game: '
  refute_output --partial 'every board row it holds waits'
  refute_output --partial 'starved pool:unity'
  [ -n "$(agent-queue list --json 2>/dev/null | jq -r 'select(.title | test("fix game crash")) | .slug')" ] || fail "the game row stayed on the board under a starved pool"
  assert_equal "$(outcome)" WORKED
}

# 2026-12-03: no fleet-bench finding holds a start (the human: zero holds like the landing max, ar-7493).
@test "no finding holds an item, an urgent one too: a starved host, a blind reader, a throughput drop, a host overload" {
  project game beta "$SANDBOX/repos/game"
  agent-queue add --project game --slug fix-game --priority high "fix the game" >/dev/null
  agent-queue add --project game --slug urgent-1 --priority urgent "first urgent" >/dev/null
  findings "$(finding starved host)" "$(finding blind merges:unity-core-playground-agent-40-b)" "$(finding throughput-drop game)" '{"rule":"host-overload","scope":"mac-studio"}'
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run --dry-run
  assert_output --partial 'would start queue item urgent-1'
  refute_output --partial 'waits: starved host'
  refute_output --partial 'finding firing'
}

# 2026-11-05: held unity items kept every pass off the board for 7h, so the rows filed to fix the
# hold never started.
@test "every queue item a hold keeps sends the pass on to the board, and an unheld row starts" {
  held_game_app_row
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  assert_success
  assert_output --partial 'cluster for game: fix-game (infra: k3s nodes red'
  assert_output --partial 'queued app: '
  assert_output --partial 'started game-agent-1: app: '
  assert_equal "$(outcome)" WORKED
  [ -n "$(qitem queued fix-game)" ] || fail "the held item stays queued"
}

# 2026-12-01: a finding held game rows on the board while the fleet ran under its pace target (the human: block none).
@test "the fill promotes a row a hold would keep: the hold stops its start, never the queue" {
  project game beta "$SANDBOX/repos/game"
  row game human 'fix game crash' "- [ ] fix game crash #high $T"
  verdict game human 'fix game crash' dispatch
  cluster_red game
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  assert_success
  refute_output --partial 'every board row it holds waits'
  assert_output --partial 'queued game: '
  assert_output --partial '(infra: k3s nodes red'
  assert_not_called 'wt new'
  local slug; slug=$(agent-queue list --json --state queued 2>/dev/null | jq -r 'select(.project == "game") | .slug')
  [ -n "$slug" ] || fail "the row a hold would keep stayed on the board"
  # Negative control: once the cluster clears the item starts.
  stub fleet-shepherd 'true'
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  assert_output --partial "started queue item $slug"
}

# 2026-12-01: held_return sent finding-held board items back to their rows, where the fill kept them (the human: block none).
@test "held_return returns no board item a hold keeps: it stays queued and records the hold as its outside hold" {
  project game beta "$SANDBOX/repos/game"
  row game human 'fix crash on load' "- [ ] fix crash on load #high $T"
  verdict game human 'fix crash on load' dispatch
  row game human 'fix crash on save' "- [ ] fix crash on save #high $T"
  verdict game human 'fix crash on save' dispatch
  DISPATCH_PER_PASS=0 run "$REPO_ROOT/.local/bin/fleet-dispatch" fill
  assert_success
  local old fresh
  old=$(agent-queue list --json --state queued 2>/dev/null | jq -r 'select(.title | test("load")) | .slug')
  fresh=$(agent-queue list --json --state queued 2>/dev/null | jq -r 'select(.title | test("save")) | .slug')
  [ -n "$old" ] && [ -n "$fresh" ] || fail "the fill queued no item for each row"
  sed -i 's/^queued: .*/queued: 2026-01-01T00:00:00Z/' "$(qitem queued "$old")"
  export DISPATCH_STARVED_MIN=60 ACCT_FLEET_CAP=0
  cluster_red game
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  assert_success
  refute_output --partial 'to its board row'
  assert_not_called 'wt new'
  [ -n "$(qitem queued "$old")" ] || fail "the item held past DISPATCH_STARVED_MIN went back to its row"
  [ -n "$(qitem queued "$fresh")" ] || fail "the fresh item left the queue"
  # What stays queued records the hold as its outside hold, so the queued age skips it (ar-4554).
  [ "$(agent-queue list --json --state queued 2>/dev/null | jq -r --arg s "$old" 'select(.slug == $s) | "\(.outside_hold) \(.ready)"')" = "cluster infra: k3s nodes red null" ] || fail "the held item kept its ready behind the hold"
}

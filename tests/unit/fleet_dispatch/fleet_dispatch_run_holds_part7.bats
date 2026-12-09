#!/usr/bin/env bats
# A part of fleet_dispatch_run_holds.bats (see its header), split so each part fits one pool shard, under tests/shard.sh's SHARD_POOL_SECONDS (ar-8486).
# shard-seconds: 166 (main run 48349454627's per-test JUnit times for these tests; tests/shard.sh reads it until main's table lists this file)

load 'fleet_dispatch_run_holds'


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

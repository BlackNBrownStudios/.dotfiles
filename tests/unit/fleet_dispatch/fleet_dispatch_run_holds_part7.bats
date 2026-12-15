#!/usr/bin/env bats
# A part of fleet_dispatch_run_holds.bats (see its header), split so each part fits one pool shard, under tests/shard.sh's SHARD_POOL_SECONDS (ar-8486).
# shard-seconds: 166 (main run 48349454627's per-test JUnit times for these tests; tests/shard.sh reads it until main's table lists this file)

load 'fleet_dispatch_run_holds'


@test "a floor start ends the hold, the next BLOCKED pass starts a new one, and BLOCKED passes alone keep the first" {
  local d="$HOME/.local/state/agentctl/fleet-dispatch" t0 held
  two_items
  acct "main:pace::5 points over its weekly pace (17% used, 7% of its week gone, 5 points of slack)"
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  assert_equal "$(outcome)" BLOCKED
  [ -s "$d/held_since" ] || fail "a BLOCKED pass left no held_since"
  held=$(( $(date +%s) - 13 * 3600 - 30 ))
  echo "$held" > "$d/held_since"
  # Negative control: with no start, a BLOCKED pass keeps the hold's first pass, so it still grows.
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  assert_equal "$(outcome)" BLOCKED
  assert_equal "$(cat "$d/held_since")" "$held"
  # The minute is the pass's own length past 13h00m30s: a CI pass over 30 s read 13h01m (ar-9433, run 49459557516).
  run "$REPO_ROOT/.local/bin/fleet-dispatch" stopped
  assert_failure
  assert_output --regexp '^Dispatch stopped 13h0[0-9]m: no account has room; main is the closest, 5 points over its weekly pace\. Clears when an account is back under its pace\.$'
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

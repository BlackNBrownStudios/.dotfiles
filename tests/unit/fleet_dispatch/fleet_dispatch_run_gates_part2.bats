#!/usr/bin/env bats
# A part of fleet_dispatch_run_gates.bats (see its header), split so each part fits one pool shard, under tests/shard.sh's SHARD_POOL_SECONDS (ar-8486).
# shard-seconds: 198 (main run 48349454627's per-test JUnit times for these tests; tests/shard.sh reads it until main's table lists this file)

load 'common'
load 'fleet_dispatch_run_gates'


@test "run with the requested class at its min_live, or no min_live, promotes no requested row" {
  export DISPATCH_PER_PASS=1 DISPATCH_LOW_WATER=1
  class_floors 2 0
  project game beta "$SANDBOX/repos/game"
  row game human 'the ask' "- [ ] fix(game): the bench is throwable #requested $T"
  verdict game human 'the ask' dispatch S 1 bench
  agent-queue add --project game --slug r1 --tags requested "r1"
  agent-queue add --project game --slug r2 --tags requested "r2"
  agent-queue add --project game --slug r3 --tags requested "r3"
  agent-queue add --project game --slug r4 --tags requested "r4"
  agent-queue add --project game --slug r5 --tags requested "r5"
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  assert_success
  # the pass starts r1, which leaves 4 runnable requested items: the minimum of 2 is met
  refute_output --partial "under its min_live"
  assert_not_called 'judge called'
  [ -z "$(qitem queued gm-1)" ] || fail "the floor read the board with the minimum met"
  class_floors 0 0
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  [ -z "$(qitem queued gm-1)" ] || fail "min_live 0 read the board"
  # negative control: with the minimum over the runnable requested items the next pass promotes the same row
  class_floors 9 0
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  assert_output --regexp 'requested is [0-9]+ under its min_live'
  [ -n "$(qitem queued gm-1)" ] || fail "under the floor the requested row was not promoted"
}


@test "committed rows: over the low water a pass still promotes an agent row whose gates cleared, with no verdict; a pending gate and a plain row do not" {
  # 2026-11-19: ar-2894 (#at/2026-11-18/1800) sat 10h past its time and #after/ rows past their closed
  # row, as no pass over the low water read the board for committed rows.
  export DISPATCH_PER_PASS=1 DISPATCH_LOW_WATER=1
  project game beta "$SANDBOX/repos/game"
  # at/0000 is past at any hour; at/2099-01-01/0000 is ahead at every hour.
  row game agent ga-1 "- [ ] check(game): re-measure at its hour $T #urgent #at/0000 <!-- id:ga-1 -->"
  row game agent ga-2 "- [ ] feat(game): years out $T #at/2099-01-01/0000 <!-- id:ga-2 -->"
  row game agent ga-3 "- [ ] feat(game): no gate at all $T <!-- id:ga-3 -->"
  verdict game agent ga-3 dispatch S 1 bench
  agent-queue add --project game --slug r1 "r1"
  agent-queue add --project game --slug r2 "r2"
  agent-queue add --project game --slug r3 "r3"
  agent-queue add --project game --slug r4 "r4"
  agent-queue add --project game --slug r5 "r5"
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  assert_success
  assert_not_called 'judge called'
  [ -n "$(qitem queued ga-1)" ] || fail "the committed row was not promoted over the low water"
  [ -z "$(qitem queued ga-2)" ] || fail "a row whose gate is still pending was promoted"
  [ -z "$(qitem queued ga-3)" ] || fail "a plain row was promoted over the low water"
}


@test "committed rows: a timed release row the human asked for is promoted with the default registry (ar-7792)" {
  # The release kind is on by default: /release never cuts (release-guard.py; the cut lanes cut), so
  # CD ships an approved release row with no ask. The next test turns the switch off.
  export DISPATCH_PER_PASS=2 DISPATCH_LOW_WATER=1
  project game beta "$SANDBOX/repos/game"
  row game agent ga-1 "- [ ] release(steam): set the beta build live on default $T #urgent #requested #at/2026-01-01/0400 <!-- id:ga-1 -->"
  agent-queue add --project game --slug r1 "r1"
  agent-queue add --project game --slug r2 "r2"
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  assert_success
  agent-queue show ga-1 >/dev/null 2>&1 || fail "a timed release row was not promoted with the default registry"
}


@test "committed rows: a timed row (#requested #at/) of a kind that is off stays on the board; its kind's switch holds it, not the gate" {
  # The release kind is on by default (ar-7792: /release never cuts, the cut lanes do), so the switch is
  # turned off in a sandbox copy. A plain check row with the same gate is the negative control.
  export DISPATCH_PER_PASS=2 DISPATCH_LOW_WATER=1
  jq '.release.enabled = false' "$DISPATCH_KINDS" > "$SANDBOX/kinds.json"; export DISPATCH_KINDS="$SANDBOX/kinds.json"
  project game beta "$SANDBOX/repos/game"
  row game agent ga-1 "- [ ] release(steam): the cut $T #urgent #requested #at/2026-01-01/0400 <!-- id:ga-1 -->"
  row game agent ga-2 "- [ ] check(game): re-measure at its hour $T #urgent #requested #at/2026-01-01/0400 <!-- id:ga-2 -->"
  agent-queue add --project game --slug r1 "r1"
  agent-queue add --project game --slug r2 "r2"
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  assert_success
  ! agent-queue show ga-1 >/dev/null 2>&1 || fail "a timed release row was promoted with its kind off"
  agent-queue show ga-2 >/dev/null 2>&1 || fail "the timed check row (negative control) was not promoted"
}

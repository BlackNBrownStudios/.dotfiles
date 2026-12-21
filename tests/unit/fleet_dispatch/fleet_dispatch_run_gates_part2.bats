#!/usr/bin/env bats
# A part of fleet_dispatch_run_gates.bats (see its header), split so each part fits one pool shard, under tests/shard.sh's SHARD_POOL_SECONDS (ar-8486).
# shard-seconds: 198 (main run 48349454627's per-test JUnit times for these tests; tests/shard.sh reads it until main's table lists this file)

load 'common'
load 'fleet_dispatch_run_gates'


@test "committed rows: a pass promotes an agent row whose gates cleared, with no verdict; a pending gate does not" {
  export ACCT_FLEET_CAP=1
  # 2026-11-19: ar-2894 (#at/2026-11-18/1800) sat 10h past its time and #after/ rows past their closed
  # row, as no pass read the board for committed rows while the queue was deep.
  project game beta "$SANDBOX/repos/game"
  # at/0000 is past at any hour; at/2099-01-01/0000 is ahead at every hour.
  row game agent ga-1 "- [ ] check(game): re-measure at its hour $T #urgent #at/0000 <!-- id:ga-1 -->"
  row game agent ga-2 "- [ ] feat(game): years out $T #at/2099-01-01/0000 <!-- id:ga-2 -->"
  agent-queue add --project game --slug r1 "r1"
  agent-queue add --project game --slug r2 "r2"
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  assert_success
  assert_not_called 'judge called'
  # The promote runs before the queue pass, so the cleared row may already be started: it is an item, queued or running.
  agent-queue show ga-1 >/dev/null 2>&1 || fail "the committed row was not promoted"
  ! agent-queue show ga-2 >/dev/null 2>&1 || fail "a row whose gate is still pending was promoted"
}


@test "committed rows: a timed release row the human asked for is promoted with the default registry (ar-7792)" {
  # The release kind is on by default: /release never cuts (release-guard.py; the cut lanes cut), so
  # CD ships an approved release row with no ask. The next test turns the switch off.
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

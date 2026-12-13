#!/usr/bin/env bats
# A part of fleet_dispatch_run_harness.bats (see its header), split so each part fits one pool shard, under tests/shard.sh's SHARD_POOL_SECONDS (ar-8486).

load 'fleet_dispatch_run_harness'


# ar-3020: a worker was placed only when claude was on it, and every item counted claude as there.
@test "a worker's kit decides: one with no claude takes the codex item it runs and not the claude item; one with no kit takes nothing" {
  route_ready
  acct main:ok
  srcs codex:ok:5
  echo "$(( $(nproc) * 2 )).00 1 1 1/1 1" > "$DISPATCH_LOADAVG"
  # An older fleet-dispatch there has no kit verb: the worker takes nothing, and says why.
  worker '2.0 16 1 50' true '[]' '[codex]' ''
  run "$REPO_ROOT/.local/bin/fleet-dispatch" hosts
  assert_output --partial 'razer-laptop reports no harness it runs'
  # srt and ghwf are no harness: a kit of only those takes nothing either (ar-8572).
  worker '2.0 16 1 50' true '[]' '[codex]' 'srt ghwf'
  run "$REPO_ROOT/.local/bin/fleet-dispatch" hosts
  assert_output --partial 'razer-laptop reports no harness it runs'
  worker '2.0 16 1 50' true '[]' '[codex]' 'codex'
  printf 'harnesses\ncodex\n' >> "$NOTES_FIXTURE/ssh.probe"
  run "$REPO_ROOT/.local/bin/fleet-dispatch" hosts
  assert_output --partial '47 sessions of 1024 MiB; has codex; runs codex'
  # Negative control: route_ready's claude item, fix-menu, is not placed on a worker with no claude.
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  refute_output --partial 'started queue item fix-menu'
  assert_not_called 'wt new'
  [ -n "$(qitem queued fix-menu)" ] || fail "the claude item left the queue: $output"
  # The same pass shape places a codex item there, while the claude item still waits.
  agent-queue add --project game --slug cx-new --agent codex --priority urgent "Fix the menu" >/dev/null
  agent-queue set cx-new model=sol >/dev/null
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  assert_success
  assert_output --partial 'started queue item cx-new on razer-laptop'
  assert_called 'agent-codex run -m gpt-6.1-sol'
  assert_not_called 'claude-acct link'
  [ -n "$(qitem queued fix-menu)" ] || fail "the claude item left the queue: $output"
}


# 2026-12-09: with no Claude account in room and codex in room, passes placed unpinned items on hp-victus, a roomy
# claude-only worker, and route refused codex there 447 times while codex ran none (whats-slowign-down-the-calm-russell P1).
@test "with no account room, an unpinned item whose verdict lists codex is placed here, not on a claude-only worker, and runs on codex" {
  route_ready
  srcs codex:ok:5
  worker '0.5 16 1 50' true '[]' '[]' 'claude srt'
  # The first pick has no verdict to place by: the worker takes it, route refuses codex there and caches the verdict.
  # The pass's next pick places it by that verdict's route, codex, which runs here and not on the worker.
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  assert_success
  assert_output --partial 'codex: placed on razer-laptop, which does not run it'
  assert_output --partial 'started queue item fix-menu on codex (sol), routed by model-lane while no account has room'
  assert_not_called 'wt new --host'
  assert_called 'agent-codex run -m gpt-6.1-sol'
}

# 2026-12-09 to 12-11: host_agent's route read the trainee lane in a subshell per item, so each pick, room_fits and
# unplaced ran `model-lane trainee` (2 s) once an item, and passes on cachyos-x8664-main hit the 30m RuntimeMaxSec (ar-8959).
@test "a pass with a fleet worker reads the trainee lane once, however many queued items its picks walk" {
  route_ready
  srcs codex:ok:5
  worker '0.5 16 1 50' true '[]' '[]' 'claude srt'
  for s in q1 q2 q3 q4; do agent-queue add --project game --slug "$s" "Fix the $s menu" >/dev/null; done
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  assert_success
  n=$(grep -c '^model-lane trainee' "$NOTES_FIXTURE/calls.log" || :)
  [ "$n" = 1 ] || fail "model-lane trainee ran $n times, once is the pass's read: $(grep -c '' "$NOTES_FIXTURE/calls.log") calls"
}

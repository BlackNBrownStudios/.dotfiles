#!/usr/bin/env bats
# A part of fleet_dispatch_run_harness.bats (see its header), split so each part fits one pool shard, under tests/shard.sh's SHARD_POOL_SECONDS (ar-9351).
# shard-seconds: 80 (main run 49034096808's per-test JUnit times for these tests; tests/shard.sh reads it until main's table lists this file)
load 'fleet_dispatch_run_harness'


@test "fleet_harnesses: a codex item starts on a worker whose codex reads ready while this machine is hot; one that resumes a thread here stays here" {
  route_ready
  acct main:ok
  srcs codex:ok:5
  agent-queue move fix-menu done --status ok >/dev/null   # route_ready's claude item would take the worker's one session
  echo "$(( $(nproc) * 2 )).00 1 1 1/1 1" > "$DISPATCH_LOADAVG"
  worker '2.0 16 1 50' true '[]' '[codex]'
  printf 'harnesses\ncodex\n' >> "$NOTES_FIXTURE/ssh.probe"
  # Negative control: its last thread's rollout is in this machine's ~/.codex, so no worker takes it.
  agent-queue add --project game --slug cx-resume --agent codex --priority urgent "Fix the map" >/dev/null
  codex_ran cx-resume 019a-thread
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  refute_output --partial 'started queue item cx-resume on razer-laptop'
  refute_output --partial 'could not start queue item cx-resume'   # host_takers keeps it off; start --host is only the backstop
  assert_equal "$(qfield "$(ls "$AGENT_QUEUE_DIR"/*/*-cx-resume.md)" host)" ''
  agent-queue move cx-resume done --status ok >/dev/null
  agent-queue add --project game --slug cx-new --agent codex --priority urgent "Fix the menu" >/dev/null
  agent-queue set cx-new model=sol >/dev/null
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  assert_success
  assert_output --partial 'started queue item cx-new on razer-laptop'
  assert_called "wt new --host razer-laptop --server lab --detach -c $SANDBOX/repos/game :: "
  assert_called 'agent-codex run -m gpt-6.1-sol'
  assert_not_called 'claude-acct link'
}


# 2026-12-02 to 12-05: razer-laptop held the lease, and agy items had no run, since agy's login is on the workstation alone (ar-7623).
@test "a harness whose login is on another host (claude-acct source-host) never starts here: it waits for a worker that runs it" {
  route_ready
  acct main:ok
  srcs codex:ok:5
  agent-queue move fix-menu done --status ok >/dev/null   # route_ready's claude item would take the worker's one session
  mv "$SANDBOX/bin/claude-acct" "$SANDBOX/bin/claude-acct-room"
  stub claude-acct '[ "$1 ${2:-}" != "source-host codex" ] || { cat "$NOTES_FIXTURE/codex.home" 2>/dev/null; exit 0; }; exec claude-acct-room "$@"'
  echo razer-laptop > "$NOTES_FIXTURE/codex.home"
  worker '2.0 16 1 50' true '[]' '[]'
  agent-queue add --project game --slug cx-away --agent codex --priority urgent "Fix the map" >/dev/null
  agent-queue set cx-away model=sol >/dev/null
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  refute_output --partial 'started queue item cx-away'
  assert_output --partial 'codex spends codex, whose login is on razer-laptop (host= in the claude-acct sources file), and no fleet worker that runs it takes it now'
  [ -n "$(qitem queued cx-away)" ] || fail "the item left the queue with no host that has its login: $output"
  # The worker runs codex: the pass places it there.
  worker '2.0 16 1 50' true '[]' '[codex]'
  printf 'harnesses\ncodex\n' >> "$NOTES_FIXTURE/ssh.probe"
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  assert_success
  assert_output --partial 'started queue item cx-away on razer-laptop'
  # Negative control: a source this machine reads (source-host says nothing) starts here with no worker that runs it.
  agent-queue move cx-away done --status ok >/dev/null
  rm "$NOTES_FIXTURE/codex.home"
  worker '2.0 16 1 50' false '[]' '[]'
  agent-queue add --project game --slug cx-here --agent codex --priority urgent "Fix the menu" >/dev/null
  agent-queue set cx-here model=sol >/dev/null
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  assert_success
  assert_output --partial 'started queue item cx-here'
  refute_output --partial 'started queue item cx-here on razer-laptop'
}

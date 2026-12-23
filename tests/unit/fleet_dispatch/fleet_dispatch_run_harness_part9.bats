#!/usr/bin/env bats
# A part of fleet_dispatch_run_harness.bats (see its header), split so each part fits one pool shard, under tests/shard.sh's SHARD_POOL_SECONDS (ar-8486).
# shard-seconds: 127 (main run 50337005474's per-test JUnit times for these tests; tests/shard.sh reads it until main's table lists this file)

load 'fleet_dispatch_run_harness'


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


# 2026-12-02 to 12-05: razer-laptop held the lease, and agy items had no run, since agy's login is on the workstation alone
# (ar-7623). The holder's row has the harness column every row has: its own kit and harness-ready (ar-11072).
@test "a holder without a harness's login never starts it: it waits for a machine that runs it" {
  route_ready
  acct main:ok
  srcs codex:ok:5
  agent-queue move fix-menu done --status ok >/dev/null   # route_ready's claude item would take the worker's one session
  worker '2.0 16 1 50' true '[]' '[]'
  both_listed '[codex]' '[]' 'codex: not logged in here'
  agent-queue add --project game --slug cx-away --agent codex --priority urgent "Fix the map" >/dev/null
  agent-queue set cx-away model=sol >/dev/null
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  refute_output --partial 'started queue item cx-away'
  assert_output --partial 'this machine does not run codex (its kit and fleet_harnesses, fleet-dispatch hosts), and no fleet worker that runs it takes it now'
  [ -n "$(qitem queued cx-away)" ] || fail "the item left the queue with no host that has its login: $output"
  # The worker runs codex: the pass places it there.
  worker '2.0 16 1 50' true '[]' '[codex]'
  printf 'harnesses\ncodex\n' >> "$NOTES_FIXTURE/ssh.probe"
  both_listed '[codex]' '[codex]' 'codex: not logged in here'
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  assert_success
  assert_output --partial 'started queue item cx-away on razer-laptop'
  # Negative control: the holder's probe reads codex ready and no worker runs it, so it starts here.
  agent-queue move cx-away done --status ok >/dev/null
  worker '2.0 16 1 50' true '[]' '[]'
  both_listed '[codex]' '[]' 'codex'
  agent-queue add --project game --slug cx-here --agent codex --priority urgent "Fix the menu" >/dev/null
  agent-queue set cx-here model=sol >/dev/null
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  assert_success
  assert_output --partial 'started queue item cx-here'
  refute_output --partial 'started queue item cx-here on razer-laptop'
}


# 2026-12-09: ar-8450 ran on hp-victus in kblack0610/asset-library, where the bot fleet-worker has read only; its push was refused and its PRs could not merge (ar-8912).
@test "a repo granting the forge bot read only: no worker takes its item, the tools lease holder does; with write the worker takes it" {
  route_ready
  acct main:ok
  agent-queue move fix-menu done --status ok >/dev/null   # route_ready's claude item would take the worker's one session
  echo "$(( $(nproc) * 2 )).00 1 1 1/1 1" > "$DISPATCH_LOADAVG"
  worker '2.0 16 1 50' true '[]' '[]'
  # game stands for asset-library: its origin is on the fake forge, which answers the bot's grant from fj.grant.
  git -c init.defaultBranch=main init -q "$SANDBOX/repos/game"
  git -C "$SANDBOX/repos/game" remote add origin https://git.example.test/o/game.git
  export SO_CURL=curl-fj SO_FORGEJO_HOSTS=git.example.test
  printf 'sekret-token' > "$RBW_FIXTURE/forgejo_repo_admin"
  stub curl-fj 'url=${*: -1}; printf "%s\n" "$url" >> "$NOTES_FIXTURE/fj.urls"
case "$url" in */repos/o/game/collaborators/fleet-worker/permission) cat "$NOTES_FIXTURE/fj.grant" ;; *) exit 22 ;; esac'
  echo '{"permission": "read"}' > "$NOTES_FIXTURE/fj.grant"
  agent-queue add --project game --slug read-al --priority urgent "Fix the asset import" >/dev/null
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  refute_output --partial 'started queue item read-al on razer-laptop'
  [ -n "$(qitem queued read-al)" ] || fail "the item in a read-only repo left the queue: $output"
  assert_output --partial 'it lands on git.example.test/o/game, where the forge bot fleet-worker has read access only, so only this machine, the tools lease holder, may push there'
  # The pass read the grant once, not once a pick.
  [ "$(grep -c /permission "$NOTES_FIXTURE/fj.urls")" = 1 ] || fail "grant reads: $(cat "$NOTES_FIXTURE/fj.urls")"
  # A hand start on the worker is refused with the same reason.
  run "$REPO_ROOT/.local/bin/fleet-dispatch" start --item read-al --host razer-laptop
  assert_output --partial 'read-al stays queued: it lands on git.example.test/o/game, where the forge bot fleet-worker has read access only'
  # The worker that holds the tools lease takes it.
  export FLEET_LEASE_TOOLS_HOLDER=razer-laptop
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  assert_output --partial 'started queue item read-al on razer-laptop'
  # Negative control: with write, a worker that does not hold the lease takes it.
  agent-queue move read-al done --status ok >/dev/null
  unset FLEET_LEASE_TOOLS_HOLDER
  echo '{"permission": "write"}' > "$NOTES_FIXTURE/fj.grant"
  agent-queue add --project game --slug write-al --priority urgent "Fix the asset export" >/dev/null
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  assert_output --partial 'started queue item write-al on razer-laptop'
  # A grant the forge does not answer holds nothing (fail open), and costs the pass one read.
  agent-queue move write-al done --status ok >/dev/null
  rm "$NOTES_FIXTURE/fj.grant"; : > "$NOTES_FIXTURE/fj.urls"
  agent-queue add --project game --slug unread-al --priority urgent "Fix the asset cache" >/dev/null
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  assert_output --partial 'started queue item unread-al on razer-laptop'
  [ "$(grep -c /permission "$NOTES_FIXTURE/fj.urls")" = 1 ] || fail "grant reads: $(cat "$NOTES_FIXTURE/fj.urls")"
}

@test "a listed holder still starts a harness no worker can run: the launcher in its kit is enough, with no assignment" {
  route_ready
  acct "alt:pace:/home/u/.claude-personal:4 points over its weekly pace"
  srcs reserve:ok:5
  stub claude-lazer 'exit 0'
  agent-queue move fix-menu done --status ok >/dev/null
  worker '2.0 16 1 50' true '[]' '[]'
  both_listed '[]' '[]' 'codex'
  # kit lists claude-lazer only with its key; both_listed's stub stands for this machine's answer after that.
  CLAUDE_LAZER_KEY="$SANDBOX/reserve.key" run "$REPO_ROOT/.local/bin/fleet-dispatch" kit
  assert_output --partial claude-lazer
  CLAUDE_LAZER_KEY="$SANDBOX/no.key" run "$REPO_ROOT/.local/bin/fleet-dispatch" kit
  refute_output --partial claude-lazer
  stub fleet-dispatch "case \$1 in kit) echo claude codex srt claude-lazer ;; harness-ready) echo codex ;; *) exec '$REPO_ROOT/.local/bin/fleet-dispatch' \"\$@\" ;; esac"
  agent-queue add --project game --slug lz-here --agent lazer-reserve --priority urgent "Review the menu" >/dev/null
  agent-queue set lz-here model=sonnet >/dev/null
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  assert_success
  assert_output --partial 'started queue item lz-here'
  refute_output --partial 'started queue item lz-here on razer-laptop'
}

#!/usr/bin/env bats
# A part of fleet_dispatch_run_harness.bats (see its header), split so each part fits one pool shard, under tests/shard.sh's SHARD_POOL_SECONDS (ar-9351).
# shard-seconds: 49 (main run 49034096808's per-test JUnit times for these tests; tests/shard.sh reads it until main's table lists this file)
load 'fleet_dispatch_run_harness'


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

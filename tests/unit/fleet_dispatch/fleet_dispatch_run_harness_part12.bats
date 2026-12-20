#!/usr/bin/env bats
# A part of fleet_dispatch_run_harness.bats (see its header), split so each part fits one pool shard, under tests/shard.sh's SHARD_POOL_SECONDS (ar-8486).
# shard-seconds: 80 (its one test took 30s here, scaled by part10's ratio of CI JUnit to local times; tests/shard.sh reads it until main's table lists this file)

load 'fleet_dispatch_run_harness'


# ar-10376: a pick is placed before it is classified, by host_agent's cached verdict, which a routable item has none of,
# so codex:sol trial picks went to hp-victus (no codex) and route ran them on claude there; codex:sol ran only on the
# picks the workstation took. two_workers: razer-laptop runs claude only and comes first in the roster, hp-victus runs codex.
two_workers() {
  worker '0.5 16 1 50' true '[]' '[]' 'claude codex srt'
  printf 'harnesses\ncodex\n' >> "$NOTES_FIXTURE/ssh.probe"
  cat > "$FLEET_INVENTORY" <<INV
all:
  children:
    desktops:
      hosts:
        state: {}
    laptops:
      hosts:
        razer-laptop: {ansible_host: 192.0.2.26, ansible_user: kb}
        hp-victus: {ansible_host: 192.0.2.27, ansible_user: kb}
    fleet_workers:
      vars:
        fleet_place: true
        fleet_repos:
          - dest: "$SANDBOX/repos/game"
            repo: game
      hosts:
        razer-laptop: {fleet_first: [], fleet_harnesses: []}
        hp-victus: {fleet_first: [], fleet_harnesses: $1}
INV
}

@test "a pick placed on a worker that does not run its fresh verdict's harness moves to one that does, and starts there" {
  route_ready
  acct main:ok
  srcs codex:ok:0   # ranked ahead of claude (main is rank 1), as a source behind its week is
  export LANE_PROMOTED=codex:sol
  # Negative control: no worker runs codex, so the pick stays where it was placed and says why route runs it on claude.
  two_workers '[]'
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  assert_success
  assert_output --partial 'queue item fix-menu stays on razer-laptop: its lane verdict runs it on codex, placed on razer-laptop, which does not run it'
  assert_output --partial 'started queue item fix-menu on razer-laptop'
  assert_not_called 'agent-codex run'
  agent-queue move fix-menu done --status ok >/dev/null
  agent-queue add --project game --slug fix-map "Fix the map" >/dev/null
  # hp-victus runs codex: the pick moves there before units are booked, and runs on codex.
  two_workers '[codex]'
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  assert_success
  assert_output --partial 'queue item fix-map moves from razer-laptop to hp-victus: its lane verdict runs it on codex'
  assert_output --partial 'started queue item fix-map on hp-victus'
  assert_called "wt new --host hp-victus --server lab --detach -c $SANDBOX/repos/game :: "
  assert_called 'agent-codex run -m gpt-6.1-sol'
}

# ar-10741: place_verdict passes harness_source of its harness, empty for claude and claude-cloud, to place_harness_why,
# whose here_src_read wrote "here_src_home[$1]: bad array subscript" to the kick log on every such pick.
@test "place_harness_why: a harness with no source is no login to check, and writes nothing to stderr" {
  run --separate-stderr bash -c 'source "$1/.local/src/fleet-dispatch/lib/hosts.sh"; harness_source() { :; }
    place_harness_why claude ""; echo "rc=$? pwhy=$pwhy"' _ "$REPO_ROOT"
  assert_success
  assert_output 'rc=1 pwhy='
  [ -z "$stderr" ]
}

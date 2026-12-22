#!/usr/bin/env bats
# A part of fleet_dispatch_run_harness.bats (see its header), split so each part fits one pool shard, under tests/shard.sh's SHARD_POOL_SECONDS (ar-8486).
# shard-seconds: 80 (its one test took 30s here, scaled by part10's ratio of CI JUnit to local times; tests/shard.sh reads it until main's table lists this file)

load 'fleet_dispatch_run_harness'


# ar-10376: a pick is placed before it is classified, by host_agent's cached verdict, which a routable item has none of,
# so codex:sol trial picks went to hp-victus (no codex) and route ran them on claude there; codex:sol ran only on the
# picks the workstation took. two_workers: razer-laptop runs claude only and comes first in the roster, hp-victus runs codex.
# state, this machine and the lease holder, is a row too: listed without codex, and `local` so no pick goes to it first.
two_workers() {
  worker '0.5 16 1 50' true '[]' '[]' 'claude codex srt'
  printf 'harnesses\ncodex\n' >> "$NOTES_FIXTURE/ssh.probe"
  cat > "$FLEET_INVENTORY" <<INV
all:
  children:
    desktops:
      hosts:
        state: {ansible_connection: local}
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
        state: {fleet_first: [], fleet_harnesses: []}
INV
}

@test "a pick placed on a worker that does not run its fresh verdict's harness moves to one that does, and starts there" {
  route_ready
  acct main:ok
  srcs codex:ok:0   # ranked ahead of claude (main is rank 1), as a source behind its week is
  export LANE_PROMOTED=codex:sol
  # Negative control: no machine runs codex, so the pick stays where it was placed and says why route runs it on claude.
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

# route_place <cands> <place_host answer> [PLACE_HOST]: route stubbed to allow <cands> ("<harness> <model>" a line),
# this machine (razer-laptop, the lease holder) whose row runs no codex, and one probed worker that place_host names or none.
route_place_case() {
  run --separate-stderr bash -c 'source "$1/.local/src/fleet-dispatch/lib/hosts.sh"
    rp_cands=$(printf "$2"; echo .) rp_at=$3
    route() { ROUTE_CANDS=${rp_cands%.} ROUTE_WHY="claude: no account has room"; }
    declare -A HOST_KIT=([razer-laptop]=claude); machine_why() { :; }
    host_agent() { echo claude; }; resume_thread() { :; }; say() { echo "say: $*"; }
    host_runs() { [ "$2" = claude ]; }; place_host() { [ -n "$rp_at" ] && echo "$rp_at"; }
    declare -A HOST_PROBE=([hp-victus]="0.5 16 1")
    FLEET_HOST=razer-laptop PLACE_HOST=$4
    route_place "{\"slug\":\"fix-menu\"}" ""; echo "rc=$? h=$ROUTE_HARNESS m=$ROUTE_MODEL host=$ROUTE_HOST why=$ROUTE_WHY"' _ "$REPO_ROOT" "$1" "$2" "${3:-}"
}

# ar-11070: route weighs cost alone and route_place places it. A codex verdict picked here, on the lease holder
# with no codex login, moves to a worker that runs codex; before, a cached verdict was routed against here and
# dropped before it could move. ar-10741: a claude start here writes nothing to stderr.
@test "route_place: a harness this machine cannot run moves to a worker that runs it; claude stays here" {
  route_place_case 'codex sol\n' hp-victus
  assert_success
  assert_line 'say: queue item fix-menu moves from razer-laptop to hp-victus: its lane verdict runs it on codex, and this start is here, and this machine does not run it (its kit and fleet_harnesses, fleet-dispatch hosts)'
  assert_line 'rc=0 h=codex m=sol host=hp-victus why=claude: no account has room'
  # No worker has room: it stays, and the miss is named beside route's own refusals.
  route_place_case 'codex sol\n' ''
  assert_line 'rc=1 h= m= host= why=claude: no account has room; codex: this start is here, and this machine does not run it (its kit and fleet_harnesses, fleet-dispatch hosts)'
  # Its first candidate the place runs wins: claude here.
  route_place_case 'claude \ncodex sol\n' hp-victus
  assert_output 'rc=0 h=claude m= host= why=claude: no account has room'
  [ -z "$stderr" ]
  # Placed on a worker that runs claude only: codex moves on, claude stays put.
  route_place_case 'codex sol\nclaude \n' '' state
  assert_line 'say: queue item fix-menu stays on state: its lane verdict runs it on codex, placed on state, which does not run it (its kit and fleet_harnesses, fleet-dispatch hosts), and no machine that runs codex has room'
  assert_line 'rc=0 h=claude m= host=state why=claude: no account has room'
}

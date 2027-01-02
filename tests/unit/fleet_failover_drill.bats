#!/usr/bin/env bats
# fleet-node drill failover (.local/src/fleet/src/node/drill/failover.rs): the holder pins the lease to the
# taker, the taker must hold it and show it works, then the drill pins it back. "node1" is this machine and
# "razer" the taker; the ssh stub runs the taker's commands here with HOME at $RAZER_HOME, and the
# fleet-lease stub's pin sets the holder (none with a `never` file, a pin that never lands) and logs each pin
# to pins.log. Which peers are lease-ready is their lease-ready records in the store (ready_peers).

setup() {
  bats_require_minimum_version 1.5.0
  load '../vendor/bats-support/load'
  load '../vendor/bats-assert/load'
  load '../helpers/sandbox'
  sandbox_init
  FLEET_NODE="$REPO_ROOT/.local/bin/fleet-node"
  unset CLAUDE_CODE_SESSION_ID CLAUDECODE CODEX_THREAD_ID GEMINI_CLI OPENCODE AGENT_QUEUE_ITEM
  export SANDBOX FLEET_HOST=node1 AGENT_STORE_DIR="$HOME/.agent" RAZER_HOME="$SANDBOX/razer-home"
  export FLEET_INVENTORY="$SANDBOX/inventory.yml" HOLDER_FILE="$SANDBOX/holder"
  export DRILL_POLL_S=0 DRILL_LEASE_WAIT_S=3 DRILL_PASS_WAIT_S=3
  printf 'all:\n  children:\n    fleet_workers:\n      hosts:\n        razer:\n          ansible_host: 192.0.2.9\n' >"$FLEET_INVENTORY"
  mkdir -p "$RAZER_HOME/.local/state/agentctl/dispatch"
  echo node1 >"$HOLDER_FILE"
  touch -d '+1 hour' "$RAZER_HOME/.local/state/agentctl/dispatch/hosts.json"
  ready_peers node1 razer

  # The lease: a pin names the holder, so the wait loops see the move.
  cat >"$SANDBOX/bin/fleet-lease" <<'EOF'
#!/usr/bin/env bash
[ "$1" != pin ] || { echo "$2" >>"$SANDBOX/pins.log"; [ -e "$SANDBOX/never" ] || echo "$2" >"$HOLDER_FILE"; }
h=$(cat "$HOLDER_FILE")
case "$1" in
  status) printf '{"me":"x","remotes":[{"remote":"origin","reached":true,"live":true,"holder":"%s"}]}\n' "$h" ;;
  held) [ "$h" = razer ] ;;
  renew) ;;
esac
EOF
  # The ssh stub: the last two arguments are the remote env prefix and the quoted command.
  cat >"$SANDBOX/bin/ssh" <<'EOF'
#!/usr/bin/env bash
n=$#; prefix=${@:n-1:1}; cmd=${@:n:1}
exec env -u AGENT_STORE_DIR HOME="$RAZER_HOME" sh -c "$prefix $cmd"
EOF
  # Who runs the drill: $WHO is the exit of `settings agent-session` (1 the human's own run), which a CI container
  # cannot show; empty, the real verb answers. A faked caller through the real verb: .local/src/kblab/tests/lease_human.rs.
  export WHO=1
  printf '#!/bin/sh\n[ "$1 $2" != "settings agent-session" ] || [ -z "$WHO" ] || exit "$WHO"\nexec "%s" "$@"\n' "$REPO_ROOT/.local/bin/agent-core" >"$SANDBOX/bin/agent-core"
  printf '#!/bin/sh\nexit 1\n' >"$SANDBOX/bin/pgrep"
  printf '#!/bin/sh\necho 192.0.2.9\n' >"$SANDBOX/bin/kubectl"
  printf '#!/bin/sh\nprintf "2: eth0    inet 10.0.0.1/24 brd 10.0.0.255 scope global eth0\\n3: wlan0    inet 192.0.2.9/24 scope global wlan0\\n"\n' >"$SANDBOX/bin/ip"
  printf '#!/bin/sh\necho "$*" >>"%s/notify.log"\n' "$SANDBOX" >"$SANDBOX/bin/agent-notify"
  chmod +x "$SANDBOX/bin/"{agent-core,fleet-lease,ssh,pgrep,kubectl,ip,agent-notify}
}

# ready_peers <host>... -> exactly these machines publish a fresh lease-ready record, as `fleet-node publish` writes it.
ready_peers() {
  local h
  rm -rf "$AGENT_STORE_DIR/lease-ready" && mkdir -p "$AGENT_STORE_DIR/lease-ready"
  for h in "$@"; do
    jq -cn --arg h "$h" --argjson at "$(date +%s)" '{host: $h, at: $at, candidate: true, ready: true, needs: []}' >"$AGENT_STORE_DIR/lease-ready/$h"
  done
}

drill() { "$FLEET_NODE" drill failover "$@"; }

@test "both failovers hold: the taker takes the lease, shows it works, and hands it back" {
  run drill
  assert_success
  assert_line --partial 'PASS: preconditions: node1 holds the lease, razer is lease-ready'
  assert_line --partial 'PASS: razer holds the lease after'
  assert_line "PASS: razer's gate agrees"
  assert_line 'PASS: a dispatch pass ran on razer'
  assert_line 'PASS: the agents Endpoints name razer (192.0.2.9)'
  assert_line --partial 'PASS: node1 holds the lease again'
  assert_line --partial 'DONE:'
  run cat "$SANDBOX/notify.log"
  assert_output --partial 'Test page from razer'
  # Two pins, there and back, and node1 holds the lease.
  assert_equal "$(cat "$SANDBOX/pins.log")" $'razer\nnode1'
  assert_equal "$(cat "$HOLDER_FILE")" node1
  # The run's lines land in the drills store, so a session can read that the drill passed (ar-12667).
  ev=$(ls "$AGENT_STORE_DIR"/drills/fleet-failover-node1-*.txt)
  run grep -c 'PASS: ' "$ev"
  assert_output 7
  grep -q 'DONE: both moves held' "$ev"
}

@test "an agent session, or a caller nothing shows, is refused before any pin" {
  WHO="" CLAUDECODE=1 run drill
  assert_failure 1
  assert_output --partial 'this is an agent session (CLAUDECODE=1), and only the human moves the lease'
  [ ! -e "$SANDBOX/pins.log" ]
  # The key the refusal names is a human-only key, so agent-ask post files the ask for the drill (ar-10100).
  assert_output --partial 'capability: fleet-lease-pin'
  . "$REPO_ROOT/.local/lib/capabilities.sh"
  grep -qx fleet-lease-pin <<<"$(capability_keys "$REPO_ROOT/.local/src/docs/capabilities.md")"
  WHO=3 run drill
  assert_failure 1
  assert_output --partial 'the process tree does not show who runs this, and only the human moves the lease'
  [ ! -e "$SANDBOX/pins.log" ]
  # A verb that cannot answer (no agent-core on PATH) is no proof of a hand run: refused the same way.
  mkdir -p "$SANDBOX/noagent"; printf '#!/bin/sh\nexit 127\n' >"$SANDBOX/noagent/agent-core"; chmod +x "$SANDBOX/noagent/agent-core"
  PATH="$SANDBOX/noagent:$PATH" run drill
  assert_failure 1
  assert_output --partial 'cannot tell whether this is an agent session'
  [ ! -e "$SANDBOX/pins.log" ]
}

@test "--dry-run checks the preconditions and pins nothing" {
  run drill --dry-run
  assert_success
  assert_line --partial 'PASS: preconditions'
  [ ! -e "$SANDBOX/pins.log" ]
  [ ! -e "$SANDBOX/notify.log" ]
  [ ! -d "$AGENT_STORE_DIR/drills" ]
}

@test "it refuses on a machine that does not hold the lease" {
  echo razer >"$HOLDER_FILE"
  run drill
  assert_failure 1
  assert_output --partial 'does not hold the lease: run the drill on the holder (razer)'
}

@test "it refuses a taker that is not lease-ready" {
  ready_peers node1
  run drill --taker razer
  assert_failure 1
  assert_output --partial 'razer is not lease-ready'
  [ ! -e "$SANDBOX/pins.log" ]
}

@test "it refuses a taker outside the fleet roster" {
  ready_peers node1 asus
  run drill --taker asus
  assert_failure 1
  assert_output --partial 'asus is not in the fleet roster'
}

@test "it refuses while an agent-land is running" {
  printf '#!/bin/sh\nexit 0\n' >"$SANDBOX/bin/pgrep"
  run drill
  assert_failure 1
  assert_output --partial 'an agent-land is running'
}

@test "a taker that never takes the lease fails the drill, and the drill pins the lease back" {
  touch "$SANDBOX/never"
  run drill
  assert_failure 1
  assert_output --partial 'FAIL: razer did not take the lease within 3s'
  assert_equal "$(cat "$SANDBOX/pins.log")" $'razer\nnode1'
}

@test "a taker with no dispatch pass since the pin fails the drill" {
  touch -d '-1 hour' "$RAZER_HOME/.local/state/agentctl/dispatch/hosts.json"
  run drill
  assert_failure 1
  assert_output --partial 'FAIL: no dispatch pass ran on razer'
  assert_equal "$(cat "$HOLDER_FILE")" node1
}

@test "Endpoints that name another machine fail the drill" {
  printf '#!/bin/sh\necho 192.0.2.77\n' >"$SANDBOX/bin/kubectl"
  run drill
  assert_failure 1
  assert_output --partial "FAIL: the agents Endpoints name '192.0.2.77'"
}

@test "Endpoints that still list the old holder's address beside the taker's fail the drill" {
  printf '#!/bin/sh\necho "192.0.2.9 192.0.2.77"\n' >"$SANDBOX/bin/kubectl"
  run drill
  assert_failure 1
  assert_output --partial "FAIL: the agents Endpoints name '192.0.2.9 192.0.2.77'"
}

@test "Endpoints that list the taker on two addresses pass" {
  printf '#!/bin/sh\necho "10.0.0.1 192.0.2.9"\n' >"$SANDBOX/bin/kubectl"
  run drill
  assert_success
}

#!/usr/bin/env bats
# tailnet-key-expiry: a tailnet node key that expired or expires soon is red, read from
# `tailscale status --json`. tailscale is a stub that prints $FIX/status.json, and "now" is pinned
# by TAILNET_KEY_EXPIRY_NOW, so every case (soon, expired, offline, no expiry, logged out) is fixed.
# The all-healthy case is the negative control: nothing may fire when every key is far off.

NOW=1797000000

setup() {
  load '../vendor/bats-support/load'
  load '../vendor/bats-assert/load'
  ROOT="$(cd "$BATS_TEST_DIRNAME/../.." && pwd)"
  TKE="$ROOT/.local/bin/tailnet-key-expiry"
  FIX="$BATS_TEST_TMPDIR/fix"; BIN="$BATS_TEST_TMPDIR/bin"
  mkdir -p "$FIX" "$BIN"
  printf '%s\n' '#!/bin/bash' '[ -e "$FIX/status.json" ] || exit 1' 'cat "$FIX/status.json"' > "$BIN/tailscale"
  chmod +x "$BIN/tailscale"
  export FIX PATH="$BIN:$PATH" TAILNET_KEY_EXPIRY_NOW=$NOW
}

# iso <seconds from NOW> -- the RFC 3339 time tailscale prints, with its fractional LastSeen form.
iso() { date -u -d "@$((NOW + $1))" +%Y-%m-%dT%H:%M:%S.1Z; }
FAR=$((90 * 86400))

# status <backend state> <peer json>... -- this node (expiry FAR off, online) plus the peers given.
status() {
  local state=$1; shift
  jq -n --arg state "$state" --arg exp "$(iso $FAR)" '{BackendState: $state,
    Self: {HostName: "home", Online: true, LastSeen: "0001-01-01T00:00:00Z", KeyExpiry: $exp},
    Peer: ($ARGS.positional | map(fromjson) | to_entries | map({key: "p\(.key)", value: .value}) | from_entries)}' \
    --args "$@" > "$FIX/status.json"
}

# peer <name> <online> <lastseen offset or ""> <expiry offset or ""> [expired]
peer() {
  local seen exp
  seen=$([ -n "$3" ] && iso "$3" || echo "0001-01-01T00:00:00Z")
  exp=$([ -n "$4" ] && iso "$4")
  jq -nc --arg n "$1" --argjson on "$2" --arg seen "$seen" --arg exp "$exp" --arg x "${5:-}" \
    '{HostName: $n, Online: $on, LastSeen: $seen} + (if $exp == "" then {} else {KeyExpiry: $exp} end)
     + (if $x == "" then {} else {Expired: true} end)'
}

@test "every key far off is green" {
  status Running "$(peer box true "" $FAR)" "$(peer phone false -3600 $FAR)"
  run "$TKE"
  assert_success
  assert_output --partial "none expired or expiring within 14 days"
}

@test "a key expiring inside the window is red with its days left" {
  status Running "$(peer box true "" $((10 * 86400 + 60)))"
  run "$TKE"
  assert_failure 1
  assert_line --partial "box: node key expires"
  assert_line --partial "in 10 days"
  assert_line --partial "fix: sign each node in again"
}

@test "--days widens the window" {
  status Running "$(peer box true "" $((20 * 86400)))"
  run "$TKE"
  assert_success
  run "$TKE" --days 30
  assert_failure 1
  assert_line --partial "box: node key expires"
}

@test "a peer tailscale marks Expired is red even while it reads online" {
  status Running "$(peer workstation true "" -60 expired)"
  run "$TKE"
  assert_failure 1
  assert_line --partial "workstation: node key expired"
}

@test "an offline node whose key expired a month ago stays red" {
  status Running "$(peer workstation false $((-30 * 86400 - 600)) $((-30 * 86400)))"
  run "$TKE"
  assert_failure 1
  assert_line --partial "workstation: node key expired"
}

@test "a node offline for a week is still read when its key is due" {
  status Running "$(peer laptop false $((-8 * 86400)) $((5 * 86400 + 60)))"
  run "$TKE"
  assert_failure 1
  assert_line --partial "laptop: node key expires"
  assert_line --partial "in 5 days"
}

@test "a node with key expiry turned off is skipped" {
  status Running "$(peer server true "" "")"
  run "$TKE"
  assert_success
}

@test "this machine logged out of the tailnet is red" {
  status NeedsLogin
  run "$TKE"
  assert_failure 1
  assert_line --partial "this machine is NeedsLogin on the tailnet"
}

@test "no status from tailscale reads as unreadable" {
  run "$TKE"
  assert_failure 1
  assert_output --partial "unreadable: tailscale status --json gave no BackendState"
}

@test "a non-numeric window is a usage error" {
  run "$TKE" --days soon
  assert_failure 2
}

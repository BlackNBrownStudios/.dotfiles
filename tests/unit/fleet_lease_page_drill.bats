#!/usr/bin/env bats
# fleet-node drill lease-page (.local/src/fleet/src/node/drill/lease_page.rs): a scratch holder takes a scratch pinned lease and stops, this machine's renews must
# page urgent within the budget, and the holder's next renew must clear it. The fleet-lease stub logs each
# call's lease env to calls.log, holds the lease once the holder renews, pages on this machine's renew number
# $PAGE_AT (a ledger line too, unless no-ledger), and clears once the holder has renewed again (unless
# no-clear). The agent-notify stub logs its calls and lists the ledger. The page logic itself is fleet_lease.bats'.

setup() {
  bats_require_minimum_version 1.5.0
  load '../vendor/bats-support/load'
  load '../vendor/bats-assert/load'
  load '../helpers/sandbox'
  sandbox_init
  FLEET_NODE="$REPO_ROOT/.local/bin/fleet-node"
  export SANDBOX FLEET_HOST=node1 AGENT_STORE_DIR="$HOME/.agent" PAGE_AT=2
  export DRILL_RENEW_S=0 DRILL_MAX_RENEWS=3
  mkdir -p "$AGENT_STORE_DIR/.sync" && echo joined >"$AGENT_STORE_DIR/.sync/peer"
  export STORE_SYNC_CONF="$SANDBOX/store.env"
  echo 'STORE_PRIMARY_URL="ssh://forge.invalid/store.git"' >"$STORE_SYNC_CONF"
  export FLEET_LEASE_BIN="$SANDBOX/bin/fleet-lease" FLEET_LEASE_NOTIFY="$SANDBOX/bin/agent-notify"
  cat >"$FLEET_LEASE_BIN" <<'EOF'
#!/usr/bin/env bash
echo "$FLEET_HOST $1 names=$FLEET_LEASE_NAMES pinned=$FLEET_LEASE_PINNED tools=$FLEET_LEASE_TOOLS_TEXTFILES store=$AGENT_STORE_DIR" >>"$SANDBOX/calls.log"
if [ "$FLEET_HOST" = drill-holder ]; then
  case "$1" in
    renew) [ -e "$SANDBOX/no-take" ] || { [ -e "$SANDBOX/taken" ] && touch "$SANDBOX/back"; touch "$SANDBOX/taken"; } ;;
    status) h=null; [ ! -e "$SANDBOX/taken" ] || h='"drill-holder"'
            printf '{"lease":"%s","remotes":[{"remote":"origin","reached":true,"holder":%s,"expires":%s}]}\n' "$4" "$h" "$(( $(date +%s) + 300 ))" ;;
  esac
  exit 0
fi
n=$(( $(cat "$SANDBOX/renews" 2>/dev/null || echo 0) + 1 )); echo "$n" >"$SANDBOX/renews"
if [ -e "$SANDBOX/back" ]; then
  [ -e "$SANDBOX/no-clear" ] || echo "fleet-lease: cleared the holder-down page: drill-holder holds the drill lease again"
elif [ "$n" = "$PAGE_AT" ]; then
  echo "fleet-lease: paged urgent: drill-holder stopped renewing the pinned drill lease (lapsed at 08:19)"
  [ -e "$SANDBOX/no-ledger" ] || printf '%s\turgent\tFleet lease holder down: drill-holder\tbody\n' "$(date -Is)" >>"$SANDBOX/ledger"
fi
EOF
  cat >"$FLEET_LEASE_NOTIFY" <<'EOF'
#!/usr/bin/env bash
[ "$1" != list ] || { cat "$SANDBOX/ledger" 2>/dev/null; exit 0; }
echo "$*" >>"$SANDBOX/notify.log"
EOF
  chmod +x "$FLEET_LEASE_BIN" "$FLEET_LEASE_NOTIFY"
}

drill() { "$FLEET_NODE" drill lease-page "$@"; }

@test "the holder stops, this machine pages urgent within the budget, and the holder's return clears it" {
  run drill
  assert_success
  assert_line --partial 'PASS: drill-holder holds the drill lease until'
  assert_line --regexp '^PASS: node1 paged urgent [0-9]+ s after drill-holder.s last renew \(budget 420 s\)'
  assert_line 'PASS: drill-holder renewed and node1'"'"'s next renew cleared the page (fleet-lease-lapsed:drill)'
  assert_line --partial 'DONE:'
  # The heads-up goes out before anything renews, and its card is cleared at the end.
  run head -n 1 "$SANDBOX/notify.log"
  assert_output --regexp '^-p high -d fleet-lease-drill:drill -t Drill: an urgent lease page follows'
  assert_equal "$(tail -n 1 "$SANDBOX/notify.log")" "clear -d fleet-lease-drill:drill"
  # Every run names only the scratch lease and no real textfile; the holder runs from a scratch store,
  # removed afterwards, and this machine from its own.
  run grep -c 'names=drill pinned=drill tools=fleet-lease-page-drill.none ' "$SANDBOX/calls.log"
  assert_output "$(wc -l <"$SANDBOX/calls.log")"
  scratch=$(sed -n 's/^drill-holder renew .*store=//p' "$SANDBOX/calls.log" | awk 'NR<=1')
  [ -n "$scratch" ] && [ "$scratch" != "$AGENT_STORE_DIR" ] || fail "the holder ran from the real store: $scratch"
  [ ! -e "$scratch" ] || fail "the scratch store $scratch was left behind"
  assert_equal "$(grep -c "^node1 renew .*store=$AGENT_STORE_DIR\$" "$SANDBOX/calls.log")" 3
}

@test "no page within the renews the budget allows fails the drill" {
  export PAGE_AT=99
  run drill
  assert_failure
  assert_line --partial 'FAIL: no page after 3 renews'
  # Negative control: the same run paging on the last renew passes.
  rm -f "$SANDBOX/taken" "$SANDBOX/back" "$SANDBOX/renews"
  export PAGE_AT=3
  run drill
  assert_success
}

@test "a page fleet-lease reports that agent-notify's ledger lacks fails the drill, and its clear still runs" {
  touch "$SANDBOX/no-ledger"
  run drill
  assert_failure
  assert_line --partial "FAIL: fleet-lease said it paged, but agent-notify's ledger has no urgent"
  # The exit runs the real clear path: the holder renews and this machine renews once more.
  assert_equal "$(tail -n 2 "$SANDBOX/calls.log" | cut -d' ' -f1-2 | tr '\n' ' ')" "drill-holder renew node1 renew "
}

@test "a holder's return that the next renew does not clear fails the drill" {
  touch "$SANDBOX/no-clear"
  run drill
  assert_failure
  assert_line --partial 'FAIL: drill-holder renewed, but the next renew did not clear the page'
}

@test "a holder that never takes the lease fails before this machine renews" {
  touch "$SANDBOX/no-take"
  run drill
  assert_failure
  assert_line --partial 'FAIL: drill-holder did not take the drill lease'
  run grep -c '^node1 renew' "$SANDBOX/calls.log"
  assert_output 0
}

@test "it refuses the real leases and a machine that is not a peer, paging nothing" {
  for l in fleet tools; do
    run drill --lease "$l"
    assert_failure
    assert_line "FAIL: the drill never touches the $l lease: name a scratch one"
  done
  # A store.env with no remote: the scratch holder could never reach the store.
  : >"$STORE_SYNC_CONF"
  run drill
  assert_failure
  assert_line --partial 'names no store remote'
  rm "$AGENT_STORE_DIR/.sync/peer"
  run drill
  assert_failure
  assert_line --partial 'is not a peer clone of the store'
  # A --lease with no name is a usage error, never a loop.
  run timeout 5 "$FLEET_NODE" drill lease-page --lease
  assert_failure 2
  [ ! -e "$SANDBOX/notify.log" ] || fail "paged on a refusal: $(cat "$SANDBOX/notify.log")"
  [ ! -e "$SANDBOX/calls.log" ] || fail "renewed on a refusal: $(cat "$SANDBOX/calls.log")"
}

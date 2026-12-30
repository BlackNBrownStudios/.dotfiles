#!/usr/bin/env bats
# termux-lease: the phone's view of the fleet lease and its emergency pin, through the first fleet
# machine ssh reaches (plan pasted-content-id-6936-still-missing-golden-lecun, P3; ar-9872).

setup() {
  load '../vendor/bats-support/load'
  load '../vendor/bats-assert/load'
  ROOT="$(cd "$BATS_TEST_DIRNAME/../.." && pwd)"
  STUB="$BATS_TEST_TMPDIR/bin"
  mkdir -p "$STUB"
  # ssh <opts...> <host> <command>: a host in UNREACHABLE exits 255 as ssh does; any other logs
  # "host|command" and answers as fleet-lease would.
  cat > "$STUB/ssh" <<'SH'
#!/usr/bin/env bash
while [ "$1" = -o ]; do shift 2; done
host=$1 cmd=$2
for u in $UNREACHABLE; do [ "$u" != "$host" ] || { echo "ssh: connect to host $host: timed out" >&2; exit 255; }; done
printf '%s|%s\n' "$host" "$cmd" >> "$SSH_LOG"
case "$cmd" in
  *" status") echo "origin: razer-laptop holds it until 12:00 (asked $host)" ;;
  *" homes") printf 'razer-laptop\ncachyos-x8664-main\n' ;;
  *" pin "*) [ "${PIN_RC:-0}" = 0 ] || { echo "fleet-lease: refused" >&2; exit "$PIN_RC"; }
    echo "fleet-lease: pinned the fleet lease to ${cmd##* }" ;;
esac
exit "${FLEET_LEASE_RC:-0}"
SH
  chmod +x "$STUB/ssh"
  export PATH="$STUB:$PATH" SSH_LOG="$BATS_TEST_TMPDIR/ssh.log" UNREACHABLE="" \
    TERMUX_LEASE_HOSTS_FILE="$BATS_TEST_TMPDIR/hosts" TERMUX_SHORTCUTS_DIR="$BATS_TEST_TMPDIR/shortcuts"
  unset TERMUX_LEASE_HOSTS
  printf '# first that answers\nworkstation\nrazer\n' > "$TERMUX_LEASE_HOSTS_FILE"
}

lease() { run bash "$ROOT/.local/bin/termux-lease" "$@"; }

@test "status asks the first host that answers and says which" {
  UNREACHABLE=workstation lease status
  assert_success
  assert_output --partial "via razer:"
  assert_output --partial "asked razer"
  run cat "$SSH_LOG"
  assert_output 'razer|PATH="$HOME/.local/bin:$PATH" timeout 120 fleet-lease status'
}

@test "status with no host answering fails and names each" {
  UNREACHABLE="workstation razer" lease status
  assert_failure
  assert_output --partial "no host answered (workstation razer)"
}

@test "a host that answers with a failure is reported, not skipped" {
  FLEET_LEASE_RC=2 lease status
  assert_failure 2
  assert_output --partial "via workstation:"
  run grep -c '^razer|' "$SSH_LOG"
  assert_output 0
}

@test "every ssh drops a dead connection and the remote run is capped" {
  run grep -c 'ServerAliveInterval=6 -o ServerAliveCountMax=2' "$ROOT/.local/lib/termux-hosts.sh"
  assert_output 1
  lease status
  run grep -c 'timeout 120 fleet-lease' "$SSH_LOG"
  assert_output 1
}

@test "with no host list it says how to make one" {
  rm "$TERMUX_LEASE_HOSTS_FILE"
  lease status
  assert_failure
  assert_output --partial "install"
}

@test "pin picks a home from the list and pins it after a yes" {
  run bash -c "printf '2\ny\n' | bash '$ROOT/.local/bin/termux-lease' pin"
  assert_success
  assert_output --partial "2) cachyos-x8664-main"
  assert_output --partial "pinned the fleet lease to cachyos-x8664-main"
  run grep -c 'timeout 120 fleet-lease pin cachyos-x8664-main$' "$SSH_LOG"
  assert_output 1
}

@test "pin pins nothing without a yes" {
  run bash -c "printf '1\nn\n' | bash '$ROOT/.local/bin/termux-lease' pin"
  assert_success
  assert_output --partial "nothing pinned"
  run grep -c ' pin ' "$SSH_LOG"
  assert_output 0
}

@test "pin refuses a typed name a remote shell would read" {
  run bash -c "printf 'o\nrazer;reboot\ny\n' | bash '$ROOT/.local/bin/termux-lease' pin"
  assert_failure
  assert_output --partial "not a host name"
  run grep -c ' pin ' "$SSH_LOG"
  assert_output 0
}

@test "pin fails when fleet-lease pin refuses, and says so" {
  run bash -c "printf '1\ny\n' | PIN_RC=1 bash '$ROOT/.local/bin/termux-lease' pin"
  assert_failure
  assert_output --partial "fleet-lease: refused"
  assert_output --partial "fleet-lease pin razer-laptop exited 1 on workstation"
}

@test "install writes two shortcuts that run this script, and the host list" {
  rm "$TERMUX_LEASE_HOSTS_FILE"
  TERMUX_LEASE_HOSTS="ws  razer" lease install
  assert_success
  for name in status pin; do
    [ -x "$TERMUX_SHORTCUTS_DIR/lease-$name" ]
    run tail -n1 "$TERMUX_SHORTCUTS_DIR/lease-$name"
    assert_output "exec \"$(readlink -f "$ROOT/.local/bin/termux-lease")\" $name"
  done
  run cat "$TERMUX_LEASE_HOSTS_FILE"
  assert_output $'ws\nrazer'
}

@test "install keeps the saved host list when given none" {
  run bash "$ROOT/.local/bin/termux-lease" install </dev/null
  assert_success
  run cat "$TERMUX_LEASE_HOSTS_FILE"
  assert_output $'workstation\nrazer'
}

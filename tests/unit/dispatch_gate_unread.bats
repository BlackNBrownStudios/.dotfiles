#!/usr/bin/env bats
# fleet-dispatch's gate reads are store ops: one that fails holds the start instead of reading as open (ar-11231).
# shard-seconds: 2 (estimated: one bash shell, no sandbox)

setup() {
  load '../vendor/bats-support/load'
  load '../vendor/bats-assert/load'
  load '../helpers/sandbox'
  sandbox_init basic
}

# New bash over an old release binary: the op is unknown, so it exits 64 and prints nothing.
@test "a failed store read holds a start: the hold, load, lease and gateway gates each say so" {
  run bash -c '. "$1/.local/src/fleet-dispatch/lib/pace.sh"
    dispatch_store() { return 64; }
    record_read() { :; }; bot_read_item() { return 1; }; cluster_words() { echo "the cluster is red"; }
    DISPATCH_START_LOAD=0 DISPATCH_CPUS_ALLOWED="" DISPATCH_CPU_SAMPLES=""
    echo "gate: $(gate)"
    echo "load: $(load_why)"
    echo "machine: $(machine_why)"
    echo "lease: $(lease_why "{}" "")"
    load_gateway_down; echo "gateway: $GATEWAY_DOWN"
    dispatch_store() { [ "$1" = hold-why ]; }
    acct_room() { :; }; machine_here_why() { :; }; shared_read() { :; }
    echo "gate: $(gate)"' _ "$REPO_ROOT"
  assert_success
  assert_line "gate: held: store hold-why failed, so this gate cannot be read"
  assert_line "load: held: store load-why failed, so this gate cannot be read"
  assert_line "machine: held: store machine-why failed, so this gate cannot be read"
  assert_line "lease: held: store lease-why failed, so this gate cannot be read"
  assert_line "gateway: the cluster is red, and held: store gateway-why failed, so this gate cannot be read"
  assert_line "gate: held: store gate-why failed, so this gate cannot be read"
}

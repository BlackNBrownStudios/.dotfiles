#!/usr/bin/env bats
# agentctl runs only its own subcommands: the action table's rows run as `kblab <noun> <verb>`
# (the kblab crate, whose tree test checks each leaf), so a word agentctl does not own dies
# naming kblab instead of falling through to a second CLI (ar-10172).

setup() {
  load '../vendor/bats-support/load'
  load '../vendor/bats-assert/load'
  load '../helpers/sandbox'
  sandbox_init basic
}

@test "a word agentctl does not own is an unknown subcommand that names kblab" {
  run "$AGENTCTL_BIN" intake
  assert_failure
  assert_output --partial 'unknown subcommand: intake'
  assert_output --partial 'kblab <noun> <verb>'
}

@test "a row word with a kblab on PATH still does not fall through" {
  printf '#!/usr/bin/env bash\necho ran-kblab\n' > "$SANDBOX/bin/kblab"
  chmod +x "$SANDBOX/bin/kblab"
  run "$AGENTCTL_BIN" park 'target=lab/x:1' --yes
  assert_failure
  refute_output --partial 'ran-kblab'
}

@test "help succeeds, points at kblab and lists no action rows" {
  run "$AGENTCTL_BIN" help
  assert_success
  assert_output --partial 'kblab runner <verb>'
  refute_output --partial 'agentctl <action>'
}

#!/usr/bin/env bats
# forge-pr.sh: the Forgejo API call under so_forgejo_pr, so_branch_prs and fleet-dispatch's grant read.
# shard-seconds: 2

setup() {
  load '../vendor/bats-support/load'
  load '../vendor/bats-assert/load'
  load '../helpers/sandbox'
  sandbox_init basic
  source "$REPO_ROOT/.local/lib/forge-pr.sh"
  # A token past the 64 KiB pipe buffer: the header write still blocks when a reader exits without
  # reading stdin, so it always meets a closed pipe, however the two processes are scheduled.
  SO_FORGEJO_TOKEN=$(head -c 70000 /dev/zero | tr '\0' t)
  SO_FORGEJO_GATE_WAIT=0
}

# fake_curl <rc> <body> [read]: a curl that prints <body> and exits <rc>; it reads the -K - config
# from stdin, as real curl does at startup, only when told to.
fake_curl() {
  SO_CURL="$BATS_TEST_TMPDIR/curl"
  printf '#!/usr/bin/env bash\n%sprintf %%s %q\nexit %d\n' "${3:+cat >/dev/null; }" "$2" "$1" >"$SO_CURL"
  chmod +x "$SO_CURL"
}

# ar-9824: fleet_dispatch_run_harness_part3's stub curl never read stdin. Under fleet-dispatch's
# pipefail, a header printf that lost the race to the stub's exit died of SIGPIPE, the pipeline read
# 141, and the forge bot's read grant was recorded as unread, so a hand start was let through.
@test "so_forgejo_get: under pipefail, a reader that exits without reading stdin still gives its own rc and body" {
  set -o pipefail
  fake_curl 0 '{"permission": "read"}'
  run so_forgejo_get git.example.test/o/game collaborators/fleet-worker/permission
  assert_success
  assert_output '{"permission": "read"}'
  # NEGATIVE CONTROL: the reader's own failure is still the call's, body and all.
  fake_curl 22 '{"message": "user does not exist"}'
  run so_forgejo_get git.example.test/o/game collaborators/fleet-worker/permission
  assert_failure 22
  assert_output '{"message": "user does not exist"}'
  # A reader that drains the config, as real curl does, is unchanged.
  fake_curl 0 '{"permission": "write"}' read
  run so_forgejo_get git.example.test/o/game collaborators/fleet-worker/permission
  assert_success
  assert_output '{"permission": "write"}'
}

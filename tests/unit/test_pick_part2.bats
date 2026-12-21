#!/usr/bin/env bats
# A part of test_pick.bats (see its header), split off so no part of it nears the 175 s per-file ceiling (ar-9431).
# shard-seconds: 60 (main run 50171901202's per-test JUnit time of the moved test; tests/shard.sh reads it until main's table lists this file)

setup() {
  load '../vendor/bats-support/load'
  load '../vendor/bats-assert/load'
  REPO_ROOT="$(cd "$BATS_TEST_DIRNAME/../.." && pwd)"
}

@test "picker: a name a test only stubs, mentions in prose, or uses as a directory does not pick it" {
  . "$REPO_ROOT/.local/lib/test-pick.sh"
  local t
  for t in '  stub agentctl "exit 0"' '# the agentctl conf' '@test "agentctl says no" {' \
    'mkdir -p "$HOME/.config/agentctl/"' 'systemctl --user start agentctl@inbox.service'; do
    run _test_pick_files .local/bin/agentctl tests/x.bats <<<"$t"
    assert_failure 1
  done
  # A trailing comment and a path in another directory (ar-3036): fleet_dispatch/common.bash had
  # both for fleet-bench, which picked all ten fleet_dispatch*.bats files for a fleet-bench change.
  for t in '  export X=0   # so no pass asks agentctl' 'mkdir -p "$HOME/.config/agentctl"' \
    'cat "$SANDBOX/state/agentctl" "x/agentctl"' 'run /opt/tool/agentctl'; do
    run _test_pick_files .local/bin/agentctl tests/x.bats <<<"$t"
    assert_failure 1
  done
  # The same name run for real still picks it (negative controls): after a code `#` that starts
  # no word, by a path in its own directory or through a variable, before a trailing comment, and
  # after a ` #` inside quotes.
  for t in '  stub fleet-bench "exit 0"; run agentctl list' '  [ $# -gt 0 ] && agentctl list' \
    'run "$REPO_ROOT/.local/bin/agentctl" list' 'run "$BIN/agentctl"' 'run ${BIN}/agentctl' \
    'run ./agentctl' '  agentctl list   # the real one' \
    '  printf "%s\n" "issue #12" | agentctl add' "  echo 'a #1'; agentctl list"; do
    run _test_pick_files .local/bin/agentctl tests/x.bats <<<"$t"
    assert_success
  done
  # A file changed at the repo root sits in no directory, so `<dir>/<name>` is another file.
  run _test_pick_files rootcmd tests/x.bats <<<'bash scripts/rootcmd'
  assert_failure 1
  run _test_pick_files rootcmd tests/x.bats <<<'bash "$REPO_ROOT/rootcmd"'
  assert_success
  # The real file: a fleet-bench change leaves fleet_dispatch_reap_settle.bats out, which only loads
  # common.bash and so names fleet-bench in a stub, a comment and a config directory.
  run _test_pick_files .local/bin/fleet-bench tests/unit/fleet_dispatch/fleet_dispatch_reap_settle.bats <"$REPO_ROOT/tests/unit/fleet_dispatch/fleet_dispatch_reap_settle.bats"
  assert_failure 1
  # The real files: an agentctl change leaves the fleet_dispatch*.bats files out; a fleet-dispatch
  # change, sourced only in the fleet_dispatch/common.bash they load, picks every one.
  local f n=0
  for f in "$REPO_ROOT"/tests/unit/fleet_dispatch/*.bats; do
    n=$((n + 1))
    run _test_pick_files .local/bin/agentctl "tests/unit/fleet_dispatch/${f##*/}" <"$f"
    assert_failure 1
    run _test_pick_files .local/bin/fleet-dispatch "tests/unit/fleet_dispatch/${f##*/}" <"$f"
    assert_success
    run _test_pick_files tests/unit/fleet_dispatch/common.bash "tests/unit/fleet_dispatch/${f##*/}" <"$f"
    assert_success
    run _test_pick_files tests/helpers/sandbox.bash "tests/unit/fleet_dispatch/${f##*/}" <"$f"
    assert_success
  done
  [ "$n" -gt 1 ]
}

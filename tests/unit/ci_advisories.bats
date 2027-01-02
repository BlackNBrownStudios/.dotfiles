#!/usr/bin/env bats

bats_require_minimum_version 1.5.0

setup() {
  load '../vendor/bats-support/load'
  load '../vendor/bats-assert/load'
  ROOT="$BATS_TEST_DIRNAME/../.."
}

@test "advisories uses the CI image on a schedule outside the merge gate" {
  wf="$ROOT/.github/workflows/advisories.yml"
  run grep -E '^  (schedule|workflow_dispatch):' "$wf"
  assert_output $'  schedule:\n  workflow_dispatch:'
  run grep -E 'pull_request|merge_group|continue-on-error|write-all|: write' "$wf"
  assert_failure
  run grep -F 'TEST_IMAGE_KIND: rust' "$wf"
  assert_success
  run grep -F 'uses: ./.github/actions/test-image' "$wf"
  assert_success
  run grep -F 'tests/docker.sh --run tests/advisories.sh' "$wf"
  assert_output $'        run: tests/docker.sh --run tests/advisories.sh --self-test\n        run: tests/docker.sh --run tests/advisories.sh'
  run grep -F '"advisories.yml"' "$ROOT/.config/ci/run-classes.toml"
  assert_success
}

@test "advisory failures propagate and the negative control requires its specific advisory" {
  mkdir -p "$BATS_TEST_TMPDIR/bin"
  cat >"$BATS_TEST_TMPDIR/bin/cargo" <<'SH'
#!/usr/bin/env bash
printf '%s\n' "$*" >"$ARGS"
printf '%s\n' "$DIAGNOSTIC"
exit "$RESULT"
SH
  chmod +x "$BATS_TEST_TMPDIR/bin/cargo"
  export PATH="$BATS_TEST_TMPDIR/bin:$PATH" ARGS="$BATS_TEST_TMPDIR/args"
  export RESULT=1 DIAGNOSTIC='error: RUSTSEC-2021-0003'
  run "$ROOT/tests/advisories.sh"
  assert_failure 1
  run cat "$ARGS"
  assert_output 'deny --manifest-path .local/src/Cargo.toml --locked --all-features check advisories'
  run "$ROOT/tests/advisories.sh" --self-test
  assert_success
  export RESULT=0
  run "$ROOT/tests/advisories.sh" --self-test
  assert_failure
  export RESULT=1 DIAGNOSTIC='failed to fetch advisory database'
  run "$ROOT/tests/advisories.sh" --self-test
  assert_failure
}

@test "the vulnerable fixture is no crate of ours, and every ignored advisory carries a reason" {
  run git -C "$ROOT" ls-files 'tests/fixtures/advisories/*'
  assert_output $'tests/fixtures/advisories/Cargo.lock.in\ntests/fixtures/advisories/Cargo.toml.in'
  run python3 - "$ROOT/.local/src/deny.toml" <<'PY'
import sys, tomllib
bad = [e for e in tomllib.load(open(sys.argv[1], "rb"))["advisories"]["ignore"]
       if not isinstance(e, dict) or not e.get("reason")]
sys.exit(f"ignored with no reason: {bad}" if bad else 0)
PY
  assert_success
}

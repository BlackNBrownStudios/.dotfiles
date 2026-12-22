#!/usr/bin/env bats
# .github/workflows/tests.yml's fast and ui tier jobs: a diagnostic upload (JUnit, failure screens)
# has continue-on-error, so a failed one cannot red a shard whose tests passed. ar-8383: GitHub's
# artifact service timed out (CreateArtifact after 5 attempts) and redded a 40/40 green unit shard.
# The gate's draw takes a missing JUnit as a gap, and a full run missing one saves no shard weights
# table (ci_gate.bats). The function trace upload stays fatal: it is a sweep's whole input to the
# trace map, which would otherwise be saved missing a shard's tests.

bats_require_minimum_version 1.5.0

setup() {
  load '../vendor/bats-support/load'
  load '../vendor/bats-assert/load'
  WF="$BATS_TEST_DIRNAME/../../.github/workflows/tests.yml"
}

# tier_uploads <wf>: "<job>: <step>: <continue-on-error>" for each upload-artifact step of the fast
# and ui jobs.
tier_uploads() {
  python3 -I -c 'import sys, yaml
jobs = yaml.safe_load(open(sys.argv[1]))["jobs"]
for j in ("fast", "ui"):
    for s in jobs[j]["steps"]:
        if s.get("uses", "").startswith("actions/upload-artifact@"):
            print(j + ": " + s.get("name", s["uses"]) + ": " + str(s.get("continue-on-error", False)))' "$1"
}

@test "a failed diagnostic upload in the fast or ui tier cannot red a shard whose tests passed; the function trace's can (ar-8383)" {
  run tier_uploads "$WF"
  assert_success
  assert_output "$(printf '%s\n' 'fast: Upload JUnit: True' 'fast: Upload the function trace: False' 'ui: Upload JUnit: True' 'ui: Upload failure screens: True')"
  # Negative control: a JUnit upload without continue-on-error reads False.
  awk '/^      - name: Upload JUnit$/ { j = 1 } j && /^        continue-on-error: true/ { j = 0; next } { print }' "$WF" >"$BATS_TEST_TMPDIR/blocking.yml"
  run tier_uploads "$BATS_TEST_TMPDIR/blocking.yml"
  assert_line 'fast: Upload JUnit: False'
  assert_line 'ui: Upload JUnit: False'
}

# fronts_upload <wf>: "<timeout-minutes> <continue-on-error>" of queue-bin's fleet-bin upload step
fronts_upload() {
  python3 -I -c 'import sys, yaml
for s in yaml.safe_load(open(sys.argv[1]))["jobs"]["queue-bin"]["steps"]:
    if s.get("uses", "").startswith("actions/upload-artifact@") and s["with"]["name"] == "fleet-bin":
        print(s.get("timeout-minutes"), s.get("continue-on-error", False))' "$1"
}

@test "a stalled upload of the fleet fronts fails at its own step in 2 minutes, and still fails the job (ar-11147)" {
  # It held every bats job for 5 to 9 minutes before it failed (run 50965376810).
  run fronts_upload "$WF"
  assert_success
  assert_output '2 False'
  # Negative control: with no step guard, the job's own 10 minutes are not read as the step's.
  sed '/^        timeout-minutes: /d' "$WF" >"$BATS_TEST_TMPDIR/unguarded.yml"
  run fronts_upload "$BATS_TEST_TMPDIR/unguarded.yml"
  assert_output 'None False'
}

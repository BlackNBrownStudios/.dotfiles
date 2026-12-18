#!/usr/bin/env bats
# .github/workflows/tests.yml's fast and ui tier jobs: their artifact uploads (JUnit, the function
# trace, failure screens) are diagnostics, so each has continue-on-error and a failed upload cannot
# red a shard whose tests passed. ar-8383: GitHub's artifact service timed out (CreateArtifact after
# 5 attempts) and redded a 40/40 green unit shard. The gate draws the JUnit with continue-on-error
# already, so a missing artifact is a gap in its table, never a red.

bats_require_minimum_version 1.5.0

setup() {
  load '../vendor/bats-support/load'
  load '../vendor/bats-assert/load'
  WF="$BATS_TEST_DIRNAME/../../.github/workflows/tests.yml"
}

# blocking_uploads <wf>: "<job>: <step>" for each upload-artifact step of the fast and ui jobs that
# lacks continue-on-error: true.
blocking_uploads() {
  python3 -I -c 'import sys, yaml
jobs = yaml.safe_load(open(sys.argv[1]))["jobs"]
for j in ("fast", "ui"):
    for s in jobs[j]["steps"]:
        if s.get("uses", "").startswith("actions/upload-artifact@") and s.get("continue-on-error") is not True:
            print(j + ": " + s.get("name", s["uses"]))' "$1"
}

@test "a failed artifact upload in the fast or ui tier cannot red a shard whose tests passed (ar-8383)" {
  run blocking_uploads "$WF"
  assert_success
  assert_output ''
  # Negative control: the JUnit uploads without continue-on-error are named.
  awk '/^      - name: Upload JUnit$/ { j = 1 } j && /^        continue-on-error: true/ { j = 0; next } { print }' "$WF" >"$BATS_TEST_TMPDIR/blocking.yml"
  run blocking_uploads "$BATS_TEST_TMPDIR/blocking.yml"
  assert_output "$(printf '%s\n' 'fast: Upload JUnit' 'ui: Upload JUnit')"
}

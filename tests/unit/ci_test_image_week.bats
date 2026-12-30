#!/usr/bin/env bats
# The test-image action's week (ar-10929): the tests.yml image job reads the ISO week once, every
# consumer passes it in, and the action never reads the clock, so a run that crosses Monday
# 00:00 UTC pulls the tag the seed job checked.

bats_require_minimum_version 1.5.0

setup() {
  load '../vendor/bats-support/load'
  load '../vendor/bats-assert/load'
  WF="$BATS_TEST_DIRNAME/../../.github/workflows/tests.yml"
}

# week_unpassed <wf>: "<job>: ..." for each test-image step that gets its week from anywhere but the image job's one read
# (the image job's own seed steps take steps.week; the hosted-image seed job its key step's)
week_unpassed() {
  awk '
    /^  [A-Za-z0-9_-]+:$/ { job = $1; sub(/:$/, "", job) }
    /uses: \.\/\.github\/actions\/test-image$/ { if (uses) print job ": no week"; uses = 1; next }
    uses && /^          week: / {
      want = (job == "image" ? "steps.week.outputs.week" : (job == "seed" ? "steps.key.outputs.week" : "needs.image.outputs.week"))
      if (index($0, "${{ " want " }}") == 0) print job ": week is not " want
      uses = 0
    }
    uses && /^          registry-password:/ { print job ": no week"; uses = 0 }
    uses && /^      (-|[a-z])/ { print job ": no week"; uses = 0 }
  ' "$1" | sort -u
}

@test "every test-image step passes the week the image job read once, and the action never reads the clock for it (ar-10929)" {
  HI="$BATS_TEST_DIRNAME/../../.github/workflows/hosted-image.yml"
  ACT="$BATS_TEST_DIRNAME/../../.github/actions/test-image/action.yml"
  run week_unpassed "$WF"
  assert_success
  assert_output ''
  run week_unpassed "$HI"
  assert_success
  assert_output ''
  [ "$(grep -c 'uses: \./\.github/actions/test-image' "$HI")" -eq 1 ] || fail "want the hosted seed's one step counted"
  # The image job publishes the week its consumers pass, and every step is seen: one week line a step.
  run grep -c '^      week: \${{ steps.week.outputs.week }}$' "$WF"
  assert_output 1
  [ "$(grep -c 'uses: \./\.github/actions/test-image' "$WF")" -eq "$(grep -c '^          week: ' "$WF")" ] || fail "a test-image step has no week line"
  [ "$(grep -c 'uses: \./\.github/actions/test-image' "$WF")" -gt 1 ] || fail "the count above matched no tests.yml steps"
  # The action takes the week as a required input and has no "now" date left (the -d one reads an image's creation time).
  run grep -cE 'date -u \+%G-W%V' "$ACT"
  assert_output 0
  run python3 -I -c 'import sys, yaml
print(yaml.safe_load(open(sys.argv[1]))["inputs"]["week"]["required"])' "$ACT"
  assert_output True
  # Negative controls: a consumer left to its own clock, and one that passes the wrong source, are named.
  sed '0,/^          week: \${{ needs.image.outputs.week }}$/{//d}' "$WF" >"$BATS_TEST_TMPDIR/noweek.yml"
  run week_unpassed "$BATS_TEST_TMPDIR/noweek.yml"
  assert_output --partial ': no week'
  sed '0,/^          week: \${{ needs.image.outputs.week }}$/{s/needs.image.outputs.week/steps.week.outputs.week/}' "$WF" >"$BATS_TEST_TMPDIR/wrongweek.yml"
  run week_unpassed "$BATS_TEST_TMPDIR/wrongweek.yml"
  assert_output --partial 'week is not needs.image.outputs.week'
}

@test "the test-image action refuses a missing or malformed week" {
  ACT="$BATS_TEST_DIRNAME/../../.github/actions/test-image/action.yml"
  python3 -I -c 'import sys, yaml
steps = yaml.safe_load(open(sys.argv[1]))["runs"]["steps"]
print([s for s in steps if s.get("id") == "tag"][0]["run"])' "$ACT" >"$BATS_TEST_TMPDIR/tag.sh"
  mkdir -p "$BATS_TEST_TMPDIR/t/tests"
  printf '#!/bin/bash\necho cockpit-tests:t1\n' >"$BATS_TEST_TMPDIR/t/tests/docker.sh"
  chmod +x "$BATS_TEST_TMPDIR/t/tests/docker.sh"
  : >"$BATS_TEST_TMPDIR/out"
  for bad in '' 2026-52 W52; do
    WEEK=$bad SEED=true GITHUB_OUTPUT="$BATS_TEST_TMPDIR/out" run bash -c 'cd "$1" && bash -e -o pipefail "$2"' _ "$BATS_TEST_TMPDIR/t" "$BATS_TEST_TMPDIR/tag.sh"
    assert_failure
    assert_output --partial "::error::the week input is '$bad'"
  done
  # The week passed in is the one the later steps key on, whatever the clock says.
  WEEK=2020-W01 SEED=true GITHUB_OUTPUT="$BATS_TEST_TMPDIR/out" run bash -c 'cd "$1" && bash -e -o pipefail "$2"' _ "$BATS_TEST_TMPDIR/t" "$BATS_TEST_TMPDIR/tag.sh"
  assert_success
  run grep -x 'week=2020-W01' "$BATS_TEST_TMPDIR/out"
  assert_success
}


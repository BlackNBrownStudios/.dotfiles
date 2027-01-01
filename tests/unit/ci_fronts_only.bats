#!/usr/bin/env bats
# .github/workflows/tests.yml's fronts-only manual run, the one main-fronts.yml starts when a merge around the
# queue left no fleet fronts in the registry (ar-11871, ar-13118).

bats_require_minimum_version 1.5.0

setup() {
  load '../vendor/bats-support/load'
  load '../vendor/bats-assert/load'
  WF="$BATS_TEST_DIRNAME/../../.github/workflows/tests.yml"
}

# fronts_only_shape <workflow>: a fronts-only manual run has a group of its own commit, runs no sweep, skips every
# suite job, and the gate counts exactly those as idle, so it builds and saves the fronts alone.
fronts_only_shape() {
  python3 -I -c 'import re, sys, yaml
v = yaml.safe_load(open(sys.argv[1]))
on = v.get("on", v.get(True))
assert on["workflow_dispatch"]["inputs"]["fronts-only"]["type"] == "boolean", "no fronts-only input"
assert "format('"'"'-fronts-{0}'"'"', github.sha)" in v["concurrency"]["group"], "a fronts-only run shares the manual group"
jobs = v["jobs"]
assert "!inputs.fronts-only" in jobs["image"]["env"]["SWEEP"], "a fronts-only run runs the sweep"
skip = sorted(n for n, j in jobs.items() if "!inputs.fronts-only" in str(j.get("if")))
keep = {"queue-guard", "image", "queue-bin", "queue-bin-save", "queue-bin-base", "fail-before", "gate"}
assert skip == sorted(set(jobs) - keep), "suite jobs a fronts-only run still runs: %s" % sorted(set(jobs) - keep - set(skip))
run = [s["run"] for s in jobs["gate"]["steps"] if s.get("name") == "Every gating job passed"][0]
idle = re.search(r"\"\$FRONTS_ONLY\" != true \] \|\| idle=(\S.*)", run).group(1).strip("'"'"'")
assert sorted(yaml.safe_load(idle)) == skip, "the gate idles %s, the run skips %s" % (idle, skip)' "$1"
}

@test "a fronts-only manual run is grouped by its commit and builds the fronts alone, so a newer main cannot replace it while pending (ar-13118)" {
  run fronts_only_shape "$WF"
  assert_success
  # Negative controls: the old shared group, and a suite job that runs on a fronts-only run, are each caught.
  sed "s/\${{ inputs.fronts-only && format('-fronts-{0}', github.sha) || '' }}//" "$WF" >"$BATS_TEST_TMPDIR/shared.yml"
  run fronts_only_shape "$BATS_TEST_TMPDIR/shared.yml"
  assert_failure
  assert_output --partial 'a fronts-only run shares the manual group'
  sed "/^  lint:\$/,/^    if:/s/ \&\& !inputs.fronts-only//" "$WF" >"$BATS_TEST_TMPDIR/lint.yml"
  run fronts_only_shape "$BATS_TEST_TMPDIR/lint.yml"
  assert_failure
  assert_output --partial "suite jobs a fronts-only run still runs: ['lint']"
}

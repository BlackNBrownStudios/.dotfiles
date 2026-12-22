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

# pool_handoffs <wf>: "<job>: <artifact>" for each upload that can fail a job off the GitHub-hosted
# runners: a required one (no continue-on-error, not a failed run's evidence)
pool_handoffs() {
  python3 -I -c 'import sys, yaml
for j, v in yaml.safe_load(open(sys.argv[1]))["jobs"].items():
    for s in v.get("steps", []):
        if (s.get("uses", "").startswith("actions/upload-artifact@") and v["runs-on"] != "ubuntu-24.04"
                and not s.get("continue-on-error") and "failure()" not in str(s.get("if", ""))):
            print(j + ": " + s["with"]["name"])' "$1"
}

@test "no pool job hands a binary on as an artifact, whose upload crosses the home uplink (ar-11057)" {
  # With that link full, the notes binary (6 MB) and the fleet fronts (45 MB) stalled in upload-artifact
  # until the job died, and the merge queue dropped the pull request (runs 50849137251 and 50967738370).
  # What a pool job makes for a pool job goes through cargo-cache. The sweep's function trace stays: no
  # pull request or queue run makes one.
  run pool_handoffs "$WF"
  assert_success
  assert_output "$(printf '%s\n' 'fast: fn-trace-${{ matrix.tier }}-${{ strategy.job-index }}' 'fast-again: fn-trace-${{ matrix.tier }}-${{ strategy.job-index }}')"
  # Negative control: the notes binary uploaded again is named.
  python3 -I - "$WF" >"$BATS_TEST_TMPDIR/upload.yml" <<'PY'
import sys, yaml
doc = yaml.safe_load(open(sys.argv[1]))
doc["jobs"]["notes-bin"]["steps"].append({"uses": "actions/upload-artifact@v4", "with": {"name": "notes-bin", "path": "x"}})
yaml.safe_dump(doc, sys.stdout)
PY
  run pool_handoffs "$BATS_TEST_TMPDIR/upload.yml"
  assert_line 'notes-bin: notes-bin'
}

# pool_unlimited <wf>: "<job>: <artifact>" for each upload off the GitHub-hosted runners with no time limit
pool_unlimited() {
  python3 -I -c 'import sys, yaml
for j, v in yaml.safe_load(open(sys.argv[1]))["jobs"].items():
    for s in v.get("steps", []):
        if s.get("uses", "").startswith("actions/upload-artifact@") and v["runs-on"] != "ubuntu-24.04" and "timeout-minutes" not in s:
            print(j + ": " + s["with"]["name"])' "$1"
}

@test "a stalled diagnostic upload in a pool job ends at its own limit, not at the job's cap (ar-11057)" {
  # continue-on-error passes a failed upload, but a stalled one runs on until the job is cancelled. The
  # sweep's function trace has no limit: only the scheduled run makes one.
  run pool_unlimited "$WF"
  assert_success
  assert_output "$(printf '%s\n' 'fast: fn-trace-${{ matrix.tier }}-${{ strategy.job-index }}' 'fast-again: fn-trace-${{ matrix.tier }}-${{ strategy.job-index }}')"
  # Negative control: a JUnit upload without its limit is named.
  awk '/^      - name: Upload JUnit$/ { u = 1 } u && /^        timeout-minutes: / { u = 0; next } { print }' "$WF" >"$BATS_TEST_TMPDIR/junit.yml"
  run pool_unlimited "$BATS_TEST_TMPDIR/junit.yml"
  assert_line 'fast: junit-${{ matrix.tier }}-${{ strategy.job-index }}'
}

# handoff_limits <wf>: "<job>: <mode> <name> <limit>" for each cargo-cache step that hands a run's binary on
handoff_limits() {
  python3 -I -c 'import sys, yaml
for j, v in yaml.safe_load(open(sys.argv[1]))["jobs"].items():
    for s in v.get("steps", []):
        w = s.get("with", {})
        if s.get("uses") == "./.github/actions/cargo-cache" and w.get("name") in ("notes-bin", "fleet-bin-base"):
            print(j + ":", w.get("mode", "restore"), w["name"], s.get("timeout-minutes", "none"))' "$1"
}

@test "a stalled handoff between pool jobs fails its own step in 2 minutes, not at the job's cap (ar-11057)" {
  run handoff_limits "$WF"
  assert_success
  assert_output "$(printf '%s\n' 'queue-bin-base: save fleet-bin-base 2' 'notes-bin: save notes-bin 2' 'notes: restore notes-bin 2' 'fail-before: restore fleet-bin-base 2')"
  # Negative control: a save with no limit of its own reads none.
  awk '/^      - name: Save the notes binary$/ { u = 1 } u && /^        timeout-minutes: / { u = 0; next } { print }' "$WF" >"$BATS_TEST_TMPDIR/nolimit.yml"
  run handoff_limits "$BATS_TEST_TMPDIR/nolimit.yml"
  assert_line 'notes-bin: save notes-bin none'
}

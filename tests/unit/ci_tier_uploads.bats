#!/usr/bin/env bats
# .github/workflows/tests.yml's fast and ui tier jobs: a diagnostic upload (JUnit, failure screens)
# has continue-on-error, so a failed one cannot red a shard whose tests passed. ar-8383: GitHub's
# artifact service timed out (CreateArtifact after 5 attempts) and redded a 40/40 green unit shard.
# The gate's draw takes a missing JUnit as a gap, and a full run missing one saves no shard weights
# table (ci_gate.bats). The function trace upload stays fatal: it is a sweep's whole input to the
# trace map, which would otherwise be saved missing a shard's tests. The fleet fronts' upload, which
# every bats job waits for, runs hosted under a limit of its own (ar-11145).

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

# front_upload <wf>: "<runner> <step limit>" for the job that uploads the fleet-bin artifact, "none"
# for a step with no limit
front_upload() {
  python3 -I -c 'import sys, yaml
for j in yaml.safe_load(open(sys.argv[1]))["jobs"].values():
    for s in j.get("steps", []):
        if s.get("uses", "").startswith("actions/upload-artifact@") and s["with"]["name"] == "fleet-bin":
            print(j["runs-on"], s.get("timeout-minutes", "none"))' "$1"
}

@test "the fleet fronts upload from a GitHub-hosted runner under their own limit, not over the home uplink (ar-11145)" {
  # From a pool pod the upload stalled into the job's 10-minute cap, and every bats tier skipped
  # (runs 50964185952 and 50965376810).
  run front_upload "$WF"
  assert_success
  assert_output 'ubuntu-24.04 2'
  # Negative controls: the job back on the pool, and the upload with no limit of its own.
  awk '/^  queue-bin:$/ { q = 1 } q && /^    runs-on: / { print "    runs-on: *pool"; q = 0; next } { print }' "$WF" >"$BATS_TEST_TMPDIR/pool.yml"
  run front_upload "$BATS_TEST_TMPDIR/pool.yml"
  assert_success
  assert_output --partial 'vars.LINUX_RUNNER_LIGHT'
  awk '/^      - name: Upload the fronts$/ { u = 1 } u && /^        timeout-minutes: / { u = 0; next } { print }' "$WF" >"$BATS_TEST_TMPDIR/nolimit.yml"
  run front_upload "$BATS_TEST_TMPDIR/nolimit.yml"
  assert_output 'ubuntu-24.04 none'
}

# save_faults <wf>: each queue-bin-save step that moves the fronts and can fail the merge queue, by an
# error or by running into the job's cap, one a line; then whether the step limits end inside that cap
save_faults() {
  python3 -I -c 'import sys, yaml
job = yaml.safe_load(open(sys.argv[1]))["jobs"]["queue-bin-save"]
used = [s for s in job["steps"] if "uses" in s]
for s in used:
    if "timeout-minutes" not in s:
        print(s.get("name", s["uses"]) + ": no limit of its own")
    if s["uses"].startswith("./") and s.get("continue-on-error") != "${{ github.event_name == \x27merge_group\x27 }}":
        print(s.get("name", s["uses"]) + ": its failure fails the queue run")
print("inside the cap" if sum(s.get("timeout-minutes", 0) for s in used) < job["timeout-minutes"] else "past the cap")' "$1"
}

@test "a stalled copy of the fronts into the registry fails its own step, never the merge queue (ar-11145)" {
  run save_faults "$WF"
  assert_success
  assert_output 'inside the cap'
  # Negative control: a download with no limit and no continue-on-error is named for both.
  awk '/^      - name: Download the front binaries$/ { d = 1 } /^      - name: Save the front binaries$/ { d = 0 }
    d && /^        (timeout-minutes|continue-on-error): / { next } { print }' "$WF" >"$BATS_TEST_TMPDIR/stall.yml"
  run save_faults "$BATS_TEST_TMPDIR/stall.yml"
  assert_line 'Download the front binaries: no limit of its own'
  assert_line 'Download the front binaries: its failure fails the queue run'
}

@test "the gate passes a skipped queue-bin-save on a pull request alone, which saves no fronts (ar-11145)" {
  local step ok skip bad event needs want
  step=$(python3 -I -c 'import sys, yaml
print(next(s for s in yaml.safe_load(open(sys.argv[1]))["jobs"]["gate"]["steps"] if s.get("name") == "Every gating job passed")["run"])' "$WF")
  # b is a job picks named idle, whose pass must hold in every event.
  ok='{"b":{"result":"skipped"},"queue-bin-save":{"result":"success"}}' skip=${ok/success/skipped} bad=${ok/success/failure}
  while read -r event needs want; do
    GITHUB_EVENT_NAME=$event IDLE='["b"]' NEEDS=$needs run bash -e -c "$step"
    [ "$status" -eq "$want" ] || fail "$event $needs: exit $status, want $want: $output"
  done <<EOF
pull_request $skip 0
pull_request $bad 1
merge_group $ok 0
merge_group $skip 1
merge_group $bad 1
schedule $ok 0
schedule $skip 1
EOF
}

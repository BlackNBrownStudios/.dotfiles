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
  assert_line --partial 'fast: junit-${{ matrix.tier }}-${{ strategy.job-index }}'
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

# base_fronts_fault <wf>: whether fail-before stops, before it reaches a verdict, on base fronts that were
# built and not restored
base_fronts_fault() {
  python3 -I -c 'import sys, yaml
steps = yaml.safe_load(open(sys.argv[1]))["jobs"]["fail-before"]["steps"]
at = lambda f: next((i for i, s in enumerate(steps) if f(s)), None)
get = at(lambda s: s.get("with", {}).get("name") == "fleet-bin-base")
want = "needs.queue-bin-base.outputs.paths != \x27\x27 && steps." + str(steps[get].get("id")) + ".outputs.cache-hit != \x27true\x27"
stop = at(lambda s: s.get("if") == want and "exit 1" in s.get("run", ""))
verdict = at(lambda s: "tests/fail-before.sh" in s.get("run", ""))
print("stops" if stop is not None and get < stop < verdict else "goes on to a verdict")' "$1"
}

@test "base fronts that were built and cannot be restored are a CI fault, not a verdict on the fix (ar-11057)" {
  # A dangling front reads "fails on base from a missing piece", which blames the pull request.
  run base_fronts_fault "$WF"
  assert_success
  assert_output stops
  # Negative control: the check without its exit.
  sed "/^      - name: The merge base's own fronts were there\$/,/exit 1/ s/exit 1/true/" "$WF" >"$BATS_TEST_TMPDIR/verdict.yml"
  run base_fronts_fault "$BATS_TEST_TMPDIR/verdict.yml"
  assert_output 'goes on to a verdict'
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

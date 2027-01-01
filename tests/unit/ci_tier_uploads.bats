#!/usr/bin/env bats
# .github/workflows/tests.yml's fast and ui tier jobs: a diagnostic upload (JUnit, failure screens)
# has continue-on-error, so a failed one cannot red a shard whose tests passed. ar-8383: GitHub's
# artifact service timed out (CreateArtifact after 5 attempts) and redded a 40/40 green unit shard.
# The gate's draw takes a missing JUnit as a gap. The fleet fronts' upload, which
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

@test "a failed diagnostic upload in the fast or ui tier cannot red a shard whose tests passed (ar-8383)" {
  run tier_uploads "$WF"
  assert_success
  assert_output "$(printf '%s\n' 'fast: Upload JUnit: True' 'ui: Upload JUnit: True' 'ui: Upload failure screens: True')"
  # Negative control: a JUnit upload without continue-on-error reads False.
  awk '/^      - name: Upload JUnit$/ { j = 1 } j && /^        continue-on-error: true/ { j = 0; next } { print }' "$WF" >"$BATS_TEST_TMPDIR/blocking.yml"
  run tier_uploads "$BATS_TEST_TMPDIR/blocking.yml"
  assert_line 'fast: Upload JUnit: False'
  assert_line 'ui: Upload JUnit: False'
}

# junit_bundle <wf>: where the gate's steps put the one JUnit artifact its readers take: "<name> of
# <path>, <condition>, <before or after> the step that edits the files"
junit_bundle() {
  python3 -I -c 'import sys, yaml
steps = yaml.safe_load(open(sys.argv[1]))["jobs"]["gate"]["steps"]
at = lambda f: next((i for i, s in enumerate(steps) if f(s)), None)
up = at(lambda s: s.get("uses", "").startswith("actions/upload-artifact@"))
get = at(lambda s: s.get("id") == "junit")
edit = at(lambda s: s.get("id") == "tiers")
if up is None: sys.exit("no upload in gate")
s = steps[up]
print(s["with"]["name"], "of", s["with"]["path"] + ",", "whole" if "steps.junit.outcome == \x27success\x27" in s["if"] else "partial" , "and", "before" if get < up < edit else "after", "the edit")' "$1"
}

@test "the gate uploads every JUnit as the one artifact hub-cases reads, before it edits them" {
  # One download a shard spent the GitHub App's 5,000 calls an hour in 26 minutes (2026-12-28).
  run junit_bundle "$WF"
  assert_success
  assert_output 'junit.${{ github.run_attempt }} of junit, whole and before the edit'
  grep -qF 'format!("junit.{attempt}")' "$BATS_TEST_DIRNAME/../../.local/src/hub-core/src/junit/fetch.rs"
  # Negative control: the upload taken out is named.
  sed '/^      - name: Upload every JUnit as one artifact$/,/^          retention-days: 14$/d' "$WF" >"$BATS_TEST_TMPDIR/nobundle.yml"
  run junit_bundle "$BATS_TEST_TMPDIR/nobundle.yml"
  assert_failure
  assert_output 'no upload in gate'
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
  # What a pool job makes for a pool job goes through cargo-cache.
  run pool_handoffs "$WF"
  assert_success
  assert_output ''
  # Negative control: the base's fronts uploaded from their pool job are named.
  python3 -I - "$WF" >"$BATS_TEST_TMPDIR/upload.yml" <<'PY'
import sys, yaml
doc = yaml.safe_load(open(sys.argv[1]))
doc["jobs"]["queue-bin-base"]["steps"].append({"uses": "actions/upload-artifact@v4", "with": {"name": "fleet-bin-base", "path": "x"}})
yaml.safe_dump(doc, sys.stdout)
PY
  run pool_handoffs "$BATS_TEST_TMPDIR/upload.yml"
  assert_line 'queue-bin-base: fleet-bin-base'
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
  # continue-on-error passes a failed upload, but a stalled one runs on until the job is cancelled. 
  run pool_unlimited "$WF"
  assert_success
  assert_output ''
  # Negative control: a JUnit upload without its limit is named.
  awk '/^      - name: Upload JUnit$/ { u = 1 } u && /^        timeout-minutes: / { u = 0; next } { print }' "$WF" >"$BATS_TEST_TMPDIR/junit.yml"
  run pool_unlimited "$BATS_TEST_TMPDIR/junit.yml"
  assert_line --partial 'ui: junit-'
}

# handoff_limits <wf>: "<job>: <mode> <name> <limit>" for each cargo-cache step that hands a run's binary on
handoff_limits() {
  python3 -I -c 'import sys, yaml
for j, v in yaml.safe_load(open(sys.argv[1]))["jobs"].items():
    for s in v.get("steps", []):
        w = s.get("with", {})
        if s.get("uses") == "./.github/actions/cargo-cache" and w.get("name") == "fleet-bin-base":
            print(j + ":", w.get("mode", "restore"), w["name"], s.get("timeout-minutes", "none"))' "$1"
}

@test "a stalled handoff between pool jobs fails its own step in 2 minutes, not at the job's cap (ar-11057)" {
  run handoff_limits "$WF"
  assert_success
  assert_output "$(printf '%s\n' 'queue-bin-base: save fleet-bin-base 2' 'fail-before: restore fleet-bin-base 2')"
  # Negative control: a save with no limit of its own reads none.
  awk '/^      - name: Save the base.s front binaries$/ { u = 1 } u && /^        timeout-minutes: / { u = 0; next } { print }' "$WF" >"$BATS_TEST_TMPDIR/nolimit.yml"
  run handoff_limits "$BATS_TEST_TMPDIR/nolimit.yml"
  assert_line 'queue-bin-base: save fleet-bin-base none'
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

# front_upload <wf>: "<artifact> <runner> <step limit>" for each upload of fleet-bin, agent-core or test-bin, "none"
# for a step with no limit
front_upload() {
  python3 -I -c 'import sys, yaml
for j in yaml.safe_load(open(sys.argv[1]))["jobs"].values():
    for s in j.get("steps", []):
        if s.get("uses", "").startswith("actions/upload-artifact@") and s["with"]["name"] in ("fleet-bin", "agent-core", "test-bin"):
            print(s["with"]["name"], j["runs-on"], s.get("timeout-minutes", "none"))' "$1"
}

@test "the fleet fronts and the test programs upload from a GitHub-hosted runner under their own limit, not over the home uplink (ar-11145)" {
  # From a pool pod the upload stalled into the job's 10-minute cap, and every bats tier skipped
  # (runs 50964185952 and 50965376810).
  run front_upload "$WF"
  assert_success
  assert_output "$(printf '%s\n' 'agent-core ubuntu-24.04 2' 'fleet-bin ubuntu-24.04 2' 'test-bin ubuntu-24.04 2')"
  # Negative controls: the job back on the pool, and the upload with no limit of its own.
  awk '/^  queue-bin:$/ { q = 1 } q && /^    runs-on: / { print "    runs-on: *pool"; q = 0; next } { print }' "$WF" >"$BATS_TEST_TMPDIR/pool.yml"
  run front_upload "$BATS_TEST_TMPDIR/pool.yml"
  assert_success
  assert_output --partial 'vars.LINUX_RUNNER_LIGHT'
  awk '/^      - name: Upload the fronts$/ { u = 1 } u && /^        timeout-minutes: / { u = 0; next } { print }' "$WF" >"$BATS_TEST_TMPDIR/nolimit.yml"
  run front_upload "$BATS_TEST_TMPDIR/nolimit.yml"
  assert_line 'fleet-bin ubuntu-24.04 none'
  assert_line 'test-bin ubuntu-24.04 2'
}

# core_upload <wf>: what the artifact agent-land's overlay gate downloads holds, one file a line
core_upload() {
  python3 -I -c 'import sys, yaml
for s in yaml.safe_load(open(sys.argv[1]))["jobs"]["queue-bin"]["steps"]:
    if s.get("uses", "").startswith("actions/upload-artifact@") and s["with"]["name"] == "agent-core":
        print(s["with"]["path"].strip())' "$1"
}

@test "the overlay gate's artifact holds agent-core and its input ids, and no other program (ar-13238)" {
  # The gate downloaded every front to run one, and the download outgrew its 120 s guard.
  run core_upload "$WF"
  assert_success
  assert_output "$(printf '%s\n' .local/src/target/release/agent-core .local/src/target/release/fleet-bin.ids)"
  grep -qF 'const CORE_BIN: &str = "agent-core";' "$BATS_TEST_DIRNAME/../../.local/src/fleet/src/land/gate/overlay.rs"
  # Negative control: every front back in it is seen.
  sed 's#^            .local/src/target/release/agent-core$#            .local/src/target/release/*#' "$WF" >"$BATS_TEST_TMPDIR/all.yml"
  run core_upload "$BATS_TEST_TMPDIR/all.yml"
  assert_line '.local/src/target/release/*'
}

# save_faults <wf>: each queue-bin-save step that has no limit of its own, one a line; then whether the
# step limits end inside the job's cap
save_faults() {
  python3 -I -c 'import sys, yaml
job = yaml.safe_load(open(sys.argv[1]))["jobs"]["queue-bin-save"]
used = [s for s in job["steps"] if "uses" in s]
for s in used:
    if "timeout-minutes" not in s:
        print(s.get("name", s["uses"]) + ": no limit of its own")
print("inside the cap" if sum(s.get("timeout-minutes", 0) for s in used) < job["timeout-minutes"] else "past the cap")' "$1"
}

@test "a stalled copy of the fronts into the registry ends at its own step's limit, inside the job's cap (ar-11145)" {
  run save_faults "$WF"
  assert_success
  assert_output 'inside the cap'
  # Negative control: a download with no limit is named.
  awk '/^      - name: Download the front binaries$/ { d = 1 } /^      - name: Save the front binaries$/ { d = 0 }
    d && /^        timeout-minutes: / { next } { print }' "$WF" >"$BATS_TEST_TMPDIR/stall.yml"
  run save_faults "$BATS_TEST_TMPDIR/stall.yml"
  assert_line 'Download the front binaries: no limit of its own'
}

# save_retry <wf> <job>: how a registry copy's fleet-bin pulls stand: their count, whether a failed first one goes
# on, whether the second runs only after it and with a limit of its own, and whether either one feeds the save
save_retry() {
  python3 -I -c 'import sys, yaml
steps = yaml.safe_load(open(sys.argv[1]))["jobs"][sys.argv[2]]["steps"]
pulls = [s for s in steps if s.get("uses") == "./.github/actions/queue-bin"]
save = next(s for s in steps if s.get("name") == "Save the front binaries")
print("pulls", len(pulls))
if len(pulls) == 2:
    first, again = pulls
    print("first goes on" if first.get("continue-on-error") else "first stops the job")
    print("retry after it" if "steps.%s.outcome" % first["id"] in again.get("if", "") else "retry always")
    print("own limits" if all("timeout-minutes" in s for s in pulls) else "a shared limit")
    print("both feed the save" if all("steps.%s.outcome" % s["id"] in save["if"] for s in pulls) else "one feeds the save")' "$1" "$2"
}

@test "a slow first pull of the fronts leaves the retry a limit of its own, in both registry copies (ar-13079)" {
  local wf job
  for wf in "$WF:queue-bin-save" "${WF%/*}/main-fronts.yml:save"; do
    job=${wf##*:} wf=${wf%:*}
    run save_retry "$wf" "$job"
    assert_success
    assert_output "pulls 2
first goes on
retry after it
own limits
both feed the save"
  done
  # Negative control: the retry folded back into the first pull's step is named.
  awk '/^      - name: Download the front binaries again/ { d = 1 } /^      - name: Save the front binaries$/ { d = 0 }
    !d' "$WF" >"$BATS_TEST_TMPDIR/one.yml"
  run save_retry "$BATS_TEST_TMPDIR/one.yml" queue-bin-save
  assert_output 'pulls 1'
}

# restore_limit <wf> <job>: whether the fronts' restore gives up as a miss before its step's limit fails the job
restore_limit() {
  python3 -I -c 'import sys, yaml
steps = yaml.safe_load(open(sys.argv[1]))["jobs"][sys.argv[2]]["steps"]
step = next(s for s in steps if s.get("name") == "Restore the front binaries")
secs = int(step["with"].get("restore-secs") or 0)
# 5 s more is how long cargo-cache.sh gives a tar to end before it kills it.
print("a miss first" if 0 < secs and secs + 5 < step["timeout-minutes"] * 60 else "the step limit first")' "$1" "$2"
}

@test "a slow restore of the fronts is a miss that goes on to the download, in both registry copies (ar-10108)" {
  local wf
  for wf in "$WF:queue-bin-save" "${WF%/*}/main-fronts.yml:save"; do
    run restore_limit "${wf%:*}" "${wf##*:}"
    assert_success
    assert_output 'a miss first'
  done
  # Negative control: a restore with no limit of its own is named.
  grep -v '^          restore-secs: ' "$WF" >"$BATS_TEST_TMPDIR/none.yml"
  run restore_limit "$BATS_TEST_TMPDIR/none.yml" queue-bin-save
  assert_output 'the step limit first'
}

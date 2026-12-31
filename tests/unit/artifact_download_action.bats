#!/usr/bin/env bats
# .github/actions/artifact-download/action.yml: a failed artifact download runs once more before the job
# fails. A transient ECONNRESET listing the artifacts redded unit 18/48 before any test ran (merge_group
# run 49479886951, ar-9753). No runner
# here, so the test reads the steps' shape and plays them with each download's result scripted.

bats_require_minimum_version 1.5.0

setup() {
  load '../vendor/bats-support/load'
  load '../vendor/bats-assert/load'
  GH="$BATS_TEST_DIRNAME/../../.github"
  SUBJECT="$GH/actions/artifact-download/action.yml"
}

# retries <action.yml>: exit 0 when the download is tried, then tried once more only on a failure,
# and the second try is not allowed to fail; else print what is wrong.
retries() {
  python3 -I - "$1" <<'EOF'
import sys, yaml
steps = yaml.safe_load(open(sys.argv[1]))["runs"]["steps"]
dl = [i for i, s in enumerate(steps) if str(s.get("uses", "")).startswith("actions/download-artifact@")]
if len(dl) != 2:
    sys.exit("want 2 download steps, got %d" % len(dl))
first, second = steps[dl[0]], steps[dl[1]]
if first.get("continue-on-error") is not True or not first.get("id"):
    sys.exit("the first download needs an id and continue-on-error: true")
if second.get("if") != "steps.%s.outcome == 'failure'" % first["id"]:
    sys.exit("the second download must run only when the first failed, got if: %r" % second.get("if"))
if second.get("continue-on-error"):
    sys.exit("the second download must fail the job when it fails")
if first.get("with") != second.get("with"):
    sys.exit("the two downloads must fetch the same artifact to the same path")
EOF
}

# play <action.yml> <result>...: run the action's steps as the runner does, each download taking the
# next scripted result (ok or ECONNRESET), and print the downloads tried and the action's result.
# A step's `if` without a status function runs only while no step has failed; continue-on-error
# turns a failed outcome into a passed conclusion.
play() {
  python3 -I - "$@" <<'EOF'
import re, sys, yaml
steps = yaml.safe_load(open(sys.argv[1]))["runs"]["steps"]
results, outcome, failed, tried = list(sys.argv[2:]), {}, False, 0
for s in steps:
    cond = s.get("if")
    if cond is None:
        runs = not failed
    else:
        m = re.fullmatch(r"steps\.([\w-]+)\.outcome == '(success|failure)'", cond)
        if not m:
            sys.exit("unsupported if: %r" % cond)
        runs = not failed and outcome.get(m[1]) == m[2]
    if not runs:
        continue
    if not str(s.get("uses", "")).startswith("actions/download-artifact@"):
        continue
    if not results:
        sys.exit("a download ran with no scripted result")
    tried += 1
    out = "success" if results.pop(0) == "ok" else "failure"
    if s.get("id"):
        outcome[s["id"]] = out
    if out == "failure" and s.get("continue-on-error") is not True:
        failed = True
print(tried, "failure" if failed else "success")
EOF
}

# bare <.github dir>: print each required download (no continue-on-error) that does not go through
# the shared action, and each named caller that no longer uses it.
bare() {
  python3 -I - "$1" <<'EOF'
import pathlib, sys, yaml
root = pathlib.Path(sys.argv[1])
shared = "./.github/actions/artifact-download"
def steps(path):
    doc = yaml.safe_load(path.read_text())
    if "runs" in doc:
        yield "", doc["runs"].get("steps", [])
    for name, job in (doc.get("jobs") or {}).items():
        yield name, job.get("steps", [])
for path in sorted([*root.glob("workflows/*.yml"), *root.glob("actions/*/action.yml")]):
    if path.parent.name == "artifact-download":
        continue
    for job, ss in steps(path):
        for s in ss:
            if str(s.get("uses", "")).startswith("actions/download-artifact@") and s.get("continue-on-error") is not True:
                print("%s %s: %s downloads with no retry" % (path.relative_to(root), job, s.get("name") or s.get("with", {}).get("name") or s.get("with", {}).get("pattern")))
qb = yaml.safe_load((root / "actions/queue-bin/action.yml").read_text())
ss = qb["runs"]["steps"]
if qb["inputs"]["name"].get("default") != "fleet-bin" or not any(s.get("uses") == shared and s.get("with", {}).get("name") == "${{ inputs.name }}" for s in ss):
    print("queue-bin: does not download fleet-bin (or test-bin) through %s" % shared)
EOF
}

@test "the download runs a second time only when the first fails, and a second failure fails the job" {
  run retries "$SUBJECT"
  assert_success
  assert_output ''
}

@test "an injected ECONNRESET on the first try passes on the retry; two fail the job; a first success skips it" {
  run play "$SUBJECT" ECONNRESET ok
  assert_output '2 success'
  run play "$SUBJECT" ECONNRESET ECONNRESET
  assert_output '2 failure'
  run play "$SUBJECT" ok
  assert_output '1 success'
}

@test "a copy with one download, or a retry that may fail, is caught" {
  # Negative controls: one plain download (the shape before ar-9753), and a retry with continue-on-error.
  local one="$BATS_TEST_TMPDIR/one.yml" soft="$BATS_TEST_TMPDIR/soft.yml"
  python3 -I - "$SUBJECT" "$one" "$soft" <<'EOF'
import sys, yaml
doc = yaml.safe_load(open(sys.argv[1]))
steps = doc["runs"]["steps"]
first = next(s for s in steps if str(s.get("uses", "")).startswith("actions/download-artifact@"))
retry = next(s for s in steps if s is not first and s.get("uses") == first["uses"])
retry["continue-on-error"] = True
yaml.safe_dump(doc, open(sys.argv[3], "w"))
steps.remove(retry)
del first["continue-on-error"]
yaml.safe_dump(doc, open(sys.argv[2], "w"))
EOF
  run retries "$one"
  assert_failure
  assert_output --partial 'want 2 download steps, got 1'
  run play "$one" ECONNRESET ok
  assert_output '1 failure'
  run retries "$soft"
  assert_failure
  assert_output --partial 'must fail the job'
  run play "$soft" ECONNRESET ECONNRESET
  assert_output '2 success'
}

@test "queue-bin and main-bins download through the shared action, and no required download skips it" {
  run bare "$GH"
  assert_success
  assert_output ''
  # Negative control: queue-bin's download put back as a bare actions/download-artifact step.
  cp -r "$GH" "$BATS_TEST_TMPDIR/gh"
  sed -i 's|uses: ./.github/actions/artifact-download|uses: actions/download-artifact@v4|' "$BATS_TEST_TMPDIR/gh/actions/queue-bin/action.yml"
  run bare "$BATS_TEST_TMPDIR/gh"
  assert_line --partial 'actions/queue-bin/action.yml'
  assert_line 'queue-bin: does not download fleet-bin (or test-bin) through ./.github/actions/artifact-download'
  # Negative control: main-bins' pattern download put back as a bare step is named, not a crash (#7656).
  cp -r "$GH" "$BATS_TEST_TMPDIR/gh2"
  sed -i 's|uses: ./.github/actions/artifact-download|uses: actions/download-artifact@v4|' "$BATS_TEST_TMPDIR/gh2/workflows/main-bins.yml"
  run bare "$BATS_TEST_TMPDIR/gh2"
  assert_line 'workflows/main-bins.yml publish: deploy-half-* downloads with no retry'
}

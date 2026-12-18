#!/usr/bin/env bats
# .github/actions/queue-bin/action.yml: a failed artifact download runs once more before the shard
# fails. A transient ECONNRESET listing the artifacts redded unit 18/48 before any test ran
# (merge_group run 49479886951, ar-9753). No runner here, so the test reads the steps' shape.

bats_require_minimum_version 1.5.0

setup() {
  load '../vendor/bats-support/load'
  load '../vendor/bats-assert/load'
  SUBJECT="$BATS_TEST_DIRNAME/../../.github/actions/queue-bin/action.yml"
}

# retries <action.yml>: exit 0 when the download is tried, then tried once more only on a failure,
# the second try is not allowed to fail, and the chmod runs after both; else print what is wrong.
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
chmod = [i for i, s in enumerate(steps) if "chmod" in str(s.get("run", ""))]
if not chmod or chmod[0] < dl[1]:
    sys.exit("the chmod must run after both downloads")
EOF
}

@test "the download runs a second time only when the first fails, and a second failure fails the job" {
  run retries "$SUBJECT"
  assert_success
  assert_output ''
}

@test "a copy with one download, or a retry that may fail, is caught" {
  # Negative controls: the action as it was before ar-9753, and a retry with continue-on-error.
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
yaml.safe_dump(doc, open(sys.argv[2], "w"))
EOF
  run retries "$one"
  assert_failure
  assert_output --partial 'want 2 download steps, got 1'
  run retries "$soft"
  assert_failure
  assert_output --partial 'must fail the job'
}

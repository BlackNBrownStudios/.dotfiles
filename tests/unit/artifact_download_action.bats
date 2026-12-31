#!/usr/bin/env bats
# .github/actions/artifact-download/action.yml: a failed artifact download runs once more before the job
# fails. A transient ECONNRESET listing the artifacts redded unit 18/48 before any test ran (merge_group
# run 49479886951, ar-9753). A download can also exit 0 short: a partial fleet-bin left day-log missing and
# day_log.bats failed 127 (run 52890076763, job 163741047827, ar-12659), so with a manifest each try is
# checked against it. No runner here, so the test reads the steps' shape and plays them, each download's
# result scripted and each run step (the real check.sh) run on the files the download left.

bats_require_minimum_version 1.5.0

setup() {
  load '../vendor/bats-support/load'
  load '../vendor/bats-assert/load'
  GH="$BATS_TEST_DIRNAME/../../.github"
  SUBJECT="$GH/actions/artifact-download/action.yml"
}

# retries <action.yml>: exit 0 when the download is tried, then tried once more on a failure, and the
# second try is not allowed to fail; else print what is wrong.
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
if "steps.%s.outcome == 'failure'" % first["id"] not in str(second.get("if")):
    sys.exit("the second download must run when the first failed, got if: %r" % second.get("if"))
if second.get("continue-on-error"):
    sys.exit("the second download must fail the job when it fails")
if first.get("with") != second.get("with"):
    sys.exit("the two downloads must fetch the same artifact to the same path")
EOF
}

# play <action.yml> <manifest> <result>...: run the action's steps as the runner does, in a scratch
# workspace of its own, and print the downloads tried and the action's result. Each download takes the next scripted
# result: ok writes the artifact (a, b and, with a manifest, their sums), short writes it without b (what
# run 52890076763 got), ECONNRESET fails and writes nothing. A run step runs its script with its env, the
# inputs filled in. A step's `if` without a status function runs only while no step has failed;
# continue-on-error turns a failed outcome into a passed conclusion.
play() {
  python3 -I - "$(mktemp -d "$BATS_TEST_TMPDIR/ws.XXXXXX")" "$@" <<'EOF'
import hashlib, os, re, subprocess, sys, yaml
ws, action, manifest, results = sys.argv[1], sys.argv[2], sys.argv[3], list(sys.argv[4:])
steps = yaml.safe_load(open(action))["runs"]["steps"]
inputs = {"name": "fleet-bin", "pattern": "", "merge-multiple": "false", "path": "bin", "run-id": "1",
          "github-token": "", "manifest": manifest}
os.makedirs(os.path.join(ws, "bin"), exist_ok=True)
full = {"a": b"agent-queue\n", "b": b"day-log\n"}

def download(result):
    if result == "ECONNRESET":
        return "failure"
    files = dict(full) if result == "ok" else {"a": full["a"]}
    for n, data in files.items():
        open(os.path.join(ws, "bin", n), "wb").write(data)
    if manifest:
        sums = "".join("%s  %s\n" % (hashlib.sha256(d).hexdigest(), n) for n, d in full.items())
        open(os.path.join(ws, "bin", manifest), "w").write(sums)
    return "success"

def fill(v):
    return re.sub(r"\$\{\{\s*inputs\.([\w-]+)\s*\}\}", lambda m: inputs[m[1]], str(v))

def holds(cond):
    e = re.sub(r"steps\.([\w-]+)\.outcome", lambda m: repr(outcome.get(m[1], "")), cond)
    e = re.sub(r"inputs\.([\w-]+)", lambda m: repr(inputs[m[1]]), e)
    e = e.replace("&&", " and ").replace("||", " or ")
    if re.search(r"[\w-]+\(|\$\{\{", e):
        sys.exit("unsupported if: %r" % cond)
    return eval(e, {"__builtins__": {}})

outcome, failed, tried = {}, False, 0
for s in steps:
    runs = not failed and (s.get("if") is None or holds(s["if"]))
    if not runs:
        if s.get("id"):
            outcome[s["id"]] = "skipped"
        continue
    if str(s.get("uses", "")).startswith("actions/download-artifact@"):
        if not results:
            sys.exit("a download ran with no scripted result")
        tried += 1
        out = download(results.pop(0))
    elif "run" in s:
        env = dict(os.environ, GITHUB_ACTION_PATH=os.path.dirname(os.path.abspath(action)),
                   **{k: fill(v) for k, v in (s.get("env") or {}).items()})
        out = "success" if subprocess.run(["bash", "-c", s["run"]], cwd=ws, env=env).returncode == 0 else "failure"
    else:
        sys.exit("unsupported step: %r" % s)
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

@test "the download runs a second time when the first fails, and a second failure fails the job" {
  run retries "$SUBJECT"
  assert_success
  assert_output ''
}

@test "an injected ECONNRESET on the first try passes on the retry; two fail the job; a first success skips it" {
  run play "$SUBJECT" '' ECONNRESET ok
  assert_output '2 success'
  run play "$SUBJECT" '' ECONNRESET ECONNRESET
  assert_output '2 failure'
  run play "$SUBJECT" '' ok
  assert_output '1 success'
}

@test "with a manifest, a download that exits 0 short takes the retry, and a short retry fails the job" {
  run play "$SUBJECT" fleet-bin.sha256 ok
  assert_output '1 success'
  run play "$SUBJECT" fleet-bin.sha256 short ok
  assert_output --partial '2 success'
  run play "$SUBJECT" fleet-bin.sha256 short short
  assert_output --partial '::error::artifact-download: the download does not match fleet-bin.sha256'
  assert_line '2 failure'
  run play "$SUBJECT" fleet-bin.sha256 ECONNRESET short
  assert_line '2 failure'
  run play "$SUBJECT" fleet-bin.sha256 short ECONNRESET
  assert_line '2 failure'
}

@test "a copy with one download, a retry that may fail, or no check of the download is caught" {
  # Negative controls: one plain download (the shape before ar-9753), a retry with continue-on-error, and
  # the shape before ar-12659 (no check), where a short download passed.
  local one="$BATS_TEST_TMPDIR/one.yml" soft="$BATS_TEST_TMPDIR/soft.yml" blind="$BATS_TEST_TMPDIR/blind.yml"
  python3 -I - "$SUBJECT" "$one" "$soft" "$blind" <<'EOF'
import copy, sys, yaml
doc = yaml.safe_load(open(sys.argv[1]))
blind = copy.deepcopy(doc)
blind["runs"]["steps"] = [s for s in blind["runs"]["steps"] if "manifest" not in str(s.get("if"))]
yaml.safe_dump(blind, open(sys.argv[4], "w"))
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
  run play "$one" '' ECONNRESET ok
  assert_output '1 failure'
  run retries "$soft"
  assert_failure
  assert_output --partial 'must fail the job'
  run play "$soft" '' ECONNRESET ECONNRESET
  assert_output '2 success'
  run play "$blind" fleet-bin.sha256 short
  assert_output '1 success'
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

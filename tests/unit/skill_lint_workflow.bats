#!/usr/bin/env bats
# .github/workflows/skill-lint.yml runs ci-fresh-workspace before its sparse checkout on a
# self-hosted runner: a Unity repo calls it on slots that keep a warm Unity tree, and the playground's
# test_light_runs_on.py trusts this workflow to do it (CALLS_FRESH).

setup() {
  load '../vendor/bats-support/load'
  load '../vendor/bats-assert/load'
  WF="$BATS_TEST_DIRNAME/../../.github/workflows/skill-lint.yml"
}

# first_step FILE -> the first step item of the skills job, comments dropped, one line per key.
first_step() {
  awk '/^    steps:$/ {s=1; next} s && /^      #/ {next} s && /^      - / {n++} n==1 {print} n==2 {exit}' "$1"
}

@test "the skill lint's first step is ci-fresh-workspace alone, on self-hosted runners only" {
  run first_step "$WF"
  assert_success
  assert_equal "$(printf "%s\n" "${lines[@]}" | sed -E "s/^ +(- )?//" | sort | tr "\n" "|")" "if: runner.environment == 'self-hosted'|name: Fresh workspace|run: ci-fresh-workspace|"
}

@test "first_step reads the first step, not a later one" {
  printf '    steps:\n      # c\n      - uses: actions/checkout@v4\n      - name: Fresh workspace\n        run: ci-fresh-workspace\n' > "$BATS_TEST_TMPDIR/wf.yml"
  run first_step "$BATS_TEST_TMPDIR/wf.yml"
  refute_line --partial "ci-fresh-workspace"
}

# A repo var set with fromJSON in mind holds a JSON string ("ubuntu-24.04" with its quotes); a
# reusable workflow that toJSON()s it again asks for a runner labelled with literal quotes, and the
# job queues forever (skill lint on every dotfiles PR, 2026-12-08).
@test "every reusable workflow's runs-on reads a JSON string as JSON, like a JSON list" {
  local wf=$BATS_TEST_DIRNAME/../../.github/workflows f line n=0
  for f in "$wf"/*.yml; do
    while IFS= read -r line; do
      n=$((n + 1))
      [[ $line == *"startsWith(inputs.runs-on"*", '\"')"* ]] || fail "$(basename "$f") toJSON()s a JSON string runs-on again: $line"
    done < <(grep -E '^ +runs-on: .*inputs\.runs-on' "$f")
  done
  ((n >= 4)) || fail "found $n runs-on lines that read inputs.runs-on, expected at least 4"
}

# blob:none makes `git checkout` fetch blobs lazily, a fetch actions/checkout never retries: one GitHub
# 503 there failed a merge_group run with no code fault (run 50833315753, ar-11027). The sparse checkout
# may fail, a warning says so, and one more checkout with the same inputs runs only then. The inputs are
# written out twice (a Forgejo caller, no anchor), so this keeps the copies equal.
@test "the skill lint retries its blob:none checkout once, with the same inputs" {
  run python3 - "$WF" <<'PY'
import sys, yaml
steps = yaml.safe_load(open(sys.argv[1]))["jobs"]["skills"]["steps"]
first = next(s for s in steps if s.get("uses", "").startswith("actions/checkout@") and s.get("with", {}).get("filter") == "blob:none")
assert first.get("id") == "checkout", "the blob:none checkout has no id: checkout"
assert first.get("continue-on-error") is True, "the first checkout fails the job on one 503"
assert first.get("timeout-minutes"), "the first checkout has no per-attempt cap, so a stall eats the retry's time"
rest = steps[steps.index(first) + 1:]
gated = [s for s in rest if s.get("if") == "steps.checkout.outcome != 'success'"]
retry = [s for s in gated if s.get("uses") == first["uses"]]
assert len(retry) == 1, f"want one retry gated on the first's outcome, got {len(retry)}"
assert any("::warning::" in s.get("run", "") for s in gated), "a rescued checkout leaves no warning"
assert retry[0]["with"] == first["with"], "the retry's inputs differ from the first checkout's"
assert "continue-on-error" not in retry[0], "a failed retry must fail the job"
print("ok")
PY
  assert_success
  assert_output "ok"
}

# A GitHub-hosted caller (game-engine) reaches no LAN registry and holds no registry secret, so the
# registry default failed it at fleet-bin (review of #7554). Each fronts mode gets skill-drift by one
# step, build among them, and a value that is none of them fails the job by name instead of linting
# with no binary.
@test "the skill lint gets skill-drift by one step per fronts mode, build included, and names an unknown one" {
  run python3 - "$WF" <<'PY'
import sys, yaml
steps = yaml.safe_load(open(sys.argv[1]))["jobs"]["skills"]["steps"]
modes = ("registry", "artifact", "build")
for m in modes:
    n = sum(1 for s in steps if s.get("if") == f"inputs.fronts == '{m}'")
    assert n == 1, f"fronts {m}: want one step, got {n}"
guard = [s for s in steps if "::error::" in s.get("run", "") and all(f"inputs.fronts != '{m}'" in s.get("if", "") for m in modes)]
assert len(guard) == 1, "no step fails an unknown fronts value"
build = next(s for s in steps if s.get("if") == "inputs.fronts == 'build'")
assert "sparse-checkout disable" in build["run"], "build runs on the sparse checkout, which lacks fleet's build inputs"
assert "target/release/skill-drift" in build["run"], "build leaves no binary where .local/bin/skill-drift links"
# The binary is built in docker but run on the host: an image on a newer Debian than the hosted runner
# links a glibc the runner lacks (review of f165d720), so the tag names bookworm.
assert '"rust:$toolchain-bookworm"' in build["run"], "build's rust image is not pinned to bookworm (glibc 2.36)"
print("ok")
PY
  assert_success
  assert_output "ok"
}

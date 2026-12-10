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

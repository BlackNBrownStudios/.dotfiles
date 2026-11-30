#!/usr/bin/env bats
# tests/fail-before.sh: a fix's new or changed bats tests must fail on the merge base, and not from a
# missing command, file or helper (tests/fail-before.patterns). Each case builds a fixture repo with a
# base commit and a head commit and runs the copy of the script in it (ar-6674).

bats_require_minimum_version 1.5.0

setup() {
  load '../vendor/bats-support/load'
  load '../vendor/bats-assert/load'
  SRC="$BATS_TEST_DIRNAME/.."
  FIX="$BATS_TEST_TMPDIR/repo"
  export HOME="$BATS_TEST_TMPDIR/home" GIT_CONFIG_NOSYSTEM=1
  mkdir -p "$HOME" "$FIX/tests/unit" "$FIX/bin"
  cp "$SRC/fail-before.sh" "$SRC/fail-before.patterns" "$FIX/tests/"
  # The real bats, git-ignored as in the repo, so the script runs real TAP.
  ln -s "$(cd "$SRC/vendor" && pwd)" "$FIX/tests/vendor"
  printf 'tests/vendor\n' >"$FIX/.gitignore"
  # The subject: sum.sh subtracts, the bug a fix's test reproduces.
  printf '#!/bin/sh\necho $(($1 - $2))\n' >"$FIX/bin/sum.sh"
  chmod +x "$FIX/bin/sum.sh"
  printf '@test "an old case that fails on base" {\n  [ 1 -eq 2 ]\n}\n\n@test "an old case" {\n  true\n}\n' >"$FIX/tests/unit/old.bats"
  git -C "$FIX" init -q -b main
  commit base
  git -C "$FIX" branch base
}

commit() { git -C "$FIX" add -A && git -C "$FIX" -c user.name=t -c user.email=t@t commit -qm "$1"; }

# fail_before: the fixture's copy against its base, with the outer bats run's own variables cleared
fail_before() { env -u BATS_TEST_FILENAME -u BATS_TEST_DIRNAME -u BATS_TEST_NAME -u BATS_TMPDIR -u BATS_RUN_TMPDIR "$FIX/tests/fail-before.sh" "$@" base; }

@test "a new test that fails on base for a real assertion passes the check" {
  printf '#!/bin/sh\necho $(($1 + $2))\n' >"$FIX/bin/sum.sh"
  # A name with escaped quotes and regex characters: bats --filter reads it as written, TAP unescaped.
  printf '@test "sum adds (the \\"fix\\")" {\n  run "$BATS_TEST_DIRNAME/../../bin/sum.sh" 1 2\n  [ "$output" = 3 ]\n}\n' >"$FIX/tests/unit/sum.bats"
  commit fix
  run fail_before
  assert_success
  assert_output --partial 'fail-before: tests/unit/sum.bats: "sum adds (the "fix")": fails on base for the bug'"'"'s reason'
  assert_output --partial 'fail-before: ok, 1 of 1 new or changed tests fail on base'
  # The fixture's worktree of the base is gone.
  run git -C "$FIX" worktree list
  assert_equal "${#lines[@]}" 1
}

@test "a new test that passes on base fails the check" {
  printf '@test "sum runs" {\n  run "$BATS_TEST_DIRNAME/../../bin/sum.sh" 1 2\n  [ "$status" -eq 0 ]\n}\n' >"$FIX/tests/unit/sum.bats"
  commit fix
  run fail_before
  assert_failure 1
  assert_output --partial '"sum runs": passed on base'
  assert_output --partial 'fail-before: none of the 1 new or changed tests fails on base'
}

@test "a new test that fails on base only because its command is missing fails the check" {
  printf '#!/bin/sh\necho 3\n' >"$FIX/bin/sum2"
  chmod +x "$FIX/bin/sum2"
  printf '@test "sum2 adds" {\n  PATH="$BATS_TEST_DIRNAME/../../bin:$PATH" run sum2 1 2\n  [ "$output" = 3 ]\n}\n' >"$FIX/tests/unit/sum2.bats"
  commit fix
  run fail_before
  assert_failure 1
  assert_output --partial '"sum2 adds": fails on base from a missing piece, which does not count:'
  assert_output --partial 'command not found'
  # Negative control: with that pattern gone from the list, the same failure counts.
  sed -i '/command not found/d' "$FIX/tests/fail-before.patterns"
  run fail_before
  assert_success
  assert_output --partial '"sum2 adds": fails on base for the bug'
}

@test "a new test that fails on base only because its helper is missing fails the check" {
  mkdir -p "$FIX/tests/helpers"
  printf 'want() { [ "$1" = "$2" ]; }\n' >"$FIX/tests/helpers/want.bash"
  printf 'setup() {\n  load ../helpers/want\n}\n\n@test "sum adds, by the helper" {\n  run "$BATS_TEST_DIRNAME/../../bin/sum.sh" 1 2\n  want "$output" 3\n}\n' >"$FIX/tests/unit/sum.bats"
  commit fix
  run fail_before
  assert_failure 1
  assert_output --partial '"sum adds, by the helper": fails on base from a missing piece, which does not count: bats_load_safe: Could not find'
}

@test "only the cases the diff touches count: an old case red on base does not pass the check" {
  sed -i 's/^  true$/  [ -n x ]/' "$FIX/tests/unit/old.bats"
  commit "edit one case"
  run fail_before
  assert_failure 1
  assert_output --partial '"an old case": passed on base'
  refute_output --partial 'an old case that fails on base'
  # A change outside every case (a new setup) counts each case in the file, the red one too.
  git -C "$FIX" checkout -q base -- tests/unit/old.bats
  printf 'setup() {\n  :\n}\n\n' | cat - "$FIX/tests/unit/old.bats" >"$BATS_TEST_TMPDIR/old" && mv "$BATS_TEST_TMPDIR/old" "$FIX/tests/unit/old.bats"
  commit "a setup only"
  run fail_before
  assert_success
  assert_output --partial '"an old case that fails on base": fails on base for the bug'
}

@test "a one-line case counts, and a failure that only quotes a structural phrase is the bug" {
  printf '#!/bin/sh\necho $(($1 + $2))\n' >"$FIX/bin/sum.sh"
  printf '@test "sum adds, on one line" { run "$BATS_TEST_DIRNAME/../../bin/sum.sh" 1 2; [ "$output" = 3 ]; }\n' >"$FIX/tests/unit/one.bats"
  printf '@test "sum adds, said in words" {\n  run "$BATS_TEST_DIRNAME/../../bin/sum.sh" 1 2\n  echo "want 3, not a command not found or a wrong sum: $output"\n  [ "$output" = 3 ]\n}\n' >"$FIX/tests/unit/words.bats"
  commit fix
  run fail_before
  assert_success
  assert_output --partial '"sum adds, on one line": fails on base for the bug'
  assert_output --partial '"sum adds, said in words": fails on base for the bug'
}

@test "a diff that only deletes a case is nothing to check" {
  printf '@test "an old case" {\n  true\n}\n' >"$FIX/tests/unit/old.bats"
  commit "drop a case"
  run fail_before
  assert_success
  assert_output --partial 'fail-before: tests/unit/old.bats: no new or changed case'
  assert_output --partial 'fail-before: no new or changed case: nothing to check'
}

@test "no new or changed test file is nothing to check, and --files lists the files" {
  echo x >"$FIX/README"
  commit docs
  run fail_before
  assert_success
  assert_output 'fail-before: no new or changed test file under tests/unit or tests/integ'
  run fail_before --files
  assert_success
  assert_output ''
  printf '@test "x" {\n  true\n}\n' >"$FIX/tests/unit/x.bats"
  commit test
  run fail_before --files
  assert_output 'tests/unit/x.bats'
}

# fix_step <title>: tests.yml's "A fix pull request?" step against a stub curl that serves <title>
fix_step() {
  python3 -I -c 'import sys, yaml
steps = yaml.safe_load(open(sys.argv[1]))["jobs"]["fail-before"]["steps"]
print([s for s in steps if s.get("id") == "fix"][0]["run"])' "$SRC/../.github/workflows/tests.yml" >"$BATS_TEST_TMPDIR/fix.sh"
  mkdir -p "$BATS_TEST_TMPDIR/bin"
  printf '#!/bin/sh\nprintf "{\\"title\\": \\"%%s\\"}" "$STUB_TITLE"\n' >"$BATS_TEST_TMPDIR/bin/curl"
  chmod +x "$BATS_TEST_TMPDIR/bin/curl"
  : >"$BATS_TEST_TMPDIR/out"
  PATH="$BATS_TEST_TMPDIR/bin:$PATH" STUB_TITLE=$1 GITHUB_OUTPUT="$BATS_TEST_TMPDIR/out" bash -e "$BATS_TEST_TMPDIR/fix.sh" >/dev/null
  cat "$BATS_TEST_TMPDIR/out"
}

@test "the fail-before job checks a fix pull request only, and every later step waits on that" {
  for t in 'fix(ci): a' 'fix: a' 'fix!: a'; do
    run fix_step "$t"
    assert_output 'run=true'
  done
  for t in 'ci(ci): a' 'feat(fix): a' 'fixup: a' 'docs: fix a'; do
    run fix_step "$t"
    assert_output ''
  done
  run python3 -I -c 'import sys, yaml
steps = yaml.safe_load(open(sys.argv[1]))["jobs"]["fail-before"]["steps"]
for s in steps[1:]:
    print(s.get("if", "-"))' "$SRC/../.github/workflows/tests.yml"
  assert_success
  refute_line --regexp "^(-|.*always\\(\\).*)$"
  [[ "$output" == *"steps.files.outputs.run == 'true'"* ]] || fail "no step gated on the file list: $output"
}

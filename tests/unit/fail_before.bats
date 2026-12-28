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
  mkdir -p "$FIX/.local/lib" && cp "$SRC/../.local/lib/crate-links.sh" "$FIX/.local/lib/"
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

@test "the first file with a case that fails on base settles the check, and the files after it are not run" {
  printf '#!/bin/sh\necho $(($1 + $2))\n' >"$FIX/bin/sum.sh"
  printf '@test "sum adds" {\n  run "$BATS_TEST_DIRNAME/../../bin/sum.sh" 1 2\n  [ "$output" = 3 ]\n}\n' >"$FIX/tests/unit/a_sum.bats"
  printf '@test "b runs" {\n  touch "%s/b-ran"\n}\n' "$BATS_TEST_TMPDIR" >"$FIX/tests/unit/b_later.bats"
  commit fix
  run fail_before
  assert_success
  assert_output --partial 'fail-before: tests/unit/a_sum.bats settles the check, so the files after it are not run'
  assert_output --partial 'fail-before: ok, 1 of 1 new or changed tests fail on base'
  assert_output --partial '(1 of 2 changed file(s) run)'
  [ ! -e "$BATS_TEST_TMPDIR/b-ran" ] || fail "b_later.bats ran after a_sum.bats settled the check"
}

@test "a first file that only passes on base does not settle the check: the next file runs, and its real failure counts" {
  printf '#!/bin/sh\necho $(($1 + $2))\n' >"$FIX/bin/sum.sh"
  printf '@test "a runs" {\n  touch "%s/a-ran"\n}\n' "$BATS_TEST_TMPDIR" >"$FIX/tests/unit/a_first.bats"
  printf '@test "sum adds" {\n  run "$BATS_TEST_DIRNAME/../../bin/sum.sh" 1 2\n  [ "$output" = 3 ]\n}\n' >"$FIX/tests/unit/b_sum.bats"
  commit fix
  run fail_before
  assert_success
  [ -e "$BATS_TEST_TMPDIR/a-ran" ] || fail "a_first.bats did not run"
  assert_output --partial '"a runs": passed on base'
  assert_output --partial 'fail-before: tests/unit/b_sum.bats: "sum adds": fails on base for the bug'
  assert_output --partial 'fail-before: ok, 1 of 2 new or changed tests fail on base'
  assert_output --partial '(2 of 2 changed file(s) run)'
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

@test "a tracked link into a crate's build runs on base through the base's own build, never this checkout's (ar-8489)" {
  # The agent-queue shape: .local/bin/q links to a git-ignored build, so a fresh worktree of the base
  # has the link and no build. The base's build subtracts, the bug; this checkout's, the fix, adds.
  mkdir -p "$FIX/.local/bin" "$FIX/.local/src/target/release" "$BATS_TEST_TMPDIR/base-build/.local/src/target/release"
  ln -s ../src/target/release/q "$FIX/.local/bin/q"
  printf 'target/\n' >>"$FIX/.gitignore"
  commit link
  git -C "$FIX" branch -f base
  printf '#!/bin/sh\necho $(($1 - $2))\n' >"$BATS_TEST_TMPDIR/base-build/.local/src/target/release/q"
  printf '#!/bin/sh\necho $(($1 + $2))\n' >"$FIX/.local/src/target/release/q"
  chmod +x "$BATS_TEST_TMPDIR/base-build/.local/src/target/release/q" "$FIX/.local/src/target/release/q"
  printf '@test "q adds" {\n  run "$BATS_TEST_DIRNAME/../../.local/bin/q" 1 2\n  [ "$output" = 3 ]\n}\n' >"$FIX/tests/unit/q.bats"
  commit fix
  FAIL_BEFORE_BASE_BUILD=$BATS_TEST_TMPDIR/base-build run fail_before
  assert_success
  assert_output --partial '"q adds": fails on base for the bug'"'"'s reason'
  refute_output --partial 'borrows'
  # Negative control: with no base build named, the base's link dangles even though this checkout
  # has a build, which does not count.
  run fail_before
  assert_failure 1
  assert_output --partial '"q adds": fails on base from a missing piece, which does not count:'
  assert_output --partial 'fail-before: no base build at FAIL_BEFORE_BASE_BUILD (unset)'
}

@test "a new test that fails on base only because a file it loads from outside tests/ is missing fails the check" {
  # A file outside tests/ is code under test, so the base runs without the head's copy.
  printf 'want() { [ "$1" = "$2" ]; }\n' >"$FIX/bin/want.bash"
  printf 'setup() {\n  load ../../bin/want\n}\n\n@test "sum adds, by the helper" {\n  run "$BATS_TEST_DIRNAME/../../bin/sum.sh" 1 2\n  want "$output" 3\n}\n' >"$FIX/tests/unit/sum.bats"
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

@test "a comment changed outside every case counts no case, a bats directive counts each (ar-7879)" {
  printf '# shard-seconds: 5\n' | cat - "$FIX/tests/unit/old.bats" >"$BATS_TEST_TMPDIR/old" && mv "$BATS_TEST_TMPDIR/old" "$FIX/tests/unit/old.bats"
  commit "a declaration only"
  run fail_before
  assert_success
  assert_output --partial 'fail-before: tests/unit/old.bats: no new or changed case'
  refute_output --partial 'an old case that fails on base'
  # The negative control: a bats directive changes which cases run, so it counts like a setup.
  printf '# bats file_tags=slow\n' | cat - "$FIX/tests/unit/old.bats" >"$BATS_TEST_TMPDIR/old" && mv "$BATS_TEST_TMPDIR/old" "$FIX/tests/unit/old.bats"
  commit "a directive"
  run fail_before
  assert_success
  assert_output --partial '"an old case that fails on base": fails on base for the bug'
}

@test "a one-line case counts, and a failure that only quotes a structural phrase is the bug" {
  printf '#!/bin/sh\necho $(($1 + $2))\n' >"$FIX/bin/sum.sh"
  # One file: the check stops after the first file with a case that fails on base, and both verdicts are the subject.
  { printf '@test "sum adds, on one line" { run "$BATS_TEST_DIRNAME/../../bin/sum.sh" 1 2; [ "$output" = 3 ]; }\n\n'
    printf '@test "sum adds, said in words" {\n  run "$BATS_TEST_DIRNAME/../../bin/sum.sh" 1 2\n  echo "want 3, not a command not found or a wrong sum: $output"\n  [ "$output" = 3 ]\n}\n'; } >"$FIX/tests/unit/one.bats"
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

# jobs_step <event> <title> <test files> <crates> [notes files]: tests.yml's picks step that decides
# the rust, notes and fail-before jobs, run with the real fleet-bin.sh against stubs: curl serves <title> (or fails, with
# STUB_CURL_FAIL set, so the step falls back to EVENT_TITLE), tests/fail-before.sh --files prints
# <test files>, tests/pick.sh rust prints <crates>, tests/pick.sh notes prints [notes files]
# (default: one file) and tests/pick.sh ui one file, and git diff exits STUB_DIFF_RC (default 0, the
# fronts' inputs unchanged) only for diff --quiet HEAD^1 HEAD -- and what fleet-bin.sh inputs prints;
# any other args exit 2 (ar-10177). The args, one a line, are in $BATS_TEST_TMPDIR/git-args. JOBS_SED,
# when set, is a sed script applied to the extracted step, which must change it. Prints the outputs
# that decide the three jobs.
jobs_step() {
  local w=$BATS_TEST_TMPDIR/w
  mkdir -p "$BATS_TEST_TMPDIR/bin" "$w/tests" "$w/.github/actions/fleet-bin"
  cp "$SRC/../.github/actions/fleet-bin/fleet-bin.sh" "$w/.github/actions/fleet-bin/"
  cp "$SRC/needs.sh" "$w/tests/"
  python3 -I -c 'import sys, yaml
steps = yaml.safe_load(open(sys.argv[1]))["jobs"]["picks"]["steps"]
print([s for s in steps if s.get("id") == "jobs"][0]["run"])' "$SRC/../.github/workflows/tests.yml" >"$w/jobs.sh"
  if [ -n "${JOBS_SED-}" ]; then
    sed "$JOBS_SED" "$w/jobs.sh" >"$w/jobs.sed"
    ! cmp -s "$w/jobs.sh" "$w/jobs.sed" || { echo "jobs_step: JOBS_SED changed nothing: $JOBS_SED" >&2; return 3; }
    mv "$w/jobs.sed" "$w/jobs.sh"
  fi
  printf '#!/bin/sh\n[ -z "$STUB_CURL_FAIL" ] || exit 22\nprintf "{\\"title\\": \\"%%s\\"}" "$STUB_TITLE"\n' >"$BATS_TEST_TMPDIR/bin/curl"
  printf '#!/bin/sh\necho "rust: the stub pick" >&2\ncase "$1" in notes) printf "%%s" "$STUB_NOTES";; ui) printf "%%s" ui/a.bats;; *) printf "%%s" "$STUB_CRATES";; esac\n' >"$w/tests/pick.sh"
  printf '#!/bin/sh\n[ "$1" = --files ] || exit 2\nprintf "%%s" "$STUB_FILES"\n' >"$w/tests/fail-before.sh"
  { printf '%s\n' diff --quiet 'HEAD^1' HEAD --; "$SRC/../.github/actions/fleet-bin/fleet-bin.sh" inputs; } >"$BATS_TEST_TMPDIR/git-want"
  rm -f "$BATS_TEST_TMPDIR/git-args"
  printf '#!/bin/sh\nprintf "%%s\\n" "$@" >"%s/git-args"\ncmp -s "%s/git-args" "%s/git-want" || { echo "git stub: not the fronts diff: $*" >&2; exit 2; }\nexit "${STUB_DIFF_RC:-0}"\n' \
    "$BATS_TEST_TMPDIR" "$BATS_TEST_TMPDIR" "$BATS_TEST_TMPDIR" >"$BATS_TEST_TMPDIR/bin/git"
  chmod +x "$BATS_TEST_TMPDIR/bin/curl" "$BATS_TEST_TMPDIR/bin/git" "$w/tests/pick.sh" "$w/tests/fail-before.sh"
  : >"$BATS_TEST_TMPDIR/out"
  (cd "$w" && PATH="$BATS_TEST_TMPDIR/bin:$PATH" GITHUB_EVENT_NAME=$1 STUB_TITLE=$2 STUB_FILES=$3 STUB_CRATES=$4 STUB_NOTES=${5-unit/n.bats} \
    GITHUB_OUTPUT="$BATS_TEST_TMPDIR/out" GITHUB_STEP_SUMMARY=/dev/null RUNNER_TEMP=$BATS_TEST_TMPDIR bash -e jobs.sh >/dev/null)
  grep -E "${JOBS_OUT:-^(rust|notes|fail-before|idle)=}" "$BATS_TEST_TMPDIR/out"
}

@test "a case that skips without NOTES_BIN is checked against the notes it names" {
  unset NOTES_BIN
  # The stub stands for the built notes: it holds the bug (prints old), as the base does.
  printf '#!/bin/sh\necho old\n' >"$FIX/bin/notes"
  chmod +x "$FIX/bin/notes"
  printf '@test "notes says new" {\n  [ -n "${NOTES_BIN:-}" ] || skip "NOTES_BIN names no built notes"\n  run "$NOTES_BIN"\n  [ "$output" = new ]\n}\n' >"$FIX/tests/unit/notes_case.bats"
  commit fix
  run fail_before
  assert_failure 1
  assert_output --partial '"notes says new": skipped on base'
  NOTES_BIN="$FIX/bin/notes" run fail_before
  assert_success
  assert_output --partial '"notes says new": fails on base for the bug'
  # A path from the checkout's root, as tests.yml passes it, is the same notes (ar-11381).
  NOTES_BIN=bin/notes run fail_before
  assert_success
  assert_output --partial '"notes says new": fails on base for the bug'
}

@test "a NOTES_BIN case that passes on the base says a notes-cli fix needs a Rust test" {
  unset NOTES_BIN
  # The stub holds the fix (prints new), as a notes built from HEAD does.
  printf '#!/bin/sh\necho new\n' >"$FIX/bin/notes"
  chmod +x "$FIX/bin/notes"
  printf '@test "notes says new" {\n  [ -n "${NOTES_BIN:-}" ] || skip "NOTES_BIN names no built notes"\n  run "$NOTES_BIN"\n  [ "$output" = new ]\n}\n' >"$FIX/tests/unit/notes_case.bats"
  commit fix
  NOTES_BIN="$FIX/bin/notes" run fail_before
  assert_failure 1
  assert_output --partial '"notes says new": passed on base'
  assert_output --partial 'prove that fix with a Rust test and change no bats case'
  unset NOTES_BIN
  run fail_before
  refute_output --partial 'prove that fix with a Rust test and change no bats case'
}

@test "the picks job flags a fix whose changed test file reads NOTES_BIN, so fail-before builds notes" {
  local w=$BATS_TEST_TMPDIR/w
  mkdir -p "$w/tests/integ/h"
  # n.bats has the guard itself, h/via.bats loads a helper that has it (as inbox_triage's and agent_land's do),
  # p.bats only quotes the guard, as ci_gate.bats and this file do.
  printf 'setup() {\n  [ -n "${NOTES_BIN:-}" ] || skip "NOTES_BIN names no built notes"\n}\n' >"$w/tests/integ/n.bats"
  printf 'load '"'"'common'"'"'\n' >"$w/tests/integ/h/via.bats"
  # rel.bats loads the same helper double-quoted, by a path under its directory.
  printf 'load "h/common"\n' >"$w/tests/integ/rel.bats"
  printf 'setup() {\n  [ -n "${NOTES_BIN:-}" ] || skip "NOTES_BIN names no built notes"\n}\n' >"$w/tests/integ/h/common.bash"
  printf 'printf %%s '"'"'[ -n "${NOTES_BIN:-}" ] || skip "NOTES_BIN x"'"'"'\n' >"$w/tests/integ/p.bats"
  export JOBS_OUT='^fail-before(-notes)?='
  run jobs_step pull_request 'fix: a' tests/integ/n.bats .local/src/hub-core
  assert_output "$(printf '%s\n' fail-before=true fail-before-notes=true)"
  run jobs_step pull_request 'fix: a' tests/integ/h/via.bats .local/src/hub-core
  assert_output "$(printf '%s\n' fail-before=true fail-before-notes=true)"
  run jobs_step pull_request 'fix: a' tests/integ/rel.bats .local/src/hub-core
  assert_output "$(printf '%s\n' fail-before=true fail-before-notes=true)"
  # The flag is for any changed file that reads it, among others too.
  run jobs_step pull_request 'fix: a' "$(printf 'tests/integ/p.bats\ntests/integ/n.bats')" .local/src/hub-core
  assert_output "$(printf '%s\n' fail-before=true fail-before-notes=true)"
  # Negative controls: a file that only quotes the guard, a file the checkout lacks, a title that is not a fix.
  run jobs_step pull_request 'fix: a' tests/integ/p.bats .local/src/hub-core
  assert_output "$(printf '%s\n' fail-before=true fail-before-notes=)"
  run jobs_step pull_request 'fix: a' tests/integ/gone.bats .local/src/hub-core
  assert_output "$(printf '%s\n' fail-before=true fail-before-notes=)"
  run jobs_step pull_request 'feat: a' tests/integ/n.bats .local/src/hub-core
  assert_output "$(printf '%s\n' fail-before= fail-before-notes=)"
}

@test "the picks job flags a fix whose changed test file needs the pinned toolchain, so fail-before runs it in the rust stage (ar-10674)" {
  local w=$BATS_TEST_TMPDIR/w
  mkdir -p "$w/tests/unit"
  # t.bats checks for the toolchain as prepush_hook.bats does; q.bats only quotes the call in a comment.
  printf 'have_toolchain() { "$REPO/tests/rust.sh" --toolchain-ready; }\n' >"$w/tests/unit/t.bats"
  printf '# "$REPO/tests/rust.sh" --toolchain-ready\n' >"$w/tests/unit/q.bats"
  export JOBS_OUT='^fail-before(-toolchain)?='
  run jobs_step pull_request 'fix: a' tests/unit/t.bats ''
  assert_output "$(printf '%s\n' fail-before=true fail-before-toolchain=true)"
  run jobs_step pull_request 'fix: a' "$(printf 'tests/unit/q.bats\ntests/unit/t.bats')" ''
  assert_output "$(printf '%s\n' fail-before=true fail-before-toolchain=true)"
  # Negative controls: a file that only quotes the call, a title that is not a fix.
  run jobs_step pull_request 'fix: a' tests/unit/q.bats ''
  assert_output "$(printf '%s\n' fail-before=true fail-before-toolchain=)"
  run jobs_step pull_request 'feat: a' tests/unit/t.bats ''
  assert_output "$(printf '%s\n' fail-before= fail-before-toolchain=)"
}

@test "the picks job builds the base's fronts only for a fix that touches what they build from (ar-8489)" {
  export JOBS_OUT='^fail-before-base='
  STUB_DIFF_RC=1 run jobs_step pull_request 'fix: a' tests/unit/x.bats ''
  assert_output 'fail-before-base=true'
  # The step diffs the toolchain and the image the fronts build in, among fleet-bin.sh's inputs.
  run grep -cxE 'tests/(rust-toolchain|Dockerfile)' "$BATS_TEST_TMPDIR/git-args"
  assert_output 2
  # A step that diffs another range, or drops one of the inputs, fails: the stub answers only the
  # fronts' diff (ar-10177).
  JOBS_SED='s/HEAD^1 HEAD --/HEAD~2 HEAD --/' STUB_DIFF_RC=1 run jobs_step pull_request 'fix: a' tests/unit/x.bats ''
  assert_failure
  assert_output --partial 'git stub: not the fronts diff: diff --quiet HEAD~2 HEAD --'
  JOBS_SED='s#fleet-bin.sh inputs)#fleet-bin.sh inputs | grep -vx tests/Dockerfile)#' STUB_DIFF_RC=1 run jobs_step pull_request 'fix: a' tests/unit/x.bats ''
  assert_failure
  assert_output --partial 'git stub: not the fronts diff'
  # Negative controls: inputs unchanged, a fix with no test file, a title that is not a fix.
  run jobs_step pull_request 'fix: a' tests/unit/x.bats ''
  assert_output 'fail-before-base='
  STUB_DIFF_RC=1 run jobs_step pull_request 'fix: a' '' ''
  assert_output 'fail-before-base='
  STUB_DIFF_RC=1 run jobs_step pull_request 'feat: a' tests/unit/x.bats ''
  assert_output 'fail-before-base='
  # A git diff that errors fails the step, never reads as a change or as none.
  STUB_DIFF_RC=128 run jobs_step pull_request 'fix: a' tests/unit/x.bats ''
  assert_failure
  # The base build is fail-before's alone: it waits on picks' flags, and only fail-before needs it.
  run python3 -I -c 'import sys, yaml
jobs = yaml.safe_load(open(sys.argv[1]))["jobs"]
print(jobs["queue-bin-base"]["if"])
print(" ".join(sorted(j for j, v in jobs.items() if "queue-bin-base" in (v.get("needs") or []))))' "$SRC/../.github/workflows/tests.yml"
  assert_output "$(printf '%s\n' "\${{ !cancelled() && needs.image.result == 'success' && needs.picks.outputs.fail-before-base == 'true' && needs.picks.outputs.fail-before-base-cached != 'true' }}" fail-before)"
}

@test "the picks job runs fail-before for a fix pull request that changes a test, and rust for picked crates" {
  local t
  for t in 'fix(ci): a' 'fix: a' 'fix!: a'; do
    run jobs_step pull_request "$t" tests/unit/x.bats .local/src/hub-core
    assert_output "$(printf '%s\n' rust=true notes=true fail-before=true 'idle=[]')"
  done
  # Negative controls: a title that is not a fix, a fix with no test file, a push.
  for t in 'ci(ci): a' 'feat(fix): a' 'fixup: a' 'docs: fix a'; do
    run jobs_step pull_request "$t" tests/unit/x.bats ''
    assert_output "$(printf '%s\n' rust= notes=true fail-before= 'idle=["rust","fail-before"]')"
  done
  run jobs_step pull_request 'fix: a' '' .local/src/hub-core
  assert_output "$(printf '%s\n' rust=true notes=true fail-before= 'idle=["fail-before"]')"
  run jobs_step push '' tests/unit/x.bats .local/src/hub-core
  assert_output "$(printf '%s\n' rust=true notes=true fail-before= 'idle=["fail-before"]')"
  # A failed title read falls back to the event's title, never to an empty one that reads as no fix.
  STUB_CURL_FAIL=1 EVENT_TITLE='fix: a' run jobs_step pull_request '' tests/unit/x.bats ''
  assert_output "$(printf '%s\n' rust= notes=true fail-before=true 'idle=["rust"]')"
  # A notes pick of nothing names notes idle, with or without the other two.
  run jobs_step pull_request 'fix: a' tests/unit/x.bats .local/src/hub-core ''
  assert_output "$(printf '%s\n' rust=true notes= fail-before=true 'idle=["notes","notes-bin"]')"
  run jobs_step pull_request 'ci: a' '' '' ''
  assert_output "$(printf '%s\n' rust= notes= fail-before= 'idle=["rust","notes","notes-bin","fail-before"]')"
  # The four jobs run on exactly those outputs: the gate passes their skip only because picks named
  # them idle, so any other skip condition on them would pass unseen. The bats ones also wait on
  # queue-bin, whose failure the gate reads itself (it needs queue-bin), and notes on notes-bin, which
  # builds the binary its parts download (ar-10283); fail-before waits on its
  # success only when it downloads fleet-bin, not on the fleet-bin-base path (ar-10176). It also
  # needs queue-bin-base, whose skip or failure leaves the base's links dangling, which its verdict names.
  run python3 -I -c 'import sys, yaml
jobs = yaml.safe_load(open(sys.argv[1]))["jobs"]
for j in ("fail-before", "notes", "notes-bin", "rust"):
    pick = "notes" if j == "notes-bin" else j
    gate = {"fail-before": " && (needs.queue-bin.result == \x27success\x27 || needs.picks.outputs.fail-before-base == \x27true\x27)", "notes": " && needs.queue-bin.result == \x27success\x27 && needs.notes-bin.result == \x27success\x27"}.get(j, "")
    want = "${{ !cancelled() && needs.image.result == \x27success\x27%s && needs.picks.outputs.%s == \x27true\x27 }}" % (gate, pick)
    more = {"fail-before": ["queue-bin", "queue-bin-base"], "notes": ["notes-bin", "queue-bin"]}.get(j, [])
    print(j, jobs[j]["if"] == want, sorted(jobs[j]["needs"]) == sorted(["image", "picks"] + more))' "$SRC/../.github/workflows/tests.yml"
  assert_output "$(printf '%s\n' 'fail-before True True' 'notes True True' 'notes-bin True True' 'rust True True')"
}

@test "a bats helper the head adds runs with the cases that load it, so a fix that splits helpers out still fails on base (ar-10550)" {
  printf '#!/bin/sh\necho $(($1 + $2))\n' >"$FIX/bin/sum.sh"
  mkdir -p "$FIX/tests/helpers"
  printf 'sum() { "$BATS_TEST_DIRNAME/../../bin/sum.sh" "$@"; }\n' >"$FIX/tests/helpers/summing.bash"
  printf "load '../helpers/summing'\n\n@test \"sum adds through a helper\" {\n  run sum 1 2\n  [ \"\$output\" = 3 ]\n}\n" >"$FIX/tests/unit/sum.bats"
  commit fix
  run fail_before
  assert_success
  assert_output --partial 'fail-before: tests/unit/sum.bats: "sum adds through a helper": fails on base for the bug'"'"'s reason'
}

# helper_base <line>...: a base whose tests/helpers/summing.bash holds the lines, and the test image's marker set,
# which the run with the base's own helpers needs
helper_base() {
  export COCKPIT_TEST_DISPOSABLE=1
  mkdir -p "$FIX/tests/helpers"
  printf '%s\n' "$@" >"$FIX/tests/helpers/summing.bash"
  commit helper
  git -C "$FIX" branch -f base
}

@test "a fix to a bats helper fails with the base's own helper, though it passes with the head's (ar-10906)" {
  # The helper holds the bug, it subtracts. The fix also splits a helper out, which the base lacks.
  helper_base 'add_up() { echo $(($1 - $2)); }'
  printf 'add_up() { echo $(($1 + $2)); }\n' >"$FIX/tests/helpers/summing.bash"
  printf 'want() { [ "$output" = "$1" ]; }\n' >"$FIX/tests/helpers/want.bash"
  printf "load '../helpers/summing'\nload '../helpers/want'\n\n@test \"the helper adds\" {\n  run add_up 1 2\n  want 3\n}\n" >"$FIX/tests/unit/sum.bats"
  commit fix
  run fail_before
  assert_success
  assert_output --partial 'fail-before: tests/unit/sum.bats: "the helper adds": fails on base for the bug'"'"'s reason with the base'"'"'s own helpers'
  assert_output --partial 'fail-before: ok, 1 of 1 new or changed tests fail on base'
  # The case passes at the head, helper and all.
  run env -u BATS_TEST_FILENAME -u BATS_TEST_DIRNAME -u BATS_TEST_NAME -u BATS_TMPDIR -u BATS_RUN_TMPDIR "$FIX/tests/vendor/bats-core/bin/bats" --tap "$FIX/tests/unit/sum.bats"
  assert_success
  assert_line 'ok 1 the helper adds'
  # Outside the test image the base's helper is never run, and the output names the command that does.
  unset COCKPIT_TEST_DISPOSABLE
  run fail_before
  assert_failure 1
  assert_output --partial 'needs the test image: tests/docker.sh --run tests/fail-before.sh base'
  refute_output --partial "with the base's own helpers"
}

@test "each changed file meets the base's own helper first, and a case that passes with both fails the check (ar-10906)" {
  helper_base 'old() { :; }'
  printf 'old() { :; }\nadd_up() { echo $(($1 + $2)); }\n' >"$FIX/tests/helpers/summing.bash"
  # a_first.bats ends on the head's helper; b_next.bats must not see it in its first run.
  printf "load '../helpers/summing'\n\n@test \"a first\" {\n  old\n}\n" >"$FIX/tests/unit/a_first.bats"
  printf "load '../helpers/summing'\n\n@test \"b next\" {\n  run add_up 1 2\n  [ \"\$output\" = 3 ]\n}\n" >"$FIX/tests/unit/b_next.bats"
  commit fix
  run fail_before
  assert_failure 1
  assert_output --partial '"a first": passed on base with the base'"'"'s own helpers'
  assert_line --partial '"b next": fails on base from a missing piece with the base'"'"'s own helpers, which does not count:'
  assert_line 'fail-before: tests/unit/b_next.bats: "b next": passed on base'
  assert_output --partial 'fail-before: none of the 2 new or changed tests fails on base'
}

@test "a fixture the head adds to a helper is no proof of a fix to code: that diff runs with the head's helpers alone (ar-10906)" {
  helper_base 'WANT='
  printf 'WANT=ok\n' >"$FIX/tests/helpers/summing.bash"
  printf "load '../helpers/summing'\n\n@test \"the fixture is set\" {\n  [ \"\$WANT\" = ok ]\n}\n" >"$FIX/tests/unit/sum.bats"
  printf '#!/bin/sh\necho $(($1 + $2))\n' >"$FIX/bin/sum.sh"
  commit fix
  run fail_before
  assert_failure 1
  assert_output --partial '"the fixture is set": passed on base'
  refute_output --partial "with the base's own helpers"
  # Negative control: with the code change gone the helper is the fix, and the same case counts.
  git -C "$FIX" checkout -q base -- bin/sum.sh
  commit "helper only"
  run fail_before
  assert_success
  assert_output --partial '"the fixture is set": fails on base for the bug'"'"'s reason with the base'"'"'s own helpers'
}

#!/usr/bin/env bats
# tests/lint-dead-fn.py, the match behind tests/lint.sh rule 15: a .local/lib shell function with no caller outside
# tests/ fails unless tests/dead-fn.baseline names it, and a baseline line that no dead function needs fails too
# (ar-10441). Each case builds a small git repo, so the tree's own functions never decide a case.

setup() {
  load '../vendor/bats-support/load'
  load '../vendor/bats-assert/load'
  LINT="$BATS_TEST_DIRNAME/../lint-dead-fn.py"
  R="$BATS_TEST_TMPDIR/repo"
  mkdir -p "$R/.local/lib" "$R/.local/bin" "$R/tests"
  printf '%s\n' 'gone_fn() { :; }' 'used_fn() {' '  gone_fn' '}' >"$R/.local/lib/a.sh"
  printf '%s\n' 'used_fn' >"$R/.local/bin/tool"
  B="$BATS_TEST_TMPDIR/base"
  : >"$B"
}

lint() { git -C "$R" init -q && git -C "$R" add -A && run python3 -I "$LINT" --root "$R" --baseline "$B"; }

@test "a function called from outside tests passes, and one called from another lib function does too" {
  lint
  assert_success
  assert_output ''
}

@test "the negative control: a function nothing calls fails, and adding a caller passes it" {
  printf '%s\n' 'dead_fn() { :; }' >>"$R/.local/lib/a.sh"
  lint
  assert_failure
  assert_output 'dead_fn: defined in .local/lib, called nowhere outside tests/: delete it, or give it a caller'
  printf '%s\n' 'x=$(dead_fn)' >>"$R/.local/bin/tool"
  lint
  assert_success
}

@test "a test, a comment line or a .md file is no caller" {
  printf '%s\n' 'dead_fn() { :; }' >>"$R/.local/lib/a.sh"
  printf '%s\n' 'dead_fn' >"$R/tests/t.bats"
  printf '%s\n' '  # dead_fn is described here' '// dead_fn in a Rust comment' >>"$R/.local/bin/tool"
  printf '%s\n' 'Run `dead_fn`.' >"$R/doc.md"
  lint
  assert_failure
  assert_output --partial 'dead_fn: defined'
}

@test "a longer name is not a call, and a backslash escape ends a word" {
  printf '%s\n' 'pre_fn() { :; }' 'wp_main() { :; }' >>"$R/.local/lib/a.sh"
  printf '%s\n' 'pre_fn_set' "bash -c \"\$lib\"\$'\\nwp_main' x" >>"$R/.local/bin/tool"
  lint
  assert_failure
  assert_output 'pre_fn: defined in .local/lib, called nowhere outside tests/: delete it, or give it a caller'
}

@test "a case arm or a --flag line is not a comment" {
  printf '%s\n' 'chk_fn() { :; }' 'arg_fn() { :; }' >>"$R/.local/lib/a.sh"
  printf '%s\n' '  --retag) chk_fn "$2" ;;' '    --arg s "$(arg_fn)"' >>"$R/.local/bin/tool"
  lint
  assert_success
}

@test "the baseline excuses a dead function, and a line no dead function needs fails" {
  printf '%s\n' 'dead_fn() { :; }' >>"$R/.local/lib/a.sh"
  printf '%s\n' '# why each stays' 'dead_fn  # private: a caller this lint cannot read' >"$B"
  lint
  assert_success
  printf '%s\n' 'used_fn  # stale' 'no_such_fn' >>"$B"
  lint
  assert_failure
  assert_line 'used_fn: in ../base but called now: delete its line'
  assert_line 'no_such_fn: in ../base but gone: delete its line'
}

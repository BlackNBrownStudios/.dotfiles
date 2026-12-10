#!/usr/bin/env bats
# forgejo-token: the one resolution order for the Forgejo API token (env, a worker's token file, rbw).

bats_require_minimum_version 1.5.0

setup() {
  load '../vendor/bats-support/load'
  load '../vendor/bats-assert/load'
  ROOT="$(cd "$BATS_TEST_DIRNAME/../.." && pwd)"
  SANDBOX="$BATS_TEST_TMPDIR"
  export HOME="$SANDBOX/home"; mkdir -p "$HOME/.config/forgejo" "$SANDBOX/bin"
  unset FORGEJO_TOKEN FORGEJO_TOKEN_FILE FORGEJO_TOKEN_ENTRY
  printf '#!/bin/sh\n[ "$1" = get ] && [ -e "%s/rbw-has-$2" ] && echo "rbw-$2"\n' "$SANDBOX" > "$SANDBOX/bin/rbw"
  chmod +x "$SANDBOX/bin/rbw"
  export FORGEJO_TOKEN_RBW="$SANDBOX/bin/rbw"
  T="$ROOT/.local/bin/forgejo-token"
}

@test "env wins over the file and rbw" {
  echo file-tok > "$HOME/.config/forgejo/token"; touch "$SANDBOX/rbw-has-forgejo_repo_admin"
  FORGEJO_TOKEN=env-tok run "$T"
  assert_success; assert_output env-tok
}

@test "a worker's token file wins over rbw, first line only" {
  printf 'file-tok\nsecond\n' > "$HOME/.config/forgejo/token"; touch "$SANDBOX/rbw-has-forgejo_repo_admin"
  run "$T"
  assert_success; assert_output file-tok
}

@test "rbw answers when there is no env and no file, and the entry is a knob" {
  touch "$SANDBOX/rbw-has-forgejo_repo_admin" "$SANDBOX/rbw-has-other"
  run "$T"; assert_success; assert_output rbw-forgejo_repo_admin
  FORGEJO_TOKEN_ENTRY=other run "$T"; assert_success; assert_output rbw-other
}

@test "an empty token file falls through to rbw" {
  : > "$HOME/.config/forgejo/token"; touch "$SANDBOX/rbw-has-forgejo_repo_admin"
  run "$T"
  assert_success; assert_output rbw-forgejo_repo_admin
}

@test "none answers: rc 1 and one line naming all three sources" {
  run --separate-stderr "$T"
  assert_failure 1
  assert_output ''
  [[ "$stderr" == *"FORGEJO_TOKEN unset"* && "$stderr" == *".config/forgejo/token missing or empty"* && "$stderr" == *"rbw forgejo_repo_admin unread"* ]] || fail "stderr: $stderr"
}

@test "a token file with CRLF and trailing spaces gives the bare token" {
  printf 'file-tok \r\n' > "$HOME/.config/forgejo/token"
  run "$T"
  assert_success; assert_output file-tok
}

# Every source holds a marked secret, so any leak of any of them shows in the output.
leak_setup() {
  echo SECRET-file > "$HOME/.config/forgejo/token"; touch "$SANDBOX/rbw-has-forgejo_repo_admin"
  export FORGEJO_TOKEN=SECRET-env
}
no_leak() { [[ "$1" != *SECRET-* && "$1" != *rbw-forgejo* ]] || fail "token leaked: $1"; }

@test "--help and -h print usage, never the token, even with every source set or extra arguments" {
  leak_setup
  for args in "--help" "-h" "--help more"; do
    # shellcheck disable=SC2086 # split on purpose: one case may carry two arguments
    run --separate-stderr "$T" $args
    [ "$status" -eq 0 ] && [[ "$output" == *"usage: forgejo-token"* ]] || fail "[$args] rc $status out: $output"
    no_leak "$output"; no_leak "$stderr"
  done
}

@test "any other argument, alone or with more, prints usage on stderr with rc 2 and echoes neither it nor the token" {
  leak_setup
  for a in x --token "" SECRET-arg; do
    for more in 0 1; do
      if [ "$more" = 1 ]; then run --separate-stderr "$T" "$a" more; else run --separate-stderr "$T" "$a"; fi
      [ "$status" -eq 2 ] && [ -z "$output" ] && [[ "$stderr" == *"usage: forgejo-token"* ]] \
        || fail "[$a, more=$more] rc $status out: $output err: $stderr"
      no_leak "$stderr"
    done
  done
}

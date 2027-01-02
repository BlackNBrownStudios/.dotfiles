#!/usr/bin/env bats
# tests/secret-scan.sh: gitleaks over the lines a pull request adds. Each case builds an origin whose
# base already holds a token, merges a PR branch into it with --no-ff as actions/checkout's merge
# commit is, and scans a depth-2 clone, the lint job's checkout. The tokens are made at run time, so
# this file holds none for the scan of its own PR to find. The --staged cases commit through the real
# .githooks/pre-commit.

bats_require_minimum_version 1.5.0

setup() {
  load '../vendor/bats-support/load'
  load '../vendor/bats-assert/load'
  SUBJECT="$BATS_TEST_DIRNAME/../secret-scan.sh"
  export HOME="$BATS_TEST_TMPDIR/home" GIT_CONFIG_NOSYSTEM=1
  export GIT_AUTHOR_NAME=t GIT_AUTHOR_EMAIL=t@t GIT_COMMITTER_NAME=t GIT_COMMITTER_EMAIL=t@t
  mkdir -p "$HOME"
  O="$BATS_TEST_TMPDIR/origin" C="$BATS_TEST_TMPDIR/clone"
  git init -q -b main "$O"
  printf 'base\n' >"$O/a.txt"
  printf 'old=%s\n' "$(token)" >"$O/old.txt"
  commit base
  git -C "$O" checkout -q -b pr
  printf 'pr\n' >"$O/b.txt"
  commit pr1
}

# token: a fresh GitHub personal access token shape, which gitleaks's github-pat rule matches
token() { local t; t=$(head -c 4096 /dev/urandom | LC_ALL=C tr -dc 'A-Za-z0-9'); printf 'ghp_%s' "${t:0:36}"; }

commit() { git -C "$O" add -A && git -C "$O" commit -qm "$1"; }

# merge_and_scan: main moves on, merges pr with a merge commit, and the script scans a depth-2 clone
merge_and_scan() {
  git -C "$O" checkout -q main
  printf 'main\n' >>"$O/a.txt"
  commit main2
  git -C "$O" merge -q --no-ff pr -m merge
  git clone -q --depth 2 "file://$O" "$C"
  cd "$C"
  run "$SUBJECT"
}

@test "a token the pull request adds fails the scan, named by file and redacted" {
  tok=$(token)
  printf 'tok=%s\n' "$tok" >"$O/c.txt"
  commit pr2
  merge_and_scan
  assert_failure 1
  assert_output --partial 'leaks found: 1'
  assert_output --regexp 'File: +c\.txt'
  refute_output --partial "$tok"
  # The token already on the base is not read again: the shallow PR head is not printed as the whole tree.
  refute_output --partial 'old.txt'
}

@test "a pull request that adds no token passes, though the base holds one" {
  merge_and_scan
  assert_success
  assert_output --partial 'no leaks found'
  # NEGATIVE CONTROL: the same clone scanned without --first-parent prints the shallow PR head as
  # the whole tree, the base's token included.
  run gitleaks git --no-banner --log-opts="HEAD^1..HEAD" .
  assert_failure 1
}

@test "a token marked gitleaks:allow on its line passes" {
  printf 'fixture=%s # gitleaks:allow\n' "$(token)" >"$O/c.txt"
  commit pr2
  merge_and_scan
  assert_success
}

@test "a pull request that brings its own gitleaks config or ignore file is refused" {
  printf 'tok=%s\n' "$(token)" >"$O/c.txt"
  # A catch-all allowlist that gitleaks, left to itself, reads from the scanned tree and passes.
  printf '[allowlist]\nregexes = [".*"]\n' >"$O/.gitleaks.toml"
  commit pr2
  merge_and_scan
  assert_failure 1
  assert_output --partial 'secret-scan: .gitleaks.toml would set'
  rm "$C/.gitleaks.toml"
  printf 'c.txt:github-pat:1\n' >"$C/.gitleaksignore"
  run "$SUBJECT"
  assert_failure 1
  assert_output --partial 'secret-scan: .gitleaksignore would set'
}

# hook_commit: commit the origin's index through this repo's own hooks
hook_commit() {
  run git -C "$O" -c core.hooksPath="$(cd "$BATS_TEST_DIRNAME/../.." && pwd -P)/.githooks" commit -qm staged
}

@test "pre-commit refuses a staged token, named by file and redacted, under color.ui=always too" {
  tok=$(token) head=$(git -C "$O" rev-parse HEAD)
  printf 'tok=%s\n' "$tok" >"$O/c.txt"
  git -C "$O" add c.txt
  for color in auto always; do
    git -C "$O" config color.ui "$color"
    hook_commit
    assert_failure 1
    assert_output --regexp 'File: +c\.txt'
    assert_output --partial 'pre-commit: the secret scan refused'
    refute_output --partial "$tok"
  done
  assert_equal "$(git -C "$O" rev-parse HEAD)" "$head"
}

@test "pre-commit passes a clean index, though the tree and the base hold a token" {
  printf 'tok=%s\n' "$(token)" >"$O/unstaged.txt"
  printf 'more\n' >>"$O/old.txt"
  git -C "$O" add old.txt
  hook_commit
  assert_success
}

@test "pre-commit passes a commit that renames more files than diff.renameLimit" {
  git -C "$O" config diff.renameLimit 1
  for i in 1 2 3; do seq "$i" 7 300 >"$O/f$i"; done
  commit files
  for i in 1 2 3; do git -C "$O" mv "f$i" "moved$i"; printf 'more\n' >>"$O/moved$i"; done
  git -C "$O" add -u
  # the limit is passed: git warns on this diff
  run git -C "$O" diff --staged
  assert_output --partial 'rename detection was skipped'
  hook_commit
  assert_success
}

@test "the staged scan refuses when git cannot read the index, where gitleaks alone passes" {
  cd "$O"
  printf 'not an index\n' >"$BATS_TEST_TMPDIR/bad"
  export GIT_INDEX_FILE="$BATS_TEST_TMPDIR/bad"
  run "$SUBJECT" --staged
  assert_failure 1
  assert_output --partial 'secret-scan: git cannot read the staged diff'
  # NEGATIVE CONTROL: gitleaks reads the failed diff as an empty one. Once this fails, the check can go.
  run gitleaks git --no-banner --staged .
  assert_success
}

@test "the staged scan refuses when gitleaks is not installed" {
  cd "$O"
  mkdir "$BATS_TEST_TMPDIR/bin"
  ln -s "$(command -v git)" "$BATS_TEST_TMPDIR/bin/git"
  run env PATH="$BATS_TEST_TMPDIR/bin" "$BASH" "$SUBJECT" --staged
  assert_failure 1
  assert_output --partial 'secret-scan: gitleaks is not on PATH'
}

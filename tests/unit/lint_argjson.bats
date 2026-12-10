#!/usr/bin/env bats
# tests/lint-argjson.py: the argjson lint behind tests/lint.sh house rule 7. A shell line that hands jq a
# variable as --argjson carries a `# bounded: <why>` marker, or the line is not one this change adds
# (plan why-does-intake-show-humble-pancake P2; the 128 KB argv cap is the P1 failure, #4855).

bats_require_minimum_version 1.5.0

setup() {
  load '../vendor/bats-support/load'
  load '../vendor/bats-assert/load'
  LINT="$BATS_TEST_DIRNAME/../lint-argjson.py"
  D="$BATS_TEST_TMPDIR"
}

# lint_all FILE TEXT -> every unmarked site in one file holding TEXT
lint_all() {
  local f="$D/$1"
  printf '%s\n' "$2" >"$f"
  python3 "$LINT" --all "$f"
}

@test "negative control: a variable passed as --argjson with no marker fails, naming its line" {
  run lint_all planted $'#!/bin/sh\njq -n --argjson seen "$seen" \'$seen\''
  assert_failure 1
  assert_output --partial "planted:2: jq -n --argjson seen"
}

@test "a command substitution and an unquoted variable are sites too" {
  run lint_all sub 'jq -n --argjson now "$(date +%s)" .'
  assert_failure 1
  run lint_all bare 'jq -n --argjson x $x .'
  assert_failure 1
}

@test "a literal, a single-quoted value and a comment line are not sites" {
  run lint_all lit $'jq -n --argjson n 5 .\njq -n --argjson o \'{"a":1}\' .\njq -n --argjson s \'$x\' .\n# jq --argjson x "$x"'
  assert_success
}

@test "a variable spliced between single-quoted parts is a site; a single-quoted literal with a dollar is not" {
  run lint_all splice $'jq -n --argjson o \'{"items":\'"$items"\'}\' .'
  assert_failure 1
  run lint_all quoted $'jq -n --argjson o \'{"a":"$x"}\' .'
  assert_success
}

@test "a bounded: marker on the line or the comment line above passes it; a bare one does not" {
  run lint_all same 'jq -n --argjson n "$n" . # bounded: a count'
  assert_success
  run lint_all above $'# bounded: a count\njq -n --argjson n "$n" .'
  assert_success
  run lint_all bare 'jq -n --argjson n "$n" . # bounded:'
  assert_failure 1
  run lint_all gap $'# bounded: a count\n\njq -n --argjson n "$n" .'
  assert_failure 1
}

@test "a value on the next line after a trailing backslash is read with its --argjson" {
  run lint_all split $'jq -n --argjson seen \\\n  "$seen" .'
  assert_failure 1
  assert_output --partial "split:1:"
}

@test "a marker on the value line of a split --argjson passes it" {
  run lint_all splitmarked $'jq -n --argjson seen \\\n  "$seen" . # bounded: one pass'
  assert_success
}

@test "a marker above the first line of a backslash-continued command passes a site on a later line; a blank line between does not" {
  run lint_all contmarked $'# bounded: a count\njq -n \\\n  --argjson n "$n" \\\n  .'
  assert_success
  run lint_all contgap $'# bounded: a count\n\njq -n \\\n  --argjson n "$n" \\\n  .'
  assert_failure 1
  assert_output --partial "contgap:4:"
  run lint_all contbare $'jq -n \\\n  --argjson n "$n" \\\n  .'
  assert_failure 1
}

@test "with --base only a line the tree adds is reported: a site already in the base passes, a new one fails" {
  local repo="$D/repo"
  git init -q "$repo"
  git -C "$repo" config user.email t@example.com
  git -C "$repo" config user.name t
  printf 'jq -n --argjson old "$old" .\n' >"$repo/s.sh"
  git -C "$repo" add s.sh
  git -C "$repo" commit -q -m base
  base=$(git -C "$repo" rev-parse HEAD)
  cd "$repo"
  run python3 "$LINT" --base "$base" s.sh
  assert_success
  printf 'jq -n --argjson fresh "$fresh" .\n' >>s.sh
  run python3 "$LINT" --base "$base" s.sh
  assert_failure 1
  assert_output --partial "s.sh:2: jq -n --argjson fresh"
  refute_output --partial "s.sh:1:"
}

@test "a new file is all added lines" {
  local repo="$D/repo"
  git init -q "$repo"
  git -C "$repo" config user.email t@example.com
  git -C "$repo" config user.name t
  : >"$repo/keep"
  git -C "$repo" add keep
  git -C "$repo" commit -q -m base
  base=$(git -C "$repo" rev-parse HEAD)
  cd "$repo"
  printf 'jq -n --argjson fresh "$fresh" .\n' >n.sh
  git add n.sh
  run python3 "$LINT" --base "$base" n.sh
  assert_failure 1
}

@test "a path with a blank and an added line that starts with ++ are read right" {
  local repo="$D/repo"
  git init -q "$repo"
  git -C "$repo" config user.email t@example.com
  git -C "$repo" config user.name t
  printf 'echo hi\n' >"$repo/my script.sh"
  git -C "$repo" add .
  git -C "$repo" commit -q -m base
  base=$(git -C "$repo" rev-parse HEAD)
  cd "$repo"
  printf '++ x\njq -n --argjson fresh "$fresh" .\n' >>"my script.sh"
  run python3 "$LINT" --base "$base" "my script.sh"
  assert_failure 1
  assert_output --partial "my script.sh:3: jq -n --argjson fresh"
}

@test "usage: neither or both of --base and --all is refused" {
  run python3 "$LINT" "$D/x"
  assert_failure 2
  run python3 "$LINT" --all --base HEAD "$D/x"
  assert_failure 2
}

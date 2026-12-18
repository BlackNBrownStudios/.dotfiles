#!/usr/bin/env bats
# priority.sh and exit-codes.sh: the one reader of .config/priority/priorities.json and the one home of
# the sysexits the fleet tools exit with. Pinned on the real table; a missing one is the negative control.

bats_require_minimum_version 1.5.0

setup() {
  load '../vendor/bats-support/load'
  load '../vendor/bats-assert/load'
  PRIO_LIB="$BATS_TEST_DIRNAME/../../.local/lib/priority.sh"
}

# in_lib <body>: run the body in a fresh shell that has sourced priority.sh.
in_lib() { bash -c '. "$1"; shift; eval "$1"' _ "$PRIO_LIB" "$1"; }

@test "the table is the four words, urgent ranked 0, and normal is an untagged row" {
  run in_lib 'echo "${PRIO_WORDS[*]}|$PRIO_DEFAULT_RANK|$PRIO_ALT|$PRIO_LIST|$PRIO_RANK_JSON"'
  assert_success
  assert_output 'urgent high normal low|2|urgent|high|normal|low|urgent, high, normal or low|{"urgent":0,"high":1,"normal":2,"low":3}'
}

@test "prio_rank names each word's rank and refuses any other, with no output" {
  run in_lib 'for w in urgent high normal low; do prio_rank $w; done'
  assert_output $'0\n1\n2\n3'
  run in_lib 'prio_rank medium'
  assert_failure 1
  assert_output ''
  run in_lib 'prio_valid high && ! prio_valid p0 && ! prio_valid ""'
  assert_success
}

@test "prio_sort_rank ranks an unknown or empty word after the last, so an untagged row sorts last" {
  run in_lib 'prio_sort_rank low; prio_sort_rank ""; prio_sort_rank retired'
  assert_output $'3\n4\n4'
}

@test "prio_text_rank_set reads the tag: the first word by rank, no tag is normal, #normal is no tag" {
  run in_lib 'r() { prio_text_rank_set "$1"; echo "$PRIO"; }; r "- [ ] a row #high"; r "a row"; r "x #low #normal"; r "x #low #urgent"; r "x #normal"'
  assert_output $'1\n2\n3\n0\n2'
}

@test "prio_text_word names the tag as a whole word, nothing for none" {
  run in_lib 'prio_text_word "a #urgent b"; prio_text_word "a #urgently b"; echo "[$(prio_text_word "a b")]"'
  assert_output $'urgent\n[]'
}

@test "prio_text_word agrees with prio_text_rank_set on a row tagged twice: the default word loses" {
  run in_lib 'prio_text_word "a #low #normal"; prio_text_word "a #normal"; prio_text_rank_set "a #low #normal"; echo "$PRIO"'
  assert_output $'low\nnormal\n3'
}

@test "the jq rank object ranks as the shell does" {
  run in_lib 'jq -nr --argjson rank "$PRIO_RANK_JSON" "[\"low\",\"urgent\",\"bogus\"] | map(\$rank[.] // 9) | join(\",\")"'
  assert_output '3,0,9'
}

@test "a table that is missing stops the caller with EX_CONFIG, never a default" {
  run bash -c 'PRIORITIES_FILE=/nonexistent/priorities.json . "$1"; echo reached' _ "$PRIO_LIB"
  assert_failure 78
  assert_output --partial 'no words'
  refute_output --partial reached
}

@test "a default that is not one of the words stops the caller with EX_CONFIG" {
  printf '{"words":["a","b"],"row_default":"c"}\n' > "$BATS_TEST_TMPDIR/p.json"
  run bash -c 'PRIORITIES_FILE=$2 . "$1"' _ "$PRIO_LIB" "$BATS_TEST_TMPDIR/p.json"
  assert_failure 78
  assert_output --partial 'row_default'
}

@test "a table with other words is what every function reads (a negative control for the real one)" {
  printf '{"words":["hot","cold"],"row_default":"cold"}\n' > "$BATS_TEST_TMPDIR/p.json"
  run bash -c 'PRIORITIES_FILE=$2 . "$1"; prio_rank cold; prio_rank urgent || echo none; prio_text_rank_set "x #hot"; echo "$PRIO"; prio_text_rank_set "x"; echo "$PRIO"' _ "$PRIO_LIB" "$BATS_TEST_TMPDIR/p.json"
  assert_output $'1\nnone\n0\n1'
}

@test "exit-codes.sh is the sysexits the fleet exits with" {
  run bash -c '. "$1/.local/lib/exit-codes.sh"; echo "$EX_TEMPFAIL $EX_CONFIG"' _ "$BATS_TEST_DIRNAME/../.."
  assert_output '75 78'
}

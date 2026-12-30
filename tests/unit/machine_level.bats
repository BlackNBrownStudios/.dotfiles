#!/usr/bin/env bats
# lib/machine-mode.sh level_scale: the machine-mode level multiplies the start limits where they
# are read. What these pin: mid is the confs' own numbers exactly, as given, and every mode but
# reserved runs it; low gives the levels file's numbers and reserved runs the shipped confs at what it
# ran before mid took the old high level's slack and reserve (2026-12-08); a key the levels file does not name is never scaled; no level takes a
# nonzero limit to 0; a level the file does not list scales nothing and says so; and the real
# modes and levels files agree, so that guard never fires on the shipped data.

setup() {
  load '../vendor/bats-support/load'
  load '../vendor/bats-assert/load'
  load '../helpers/sandbox'
  sandbox_init basic
  LIB="$REPO_ROOT/.local/lib/machine-mode.sh"
  mkdir -p "$HOME/.agent"
}

# The conf's own values, and one the level must leave alone (DISPATCH_STARVED_MIN: a key the level does not scale).
TODAY='DISPATCH_MAX_LOAD 0.9 CLAUDE_ACCT_PACE_SLACK_PCT 10 CLAUDE_ACCT_RESERVE_PCT 7 DISPATCH_STARVED_MIN 60'

scale() { bash -c '. "$1"; shift; level_scale "$@"' _ "$LIB" "$@"; }
mode() { echo "MACHINE_MODE=$1" > "$HOME/.agent/machine-mode.env"; }

@test "with nothing set the level is mid and every value comes back as given" {
  # shellcheck disable=SC2086
  run scale $TODAY DISPATCH_MAX_LOAD 0.70
  assert_success
  assert_output "0.9 10 7 60 0.70"
}

@test "open, shared and full all run mid: every value comes back as given" {
  local m
  for m in open shared full; do
    mode "$m"
    # shellcheck disable=SC2086
    run scale $TODAY
    assert_success
    assert_output "0.9 10 7 60"
  done
}

@test "reserved is low, and no level takes a nonzero limit to 0" {
  mode reserved
  # shellcheck disable=SC2086
  run scale $TODAY CLAUDE_ACCT_PACE_SLACK_PCT 1 DISPATCH_MAX_LOAD 0.01 CLAUDE_ACCT_RESERVE_PCT 0
  assert_success
  assert_output "0.54 1 13 60 1 0.01 0"
}

@test "on the shipped pace.conf, mid runs 10 of slack and 7 kept back, and reserved still runs 0.54, 1 and 13" {
  local conf="$REPO_ROOT/.config/claude-acct/pace.conf" slack reserve
  slack="$(sed -n 's/^PACE_SLACK_PCT=//p' "$conf")"
  reserve="$(sed -n 's/^RESERVE_PCT=//p' "$conf")"
  # DISPATCH_MAX_LOAD's conf is private, so its 0.9 is given here.
  local kv="DISPATCH_MAX_LOAD 0.9 CLAUDE_ACCT_PACE_SLACK_PCT $slack CLAUDE_ACCT_RESERVE_PCT $reserve"
  # shellcheck disable=SC2086
  run scale $kv
  assert_output "0.9 10 7"
  mode reserved
  # shellcheck disable=SC2086
  run scale $kv
  assert_output "0.54 1 13"
}

@test "a level the levels file does not list scales nothing and says so" {
  printf 'odd|turbo\n' > "$BATS_TEST_TMPDIR/modes"
  export MACHINE_MODE_MODES="$BATS_TEST_TMPDIR/modes"
  run --separate-stderr scale DISPATCH_MAX_LOAD 3
  assert_success
  assert_output 3
  [[ "$stderr" == *'level turbo is not in'* ]] || fail "$stderr"
}

@test "a mode row with no level column is mid" {
  printf 'old\n' > "$BATS_TEST_TMPDIR/modes"
  export MACHINE_MODE_MODES="$BATS_TEST_TMPDIR/modes"
  run bash -c '. "$1"; machine_level' _ "$LIB"
  assert_output mid
}

@test "the bash mode and level read (keep: hosts with no fleet build) agree with agent-core machine-mode in every state" {
  local s pair='. "$1"; echo "$(current_mode) $(machine_level)|$(_mm_core mode) $(_mm_core level)"'
  for s in '' open shared full reserved gone; do
    if [ -n "$s" ]; then mode "$s"; else rm -f "$HOME/.agent/machine-mode.env"; fi
    run bash -c "$pair" _ "$LIB"
    assert_success
    [ "${output%|*}" = "${output#*|}" ] || fail "state '$s': bash ${output%|*}, agent-core ${output#*|}"
  done
  printf 'old\n' > "$BATS_TEST_TMPDIR/modes"
  export MACHINE_MODE_MODES="$BATS_TEST_TMPDIR/modes"
  run bash -c "$pair" _ "$LIB"
  assert_output 'old mid|old mid'
}

@test "every mode in the real modes file names a level the real levels file lists, mid is all 1, and only reserved runs another" {
  local levels
  levels="$(grep -Ev '^[[:space:]]*(#|$)' "$REPO_ROOT/.config/machine-mode/levels" | tail -n +2 | cut -d'|' -f1)"
  while IFS='|' read -r m l; do
    grep -qx "$l" <<< "$levels" || fail "mode $m names level '$l', not in levels"
  done < <(grep -Ev '^[[:space:]]*(#|$)' "$REPO_ROOT/.config/machine-mode/modes")
  run awk -F'|' '$1 == "mid" { for (i = 2; i <= NF; i++) if ($i != 1) bad = 1; found = 1 } END { exit !(found && !bad) }' \
    "$REPO_ROOT/.config/machine-mode/levels"
  assert_success
  run awk -F'|' '!/^[[:space:]]*(#|$)/ && $2 != "mid" { print $1 }' "$REPO_ROOT/.config/machine-mode/modes"
  assert_output reserved
  # The default, the last row, stays mid: nothing set must be today's numbers.
  assert_equal "$(grep -Ev '^[[:space:]]*(#|$)' "$REPO_ROOT/.config/machine-mode/modes" | tail -1 | cut -d'|' -f2)" mid
}

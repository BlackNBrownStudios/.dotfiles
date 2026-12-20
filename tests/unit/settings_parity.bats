#!/usr/bin/env bats
# The settings layer has two readers while settings.sh's bash users remain: settings_get (bash) and
# agent_core::settings (Rust, `agent-core settings get`, which the fleet crate calls in process). Each
# registry key reads the same value, or the same reason for none, through both: with no override, and
# with standing overrides, windows in force, ended windows and bad rows across every type.

bats_require_minimum_version 1.5.0

setup() {
  load '../vendor/bats-support/load'
  load '../vendor/bats-assert/load'
  load '../helpers/sandbox'
  load '../helpers/settings_seed'
  sandbox_init basic
  export SETTINGS_OVERRIDES="$SANDBOX/overrides" SETTINGS_NOW=1800000000 TZ=UTC
  : > "$SETTINGS_OVERRIDES"
  # shellcheck source=/dev/null
  source "$REPO_ROOT/.local/lib/settings.sh"
  unset $SETTINGS_AGENT_ENV
  seed_runner_confs
}

# Every key's answer through both readers; one "<key>: bash <v> <why> | rust <v> <why>" line per key that differs.
differ() {
  local k bv bw rv rw
  while IFS= read -r k; do
    bv=$(settings_get "$k" 2> "$BATS_TEST_TMPDIR/b"); bw=$(sed 's/^[^:]*: //' "$BATS_TEST_TMPDIR/b")
    rv=$(agent-core settings get "$k" 2> "$BATS_TEST_TMPDIR/r"); rw=$(sed 's/^agent-core: //' "$BATS_TEST_TMPDIR/r")
    [ "$bv|$bw" = "$rv|$rw" ] || echo "$k: bash '$bv' '$bw' | rust '$rv' '$rw'"
  done < <(jq -r '.settings[].key' "$SETTINGS_REGISTRY")
}

@test "every registry key reads the same through settings_get and agent-core settings get, no override" {
  [ "$(jq '.settings | length' "$SETTINGS_REGISTRY")" -gt 100 ]
  # a control: both readers answer, not fail alike
  assert_equal "$(agent-core settings get pace.WAKE_BUDGET)" "$(sed -n 's/^WAKE_BUDGET=//p' "$REPO_ROOT/.config/claude-acct/pace.conf")"
  run differ
  assert_success
  assert_output ''
}

@test "overrides of every type: standing, a window in force, an ended window and a bad row read the same through both" {
  local H=3600 t k i
  for t in $(jq -r '[.settings[].type] | unique | .[]' "$SETTINGS_REGISTRY"); do
    i=0
    while IFS= read -r k; do
      case $i in
        0) printf '%s|7|0||test\n' "$k" ;;
        1) printf '%s|junk|%s|%s|hand\n' "$k" "$((SETTINGS_NOW - H))" "$((SETTINGS_NOW + H))" ;;
        2) printf '%s|8|%s|%s|hand\n' "$k" "$((SETTINGS_NOW - 2 * H))" "$((SETTINGS_NOW - H))" ;;
        3) printf '%s|yes|0||test\n%s|no|%s|%s|hand\n' "$k" "$k" "$((SETTINGS_NOW - H))" "$((SETTINGS_NOW + H))" ;;
        4) printf '%s|1.5\n' "$k" ;;
      esac
      i=$((i + 1))
    done < <(jq -r --arg t "$t" '[.settings[] | select(.type == $t) | .key][0:5][]' "$SETTINGS_REGISTRY") >> "$SETTINGS_OVERRIDES"
  done
  [ "$(wc -l < "$SETTINGS_OVERRIDES")" -gt 20 ]
  k=$(jq -r '[.settings[] | select(.type == "int") | .key][0]' "$SETTINGS_REGISTRY")
  assert_equal "$(agent-core settings get "$k")" 7   # a control: the standing override is read
  run differ
  assert_success
  assert_output ''
}

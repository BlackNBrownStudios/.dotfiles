#!/usr/bin/env bats
# fleet-dispatch, dispatch_switches: the off list is a tag on the project
# pages, read once with `notes projects --switches` (ar-6946). One of the
# tests/unit/fleet_dispatch/*.bats files; the fixtures and setup they share are in fleet_dispatch/common.bash.

load 'common'

# The off list's sort and dedup and the override order are Rust's tests (switches.rs off_of, dispatch_conf.rs
# a_live_override_beats_the_conf_line_and_a_missing_key_names_the_conf); these are the verb's exits.
@test "a failed read of the project switches exits 78: no off list is taken for an empty one" {
  run env -u DISPATCH_OFF_PROJECTS DISPATCH_SWITCHES_CMD=false "$REPO_ROOT/.local/bin/fleet-dispatch" headroom --json
  assert_failure 78
  assert_output --partial "false failed, so which projects are off"
}

@test "a malformed live dispatch.* row exits 78 naming it" {
  export SETTINGS_OVERRIDES="$SANDBOX/overrides"
  printf 'dispatch.YOUNG_SESSION_MIB|many|0||test\n' > "$SETTINGS_OVERRIDES"
  run env -u DISPATCH_YOUNG_SESSION_MIB "$REPO_ROOT/.local/bin/fleet-dispatch" headroom --json
  assert_failure 78
  assert_output --partial "a dispatch.YOUNG_SESSION_MIB row in $SETTINGS_OVERRIDES"
}

@test "a worker's tier ceiling is its workers.json max_tier, capped at the unattended ceiling, and a file that is no object names no worker" {
  echo '{"easy": {"max_tier": 3}, "board": {"max_tier": 2, "lane": "agent"}}' > "$DISPATCH_WORKERS"
  UNATTENDED_TIER_CEILING=3
  assert_equal "$(workers | cut -f2,3 | paste -sd,)" "$(printf 'easy\t3,board\t2')"
  UNATTENDED_TIER_CEILING=2
  assert_equal "$(workers | cut -f3 | paste -sd,)" "2,2"
  # a file that is no object stops the read, so the callers' "no workers" stop fires
  echo '[]' > "$DISPATCH_WORKERS"
  assert_equal "$(workers 2>/dev/null)" ''
}

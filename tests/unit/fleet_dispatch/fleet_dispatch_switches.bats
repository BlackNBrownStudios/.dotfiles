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

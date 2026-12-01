#!/usr/bin/env bats
# fleet-dispatch, dispatch_switches: the off list and the project shares are tags on the project
# pages, read once with `notes projects --switches` (ar-6946). One of the
# tests/unit/fleet_dispatch/*.bats files; the fixtures and setup they share are in fleet_dispatch/common.bash.

load 'common'

@test "the off list and the project shares are the project pages' tags: switches read once, sorted, a project two profiles share once, the environment wins, a failed read exits 78" {
  cat > "$SANDBOX/switches" <<'SW'
#!/bin/sh
printf 'unity-core\tdispatch\toff\nhome-config\tshare\t30\nhome-config\tshare\t30\nfinance\tdispatch\toff\nfinance\tinbox\toff\ngame\tintake\tpaused\n'
SW
  chmod +x "$SANDBOX/switches"
  export DISPATCH_SWITCHES_CMD="$SANDBOX/switches"
  unset DISPATCH_OFF_PROJECTS DISPATCH_PROJECT_SHARE
  dispatch_conf_load
  assert_equal "$DISPATCH_OFF_PROJECTS" "finance unity-core"
  assert_equal "$DISPATCH_PROJECT_SHARE" "home-config:30"
  # A value the environment (or the conf) already holds is kept; the other still comes from the pages.
  unset DISPATCH_PROJECT_SHARE
  DISPATCH_OFF_PROJECTS=app
  dispatch_conf_load
  assert_equal "$DISPATCH_OFF_PROJECTS" app
  assert_equal "$DISPATCH_PROJECT_SHARE" "home-config:30"
  run env -u DISPATCH_OFF_PROJECTS -u DISPATCH_PROJECT_SHARE DISPATCH_SWITCHES_CMD=false "$REPO_ROOT/.local/bin/fleet-dispatch" headroom --json
  assert_failure 78
  assert_output --partial "false failed, so which projects are off"
}

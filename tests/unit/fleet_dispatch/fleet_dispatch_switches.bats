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

@test "a live dispatch.* setting beats its conf line and the environment beats both; a malformed row exits 78 naming it" {
  export SETTINGS_OVERRIDES="$SANDBOX/overrides"
  local conf_value
  conf_value=$(sed -n 's/^DISPATCH_TARGET_PRESENT=//p' "$DISPATCH_CONF")
  # negative control: no override, the conf line
  unset DISPATCH_TARGET_PRESENT
  dispatch_conf_load
  assert_equal "$DISPATCH_TARGET_PRESENT" "$conf_value"
  printf 'dispatch.TARGET_PRESENT|%s|0||test\n' "$((conf_value + 7))" > "$SETTINGS_OVERRIDES"
  unset DISPATCH_TARGET_PRESENT
  dispatch_conf_load
  assert_equal "$DISPATCH_TARGET_PRESENT" "$((conf_value + 7))"
  assert_equal "$(dispatch_conf_value "$DISPATCH_CONF" DISPATCH_TARGET_PRESENT)" "$((conf_value + 7))"
  DISPATCH_TARGET_PRESENT=2
  dispatch_conf_load
  assert_equal "$DISPATCH_TARGET_PRESENT" 2
  printf 'dispatch.TARGET_PRESENT|many|0||test\n' > "$SETTINGS_OVERRIDES"
  run env -u DISPATCH_TARGET_PRESENT "$REPO_ROOT/.local/bin/fleet-dispatch" headroom --json
  assert_failure 78
  assert_output --partial "a dispatch.TARGET_PRESENT row in $SETTINGS_OVERRIDES"
}

@test "a live kinds.<kind>.enabled setting turns a kind off or on over kinds.json, for fill and skip_exits alike" {
  export SETTINGS_OVERRIDES="$SANDBOX/overrides"
  KINDS_LOADED=0
  load_kinds
  assert_equal "${KIND_ON[feat]}" true
  assert_equal "${KIND_ON[design]}" false
  printf 'kinds.feat.enabled|false|0||test\nkinds.design.enabled|true|0||test\n' > "$SETTINGS_OVERRIDES"
  KINDS_LOADED=0
  load_kinds
  assert_equal "${KIND_ON[feat]}" false
  assert_equal "${KIND_ON[design]}" true
  assert_equal "$(settings_json_overlay kinds "$DISPATCH_KINDS" | jq -c '[.feat.enabled, .design.enabled, .fix.enabled]')" '[false,true,true]'
  # the file is the default and stays as it was
  assert_equal "$(jq -c '[.feat.enabled, .design.enabled]' "$DISPATCH_KINDS")" '[true,false]'
}

@test "a live workers.<name>.max_tier setting sets a worker's tier ceiling over workers.json, capped at the unattended ceiling" {
  export SETTINGS_OVERRIDES="$SANDBOX/overrides"
  echo '{"fleet": {"max_tier": 1}, "board": {"max_tier": 2, "lane": "agent", "untagged": true}}' > "$DISPATCH_WORKERS"
  UNATTENDED_TIER_CEILING=3
  assert_equal "$(workers | cut -f2,3 | paste -sd,)" "$(printf 'fleet\t1,board\t2')"
  printf 'workers.fleet.max_tier|3|0||test\nworkers.board.max_tier|0|0||test\n' > "$SETTINGS_OVERRIDES"
  assert_equal "$(workers | cut -f2,3 | paste -sd,)" "$(printf 'fleet\t3,board\t0')"
  UNATTENDED_TIER_CEILING=2
  assert_equal "$(workers | cut -f3 | paste -sd,)" "2,0"
  # the file is the default and stays as it was
  assert_equal "$(jq -c '[.fleet.max_tier, .board.max_tier]' "$DISPATCH_WORKERS")" '[1,2]'
  # a malformed row stops the read, so the callers' "no workers" stop fires
  printf 'workers.fleet.max_tier|many|0||test\n' > "$SETTINGS_OVERRIDES"
  assert_equal "$(workers 2>/dev/null)" ''
}

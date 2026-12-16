#!/usr/bin/env bats
# agentctl's on/off switches: ENABLED (the conf's default, overlaid by the settings override
# runner.<id>.ENABLED) and the runners hold, the stop for every machine's oneshot runners.
#
# `agentctl disable` used to call `systemctl disable` and nothing else, so the next
# `agentctl reload` found the SCHEDULE and armed the timer again: a runner switched off
# by hand came back on its own. disable now writes the settings override and reload honours
# it; the conf is never rewritten. systemctl is the sandbox stub; its calls.log is what reload did.

setup() {
  load '../vendor/bats-support/load'
  load '../vendor/bats-assert/load'
  load '../helpers/sandbox'
  sandbox_init basic
  TIMERS="$HOME/.config/systemd/user"
  for n in alpha beta; do
    printf 'NAME=%s\nKIND=oneshot\nLANE=maintain\nDESCRIPTION=\047test runner %s\047\nEFFECT=none\nCOMMAND=/bin/true\nSCHEDULE=daily\n' "$n" "$n" > "$AGENTCTL_CONF_DIR/$n.conf"
  done
  # The fixture registry names the real runners; a test runner needs its own ENABLED row.
  jq '.settings += [range(0;2) as $i | ["alpha","beta"][$i] as $n | {key:("runner."+$n+".ENABLED"),label:($n+" on"),type:"enum",values:["yes","no"],scope:"fleet",conf:"runner",default:"yes",reader:"agentctl",description:"test"}]' \
    "$SETTINGS_REGISTRY" > "$HOME/settings.json"
  export SETTINGS_REGISTRY="$HOME/settings.json" SETTINGS_OVERRIDES="$HOME/.agent/settings/overrides"
}

@test "reload arms a runner with no ENABLED key: it defaults to on" {
  run "$AGENTCTL_BIN" reload
  assert_success
  [ -f "$TIMERS/agentctl-alpha.timer" ]
  assert_called 'systemctl --user enable agentctl-alpha.timer'
}

@test "ENABLED=no writes no timer, and removes one a previous reload left" {
  "$AGENTCTL_BIN" reload
  echo 'ENABLED=no' >> "$AGENTCTL_CONF_DIR/alpha.conf"
  : > "$NOTES_FIXTURE/calls.log"
  run "$AGENTCTL_BIN" reload
  assert_success
  assert_output --partial 'off (ENABLED=no): alpha'
  assert_output --partial '2 agent(s), 1 off'
  [ ! -f "$TIMERS/agentctl-alpha.timer" ]
  assert_called 'systemctl --user disable --now agentctl-alpha.timer'
  assert_not_called 'enable agentctl-alpha.timer'
  [ -f "$TIMERS/agentctl-beta.timer" ]
}

@test "disable survives the next reload, and enable brings it back; the conf is never rewritten" {
  "$AGENTCTL_BIN" reload
  cp "$AGENTCTL_CONF_DIR/alpha.conf" "$HOME/alpha.before"
  run "$AGENTCTL_BIN" disable alpha
  assert_success
  assert_equal "$(grep -c '^ENABLED=' "$AGENTCTL_CONF_DIR/alpha.conf")" 0
  cmp "$AGENTCTL_CONF_DIR/alpha.conf" "$HOME/alpha.before"
  assert_equal "$(grep -c '^runner.alpha.ENABLED|no|' "$SETTINGS_OVERRIDES")" 1
  : > "$NOTES_FIXTURE/calls.log"
  "$AGENTCTL_BIN" reload
  assert_not_called 'enable agentctl-alpha.timer'
  [ ! -f "$TIMERS/agentctl-alpha.timer" ]

  run "$AGENTCTL_BIN" enable alpha
  assert_success
  # Back on the conf's default, so the override is dropped rather than kept as yes.
  assert_equal "$(grep -c '^runner.alpha.ENABLED|' "$SETTINGS_OVERRIDES" || true)" 0
  cmp "$AGENTCTL_CONF_DIR/alpha.conf" "$HOME/alpha.before"
  [ -f "$TIMERS/agentctl-alpha.timer" ]
  assert_called 'systemctl --user enable agentctl-alpha.timer'
}

@test "an override beats the conf's ENABLED=no, and enable on a conf-off runner keeps a yes override" {
  echo 'ENABLED=no' >> "$AGENTCTL_CONF_DIR/alpha.conf"
  run "$AGENTCTL_BIN" enable alpha
  assert_success
  assert_equal "$(grep -c '^runner.alpha.ENABLED|yes|' "$SETTINGS_OVERRIDES")" 1
  run "$AGENTCTL_BIN" enabled alpha
  assert_success
  [ -f "$TIMERS/agentctl-alpha.timer" ]
  grep -qx 'ENABLED=no' "$AGENTCTL_CONF_DIR/alpha.conf"
}

@test "enabled: exit 0 when on, 1 when off with the runner named" {
  run "$AGENTCTL_BIN" enabled alpha
  assert_success
  "$AGENTCTL_BIN" disable alpha
  run "$AGENTCTL_BIN" enabled alpha
  assert_failure 1
  assert_output --partial 'alpha'
  run "$AGENTCTL_BIN" enabled beta
  assert_success
}

# list --json is what the Intake panel and Costs' Consumers read (hub-core intake_review.rs,
# gateway.rs): its enabled is the live switch, so a runner switched on over a conf's ENABLED=no
# reads on, and one switched off reads off (ar-7987).
@test "list --json says enabled as the live override has it, not the conf's line" {
  echo 'ENABLED=no' >> "$AGENTCTL_CONF_DIR/alpha.conf"
  run "$AGENTCTL_BIN" list --json
  assert_success
  assert_equal "$(jq -c '[.[] | [.name, .enabled]]' <<< "$output")" '[["alpha",false],["beta",true]]'
  "$AGENTCTL_BIN" enable alpha
  "$AGENTCTL_BIN" disable beta
  run "$AGENTCTL_BIN" list --json
  assert_success
  assert_equal "$(jq -c '[.[] | [.name, .enabled]]' <<< "$output")" '[["alpha",true],["beta",false]]'
}

# The stage switch (ar-7723): a oneshot whose conf names a flow stage (STAGE=) is skipped while that
# stage's hold stands; a persistent one reads the hold itself, so the unit never skips it.
@test "stage-free: 1 naming the hold while the conf's stage is held; free, no STAGE or persistent is 0 (negative controls)" {
  echo 'STAGE=promote' >> "$AGENTCTL_CONF_DIR/alpha.conf"
  run "$AGENTCTL_BIN" stage-free alpha
  assert_success
  "$REPO_ROOT/.local/bin/agent-hold" set promote --by test "closed" >/dev/null
  run "$AGENTCTL_BIN" stage-free alpha
  assert_failure 1
  assert_output --partial 'held: promote'
  run "$AGENTCTL_BIN" stage-free beta
  assert_success
  sed -i 's/^KIND=oneshot/KIND=persistent/' "$AGENTCTL_CONF_DIR/alpha.conf"
  run "$AGENTCTL_BIN" stage-free alpha
  assert_success
  sed -i 's/^KIND=persistent/KIND=oneshot/' "$AGENTCTL_CONF_DIR/alpha.conf"
  # The skipped start reports the stage's hold, not a failed gate, and adds no skip_streak.
  SERVICE_RESULT=exec-condition run "$AGENTCTL_BIN" report --name alpha --lifecycle stop
  assert_success
  grep -q '^detail=held: promote ' "$AGENTCTL_STATE_DIR/alpha/status"
  [ ! -e "$AGENTCTL_STATE_DIR/alpha/skip_streak" ]
}

@test "a malformed ENABLED override is an error, not a guess" {
  mkdir -p "$(dirname "$SETTINGS_OVERRIDES")"
  printf 'runner.alpha.ENABLED|maybe|0||x\n' > "$SETTINGS_OVERRIDES"
  run "$AGENTCTL_BIN" reload
  assert_output --partial 'runner.alpha.ENABLED'
}

@test "a runner with no ENABLED row cannot be switched, and is told so" {
  printf 'NAME=gamma\nKIND=oneshot\nLANE=maintain\nDESCRIPTION=x\nEFFECT=none\nCOMMAND=/bin/true\nSCHEDULE=daily\n' > "$AGENTCTL_CONF_DIR/gamma.conf"
  run "$AGENTCTL_BIN" disable gamma
  assert_failure
  assert_output --partial 'runner.gamma.ENABLED'
}

@test "a settings window that outlives the verb is named, not swallowed" {
  "$AGENTCTL_BIN" disable alpha
  # a window beats the standing override: enable would otherwise report success and change nothing
  now=$(date +%s)
  printf 'runner.alpha.ENABLED|no|%s|%s|test\n' "$now" "$((now + 3600))" >> "$SETTINGS_OVERRIDES"
  run "$AGENTCTL_BIN" enable alpha
  assert_failure
  assert_output --partial 'window'
  # nothing was written first: the standing row is the one disable made, not a yes on top of it
  assert_equal "$(grep -c '^runner.alpha.ENABLED|yes|' "$SETTINGS_OVERRIDES" || true)" 0
}

@test "reload replaces a symlinked timer instead of writing through it" {
  # A stowed timer pointed into a tracked repo, so every reload dirtied that repo.
  mkdir -p "$TIMERS"
  printf 'tracked\n' > "$HOME/tracked.timer"
  ln -s "$HOME/tracked.timer" "$TIMERS/agentctl-alpha.timer"
  "$AGENTCTL_BIN" reload
  [ ! -L "$TIMERS/agentctl-alpha.timer" ]
  grep -q 'Unit=agentctl@alpha.service' "$TIMERS/agentctl-alpha.timer"
  assert_equal "$(cat "$HOME/tracked.timer")" "tracked"
}

@test "an ENABLED value other than yes or no is an invalid conf, not a guess" {
  echo 'ENABLED=maybe' >> "$AGENTCTL_CONF_DIR/alpha.conf"
  run "$AGENTCTL_BIN" reload
  assert_output --partial 'skipping invalid config alpha: invalid ENABLED=maybe'
}

@test "list shows a disabled runner as off" {
  echo 'ENABLED=no' >> "$AGENTCTL_CONF_DIR/alpha.conf"
  run "$AGENTCTL_BIN" list
  assert_success
  assert_line --regexp '^  alpha +off '
  refute_line --regexp '^  beta +off '
}

@test "list leads with the runners hold while it stands; released or expired, it does not" {
  sandbox_hold_runners
  run "$AGENTCTL_BIN" list
  assert_success
  assert_line --index 0 --regexp '^held: runners since .* by test: hot box - no oneshot runner starts until: agent-hold release runners$'
  sandbox_release_runners
  run "$AGENTCTL_BIN" list
  refute_output --partial 'agent-hold release runners'
  # A hold past its until is free: agent-hold check reads it as expired.
  sandbox_hold_runners --until '+1 hour'
  sed -i "s/^until: .*/until: $(date -d '-1 minute' +%Y-%m-%dT%H:%M:%S%z)/" "$HOME/.agent/holds/runners"
  run "$AGENTCTL_BIN" list
  refute_output --partial 'agent-hold release runners'
}

@test "a start skipped by the runners hold reports idle, not an error" {
  # systemd sets SERVICE_RESULT=exec-condition when ExecCondition skips the start, and
  # still runs ExecStopPost. Reading that as a fault would turn every held tick red.
  sandbox_hold_runners
  SERVICE_RESULT=exec-condition EXIT_STATUS=1 run "$AGENTCTL_BIN" report --name alpha --lifecycle stop
  assert_success
  grep -qx 'state=idle' "$AGENTCTL_STATE_DIR/alpha/status"
  grep -qx 'detail=held: runners' "$AGENTCTL_STATE_DIR/alpha/status"
  SERVICE_RESULT=exit-code EXIT_STATUS=1 run "$AGENTCTL_BIN" report --name alpha --lifecycle stop
  grep -qx 'state=error' "$AGENTCTL_STATE_DIR/alpha/status"
}

# --- timer spread and the oneshot restart policy ---

@test "every timer gets a fixed random delay, the default unless the conf opts out" {
  echo 'RANDOM_DELAY=0' >> "$AGENTCTL_CONF_DIR/beta.conf"
  run "$AGENTCTL_BIN" reload
  assert_success
  grep -qx 'RandomizedDelaySec=5min' "$TIMERS/agentctl-alpha.timer"
  grep -qx 'FixedRandomDelay=true' "$TIMERS/agentctl-alpha.timer"
  grep -qx 'RandomizedDelaySec=0' "$TIMERS/agentctl-beta.timer"
}

@test "a RANDOM_DELAY that is not a time span is an invalid conf" {
  echo 'RANDOM_DELAY=soon' >> "$AGENTCTL_CONF_DIR/alpha.conf"
  run "$AGENTCTL_BIN" reload
  assert_output --partial 'skipping invalid config alpha: invalid RANDOM_DELAY=soon'
  [ ! -f "$TIMERS/agentctl-alpha.timer" ]
}

@test "a oneshot never restarts, its timer is the retry; a persistent runner keeps the template's policy" {
  printf 'NAME=gamma\nKIND=persistent\nLANE=observe\nDESCRIPTION=\047test daemon\047\nEFFECT=none\nCOMMAND=/bin/true\n' > "$AGENTCTL_CONF_DIR/gamma.conf"
  mkdir -p "$TIMERS/agentctl@gamma.service.d"
  echo stale > "$TIMERS/agentctl@gamma.service.d/agentctl-oneshot.conf"   # it was a oneshot once
  run "$AGENTCTL_BIN" reload
  assert_success
  grep -qx 'Restart=no' "$TIMERS/agentctl@alpha.service.d/agentctl-oneshot.conf"
  grep -qx 'SuccessExitStatus=75' "$TIMERS/agentctl@alpha.service.d/agentctl-oneshot.conf"
  [ ! -e "$TIMERS/agentctl@gamma.service.d/agentctl-oneshot.conf" ]
}

@test "a oneshot with RESTART=on-abnormal retries a signal death; any other RESTART is an invalid conf" {
  echo 'RESTART=on-abnormal' >> "$AGENTCTL_CONF_DIR/alpha.conf"
  echo 'RESTART=always' >> "$AGENTCTL_CONF_DIR/beta.conf"
  run "$AGENTCTL_BIN" reload
  assert_output --partial 'skipping invalid config beta: invalid RESTART=always'
  grep -qx 'Restart=on-abnormal' "$TIMERS/agentctl@alpha.service.d/agentctl-oneshot.conf"
}

@test "a oneshot with START_LIMIT=off lifts the template's start limit so an event runner is never refused; any other value is an invalid conf (dispatch-event-wake)" {
  echo 'START_LIMIT=off' >> "$AGENTCTL_CONF_DIR/alpha.conf"
  echo 'START_LIMIT=bogus' >> "$AGENTCTL_CONF_DIR/beta.conf"
  run "$AGENTCTL_BIN" reload
  assert_output --partial 'skipping invalid config beta: invalid START_LIMIT=bogus'
  grep -qx 'StartLimitIntervalSec=0' "$TIMERS/agentctl@alpha.service.d/agentctl-oneshot.conf"
  grep -qx 'Restart=no' "$TIMERS/agentctl@alpha.service.d/agentctl-oneshot.conf"
  # Negative control: a runner without the key keeps the template's limit.
  sed -e 's/^NAME=.*/NAME=eps/' -e '/^START_LIMIT=/d' "$AGENTCTL_CONF_DIR/alpha.conf" > "$AGENTCTL_CONF_DIR/eps.conf"
  run "$AGENTCTL_BIN" reload
  assert_success
  ! grep -q 'StartLimit' "$TIMERS/agentctl@eps.service.d/agentctl-oneshot.conf"
}

@test "a oneshot gets a hard RuntimeMaxSec, 4h unless its conf sets MAX_RUNTIME; a persistent runner gets none; a bad value is an invalid conf (ar-2022)" {
  echo 'MAX_RUNTIME=15m' >> "$AGENTCTL_CONF_DIR/alpha.conf"
  echo 'MAX_RUNTIME=infinity' >> "$AGENTCTL_CONF_DIR/beta.conf"
  printf 'NAME=gamma\nKIND=persistent\nLANE=observe\nDESCRIPTION=\047test daemon\047\nEFFECT=none\nCOMMAND=/bin/true\nMAX_RUNTIME=soon\n' > "$AGENTCTL_CONF_DIR/gamma.conf"
  printf 'NAME=bad\nKIND=oneshot\nSCOPE=singleton\nLANE=maintain\nDESCRIPTION=x\nEFFECT=none\nCOMMAND=/bin/true\nMAX_RUNTIME=soon\n' > "$AGENTCTL_CONF_DIR/bad.conf"
  printf 'NAME=dflt\nKIND=oneshot\nSCOPE=singleton\nLANE=maintain\nDESCRIPTION=x\nEFFECT=none\nCOMMAND=/bin/true\n' > "$AGENTCTL_CONF_DIR/dflt.conf"
  run "$AGENTCTL_BIN" reload
  assert_output --partial 'skipping invalid config bad: invalid MAX_RUNTIME=soon'
  grep -qx 'RuntimeMaxSec=15m' "$TIMERS/agentctl@alpha.service.d/agentctl-oneshot.conf"
  grep -qx 'RuntimeMaxSec=infinity' "$TIMERS/agentctl@beta.service.d/agentctl-oneshot.conf"
  grep -qx 'RuntimeMaxSec=4h' "$TIMERS/agentctl@dflt.service.d/agentctl-oneshot.conf"
  [ ! -e "$TIMERS/agentctl@gamma.service.d/agentctl-oneshot.conf" ]
}

@test "reload removes the generated drop-in of a runner whose conf is gone, and keeps a hand-written one" {
  "$AGENTCTL_BIN" reload
  [ -f "$TIMERS/agentctl@beta.service.d/agentctl-oneshot.conf" ]
  mkdir -p "$TIMERS/agentctl@delta.service.d"
  echo stale > "$TIMERS/agentctl@delta.service.d/agentctl-oneshot.conf"
  echo mine > "$TIMERS/agentctl@delta.service.d/override.conf"
  rm "$AGENTCTL_CONF_DIR/beta.conf"
  run "$AGENTCTL_BIN" reload
  assert_success
  assert_output --partial 'removed orphan drop-in: beta'
  [ ! -e "$TIMERS/agentctl@beta.service.d" ]
  [ ! -e "$TIMERS/agentctl@delta.service.d/agentctl-oneshot.conf" ]
  [ -f "$TIMERS/agentctl@delta.service.d/override.conf" ]
  [ -f "$TIMERS/agentctl@alpha.service.d/agentctl-oneshot.conf" ]
}

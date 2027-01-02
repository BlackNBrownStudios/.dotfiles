#!/usr/bin/env bats
# `agentctl liveness`, the fleet-liveness watch's probe: scheduled work runs at its times.
#
# A verdict on file says how the LAST run went, not that the runner still runs: a timer
# that is not armed, or a fire that systemd refused to start, leaves an old WORKED that
# reads green forever. The probe holds each runner to its timer as well as its verdict.
# systemctl is the sandbox stub; each property is a fixture file.

setup() {
  load '../vendor/bats-support/load'
  load '../vendor/bats-assert/load'
  load '../helpers/sandbox'
  sandbox_init basic
  NOW=$(date +%s)
  runner alpha 'SCHEDULE=daily'
}

# runner <name> <extra conf line>... - a valid conf, an armed timer and a WORKED run now.
runner() {
  local n="$1"; shift
  {
    printf 'NAME=%s\nKIND=oneshot\nLANE=maintain\nDESCRIPTION=\047test runner %s\047\nEFFECT=none\nCOMMAND=/bin/true\n' "$n" "$n"
    printf '%s\n' "$@"
  } > "$AGENTCTL_CONF_DIR/$n.conf"
  show "agentctl-$n.timer" ActiveState active
  mkdir -p "$AGENTCTL_STATE_DIR/$n"
  outcome "$n" WORKED 0
}

# show <unit> <Property> <value>
show() { printf '%s\n' "$3" > "$NOTES_FIXTURE/systemctl.show.$1.$2"; }
# stamp <seconds ago> - a timestamp as `systemctl show --timestamp=unix` prints one
stamp() { printf '@%s' "$((NOW - $1))"; }
# streak <name> <n> - `agent-core proof`'s count of bad passes in a row
streak() { printf '%s' "$2" > "$AGENTCTL_STATE_DIR/$1/bad_streak"; }
# liveness_run - the probe's second pass in a row: every fault line pages from its second pass
# (FAULT_STREAK in .local/src/fleet/src/agentctl/liveness.rs), so a test of the fault line itself runs one pass, ages its count past
# PASS_GAP_S, and asserts on the next. The one-pass cases below call the probe directly.
liveness_run() {
  "$AGENTCTL_BIN" liveness >/dev/null 2>&1 || :
  age_faults
  run "$AGENTCTL_BIN" liveness
}
# age_faults - move every fault_streak count to an earlier pass of the watch.
age_faults() { find "$AGENTCTL_STATE_DIR" -name fault_streak -exec touch -d "@$((NOW - 1200))" {} +; }
# outcome <name> <verdict> <seconds ago>
outcome() {
  printf '%s' "$2" > "$AGENTCTL_STATE_DIR/$1/last-outcome"
  touch -d "@$((NOW - $3))" "$AGENTCTL_STATE_DIR/$1/last-outcome"
}

@test "a runner that ran after its last fire is live" {
  show agentctl-alpha.timer LastTriggerUSec "$(stamp 600)"
  outcome alpha WORKED 590
  liveness_run
  assert_success
  assert_output ''
}

@test "a scheduled runner whose timer is not armed is a fault, whatever its last verdict" {
  show agentctl-alpha.timer ActiveState inactive
  liveness_run
  assert_failure
  assert_output --partial 'alpha: timer not armed'
}

@test "a fire that never became a run is a fault: the verdict on file is an older run's" {
  show agentctl-alpha.timer LastTriggerUSec "$(stamp 600)"
  show agentctl@alpha.service Result start-limit-hit
  outcome alpha WORKED 90000
  liveness_run
  assert_failure
  assert_output --partial 'alpha: timer fired'
  assert_output --partial 'result=start-limit-hit'
}

@test "a fire still running is not a fault" {
  show agentctl-alpha.timer LastTriggerUSec "$(stamp 30)"
  show agentctl@alpha.service ActiveState activating
  outcome alpha WORKED 90000
  liveness_run
  assert_success
}

# A hold left on too long is the hold-age watch's page (agent-hold aged), so liveness reads none.
@test "a start the runners hold skipped is the hold working, however long ago the fire was" {
  show agentctl@alpha.service Result exec-condition
  outcome alpha WORKED 200000
  show agentctl-alpha.timer LastTriggerUSec "$(stamp 90000)"
  sandbox_hold_runners
  liveness_run
  assert_success
  refute_output --partial 'alpha:'
  # Negative control: released, the same day-old skipped fire is the missed run.
  sandbox_release_runners
  liveness_run
  assert_failure
  assert_output --partial 'alpha: timer fired'
  # This machine's hold (session-snapshot's, before a reboot) excuses it the same way.
  "$REPO_ROOT/.local/bin/agent-hold" set "runners.$(uname -n | cut -d. -f1)" --by test "reboot" >/dev/null
  liveness_run
  assert_success
}

@test "after the runners hold is released a skipped fire is forgiven for a day, then the missed run is a fault" {
  runner weekly 'SCHEDULE=weekly'
  show agentctl@weekly.service Result exec-condition
  outcome weekly WORKED 700000
  show agentctl-weekly.timer LastTriggerUSec "$(stamp 3600)"
  liveness_run
  assert_success
  show agentctl-weekly.timer LastTriggerUSec "$(stamp 90000)"
  liveness_run
  assert_failure
  assert_output --partial 'weekly: timer fired'
  assert_output --partial 'result=exec-condition'
}

# ar-11646: project-index skipped every start from 2026-12-23 to 12-28 under a runners hold, and liveness read
# each skip as the hold working.
@test "every start skipped for SKIP_AGE_S is a fault: its own line, or one fleet line under a runners hold" {
  runner beta 'SCHEDULE=daily'
  local r
  for r in alpha beta; do
    show "agentctl@$r.service" Result exec-condition
    outcome "$r" WORKED 300000
    show "agentctl-$r.timer" LastTriggerUSec "$(stamp 3600)"
  done
  sandbox_hold_runners
  # A day of skips is the hold working.
  for r in alpha beta; do printf '%s' "$((NOW - 86400))" > "$AGENTCTL_STATE_DIR/$r/skip_since"; done
  liveness_run
  assert_success
  # Two days: one fleet line names the hold and each runner it held, and no runner line.
  for r in alpha beta; do printf '%s' "$((NOW - 180000))" > "$AGENTCTL_STATE_DIR/$r/skip_since"; done
  liveness_run
  assert_failure
  assert_line --partial 'fleet: 2 runner(s) skipped every start for 2 days or more under a runners hold (held: runners since'
  assert_output --partial 'alpha ('
  assert_output --partial 'beta ('
  refute_line --partial 'alpha: '
  # Released, each runner its own line, naming why its last start skipped.
  sandbox_release_runners
  printf 'state=idle\ndetail=held: runners\n' > "$AGENTCTL_STATE_DIR/alpha/status"
  liveness_run
  assert_failure
  assert_line --partial 'alpha: every start skipped on exec-condition for'
  assert_output --partial '(held: runners; its start checks:'
  refute_output --partial 'fleet: '
  # A start since then (its result no longer a skip) reads nothing from a stamp left over.
  show agentctl@alpha.service Result success
  show agentctl@beta.service Result success
  outcome alpha WORKED 60
  outcome beta WORKED 60
  liveness_run
  assert_success
}

@test "a unit waiting to restart is not running" {
  show agentctl-alpha.timer LastTriggerUSec "$(stamp 600)"
  show agentctl@alpha.service ActiveState activating
  show agentctl@alpha.service SubState auto-restart
  outcome alpha WORKED 90000
  liveness_run
  assert_failure
  assert_output --partial 'alpha: timer fired'
}

@test "STALLED, FAILED and a PENDING with the unit down are faults" {
  runner beta 'SCHEDULE=hourly'
  runner gamma 'SCHEDULE=hourly'
  outcome alpha STALLED 0
  streak alpha 2
  outcome beta FAILED 0
  streak beta 3
  outcome gamma PENDING 0
  liveness_run
  assert_failure
  assert_line 'alpha: STALLED'
  assert_line 'beta: FAILED'
  assert_line 'gamma: PENDING but not running'
}

# ar-7123: last-outcome changes only on the next pass, so one bad pass paged until then, up to a
# day for a daily runner whose fix had already merged (#3686).
@test "one bad pass is no fault" {
  runner beta 'SCHEDULE=hourly'
  outcome alpha FAILED 0
  streak alpha 1
  outcome beta STALLED 0
  streak beta 1
  liveness_run
  assert_success
  assert_output ''
}

@test "a second bad pass in a row is a fault" {
  outcome alpha FAILED 0
  streak alpha 2
  liveness_run
  assert_failure
  assert_output 'alpha: FAILED'
}

# filed <name> <seconds after its last-outcome> <queue item json> - job_fail_session's record of the run, and its item.
filed() {
  echo "$(($(stat -c %Y "$AGENTCTL_STATE_DIR/$1/last-outcome") + $2)) $1-fix" > "$AGENTCTL_STATE_DIR/$1/fail_filed"
  printf '%s\n' "$3" > "$NOTES_FIXTURE/item.$1-fix"
  printf '#!/bin/sh\ncat "$NOTES_FIXTURE/item.$2" 2>/dev/null\n' > "$SANDBOX/bin/agent-queue"
  chmod +x "$SANDBOX/bin/agent-queue"
}

# ar-2940: game-build has no schedule, so a red release's FAILED stood until the next release.
@test "a FAILED run a session item was filed for is that item's; the same run STALLED is a fault" {
  runner release
  streak release 3
  outcome release FAILED 0
  local item
  for item in '{"state":"queued"}' '{"state":"running"}' '{"state":"done","status":"ok"}'; do
    filed release 1 "$item"
    liveness_run
    assert_success
    assert_output ''
  done
  outcome release STALLED 0
  filed release 1 '{"state":"running"}'
  liveness_run
  assert_failure
  assert_output 'release: STALLED'
}

@test "a FAILED run no session item owns is a fault: written after the filed run, its item failed or unread, or none filed" {
  local n
  for n in later dropped unread none; do
    runner "$n" 'JOB_FAIL=session'
    outcome "$n" FAILED 0
    streak "$n" 2
  done
  filed later -1 '{"state":"running"}'
  filed dropped 1 '{"state":"done","status":"failed"}'
  filed unread 1 ''
  liveness_run
  assert_failure
  for n in later dropped unread none; do assert_line "$n: FAILED"; done
}

# notes_stub <exit> - `notes` records each call's args in $NOTES_FIXTURE/notes.calls and exits <exit>.
notes_stub() {
  printf '#!/bin/sh\nprintf "%%s\\n" "$*" >> "$NOTES_FIXTURE/notes.calls"\nexit %s\n' "$1" > "$SANDBOX/bin/notes"
  chmod +x "$SANDBOX/bin/notes"
}

# ar-11940: game-build's FAILED of 2026-12-22 had no item and no schedule to run it again, so it paged for days.
@test "a day-old FAILED on a runner with no schedule is handed to a board row once; a fresh one, or one a timer or autostart reruns, still pages" {
  local n
  runner aged
  runner fresh
  runner timed 'SCHEDULE=daily'
  runner auto 'AUTOSTART=yes'
  sed -i 's/^KIND=oneshot/KIND=persistent/' "$AGENTCTL_CONF_DIR/auto.conf"
  show agentctl@auto.service ActiveState active
  for n in aged fresh timed auto; do
    outcome "$n" FAILED 90000
    streak "$n" 3
  done
  outcome fresh FAILED 0
  printf '[2026-12-22T06:00:14-08:00] outcome=FAILED why: cut 0.6.2: red\n' > "$AGENTCTL_STATE_DIR/aged/activity.log"
  notes_stub 4
  run "$AGENTCTL_BIN" liveness --peek
  assert_line 'aged: FAILED'
  [ ! -e "$NOTES_FIXTURE/notes.calls" ] || fail "--peek filed a row"
  liveness_run
  assert_failure
  refute_line --partial 'aged:'
  assert_line 'fresh: FAILED'
  assert_line 'timed: FAILED'
  assert_line 'auto: FAILED'
  run cat "$NOTES_FIXTURE/notes.calls"
  assert_output --partial 'agent-runtime --owner agent add fix(runner): aged FAILED on'
  assert_output --partial 'why: cut 0.6.2: red'
  assert_output --partial '--origin agentctl --cause runner-failed:aged'
  [ "$(wc -l < "$NOTES_FIXTURE/notes.calls")" = 1 ] || fail "filed the same run twice: $(cat "$NOTES_FIXTURE/notes.calls")"
  # a later run's FAILED is a fault again until it ages
  outcome aged FAILED 0
  liveness_run
  assert_line 'aged: FAILED'
}

@test "a refused handoff leaves the day-old FAILED a fault, and the next pass tries again" {
  runner aged
  outcome aged FAILED 90000
  streak aged 3
  notes_stub 1
  liveness_run
  assert_failure
  assert_line 'aged: FAILED'
  [ ! -e "$AGENTCTL_STATE_DIR/aged/fail_posted" ] || fail "a refused filing was recorded"
  notes_stub 0
  liveness_run
  assert_success
  assert_output ''
}

@test "a bad verdict with no streak on file pages: a writer other than agent-core proof fails closed" {
  outcome alpha STALLED 0
  liveness_run
  assert_failure
  assert_output 'alpha: STALLED'
}

@test "one bad pass still trips on a timer fire with no run after it" {
  show agentctl-alpha.timer LastTriggerUSec "$(stamp 600)"
  outcome alpha FAILED 90000
  streak alpha 1
  liveness_run
  assert_failure
  assert_output --partial 'alpha: timer fired'
}

@test "BLOCKED and NOOP are not faults: a refused row or a budget stop (inbox-plan 2026-11-12) is not a failed run" {
  runner beta 'SCHEDULE=hourly'
  outcome alpha BLOCKED 0
  outcome beta NOOP 0
  liveness_run
  assert_success
  assert_output ''
}

@test "a persistent AUTOSTART runner that is down is a fault" {
  runner delta 'AUTOSTART=yes'
  sed -i 's/^KIND=oneshot/KIND=persistent/' "$AGENTCTL_CONF_DIR/delta.conf"
  show agentctl@delta.service ActiveState failed
  liveness_run
  assert_failure
  assert_output --partial 'delta: persistent runner not running'
  show agentctl@delta.service ActiveState active
  liveness_run
  assert_success
}

@test "a never-reported runner is a fault unless its timer is newly armed and never fired" {
  rm "$AGENTCTL_STATE_DIR/alpha/last-outcome"
  show agentctl-alpha.timer ActiveEnterTimestamp "$(stamp 3600)"
  runner beta 'SCHEDULE=hourly'
  liveness_run
  assert_success
  show agentctl-alpha.timer LastTriggerUSec "$(stamp 60)"
  liveness_run
  assert_failure
  assert_line 'alpha: never reported an outcome'
}

@test "after a reboot, a new timer's LastTriggerUSec read back from its first-arming stamp is not a fire" {
  rm "$AGENTCTL_STATE_DIR/alpha/last-outcome"
  show agentctl-alpha.timer ActiveEnterTimestamp "$(stamp 60)"
  show agentctl-alpha.timer LastTriggerUSec "$(stamp 0)"
  runner beta 'SCHEDULE=hourly'
  local st="$XDG_DATA_HOME/systemd/timers/stamp-agentctl-alpha.timer"
  mkdir -p "${st%/*}"
  : > "$st"
  [ "$(stat -c %W "$st")" != 0 ] || skip 'no birth time on this filesystem'
  liveness_run
  assert_success
  # A run on file under a seeded stamp is no fire without a run either.
  outcome alpha WORKED 600
  liveness_run
  assert_success
  rm "$AGENTCTL_STATE_DIR/alpha/last-outcome"
  # A fire touches the stamp past its birth: then it is a fire that never became a run.
  touch -d "@$(($(stat -c %W "$st") + 120))" "$st"
  liveness_run
  assert_failure
  assert_line 'alpha: never reported an outcome'
}

@test "a disabled runner, even an invalid one, and a never-called slot are off the roster; an empty roster fails closed" {
  echo 'ENABLED=no' >> "$AGENTCTL_CONF_DIR/alpha.conf"
  echo 'CRITICAL=maybe' >> "$AGENTCTL_CONF_DIR/alpha.conf"
  show agentctl-alpha.timer ActiveState inactive
  printf 'NAME=judge\nKIND=call\nLANE=deliver\nROLE=distill\nPRIORITY=low\nDESCRIPTION=\047a judge\047\nEFFECT=shadow\n' > "$AGENTCTL_CONF_DIR/judge.conf"
  liveness_run
  assert_failure
  assert_output --partial 'fleet: no enabled runner on the roster'
  refute_output --partial 'judge'
}

@test "an invalid conf is a fault: reload gives it no timer" {
  runner beta 'SCHEDULE=hourly' 'CRITICAL=maybe'
  liveness_run
  assert_failure
  assert_output --partial 'beta: invalid conf (invalid CRITICAL=maybe'
}

@test "list names the CRITICAL runners that keep starting under the runners hold" {
  runner beta 'SCHEDULE=hourly' 'CRITICAL=yes'
  run "$AGENTCTL_BIN" list
  refute_output --partial 'still starting'
  sandbox_hold_runners
  run "$AGENTCTL_BIN" list
  assert_success
  assert_line --index 1 'still starting (CRITICAL=yes): beta'
}

@test "only an EFFECT=none runner can be CRITICAL: the runners holds must stop model work" {
  for effect in draft shadow acts; do
    runner beta 'SCHEDULE=hourly' 'CRITICAL=yes' "EFFECT=$effect"
    liveness_run
    assert_failure
    assert_output --partial "beta: invalid conf (CRITICAL=yes needs EFFECT=none, not $effect"
  done
  # Negative control: the model effects are refused only with CRITICAL=yes.
  runner beta 'SCHEDULE=hourly' 'EFFECT=acts'
  liveness_run
  assert_success
}

@test "only fleet-dispatch may read the runners hold itself (HOLD_SELF=yes), and list names it under the hold (ar-11644)" {
  runner beta 'SCHEDULE=hourly' 'HOLD_SELF=yes'
  liveness_run
  assert_failure
  assert_output --partial "beta: invalid conf (HOLD_SELF=yes is fleet-dispatch's alone, not beta"
  runner beta 'SCHEDULE=hourly' 'HOLD_SELF=maybe'
  liveness_run
  assert_output --partial 'beta: invalid conf (invalid HOLD_SELF=maybe'
  rm "$AGENTCTL_CONF_DIR/beta.conf"
  # Negative control: fleet-dispatch's own conf takes it, model effect and all.
  runner fleet-dispatch 'SCHEDULE=hourly' 'EFFECT=acts' 'HOLD_SELF=yes'
  liveness_run
  refute_output --partial 'invalid conf'
  run "$AGENTCTL_BIN" list
  refute_output --partial 'reading the hold itself'
  sandbox_hold_runners
  run "$AGENTCTL_BIN" list
  assert_success
  assert_output --partial 'still starting, reading the hold itself (HOLD_SELF=yes): fleet-dispatch'
}

@test "on a machine that does not hold the fleet lease a singleton's skipped fires are no fault, an every-node lane's still are, and no known holder is one fault" {
  runner beta 'SCHEDULE=daily' 'SCOPE=every-node'
  local u
  for u in alpha beta; do
    show "agentctl-$u.timer" LastTriggerUSec "$(stamp 200000)"
    show "agentctl@$u.service" Result exec-condition
    outcome "$u" WORKED 300000
  done
  export FLEET_LEASE_STUB_RC=1
  liveness_run
  assert_failure
  refute_output --partial 'alpha:'
  assert_output --partial 'beta: timer fired'
  # The negative control: on the holder the singleton's missed fire is the fault.
  export FLEET_LEASE_STUB_RC=0
  liveness_run
  assert_output --partial 'alpha: timer fired'
  # No holder known: one fault says so, and the singleton's own line still waits on the lease.
  export FLEET_LEASE_STUB_RC=2 FLEET_LEASE_STUB_OUT='fleet-lease: no machine is known to hold the fleet lease: fleet-lease status'
  liveness_run
  assert_failure
  assert_line 'fleet: no machine is known to hold the fleet lease: fleet-lease status'
  refute_output --partial 'alpha:'
}

@test "on the lease holder with the runners holds free, SKIP_STREAK skipped starts in a row are a fault; fewer, the hold or another holder are not" {
  show agentctl-alpha.timer LastTriggerUSec "$(stamp 600)"
  show agentctl@alpha.service Result exec-condition
  outcome alpha WORKED 90000
  skips() { printf '%s' "$1" > "$AGENTCTL_STATE_DIR/alpha/skip_streak"; }
  # Two skips is a lock that was busy once: today's forgiveness stands.
  skips 2
  liveness_run
  assert_success
  skips 3
  liveness_run
  assert_failure
  assert_output --partial 'alpha: 3 starts in a row skipped on the lease holder with the runners holds free'
  assert_output --partial 'alpha.stderr.log'
  # A count left from before a run that was not a skip reads nothing.
  show agentctl@alpha.service Result success
  liveness_run
  refute_output --partial 'starts in a row skipped'
  show agentctl@alpha.service Result exec-condition
  # The hold skips every start on purpose; on another machine the lease skips a singleton.
  sandbox_hold_runners
  liveness_run
  assert_success
  sandbox_release_runners
  # Off the holder the singleton is out of scope, so only the fail-closed "no runner" line is left.
  FLEET_LEASE_STUB_RC=1 liveness_run
  refute_output --partial 'starts in a row skipped'
}

@test "on the lease holder, a singleton fire skipped while another machine held the lease is no fault; a later fire is" {
  # lease_skip <seconds ago> - the stop hook's record of a fire another holder ran
  lease_skip() { printf 'b holds the fleet lease\n' > "$AGENTCTL_STATE_DIR/$1/lease_skip"; touch -d "@$((NOW - $2))" "$AGENTCTL_STATE_DIR/$1/lease_skip"; }
  export FLEET_LEASE_STUB_RC=0
  # Never run here (the lease moved after its fire on the old holder): briefing, 2026-12-02.
  rm "$AGENTCTL_STATE_DIR/alpha/last-outcome"
  show agentctl-alpha.timer LastTriggerUSec "$(stamp 600)"
  lease_skip alpha 595
  # Ran here once, its last fire skipped for the old holder: lab-sync, 2026-12-02.
  runner gamma 'SCHEDULE=weekly'
  show agentctl-gamma.timer LastTriggerUSec "$(stamp 200000)"
  outcome gamma WORKED 400000
  lease_skip gamma 199995
  # One runner that ran here, so the fail-closed "no runner has reported" line stays out of it.
  runner delta 'SCHEDULE=hourly'
  liveness_run
  assert_success
  # Negative control: a fire after the lease skip never became a run here.
  show agentctl-alpha.timer LastTriggerUSec "$(stamp 60)"
  show agentctl-gamma.timer LastTriggerUSec "$(stamp 60)"
  liveness_run
  assert_failure
  assert_line 'alpha: never reported an outcome'
  assert_output --partial 'gamma: timer fired'
  # An every-node lane runs on each machine, so a lease_skip never excuses one.
  runner beta 'SCHEDULE=daily' 'SCOPE=every-node'
  show agentctl-beta.timer LastTriggerUSec "$(stamp 600)"
  outcome beta WORKED 90000
  lease_skip beta 595
  liveness_run
  assert_output --partial 'beta: timer fired'
  # A stamp from well after the fire is a later skip (a hand start), and excuses no missed fire.
  show agentctl-alpha.timer LastTriggerUSec "$(stamp 4000)"
  lease_skip alpha 600
  liveness_run
  assert_line 'alpha: never reported an outcome'
  # A timer that is not armed stays a fault, whatever the stamp.
  show agentctl-gamma.timer LastTriggerUSec "$(stamp 200000)"
  show agentctl-gamma.timer ActiveState inactive
  liveness_run
  assert_output --partial 'gamma: timer not armed'
}

# ar-7908: six urgent trips in 7 hours (ar-7120), each back to normal on the next 15-minute pass.
@test "each runner-level fault line pages on its second pass in a row, not its first" {
  runner beta 'SCHEDULE=hourly'
  runner gamma 'SCHEDULE=hourly'
  runner delta 'AUTOSTART=yes'
  sed -i 's/^KIND=oneshot/KIND=persistent/' "$AGENTCTL_CONF_DIR/delta.conf"
  show agentctl-alpha.timer ActiveState inactive
  show agentctl-beta.timer LastTriggerUSec "$(stamp 600)"
  outcome beta WORKED 90000
  outcome gamma PENDING 0
  show agentctl@delta.service ActiveState failed
  rm "$AGENTCTL_STATE_DIR/alpha/last-outcome"
  runner eps 'SCHEDULE=hourly'
  show agentctl-eps.timer LastTriggerUSec "$(stamp 60)"
  rm "$AGENTCTL_STATE_DIR/eps/last-outcome"
  run "$AGENTCTL_BIN" liveness
  assert_success
  assert_output ''
  age_faults
  run "$AGENTCTL_BIN" liveness
  assert_failure
  assert_line --partial 'alpha: timer not armed'
  assert_line --partial 'beta: timer fired'
  assert_line 'gamma: PENDING but not running'
  assert_line --partial 'delta: persistent runner not running'
  assert_line 'eps: never reported an outcome'
}

@test "a fault seen on one pass and gone on the next clears its count: the third pass is a first" {
  show agentctl-alpha.timer LastTriggerUSec "$(stamp 600)"
  show agentctl@alpha.service Result start-limit-hit
  outcome alpha WORKED 90000
  run "$AGENTCTL_BIN" liveness
  assert_success
  outcome alpha WORKED 0
  age_faults
  run "$AGENTCTL_BIN" liveness
  assert_success
  [ ! -e "$AGENTCTL_STATE_DIR/alpha/fault_streak" ]
  outcome alpha WORKED 90000
  age_faults
  run "$AGENTCTL_BIN" liveness
  assert_success
}

@test "a second liveness run within PASS_GAP_S is the same pass, and a different fault restarts the count" {
  runner beta 'SCHEDULE=hourly'
  show agentctl-alpha.timer ActiveState inactive
  run "$AGENTCTL_BIN" liveness
  assert_success
  run "$AGENTCTL_BIN" liveness
  assert_success
  age_faults
  # The timer is armed again but the unit is never reported: another fault, so a first pass.
  show agentctl-alpha.timer ActiveState active
  show agentctl-alpha.timer LastTriggerUSec "$(stamp 60)"
  rm "$AGENTCTL_STATE_DIR/alpha/last-outcome"
  run "$AGENTCTL_BIN" liveness
  assert_success
  age_faults
  run "$AGENTCTL_BIN" liveness
  assert_failure
  assert_line 'alpha: never reported an outcome'
}

@test "the count is per runner: one runner's second pass does not page another's first" {
  runner beta 'SCHEDULE=hourly'
  show agentctl-alpha.timer ActiveState inactive
  run "$AGENTCTL_BIN" liveness
  assert_success
  age_faults
  show agentctl-beta.timer ActiveState inactive
  run "$AGENTCTL_BIN" liveness
  assert_failure
  assert_line --partial 'alpha: timer not armed'
  refute_output --partial 'beta:'
}

@test "a count that cannot be written pages: liveness fails closed" {
  runner beta 'SCHEDULE=hourly'
  show agentctl-alpha.timer ActiveState inactive
  mkdir "$AGENTCTL_STATE_DIR/alpha/fault_streak"
  run "$AGENTCTL_BIN" liveness
  assert_failure
  assert_line --partial 'alpha: timer not armed'
}

@test "a count older than PASS_STALE_S is no longer in a row: the first pass after a long gap is a first" {
  runner beta 'SCHEDULE=hourly'
  show agentctl-alpha.timer ActiveState inactive
  run "$AGENTCTL_BIN" liveness
  assert_success
  find "$AGENTCTL_STATE_DIR" -name fault_streak -exec touch -d "@$((NOW - 7200))" {} +
  run "$AGENTCTL_BIN" liveness
  assert_success
  age_faults
  run "$AGENTCTL_BIN" liveness
  assert_failure
  assert_line --partial 'alpha: timer not armed'
}

# ar-8865: 12 urgent trips 12-09 to 12-10 after ar-7908, most back on the next pass, from the lines it left out:
# no lease holder known, and a FAILED whose bad_streak (a count of runs) reached 2 inside one pass.
@test "the lease line, an invalid conf and a standing bad verdict page on their second pass in a row, not their first" {
  runner beta 'SCHEDULE=hourly' 'CRITICAL=maybe'
  runner gamma 'SCHEDULE=hourly' 'SCOPE=every-node'
  outcome gamma FAILED 0
  streak gamma 2
  export FLEET_LEASE_STUB_RC=2 FLEET_LEASE_STUB_OUT='fleet-lease: no machine is known to hold the fleet lease: fleet-lease status'
  run "$AGENTCTL_BIN" liveness
  assert_success
  assert_output ''
  age_faults
  run "$AGENTCTL_BIN" liveness
  assert_failure
  assert_line 'fleet: no machine is known to hold the fleet lease: fleet-lease status'
  assert_line --partial 'beta: invalid conf (invalid CRITICAL=maybe'
  assert_line 'gamma: FAILED'
  # A holder known again clears the lease count: the next pass without one is a first.
  export FLEET_LEASE_STUB_RC=0
  age_faults
  run "$AGENTCTL_BIN" liveness
  refute_output --partial 'fleet:'
  export FLEET_LEASE_STUB_RC=2
  age_faults
  run "$AGENTCTL_BIN" liveness
  refute_output --partial 'fleet:'
}

@test "the skip streak and an empty roster page on their second pass in a row, not their first" {
  show agentctl-alpha.timer LastTriggerUSec "$(stamp 600)"
  show agentctl@alpha.service Result exec-condition
  outcome alpha WORKED 90000
  printf 3 > "$AGENTCTL_STATE_DIR/alpha/skip_streak"
  run "$AGENTCTL_BIN" liveness
  assert_success
  assert_output ''
  age_faults
  run "$AGENTCTL_BIN" liveness
  assert_failure
  assert_output --partial 'alpha: 3 starts in a row skipped on the lease holder'
  echo 'ENABLED=no' >> "$AGENTCTL_CONF_DIR/alpha.conf"
  run "$AGENTCTL_BIN" liveness
  assert_success
  assert_output ''
  age_faults
  run "$AGENTCTL_BIN" liveness
  assert_failure
  assert_output 'fleet: no enabled runner on the roster: the config is broken'
}

# The hub and agent-web read liveness on every refresh: each read counted a pass, so a fault 10 minutes old
# paged on the watch's next pass.
@test "--peek shows a fault at once and counts nothing" {
  runner beta 'SCHEDULE=hourly'
  show agentctl-alpha.timer ActiveState inactive
  # No count on file (a machine the watch never counts on): the fault shows on the first read.
  run "$AGENTCTL_BIN" liveness --peek
  assert_failure
  assert_line --partial 'alpha: timer not armed'
  [ ! -e "$AGENTCTL_STATE_DIR/alpha/fault_streak" ]
  run "$AGENTCTL_BIN" liveness
  assert_success
  age_faults
  local before
  before=$(stat -c '%Y %s' "$AGENTCTL_STATE_DIR/alpha/fault_streak")
  run "$AGENTCTL_BIN" liveness --peek
  assert_failure
  assert_line --partial 'alpha: timer not armed'
  [ "$(cat "$AGENTCTL_STATE_DIR/alpha/fault_streak")" = 'timer-not-armed 1' ]
  [ "$(stat -c '%Y %s' "$AGENTCTL_STATE_DIR/alpha/fault_streak")" = "$before" ]
  # The watch's own pass is still its second.
  run "$AGENTCTL_BIN" liveness
  assert_failure
  assert_line --partial 'alpha: timer not armed'
  run "$AGENTCTL_BIN" liveness --bogus
  assert_failure
  run "$AGENTCTL_BIN" liveness --peek extra
  assert_failure
}

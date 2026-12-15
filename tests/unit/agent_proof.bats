#!/usr/bin/env bats
# agent-proof.sh's verdict: one vocabulary, a fixed precedence, and a refusal of any
# word outside it. Every runner on the fleet scores its pass through this, so the order
# below is the whole contract readers (fleet-liveness, mqtt, briefing) rely on.

setup() {
  load '../vendor/bats-support/load'
  load '../vendor/bats-assert/load'
  load '../helpers/sandbox'
  sandbox_init basic
  # shellcheck source=/dev/null
  . "$REPO_ROOT/.local/lib/agent-proof.sh"
  ART="$SANDBOX/artifact"; LOG="$SANDBOX/run.log"
  : > "$ART"; : > "$LOG"
  export AGENT_ASK_ROOT="$HOME/.agent/asks" AGENTCTL_NAME=demo-runner
}

_ask() {  # _ask <agent> <status>
  mkdir -p "$AGENT_ASK_ROOT/demo"
  printf 'id: X\nagent: %s\nstatus: %s\n' "$1" "$2" > "$AGENT_ASK_ROOT/demo/$RANDOM.md"
}

@test "a non-zero exit is FAILED even when the artifact changed" {
  # The max-turns case: the run touched its file, then died. It scored WORKED before.
  proof_watch "$ART"; echo more >> "$ART"
  run proof_verdict "$LOG" 1
  assert_failure
  assert_output FAILED
}

@test "exit 0 with a changed artifact is WORKED (negative control for the test above)" {
  proof_watch "$ART"; echo more >> "$ART"
  run proof_verdict "$LOG" 0
  assert_success
  assert_output WORKED
}

@test "a plan instead of work is STALLED even when the artifact changed" {
  proof_watch "$ART"; echo more >> "$ART"; echo 'ready for your approval' > "$LOG"
  run proof_verdict "$LOG" 0
  assert_output STALLED
}

@test "a pending ask this runner posted during the pass is BLOCKED, and beats WORKED" {
  proof_watch "$ART"; echo more >> "$ART"; _ask demo-runner pending
  run proof_verdict "$LOG" 0
  assert_success
  assert_output BLOCKED
}

@test "another agent's pending ask does not make this runner BLOCKED" {
  proof_watch "$ART"; _ask someone-else pending; echo 'nothing to promote' > "$LOG"
  run proof_verdict "$LOG" 0
  assert_output NOOP
}

@test "an ask this runner posted that is already answered is not BLOCKED" {
  proof_watch "$ART"; _ask demo-runner answered; echo 'nothing to promote' > "$LOG"
  run proof_verdict "$LOG" 0
  assert_output NOOP
}

@test "no change and no NOOP marker is STALLED" {
  proof_watch "$ART"
  run proof_verdict "$LOG" 0
  assert_failure
  assert_output STALLED
}

@test "proof_report writes a verdict from the vocabulary as given" {
  export AGENTCTL_STATE_DIR="$SANDBOX/state"
  proof_report demo-runner BLOCKED "held at gate"
  assert_equal "$(cat "$AGENTCTL_STATE_DIR/demo-runner/last-outcome")" BLOCKED
}

@test "held_since stands from the first BLOCKED pass, FAILED keeps it, PROOF_HELD_KEEP keeps it on a NOOP, and an open pass clears it" {
  export AGENTCTL_STATE_DIR="$SANDBOX/state"
  local d="$AGENTCTL_STATE_DIR/demo-runner"
  proof_outcome demo-runner BLOCKED "no account has room"
  echo 1000 > "$d/held_since"
  proof_outcome demo-runner BLOCKED "load 40 on 16 cores"
  assert_equal "$(cat "$d/held_since")" 1000
  assert_equal "$(cat "$d/held_why")" "load 40 on 16 cores"
  proof_outcome demo-runner FAILED "judge died"
  assert_equal "$(cat "$d/held_since")" 1000
  PROOF_HELD_KEEP=1 proof_report demo-runner NOOP "another pass is running"
  assert_equal "$(cat "$d/held_since")" 1000
  # Negative control: a pass past an open gate ends the hold.
  proof_report demo-runner NOOP "queue empty"
  assert [ ! -e "$d/held_since" ]
  assert [ ! -e "$d/held_why" ]
}

# ar-7123: fleet-liveness pages on a bad streak, so the streak is the contract it reads.
# _pass <name> - a new pass starts: agentctl's start seed writes PENDING
_pass() { mkdir -p "$AGENTCTL_STATE_DIR/$1"; printf PENDING > "$AGENTCTL_STATE_DIR/$1/last-outcome"; }

@test "bad_streak counts FAILED and STALLED passes in a row, and WORKED or NOOP ends it" {
  export AGENTCTL_STATE_DIR="$SANDBOX/state"
  local d="$AGENTCTL_STATE_DIR/demo-runner" v
  for v in WORKED NOOP; do
    _pass demo-runner; proof_outcome demo-runner FAILED "judge died"
    assert_equal "$(cat "$d/bad_streak")" 1
    _pass demo-runner; proof_outcome demo-runner STALLED "plan instead of work"
    assert_equal "$(cat "$d/bad_streak")" 2
    _pass demo-runner; proof_outcome demo-runner "$v" "pass $v"
    assert [ ! -e "$d/bad_streak" ]
  done
}

# agentctl-steps passes its longest bad step's count; anything that is not a count adds one as before.
@test "PROOF_BAD_STREAK sets a bad pass's count, and a value that is no count falls back to adding one" {
  export AGENTCTL_STATE_DIR="$SANDBOX/state"
  local d="$AGENTCTL_STATE_DIR/demo-runner"
  _pass demo-runner; PROOF_BAD_STREAK=3 proof_outcome demo-runner FAILED "step down"
  assert_equal "$(cat "$d/bad_streak")" 3
  _pass demo-runner; PROOF_BAD_STREAK=0 proof_outcome demo-runner FAILED "step down"
  assert_equal "$(cat "$d/bad_streak")" 4
  _pass demo-runner; PROOF_BAD_STREAK=x proof_outcome demo-runner FAILED "step down"
  assert_equal "$(cat "$d/bad_streak")" 5
  # Negative control: a good pass ends the count whatever the override says.
  _pass demo-runner; PROOF_BAD_STREAK=3 proof_outcome demo-runner WORKED ok
  assert [ ! -e "$d/bad_streak" ]
}

# A BLOCKED pass did no work, so FAILED, BLOCKED, FAILED is a fault that stood through the hold.
@test "a BLOCKED pass leaves the bad streak as it is" {
  export AGENTCTL_STATE_DIR="$SANDBOX/state"
  local d="$AGENTCTL_STATE_DIR/demo-runner"
  _pass demo-runner; proof_outcome demo-runner FAILED "judge died"
  _pass demo-runner; proof_outcome demo-runner BLOCKED "budget"
  assert_equal "$(cat "$d/bad_streak")" 1
  _pass demo-runner; proof_outcome demo-runner FAILED "judge died"
  assert_equal "$(cat "$d/bad_streak")" 2
}

# A persistent runner (agentctl-inbox-triage --watch) reports once per sweep inside one unit run,
# with no PENDING seed between: each sweep is a pass, so a failing loop pages on its second sweep.
@test "every bad report is a pass: a looping runner's failed sweeps make a streak with no seed between" {
  export AGENTCTL_STATE_DIR="$SANDBOX/state"
  local d="$AGENTCTL_STATE_DIR/demo-runner"
  _pass demo-runner
  proof_outcome demo-runner FAILED "sweep 1"
  assert_equal "$(cat "$d/bad_streak")" 1
  proof_outcome demo-runner FAILED "sweep 2"
  assert_equal "$(cat "$d/bad_streak")" 2
  # Negative control: a good sweep ends it.
  proof_outcome demo-runner WORKED "sweep 3"
  assert [ ! -e "$d/bad_streak" ]
}

# A runner paging before the count existed has no bad_streak: its next bad pass is its second.
@test "a bad last-outcome with no bad_streak counts as one bad pass; a good one does not" {
  export AGENTCTL_STATE_DIR="$SANDBOX/state"
  local d="$AGENTCTL_STATE_DIR/demo-runner"
  mkdir -p "$d"
  printf FAILED > "$d/last-outcome"
  proof_streak_carry demo-runner
  _pass demo-runner; proof_outcome demo-runner FAILED "still broken"
  assert_equal "$(cat "$d/bad_streak")" 2
  # Negative control: a good verdict before it carries nothing.
  rm -f "$d/bad_streak"
  printf WORKED > "$d/last-outcome"
  proof_streak_carry demo-runner
  assert [ ! -e "$d/bad_streak" ]
  _pass demo-runner; proof_outcome demo-runner STALLED "plan instead of work"
  assert_equal "$(cat "$d/bad_streak")" 1
}

# 2026-11-26/27 (ar-4387): floor starts kept the hold, so a 9h Stopped line stood over 43 starts.
@test "a WORKED pass ends the hold even past a closed gate, and the next BLOCKED pass starts a new one" {
  export AGENTCTL_STATE_DIR="$SANDBOX/state"
  local d="$AGENTCTL_STATE_DIR/demo-runner"
  proof_outcome demo-runner BLOCKED "no account has room"
  echo 1000 > "$d/held_since"
  PROOF_HELD_KEEP=1 proof_report demo-runner WORKED "started on the red floor"
  assert [ ! -e "$d/held_since" ]
  assert [ ! -e "$d/held_why" ]
  proof_outcome demo-runner BLOCKED "no account has room"
  [ "$(cat "$d/held_since")" -gt 1000 ] || fail "the BLOCKED pass after a start kept the first one: $(cat "$d/held_since")"
}

@test "proof_hold_end ends any hold, where proof_unhold ends only a hold that names its reason" {
  export AGENTCTL_STATE_DIR="$SANDBOX/state"
  local d="$AGENTCTL_STATE_DIR/demo-runner"
  proof_outcome demo-runner BLOCKED "no account has room"
  proof_unhold demo-runner "load 40 on 16 cores"
  assert [ -s "$d/held_since" ]
  proof_unhold demo-runner ""
  assert [ -s "$d/held_since" ]
  proof_hold_end demo-runner
  assert [ ! -e "$d/held_since" ]
  assert [ ! -e "$d/held_why" ]
  # No hold, nothing to end, and no state written.
  run proof_hold_end other-runner
  assert_success
  assert [ ! -e "$AGENTCTL_STATE_DIR/other-runner" ]
}

@test "proof_report records a word outside the vocabulary as FAILED, naming it" {
  export AGENTCTL_STATE_DIR="$SANDBOX/state"
  proof_report demo-runner DONE "all good"
  assert_equal "$(cat "$AGENTCTL_STATE_DIR/demo-runner/last-outcome")" FAILED
  run grep -c "all good why: invalid verdict 'DONE'" "$AGENTCTL_STATE_DIR/demo-runner/activity.log"
  assert_output 1
}

@test "a FAILED line carries every distinct reason proof_why was given, and the next pass starts clean" {
  export AGENTCTL_STATE_DIR="$SANDBOX/state"
  proof_why "the model returned no answer block"
  proof_why "notes board --json failed"
  proof_why "the model returned no answer block"
  proof_report demo-runner FAILED "filed 0"
  run tail -n 1 "$AGENTCTL_STATE_DIR/demo-runner/activity.log"
  assert_output --partial "outcome=FAILED filed 0 why: the model returned no answer block; notes board --json failed"
  proof_report demo-runner FAILED "filed 0"
  run tail -n 1 "$AGENTCTL_STATE_DIR/demo-runner/activity.log"
  assert_output --partial "outcome=FAILED filed 0 why: unrecorded"
}

@test "past AGENT_PROOF_WHY_MAX reasons the rest are counted" {
  export AGENTCTL_STATE_DIR="$SANDBOX/state" AGENT_PROOF_WHY_MAX=2
  proof_why a; proof_why b; proof_why c; proof_why d
  proof_report demo-runner STALLED
  run tail -n 1 "$AGENTCTL_STATE_DIR/demo-runner/activity.log"
  assert_output --partial "outcome=STALLED why: a; b (+2 more)"
}

@test "WORKED and NOOP carry no why (negative control)" {
  export AGENTCTL_STATE_DIR="$SANDBOX/state"
  proof_why "a reason nobody needs"
  proof_report demo-runner WORKED "filed 3"
  proof_report demo-runner NOOP "nothing to do"
  run grep -c 'why:' "$AGENTCTL_STATE_DIR/demo-runner/activity.log"
  assert_output 0
}

@test "proof_outcome makes a failure's words its reason and keeps a success's words as detail" {
  export AGENTCTL_STATE_DIR="$SANDBOX/state"
  proof_outcome demo-runner FAILED "no notes binary"
  proof_outcome demo-runner WORKED "filed 3"
  proof_outcome demo-runner STALLED
  run cat "$AGENTCTL_STATE_DIR/demo-runner/activity.log"
  assert_line --partial "outcome=FAILED why: no notes binary"
  assert_line --partial "outcome=WORKED filed 3"
  assert_line --partial "outcome=STALLED why: unrecorded"
}

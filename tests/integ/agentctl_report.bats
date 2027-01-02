#!/usr/bin/env bats
# agentctl's runner status contract, exercised as a real subprocess.
#
# The contract is a FILE, not a command: every headless runner publishes key=value at
# ~/.local/state/agentctl/<name>/status, and readers (fleet-view, the cockpit) parse that file
# directly. So these tests assert on the file the writer leaves behind, never on its stdout
# -- if `report` starts writing a different shape, the readers break silently and only this
# tier notices. The keys are state/project/item/detail/next/updated.
#
# Two properties matter more than the rest and are each pinned by a test below:
#   MERGE      `report item=...` must not wipe `project`, or a runner reporting progress
#              erases the very field that says which project it is on.
#   FAIL LOUD  an unknown key or state is rejected. A typo'd key that got stored would sit
#              in a file nobody reads, looking exactly like a runner that never reported.

setup() {
  load '../vendor/bats-support/load'
  load '../vendor/bats-assert/load'
  load '../helpers/sandbox'
  sandbox_init basic
  STATUS="$AGENTCTL_STATE_DIR/alpha/status"
}

# field <key> — the contract file's value for one key.
field() { awk -F= -v k="$1" '$1 == k { sub(/^[^=]*=/, ""); print; exit }' "$STATUS"; }

# ── the shape it writes ──────────────────────────────────────────────────────

@test "report writes the contract file with every documented key" {
  run "$AGENTCTL_BIN" report --name alpha state=working project=bnb-platform item='sprint resume'
  assert_success
  [ -f "$STATUS" ]
  assert_equal "$(field state)" 'working'
  assert_equal "$(field project)" 'bnb-platform'
  assert_equal "$(field item)" 'sprint resume'
  # `updated` is stamped by the writer, never by the caller -- a reader uses it for staleness.
  [[ "$(field updated)" =~ ^[0-9]+$ ]]
}

@test "the file is exactly one line per key, so a reader can parse it line-wise" {
  "$AGENTCTL_BIN" report --name alpha state=idle
  run wc -l < "$STATUS"
  assert_output '6'
}

@test "a multi-line value is flattened instead of forging extra records" {
  # A runner reporting a command's output would otherwise inject `item`-looking lines.
  "$AGENTCTL_BIN" report --name alpha "item=$(printf 'first\nsecond')"
  assert_equal "$(wc -l < "$STATUS")" '6'
  assert_equal "$(field item)" 'first second'
}

# ── merge ────────────────────────────────────────────────────────────────────

@test "a later report merges: reporting item alone keeps project" {
  "$AGENTCTL_BIN" report --name alpha state=working project=bnb-platform item='first thing'
  "$AGENTCTL_BIN" report --name alpha item='second thing'
  assert_equal "$(field project)" 'bnb-platform'
  assert_equal "$(field state)" 'working'
  assert_equal "$(field item)" 'second thing'
}

@test "an explicitly empty value clears that key without clearing the others" {
  "$AGENTCTL_BIN" report --name alpha state=blocked project=dotfiles item='waiting'
  "$AGENTCTL_BIN" report --name alpha item=
  assert_equal "$(field item)" ''
  assert_equal "$(field project)" 'dotfiles'
}

# ── fail loud ────────────────────────────────────────────────────────────────

@test "an unknown key is rejected rather than stored" {
  run "$AGENTCTL_BIN" report --name alpha statu=working
  assert_failure
  assert_output --partial 'unknown key'
  [ ! -f "$STATUS" ]
}

@test "an unknown state is rejected: the vocabulary is what drives a reader's glyph" {
  run "$AGENTCTL_BIN" report --name alpha state=busy
  assert_failure
  assert_output --partial 'unknown state'
}

@test "every documented state is accepted" {
  local s
  for s in working idle ok blocked error; do
    run "$AGENTCTL_BIN" report --name alpha "state=$s"
    assert_success
    assert_equal "$(field state)" "$s"
  done
}

@test "a bare word that is not key=value is rejected" {
  run "$AGENTCTL_BIN" report --name alpha working
  assert_failure
  assert_output --partial 'key=value'
}

@test "a report with nothing to say is an error, not an empty write" {
  run "$AGENTCTL_BIN" report --name alpha
  assert_failure
  [ ! -f "$STATUS" ]
}

# ── who am I ─────────────────────────────────────────────────────────────────

@test "the name comes from AGENTCTL_NAME when --name is absent" {
  # This is the path every runner actually uses: agentctl@.service exports AGENTCTL_NAME=%i,
  # so a runner's own script says `agentctl report item=...` and never hardcodes its name.
  AGENTCTL_NAME=alpha run "$AGENTCTL_BIN" report state=ok
  assert_success
  assert_equal "$(field state)" 'ok'
}

@test "--name wins over AGENTCTL_NAME" {
  AGENTCTL_NAME=beta run "$AGENTCTL_BIN" report --name alpha state=ok
  assert_success
  [ -f "$STATUS" ]
  [ ! -f "$AGENTCTL_STATE_DIR/beta/status" ]
}

@test "no name from either source is an error, not a file called ''" {
  run env -u AGENTCTL_NAME "$AGENTCTL_BIN" report state=ok
  assert_failure
  assert_output --partial 'no agent name'
}

# ── the engine-side lifecycle envelope ───────────────────────────────────────
# agentctl@.service wires these two in, so every runner has a baseline status without
# touching its own script. That is what makes the contract adoptable one runner at a time.

@test "--lifecycle start marks the runner working and clears the previous item" {
  "$AGENTCTL_BIN" report --name alpha state=idle project=dotfiles item='last run did a thing' next=1793990000
  run "$AGENTCTL_BIN" report --name alpha --lifecycle start
  assert_success
  assert_equal "$(field state)" 'working'
  assert_equal "$(field item)" ''
  # A retry the last run scheduled is that run's: a fresh start is the try.
  assert_equal "$(field next)" ''
  # project survives a restart: it is a property of the runner, not of one fire.
  assert_equal "$(field project)" 'dotfiles'
}

@test "--lifecycle stop on a clean exit reports idle" {
  SERVICE_RESULT=success EXIT_STATUS=0 run "$AGENTCTL_BIN" report --name alpha --lifecycle stop
  assert_success
  assert_equal "$(field state)" 'idle'
}

@test "--lifecycle stop on a failure reports error and keeps the systemd cause" {
  # The whole point: a oneshot that died looks identical to an idle one in ActiveState.
  SERVICE_RESULT=exit-code EXIT_STATUS=2 run "$AGENTCTL_BIN" report --name alpha --lifecycle stop
  assert_success
  assert_equal "$(field state)" 'error'
  assert_output ''
  run cat "$STATUS"
  assert_output --partial 'exit-code'
  assert_output --partial 'exit=2'
}

@test "--lifecycle stop on a skipped start says whether the runners hold skipped it; another lease holder's skip leaves the status as the last run left it" {
  # The last run here, an hour old. A fresh `updated` over it read as current off the holder (ar-7982).
  mkdir -p "${STATUS%/*}"
  printf 'state=working\nproject=p\nitem=old\ndetail=\nnext=\nupdated=%s\n' "$(( $(date +%s) - 3600 ))" > "$STATUS"
  touch -d '1 hour ago' "$STATUS"
  cp -p "$STATUS" "$SANDBOX/status.before"
  FLEET_LEASE_STUB_RC=1 FLEET_LEASE_STUB_OUT='fleet-lease: b holds the fleet lease until 10:00 (on origin)' SERVICE_RESULT=exec-condition run "$AGENTCTL_BIN" report --name alpha --lifecycle stop
  assert_success
  cmp "$STATUS" "$SANDBOX/status.before"
  [ "$(stat -c %Y "$STATUS")" = "$(stat -c %Y "$SANDBOX/status.before")" ]
  # The fire was the holder's run: liveness here reads lease_skip, and a start here ends it.
  assert_equal "$(cat "$AGENTCTL_STATE_DIR/alpha/lease_skip")" 'b holds the fleet lease until 10:00 (on origin)'
  "$AGENTCTL_BIN" report --name alpha --lifecycle start
  [ ! -e "$AGENTCTL_STATE_DIR/alpha/lease_skip" ]
  # No machine known to hold the lease is a fault: maybe no machine runs the lane.
  FLEET_LEASE_STUB_RC=2 FLEET_LEASE_STUB_OUT='fleet-lease: no machine is known to hold the fleet lease: fleet-lease status' SERVICE_RESULT=exec-condition run "$AGENTCTL_BIN" report --name alpha --lifecycle stop
  assert_equal "$(field state)" 'error'
  # The lease held here and the runners holds free: the gate failed, and the detail counts the skips.
  : > "$AGENTCTL_STATE_DIR/alpha/lease_skip"
  SERVICE_RESULT=exec-condition run "$AGENTCTL_BIN" report --name alpha --lifecycle stop
  assert_equal "$(field detail)" 'skipped on the lease holder (1 in a row)'
  [ ! -e "$AGENTCTL_STATE_DIR/alpha/lease_skip" ]
  sandbox_hold_runners
  SERVICE_RESULT=exec-condition run "$AGENTCTL_BIN" report --name alpha --lifecycle stop
  assert_equal "$(field detail)" 'held: runners'
}

@test "skip_streak counts skips on the lease holder with the runners holds free; a start, the hold or another holder ends it" {
  local sf="$AGENTCTL_STATE_DIR/alpha/skip_streak" i
  for i in 1 2 3; do SERVICE_RESULT=exec-condition "$AGENTCTL_BIN" report --name alpha --lifecycle stop; done
  assert_equal "$(cat "$sf")" 3
  "$AGENTCTL_BIN" report --name alpha --lifecycle start
  [ ! -e "$sf" ]
  SERVICE_RESULT=exec-condition "$AGENTCTL_BIN" report --name alpha --lifecycle stop
  assert_equal "$(cat "$sf")" 1
  FLEET_LEASE_STUB_RC=1 SERVICE_RESULT=exec-condition "$AGENTCTL_BIN" report --name alpha --lifecycle stop
  [ ! -e "$sf" ]
  SERVICE_RESULT=exec-condition "$AGENTCTL_BIN" report --name alpha --lifecycle stop
  sandbox_hold_runners
  SERVICE_RESULT=exec-condition "$AGENTCTL_BIN" report --name alpha --lifecycle stop
  [ ! -e "$sf" ]
  # Negative control: a runner switched off is skipped by its own check, not a failed gate.
  sandbox_release_runners
  printf 'NAME=alpha\nENABLED=no\n' > "$AGENTCTL_CONF_DIR/alpha.conf"
  SERVICE_RESULT=exec-condition run "$AGENTCTL_BIN" report --name alpha --lifecycle stop
  [ ! -e "$sf" ]
  assert_equal "$(field detail)" 'a start condition skipped it'
}

# ar-11646: project-index skipped every start for five days under a runners hold and nothing said so.
@test "skip_since stamps the first skip since a start and keeps it across skips; a start, a lease skip or the runner's own switch removes it" {
  local ss="$AGENTCTL_STATE_DIR/alpha/skip_since"
  sandbox_hold_runners
  SERVICE_RESULT=exec-condition "$AGENTCTL_BIN" report --name alpha --lifecycle stop
  [[ "$(cat "$ss")" =~ ^[0-9]+$ ]]
  printf '1000' > "$ss"
  SERVICE_RESULT=exec-condition "$AGENTCTL_BIN" report --name alpha --lifecycle stop
  assert_equal "$(cat "$ss")" 1000
  "$AGENTCTL_BIN" report --name alpha --lifecycle start
  [ ! -e "$ss" ]
  # Another machine held the lease: that fire was the holder's run, not a skip of this lane.
  sandbox_release_runners
  SERVICE_RESULT=exec-condition "$AGENTCTL_BIN" report --name alpha --lifecycle stop
  [ -e "$ss" ]
  FLEET_LEASE_STUB_RC=1 SERVICE_RESULT=exec-condition "$AGENTCTL_BIN" report --name alpha --lifecycle stop
  [ ! -e "$ss" ]
  # A runner switched off is out of liveness's scope, and its stamp would outlive its switch, under a hold too.
  SERVICE_RESULT=exec-condition "$AGENTCTL_BIN" report --name alpha --lifecycle stop
  printf 'NAME=alpha\nENABLED=no\n' > "$AGENTCTL_CONF_DIR/alpha.conf"
  sandbox_hold_runners
  SERVICE_RESULT=exec-condition "$AGENTCTL_BIN" report --name alpha --lifecycle stop
  [ ! -e "$ss" ]
}

@test "--lifecycle stop preserves what the runner last said it was doing" {
  "$AGENTCTL_BIN" report --name alpha project=bnb-platform item='shipped PR #12'
  SERVICE_RESULT=success run "$AGENTCTL_BIN" report --name alpha --lifecycle stop
  assert_equal "$(field item)" 'shipped PR #12'
  assert_equal "$(field project)" 'bnb-platform'
}

@test "an unknown lifecycle is rejected" {
  run "$AGENTCTL_BIN" report --name alpha --lifecycle sideways
  assert_failure
  assert_output --partial 'unknown lifecycle'
}

# ── atomicity + hygiene ──────────────────────────────────────────────────────

@test "the replace is atomic: no temp file is left beside the status file" {
  # A reader polls this file; it must never see a partial write, and never a stray sibling
  # it might mistake for state.
  "$AGENTCTL_BIN" report --name alpha state=ok
  "$AGENTCTL_BIN" report --name alpha state=idle
  run bash -c 'ls -A "$AGENTCTL_STATE_DIR/alpha"'
  assert_output 'status'
}

@test "reporting creates the runner's state dir when it has never run" {
  [ ! -d "$AGENTCTL_STATE_DIR/fresh" ]
  run "$AGENTCTL_BIN" report --name fresh state=working
  assert_success
  [ -f "$AGENTCTL_STATE_DIR/fresh/status" ]
}

@test "reporting does not disturb the runner's activity log" {
  seed_runner alpha 'an earlier activity line'
  "$AGENTCTL_BIN" report --name alpha state=ok
  run cat "$AGENTCTL_STATE_DIR/alpha/activity.log"
  assert_output --partial 'an earlier activity line'
}

# ── it shows up in `agentctl status` ─────────────────────────────────────────

@test "status surfaces the reported payload next to the systemd envelope" {
  seed_runner alpha
  "$AGENTCTL_BIN" report --name alpha state=blocked project=bnb-platform item='needs a human'
  run "$AGENTCTL_BIN" status alpha
  assert_success
  assert_output --partial 'reported: blocked'
  assert_output --partial 'bnb-platform'
  assert_output --partial 'needs a human'
}

@test "status names the runner's last verdict with that run's activity line" {
  seed_runner alpha
  mkdir -p "$AGENTCTL_STATE_DIR/alpha"
  printf 'WORKED' > "$AGENTCTL_STATE_DIR/alpha/last-outcome"
  printf '[2026-11-04T11:00:00-08:00] outcome=NOOP an earlier run\n[2026-11-04T12:04:09-08:00] outcome=WORKED pass 766abf32: 4 due, 14m\n' \
    > "$AGENTCTL_STATE_DIR/alpha/activity.log"
  run "$AGENTCTL_BIN" status alpha
  assert_success
  assert_line '  outcome:  WORKED pass 766abf32: 4 due, 14m'
  # Negative control: the stop envelope promoted the verdict with no line of its own, so the
  # newest line is an earlier run's and is not shown as this one's.
  printf 'STALLED' > "$AGENTCTL_STATE_DIR/alpha/last-outcome"
  run "$AGENTCTL_BIN" status alpha
  assert_line '  outcome:  STALLED'
}

@test "status on a runner that never reported omits the block entirely" {
  seed_runner quiet
  run "$AGENTCTL_BIN" status quiet
  assert_success
  refute_output --partial 'reported:'
}

# ── the proof-contract envelope (PENDING -> STALLED) ─────────────────────────
# The distinction this buys: "never wired" and "ran and said nothing" used to be
# the same observable (an absent last-outcome) and need different fixes.

@test "--lifecycle start seeds PENDING so silence stops reading as unwired" {
  run "$AGENTCTL_BIN" report --name probe --lifecycle start
  assert_success
  assert_equal "$(cat "$AGENTCTL_STATE_DIR/probe/last-outcome")" 'PENDING'
}

@test "--lifecycle stop promotes an untouched PENDING to STALLED" {
  "$AGENTCTL_BIN" report --name probe --lifecycle start
  run "$AGENTCTL_BIN" report --name probe --lifecycle stop
  assert_success
  assert_equal "$(cat "$AGENTCTL_STATE_DIR/probe/last-outcome")" 'STALLED'
  # A pass that reports one of the five words ends with it; any other word is recorded as FAILED.
  local w d
  . "$REPO_ROOT/.local/lib/agent-proof.sh"
  for w in WORKED NOOP BLOCKED FAILED STALLED DONE; do
    d="w-${w,,}"
    "$AGENTCTL_BIN" report --name "$d" --lifecycle start
    proof_report "$d" "$w" 'said'
    "$AGENTCTL_BIN" report --name "$d" --lifecycle stop
    assert_equal "$(cat "$AGENTCTL_STATE_DIR/$d/last-outcome")" "${w/DONE/FAILED}"
  done
}

@test "the STALLED promotion logs its why, so a triage row has detail (ar-6922)" {
  "$AGENTCTL_BIN" report --name probe --lifecycle start
  SERVICE_RESULT=exit-code EXIT_STATUS=1 run "$AGENTCTL_BIN" report --name probe --lifecycle stop
  assert_success
  run tail -1 "$AGENTCTL_STATE_DIR/probe/activity.log"
  assert_output --regexp '^\[[0-9T:+-]+\] outcome=STALLED why: exited without reporting an outcome \(result=exit-code exit=1\)$'
}

# ar-9313: systemd-oomd kills the unit's whole cgroup, ExecStopPost with it, so the stop report never
# runs. The OnFailure= handler (agentctl-missed@.service) runs `report --lifecycle missed` outside that
# cgroup with systemd's MONITOR_* variables; this is the 06:49 briefing on razer on 2026-12-12.
@test "an oomd-killed briefing whose stop hook died is recorded FAILED by the OnFailure handler (ar-9313)" {
  local d="$AGENTCTL_STATE_DIR/briefing"
  INVOCATION_ID=inv1 "$AGENTCTL_BIN" report --name briefing --lifecycle start
  assert_equal "$(cat "$d/last-outcome")" PENDING
  # No stop report: oomd killed it with the runner.
  MONITOR_SERVICE_RESULT=oom-kill MONITOR_EXIT_CODE=killed MONITOR_EXIT_STATUS=KILL MONITOR_INVOCATION_ID=inv1 \
    run "$AGENTCTL_BIN" report --name briefing --lifecycle missed
  assert_success
  assert_equal "$(cat "$d/last-outcome")" FAILED
  # One bad pass: liveness pages only on the second in a row (agentctl_liveness.bats "one bad pass is no fault").
  assert_equal "$(cat "$d/bad_streak")" 1
  run tail -1 "$d/activity.log"
  assert_output --regexp 'outcome=FAILED why: killed by the OOM killer \(result=oom-kill exit=KILL\)$'
  run jq -c '[.name, .invocation, .result, .exit, .outcome]' "$AGENTCTL_STATE_DIR/runs.jsonl"
  assert_output '["briefing","inv1","oom-kill","KILL","FAILED"]'
  assert [ ! -e "$d/run" ]
  assert_equal "$(awk -F= '$1 == "state" { print $2 }' "$d/status")" error
}

@test "a stop hook that did run records an OOM kill as FAILED, not STALLED (ar-9313)" {
  "$AGENTCTL_BIN" report --name probe --lifecycle start
  SERVICE_RESULT=oom-kill EXIT_STATUS=9 run "$AGENTCTL_BIN" report --name probe --lifecycle stop
  assert_success
  assert_equal "$(cat "$AGENTCTL_STATE_DIR/probe/last-outcome")" FAILED
}

@test "a stop hook records a death by SIGPIPE as FAILED and state=error, though systemd calls it success (ar-10085)" {
  "$AGENTCTL_BIN" report --name probe --lifecycle start
  SERVICE_RESULT=success EXIT_CODE=killed EXIT_STATUS=PIPE run "$AGENTCTL_BIN" report --name probe --lifecycle stop
  assert_success
  assert_equal "$(cat "$AGENTCTL_STATE_DIR/probe/last-outcome")" FAILED
  assert_equal "$(awk -F= '$1 == "state" { print $2 }' "$AGENTCTL_STATE_DIR/probe/status")" error
  run tail -1 "$AGENTCTL_STATE_DIR/probe/activity.log"
  assert_output --partial 'killed by SIGPIPE'
  # Negative control: a clean exit by another signal (SIGTERM on stop) stays STALLED and idle.
  "$AGENTCTL_BIN" report --name probe --lifecycle start
  SERVICE_RESULT=success EXIT_CODE=killed EXIT_STATUS=TERM "$AGENTCTL_BIN" report --name probe --lifecycle stop
  assert_equal "$(cat "$AGENTCTL_STATE_DIR/probe/last-outcome")" STALLED
  assert_equal "$(awk -F= '$1 == "state" { print $2 }' "$AGENTCTL_STATE_DIR/probe/status")" idle
}

@test "the OnFailure handler does nothing after a stop hook that ran: one ledger line (ar-9313)" {
  INVOCATION_ID=inv1 "$AGENTCTL_BIN" report --name probe --lifecycle start
  INVOCATION_ID=inv1 SERVICE_RESULT=exit-code EXIT_STATUS=1 "$AGENTCTL_BIN" report --name probe --lifecycle stop
  MONITOR_SERVICE_RESULT=exit-code MONITOR_EXIT_STATUS=1 MONITOR_INVOCATION_ID=inv1 \
    run "$AGENTCTL_BIN" report --name probe --lifecycle missed
  assert_success
  assert_equal "$(cat "$AGENTCTL_STATE_DIR/probe/last-outcome")" STALLED
  assert_equal "$(wc -l < "$AGENTCTL_STATE_DIR/runs.jsonl")" 1
}

@test "the OnFailure handler leaves a run it does not name alone: a restart's next run stays PENDING (ar-9313)" {
  local d="$AGENTCTL_STATE_DIR/probe"
  INVOCATION_ID=inv2 "$AGENTCTL_BIN" report --name probe --lifecycle start
  MONITOR_SERVICE_RESULT=oom-kill MONITOR_EXIT_STATUS=KILL MONITOR_INVOCATION_ID=inv1 \
    run "$AGENTCTL_BIN" report --name probe --lifecycle missed
  assert_success
  assert_equal "$(cat "$d/last-outcome")" PENDING
  assert [ -e "$d/run" ]
  assert [ ! -e "$AGENTCTL_STATE_DIR/runs.jsonl" ]
  # Negative control: no MONITOR_INVOCATION_ID (run by hand, or a systemd too old to set it) does nothing either.
  MONITOR_SERVICE_RESULT=oom-kill run "$AGENTCTL_BIN" report --name probe --lifecycle missed
  assert_success
  assert_equal "$(cat "$d/last-outcome")" PENDING
}

@test "a STALLED promotion counts toward the bad streak, and a reported pass clears it (ar-7123)" {
  local d="$AGENTCTL_STATE_DIR/probe"
  "$AGENTCTL_BIN" report --name probe --lifecycle start
  "$AGENTCTL_BIN" report --name probe --lifecycle stop
  assert_equal "$(cat "$d/bad_streak")" 1
  "$AGENTCTL_BIN" report --name probe --lifecycle start
  "$AGENTCTL_BIN" report --name probe --lifecycle stop
  assert_equal "$(cat "$d/bad_streak")" 2
  # Negative control: a pass the runner reported (proof_report WORKED) ends the streak.
  AGENTCTL_STATE_DIR="$AGENTCTL_STATE_DIR" bash -c '. "$1"; proof_report probe WORKED' _ "$REPO_ROOT/.local/lib/agent-proof.sh"
  assert [ ! -e "$d/bad_streak" ]
}

# The start seed overwrites last-outcome with PENDING, so a FAILED from before the count existed is
# carried there as one bad pass; the runner's next bad pass is its second.
@test "a start carries a bad verdict with no streak on file as one bad pass (ar-7123)" {
  local d="$AGENTCTL_STATE_DIR/probe"
  mkdir -p "$d"
  printf FAILED > "$d/last-outcome"
  "$AGENTCTL_BIN" report --name probe --lifecycle start
  assert_equal "$(cat "$d/last-outcome")" PENDING
  assert_equal "$(cat "$d/bad_streak")" 1
  "$AGENTCTL_BIN" report --name probe --lifecycle stop
  assert_equal "$(cat "$d/bad_streak")" 2
}

@test "a runner's own verdict survives the stop envelope" {
  # The whole point: the engine only fills the gap. A runner that DID report must
  # not have its answer overwritten with STALLED.
  "$AGENTCTL_BIN" report --name probe --lifecycle start
  printf 'WORKED' > "$AGENTCTL_STATE_DIR/probe/last-outcome"
  "$AGENTCTL_BIN" report --name probe --lifecycle stop
  assert_equal "$(cat "$AGENTCTL_STATE_DIR/probe/last-outcome")" 'WORKED'
}

@test "NOOP also survives, not just WORKED" {
  # Negative control for the test above: if promote matched on 'not STALLED'
  # rather than 'is PENDING', NOOP would be clobbered and that test would still pass.
  "$AGENTCTL_BIN" report --name probe --lifecycle start
  printf 'NOOP' > "$AGENTCTL_STATE_DIR/probe/last-outcome"
  "$AGENTCTL_BIN" report --name probe --lifecycle stop
  assert_equal "$(cat "$AGENTCTL_STATE_DIR/probe/last-outcome")" 'NOOP'
}

@test "stop on a runner that never started does not invent an outcome" {
  run "$AGENTCTL_BIN" report --name never --lifecycle stop
  assert_success
  [ ! -e "$AGENTCTL_STATE_DIR/never/last-outcome" ]
}

# --- the run ledger (runs.jsonl) ---
# One line per finished run, with that run's byte range in the shared stdout/stderr logs:
# hub-core's Jobs view lists the lines and opens a run's log by its range.

ledger() { cat "$AGENTCTL_STATE_DIR/runs.jsonl"; }
line() { sed -n "${1}p" "$AGENTCTL_STATE_DIR/runs.jsonl"; }

@test "a start/stop pair appends one ledger line with the run's own log range" {
  printf 'old run\n' > "$AGENTCTL_STATE_DIR/probe.stdout.log"
  INVOCATION_ID=abc123 "$AGENTCTL_BIN" report --name probe --lifecycle start
  printf 'this run\n' >> "$AGENTCTL_STATE_DIR/probe.stdout.log"
  printf 'WORKED' > "$AGENTCTL_STATE_DIR/probe/last-outcome"
  INVOCATION_ID=abc123 SERVICE_RESULT=success EXIT_STATUS=0 \
    run "$AGENTCTL_BIN" report --name probe --lifecycle stop
  assert_success
  assert_equal "$(wc -l < "$AGENTCTL_STATE_DIR/runs.jsonl")" '1'
  run jq -c '[.name, .invocation, .result, .outcome, .out, .err]' "$AGENTCTL_STATE_DIR/runs.jsonl"
  assert_output '["probe","abc123","success","WORKED",[8,17],[0,0]]'
  run jq -e '.finished >= .started' "$AGENTCTL_STATE_DIR/runs.jsonl"
  assert_success
}

@test "the next run starts where the last one stopped" {
  "$AGENTCTL_BIN" report --name probe --lifecycle start
  printf 'one\n' >> "$AGENTCTL_STATE_DIR/probe.stdout.log"
  SERVICE_RESULT=success "$AGENTCTL_BIN" report --name probe --lifecycle stop
  "$AGENTCTL_BIN" report --name probe --lifecycle start
  printf 'two\n' >> "$AGENTCTL_STATE_DIR/probe.stdout.log"
  SERVICE_RESULT=exit-code EXIT_STATUS=1 "$AGENTCTL_BIN" report --name probe --lifecycle stop
  run jq -c '.out' "$AGENTCTL_STATE_DIR/runs.jsonl"
  assert_output $'[0,4]\n[4,8]'
  assert_equal "$(line 2 | jq -r '.result + " " + .exit')" 'exit-code 1'
}

@test "a log truncated by logrotate mid-run reads from its start, not past its end" {
  printf '%0100d\n' 0 > "$AGENTCTL_STATE_DIR/probe.stdout.log"
  "$AGENTCTL_BIN" report --name probe --lifecycle start
  printf 'after rotate\n' > "$AGENTCTL_STATE_DIR/probe.stdout.log"
  SERVICE_RESULT=success "$AGENTCTL_BIN" report --name probe --lifecycle stop
  assert_equal "$(jq -c .out "$AGENTCTL_STATE_DIR/runs.jsonl")" '[0,13]'
}

@test "a skipped start writes no ledger line" {
  SERVICE_RESULT=exec-condition run "$AGENTCTL_BIN" report --name probe --lifecycle stop
  assert_success
  [ ! -e "$AGENTCTL_STATE_DIR/runs.jsonl" ]
}

@test "a stop with no recorded start still writes valid JSON" {
  # Negative control for the start sidecar: a run that began before this code shipped.
  SERVICE_RESULT=success "$AGENTCTL_BIN" report --name probe --lifecycle stop
  run jq -e '.started == null and .name == "probe"' "$AGENTCTL_STATE_DIR/runs.jsonl"
  assert_success
}

@test "a hostile value cannot break the line's JSON" {
  "$AGENTCTL_BIN" report --name probe --lifecycle start
  SERVICE_RESULT='x","injected":"1' EXIT_STATUS='2\' "$AGENTCTL_BIN" report --name probe --lifecycle stop
  run jq -e 'has("injected") | not' "$AGENTCTL_STATE_DIR/runs.jsonl"
  assert_success
}

# --- the Home Assistant mirror cannot fail a runner ---
# ExecStartPost runs `report --lifecycle start` under the user manager's 15s start timeout,
# and its `-` prefix forgives an exit code but not a timeout. On 2026-11-04 the publisher's
# scan took 34s at load 83 and fleet-dispatch failed to start five times.

@test "a publisher that hangs does not hold up or fail a stop report" {
  # Not exec: the hang is a CHILD of the publisher, as a stuck mosquitto_pub or scan would be.
  printf '#!/usr/bin/env bash\ntouch "%s/publisher-ran"\nsleep 30\n' "$SANDBOX" \
    > "$SANDBOX/bin/agent-mqtt-publish"
  chmod +x "$SANDBOX/bin/agent-mqtt-publish"
  local t0=$SECONDS
  AGENTCTL_MQTT_BUDGET=1 run "$AGENTCTL_BIN" report --name alpha --lifecycle stop
  assert_success
  # The stub ran (the bound was exercised, not skipped) and was cut well before its 30s.
  [ -f "$SANDBOX/publisher-ran" ]
  [ $((SECONDS - t0)) -lt 10 ]
  assert_equal "$(field state)" 'idle'
}

# A status write mirrors only its own runner: the whole snapshot cost about 9s of CPU on every
# lease-skipped tick of every singleton (ar-7541), and 5s and up to 1G inside every runner unit (ar-8477).
@test "every status write publishes only that runner's entity (ar-7541, ar-8477)" {
  printf '#!/usr/bin/env bash\nprintf "%%s\\n" "$*" >> "%s/publish.args"\n' "$SANDBOX" \
    > "$SANDBOX/bin/agent-mqtt-publish"
  chmod +x "$SANDBOX/bin/agent-mqtt-publish"
  SERVICE_RESULT=exec-condition run "$AGENTCTL_BIN" report --name alpha --lifecycle stop
  assert_success
  SERVICE_RESULT=success run "$AGENTCTL_BIN" report --name alpha --lifecycle stop
  assert_success
  # Another machine's lease skip changes no status, so it publishes nothing (ar-7982).
  FLEET_LEASE_STUB_RC=1 SERVICE_RESULT=exec-condition run "$AGENTCTL_BIN" report --name alpha --lifecycle stop
  assert_success
  run "$AGENTCTL_BIN" report --name beta state=working
  assert_success
  assert_equal "$(cat "$SANDBOX/publish.args")" $'--quiet --runner alpha\n--quiet --runner alpha\n--quiet --runner beta'
}

# The start report publishes in the background: ExecStartPost's 15s timeout is shared with the
# rest of the start phase, and a 5s publish budget on every start timed orphan-gc out at load 90
# (2026-11-21). The stub hangs for 30s and the publish budget is 10s, so a report that waited
# for it would take 10s; this one must return in well under that. The FIFO is held open
# read-write before the report runs, so the stub's write never blocks and the read below
# cannot hang: it proves the publisher did start, whenever it got there.
@test "a start report does not wait for the publisher" {
  mkfifo "$SANDBOX/ran"
  exec 7<>"$SANDBOX/ran"
  printf '#!/usr/bin/env bash\necho "$*" > "%s/ran"\nsleep 30\n' "$SANDBOX" \
    > "$SANDBOX/bin/agent-mqtt-publish"
  chmod +x "$SANDBOX/bin/agent-mqtt-publish"
  local t0=$SECONDS
  AGENTCTL_MQTT_BUDGET=10 run "$AGENTCTL_BIN" report --name alpha --lifecycle start
  assert_success
  [ $((SECONDS - t0)) -lt 5 ]
  assert_equal "$(field state)" 'working'
  read -r -t 10 -u 7 line
  exec 7>&-
  # It publishes this runner alone, as every status write does (ar-8477).
  assert_equal "$line" '--quiet --runner alpha'
}

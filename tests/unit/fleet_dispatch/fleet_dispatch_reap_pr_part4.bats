#!/usr/bin/env bats
# A part of fleet_dispatch_reap_pr.bats (see its header), split so each part fits one pool shard, under tests/shard.sh's SHARD_POOL_SECONDS (ar-8486).
# shard-seconds: 220 (main run 48349454627's per-test JUnit times for these tests, plus 20 for the ar-9893 test, measured: 16 s alone on the workstation, 2026-12-16; tests/shard.sh reads it until main's table lists this file)

load 'fleet_dispatch_reap_pr'


# 2026-11-25: #3516, #3538 and #3576 read red with every job cancelled at ~617s on starved runners. fix-ci
# may not rerun a timeout and found nothing to fix, so each spent two tries and sat escalated.
@test "reap: a PR red on runner timeouts only gets its failed jobs rerun once per head, no fix try; still cut after it, fix-ci" {
  local h1=1111111111111111111111111111111111111111 h2=2222222222222222222222222222222222222222
  pr_item OPEN
  run cmd_reap
  fix_ended "$h1" INFRA MERGEABLE 101,102
  run cmd_reap
  assert_success
  assert_output --partial "rerun queue item fix-crash (PR o/game#12 red at ${h1:0:12} on runner timeouts, run 101 102)"
  assert_called "gh run rerun 101 --failed -R o/game"
  assert_called "gh run rerun 102 --failed -R o/game"
  assert_equal "$(agent-queue show fix-crash --json | jq -r '[.state, .rerun_tries, .fix_tries // "", .pr_owner // ""] | join("|")')" "review|1 $h1||"
  # the rerun runs: still parked
  fix_ended "$h1" PENDING
  run cmd_reap
  assert_equal "$(agent-queue show fix-crash --json | jq -r .state)" review
  # NEGATIVE CONTROL: cut again at the same head, the code may hang, so it is fix-ci's red and no second rerun
  fix_ended "$h1" INFRA MERGEABLE 103
  run cmd_reap
  assert_output --partial "fix-ci queue item fix-crash (PR o/game#12 red at ${h1:0:12}, try 1 of 2)"
  refute_output --partial 'rerun queue item'
  assert_equal "$(grep -c 'gh run rerun 103' "$NOTES_FIXTURE/calls.log")" 0
  # an item already escalated at a head, as the 2026-11-25 three were, still gets that head's one rerun
  agent-queue set fix-crash "fix_human=$h2 fix" "fix_tries=2 $h2" >/dev/null
  fix_ended "$h2" INFRA MERGEABLE 104
  run cmd_reap
  assert_output --partial "rerun queue item fix-crash (PR o/game#12 red at ${h2:0:12} on runner timeouts, run 104)"
  assert_called "gh run rerun 104 --failed -R o/game"
}


# ar-8164: a job GitHub failed having run no step (its runner lost before it began) has no steps in the rollup,
# so the PR read FAIL, not INFRA, and a fix-ci try was spent on a red no fix could clear.
@test "reap: a PR red only on a job that ran no step and the gate after it is rerun once, no fix try; a failed step is fix-ci's, read once a head" {
  local h1=1111111111111111111111111111111111111111 h2=2222222222222222222222222222222222222222 h3=3333333333333333333333333333333333333333
  pr_item OPEN
  run cmd_reap
  steps_gh
  # a push since reap read the head: the rollup is another head's, so no verdict, no stamp, a fix try as before
  lost_rollup "$h2"
  fix_ended "$h1" FAIL MERGEABLE 101 11,13
  run cmd_reap
  assert_output --partial "fix-ci queue item fix-crash (PR o/game#12 red at ${h1:0:12}, try 1 of 2)"
  assert_equal "$(agent-queue show fix-crash --json | jq -r '.steps_read // "-"')" -
  agent-queue set fix-crash fix_tries= pr_owner= >/dev/null
  lost_rollup "$h1"
  fix_ended "$h1" FAIL MERGEABLE 101 11,13
  run cmd_reap
  assert_success
  assert_output --partial "rerun queue item fix-crash (PR o/game#12 red at ${h1:0:12} on runner timeouts, run 101)"
  refute_output --partial 'fix-ci queue item'
  assert_called "gh run rerun 101 --failed -R o/game"
  assert_equal "$(agent-queue show fix-crash --json | jq -r '[.state, .rerun_tries, .fix_tries // "", .pr_owner // ""] | join("|")')" "review|1 $h1||"
  # NEGATIVE CONTROL: the shard ran and failed a step, so the red is the code's, and the verdict is stamped
  lost_rollup "$h2" success failure
  fix_ended "$h2" FAIL MERGEABLE 102 11,13
  run cmd_reap
  assert_output --partial "fix-ci queue item fix-crash (PR o/game#12 red at ${h2:0:12}, try 1 of 2)"
  assert_equal "$(grep -c 'gh run rerun 102' "$NOTES_FIXTURE/calls.log")" 0
  assert_equal "$(agent-queue show fix-crash --json | jq -r .steps_read)" "$h2 11,13"
  # an escalated head with no ask (a row's stamp, from before ar-9811) is asked about and held on that ask, not
  # left parked with nobody to release it (ar-9901); its jobs are read once
  agent-queue set fix-crash "fix_human=$h3 fix" "fix_tries=2 $h3" >/dev/null
  lost_rollup "$h3" success failure
  fix_ended "$h3" FAIL MERGEABLE 103 11,13
  : > "$NOTES_FIXTURE/calls.log"
  run cmd_reap
  assert_output --partial "asked about queue item fix-crash (PR o/game#12 is red at ${h3:0:12} after 2 fix-ci tries, ask "
  run cmd_reap
  refute_output --partial 'asked about queue item fix-crash'
  refute_output --partial 'fix-ci queue item fix-crash'
  assert_equal "$(grep -c 'actions/jobs/11' "$NOTES_FIXTURE/calls.log")" 1
  assert_equal "$(agent-queue show fix-crash --json | jq -r '[.state, .steps_read, .fix_human] | join("|")')" "queued|$h3 11,13|$h3 fix"
}


# ar-8724: PR 5268 run 48233639630 read FAIL on its ui tier job, whose only failure was the test image the registry
# did not serve within its 300 s cap, beside a cancelled job, and spent fix-ci tries on a red no fix could clear.
@test "reap: a PR red only on the test-image pull is rerun once, no fix try; red on it again at that head, fix-ci" {
  local h1=1111111111111111111111111111111111111111 h2=2222222222222222222222222222222222222222
  local reg='registry did not serve registry.invalid:5000/kblab-ci/dotfiles/test-image:tmux3.8-fzf0.74.1-20c6d33d33d2-2026-W50 in 306 s (cap 300 s); this job loads from the registry only (no cache restore, no build)'
  pr_item OPEN
  run cmd_reap
  steps_gh
  jq -cn '{conclusion: "failure", steps: [{name: "Set up job", conclusion: "success"}, {name: "Run ./.github/actions/test-image", conclusion: "failure"}]}' > "$NOTES_FIXTURE/job.148065306566"
  # pull_rollup <head>: run 48233639630's ui tier job failed in its test-image step, beside a cancelled job
  pull_rollup() {
    jq -cn --arg h "$1" '[["ui tier (tmux 3.8, container)", "FAILURE", 148065306566, "05:15:44", "05:21:36"], ["fix tests fail on the base", "CANCELLED", 148065306541, "05:15:45", "05:26:02"]]
      | {headRefOid: $h, statusCheckRollup: map({__typename: "CheckRun", name: .[0], workflowName: "shell tests", status: "COMPLETED", conclusion: .[1],
          startedAt: "2026-12-09T\(.[3])Z", completedAt: "2026-12-09T\(.[4])Z", detailsUrl: "https://github.com/o/game/actions/runs/48233639630/job/\(.[2])"})}' > "$NOTES_FIXTURE/rollup.json"
  }
  # NEGATIVE CONTROL: the pull line beside a test failure is the code's: fix-ci, no rerun, the verdict stamped
  pull_rollup "$h2"
  ann 148065306566 "$reg" 'not ok 3 a pane keeps its title'
  fix_ended "$h2" FAIL MERGEABLE 48233639630 148065306566,148065306541
  run cmd_reap
  assert_output --partial "fix-ci queue item fix-crash (PR o/game#12 red at ${h2:0:12}, try 1 of 2)"
  refute_output --partial 'rerun queue item'
  assert_equal "$(agent-queue show fix-crash --json | jq -r .steps_read)" "$h2 148065306566,148065306541"
  agent-queue set fix-crash fix_tries= pr_owner= >/dev/null
  # PR 5268's red: only the pull line
  pull_rollup "$h1"
  ann 148065306566 "$reg"
  fix_ended "$h1" FAIL MERGEABLE 48233639630 148065306566,148065306541
  run cmd_reap
  assert_success
  assert_output --partial "rerun queue item fix-crash (PR o/game#12 red at ${h1:0:12} on runner timeouts, run 48233639630)"
  refute_output --partial 'fix-ci queue item'
  assert_called "gh run rerun 48233639630 --failed -R o/game"
  assert_equal "$(grep -c 'gh run rerun' "$NOTES_FIXTURE/calls.log")" 1
  assert_equal "$(agent-queue show fix-crash --json | jq -r '[.state, .rerun_tries, .fix_tries // "", .pr_owner // ""] | join("|")')" "review|1 $h1||"
  # NEGATIVE CONTROL: red on the pull again at the same head is fix-ci's, and no second rerun
  fix_ended "$h1" FAIL MERGEABLE 48233639631 148065306599
  run cmd_reap
  assert_output --partial "fix-ci queue item fix-crash (PR o/game#12 red at ${h1:0:12}, try 1 of 2)"
  assert_equal "$(grep -c 'gh run rerun' "$NOTES_FIXTURE/calls.log")" 1
}


# 2026-11-29: 21 of the last 40 playground heads given a fix-ci try were red only on the merge gate's
# "re-gate: main changed" line (#3227 spent 7), which the train's next gate clears and no fix can (ar-6427).
@test "reap: a PR red only on the merge gate's re-gate waits on the gate with no fix try, read once a head; past the wait, fix-ci" {
  local h1=1111111111111111111111111111111111111111
  pr_item OPEN
  run cmd_reap
  regate_gh
  ann 51 're-gate: main changed Assets/A.cs that EditMode depends on since run 9 tested abc123'
  fix_ended "$h1" FAIL MERGEABLE 7 51
  run cmd_reap
  assert_success
  refute_output --partial 'fix-ci queue item'
  assert_equal "$(agent-queue show fix-crash --json | jq -r '[.state, .fix_tries // "", .pr_owner // "", (.regate_wait | split(" ") | [.[0], .[2]] | join(" "))] | join("|")')" "review|||$h1 51"
  assert_equal "$(agent-queue show fix-crash --json | jq -r .note)" "PR o/game#12 waits on the merge gate's re-gate at ${h1:0:12}: red only on main moving under its green gate; fix-ci takes it after 12h"
  # the next pass reads the stamp, not the annotations, and says nothing again
  run cmd_reap
  assert_equal "$(grep -c 'check-runs/51/annotations' "$NOTES_FIXTURE/calls.log")" 1
  assert_equal "$(agent-queue show fix-crash --json | jq -r '[.state, .fix_tries // ""] | join("|")')" 'review|'
  # the gate ran again and main had moved again: a new job, the same wait
  local t; t=$(agent-queue show fix-crash --json | jq -r '.regate_wait | split(" ")[1]')
  ann 61 're-gate: main changed Assets/B.cs that EditMode depends on since run 10 tested abc124'
  fix_ended "$h1" FAIL MERGEABLE 8 61
  run cmd_reap
  assert_equal "$(agent-queue show fix-crash --json | jq -r '[.state, .regate_wait] | join("|")')" "review|$h1 $t 61"
  # NEGATIVE CONTROL: a wait past DISPATCH_REGATE_HOURS (a member the train dropped) is fix-ci's
  agent-queue set fix-crash "regate_wait=$h1 $(($(date +%s) - 13 * 3600)) 61" >/dev/null
  run cmd_reap
  assert_output --partial "fix-ci queue item fix-crash (PR o/game#12 red at ${h1:0:12}, try 1 of 2)"
}


@test "reap: a re-gate red beside a real failure, or a real red alone, still spends a fix-ci try" {
  local h1=1111111111111111111111111111111111111111 h2=2222222222222222222222222222222222222222
  pr_item OPEN
  run cmd_reap
  regate_gh
  # NEGATIVE CONTROL: the gate line is a re-gate, and a test job is red too
  ann 51 're-gate: main changed Assets/A.cs that EditMode depends on since run 9 tested abc123' 'a Checks job ended failure'
  ann 52 'Expected 3 but was 4'
  fix_ended "$h1" FAIL MERGEABLE 7 51,52
  run cmd_reap
  assert_output --partial "fix-ci queue item fix-crash (PR o/game#12 red at ${h1:0:12}, try 1 of 2)"
  assert_equal "$(agent-queue show fix-crash --json | jq -r .regate_wait)" "$h1 - 51,52"
  # NEGATIVE CONTROL: a real test red, no gate line at all
  ann 53 'Expected 3 but was 4'
  fix_ended "$h2" FAIL MERGEABLE 8 53
  run cmd_reap
  assert_output --partial "fix-ci queue item fix-crash (PR o/game#12 red at ${h2:0:12}"
}


# ucp-486 and ucp-486-finish-landing both named #2127 (set pr= is never refused) and each got an owner.
@test "reap: two items parked on one PR get one owner, the one queued first; the other stays in review, said once" {
  local h1=1111111111111111111111111111111111111111
  pr_item OPEN
  run cmd_reap
  started_item twin lab:game-agent-1 '' '' human review
  agent-queue set twin pr=o/game#12 >/dev/null
  fix_ended "$h1" FAIL
  run cmd_reap
  assert_output --partial "fix-ci queue item fix-crash (PR o/game#12 red at ${h1:0:12}, try 1 of 2)"
  refute_output --partial 'fix-ci queue item twin'
  assert_equal "$(agent-queue show twin --json | jq -r '[.state, .fix_tries // "", .note] | join("|")')" 'review||PR o/game#12 is worked by queue item fix-crash'
  run cmd_reap
  refute_output --partial 'fix-ci queue item twin'
  assert_equal "$(grep -c 'queue item twin: PR o/game#12 red .*, left to queue item fix-crash' "$FLEET_DISPATCH_JOURNAL")" 1
  # NEGATIVE CONTROL: on a PR of its own, the twin gets its owner
  agent-queue set twin pr=o/game#13 >/dev/null
  run cmd_reap
  assert_output --partial 'fix-ci queue item twin (PR o/game#13'
}


# 2026-12-13: agent-33 filed land-ar-9360-once-git-kblab-me-answers to land #5733 behind hold:forgejo; the step names the PR
# in its title only (pr: takes only a PR whose body names the item), so reap read no owner and would start a second lander (ar-9523).
@test "reap: a live land step naming a parked PR in its title owns it; the parked item stays in review, said once" {
  local h1=1111111111111111111111111111111111111111
  pr_item OPEN
  run cmd_reap
  started_item land-fix-crash "" "" "" item:fix-crash queued
  agent-queue set land-fix-crash 'title=land o/game#12 (fix-crash) once the forge answers' >/dev/null
  fix_ended "$h1" PASS
  run cmd_reap
  assert_success
  refute_output --partial 'land queue item fix-crash'
  assert_equal "$(agent-queue show fix-crash --json | jq -r '[.state, .land_tries // "", .note] | join("|")')" 'review||PR o/game#12 is worked by queue item land-fix-crash'
  # NEGATIVE CONTROL: a step that lands another PR is no owner of this one, so the lander starts
  agent-queue set land-fix-crash 'title=land o/game#13 once the forge answers' >/dev/null
  run cmd_reap
  assert_output --partial "land queue item fix-crash (PR o/game#12 green at ${h1:0:12}, try 1 of 2)"
}


# ar-9850 (2026-12-13): (both items carry one queued stamp, so the step's earlier slug ranks it first.) A land step ar-8863's first lander filed (for its PR #5557) ended in review with no pr:; queued before its
# parked item, it still outranked it and ar-8863 (#5557, land try 1 of 2) got no second lander.
@test "reap: a land step in review whose session stopped owns nothing; its parked item's second lander starts" {
  local h1=1111111111111111111111111111111111111111
  pr_item OPEN
  run cmd_reap
  started_item a-land-fix-crash lab:game-agent-9 "" "" item:fix-crash review
  agent-queue set a-land-fix-crash 'title=land o/game#12 (fix-crash) once the forge answers' >/dev/null
  agent-queue set fix-crash "land_tries=1 $h1" >/dev/null
  # NEGATIVE CONTROL: the step's session is live, so the step owns the PR and no lander starts
  echo game-agent-9 >> "$NOTES_FIXTURE/tmux.sessions.lab"
  fix_ended "$h1" PASS
  run cmd_reap
  refute_output --partial 'land queue item fix-crash'
  assert_equal "$(agent-queue show fix-crash --json | jq -r '[.state, .land_tries, .note] | join("|")')" "review|1 $h1|PR o/game#12 is worked by queue item a-land-fix-crash"
  # The session stopped: the step owns nothing, and the second lander starts
  : > "$NOTES_FIXTURE/tmux.sessions.lab"
  run cmd_reap
  assert_output --partial "land queue item fix-crash (PR o/game#12 green at ${h1:0:12}, try 2 of 2)"
}


@test "reap: a spent PR whose ask agent-ask refuses keeps its old stamp, so the next pass asks (ar-9811)" {
  local h1=1111111111111111111111111111111111111111 real id old
  pr_item OPEN
  run cmd_reap
  real="$SANDBOX/bin/agent-ask.real"; cp -P "$SANDBOX/bin/agent-ask" "$real"
  stub agent-ask "[ \"\$1\" != post ] || [ ! -e '$NOTES_FIXTURE/ask.refuse' ] || { echo 'asks dir not writable' >&2; exit 1; }; exec '$real' \"\$@\""
  touch "$NOTES_FIXTURE/ask.refuse"
  for _ in 1 2 3; do fix_ended "$h1" FAIL; run cmd_reap; done
  assert_output --partial 'fleet-dispatch: ask_stuck: agent-ask post took no ask about queue item fix-crash (exit 1: asks dir not writable)'
  refute_output --partial 'asked about queue item fix-crash'
  assert_equal "$(agent-queue show fix-crash --json | jq -r '[.state, .fix_human // ""] | join("|")')" "review|"
  rm "$NOTES_FIXTURE/ask.refuse"
  fix_ended "$h1" FAIL; run cmd_reap
  id=$(agent-queue show fix-crash --json | jq -r .ask)
  assert_output --partial "asked about queue item fix-crash (PR o/game#12 is red at ${h1:0:12} after 2 fix-ci tries, ask $id, queued on ask $id)"
  assert_equal "$(agent-queue show fix-crash --json | jq -r '[.state, .fix_human] | join("|")')" "queued|$h1 fix"
  run cmd_reap
  refute_output --partial 'fix-crash'
  assert_not_called 'ptask game --owner agent add'
}

# ar-9102 (2026-12-15): in 7 days 21 lander sessions on 15 items (47 USD) only ran agent-land on a PR already green.
# Reap starts it in a transient user unit and leaves the PR to it while the unit runs; a lander comes once it ended.
@test "reap: a green PR lands headless in a transient unit, left to it while it runs, and its lander starts once it ended" {
  local h1=1111111111111111111111111111111111111111 host
  host=$(hostname -s 2>/dev/null) || host=$(hostname)
  pr_item OPEN
  run cmd_reap
  stub systemctl 'echo "systemctl $*" >> "$NOTES_FIXTURE/calls.log"; [ -e "$NOTES_FIXTURE/land-unit.active" ]'
  stub journalctl 'echo "agent-land: checks failed on o/game#12"'
  echo 0 > "$NOTES_FIXTURE/land-unit.rc"
  fix_ended "$h1" PASS
  run cmd_reap
  assert_success
  assert_output --partial "landing queue item fix-crash headless (PR o/game#12 green at ${h1:0:12}, unit fleet-land-fix-crash)"
  : > "$NOTES_FIXTURE/land-unit.active"
  refute_output --partial 'land queue item fix-crash'
  run grep -c -- "^systemd-run --user --unit fleet-land-fix-crash --collect --quiet -p WorkingDirectory=/ --setenv=PATH=.* -- agent-land 12 --repo o/game --item fix-crash$" "$NOTES_FIXTURE/calls.log"
  assert_output 1
  assert_equal "$(agent-queue show fix-crash --json | jq -r '[.state, .headless_land, .land_tries // ""] | join("|")')" "review|$h1 $host|"
  # While the unit runs, the PR is its: no lander, no second unit.
  run cmd_reap
  refute_output --partial 'fix-crash'
  run grep -c -- '--unit fleet-land-fix-crash' "$NOTES_FIXTURE/calls.log"
  assert_output 1
  # The unit, not the stamp, holds it: a stamp lost after the start still starts no lander and no second unit.
  agent-queue set fix-crash headless_land= >/dev/null
  run cmd_reap
  refute_output --partial 'fix-crash'
  agent-queue set fix-crash "headless_land=$h1 $host" >/dev/null
  # It ended without landing it: one headless try per head, so the lander takes it, and the journal says why.
  rm "$NOTES_FIXTURE/land-unit.active"
  run cmd_reap
  assert_output --partial "land queue item fix-crash (PR o/game#12 green at ${h1:0:12}, try 1 of 2)"
  run grep -c 'ended without landing it, or runs on that host .*(agent-land: checks failed on o/game#12)' "$FLEET_DISPATCH_JOURNAL"
  assert_output 1
  run grep -c -- '--unit fleet-land-fix-crash' "$NOTES_FIXTURE/calls.log"
  assert_output 1
}

@test "reap: a green PR whose headless unit does not start goes to its lander; a red PR never lands headless" {
  local h1=1111111111111111111111111111111111111111 h2=2222222222222222222222222222222222222222 host
  host=$(hostname -s 2>/dev/null) || host=$(hostname)
  pr_item OPEN
  run cmd_reap
  fix_ended "$h1" FAIL
  run cmd_reap
  assert_output --partial "fix-ci queue item fix-crash (PR o/game#12 red at ${h1:0:12}, try 1 of 2)"
  refute_output --partial 'headless'
  # The fix turns it green; no unit runs (the shared systemctl stub reads it inactive), and setup's stub fails the unit's start (no land-unit.rc).
  fix_ended "$h2" PASS
  run cmd_reap
  assert_output --partial "land queue item fix-crash (PR o/game#12 green at ${h2:0:12}, try 1 of 2)"
  run grep -c "queue item fix-crash: headless agent-land of PR o/game#12 at ${h2:0:12} did not start" "$FLEET_DISPATCH_JOURNAL"
  assert_output 1
  # The stamp went first, so a start that failed still spent this head's one headless try.
  assert_equal "$(agent-queue show fix-crash --json | jq -r '.headless_land // ""')" "$h2 $host"
}

# The validation of #5882: a reap started a unit for every green PR, past the dispatch hold and the load pace, and
# agent-land's overlay_gate runs bats here, so a backlog of 11 green PRs ran 11 at once.
@test "reap: a green PR's headless land waits, with no lander, under the dispatch hold, the load pace with no worker open, and after the pass's one start" {
  local h1=1111111111111111111111111111111111111111 it
  pr_item OPEN
  run cmd_reap
  echo 0 > "$NOTES_FIXTURE/land-unit.rc"
  fix_ended "$h1" PASS
  stub agent-hold '[ "$2" = dispatch ] && { echo "held: dispatch since 2026-12-16T09:00 by human: reboot"; exit 1; }; exit 0'
  run cmd_reap
  refute_output --partial 'fix-crash'
  run grep -c "fix-crash: PR o/game#12 green at ${h1:0:12} waits for its headless agent-land, no lander: .*reboot" "$FLEET_DISPATCH_JOURNAL"
  assert_output 1
  stub agent-hold 'exit 0'
  echo "$(( $(nproc) * 2 )).00 1 1 1/1 1" > "$DISPATCH_LOADAVG"
  run cmd_reap
  refute_output --partial 'fix-crash'
  run grep -c "fix-crash: PR o/game#12 green at ${h1:0:12} waits for its headless agent-land, no lander: load .* over the .* pace" "$FLEET_DISPATCH_JOURNAL"
  assert_output 1
  echo '0.10 0.10 0.10 1/1 1' > "$DISPATCH_LOADAVG"
  # A forge pr_fj cannot read (rc past 2) is never read as GitHub: no unit, the lander's brief says so.
  it=$(agent-queue show fix-crash --json)
  run eval 'pr_fj() { return 3; }; headless_land fix-crash "$it" o/game#12 "$h1"'
  assert_failure
  headless_started=1 run headless_land fix-crash "$(agent-queue show fix-crash --json)" o/game#12 "$h1"
  assert_success
  run grep -c "fix-crash: PR o/game#12 green at ${h1:0:12} waits for its headless agent-land, no lander: this pass started its one headless land" "$FLEET_DISPATCH_JOURNAL"
  assert_output 1
  assert_not_called '--unit fleet-land-fix-crash'
  assert_equal "$(agent-queue show fix-crash --json | jq -r '[.state, .headless_land // "", .land_tries // ""] | join("|")')" "review||"
  # NEGATIVE CONTROL: with every gate open the same reap starts it, a start the environment names included (cmd_reap's own count).
  headless_started=1 run cmd_reap
  assert_output --partial "landing queue item fix-crash headless (PR o/game#12 green at ${h1:0:12}, unit fleet-land-fix-crash)"
}

# The validation of #5882 at cb6368d2: under this machine's load the PR waited with no lander, where a lander could
# start on an open worker; and the reap runs before pass_room's probe_hosts, so remote_open read no worker at all.
@test "reap: a green PR under this machine's load goes to a lander when a worker is open, probed by the reap itself" {
  local h1=1111111111111111111111111111111111111111
  pr_item OPEN
  run cmd_reap
  echo 0 > "$NOTES_FIXTURE/land-unit.rc"
  fix_ended "$h1" PASS
  echo "$(( $(nproc) * 2 )).00 1 1 1/1 1" > "$DISPATCH_LOADAVG"
  # One placed worker that takes a session; the reap's HOST_PROBE starts empty, as in a real pass.
  probe_hosts() { touch "$NOTES_FIXTURE/probed"; HOST_PROBE[w1]=x; }
  host_why() { :; }
  run cmd_reap
  assert_output --partial "land queue item fix-crash (PR o/game#12 green at ${h1:0:12}, try 1 of 2)"
  assert [ -e "$NOTES_FIXTURE/probed" ]
  run grep -c "fix-crash: PR o/game#12 green at ${h1:0:12} goes to a lander on an open worker, not headless here: load" "$FLEET_DISPATCH_JOURNAL"
  assert_output 1
  assert_not_called '--unit fleet-land-fix-crash'
  assert_equal "$(agent-queue show fix-crash --json | jq -r '.headless_land // ""')" ""
}

# 2026-12-15: agent-ask post ran the judge inline, which answered retry seconds after each ask; the answer went to the
# asker's stderr only and no delivery ran, so ar-8863 sat in review, asked every pass, and was never requeued (ar-9893).
@test "reap: a spent PR whose ask the judge answers at post goes back queued with its answer, once (ar-9893)" {
  local h1=1111111111111111111111111111111111111111 real id old
  pr_item OPEN
  run cmd_reap
  real="$SANDBOX/bin/agent-ask.real"; cp -P "$SANDBOX/bin/agent-ask" "$real"
  # the judge as answer_live runs it: a gate gets its recommend at post, an approval waits for the human
  stub agent-ask "if [ \"\$1\" = post ] && [ -e '$NOTES_FIXTURE/ask.judge' ] && [[ \" \$* \" != *' --kind approval '* ]]; then id=\$('$real' \"\$@\" | tail -n 1) || exit; '$real' answer --by judge \"\$id\" retry >/dev/null 2>&1 || exit; echo \"\$id\"; exit 0; fi; exec '$real' \"\$@\""
  touch "$NOTES_FIXTURE/ask.judge"
  for _ in 1 2 3; do fix_ended "$h1" FAIL; run cmd_reap; done
  id=$(agent-queue show fix-crash --json | jq -r .ask)
  assert_output --partial "asked about queue item fix-crash (PR o/game#12 is red at ${h1:0:12} after 2 fix-ci tries, ask $id, requeued with ask $id's answer (retry))"
  refute_output --partial 'left in review'
  assert_equal "$(agent-queue show fix-crash --json | jq -r --arg t "ask:$id=retry+close" '[.state, .fix_human, (.tags | split(" ") | index($t) != null)] | join("|")')" "queued|$h1 fix|true"
  # its retry fails at the same head after the session rewrote its tags: the answer is not delivered again, and the
  # ask goes to the human as an approval the judge leaves alone, holding the item queued on it
  old=$id
  agent-queue set fix-crash tags=cleanup >/dev/null
  fix_ended "$h1" FAIL; run cmd_reap
  id=$(agent-queue show fix-crash --json | jq -r .ask)
  refute_output --partial "requeued with ask $old"
  assert_output --partial "ask $id, queued on ask $id)"
  assert_equal "$(agent-ask show "$id" | sed -n 's/^\(kind\|status\): //p' | paste -sd'|')|$(agent-queue show fix-crash --json | jq -r .state)" "approval|pending|queued"
  # an answered ask the item was requeued after is delivered already: park_on_ask delivers it no second time
  # (answered long before its delivery: the test runs both within one second)
  sed -i 's/^answered_at: .*/answered_at: 2026-01-01T00:00:00Z/' "$HOME"/.agent/asks/*/"$old".md
  agent-queue set fix-crash "ask=$old" >/dev/null
  run ask_answered_requeue fix-crash "$(agent-queue show fix-crash --json)" queued
  assert_failure
  assert_equal "$(agent-queue show fix-crash --json | jq -r '[.state, (.tags | split(" ") | first)] | join("|")')" "queued|cleanup"
}

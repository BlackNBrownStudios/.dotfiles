#!/usr/bin/env bats
# A part of fleet_dispatch_reap_pr.bats (see its header), split so each part fits one pool shard, under tests/shard.sh's SHARD_POOL_SECONDS (ar-8486).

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
  # the ask's row carries it, so the item with its PR goes back to that row behind the ask (ar-11992)
  assert_equal "$(agent-queue show fix-crash --json | jq -r '[.state, .end_reason, .steps_read, .fix_human] | join("|")')" "done|returned|$h3 11,13|$h3 fix"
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

# ar-11516: adopt-prs filed pr-<owner>-dotfiles-6832 for .dotfiles#6832, then ar-11167 named it in open_pr:; the
# adopted item was queued first, so it outranked ar-11167, and the PR had two authors and two validators.
@test "reap: an adopted item parked on a PR another item names in open_pr is dropped as its duplicate, one live item" {
  local h1=1111111111111111111111111111111111111111
  pr_item OPEN
  run cmd_reap
  agent-queue set fix-crash open_pr=o/game#12 >/dev/null
  started_item pr-o-game-12 lab:game-agent-2 '' '' auto:adopt review
  sed -i 's/^queued: .*/queued: 2026-11-02T10:00:00Z/' "$AGENT_QUEUE_DIR"/review/*-pr-o-game-12.md
  agent-queue set pr-o-game-12 pr=o/game#12 >/dev/null
  fix_ended "$h1" FAIL
  run cmd_reap
  assert_success
  refute_output --partial 'fix-ci queue item pr-o-game-12'
  assert_equal "$(agent-queue list --json --state active | jq -r 'select((.pr // "") + " " + (.open_pr // "") | test("o/game#12")) | .slug')" fix-crash
  assert_equal "$(agent-queue show pr-o-game-12 --json | jq -r .state)" done
  assert_equal "$(grep -c 'queue item pr-o-game-12: PR o/game#12 .* is worked by queue item fix-crash, so its adopted item is dropped as a duplicate' "$FLEET_DISPATCH_JOURNAL")" 1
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

# 2026-12-21: knob-cut-p2's failed review closed its validate item ok, so the private half queued after it started with the
# public PR open, and as its title names that PR, knob-cut-p2 sat in review behind it with no lander (ar-11105).
@test "reap: a land item after a failed review stays held until the PR merges, and the author's item gets its lander" {
  local h1=1111111111111111111111111111111111111111 v=validate-fix-crash-11111111
  export AGENT_QUEUE_PR_CACHE="$SANDBOX/pr-cache"
  land_hold() { agent-queue list --json --state queued,held 2>/dev/null | jq -r 'select(.slug == "land-private") | .hold // ""'; }
  pr_item OPEN
  run cmd_reap
  mkdir -p "$AGENT_QUEUE_DIR/done/2026-11-03"
  printf 'slug: %s\nproject: game\ntags: validate\nreview_pr: o/game#12\nafter: fix-crash\nstatus: ok\nverdict: fail\nfinished: 2026-11-03T11:00:00Z\n---\nreview\n' \
    "$v" > "$AGENT_QUEUE_DIR/done/2026-11-03/20261103-100000-$v.md"
  started_item land-private "" "" "" item:fix-crash queued
  agent-queue set land-private "after=$v" 'title=land o/private#30 once o/game#12 merges' >/dev/null
  assert_equal "$(land_hold)" "pr:o/game#12 not merged, which $v reviewed"
  run agent-queue move land-private running
  assert_failure
  fix_ended "$h1" PASS
  run cmd_reap
  assert_output --partial "land queue item fix-crash (PR o/game#12 green at ${h1:0:12}, try 1 of 2)"
  assert_equal "$(agent-queue show land-private --json | jq -r .state)" queued
  # The merge alone lets it start.
  printf 'MERGED\n' > "$AGENT_QUEUE_PR_CACHE/o_game_12"
  assert_equal "$(land_hold)" ""
}

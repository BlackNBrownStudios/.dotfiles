#!/usr/bin/env bats
# fleet-dispatch's trainee ladder: the slots a trainee harness holds (ladder_counts, ladder_open_why) and the pair a
# trainee row is routed to. A trainee run lands through direct-land and agent-land's review, as a queued item on the
# normal route (direct-land: fleet_dispatch_start_harness.bats); no floor or batch review of its own starts it.

load 'common'
bats_require_minimum_version 1.5.0

# 2026-11-20 (trainee-steady-queue P1): ocfree and nim each held a running row and a diff waiting in review,
# so max_open (3, counting review) and Claude's room decided when a slot freed.
@test "ladder: a waiting diff holds no live slot, a harness at max_waiting (2 when unset) takes no more, and one with a PR waits on CI only" {
  trainee_ready
  local s
  for s in w-1 w-2; do
    agent-queue add --project game --slug "$s" --tags tier1 "Fix the $s label #size/s" >/dev/null
    agent-queue set "$s" agent=gotrain trainee=gotrain:glm >/dev/null
    agent-queue move "$s" running >/dev/null
  done
  agent-queue move w-1 review >/dev/null
  # Negative control: w-2 still runs, so it is no waiting diff (its live slot is the source's, claude-acct room --source).
  run ladder_counts gotrain
  assert_output 1
  # w-2's run ends too: two diffs wait, under a max_waiting of 3.
  agent-queue move w-2 review >/dev/null
  TRAINEE_CONF='{"candidates":[{"harness":"gotrain","model":"glm"}],"max_waiting":3}' run ladder_open_why gotrain
  assert_success
  run ladder_counts gotrain
  assert_output 2
  # The same open harness with the trainee block off (model-lane prints {}, or no candidates): shut, so a direct run
  # (direct_why asks ladder_open_why), which lands with no review, stops with it.
  TRAINEE_CONF='{"max_waiting":3}' run ladder_open_why gotrain
  assert_failure; assert_output 'lanes.yaml has no trainee: lane (model-lane trainee)'
  TRAINEE_CONF='{}' run ladder_open_why gotrain
  assert_failure; assert_output 'lanes.yaml has no trainee: lane (model-lane trainee)'
  # Two diffs wait: the default max_waiting (2) shuts the harness, and the lane's own number wins.
  TRAINEE_CONF='{"candidates":[{"harness":"gotrain","model":"glm"}]}' run ladder_open_why gotrain
  assert_failure; assert_output 'gotrain holds 2 waiting diffs, its max_waiting in lanes.yaml'
  TRAINEE_CONF='{"candidates":[{"harness":"gotrain","model":"glm"}],"max_waiting":2}' run ladder_open_why gotrain
  assert_failure; assert_output 'gotrain holds 2 waiting diffs, its max_waiting in lanes.yaml'
  # A row on another harness, or one no ladder run took, counts toward neither.
  agent-queue add --project game --slug other-1 --agent gotrain "Fix the load label" >/dev/null
  agent-queue move other-1 running >/dev/null; agent-queue move other-1 review >/dev/null
  run ladder_counts gotrain
  assert_output 2
  # A diff whose PR is open (or merged) waits on CI, not on a review place: it counts no more (ar-11529).
  AQ_PR_PROVEN=1 agent-queue set w-1 "open_pr=o/game#7" >/dev/null
  run ladder_counts gotrain
  assert_output 1
  AQ_PR_PROVEN=1 agent-queue set w-1 open_pr= "pr=o/game#7" >/dev/null
  run ladder_counts gotrain
  assert_output 1
}

# trainee-steady-queue P3: a harness's slots are its source's room (claude-acct room --source), which counts
# every item live on the source (fleet crate: acct::lives a_source_counts_the_running_and_pending_harnesses_mapped_to_it, acct::usage the_reserve_the_week_the_five_hour_and_the_slots_each_refuse_in_order).
@test "ladder: a harness's ladder slots are its source's room: refused with the source's why, open with room; no source, refused" {
  trainee_ready
  local conf='{"candidates":[{"harness":"gotrain","model":"glm"}],"max_waiting":5}'
  src_shut go 'go: its 3 live sessions are all it takes (40 rpm over 13 a run)'
  TRAINEE_CONF=$conf run ladder_open_why gotrain
  assert_failure; assert_output 'gotrain: go: its 3 live sessions are all it takes (40 rpm over 13 a run)'
  assert_called 'claude-acct room --source go'
  # Negative control: the same harness once go has room is open.
  rm "$NOTES_FIXTURE/src.go"
  TRAINEE_CONF=$conf run ladder_open_why gotrain
  assert_success
  # A source with no rpm cap is bounded by its pace and budget alone, no hand-set count (ar-8419): open with items live.
  echo '{"max_live":null,"live":4}' > "$NOTES_FIXTURE/live.go"
  TRAINEE_CONF=$conf run ladder_open_why gotrain
  assert_success
  harness_set '.harnesses.gotrain.source = null'
  TRAINEE_CONF=$conf run ladder_open_why gotrain
  assert_failure; assert_output "gotrain has no source in $DISPATCH_HARNESSES"
}

# 2026-12-06: go's monthly limit was spent on its kimi route while the source row still had room (ar-7867).
@test "ladder: a harness one of whose trainee routes the upstream refuses is shut with that why; open while both admit a start" {
  trainee_ready
  run_room 1
  # Negative control: both routes admit a start, so gotrain is open.
  TRAINEE_CONF=$TRAINEE_LANE run ladder_open_why gotrain
  assert_success
  route_spent 'go (kimi)' 'go: the upstream refuses go (kimi): its monthly usage limit is spent, resets in 11d 11h'
  TRAINEE_CONF=$TRAINEE_LANE run ladder_open_why gotrain
  assert_failure; assert_output 'gotrain: go: the upstream refuses go (kimi): its monthly usage limit is spent, resets in 11d 11h'
  assert_called 'claude-acct room --source go --model go (kimi)'
}

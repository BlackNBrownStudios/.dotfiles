#!/usr/bin/env bats
# A part of fleet_dispatch_run_harness.bats (see its header), split so each part fits one pool shard, under tests/shard.sh's SHARD_POOL_SECONDS (ar-9351).
# shard-seconds: 74 (main run 49034096808's per-test JUnit times for these tests; tests/shard.sh reads it until main's table lists this file)
load 'fleet_dispatch_run_harness'


@test "trainee: a slug with a lane trainee run in model-lane's log is refused, though its fresh item carries no trainee stamp" {
  trainee_ready
  agent-queue add --project game --slug t-again --priority low --tags tier1 "Fix the save header #pts/1" >/dev/null
  agent-queue add --project game --slug t-fresh --priority low --tags tier1 "Fix the save footer #pts/1" >/dev/null
  # Negative control: no run on record, so both rows are taken.
  run trainee_why "$(agent-queue show t-again --json)" gotrain
  assert_success
  # A trainee run of t-again (a board row promoted again is a new item, so the log is its only record); a
  # canary or claude run of t-fresh is no ladder run, and a line that is no json is skipped.
  mkdir -p "$HOME/.agent/model-lane"
  {
    echo 'not json'
    echo '{"lane":"trainee","item":"t-again","harness":"nim","outcome":"redo"}'
    echo '{"lane":"agent","item":"t-fresh"}'
  } > "$HOME/.agent/model-lane/runs.jsonl"
  run trainee_why "$(agent-queue show t-again --json)" gotrain
  assert_failure; assert_output "a ladder run took it once already (model-lane's run log)"
  run trainee_why "$(agent-queue show t-fresh --json)" gotrain
  assert_success
  # A direct run takes the same refusal.
  run direct_why "$(agent-queue show t-again --json)" gotrain glm '{"direct":["gotrain:glm"]}'
  assert_failure; assert_output "a ladder run took it once already (model-lane's run log)"
}


@test "trainee: an item's points are its board row's now, which next_items --points joins; with neither row points nor #pts/N it is still refused" {
  trainee_ready
  agent-queue add --project game --slug t-row --priority low --tags tier1 "Fix the save title" >/dev/null
  agent-queue set t-row row=game:gm-9 >/dev/null
  # Negative control first: the row has no points, and the task carries no #pts/N.
  run trainee_why "$(next_items --points | jq -c 'select(.slug == "t-row")')" gotrain
  assert_failure; assert_output 'it carries no #pts/N'
  # The row sized since the item was queued: one point, so a trainee takes it.
  echo '{"project":"game","id":"gm-9","points":1,"size":"s"}' > "$NOTES_FIXTURE/board.rows"
  run trainee_why "$(next_items --points | jq -c 'select(.slug == "t-row")')" gotrain
  assert_success
  # The row's points now win over the #pts/N the task was queued with.
  agent-queue add --project game --slug t-row2 --priority low --tags tier1 "Fix the save footer #pts/1" >/dev/null
  agent-queue set t-row2 row=game:gm-9 >/dev/null
  echo '{"project":"game","id":"gm-9","points":3,"size":"m"}' > "$NOTES_FIXTURE/board.rows"
  run trainee_why "$(next_items --points | jq -c 'select(.slug == "t-row2")')" gotrain
  assert_failure; assert_output 'it is 3 points, and a trainee takes 1 at most'
}


# 2026-12-04/05: nim:nemotron's perf and ci rows needed a runner's CPU or a host's load its worktree sandbox
# cannot read, and the batch review sent them back; perf, ci and check landed 1 of 11 trainee tries (ar-7625).
@test "trainee: a perf, ci or human-only check row is refused by its kind (kinds.json trainee); a fix row of the same size is taken" {
  trainee_ready
  for k in fix perf check; do
    agent-queue add --project game --slug "t-$k" --priority low --tags tier1 "$k(menu): the save title is slow #pts/1" >/dev/null
  done
  run trainee_why "$(agent-queue show t-fix --json)" gotrain
  assert_success
  for k in perf check; do
    run trainee_why "$(agent-queue show "t-$k" --json)" gotrain
    assert_failure; assert_output "its kind $k is one no trainee takes (kinds.json trainee, or human_only)"
  done
  # A ci row here is tier 3, refused before its kind is read, so its kind is asked on its own.
  run trainee_kind_ok ci; assert_failure
  run trainee_kind_ok fix; assert_success
  run trainee_kind_ok nosuch; assert_success
  # Negative control: with no trainee field, perf is taken again, and check stays refused as human_only.
  jq 'del(.perf.trainee)' "$DISPATCH_KINDS" > "$SANDBOX/kinds.json"
  DISPATCH_KINDS="$SANDBOX/kinds.json"
  run trainee_why "$(agent-queue show t-perf --json)" gotrain
  assert_success
  run trainee_why "$(agent-queue show t-check --json)" gotrain
  assert_failure; assert_output "its kind check is one no trainee takes (kinds.json trainee, or human_only)"
}


# 2026-12-02: inbox-size is off since 2026-11-29, so 218 of 231 rows filed since carry a #size/ tag alone, and the pool read 0 of 129 (ar-7427).
@test "trainee: a row with no points is taken by its size band when the lane's sizes name it; with no sizes, or another band, it is refused" {
  trainee_ready
  agent-queue add --project game --slug t-band --priority low --tags tier1 "Fix the save title #size/s" >/dev/null
  agent-queue add --project game --slug t-band-m --priority low --tags tier1 "Fix the save footer #size/M" >/dev/null
  # Negative control first: the lane names no sizes, so a band alone is no points.
  run trainee_why "$(agent-queue show t-band --json)" gotrain
  assert_failure; assert_output 'it carries no #pts/N'
  export TRAINEE_LANE='{"candidates":[{"harness":"gotrain","model":"glm"}],"points":2,"sizes":["s"],"reviewer":"opus","reviewer_model":"opus"}'
  TRAINEE_CONF=''
  run trainee_why "$(agent-queue show t-band --json)" gotrain
  assert_success
  # Another band is refused, and the refusal names the bands the lane takes.
  run trainee_why "$(agent-queue show t-band-m --json)" gotrain
  assert_failure; assert_output 'it carries no #pts/N, and no #size/ a trainee takes (s)'
  # The board row's size now wins over the task's tag, as its points do.
  agent-queue set t-band-m row=game:gm-8 >/dev/null
  echo '{"project":"game","id":"gm-8","size":"s"}' > "$NOTES_FIXTURE/board.rows"
  run trainee_why "$(next_items --points | jq -c 'select(.slug == "t-band-m")')" gotrain
  assert_success
  # Points, where a row has them, still decide: a 3-point row of band s is over the lane's 2.
  agent-queue add --project game --slug t-band-3 --priority low --tags tier1 "Fix the save border #pts/3 #size/s" >/dev/null
  run trainee_why "$(agent-queue show t-band-3 --json)" gotrain
  assert_failure; assert_output 'it is 3 points, and a trainee takes 2 at most'
  # The queued pick reads a band-only item too.
  run trainee_queued_pick gotrain "$(agent-queue show t-band --json)"
  assert_success; assert_equal "$(jq -r .slug <<<"$output")" t-band
}


@test "negative control: with no trainee lane a sandboxed harness refuses a one-point row, pinned or routed; with the lane it starts" {
  trainee_ready
  agent-queue add --project game --slug t-pin --agent gotrain --priority urgent --tags tier1 "Fix the menu title #pts/1" >/dev/null
  agent-queue set t-pin model=glm >/dev/null
  TRAINEE_LANE='' run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  assert_output --partial "queue item t-pin has no source with room it may run on: gotrain: runs in a sandbox that sees its worktree alone, so it takes only a canary item with its task id (canary:), a class promoted for it or a trainee row, and lanes.yaml has no trainee: lane (model-lane trainee)"
  [ -n "$(qitem queued t-pin)" ] || fail "the pinned row left the queue with no trainee lane"
  assert_not_called 'opencode run'
  # A harness the lane does not name is no trainee either.
  TRAINEE_LANE='{"candidates":[{"harness":"other","model":"glm"}],"points":1,"reviewer":"opus","reviewer_model":"opus"}' \
    run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  assert_output --partial 'or a trainee row, and gotrain is no trainee in lanes.yaml'
  assert_not_called 'opencode run'
  # Positive control: the same row with the lane on starts on the trainee, so each refusal came from the lane alone.
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  assert_output --partial 'started queue item t-pin on gotrain (glm), the harness it is pinned to'
  assert_equal "$(qfield "$(qitem running t-pin)" trainee)" gotrain:glm
  assert_called 'fleet-dispatch trainee-review t-pin'
}

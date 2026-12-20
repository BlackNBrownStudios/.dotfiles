#!/usr/bin/env bats
# A part of fleet_dispatch_run_harness.bats (see its header), split so each part fits one pool shard, under tests/shard.sh's SHARD_POOL_SECONDS (ar-8486).
# shard-seconds: 103 (main run 50337005474's per-test JUnit times for these tests; tests/shard.sh reads it until main's table lists this file)

load 'fleet_dispatch_run_harness'


@test "trainee: a #pts/1 tier-1 row starts on a sandboxed trainee while no account has room; a #pts/2 or tier-2 row does not, and a full trainee falls through" {
  trainee_ready
  # Two points: past the lane's ceiling, so it takes the verdict's own fit.
  agent-queue add --project game --slug t-two --priority urgent --tags tier1 "Fix the menu label #pts/2" >/dev/null
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  assert_output --partial 'started queue item t-two on codex (sol), routed by model-lane'
  assert_not_called 'opencode run'
  # Tier 2, and an unpointed row: the reason is the trainee check's own.
  agent-queue add --project game --slug t-tier2 --priority low --tags tier2 "Fix the save label #pts/1" >/dev/null
  run trainee_why "$(agent-queue show t-tier2 --json)" gotrain
  assert_failure; assert_output 'it is tier 2, and a trainee takes tier 1 only'
  run trainee_why "$(agent-queue show fix-menu --json)" gotrain
  assert_failure; assert_output 'it carries no #pts/N'
  # One point at tier 1: the trainee takes it ahead of the verdict, on the Claude hold, and is stamped.
  agent-queue add --project game --slug t-one --priority urgent --tags tier1 "Fix the menu title #pts/1" >/dev/null
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  assert_output --regexp 'started queue item t-one on gotrain \((glm|kimi)\), a trainee run \(lanes.yaml trainee:\) a batch review lands or sends back while'
  f=$(qitem running t-one)
  [[ "$(qfield "$f" trainee)" =~ ^gotrain:(glm|kimi)$ ]] || fail "no trainee stamp: $(cat "$f")"
  assert_equal "$(qfield "$f" agent)" gotrain
  assert_called 'srt --settings'
  assert_called 'fleet-dispatch trainee-review t-one'
  assert_not_called 'fleet-bench canary'
  assert_called '--lane trainee --by rule'
  # t-one takes go's last slot (claude-acct counts every item live on the source), so the next one-point
  # row takes the verdict's fit.
  src_shut go 'go: its 1 live sessions are all it takes (13 rpm over 13 a run)'
  agent-queue add --project game --slug t-one-b --priority urgent --tags tier1 "Fix the menu footer #pts/1" >/dev/null
  run trainee_why "$(agent-queue show t-one-b --json)" gotrain
  assert_failure; assert_output 'gotrain: go: its 1 live sessions are all it takes (13 rpm over 13 a run)'
  # A rejected row is redone on claude, so it is no item on go, though its trainee: stays.
  "$REPO_ROOT/.local/bin/fleet-dispatch" trainee-reject t-one --why 'redo on claude' >/dev/null
  agent-queue move t-one running >/dev/null
  assert_equal "$(qfield "$(qitem running t-one)" agent)" claude
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  assert_output --partial 'started queue item t-one-b on codex (sol), routed by model-lane'
}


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
  run dispatch_store trainee-kind-ok --kinds "$DISPATCH_KINDS" ci; assert_failure
  run dispatch_store trainee-kind-ok --kinds "$DISPATCH_KINDS" fix; assert_success
  run dispatch_store trainee-kind-ok --kinds "$DISPATCH_KINDS" nosuch; assert_success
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

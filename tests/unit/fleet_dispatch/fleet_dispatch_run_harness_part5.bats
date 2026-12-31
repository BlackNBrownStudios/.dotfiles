#!/usr/bin/env bats
# A part of fleet_dispatch_run_harness.bats (see its header), split so each part fits one shard (ar-8486).

load 'fleet_dispatch_run_harness'


@test "trainee: a #size/s tier-1 row starts on a sandboxed trainee while no account has room; a #size/m or tier-2 row does not, and a full trainee falls through" {
  trainee_ready
  # Size m: a band the lane does not take, so it takes the verdict's own fit.
  agent-queue add --project game --slug t-two --priority urgent --tags tier1 "Fix the menu label #size/m" >/dev/null
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  assert_output --partial 'started queue item t-two on codex (sol), routed by model-lane'
  assert_not_called 'opencode run'
  # Tier 2, and an unsized row: the reason is the trainee check's own.
  agent-queue add --project game --slug t-tier2 --priority low --tags tier2 "Fix the save label #size/s" >/dev/null
  run trainee_why "$(agent-queue show t-tier2 --json)" gotrain
  assert_failure; assert_output 'it is tier 2, and a trainee takes tier 1 only'
  run trainee_why "$(agent-queue show fix-menu --json)" gotrain
  assert_failure; assert_output 'it carries no #size/ a trainee takes (s)'
  # Size s at tier 1: the trainee takes it ahead of the verdict, on the Claude hold, and is stamped.
  agent-queue add --project game --slug t-one --priority urgent --tags tier1 "Fix the menu title #size/s" >/dev/null
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  assert_output --regexp 'started queue item t-one on gotrain \((glm|kimi)\), a trainee run \(lanes.yaml trainee:\) a batch review lands or sends back while'
  f=$(qitem running t-one)
  [[ "$(qfield "$f" trainee)" =~ ^gotrain:(glm|kimi)$ ]] || fail "no trainee stamp: $(cat "$f")"
  assert_equal "$(qfield "$f" agent)" gotrain
  assert_called 'srt --settings'
  assert_called 'fleet-dispatch direct-land t-one'
  assert_called '--lane trainee --by rule'
  # t-one takes go's last slot (claude-acct counts every item live on the source), so the next size-s
  # row takes the verdict's fit.
  src_shut go 'go: its 1 live sessions are all it takes (13 rpm over 13 a run)'
  agent-queue add --project game --slug t-one-b --priority urgent --tags tier1 "Fix the menu footer #size/s" >/dev/null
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
  agent-queue add --project game --slug t-again --priority low --tags tier1 "Fix the save header #size/s" >/dev/null
  agent-queue add --project game --slug t-fresh --priority low --tags tier1 "Fix the save footer #size/s" >/dev/null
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


@test "trainee: an item's size is its board row's now, which next_items --sizes joins; with neither a row size nor a #size/ tag it is still refused" {
  trainee_ready
  agent-queue add --project game --slug t-row --priority low --tags tier1 "Fix the save title" >/dev/null
  agent-queue set t-row row=game:gm-9 >/dev/null
  # Negative control first: the row has no size, and the task carries no #size/ tag.
  run trainee_why "$(next_items --sizes | jq -c 'select(.slug == "t-row")')" gotrain
  assert_failure; assert_output 'it carries no #size/ a trainee takes (s)'
  # The row sized since the item was queued: s, so a trainee takes it.
  echo '{"project":"game","id":"gm-9","size":"s"}' > "$NOTES_FIXTURE/board.rows"
  run trainee_why "$(next_items --sizes | jq -c 'select(.slug == "t-row")')" gotrain
  assert_success
  # The row's size now wins over the #size/ the task was queued with.
  agent-queue add --project game --slug t-row2 --priority low --tags tier1 "Fix the save footer #size/s" >/dev/null
  agent-queue set t-row2 row=game:gm-9 >/dev/null
  echo '{"project":"game","id":"gm-9","size":"m"}' > "$NOTES_FIXTURE/board.rows"
  run trainee_why "$(next_items --sizes | jq -c 'select(.slug == "t-row2")')" gotrain
  assert_failure; assert_output 'it carries no #size/ a trainee takes (s)'
}


# 2026-12-04/05: nim:nemotron's perf and ci rows needed a runner's CPU or a host's load its worktree sandbox
# cannot read, and the batch review sent them back; perf, ci and check landed 1 of 11 trainee tries (ar-7625).
@test "trainee: a perf, ci or human-only check row is refused by its kind (kinds.json trainee); a fix row of the same size is taken" {
  trainee_ready
  for k in fix perf check; do
    agent-queue add --project game --slug "t-$k" --priority low --tags tier1 "$k(menu): the save title is slow #size/s" >/dev/null
  done
  run trainee_why "$(agent-queue show t-fix --json)" gotrain
  assert_success
  for k in perf check; do
    run trainee_why "$(agent-queue show "t-$k" --json)" gotrain
    assert_failure; assert_output "its kind $k is one no trainee takes (kinds.json trainee, or human_only)"
  done
  # A ci row here is tier 3, refused before its kind is read, so the registry is asked for it.
  assert_equal "$(jq -r .ci.trainee "$DISPATCH_KINDS")" false
  # Negative control: with no trainee field, perf is taken again, and check stays refused as human_only.
  jq 'del(.perf.trainee)' "$DISPATCH_KINDS" > "$SANDBOX/kinds.json"
  export DISPATCH_KINDS="$SANDBOX/kinds.json"
  run trainee_why "$(agent-queue show t-perf --json)" gotrain
  assert_success
  run trainee_why "$(agent-queue show t-check --json)" gotrain
  assert_failure; assert_output "its kind check is one no trainee takes (kinds.json trainee, or human_only)"
}


# 2026-12-02: inbox-size is off since 2026-11-29, so 218 of 231 rows filed since carry a #size/ tag alone, and the pool read 0 of 129 (ar-7427).
@test "trainee: a row is taken by its size band when the lane's sizes name it; with no sizes, or another band, it is refused" {
  trainee_ready
  agent-queue add --project game --slug t-band --priority low --tags tier1 "Fix the save title #size/s" >/dev/null
  agent-queue add --project game --slug t-band-m --priority low --tags tier1 "Fix the save footer #size/M" >/dev/null
  # Negative control first: a lane that names no sizes is no trainee lane.
  export TRAINEE_LANE='{"candidates":[{"harness":"gotrain","model":"glm"}],"reviewer":"opus","reviewer_model":"opus"}'
  TRAINEE_CONF=''
  run trainee_why "$(agent-queue show t-band --json)" gotrain
  assert_failure; assert_output 'lanes.yaml has no trainee: lane (model-lane trainee)'
  export TRAINEE_LANE='{"candidates":[{"harness":"gotrain","model":"glm"}],"sizes":["s"],"reviewer":"opus","reviewer_model":"opus"}'
  TRAINEE_CONF=''
  run trainee_why "$(agent-queue show t-band --json)" gotrain
  assert_success
  # Another band is refused, and the refusal names the bands the lane takes.
  run trainee_why "$(agent-queue show t-band-m --json)" gotrain
  assert_failure; assert_output 'it carries no #size/ a trainee takes (s)'
  # The board row's size wins over the task's tag.
  agent-queue set t-band-m row=game:gm-8 >/dev/null
  echo '{"project":"game","id":"gm-8","size":"s"}' > "$NOTES_FIXTURE/board.rows"
  run trainee_why "$(next_items --sizes | jq -c 'select(.slug == "t-band-m")')" gotrain
  assert_success
  # The queued pick reads a band-only item too.
  run trainee_queued_pick gotrain "$(agent-queue show t-band --json)"
  assert_success; assert_equal "$(jq -r .slug <<<"$output")" t-band
}

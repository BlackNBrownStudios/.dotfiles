#!/usr/bin/env bats
# A part of fleet_dispatch_run_harness.bats (see its header), split so each part fits one pool shard, under tests/shard.sh's SHARD_POOL_SECONDS (ar-8486).
# shard-seconds: 151 (main run 50337005474's per-test JUnit times for these tests; tests/shard.sh reads it until main's table lists this file)

load 'fleet_dispatch_run_harness'


# 2026-11-26: ar-5957's trainee run ended on a provider refusal; requeued with agent: and routed: its trainee,
# every pass routed it to claude and the start relaunched the trainee from agent:, failing the pass (ar-5747).
@test "trainee: a requeued trainee item whose agent: is its routed: record starts on claude; a pin with no routed: stays on its harness" {
  trainee_ready
  acct "main:ok:/home/u/.claude:"
  agent-queue add --project game --slug t-redo --priority urgent --tags tier1 "Fix the menu title #pts/1" >/dev/null
  agent-queue set t-redo agent=gotrain routed=gotrain model=glm trainee=gotrain:glm provider_tries=1 >/dev/null
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  refute_output --partial 'could not start queue item t-redo'
  assert_output --partial 'started queue item t-redo'
  assert_equal "$(qfield "$(qitem running t-redo)" agent)" claude
  assert_equal "$(qfield "$(qitem running t-redo)" routed)" ''
  assert_not_called 'opencode run'
  # Negative control: the same item with no routed: is a pin, so a hand start keeps gotrain and refuses it there.
  agent-queue move t-redo queued >/dev/null
  agent-queue set t-redo agent=gotrain model=glm >/dev/null
  run "$REPO_ROOT/.local/bin/fleet-dispatch" start --item t-redo
  assert_output --partial 'start: gotrain runs in a sandbox that sees its worktree alone'
  assert_not_called 'opencode run'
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


@test "trainee tiers: a lane of tiers 1 and 2 at 2 points starts a tier-2 row whose points are its board row's alone, past max_tier; a 3-point row, and a tier-3 row the cleanup filter or the share refuses, do not; a direct run stays tier 1" {
  trainee_ready
  export TRAINEE_LANE='{"candidates":[{"harness":"gotrain","model":"glm"}],"points":2,"tiers":[1,2],"tier3_share":2,"reviewer":"opus","reviewer_model":"opus"}'
  HARNESSES=$DISPATCH_HARNESSES
  # Negative control: a lane with no tiers keeps a trainee on tier 1, so the start below comes from tiers.
  agent-queue add --project game --slug t2-row --priority urgent --tags tier2 "Fix the save title" >/dev/null
  agent-queue set t2-row row=game:gm-7 >/dev/null
  echo '{"project":"game","id":"gm-7","points":2,"size":"s"}' > "$NOTES_FIXTURE/board.rows"
  no_tiers="${TRAINEE_LANE/\"tiers\":\[1,2\],/}"
  [ "$no_tiers" != "$TRAINEE_LANE" ] || fail "fixture: the no-tiers lane still has its tiers"
  TRAINEE_CONF='' TRAINEE_LANE="$no_tiers" run trainee_why "$(agent-queue show t2-row --json --points)" gotrain
  assert_failure; assert_output 'it is tier 2, and a trainee takes tier 1 only, and one tier-3 cleanup row in 2'
  # The 2 points live on the board row alone: show --points joins them, plain show does not.
  run trainee_why "$(agent-queue show t2-row --json)" gotrain
  assert_failure; assert_output 'it carries no #pts/N'
  tier_why() { ACCT_ROWS='{}' trainee_store route --verdict '{"candidates":[{"harness":"gotrain","model":"glm","fit":0}]}' <<<"$1"; }
  run tier_why "$(agent-queue show t2-row --json --points)"
  refute_output --partial 'it takes tier 1 work at most'
  # Out of a lane sandbox no run is stamped a trainee's, so max_tier holds the same row off.
  sbx=$(jq -c '.harnesses.gotrain.sandbox' "$DISPATCH_HARNESSES")
  harness_set 'del(.harnesses.gotrain.sandbox)'
  run tier_why "$(agent-queue show t2-row --json --points)"
  assert_failure 1; assert_output --partial 'it takes tier 1 work at most'
  harness_set --argjson s "$sbx" '.harnesses.gotrain.sandbox = $s'
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  assert_output --partial 'started queue item t2-row on gotrain (glm), a trainee run'
  assert_equal "$(qfield "$(qitem running t2-row)" trainee)" gotrain:glm
  # max_tier still caps a run no review gates: tier 2 is no direct row, and no trainee row is past max_tier.
  agent-queue add --project game --slug d2-row --priority low --tags tier2 "Fix the save border #pts/2" >/dev/null
  run direct_why "$(agent-queue show d2-row --json)" gotrain glm '{"direct":["gotrain:glm"]}'
  assert_failure; assert_output 'it is tier 2, and a direct run takes tier 1 only'
  agent-queue add --project game --slug t2-big --priority low --tags tier2 "Fix the save footer #pts/3" >/dev/null
  run trainee_why "$(agent-queue show t2-big --json)" gotrain
  assert_failure; assert_output 'it is 3 points, and a trainee takes 2 at most'
  run tier_why "$(agent-queue show t2-big --json)"
  assert_failure 1; assert_output --partial 'it takes tier 1 work at most'
  # Tier 3 (a cleanup project's untagged row): only a row cleanup_row accepts, and one in tier3_share by slug.
  export DISPATCH_CLEANUP_PROJECTS=game
  agent-queue add --project game --slug t3-feat --priority low "feat(menu): add a save label #pts/1" >/dev/null
  run trainee_why "$(agent-queue show t3-feat --json)" gotrain
  assert_failure; assert_output 'it is tier 3, and a trainee takes tier 1, 2 only, and one tier-3 cleanup row in 2'
  # The share is the salted slug cksum (trainee_gate.rs): these two fixture slugs fall on each side of it.
  [ $(( $(cksum <<<"tier3:t3-fix-c" | cut -d' ' -f1) % 2 )) = 1 ] && [ $(( $(cksum <<<"tier3:t3-fix" | cut -d' ' -f1) % 2 )) = 0 ] ||
    fail "fixture: t3-fix must hit the share of 2 and t3-fix-c miss it"
  agent-queue add --project game --slug t3-fix-c --priority low "fix(menu): drop the dead save label #pts/1" >/dev/null
  run trainee_why "$(agent-queue show t3-fix-c --json)" gotrain
  assert_failure; assert_output --partial 'it is tier 3'
  agent-queue add --project game --slug t3-fix --priority low "fix(menu): drop the dead load label #pts/1" >/dev/null
  run trainee_why "$(agent-queue show t3-fix --json)" gotrain
  assert_success
  # Past the unattended ceiling too: the review lands it, behind review gate, as its brief says.
  agent-queue bump t3-fix urgent >/dev/null
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  assert_output --partial 'started queue item t3-fix on gotrain (glm), a trainee run'
  run trainee_review_task "$(agent-queue show t3-fix --json)" gotrain:glm base p.patch ''
  assert_output --partial 'This row is tier 3: before landing, run /code-review high'
  run trainee_review_task "$(agent-queue show t2-row --json)" gotrain:glm base p.patch ''
  refute_output --partial 'This row is tier 3'
}

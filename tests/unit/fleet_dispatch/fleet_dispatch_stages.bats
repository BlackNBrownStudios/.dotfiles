#!/usr/bin/env bats
# Factory stage handoffs run against the real queue and the sandbox's external tools.

load 'common'

stage_root_fixture() {
  project game beta "$SANDBOX/repos/game"
  started_item fix-crash lab:game-agent-9 run
  STAGE_HEAD=0123456789abcdef0123456789abcdef01234567
}

audit_factory_fixture() {
  local top="$SANDBOX/stage-factory"
  cp -r "$TESTS_DIR/fixtures/factory" "$top"
  jq '
    .stages.build.to[0].stage = "audit"
    | .stages.review.to[0].stage = "audit"
    | .stages.audit = {
        worker: "builder", prompt: "item", outputs: ["approved"],
        to: [{stage: "land"}], max_runs: 2
      }
  ' "$TESTS_DIR/fixtures/factory/factory/factory.json" > "$top/factory/factory.json"
  export AGENT_FACTORY_DIR="$top/factory"
}

stage_review_request() {
  "$REPO_ROOT/.local/bin/fleet-dispatch" validate fix-crash \
    --pr o/game#12 --head "$STAGE_HEAD" --why critical
}

stage_build_complete() {
  "$REPO_ROOT/.local/bin/fleet-dispatch" stage-finish fix-crash build pr \
    --pr o/game#12 --head "$STAGE_HEAD"
}

stage_snapshot() {
  agent-queue show fix-crash --json | jq -c '{factory_next, stage_runs_build, stage_runs_review, stage_runs_audit}'
}

@test "factory stages: review filing records the root, stage and head on its queue item" {
  stage_root_fixture
  run stage_review_request
  assert_success
  local child=validate-fix-crash-01234567
  assert_equal "$(agent-queue show fix-crash --json | jq -r .factory_next)" "$child"
  assert_equal "$(agent-queue show "$child" --json | jq -r '[.factory_stage, .factory_root, .factory_head, .review_pr] | join("|")')" \
    "review|fix-crash|$STAGE_HEAD|o/game#12"
  assert_equal "$(agent-queue show fix-crash --json | jq -r .stage_runs_review)" 1
}

@test "factory stages: a live review is idempotent and repairs missing handoff metadata" {
  stage_root_fixture
  run stage_review_request
  assert_success
  local child=validate-fix-crash-01234567
  agent-queue set fix-crash factory_next= >/dev/null
  agent-queue set "$child" factory_stage= factory_root= factory_head= >/dev/null
  run stage_review_request
  assert_success
  assert_output --partial "$child is filed already"
  assert_equal "$(agent-queue show fix-crash --json | jq -r '[.factory_next, .stage_runs_review] | join("|")')" "$child|1"
  assert_equal "$(agent-queue show "$child" --json | jq -r '[.factory_stage, .factory_root, .factory_head] | join("|")')" \
    "review|fix-crash|$STAGE_HEAD"
}

@test "factory stages: changing the definition files an added worker and its output continues to land" {
  stage_root_fixture
  audit_factory_fixture
  run stage_build_complete
  assert_success
  assert_output --partial 'stage-finish: queued stage-'
  local child
  child=$(agent-queue show fix-crash --json | jq -r .factory_next)
  assert_equal "$(agent-queue show "$child" --json | jq -r '[.factory_stage, .factory_root, .factory_head, .state] | join("|")')" \
    "audit|fix-crash|$STAGE_HEAD|queued"
  run "$REPO_ROOT/.local/bin/fleet-dispatch" stage-finish fix-crash audit approved \
    --pr o/game#12 --head "$STAGE_HEAD"
  assert_success
  assert_output "agent-land '12' --repo 'o/game' --item 'fix-crash'"
  assert_equal "$(agent-queue show "$child" --json | jq -r '[.state, .status, .factory_output] | join("|")')" 'done|ok|approved'
  assert_equal "$(agent-queue show fix-crash --json | jq -r '[.state, .stage_runs_audit] | join("|")')" 'running|1'
}

@test "factory stages: unknown outputs and a stale head mutate no stage reservation or output" {
  stage_root_fixture
  audit_factory_fixture
  local before child
  before=$(stage_snapshot)
  run "$REPO_ROOT/.local/bin/fleet-dispatch" stage-finish fix-crash build invented \
    --pr o/game#12 --head "$STAGE_HEAD"
  assert_failure
  assert_output --partial 'stage build has no output "invented"'
  assert_equal "$(stage_snapshot)" "$before"
  run stage_build_complete
  assert_success
  child=$(agent-queue show fix-crash --json | jq -r .factory_next)
  before=$(stage_snapshot)
  run "$REPO_ROOT/.local/bin/fleet-dispatch" stage-finish fix-crash audit approved \
    --pr o/game#12 --head fedcba9876543210fedcba9876543210fedcba98
  assert_failure
  assert_output --partial 'does not run stage audit for fix-crash at fedcba98'
  assert_equal "$(stage_snapshot)" "$before"
  assert_equal "$(agent-queue show "$child" --json | jq -r '[.state, (.factory_output // "")] | join("|")')" 'queued|'
}

@test "factory stages: review outputs require the agent-land verdict proof" {
  stage_root_fixture
  local before
  before=$(stage_snapshot)
  run "$REPO_ROOT/.local/bin/fleet-dispatch" stage-finish fix-crash review pass \
    --pr o/game#12 --head "$STAGE_HEAD"
  assert_failure
  assert_output --partial 'review outputs are posted by agent-land --verdict'
  assert_equal "$(stage_snapshot)" "$before"
}

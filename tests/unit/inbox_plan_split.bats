#!/usr/bin/env bats
# agentctl-inbox-plan plan_row: no plan leaves a row at size l (ar-7214). Dry-run, a stub model,
# no notes binary: the refusal is the script's own, so this runs where the integ cases skip.

setup() {
  load '../vendor/bats-support/load'
  load '../vendor/bats-assert/load'
  load '../helpers/sandbox'
  sandbox_init basic
  agent_conf_seed
  export INBOX_PLAN_CMD=model-stub
  printf '#!/usr/bin/env bash\ncat >/dev/null\ncat "$MODEL_OUT"\n' >"$SANDBOX/bin/model-stub"
  chmod +x "$SANDBOX/bin/model-stub"
  export MODEL_OUT="$SANDBOX/model.out"
  ROW='{"project":"scratch","id":"sc-1","lane":"agent","text":"feat(brand): a brand kit #size/l #plan","raw":"- [ ] feat(brand): a brand kit #size/l #plan","details":[]}'
  BOARD='{"rows":[]}'
}

# plan <json answer>: plan_row of ROW in dry-run, with the model answering <json answer>.
plan() {
  { echo INBOX-PLAN-START; echo "$1"; echo INBOX-PLAN-END; } >"$MODEL_OUT"
  run bash -c '
    . "$1"
    refused() { echo "REFUSED: $2"; FAILED=$((FAILED + 1)); }
    DRY=1 TYPES="feat fix docs"
    plan_row "$2" "$3"' _ "$REPO_ROOT/.local/bin/agentctl-inbox-plan" "$ROW" "$BOARD"
}

@test "a size l plan with no split, one split row, blank split rows or no size is refused" {
  for split in '[]' '["docs(brand): the guide #size/m"]' '["", "  "]'; do
    plan "{\"goal\": \"g\", \"approach\": [\"a\"], \"checks\": [\"c\"], \"size\": \"l\", \"split\": $split}"
    assert_output --partial 'REFUSED: the plan is size l with no split'
    refute_output --partial 'would plan'
  done
  plan '{"goal": "g", "approach": ["a"], "checks": ["c"], "split": []}'
  assert_output --partial 'REFUSED: the plan names no size'
}

@test "a split with an l row is refused, whatever its punctuation or case" {
  plan '{"goal": "g", "approach": ["a"], "checks": ["c"], "size": "l", "split": ["docs(brand): the guide #size/m", "feat(brand): the logos #Size/L, #high"]}'
  assert_output --partial 'REFUSED: the plan'"'"'s split has a size l row'
  refute_output --partial 'would plan'
}

@test "an l plan with 2 s or m rows, and an m plan with no split, are planned" {
  plan '{"goal": "g", "approach": ["a"], "checks": ["c"], "size": "l", "split": ["docs(brand): the guide #size/m", "feat(brand): the logos #size/s"]}'
  assert_output --partial 'would plan'
  refute_output --partial 'REFUSED'
  plan '{"goal": "g", "approach": ["a"], "checks": ["c"], "size": "m", "split": []}'
  assert_output --partial 'would plan'
  refute_output --partial 'REFUSED'
}

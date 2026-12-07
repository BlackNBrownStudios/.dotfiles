#!/usr/bin/env bats
# agentctl-inbox-plan plan_row: no plan files an Inbox line as a row at size l (ar-7214); the model's own "needs
# info" is a decline, not a failed pass (ar-7443); and notes ptask file exit 4 (not ready for the
# board) is KEPT, not FAILED (ar-7443 escalation). Stub model, controlled notes stub.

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
  # An Inbox line left for the planner (waiting_lines), not a board row: it has no id yet.
  ROW='{"from":"scratch","project":"scratch","lane":"agent","text":"a brand kit for the studio","raw":"- [ ] a brand kit for the studio","details":[],"hold":false,"requested":false}'
  BOARD='{"rows":[]}'
}

# plan <json answer>: plan_row of ROW in dry-run, with the model answering <json answer> plus the
# row it writes for the line (an answer that sets row keeps its own).
plan() {
  { echo INBOX-PLAN-START; jq -c '{row: "feat(brand): a brand kit"} + .' <<<"$1"; echo INBOX-PLAN-END; } >"$MODEL_OUT"
  run bash -c '
    . "$1"
    refused() { echo "REFUSED: $2"; FAILED=$((FAILED + 1)); }
    DRY=1 TYPES="feat fix docs"
    plan_row "$2" "$3"; echo "rc=$? declined=$DECLINED"' _ "$REPO_ROOT/.local/bin/agentctl-inbox-plan" "$ROW" "$BOARD"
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

@test "the model's needs info is a decline, rc 3, and a plan with no goal is a failed row, rc 1 (ar-7443)" {
  # 2026-12-02: three needs-info refusals set rc=1 and failed the unit, though nothing broke.
  plan '{"goal": "", "checks": [], "refuse": "no fault named"}'
  assert_output --partial 'REFUSED: needs info: no fault named'
  assert_output --partial 'rc=3 declined=1'
  plan '{"approach": ["a"], "checks": ["c"], "size": "m", "split": []}'
  assert_output --partial 'REFUSED: the plan had no goal'
  assert_output --partial 'rc=1 declined=0'
}

@test "a plan that names no row for the line is refused, and the row's own #plan, size and parent words are dropped" {
  plan '{"row": "", "goal": "g", "approach": ["a"], "checks": ["c"], "size": "m", "split": []}'
  assert_output --partial 'REFUSED: the plan named no row'
  refute_output --partial 'would plan'
  plan '{"row": "feat(brand): a brand kit #plan #go #size/l #of/sc-9", "goal": "g", "approach": ["a"], "checks": ["c"], "size": "m", "split": []}'
  assert_output --partial 'would plan [scratch] - [ ] a brand kit for the studio -> --as feat\(brand\):\ a\ brand\ kit\ #size/m '
  refute_output --partial 'REFUSED'
}

@test "notes ptask file exit 4 (not ready for the board) is KEPT, not FAILED (ar-7443)" {
  # 2026-12-06: file_planned did not handle EXIT_INBOXED (4) from notes ptask file; a #size/l
  # row passed split_fault but was refused by notes unready_block, causing exit 4 to fall through
  # to refused() -> rc=1 -> FAILED. Fix: treat exit 4 as KEPT (row stays in Inbox, no refusal
  # recorded, retried next pass).
  # Match `notes ptask <project> --exact file ...`: $1=ptask $2=project $3=--exact $4=file.
  printf '#!/usr/bin/env bash\nif [[ "$1" == "ptask" && "$4" == "file" ]]; then\n  echo "not ready for the agent board: feat #size/l (#size/l: split it)" >&2\n  exit 4\nfi\nexit 0\n' \
    >"$SANDBOX/bin/notes"; chmod +x "$SANDBOX/bin/notes"
  { echo INBOX-PLAN-START
    printf '{"row":"feat(brand): a brand kit","goal":"g","approach":["a"],"checks":["c"],"size":"l","split":["docs(brand): guide #size/m","feat(brand): logos #size/s"]}\n'
    echo INBOX-PLAN-END
  } >"$MODEL_OUT"
  run bash -c '
    . "$1"
    refused() { echo "REFUSED: $2"; FAILED=$((FAILED + 1)); }
    say() { echo "SAY: $*"; }
    proof_why() { :; }
    TYPES="feat fix docs"
    plan_row "$2" "$3"; echo "rc=$? kept=$KEPT failed=$FAILED"' \
    _ "$REPO_ROOT/.local/bin/agentctl-inbox-plan" "$ROW" "$BOARD"
  assert_output --partial 'row not ready for the board, waiting in the Inbox'
  assert_output --partial 'rc=3 kept=1 failed=0'
  refute_output --partial 'REFUSED'
}

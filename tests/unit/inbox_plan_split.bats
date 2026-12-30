#!/usr/bin/env bats
# agentctl-inbox-plan plan_row: no plan files an Inbox line as a row at size l (ar-7214); the model's own "needs
# info" is a decline, not a failed pass (ar-7443); notes ptask file exit 4 (the board's door refused the
# planned row) is a refusal on the record, and exit 6 (the board's intake, not the gate) is kept; a fleet-bench keyed red keeps its
# own title, so its next red finds the row (ar-9308). Stub model, controlled notes stub.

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
  ROW='{"from":"scratch","project":"scratch","owner":"agent","text":"a brand kit for the studio","raw":"- [ ] a brand kit for the studio","details":[],"hold":false,"requested":false}'
  BOARD='{"rows":[]}'
}

# plan <json answer>: plan_row of ROW in dry-run, with the model answering <json answer> plus the
# row it writes for the line (an answer that sets row keeps its own).
plan() {
  { echo INBOX-PLAN-START; jq -c '{row: "feat(brand): a brand kit"} + .' <<<"$1"; echo INBOX-PLAN-END; } >"$MODEL_OUT"
  run bash -c '
    . "$1"; scratch_open inbox-plan || exit 1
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

@test "a fleet-bench keyed red keeps its own title, key first, so the next red of its runner finds the row (ar-9308)" {
  # 2026-12-12: the model retitled three playground-train reds, so board_upsert's key prefix found no
  # row and each red filed a twin (ar-9290, ar-9301, ar-9306).
  ROW='{"from":"scratch","project":"scratch","owner":"agent","text":"#agent #from/fleet-bench fix(runner): playground-train is FAILED: 2026-12-12 why: conduct exit 1 #size/s #high #why/runtime-fault","raw":"- [ ] red","details":[],"hold":false,"requested":false}'
  plan '{"row": "fix(train): the shape gate stops on #3835", "goal": "g", "approach": ["a"], "checks": ["c"], "size": "m", "split": []}'
  assert_output --partial '-> --as fix\(runner\):\ playground-train\ is\ FAILED:\ 2026-12-12\ why:\ conduct\ exit\ 1\ #high\ #why/runtime-fault\ #agent\ #from/fleet-bench\ #size/m '
  refute_output --partial 'shape gate'
  refute_output --partial 'REFUSED'
  # The title board_upsert reads: its key is the runner's, the one every later red of it upserts by.
  run bash -c '. "$1/.local/lib/board-keys.sh"; [[ "fix(runner): playground-train is FAILED: x" =~ $BOARD_KEY_ERE ]] && echo "key=${BASH_REMATCH[1]}"' _ "$REPO_ROOT"
  assert_output 'key=fix(runner): playground-train is '
}

@test "a keyed red over 150 characters keeps its trailing #why/ whole and its leading priority (ar-9308 review)" {
  local why; why="$(printf 'the reason %.0s' {1..12})"
  ROW="$(jq -cn --arg t "#urgent #from/fleet-bench fix(runner): playground-train is FAILED: 2026-12-12 why: $why#size/s #why/runtime-fault" \
    '{from: "scratch", project: "scratch", owner: "agent", text: $t, raw: "- [ ] red", details: [], hold: false, requested: false}')"
  plan '{"goal": "g", "approach": ["a"], "checks": ["c"], "size": "s", "split": []}'
  assert_output --partial 'the\ reason\ #why/runtime-fault\ #urgent\ #from/fleet-bench\ #size/s '
  refute_output --partial 'REFUSED'
}

@test "negative control: a line with no key takes the model's row" {
  ROW='{"from":"scratch","project":"scratch","owner":"agent","text":"#agent fix(runner): the train is slow","raw":"- [ ] slow","details":[],"hold":false,"requested":false}'
  plan '{"row": "fix(train): cache the shape gate", "goal": "g", "approach": ["a"], "checks": ["c"], "size": "m", "split": []}'
  assert_output --partial '-> --as fix\(train\):\ cache\ the\ shape\ gate\ #size/m '
}

# file_exit <rc> <stderr line>: plan ROW for real (not dry) against a notes stub whose `ptask file`
# says <stderr line> and exits <rc>, printing the counters plan_row left.
file_exit() {
  # Match `notes ptask <project> --exact file ...`: $1=ptask $2=project $3=--exact $4=file.
  printf '#!/usr/bin/env bash\necho "$*" >>"%s/notes.calls"\n[[ "$1" == "inbox-triage" ]] && exit 1\nif [[ "$1" == "ptask" && "$4" == "file" ]]; then\n  echo "%s" >&2\n  exit %s\nfi\nexit 0\n' "$BATS_TEST_TMPDIR" "$2" "$1" \
    >"$SANDBOX/bin/notes"; chmod +x "$SANDBOX/bin/notes"
  { echo INBOX-PLAN-START
    printf '{"row":"feat(brand): a brand kit","goal":"g","approach":["a"],"checks":["c"],"size":"l","split":["docs(brand): guide #size/m","feat(brand): logos #size/s"]}\n'
    echo INBOX-PLAN-END
  } >"$MODEL_OUT"
  run bash -c '
    . "$1"; scratch_open inbox-plan || exit 1
    refused() { echo "REFUSED: $2 [from=$1 text=$3]"; FAILED=$((FAILED + 1)); }
    say() { echo "SAY: $*"; }
    proof_why() { :; }
    TYPES="feat fix docs"
    plan_row "$2" "$3"; echo "rc=$? kept=$KEPT failed=$FAILED declined=$DECLINED"' \
    _ "$REPO_ROOT/.local/bin/agentctl-inbox-plan" "$ROW" "$BOARD"
}

@test "notes ptask file exit 4 (the board's door) is a refusal on the record, so no later pass plans the line again" {
  # 2026-12-06 (ar-7443) made exit 4 KEPT so a later pass would retry, but the door reads only the
  # planned row's words, so every retry was refused again: on 2026-12-08 three #size/l lines were
  # planned on each of 299 passes on one worker, none filed. Refused (PLAN_LEFT_JQ skips the line until its
  # words change) and declined (the pass is BLOCKED, not FAILED).
  file_exit 4 "not ready for the agent board: feat #size/l (#size/l: split it)"
  assert_output --partial "REFUSED: the board's door: not ready for the agent board: feat #size/l"
  # PLAN_LEFT_JQ keys a refusal on from and text, so those are the line's own, not the planned row's:
  # its words as they now stand, since a session line the plan sized l is tagged #size/l (ar-10738).
  assert_output --partial '[from=scratch text=a brand kit for the studio #size/l]'
  assert_output --partial 'rc=3 kept=0 failed=1 declined=1'
}

@test "negative control: an exit 4 the door did not explain (an outbox or earlier inboxing) keeps the line" {
  file_exit 4 "inboxed earlier: a brand kit for the studio"
  assert_output --partial 'waiting in the Inbox'
  assert_output --partial 'rc=3 kept=1 failed=0 declined=0'
  refute_output --partial 'REFUSED'
}

@test "negative control: exit 6 (a paused board) keeps the line for a later pass, no refusal" {
  file_exit 6 "scratch is paused for intake"
  assert_output --partial 'waits in the Inbox'
  assert_output --partial 'rc=3 kept=1 failed=0 declined=0'
  grep -qx 'ingest record --action left --from scratch --why paused: scratch: scratch is paused for intake -- a brand kit for the studio' "$BATS_TEST_TMPDIR/notes.calls" ||
    fail "no pause on the record, so every pass would plan the line again: $(cat "$BATS_TEST_TMPDIR/notes.calls")"
  refute_output --partial 'REFUSED'
}

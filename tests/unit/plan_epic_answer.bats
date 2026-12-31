#!/usr/bin/env bats
# plan-epic-answer: the resume of the ask `agent-queue add --plan` posts for a plan never approved.
# The approval hook itself (agent-queue plan-approved) is tested in queue/planapproved_tests.rs.

load '../vendor/bats-support/load'
load '../vendor/bats-assert/load'

ROOT="$BATS_TEST_DIRNAME/../.."

setup() {
  export HOME="$BATS_TEST_TMPDIR/home"
  mkdir -p "$HOME/.config/shared-hooks" "$HOME/work/agame" "$HOME/plans"
  ln -s "$(cd "$ROOT" && pwd)/.config/shared-hooks/project-name.sh" "$HOME/.config/shared-hooks/project-name.sh"
  echo '{"paths": {}, "trackers": {"agame": {"type": "game", "lab": "personal"}}}' > "$HOME/.config/shared-hooks/project-map.json"
  unset PROJECT_MAP_FILE CLAUDE_CODE_SESSION_ID
}

# answering <answer> <add rc> <add output>: a stub notes records each call and answers `ptask add` with the
# rc and output; a stub agent-ask answers; the stub agent-queue records `add` and runs the real binary's `store`.
answering() {
  export CALLS="$BATS_TEST_TMPDIR/calls" TRACE="$BATS_TEST_TMPDIR/trace" ADD_RC="${2:-0}" ADD_OUT="${3:-- [ ] epic(ui): a lobby #plan/p <!-- id:ag-9 -->}"
  : > "$CALLS"; : > "$TRACE"
  mkdir -p "$BATS_TEST_TMPDIR/bin"
  cat > "$BATS_TEST_TMPDIR/bin/notes" <<'SH'
#!/usr/bin/env bash
echo "$* [${CLAUDE_CODE_SESSION_ID:-}]" >> "$CALLS"
case "$1" in
  log) [ ! -s "$TRACE" ] || cat "$TRACE" ;;
  ptask) printf '%s\n' "$ADD_OUT"; exit "$ADD_RC" ;;
esac
SH
  printf '#!/usr/bin/env bash\nprintf "id: X1\\nanswer: %s\\n"\n' "$1" > "$BATS_TEST_TMPDIR/bin/agent-ask"
  printf '#!/usr/bin/env bash\n[ "$1" = store ] && exec "%s" "$@"\necho "agent-queue $*" >> "$CALLS"\n' \
    "$(cd "$ROOT" && pwd)/.local/src/target/release/agent-queue" > "$BATS_TEST_TMPDIR/bin/agent-queue"
  chmod +x "$BATS_TEST_TMPDIR/bin/notes" "$BATS_TEST_TMPDIR/bin/agent-ask" "$BATS_TEST_TMPDIR/bin/agent-queue"
  export PATH="$BATS_TEST_TMPDIR/bin:$PATH"
  export PLAN_LEDGER="$BATS_TEST_TMPDIR/ledger.jsonl"
  printf '# P\n\nepic: new epic(ui): a lobby\n\n## Reviewed\n\n- Overlap: ag-1 and ag-2 are other work.\n- Standards: none\n' > "$HOME/plans/p.md"
}

@test "plan-epic-answer: approve files the epic, ledgers the plan and queues its phases" {
  answering approve
  run bash "$ROOT/.local/bin/plan-epic-answer" "$HOME/plans/p.md" agame X1
  assert_success
  assert_output --partial 'filed as ag-9'
  grep -qF "ptask agame add -- epic(ui): a lobby #plan/p" "$CALLS"
  grep -q '^epic: ag-9' "$HOME/plans/p.md"
  [ "$(jq -r .project "$PLAN_LEDGER")" = agame ]
  grep -qF "agent-queue add --plan $HOME/plans/p.md --project agame" "$CALLS"
}

@test "plan-epic-answer: drop, or any other answer, files and queues nothing" {
  answering drop
  run bash "$ROOT/.local/bin/plan-epic-answer" "$HOME/plans/p.md" agame X1
  assert_success
  assert_output --partial 'dropped'
  # NEGATIVE CONTROL: the approve above files; this drop does not.
  ! grep -q 'ptask\|agent-queue' "$CALLS"
  [ ! -e "$PLAN_LEDGER" ]
  answering hold
  run bash "$ROOT/.local/bin/plan-epic-answer" "$HOME/plans/p.md" agame X1
  assert_failure
  ! grep -q 'ptask\|agent-queue' "$CALLS"
}

@test "plan-epic-answer: an approve whose epic is not filed queues nothing and writes no ledger line" {
  answering approve 1 'epic(views) names no system of agame, so nothing was added'
  run bash "$ROOT/.local/bin/plan-epic-answer" "$HOME/plans/p.md" agame X1
  assert_failure
  assert_output --partial 'was not filed'
  ! grep -q 'agent-queue' "$CALLS"
  [ ! -e "$PLAN_LEDGER" ]
  grep -q '^epic: new' "$HOME/plans/p.md"
}

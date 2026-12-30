#!/usr/bin/env bats
# plan-approved.sh: an approved plan gets one ledger line; anything else writes none.

load '../vendor/bats-support/load'
load '../vendor/bats-assert/load'

ROOT="$BATS_TEST_DIRNAME/../.."
HOOK="$ROOT/.claude/hooks/plan-approved.sh"

setup() {
  export HOME="$BATS_TEST_TMPDIR/home"
  mkdir -p "$HOME/.config/shared-hooks" "$HOME/work/agame" "$HOME/plans"
  ln -s "$(cd "$ROOT" && pwd)/.config/shared-hooks/project-name.sh" "$HOME/.config/shared-hooks/project-name.sh"
  echo '{"paths": {}, "trackers": {"agame": {"type": "game"}}}' > "$HOME/.config/shared-hooks/project-map.json"
  unset PROJECT_MAP_FILE PLAN_LEDGER
  LEDGER="$HOME/.agent/plans/approved.jsonl"
  : > "$HOME/plans/p.md"
}

payload() {
  jq -nc --arg f "$1" --argjson a "${2:-false}" --arg c "$HOME/work/agame" \
    '{hook_event_name: "PostToolUse", session_id: "s-1", cwd: $c, tool_name: "ExitPlanMode", tool_response: {plan: "x", isAgent: $a, filePath: $f}}'
}

@test "an approved plan writes its real path, project and session" {
  run bash "$HOOK" <<<"$(payload "$HOME/plans/p.md")"
  assert_success
  run jq -c --arg h "$HOME" '[.plan == $h + "/plans/p.md", .project, .session, (.epoch > 0)]' "$LEDGER"
  assert_output '[true,"agame","s-1",true]'
}

@test "no file path, a subagent's plan or a missing file writes no line" {
  run bash "$HOOK" <<<'{"session_id": "s-1", "tool_response": "rejected"}'
  assert_success
  run bash "$HOOK" <<<"$(payload "$HOME/plans/p.md" true)"
  assert_success
  run bash "$HOOK" <<<"$(payload "$HOME/plans/none.md")"
  assert_success
  [ ! -e "$LEDGER" ] || fail "ledger written: $(cat "$LEDGER")"
}

@test "an attended approval writes no grant on the human's hold: that takes the human's answered ask (ar-6046)" {
  export AGENT_HOLD_DIR="$HOME/.agent/holds"
  mkdir -p "$AGENT_HOLD_DIR"
  printf 'since: 2026-11-20T10:00:00-0800\nby: human\nkind: resource\nreason: r\ngranted: hc-1\n' > "$AGENT_HOLD_DIR/critical"
  CLAUDE_CODE_SESSION_ATTENDED=1 AGENT_QUEUE_ITEM= run bash "$HOOK" <<<"$(payload "$HOME/plans/p.md")"
  assert_success
  refute_output --partial 'granted'
  run grep '^granted:' "$AGENT_HOLD_DIR/critical"
  assert_output 'granted: hc-1'
}

# proposing <add rc> <add output>: agame gets a board, and a stub notes records each call (with the
# session id it ran under) and answers `log --trace` from $TRACE and `ptask add` with <rc> and <output>.
proposing() {
  jq '.trackers.agame.lab = "personal"' "$HOME/.config/shared-hooks/project-map.json" > "$BATS_TEST_TMPDIR/m.json"
  mv "$BATS_TEST_TMPDIR/m.json" "$HOME/.config/shared-hooks/project-map.json"
  export CALLS="$BATS_TEST_TMPDIR/calls" TRACE="$BATS_TEST_TMPDIR/trace" ADD_RC="$1" ADD_OUT="$2"
  : > "$CALLS"; : > "$TRACE"
  mkdir -p "$BATS_TEST_TMPDIR/bin"
  cat > "$BATS_TEST_TMPDIR/bin/notes" <<'SH'
#!/usr/bin/env bash
echo "$* [${CLAUDE_CODE_SESSION_ID:-}]" >> "$CALLS"
case "$1" in
  log) [ -z "${LOG_FAIL:-}" ] || { echo "$LOG_FAIL" >&2; exit 2; }
       [ ! -s "$TRACE" ] || cat "$TRACE" ;;
  ptask) printf '%s\n' "$ADD_OUT"; exit "$ADD_RC" ;;
esac
SH
  chmod +x "$BATS_TEST_TMPDIR/bin/notes"
  export PATH="$BATS_TEST_TMPDIR/bin:$PATH"
  unset CLAUDE_CODE_SESSION_ID
  printf '# P\n\nepic: new epic(ui): a lobby\n\n## Reviewed\n\n- Overlap: ag-1 and ag-2 are other work.\n- Standards: none\n' > "$HOME/plans/p.md"
}

@test "an approved epic: new is filed through the one intake path, and the plan line takes the id" {
  proposing 0 '- [ ] epic(ui): a lobby #plan/p <!-- id:ag-9 -->'
  run bash "$HOOK" <<<"$(payload "$HOME/plans/p.md")"
  assert_success
  assert_output --partial 'filed as ag-9'
  run grep -F 'ptask agame add' "$CALLS"
  assert_output 'ptask agame add -- epic(ui): a lobby #plan/p [s-1]'
  run grep '^epic:' "$HOME/plans/p.md"
  assert_output 'epic: ag-9'
  [ -s "$LEDGER" ] || fail "no ledger line"
}

@test "an epic: new whose Overlap rows are another project's is filed on that board and ledgered there (ar-5288)" {
  proposing 0 '- [ ] epic(ui): a lobby #plan/p <!-- id:ot-9 -->'
  jq '.trackers.other = {"lab": "personal", "code": "ot"}' "$HOME/.config/shared-hooks/project-map.json" > "$BATS_TEST_TMPDIR/m.json"
  mv "$BATS_TEST_TMPDIR/m.json" "$HOME/.config/shared-hooks/project-map.json"
  sed -i 's/ag-1 and ag-2/ot-1 and ot-2/' "$HOME/plans/p.md"
  run bash "$HOOK" <<<"$(payload "$HOME/plans/p.md")"
  assert_success
  run grep -F ' add ' "$CALLS"
  assert_output 'ptask other add -- epic(ui): a lobby #plan/p [s-1]'
  run jq -r .project "$LEDGER"
  assert_output 'other'
}

@test "an epic: new sent to the outbox stays in the plan, pending" {
  proposing 4 'inboxed: - [ ] #p:agame #from/x epic(ui): a lobby #plan/p'
  run bash "$HOOK" <<<"$(payload "$HOME/plans/p.md")"
  assert_output --partial 'went to the outbox'
  run grep '^epic:' "$HOME/plans/p.md"
  assert_output 'epic: new epic(ui): a lobby'
}

@test "a refused epic: new is reported back with what notes said" {
  proposing 1 'epic(views) names no system of agame (`notes-standing agame --list`: ui), so nothing was added'
  run bash "$HOOK" <<<"$(payload "$HOME/plans/p.md")"
  assert_output --partial 'notes exit 1'
  assert_output --partial 'names no system of agame'
  run grep "^epic:" "$HOME/plans/p.md"
  assert_output --partial 'epic: new epic(ui)'
}

@test "an epic: new already proposed, or a plan with none, calls no add" {
  proposing 0 'unused'
  echo '{"action":"added","text":"epic(ui): a lobby #plan/p"}' > "$TRACE"
  run bash "$HOOK" <<<"$(payload "$HOME/plans/p.md")"
  assert_output ''
  printf '# P\n\nepic: ag-1\n' > "$HOME/plans/p.md"
  run bash "$HOOK" <<<"$(payload "$HOME/plans/p.md")"
  assert_output ''
  run grep -c 'ptask' "$CALLS"
  assert_output 0
}

@test "an epic: new whose verdict cannot be read is not proposed, and the session is told" {
  proposing 0 'unused'
  LOG_FAIL='notes: index locked' run bash "$HOOK" <<<"$(payload "$HOME/plans/p.md")"
  assert_success
  assert_output --partial 'could not read whether it already was'
  run grep -c 'ptask' "$CALLS"
  assert_output 0
}

@test "a headless run's approval writes no line: no human approved it (ar-6692)" {
  mkdir -p "$BATS_TEST_TMPDIR/stub"
  printf '#!/bin/sh\necho "{\\"kind\\":\\"session\\",\\"claude\\":true,\\"headless\\":true}"\n' >"$BATS_TEST_TMPDIR/stub/agent-panel"
  chmod +x "$BATS_TEST_TMPDIR/stub/agent-panel"
  PATH="$BATS_TEST_TMPDIR/stub:$PATH" run bash "$HOOK" <<<"$(payload "$HOME/plans/p.md")"
  assert_success
  [ ! -e "$LEDGER" ] || fail "ledger written: $(cat "$LEDGER")"
  printf '#!/bin/sh\necho "{\\"kind\\":\\"human\\",\\"claude\\":true,\\"headless\\":false}"\n' >"$BATS_TEST_TMPDIR/stub/agent-panel"
  PATH="$BATS_TEST_TMPDIR/stub:$PATH" run bash "$HOOK" <<<"$(payload "$HOME/plans/p.md")"
  assert_success
  [ -s "$LEDGER" ] || fail "an interactive approval wrote no line"
}

# plan-epic-answer: the resume of the ask agent-queue add --plan posts for a plan never approved.
answering() { # $1=the ask's answer
  proposing 0 '- [ ] epic(ui): a lobby #plan/p <!-- id:ag-9 -->'
  export PLAN_LEDGER="$BATS_TEST_TMPDIR/ledger.jsonl"
  printf '#!/usr/bin/env bash\nprintf "id: X1\\nanswer: %s\\n"\n' "$1" > "$BATS_TEST_TMPDIR/bin/agent-ask"
  printf '#!/usr/bin/env bash\necho "agent-queue $*" >> "$CALLS"\n' > "$BATS_TEST_TMPDIR/bin/agent-queue"
  chmod +x "$BATS_TEST_TMPDIR/bin/agent-ask" "$BATS_TEST_TMPDIR/bin/agent-queue"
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
  answering approve
  ADD_RC=1 run bash "$ROOT/.local/bin/plan-epic-answer" "$HOME/plans/p.md" agame X1
  assert_failure
  assert_output --partial 'was not filed'
  ! grep -q 'agent-queue' "$CALLS"
  [ ! -e "$PLAN_LEDGER" ]
  grep -q '^epic: new' "$HOME/plans/p.md"
}

# A plan with more than one open phase is a chain: its phases go to the queue at approval (ar-8289).
# chaining <caller json>: a stub agent-panel answers as that caller, a stub agent-queue records its argv and answers $AQ_RC/$AQ_OUT.
chaining() {
  export CALLS="$BATS_TEST_TMPDIR/calls" AQ_RC=0 AQ_OUT='queued 2 items'
  : > "$CALLS"
  mkdir -p "$BATS_TEST_TMPDIR/bin"
  printf '#!/bin/sh\necho %s\n' "'$1'" > "$BATS_TEST_TMPDIR/bin/agent-panel"
  printf '#!/usr/bin/env bash\necho "agent-queue $*" >> "$CALLS"\necho "$AQ_OUT"\nexit "$AQ_RC"\n' > "$BATS_TEST_TMPDIR/bin/agent-queue"
  chmod +x "$BATS_TEST_TMPDIR/bin/agent-panel" "$BATS_TEST_TMPDIR/bin/agent-queue"
  export PATH="$BATS_TEST_TMPDIR/bin:$PATH"
  printf '# P\n\nepic: ag-1\n\n## Phases\n\n- [ ] P1 one\n- [ ] P2 two\n' > "$HOME/plans/p.md"
}
HUMAN='{"kind":"human","claude":true,"headless":false}'

@test "a human's own session files the chain at approval and keeps the first open phase running" {
  chaining "$HUMAN"
  run bash "$HOOK" <<<"$(payload "$HOME/plans/p.md")"
  assert_success
  assert_output --partial 'is in the queue, phase 1 running under this session'
  run cat "$CALLS"
  assert_output "agent-queue add --plan $HOME/plans/p.md --project agame --from auto:plans --keep 1"
  # ar-9990: the started line goes before the add, so a killed hook still leaves one; each line carries the open count
  run jq -c '[.outcome, .open, .rc, .project, .session]' "$HOME/.agent/plans/approved-chains.jsonl"
  assert_output $'["started",2,null,"agame","s-1"]\n["filed",2,0,"agame","s-1"]'
}

@test "a session that works a queue item keeps no phase: every phase goes to a fresh session" {
  chaining '{"kind":"session","item":"x-p1","claude":true,"headless":false}'
  run bash "$HOOK" <<<"$(payload "$HOME/plans/p.md")"
  assert_success
  run cat "$CALLS"
  assert_output "agent-queue add --plan $HOME/plans/p.md --project agame --from auto:plans"
}

@test "a plan with one open phase files nothing" {
  chaining "$HUMAN"
  printf '# P\n\nepic: ag-1\n\n## Phases\n\n- [x] P1 one (#1)\n- [ ] P2 two\n' > "$HOME/plans/p.md"
  run bash "$HOOK" <<<"$(payload "$HOME/plans/p.md")"
  assert_success
  [ ! -s "$CALLS" ] || fail "agent-queue called: $(cat "$CALLS")"
  run jq -c '[.outcome, .open]' "$HOME/.agent/plans/approved-chains.jsonl"
  assert_output '["not a chain",1]'
}

@test "a plan already queued says nothing on a second approval; a held or failed add is told only when it failed" {
  chaining "$HUMAN"
  AQ_RC=1 AQ_OUT='agent-queue: the phases of p.md are already queued or filed: x-p1 (nothing was added)' run bash "$HOOK" <<<"$(payload "$HOME/plans/p.md")"
  assert_success
  assert_output ''
  AQ_RC=5 AQ_OUT='held: epic waits' run bash "$HOOK" <<<"$(payload "$HOME/plans/p.md")"
  assert_output ''
  AQ_RC=1 AQ_OUT='agent-queue: unknown project: agame' run bash "$HOOK" <<<"$(payload "$HOME/plans/p.md")"
  assert_success
  assert_output --partial 'was not queued (agent-queue exit 1)'
  assert_output --partial "File it with agent-queue add --plan $HOME/plans/p.md --from auto:plans."
  run jq -c 'select(.outcome != "started") | [.outcome, .rc]' "$HOME/.agent/plans/approved-chains.jsonl"
  assert_output $'["already queued",1]\n["held",5]\n["refused",1]'
}

# ar-9990: an add that runs past its bound is told at once, naming reap, and logged as timed out.
# The lock-held case runs the real queue: tests/integ/agent_queue/agent_queue_plan.bats.
@test "an add killed past its bound is told and logged timed out" {
  chaining "$HUMAN"
  AQ_RC=124 AQ_OUT='' run bash "$HOOK" <<<"$(payload "$HOME/plans/p.md")"
  assert_success
  assert_output --partial 'was not queued: agent-queue gave up'
  assert_output --partial 'past 60s'
  assert_output --partial 'fleet-dispatch reap files it'
  run jq -c '[.outcome, .open, .rc]' "$HOME/.agent/plans/approved-chains.jsonl"
  assert_output $'["started",2,null]\n["timed out",2,124]'
}

# ar-10005: the human interrupting the approval signals the hook mid-add; it logs a reason, never only started.
# The stub signals the hook: the last of the nearest run of plan-approved.sh processes above it (the hook, not its
# command-substitution fork), never a farther ancestor whose command line only names the file.
@test "a hook signalled during the add logs interrupted, or the add's own outcome when it finished" {
  chaining "$HUMAN"
  printf '%s\n' '#!/usr/bin/env bash' 'echo "agent-queue $*" >> "$CALLS"' 'p=$PPID top=' \
    'while [ "${p:-1}" -gt 1 ]; do if grep -qF plan-approved.sh "/proc/$p/cmdline" 2>/dev/null; then top=$p; elif [ -n "$top" ]; then break; fi; p=$(awk "{print \$4}" "/proc/$p/stat"); done' \
    'kill -TERM "$top"' 'exit "$AQ_RC"' > "$BATS_TEST_TMPDIR/bin/agent-queue"
  AQ_RC=143 run bash "$HOOK" <<<"$(payload "$HOME/plans/p.md")"
  assert_success
  assert_output --partial 'the hook was stopped during the add (exit 143)'
  AQ_RC=0 run bash "$HOOK" <<<"$(payload "$HOME/plans/p.md")"
  assert_success
  run jq -c 'select(.outcome != "started") | [.outcome, .open, .rc]' "$HOME/.agent/plans/approved-chains.jsonl"
  assert_output $'["interrupted",2,143]\n["filed",2,0]'
}

# ar-12400: an `epic: new` filed in the approval's own call queues its chain in that call, keeping no phase; one sent
# to the outbox reaches the add too, which holds it and logs held; a refused one queues nothing.
epic_chain() {
  chaining "$HUMAN"
  proposing "$1" "$2"
  printf '# P\n\nepic: new epic(ui): a lobby\n\n## Reviewed\n\n- Overlap: ag-1 and ag-2 are other work.\n- Standards: none\n\n## Phases\n\n- [ ] P1 one\n- [ ] P2 two\n' > "$HOME/plans/p.md"
}

@test "an epic: new filed in the same call queues its chain at once, keeping no phase" {
  epic_chain 0 '- [ ] epic(ui): a lobby #plan/p <!-- id:ag-9 -->'
  run bash "$HOOK" <<<"$(payload "$HOME/plans/p.md")"
  assert_success
  assert_output --partial 'filed as ag-9'
  assert_output --partial 'is in the queue'
  refute_output --partial 'running under this session'
  run grep '^agent-queue' "$CALLS"
  assert_output "agent-queue add --plan $HOME/plans/p.md --project agame --from auto:plans"
  run jq -c 'select(.outcome != "started") | [.outcome, .open]' "$HOME/.agent/plans/approved-chains.jsonl"
  assert_output '["filed",2]'
}

@test "an epic: new sent to the outbox reaches the add, which holds the chain and logs held" {
  epic_chain 4 'inboxed: - [ ] #p:agame #from/x epic(ui): a lobby #plan/p'
  export AQ_RC=5 AQ_OUT='held: epic waits'
  run bash "$HOOK" <<<"$(payload "$HOME/plans/p.md")"
  assert_success
  assert_output --partial 'went to the outbox'
  run grep -c '^agent-queue add --plan' "$CALLS"
  assert_output 1
  run jq -c 'select(.outcome != "started") | [.outcome, .open, .rc]' "$HOME/.agent/plans/approved-chains.jsonl"
  assert_output '["held",2,5]'
}

@test "a refused epic: new queues no chain" {
  epic_chain 1 'epic(views) names no system of agame'
  run bash "$HOOK" <<<"$(payload "$HOME/plans/p.md")"
  assert_success
  assert_output --partial 'was not filed'
  run grep -c '^agent-queue' "$CALLS"
  assert_output 0
}

# ar-10828: the add succeeds while a locked sprint's row stays unraised, and only the human can raise it.
@test "a chain whose urgent row only the human can raise says so though the add succeeded" {
  chaining "$HUMAN"
  printf '# P\n\n## Phases\n\n- [ ] P1 one (urgent)\n- [ ] P2 two\n' > "$HOME/plans/p.md"
  printf '#!/usr/bin/env bash\necho "agent-queue: row agame:ag-3 (p-p1) is not raised to #urgent, so a patch cut skips it" >&2\n' > "$BATS_TEST_TMPDIR/bin/agent-queue"
  run bash "$HOOK" <<<"$(payload "$HOME/plans/p.md")"
  assert_success
  assert_output --partial 'row agame:ag-3 (p-p1) is not raised to #urgent'
  assert_output --partial 'is in the queue'
}

# ar-10006: an unknown epic verdict skips file_chain, so it must still log a chain_note and tell the session the chain was not queued.
@test "an epic: new chain with an unknown verdict logs a chain_note and tells the session the chain was not queued" {
  chaining "$HUMAN"
  proposing 0 'unused'
  printf '# P\n\nepic: new epic(ui): a lobby\n\n## Reviewed\n\n- Overlap: ag-1 and ag-2 are other work.\n- Standards: none\n\n## Phases\n\n- [ ] P1 one\n- [ ] P2 two\n' > "$HOME/plans/p.md"
  printf '#!/usr/bin/env bash\necho "agent-queue $*" >> "$CALLS"\n' > "$BATS_TEST_TMPDIR/bin/agent-queue"
  LOG_FAIL='notes: index locked' run bash "$HOOK" <<<"$(payload "$HOME/plans/p.md")"
  assert_success
  assert_output --partial 'could not read whether it already was'
  assert_output --partial 'was not queued'
  assert_output --partial "add --plan $HOME/plans/p.md --project agame --from auto:plans"
  run grep -c 'ptask\|agent-queue' "$CALLS"
  assert_output 0
  run jq -c '[.outcome, .open, .project, .session]' "$HOME/.agent/plans/approved-chains.jsonl"
  assert_output '["epic unknown",2,"agame","s-1"]'
}

#!/usr/bin/env bats
# agentctl-docs-cleanup queues its pass where the queue lets it start (high, tagged cleanup), and a
# pass that sat queued past STARVED_DAYS (agentctl-docs-cleanup) is a failure, not another quiet NOOP night.
# A pass the add filed as a board row (exit 5, agent-queue/docs/admission.md "Admission"), or sent to the outbox and never filed or started, left that long is starved the same way. agent-queue, notes and skill-drift are stubs; the stub queue records what it was asked to add.
# Each drifted area is its own pass, add and row line (ar-5138): the stub baseline drifts in docs alone unless SKILLS_JSON adds a skills finding.

setup() {
  load '../vendor/bats-support/load'
  load '../vendor/bats-assert/load'
  load '../helpers/sandbox'
  export HOME="$BATS_TEST_TMPDIR/home"
  BIN="$HOME/.local/bin"
  export PATH="$BIN:$PATH" # the runner unit declares ~/.local/bin on PATH; the script no longer does
  mkdir -p "$BIN" "$HOME/.local/lib" "$HOME/.agent/lessons"
  # The runner is the fleet crate's front, which finds the tools beside it from its checkout: the copy
  # sits where a build puts it and its .local/bin link where the checkout has it, beside the stubs.
  mkdir -p "$HOME/.local/src/target/release"
  sandbox_share_built "$BATS_TEST_DIRNAME/../../.local/bin/agentctl-docs-cleanup" "$HOME/.local/src/target/release/agentctl-docs-cleanup"
  ln -s ../src/target/release/agentctl-docs-cleanup "$BIN/agentctl-docs-cleanup"
  sandbox_share_built "$BATS_TEST_DIRNAME/../../.local/bin/lessons" "$BIN/lessons"
  cp "$BATS_TEST_DIRNAME/../../.local/bin/docs-renamed-paths" "$BIN/"
  # The lessons copy resolves its store through the repo's helper (agent-store.sh), linked where it looks.
  ln -s "$BATS_TEST_DIRNAME/../../.local/lib/agent-store.sh" "$HOME/.local/lib/agent-store.sh"
  # shape-grow --stock is a stub: STOCK_OUT is its answer, STOCK_RC its exit; it records its arguments.
  printf '#!/usr/bin/env bash\nprintf "%%s\\n" "$*" > "$HOME/stock.args"\n[ -z "${STOCK_OUT-}" ] || printf "%%s\\n" "$STOCK_OUT"\nexit "${STOCK_RC:-0}"\n' > "$BIN/shape-grow"
  printf '#!/usr/bin/env bash\necho docs-cleanup\n' > "$BIN/agentctl"
  cat > "$BIN/agent-queue" <<'STUB'
#!/usr/bin/env bash
case "$1" in
  show) if [ "$2" = docs-cleanup-pass ]; then echo "${LEGACY_JSON:-{\}}"; else echo "${ITEM_JSON:-{\}}"; fi ;;
  add) printf '%s\n' "$@" >> "$ADD_LOG"
       printf '%s\t%s\n' "$7" "${13}" >> "$ADD_LOG.tsv" # its slug and task
       rc="${ADD_RC:-0}"; case "$7" in *-skills) rc="${ADD_RC_SKILLS:-$rc}" ;; esac # ADD_RC_SKILLS: the skills area's own code
       if [ "$rc" = 6 ]; then # notes' refusal: a paused board unless GATE_REFUSAL says the gate
         echo "agent-queue: no story row filed on agent-runtime: ${GATE_REFUSAL:-agent-runtime is paused for intake (#intake/paused on its project page)}" >&2
       fi
       if [ "$rc" = 5 ]; then
         n=$(cat "$ROW_SEQ" 2>/dev/null || echo 9); echo $((n + 1)) > "$ROW_SEQ"
         echo "agent-queue: only the board fills the queue: an agent or a script files a board row and dispatch pulls it (agent-queue/docs/admission.md \"Admission\")" >&2
         if [ -n "${INBOXED:-}" ]; then echo "inboxed $7 -> inbox"; elif [ -z "${NOHELD:-}" ]; then echo "held $7 -> agent-runtime:${ROW_ID:-ar-$n}"; fi
       fi
       exit "$rc" ;;
esac
STUB
  cat > "$BIN/notes" <<'STUB'
#!/usr/bin/env bash
case "$1 $2" in
  "board --json") cat "$HOME/board.json" ;;
  "knowledge lint") echo '{"total":0}' ;;
esac
STUB
  printf '#!/usr/bin/env bash\n' > "$BIN/knowledge-retired"
  cat > "$BIN/skill-drift" <<'STUB'
#!/usr/bin/env bash
case "$1" in
  --json) if [ -n "${SKILLS_JSON:-}" ]; then echo "$SKILLS_JSON"; else echo '{"findings":[]}'; fi ;;
  --docs) echo '{"drift":3}' ;;
  --dups) echo '{"pairs":0}' ;;
esac
STUB
  chmod +x "$BIN"/*
  # The outcome goes where agentctl reads it, and agent-queue, a tool of the same crate, is called through its stub.
  export AGENTCTL_STATE_DIR="$BATS_TEST_TMPDIR/state" FLEET_TOOL_STUBS="$BIN"
  export AGENTCTL_INBOX="$BATS_TEST_TMPDIR/inbox" DOCS_CLEANUP_LESSONS="$HOME/.agent/lessons" ADD_LOG="$BATS_TEST_TMPDIR/add.log" ROW_SEQ="$BATS_TEST_TMPDIR/row.seq"
}

@test "a pass queued 3 days ago and never started is a failure" {
  ITEM_JSON="{\"state\":\"queued\",\"queued\":\"$(date -u -d '3 days ago' +%FT%TZ)\"}" run "$BIN/agentctl-docs-cleanup"
  assert_failure 1
  assert_output --partial 'starved: queued since'
}

@test "negative control: a pass queued an hour ago is still open, not starved" {
  ITEM_JSON="{\"state\":\"queued\",\"queued\":\"$(date -u -d '1 hour ago' +%FT%TZ)\"}" run "$BIN/agentctl-docs-cleanup"
  assert_success
  assert_output --partial 'still queued, not queuing another'
}

@test "a running pass is never starved, however old its queued time" {
  ITEM_JSON="{\"state\":\"running\",\"queued\":\"$(date -u -d '9 days ago' +%FT%TZ)\"}" run "$BIN/agentctl-docs-cleanup"
  assert_success
  assert_output --partial 'still running'
}

@test "the pass is queued at high, tagged cleanup" {
  run "$BIN/agentctl-docs-cleanup"
  assert_success
  run cat "$ADD_LOG"
  assert_line --index 0 add
  assert_line --index 8 --  '--priority'
  assert_line --index 9 high
  assert_line --index 10 -- '--tags'
  assert_line --index 11 cleanup
}

@test "a queued pass with no readable queued time is a failure, not a fresh pass" {
  ITEM_JSON='{"state":"queued","queued":""}' run "$BIN/agentctl-docs-cleanup"
  assert_failure 1
  assert_output --partial 'no readable queued time'
}

@test "a pass held by another hold (after, focus) is the queue's choice, not starved" {
  ITEM_JSON="{\"state\":\"queued\",\"hold\":\"after other-slug\",\"queued\":\"$(date -u -d '5 days ago' +%FT%TZ)\"}" run "$BIN/agentctl-docs-cleanup"
  assert_success
  assert_output --partial 'still queued'
}

@test "a queued pass nothing holds still starves" {
  ITEM_JSON="{\"state\":\"queued\",\"queued\":\"$(date -u -d '3 days ago' +%FT%TZ)\"}" run "$BIN/agentctl-docs-cleanup"
  assert_failure 1
  assert_output --partial 'starved: queued since'
}

@test "a board-only add files the pass as a board row, which is the open pass until the board drops it (P1, #2419)" {
  printf '{"rows":[{"project":"agent-runtime","id":"ar-9","state":"open"}]}\n' > "$HOME/board.json"
  ADD_RC=5 run "$BIN/agentctl-docs-cleanup"
  assert_success
  run cut -f1,2 "$AGENTCTL_INBOX/row"
  assert_output "$(printf 'agent-runtime\tar-9')"
  rm "$ADD_LOG"
  ADD_RC=5 run "$BIN/agentctl-docs-cleanup"
  assert_success
  assert_output --partial 'is board row ar-9 on agent-runtime, open, not filing another'
  assert [ ! -e "$ADD_LOG" ]
  printf '{"rows":[{"project":"agent-runtime","id":"ar-9","state":"doing"}]}\n' > "$HOME/board.json"
  printf 'agent-runtime\tar-9\t%s\n' "$(date -d '9 days ago' +%s)" > "$AGENTCTL_INBOX/row"
  run "$BIN/agentctl-docs-cleanup"
  assert_success
  assert_output --partial 'ar-9 on agent-runtime, doing'
}

@test "a board row left unstarted past the limit is starved; one the board dropped files the next pass" {
  printf '{"rows":[{"project":"agent-runtime","id":"ar-9","state":"open"}]}\n' > "$HOME/board.json"
  mkdir -p "$AGENTCTL_INBOX"
  printf 'agent-runtime\tar-9\t%s\n' "$(date -d '3 days ago' +%s)" > "$AGENTCTL_INBOX/row"
  run "$BIN/agentctl-docs-cleanup"
  assert_failure 1
  assert_output --partial 'starved: board row ar-9 on agent-runtime filed'
  printf '{"rows":[]}\n' > "$HOME/board.json"
  ADD_RC=5 ROW_ID=ar-10 run "$BIN/agentctl-docs-cleanup"
  assert_success
  assert [ -e "$ADD_LOG" ]
  run cut -f2 "$AGENTCTL_INBOX/row"
  assert_output ar-10
}

@test "two drifted areas file two passes, each naming its one area, under two slugs and two row lines (ar-5138)" {
  SKILLS_JSON='{"findings":[{"type":"NOCMD"}]}' ADD_RC=5 run "$BIN/agentctl-docs-cleanup"
  assert_success
  run cut -f1 "$ADD_LOG.tsv"
  assert_output "$(printf 'docs-cleanup-pass-skills\ndocs-cleanup-pass-docs')"
  run cut -f2 "$ADD_LOG.tsv"
  assert_line --index 0 --partial "Docs-cleanup area skills: run the"
  assert_line --index 0 --partial ': skills 1. '
  refute_line --index 0 --partial 'global docs'
  assert_line --index 1 --partial "Docs-cleanup area docs: run the"
  assert_line --index 1 --partial ': global docs 3. '
  refute_line --index 1 --partial 'skills 1'
  run grep -c -- '--repeat' "$ADD_LOG"
  assert_output 2
  run cut -f1,2,4 "$AGENTCTL_INBOX/row"
  assert_output "$(printf 'agent-runtime\tar-9\tskills\nagent-runtime\tar-10\tdocs')"
}

@test "a second night re-files only the area whose row closed; the open one is left, and starved past the limit (ar-5138)" {
  SKILLS_JSON='{"findings":[{"type":"NOCMD"}]}' ADD_RC=5 run "$BIN/agentctl-docs-cleanup"
  assert_success
  rm "$ADD_LOG.tsv"
  # ar-9 (skills) is still open on the board; ar-10 (docs) closed
  printf '{"rows":[{"project":"agent-runtime","id":"ar-9","state":"open"}]}\n' > "$HOME/board.json"
  SKILLS_JSON='{"findings":[{"type":"NOCMD"}]}' ADD_RC=5 run "$BIN/agentctl-docs-cleanup"
  assert_success
  assert_output --partial 'pass docs-cleanup-pass-skills is board row ar-9 on agent-runtime, open, not filing another'
  run cut -f1 "$ADD_LOG.tsv"
  assert_output docs-cleanup-pass-docs
  run cut -f2,4 "$AGENTCTL_INBOX/row"
  assert_output "$(printf 'ar-9\tskills\nar-11\tdocs')"
  # Past the limit the open area is starved, and the closed one is still filed that night.
  rm "$ADD_LOG.tsv"
  sed -i "1s/^\(agent-runtime\tar-9\t\)[0-9]*/\1$(date -d '3 days ago' +%s)/" "$AGENTCTL_INBOX/row"
  SKILLS_JSON='{"findings":[{"type":"NOCMD"}]}' ADD_RC=5 run "$BIN/agentctl-docs-cleanup"
  assert_failure 1
  assert_output --partial 'pass docs-cleanup-pass-skills starved: board row ar-9 on agent-runtime filed'
  assert_output --partial '; also filed docs-cleanup-pass-docs as board row ar-12 on agent-runtime'
  run cut -f1 "$ADD_LOG.tsv"
  assert_output docs-cleanup-pass-docs
  run cut -f2,4 "$AGENTCTL_INBOX/row"
  assert_output "$(printf 'ar-9\tskills\nar-12\tdocs')"
}

@test "a pass still active under the bare slug from before the split holds every area that night (ar-5138)" {
  LEGACY_JSON='{"state":"running"}' SKILLS_JSON='{"findings":[{"type":"NOCMD"}]}' ADD_RC=5 run "$BIN/agentctl-docs-cleanup"
  assert_success
  assert_output --partial 'pass docs-cleanup-pass (every area) still running, not queuing another'
  [ ! -e "$ADD_LOG.tsv" ] || fail "an area was filed beside the old pass"
  # NEGATIVE CONTROL: once it is done the areas file as usual
  LEGACY_JSON='{"state":"done"}' SKILLS_JSON='{"findings":[{"type":"NOCMD"}]}' ADD_RC=5 run "$BIN/agentctl-docs-cleanup"
  assert_success
  run cut -f1 "$ADD_LOG.tsv"
  assert_output "$(printf 'docs-cleanup-pass-skills\ndocs-cleanup-pass-docs')"
}

@test "a pass the board's own intake refuses (exit 6, a pause) is a NOOP night that files again next night, not FAILED" {
  ADD_RC=6 run "$BIN/agentctl-docs-cleanup"
  assert_success
  assert_output --partial "docs-cleanup-pass-docs held by the board's intake, filed again next night"
  run cat "$AGENTCTL_STATE_DIR/docs-cleanup/last-outcome"
  assert_output NOOP
  [ ! -s "$AGENTCTL_INBOX/row" ] || fail "a held pass kept a row line"
  # the next night the board takes it: the same area files its row
  ADD_RC=5 run "$BIN/agentctl-docs-cleanup"
  assert_success
  run cat "$AGENTCTL_STATE_DIR/docs-cleanup/last-outcome"
  assert_output WORKED
}

@test "negative control: any other refusal of the add still fails the night" {
  ADD_RC=1 run "$BIN/agentctl-docs-cleanup"
  assert_failure 1
  assert_output --partial 'could not file pass docs-cleanup-pass-docs'
  run cat "$AGENTCTL_STATE_DIR/docs-cleanup/last-outcome"
  assert_output FAILED
}

@test "a board that holds the pass every night past the limit is a starved night, FAILED" {
  mkdir -p "$AGENTCTL_INBOX"; date -d '3 days ago' +%s > "$AGENTCTL_INBOX/held"
  ADD_RC=6 run "$BIN/agentctl-docs-cleanup"
  assert_failure 1
  assert_output --partial "held by the board's intake every night since"
  # a night the pass files clears the streak
  ADD_RC=5 run "$BIN/agentctl-docs-cleanup"
  assert_success
  [ ! -e "$AGENTCTL_INBOX/held" ] || fail "the held streak outlived a filed night"
}

@test "an intake gate refusal (exit 6 in the gate's words) is a NOOP night naming the gate, no held streak (ar-5131)" {
  GATE_REFUSAL="agent-runtime takes a session's row only as an evidenced fault at urgent or high (critical work), a plan phase or the person's ask" ADD_RC=6 run "$BIN/agentctl-docs-cleanup"
  assert_success
  assert_output --partial "docs-cleanup-pass-docs refused by the board's intake gate, not filed"
  run cat "$AGENTCTL_STATE_DIR/docs-cleanup/last-outcome"
  assert_output NOOP
  [ ! -s "$AGENTCTL_INBOX/row" ] || fail "a gated pass kept a row line"
  [ ! -e "$AGENTCTL_INBOX/held" ] || fail "a gate refusal started the held streak"
}

# P2 of the plan to remove the daily cap: no reader of the cap's words is left, so any exit 6 not in the
# gate's words is the board's own refusal, held and filed again.
@test "an exit 6 in any words but the gate's is held, never read for the cap" {
  GATE_REFUSAL='agent-runtime has no room for a new agent row' ADD_RC=6 run "$BIN/agentctl-docs-cleanup"
  assert_success
  assert_output --partial "docs-cleanup-pass-docs held by the board's intake, filed again next night"
  refute_output --partial "refused by the board's intake gate"
}

@test "one area filed and one gate-refused is a WORKED night naming both" {
  SKILLS_JSON='{"findings":[{"type":"NOCMD"}]}' GATE_REFUSAL="agent-runtime takes a session's row only as an evidenced fault" ADD_RC=5 ADD_RC_SKILLS=6 run "$BIN/agentctl-docs-cleanup"
  assert_success
  assert_output --partial "docs-cleanup-pass-skills refused by the board's intake gate, not filed"
  run cat "$AGENTCTL_STATE_DIR/docs-cleanup/last-outcome"
  assert_output WORKED
}

@test "one area filed and one held by the board is a WORKED night naming both" {
  SKILLS_JSON='{"findings":[{"type":"NOCMD"}]}' ADD_RC=5 ADD_RC_SKILLS=6 run "$BIN/agentctl-docs-cleanup"
  assert_success
  assert_output --partial "docs-cleanup-pass-skills held by the board's intake"
  run cat "$AGENTCTL_STATE_DIR/docs-cleanup/last-outcome"
  assert_output WORKED
  run cut -f4 "$AGENTCTL_INBOX/row"
  assert_output docs
}

@test "a pass the outbox takes (exit 5, inboxed line, no row id) is a filed night whose row line names its slug, open until it starts (ar-13028)" {
  INBOXED=1 ADD_RC=5 run "$BIN/agentctl-docs-cleanup"
  assert_success
  run cat "$AGENTCTL_STATE_DIR/docs-cleanup/last-outcome"
  assert_output WORKED
  run cut -f1,2,4 "$AGENTCTL_INBOX/row"
  assert_output "$(printf 'outbox\tdocs-cleanup-pass-docs\tdocs')"
  # The next night it still waits unfiled: open, no second add, not FAILED.
  printf '{"rows":[],"done":[],"inbox":{"lines":[{"text":"feat(agent-runtime): Docs-cleanup area docs: run the skill"}]}}\n' > "$HOME/board.json"
  rm "$ADD_LOG"
  INBOXED=1 ADD_RC=5 run "$BIN/agentctl-docs-cleanup"
  assert_success
  assert_output --partial 'pass docs-cleanup-pass-docs sent to the outbox'
  assert [ ! -e "$ADD_LOG" ]
  run cat "$AGENTCTL_STATE_DIR/docs-cleanup/last-outcome"
  assert_output NOOP
  # Past the limit and still unfiled, the night is FAILED.
  sed -i "1s/^\(outbox\tdocs-cleanup-pass-docs\t\)[0-9]*/\1$(date -d '3 days ago' +%s)/" "$AGENTCTL_INBOX/row"
  INBOXED=1 ADD_RC=5 run "$BIN/agentctl-docs-cleanup"
  assert_failure 1
  assert_output --partial 'pass docs-cleanup-pass-docs starved: sent to the outbox'
  # Triage dropped the line (found nowhere): the night sends it again, counted from its first night.
  printf '{"rows":[],"done":[]}\n' > "$HOME/board.json"
  INBOXED=1 ADD_RC=5 run "$BIN/agentctl-docs-cleanup"
  assert_failure 1
  assert_output --partial 'pass docs-cleanup-pass-docs sent to the outbox every night since'
  assert [ -e "$ADD_LOG" ]
}

@test "negative control: an outboxed pass found nowhere is sent again, and before the limit the night is WORKED (ar-13028)" {
  mkdir -p "$AGENTCTL_INBOX"
  printf 'outbox\tdocs-cleanup-pass-docs\t%s\tdocs\n' "$(date -d '1 hour ago' +%s)" > "$AGENTCTL_INBOX/row"
  printf '{"rows":[],"done":[]}\n' > "$HOME/board.json"
  INBOXED=1 ADD_RC=5 run "$BIN/agentctl-docs-cleanup"
  assert_success
  run cat "$AGENTCTL_STATE_DIR/docs-cleanup/last-outcome"
  assert_output WORKED
  run cut -f1,2,4 "$AGENTCTL_INBOX/row"
  assert_output "$(printf 'outbox\tdocs-cleanup-pass-docs\tdocs')"
}

@test "an outboxed pass follows the board row triage filed for it: open starves, doing is open, a closed one files again (ar-13028)" {
  mkdir -p "$AGENTCTL_INBOX"
  printf 'outbox\tdocs-cleanup-pass-docs\t%s\tdocs\n' "$(date -d '3 days ago' +%s)" > "$AGENTCTL_INBOX/row"
  printf '{"rows":[{"project":"agent-runtime","id":"ar-7","state":"doing","text":"feat(agent-runtime): Docs-cleanup area docs: run the skill"}]}\n' > "$HOME/board.json"
  run "$BIN/agentctl-docs-cleanup"
  assert_success
  assert_output --partial 'is board row ar-7 on agent-runtime, doing'
  run cut -f1,2,4 "$AGENTCTL_INBOX/row"
  assert_output "$(printf 'agent-runtime\tar-7\tdocs')"
  printf '{"rows":[],"done":[{"project":"agent-runtime","id":"ar-7","state":"done","text":"Docs-cleanup area docs: run the skill","closed":"%s"}]}\n' "$(date +%F)" > "$HOME/board.json"
  printf 'outbox\tdocs-cleanup-pass-docs\t%s\tdocs\n' "$(date -d '3 days ago' +%s)" > "$AGENTCTL_INBOX/row"
  ADD_RC=5 ROW_ID=ar-20 run "$BIN/agentctl-docs-cleanup"
  assert_success
  assert [ -e "$ADD_LOG" ]
  run cut -f2 "$AGENTCTL_INBOX/row"
  assert_output ar-20
}

@test "negative control: exit 5 with neither a held line nor an inboxed line still fails the night" {
  NOHELD=1 ADD_RC=5 run "$BIN/agentctl-docs-cleanup"
  assert_failure 1
  assert_output --partial 'printed no held line'
}

#!/usr/bin/env bats
# notes inbox-triage, answers and session lines: --answer, inbox and session lines, improvement verdicts, the priority rubric and epic proposals.
# One of the tests/integ/inbox_triage/*.bats files, split so CI shards can spread them; the fixtures and setup they share are in common.bash beside it.

load 'common'

# answer_call <k> <json line>...: what the model replies to its k-th call only.
answer_call() { local k="$1"; shift; { echo INBOX-TRIAGE-START; printf '%s\n' "$@"; echo INBOX-TRIAGE-END; } >"$NOTES_FIXTURE/model.out.$k"; }

# ask_about <words>: the id of the ask whose question holds <words>.
ask_about() { basename "$(grep -l "^question: .*$1" "$HOME"/.agent/asks/*/*.md)" .md; }

# An epic proposal: an unattended writer's `epic(` add reaches the outbox as a session line
# (`notes ptask add` exits 4), and triage alone decides it, through epic_new and the CLI's checks.
# propose <epic text>: the add a queue item makes, so the outbox line is the writer's own.
propose() {
  run env AGENT_QUEUE_ITEM=fix-x AGENT_CALLER_FAKE='{"kind":"session","item":"fix-x"}' CLAUDE_CODE_SESSION_ID= AGENTCTL_NAME= notes ptask scratch add -- "$1"
  assert_failure 4
}

@test "outbox: the answer moves the asked line to its project, and the next sweep files it" {
  ask_setup
  sheet '' ''
  outbox '- [ ] the menu flickers after a match\n'
  answer '{"n": 1, "action": "ask", "projects": ["other", "scratch"], "why": "a menu is in both"}'
  run "$TRIAGE"
  assert_success
  id="$(basename "$(the_ask)" .md)"
  run agent-ask answer "$id" scratch
  assert_success
  run "$TRIAGE" --answer "$id"
  assert_success
  grep -q 'the menu flickers after a match' "$HOME/.notes/outbox.md" && fail "the line is still in the outbox"
  grep -q 'the menu flickers after a match' <<<"$(inbox)" || fail "not in scratch's inbox: $(cat "$SHEET")"
  answer '{"n": 1, "action": "file", "rows": ["fix(ui): the menu flickers after a match #size/s"]}'
  run "$TRIAGE"
  assert_success
  grep -qx '1. \[scratch\] the menu flickers after a match' "$NOTES_FIXTURE/prompt.txt" || fail "$(cat "$NOTES_FIXTURE/prompt.txt")"
  grep -q 'fix(ui): the menu flickers after a match' <<<"$(tasks)" || fail "$(cat "$SHEET")"
}

@test "outbox: a drop answer takes the asked line out and files nothing; an answer naming no project leaves it" {
  ask_setup
  sheet '' ''
  outbox '- [ ] the menu flickers after a match\n- [ ] a note about lunch\n'
  answer '{"n": 1, "action": "ask", "projects": ["other", "scratch"], "why": "a menu is in both"}' \
    '{"n": 2, "action": "ask", "projects": ["scratch"], "why": "a guess"}'
  run "$TRIAGE"
  assert_success
  assert_output --partial 'asked you 2'
  menu="$(ask_about 'menu flickers')" lunch="$(ask_about lunch)"
  agent-ask answer "$menu" drop
  run "$TRIAGE" --answer "$menu"
  assert_success
  grep -q 'menu flickers' <<<"$(notes outbox list)" && fail "a dropped line stayed"
  grep -q 'not-work, ask .*menu flickers' <<<"$(notes outbox dropped)" || fail "not under ## Dropped with its why"
  jq -e 'select(.action == "dropped" and .text == "the menu flickers after a match")' "$HOME/.local/state/notes/ingest.jsonl" >/dev/null || fail "no dropped record"
  agent-ask answer "$lunch" nowhere
  run "$TRIAGE" --answer "$lunch"
  assert_success
  grep -q 'a note about lunch' "$HOME/.notes/outbox.md" || fail "a line with no project left the outbox"
  jq -e 'select(.action == "left" and (.why | test("names no project")))' "$HOME/.local/state/notes/ingest.jsonl" >/dev/null || fail "not left with why"
  [ "$(grep -c 'id:' "$SHEET" "$PROJ/other/README.md" | awk -F: '{s += $2} END {print s}')" = 0 ] || fail "a row was filed"
}

@test "outbox: a line with a clear project asks nothing, and a project's inbox line never asks (negative control)" {
  ask_setup
  sheet '- the gun sound is off\n' ''
  outbox '- [ ] other needs a brand kit\n'
  answer '{"n": 1, "action": "file", "rows": ["feat(brand): a brand kit #size/l"], "project": "other"}' \
    '{"n": 2, "action": "ask", "projects": ["other"], "why": "unsure"}'
  run "$TRIAGE"
  assert_success
  assert_output --partial 'asked you 0'
  [ -z "$(the_ask 2>/dev/null)" ] || fail "an ask was posted: $(the_ask)"
  grep -q 'the gun sound is off' <<<"$(inbox)" || fail "the inbox line moved"
}

@test "outbox: over the per-sweep cap a line is held unrecorded, and the next sweep asks it" {
  ask_setup
  sheet '' ''
  outbox '- [ ] one thing\n- [ ] two thing\n'
  answer '{"n": 1, "action": "ask", "projects": ["other"], "why": "w"}' '{"n": 2, "action": "ask", "projects": ["scratch"], "why": "w"}'
  INBOX_ASK_PROJECT_MAX=1 run "$TRIAGE"
  assert_success
  assert_output --partial 'asked you 1'
  [ "$(the_ask | wc -l)" = 1 ] || fail "asks: $(the_ask)"
  [ "$(grep -c '"text":"two thing"' "$HOME/.local/state/notes/ingest.jsonl")" = 0 ] || fail "the held line was recorded: $(cat "$HOME/.local/state/notes/ingest.jsonl")"
  answer '{"n": 1, "action": "ask", "projects": ["scratch"], "why": "w"}'
  INBOX_ASK_PROJECT_MAX=1 run "$TRIAGE"
  assert_success
  grep -qx '1. \[outbox\] two thing' "$NOTES_FIXTURE/prompt.txt" || fail "$(cat "$NOTES_FIXTURE/prompt.txt")"
  [ "$(the_ask | wc -l)" = 2 ] || fail "asks: $(the_ask)"
}

@test "outbox: --answer reads a project through punctuation and case, moves nothing under --dry-run, and needs an id" {
  ask_setup
  sheet '' ''
  outbox '- [ ] the menu flickers after a match\n'
  answer '{"n": 1, "action": "ask", "projects": ["other", "scratch"], "why": "w"}'
  run "$TRIAGE"
  id="$(basename "$(the_ask)" .md)"
  run "$TRIAGE" --dry-run --answer "$id"
  assert_failure
  assert_output --partial 'no answer yet'
  agent-ask answer "$id" 'Scratch, the menu one'
  run "$TRIAGE" --dry-run --answer "$id"
  assert_success
  assert_output --partial 'would move [outbox -> scratch]'
  grep -q 'menu flickers' "$HOME/.notes/outbox.md" || fail "a dry run moved the line"
  run "$TRIAGE" --answer
  assert_failure 2
  run "$TRIAGE" --answer "$id"
  assert_success
  grep -q 'the menu flickers after a match' <<<"$(inbox)" || fail "$(cat "$SHEET")"
}

# A session's follow-up (`#from/<writer>`) is never filed with no model: the model sees the open
# rows closest to it, a repeat joins its twin, a skip leaves the line, and a row is not #requested.
@test "session line: a typed one goes to the model with its closest rows, joins its twin as a dup, and is not #requested" {
  sheet '- [ ] fix(ui): the pause menu flickers on resume #agent #from/ab12cd34\n' '- [ ] fix(ui): the pause menu flickers when resuming <!-- id:sc-4 -->\n- [ ] fix(audio): the volume slider is stuck <!-- id:sc-5 -->\n'
  answer '{"n": 1, "action": "dup", "id": "sc-4", "why": "same flicker"}'
  run "$TRIAGE"
  assert_success
  assert_output --partial 'filed 1'
  [ -s "$NOTES_FIXTURE/model.log" ] || fail "a typed session line took the no-model path"
  grep -qE '^1	sc-4	[0-9]+	human	fix\(ui\): the pause menu flickers when resuming' "$NOTES_FIXTURE/prompt.txt" || fail "$(cat "$NOTES_FIXTURE/prompt.txt")"
  grep -q 'Closest open rows to each inbox line' "$NOTES_FIXTURE/prompt.txt"
  grep -qF 'adds a refusal, a gate or a human route' "$NOTES_FIXTURE/prompt.txt" || fail "the session rule lost the gate question"
  run grep -c 'volume slider' "$NOTES_FIXTURE/prompt.txt"
  assert_output 0   # the unrelated row is not in the model's view
  run inbox
  refute_output --partial 'flickers'
  grep -q '  was: fix(ui): the pause menu flickers on resume #agent #from/ab12cd34' "$SHEET" || fail "$(cat "$SHEET")"
  [ "$(grep -c 'pause menu' "$SHEET")" = 2 ] || fail "a row was filed: $(cat "$SHEET")"
}

# The person's own inbox line is shown its closest rows too, never its project's whole board,
# which on a large board costs more than the sweep's day budget.
@test "inbox line: an untyped one is shown its closest rows, not every open row of its project" {
  sheet '- the pause menu flickers on resume\n' '- [ ] fix(ui): the pause menu flickers when resuming <!-- id:sc-4 -->\n- [ ] fix(audio): the volume slider is stuck <!-- id:sc-5 -->\n'
  answer '{"n": 1, "action": "dup", "id": "sc-4", "why": "same flicker"}'
  run "$TRIAGE"
  assert_success
  grep -qE '^1	sc-4	[0-9]+	human	fix\(ui\): the pause menu flickers when resuming' "$NOTES_FIXTURE/prompt.txt" || fail "$(cat "$NOTES_FIXTURE/prompt.txt")"
  run grep -c 'volume slider' "$NOTES_FIXTURE/prompt.txt"
  assert_output 0   # the unrelated row is not in the model's view
  refute grep -q 'A line tagged #from/<writer>' "$NOTES_FIXTURE/prompt.txt"   # the session rule stays off for the person's line
  refute grep -qF 'adds a refusal, a gate or a human route' "$NOTES_FIXTURE/prompt.txt"   # so does its gate question
  grep -q '  was: the pause menu flickers on resume' "$SHEET" || fail "$(cat "$SHEET")"
}

@test "inbox line: beside an outbox line, the outbox still lists the newest rows and the inbox line its closest" {
  sheet '- the pause menu flickers on resume\n' '- [ ] fix(ui): the pause menu flickers when resuming <!-- id:sc-4 -->\n- [ ] fix(audio): the volume slider is stuck <!-- id:sc-5 -->\n'
  outbox '- [ ] add a credits screen\n'
  answer '{"n": 1, "action": "skip", "why": "no project named"}' '{"n": 2, "action": "dup", "id": "sc-4", "why": "same flicker"}'
  run "$TRIAGE"
  assert_success
  grep -qx 'sc-5	scratch	human	fix(audio): the volume slider is stuck' "$NOTES_FIXTURE/prompt.txt" || fail "the outbox line lost the newest rows: $(cat "$NOTES_FIXTURE/prompt.txt")"
  grep -qE '^[0-9]+	sc-4	[0-9]+	human	fix\(ui\): the pause menu flickers when resuming' "$NOTES_FIXTURE/prompt.txt" || fail "$(cat "$NOTES_FIXTURE/prompt.txt")"
}

# The route call shows the model the closest rows, but the row it writes is checked by the writer: `ptask file --as`
# runs the twin check `ptask add` runs, so a reworded repeat joins the open row whatever the model said (ar-4182, ar-4992).
@test "a row the model words afresh that twins an open row joins it as a dup and files nothing; a different row beside it still files" {
  sheet '- the pause menu flickers on resume\n- the gun sound is off\n- the pause menu still flickers on resume\n' '- [ ] fix(ui): the pause menu flickers when resuming <!-- id:sc-4 -->\n'
  answer '{"n": 1, "action": "file", "rows": ["fix(ui): the pause menu flickers when resuming #high #size/s"]}' \
    '{"n": 2, "action": "file", "rows": ["fix(audio): the gun sound plays late #high #size/s"]}' \
    '{"n": 3, "action": "dup", "line": 1}'
  run "$TRIAGE"
  assert_success
  grep -q '  was: the pause menu still flickers on resume' "$SHEET" || fail "a repeat of the joined line was left: $(cat "$SHEET")"
  refute_output --partial 'filed no row'
  [ -z "$(inbox | grep -v '^## ' | grep .)" ] || fail "a line stayed in the inbox: $(inbox)"
  [ "$(tasks | grep -c '<!-- id:')" = 2 ] || fail "the twin was filed as a second row: $(cat "$SHEET")"
  grep -q '  was: the pause menu flickers on resume' "$SHEET" || fail "$(cat "$SHEET")"
  grep -q 'gun sound plays late' "$SHEET" || fail "the different row was not filed: $(cat "$SHEET")"
  [ "$(jq -r 'select(.action == "dup") | .id' "$HOME/.local/state/notes/ingest.jsonl" | uniq -c | tr -s ' ')" = ' 2 sc-4' ] || fail "no dup record: $(cat "$HOME/.local/state/notes/ingest.jsonl")"
}

@test "session line: with no twin it files on the agent board without #requested, while a human line beside it still gets it" {
  sheet '- [ ] fix(ui): the pause menu flickers on resume #agent #from/ab12cd34\n- the gun sound is off\n' '- [ ] fix(audio): the volume slider is stuck <!-- id:sc-5 -->\n'
  answer '{"n": 1, "action": "file", "rows": ["fix(ui): the pause menu flickers on resume #high #why/runtime-fault #size/s"], "lane": "agent"}' \
    '{"n": 2, "action": "file", "rows": ["fix(audio): the gun sound plays late #high #size/s"], "lane": "agent"}'
  run "$TRIAGE"
  assert_success
  assert_output --partial 'filed 2'
  agent="$(agent_rows)"
  [ -n "$(grep -E 'pause menu flickers' "$agent" | grep -v '#requested')" ] || fail "a session row was stamped: $(cat "$agent")"
  grep -qE 'gun sound plays late .*#requested' "$agent" || fail "the human row lost its stamp: $(cat "$agent")"
  [ "$(jq -r 'select(.action == "filed" and (.text | test("#from/"))) | .want // "none"' "$HOME/.local/state/notes/ingest.jsonl")" = none ] || fail "a session filing named a channel"
}

@test "session line: a skip removes it with its reason as dropped; a human line the model skips stays (negative control)" {
  sheet '- [ ] chore(x): a note to self about nothing #from/ab12cd34\n- maybe the boss is too easy?\n' ''
  answer '{"n": 1, "action": "skip", "why": "asks for no work"}' '{"n": 2, "action": "skip"}'
  run "$TRIAGE"
  assert_success
  assert_output --partial 'dropped 1'
  run inbox
  refute_output --partial 'note to self'
  assert_output --partial 'maybe the boss is too easy?'
  run jq -r 'select(.action == "dropped") | .action + " | " + .why' "$HOME/.local/state/notes/ingest.jsonl"
  assert_line 'dropped | model: asks for no work'
  # a second sweep asks nothing: the dropped line is gone and the human one is recorded left
  run "$TRIAGE"
  assert_success
  [ "$(wc -l <"$NOTES_FIXTURE/model.log")" = 1 ] || fail "the model was asked again"
}

@test "session line: one in the outbox that the model skips leaves the outbox, recorded dropped" {
  sheet '' ''
  outbox '- [ ] chore(x): a note to self about nothing #from/ab12cd34\n- [ ] a human thought\n'
  answer '{"n": 1, "action": "skip", "why": "no work"}' '{"n": 2, "action": "skip"}'
  run "$TRIAGE"
  assert_success
  run notes outbox list
  refute_output --partial 'note to self'
  assert_output --partial 'a human thought'
  run notes outbox dropped
  assert_output --partial 'note to self'
  run jq -r 'select(.action == "dropped") | .from + " | " + .why' "$HOME/.local/state/notes/ingest.jsonl"
  assert_line 'outbox | model: no work'
}

@test "session line: --dry-run says what it would drop and file, and writes nothing" {
  sheet '- [ ] chore(x): a note to self about nothing #from/ab12cd34\n' ''
  answer '{"n": 1, "action": "skip", "why": "no work"}'
  cp "$SHEET" "$BATS_TEST_TMPDIR/before"
  run "$TRIAGE" --dry-run
  assert_success
  assert_output --partial 'would drop [scratch]'
  diff "$SHEET" "$BATS_TEST_TMPDIR/before" || fail "a dry run wrote"
}

@test "session line: a notes with no similar verb asks no model and leaves the line" {
  sheet '- [ ] fix(ui): the pause menu flickers #from/ab12cd34\n' ''
  answer '{"n": 1, "action": "skip"}'
  rm -f "$SANDBOX/bin/notes"
  printf '#!/usr/bin/env bash\n[ "$3" = similar ] && exit 2\n[ "$5" = similar ] && exit 2\nexec "%s" "$@"\n' "$NOTES_BIN" >"$SANDBOX/bin/notes"
  chmod +x "$SANDBOX/bin/notes"
  run "$TRIAGE"
  assert_failure
  assert_output --partial 'notes ptask similar failed'
  [ ! -e "$NOTES_FIXTURE/model.log" ] || fail "the model was asked with no candidates"
  run inbox
  assert_output --partial 'pause menu flickers'
}

@test "session line: an improvement verdict keeps it in improvements.md, files no row, and leaves ideas.md byte for byte" {
  printf '# scratch - ideas\n\nmine, by hand\n' >"$PROJ/scratch/ideas.md"
  cp "$PROJ/scratch/ideas.md" "$BATS_TEST_TMPDIR/ideas.before"
  sheet '- [ ] chore(ui): a nicer empty state for the lobby #agent #from/ab12cd34\n' ''
  outbox '- [ ] chore(x): could also colour the log lines #from/ab12cd34 #p:other\n'
  # the outbox line is numbered first, then the inbox's
  answer '{"n": 1, "action": "improvement", "project": "other", "why": "could also"}' \
    '{"n": 2, "action": "improvement", "project": "scratch", "why": "polish nobody asked for"}'
  run "$TRIAGE"
  assert_success
  assert_output --partial 'improvements 2'
  assert_output --partial 'filed 0'
  run inbox
  refute_output --partial 'empty state'
  run tasks
  refute_output --partial 'empty state'
  run dropped
  assert_output --partial 'a nicer empty state for the lobby #agent #from/ab12cd34 <!-- box:_ at:0 dropped: improvement: kept in scratch improvements.md'
  run grep -c 'could also' "$HOME/.notes/outbox.md"
  assert_output 0
  run cat "$PROJ/scratch/improvements.md"
  assert_output --partial '# scratch - improvements'
  assert_output --partial '- chore(ui): a nicer empty state for the lobby ('
  refute_output --partial '#from/'
  run cat "$PROJ/other/improvements.md"
  assert_output --partial '- chore(x): could also colour the log lines ('
  cmp "$PROJ/scratch/ideas.md" "$BATS_TEST_TMPDIR/ideas.before" || fail "ideas.md changed"
  [ ! -e "$PROJ/other/ideas.md" ] || fail "an ideas.md was made"
  run jq -r 'select(.action == "improvement") | .to + " | " + .why' "$HOME/.local/state/notes/ingest.jsonl"
  assert_line 'scratch | model: polish nobody asked for'
  assert_line 'other | model: could also'
  run jq -r 'select(.action == "dropped") | .from + " | " + .why' "$HOME/.local/state/notes/ingest.jsonl"
  assert_line 'scratch | improvement: kept in scratch improvements.md'
  grep -q 'improvements 2' "$HOME/.local/state/agentctl/inbox-triage/activity.log" || fail "no improvements count in the activity log"
}

@test "outbox: an idea verdict moves the person's note to self to its project's ideas.md word for word; a session line given one stays" {
  printf '# scratch - ideas\n\nmine, by hand\n' >"$PROJ/scratch/ideas.md"
  sheet '' ''
  outbox '- [ ] pauper to king, evil iron man #c1209\n- [ ] chore(x): could also colour the log lines #from/ab12cd34\n'
  answer '{"n": 1, "action": "idea", "project": "scratch", "why": "a note to self"}' \
    '{"n": 2, "action": "idea", "project": "other", "why": "a thought"}'
  run "$TRIAGE"
  assert_success
  assert_output --partial 'filed 0'
  run cat "$PROJ/scratch/ideas.md"
  assert_output "$(printf '# scratch - ideas\n\nmine, by hand\n- [ ] pauper to king, evil iron man #c1209')"
  grep -q 'pauper to king' "$HOME/.notes/outbox.md" && fail "the idea is still in the outbox"
  grep -q 'could also colour' "$HOME/.notes/outbox.md" || fail "a session line left the outbox on an idea verdict"
  [ ! -e "$PROJ/other/ideas.md" ] || fail "a session line reached an ideas.md"
  run jq -r 'select(.action == "dropped") | .why' "$HOME/.local/state/notes/ingest.jsonl"
  assert_line 'moved: scratch ideas.md'
}

@test "session line: the same line with a file verdict still files a row, and no improvements.md appears (negative control)" {
  sheet '- [ ] chore(ui): a nicer empty state for the lobby #agent #from/ab12cd34\n' ''
  answer '{"n": 1, "action": "file", "rows": ["chore(ui): a nicer empty state for the lobby #high #why/runtime-fault #size/s"], "lane": "agent"}'
  run "$TRIAGE"
  assert_success
  assert_output --partial 'filed 1'
  assert_output --partial 'improvements 0'
  [ ! -e "$PROJ/scratch/improvements.md" ] || fail "improvements.md was written"
  grep -q 'empty state' "$(agent_rows)" || fail "no row"
}

@test "session line: on a gated board a file verdict with no evidenced fault is kept as an improvement; a runtime-fault row and the person's line file" {
  sed -i '1i intake_gated = ["scratch"]' "$HOME/.config/notes/config.toml"
  sheet '- [ ] chore(ui): a nicer empty state for the lobby #agent #from/ab12cd34\n- [ ] fix(ui): the pause menu drops input on resume #agent #from/ab12cd34\n- the gun sound is off\n' ''
  answer '{"n": 1, "action": "file", "rows": ["chore(ui): a nicer empty state for the lobby #low #why/upkeep #size/s"], "lane": "agent"}' \
    '{"n": 2, "action": "file", "rows": ["fix(ui): the pause menu drops input on resume #high #why/runtime-fault #size/s"], "lane": "agent"}' \
    '{"n": 3, "action": "file", "rows": ["fix(audio): the gun sound plays late #high #size/s"], "lane": "agent"}'
  run "$TRIAGE"
  assert_success
  assert_output --partial 'filed 2'
  assert_output --partial 'improvements 1'
  assert_output --partial 'refused 0'
  agent="$(agent_rows)"
  grep -q 'empty state' "$agent" && fail "the gate let polish onto the board: $(cat "$agent")"
  grep -q 'drops input on resume' "$agent" || fail "the evidenced fault was not filed: $(cat "$agent")"
  grep -q 'gun sound plays late' "$agent" || fail "the person's line was gated: $(cat "$agent")"
  run inbox
  refute_output --partial 'empty state'
  run cat "$PROJ/scratch/improvements.md"
  assert_output --partial '- chore(ui): a nicer empty state for the lobby ('
  run jq -r 'select(.action == "improvement") | .why' "$HOME/.local/state/notes/ingest.jsonl"
  assert_output --partial 'intake gate'
}

# ar-11375, the 2026-12-20 sweep: home-config#2622 left a held After deploy step, triage kept it in
# improvements.md, and nobody read what the merge had cut.
@test "session line: a merged PR's after-deploy check is filed on a gated board, whether the model files it or calls it an improvement (ar-11375)" {
  sed -i '1i intake_gated = ["scratch"]' "$HOME/.config/notes/config.toml"
  sheet '- [ ] #agent #from/ar-10700 check(deploy): read rust jobs created_at to started_at over the #high #at/2099-12-21/2200 #needs/cluster #owner/agent\n  check(deploy): read rust jobs created_at to started_at over the 24 hours after the merge (left by o/home-config#2622)\n- [ ] #agent #from/ar-10701 check(deploy): the lobby page lists the new hosts #high #needs/cluster #owner/agent\n- [ ] #agent #from/ar-10703 check(deploy): the wall panel page, the tablet page and the phone page each list every new host once the rollout has finished on every node #high #at/2099-12-21/2200 #needs/cluster #owner/agent\n- [ ] #agent #from/ar-10702 chore(deploy): a nicer progress line #owner/agent\n' ''
  answer '{"n": 1, "action": "file", "rows": ["check(deploy): read rust jobs created_at to started_at over the 24 hours after the merge #low #why/upkeep #size/s"], "lane": "agent"}' \
    '{"n": 2, "action": "improvement", "project": "scratch", "why": "not critical", "goal": "the page lists the new hosts", "check": "the page is read"}' \
    '{"n": 3, "action": "improvement", "project": "scratch", "why": "not critical", "goal": "each page lists them", "check": "the pages are read"}' \
    '{"n": 4, "action": "improvement", "project": "scratch", "why": "polish"}'
  run "$TRIAGE"
  assert_success
  assert_output --partial 'filed 2'
  assert_output --partial 'left in the inbox for the planner: '   # line 3: a row cut at its length would lose its hold
  assert_output --partial 'improvements 1'
  agent="$(agent_rows)"
  grep -q 'check(deploy): read rust jobs created_at .*#at/2099-12-21/2200 #needs/cluster' "$agent" || fail "the held check is no row, or lost its hold or its machine: $(cat "$agent")"
  grep -q 'check(deploy): the lobby page lists the new hosts .*#needs/cluster' "$agent" || fail "the check called an improvement is no row: $(cat "$agent")"
  run inbox
  assert_output --partial 'finished on every node #high #at/2099-12-21/2200 #needs/cluster'
  run cat "$PROJ/scratch/improvements.md"
  refute_output --partial 'check(deploy)'
  assert_output --partial 'a nicer progress line'
}

# ar-10738: a line both the gate and improve refused was left in its Inbox, and no later sweep asked about it.
@test "session line: a line the intake gate and improve both refuse leaves the Inbox in the same sweep (ar-10738)" {
  sed -i '1i intake_gated = ["scratch"]' "$HOME/.config/notes/config.toml"
  sheet '- [ ] check(scratch): verify ab12cd34 (plan ~/.claude/plans/ab12cd34.md): poll the log #agent #from/ab12cd34\n' ''
  answer '{"n": 1, "action": "file", "rows": ["check(scratch): verify ab12cd34 #normal #why/fault #size/s"], "lane": "agent"}'
  assert_equal "$(inbox | grep -c 'verify ab12cd34')" 1
  run "$TRIAGE"
  assert_success
  run inbox
  refute_output --partial 'verify ab12cd34'
  run dropped
  assert_output --partial 'verify ab12cd34'
  assert_output --partial 'and notes improve refuses it too'
  [ ! -e "$PROJ/scratch/improvements.md" ] || fail "a plan pointer kept as an improvement"
}

# ar-9162, the 2026-12-11 22:02 sweep: ar-8824 (P2 of a plan) added its blocker from its item and
# returned behind #outbox/ar-8824; the model kept the line as an improvement, the gate read dead and
# P2 ran again 35 minutes later with the blocker unowned.
@test "blocker line: an improvement verdict on a line a row is gated on files it past the intake gate, and the row waits on it until it closes (ar-9162)" {
  ln -sf "$REPO_ROOT/.local/bin/agent-queue" "$SANDBOX/bin/agent-queue"   # regate_outbox and the gate check call it by name
  sed -i '1i intake_gated = ["scratch"]' "$HOME/.config/notes/config.toml"
  agent_board '- [ ] feat(x): P2 of the plan #size/s #outbox/ar-1 <!-- id:sc-5 -->\n'
  outbox '- [ ] #agent #from/ar-1 ci(ci): restart the proof chain the plan builds on #normal\n'
  answer '{"n": 1, "action": "improvement", "why": "nice to have", "goal": "the proof chain runs again", "check": "its last run is green"}'
  run "$TRIAGE"
  assert_success
  assert_output --partial 'filed 1'
  assert_output --partial 'improvements 0'
  [ ! -e "$PROJ/scratch/improvements.md" ] || fail "the blocker was kept: $(cat "$PROJ/scratch/improvements.md")"
  agent="$(agent_rows)"
  row="$(grep 'restart the proof chain' "$agent" | grep -v '^ ')" || fail "no row: $(cat "$agent")"
  [[ "$row" == *'#why/blocks-work'* && "$row" == *'#high'* ]] || fail "the row is not a blocker: $row"
  id="$(sed -n 's/.*<!-- id:\(sc-[0-9]*\).*/\1/p' <<<"$row")"
  [ -n "$id" ] || fail "no id: $row"
  gated="$(grep 'id:sc-5' "$agent")"
  [[ "$gated" == *"#after/$id"* ]] || fail "sc-5 does not wait on $id: $gated"
  [[ "$gated" != *'#outbox/ar-1'* ]] || fail "sc-5 kept its outbox gate: $gated"
  run jq -r 'select(.action == "filed") | .why' "$HOME/.local/state/notes/ingest.jsonl"
  assert_output --partial 'blocks row sc-5'
  # Dispatch starts sc-5 only once its gate is clear: pending while the blocker is open, clear once it closed done.
  run agent-queue gate --json "after/$id"
  assert_failure 3
  assert_output --partial '"state":"pending"'
  notes ptask scratch --owner agent done "$id" --proof "check:restarted"
  run agent-queue gate --json "after/$id"
  assert_success
}

# ask_line <status lines>: an outbox line gated on ask AbC12x=approve, CI work with no reason, which both
# the kind check and the evidence gate refuse, and the model's improvement verdict on it.
ask_line() {
  ln -sf "$REPO_ROOT/.local/bin/agent-queue" "$SANDBOX/bin/agent-queue"   # the gate check calls it by name
  sed -i '1i intake_gated = ["scratch"]' "$HOME/.config/notes/config.toml"
  export AGENT_ASK_ROOT="$SANDBOX/asks"; mkdir -p "$AGENT_ASK_ROOT/scratch"
  ask_state "$1"
  agent_board ''
  outbox '- [ ] #agent #from/ab12cd34 fix(ci): open the big job room #ask/AbC12x/approve #normal #p:scratch\n'
  answer '{"n": 1, "action": "improvement", "project": "scratch", "why": "nice to have", "goal": "the room is open", "check": "a big job runs in it"}'
}
ask_state() { printf 'id: AbC12x\noptions: approve|hold\n%b' "$1" >"$AGENT_ASK_ROOT/scratch/AbC12x.md"; }

@test "ask line: a line gated on a pending ask is filed with its gate, and the answer releases the row (ar-13504)" {
  ask_line 'status: pending\n'
  run "$TRIAGE"
  assert_success
  assert_output --partial 'filed 1'
  assert_output --partial 'improvements 0'
  [ ! -e "$PROJ/scratch/improvements.md" ] || fail "the line was kept: $(cat "$PROJ/scratch/improvements.md")"
  row="$(grep 'open the big job room' "$(agent_rows)" | grep -v '^ ')" || fail "no row: $(cat "$(agent_rows)")"
  [[ "$row" == *' #ask/AbC12x/approve '* ]] || fail "the row lost its gate: $row"
  run agent-queue gate --json ask/AbC12x/approve
  assert_failure 3
  assert_output --partial '"state":"pending"'
  ask_state 'status: answered\nanswer: approve\nanswered_by: human\n'
  run agent-queue gate --json ask/AbC12x/approve
  assert_success
  assert_output --partial '"state":"clear"'
}

@test "ask line: an answer that rules the gate out, or the admission row off, keeps the line as an improvement (ar-13504)" {
  ask_line 'status: answered\nanswer: hold\nanswered_by: human\n'
  run "$TRIAGE"
  assert_success
  assert_output --partial 'filed 0'
  assert_output --partial 'improvements 1'
  ask_state 'status: pending\n'
  outbox '- [ ] #agent #from/ab12cd34 fix(ci): widen the small job room #ask/AbC12x/approve #normal #p:scratch\n'
  jq '(.exemptions[] | select(.id == "notes-gate-ask") | .active) = false' "$AGENT_ADMISSION_FILE" >"$SANDBOX/admission-off.json"
  AGENT_ADMISSION_FILE="$SANDBOX/admission-off.json" run "$TRIAGE"
  assert_success
  assert_output --partial 'filed 0'
  assert_output --partial 'improvements 1'
}

# captured <when>: the record's line for ask_line's capture in the outbox, at a date(1) time inside the days
# the record keeps: a prune on the next write takes an older one. answered <by> <when>: the ask's status lines.
captured() {
  mkdir -p "$HOME/.local/state/notes"
  jq -nc --arg ts "$(date -d "$1" +%FT%T%:z)" '{ts: $ts, action: "added", from: "outbox", text: "#agent #from/ab12cd34 fix(ci): open the big job room #ask/AbC12x/approve #normal #p:scratch", key: "fix ci open the big job room", stage: "intake"}' \
    >>"$HOME/.local/state/notes/ingest.jsonl"
}
answered() { printf 'status: answered\\nanswer: approve\\nanswered_by: %s\\nanswered_at: %s\\n' "$1" "$(date -d "$2" +%FT%T%z)"; }

@test "ask line: only the human's answer after the line was captured files it (ar-13579)" {
  # NEGATIVE CONTROL: answered after the capture.
  captured '3 hours ago'
  ask_line "$(answered human '2 hours ago')"
  run "$TRIAGE"
  assert_success
  assert_output --partial 'filed 1'
}

@test "ask line: an answer older than the line, or the judge's, keeps it as an improvement (ar-13579)" {
  captured '1 hour ago'
  ask_line "$(answered human '2 hours ago')"
  run "$TRIAGE"
  assert_success
  assert_output --partial 'filed 0'
  assert_output --partial 'improvements 1'
  ask_state "$(answered judge '1 minute ago')"
  outbox '- [ ] #agent #from/ab12cd34 fix(ci): open the big job room #ask/AbC12x/approve #normal #p:scratch\n'
  run "$TRIAGE"
  assert_success
  assert_output --partial 'filed 0'
  assert_output --partial 'improvements 1'
}

@test "blocker line: a dup verdict joins the open row and still moves the gated row onto it; a skip verdict on an unbriefed blocker leaves it for the planner and its row held (ar-9162)" {
  ln -sf "$REPO_ROOT/.local/bin/agent-queue" "$SANDBOX/bin/agent-queue"   # regate_outbox and the gate check call it by name
  agent_board '- [ ] feat(x): P2 of the plan #size/s #outbox/ar-1 <!-- id:sc-5 -->\n- [ ] ci(ci): restart the proof chain #high #why/blocks-work #size/s <!-- id:sc-6 -->\n- [ ] feat(y): P3 of the plan #size/s #outbox/ar-2 <!-- id:sc-7 -->\n'
  outbox '- [ ] #agent #from/ar-1 ci(ci): restart the proof chain again #p:scratch\n- [ ] #agent #from/ar-2 fix(ci): the runner image lacks jq #p:scratch\n'
  answer '{"n": 1, "action": "dup", "id": "sc-6", "why": "same restart"}' \
    '{"n": 2, "action": "skip", "why": "minor"}'
  run "$TRIAGE"
  assert_success
  agent="$(agent_rows)"
  run grep 'id:sc-5' "$agent"
  assert_output --partial '#after/sc-6'
  refute_output --partial '#outbox/ar-1'
  # The skipped blocker has no brief, so the board's door leaves it in scratch's inbox for the
  # planner, never dropped: the line still waits there, so sc-7 stays held on it.
  run inbox
  assert_output --partial 'runner image lacks jq'
  run grep 'id:sc-7' "$agent"
  assert_output --partial '#outbox/ar-2'
  run agent-queue gate --json outbox/ar-2
  assert_failure 3
  assert_output --partial '"state":"pending"'
}

# ar-9166: a session returned its row behind #outbox/ar-1 and filed two lines from ar-1, the blocker
# (marked #why/blocks-work) and a nice-to-have. The row waits on the blocker's row alone, whichever
# line triage reads first; before, blocker_row filed the nice-to-have as a blocker too and the row
# took #after/ onto it. Unmarked, the nice-to-have meets the intake gate as written and is kept as an
# improvement (both lines filed is outbox_regate's case, board.rs tests).
# blocker_and_nice <blocker first: yes|no>: one sweep reads both lines in that order.
blocker_and_nice() {
  local blk='- [ ] #agent #p:scratch #from/ar-1 ci(ci): restart the proof chain #high #why/blocks-work\n'
  local nice='- [ ] #agent #p:scratch #from/ar-1 chore(ci): tidy the proof chain log #low\n'
  local ab='{"action": "file", "rows": ["ci(ci): restart the proof chain #high #why/blocks-work #size/s"]}'
  local an='{"action": "file", "rows": ["chore(ci): tidy the proof chain log #low #size/s"]}'
  ln -sf "$REPO_ROOT/.local/bin/agent-queue" "$SANDBOX/bin/agent-queue"   # regate_outbox calls it by name
  agent_board '- [ ] feat(x): P2 of the plan #size/s #outbox/ar-1 <!-- id:sc-5 -->\n'
  if [ "$1" = yes ]; then
    outbox "$blk$nice"; answer "$(jq -c '. + {n: 1}' <<<"$ab")" "$(jq -c '. + {n: 2}' <<<"$an")"
  else
    outbox "$nice$blk"; answer "$(jq -c '. + {n: 1}' <<<"$an")" "$(jq -c '. + {n: 2}' <<<"$ab")"
  fi
  run "$TRIAGE"
  assert_success
  agent="$(agent_rows)"
  b="$(sed -n 's/.*restart the proof chain.*<!-- id:\(sc-[0-9]*\).*/\1/p' "$agent")"
  [ -n "$b" ] || fail "the blocker was not filed: $(cat "$agent")"
  ! grep -q 'tidy the proof chain log' "$agent" || fail "the nice-to-have was filed: $(cat "$agent")"
  grep -q 'tidy the proof chain log' "$PROJ/scratch/improvements.md" || fail "the nice-to-have is not an improvement"
  gated="$(grep 'id:sc-5' "$agent")"
  [[ "$gated" == *"#after/$b "* ]] || fail "sc-5 does not wait on the blocker $b: $gated"
  [ "$(grep -o '#after/' <<<"$gated" | wc -l)" = 1 ] || fail "sc-5 waits on more than the blocker: $gated"
  [[ "$gated" != *'#outbox/'* ]] || fail "sc-5 kept its outbox gate: $gated"
}

@test "blocker line: the gated row waits on the line marked #why/blocks-work, not on a nice-to-have from the same item, the blocker filed first (ar-9166)" {
  blocker_and_nice yes
}

@test "blocker line: the gated row waits on the line marked #why/blocks-work, not on a nice-to-have from the same item, the nice-to-have filed first (ar-9166)" {
  blocker_and_nice no
}

# ar-5824, the 2026-11-25 02:23 sweep: one session (sc-9, a row a plan filed) split its phase into
# focus passes. The CI pass's title words are all the notes pass's (`CI` is under 3 letters), so the
# writer's near-twin check folded it into the notes row, and the rest pass's reason is no urgent
# one, so the gate kept it as an improvement. A normal fault the phase finds is a phase or an
# improvement, never a pass (ar-10721).
@test "session lines: each pass a plan phase split into files its own row on a gated board; an exact twin still joins, and polish or a normal fault from the phase or a fault from no plan row is still kept" {
  sed -i '1i intake_gated = ["scratch"]' "$HOME/.config/notes/config.toml"
  mkdir -p "$HOME/.local/state/notes"
  # an hour ago, inside KEEP_DAYS: a dated fixture ages out of the record on the first append
  ts=$(date -d '-1 hour' --iso-8601=seconds)
  printf '%s\n' '{"ts":"'"$ts"'","action":"added","from":"scratch","to":"","lane":"agent","text":"feat(notes): P3 focus passes","id":"sc-9","by":"agent-queue","stage":"backlog","origin":"plan"}' \
    '{"ts":"'"$ts"'","action":"added","from":"scratch","to":"","lane":"agent","text":"fix(ui): the lobby","id":"sc-7","by":"agent-queue","stage":"backlog","origin":"agent-queue"}' \
    >"$HOME/.local/state/notes/ingest.jsonl"
  sheet '- [ ] fix(notes): focus pass, notes: 32 rows, reds first #agent #from/sc-9\n- [ ] fix(ci): focus pass, CI: 65 rows, reds first #agent #from/sc-9\n- [ ] fix(rest): focus pass, views and the rest: 43 rows, reds first #agent #from/sc-9\n- [ ] fix(notes): the notes focus pass once more #agent #from/sc-9\n- [ ] chore(ui): a nicer empty state for the lobby #agent #from/sc-9\n- [ ] fix(ui): the lobby list is slow #agent #from/sc-7\n- [ ] fix(hub): the clock shows the wrong hour #agent #from/sc-9\n' ''
  answer '{"n": 1, "action": "file", "rows": ["fix(notes): focus pass over the 32 notes rows, reds first #high #why/runtime-fault #size/m"], "lane": "agent"}' \
    '{"n": 2, "action": "file", "rows": ["fix(ci): focus pass over the 65 CI rows, reds first #normal #why/epic-turn #size/m"], "lane": "agent"}' \
    '{"n": 3, "action": "file", "rows": ["fix(views): focus pass over the 43 views rows, reds first #normal #why/epic-turn #size/m"], "lane": "agent"}' \
    '{"n": 4, "action": "file", "rows": ["fix(notes): focus pass over the 32 notes rows, reds first #high #why/runtime-fault #size/m"], "lane": "agent"}' \
    '{"n": 5, "action": "file", "rows": ["chore(ui): a nicer empty state for the lobby #low #why/upkeep #size/s"], "lane": "agent"}' \
    '{"n": 6, "action": "file", "rows": ["fix(ui): the lobby list is slow #normal #why/fault #size/s"], "lane": "agent"}' \
    '{"n": 7, "action": "file", "rows": ["fix(hub): the clock shows the wrong hour after midnight #normal #why/fault #size/s"], "lane": "agent"}'
  run "$TRIAGE"
  assert_success
  assert_output --partial 'improvements 3'
  # the rubric tells the model a plan phase's own pass is epic-turn, so a real one is not tagged fault and gated
  grep -qF "a pass a plan phase's own session splits that phase into is epic-turn, not fault" "$NOTES_FIXTURE/prompt.txt" || fail "the fault reason does not send a plan phase's pass to epic-turn"
  agent="$(agent_rows)"
  grep -q 'focus pass over the 65 CI rows' "$agent" || fail "the CI pass was folded into the notes pass: $(cat "$agent")"
  grep -q 'focus pass over the 43 views rows' "$agent" || fail "the rest pass was gated: $(cat "$agent")"
  [ "$(grep -c 'focus pass over the 32 notes rows' "$agent")" = 1 ] || fail "$(cat "$agent")"
  [ "$(grep -c '<!-- id:' "$agent")" = 3 ] || fail "not one row per pass: $(cat "$agent")"
  # NEGATIVE CONTROLS: the same pass filed twice joins its row; the phase's polish, its normal
  # fault and a fault from a row no plan filed are gated.
  grep -q '  was: fix(notes): the notes focus pass once more #agent #from/sc-9' "$agent" || fail "the exact twin did not join: $(cat "$agent")"
  grep -q 'empty state\|lobby list\|wrong hour' "$agent" && fail "the gate let them onto the board: $(cat "$agent")"
  run cat "$PROJ/scratch/improvements.md"
  assert_output --partial 'a nicer empty state for the lobby'
  assert_output --partial 'the lobby list is slow'
  assert_output --partial 'the clock shows the wrong hour'
  refute_output --partial 'focus pass'
  run jq -r 'select(.action == "dup") | .text' "$HOME/.local/state/notes/ingest.jsonl"
  refute_output --partial 'CI'
  refute_output --partial 'views'
  run inbox
  refute_output --partial 'focus pass'
}

# The model's own dup verdict between two lines of one item is turned into a filing in code: the
# prompt's word alone did not hold at 02:23 (ar-5824). The same words from the same item stay a dup.
@test "session lines: a model dup of a sibling row or line of the same item is not joined to it but left for the planner, having no brief; a dup in the same words or from another item still joins" {
  agent_board '- [ ] fix(notes): focus pass over the 32 notes rows, reds first #high <!-- id:sc-5 -->\n  was: fix(notes): focus pass, notes: 32 rows, reds first #agent #from/sc-9\n'
  sheet '- [ ] fix(ci): focus pass, CI: 65 rows, reds first #agent #from/sc-9\n- [ ] fix(rest): focus pass, views: 43 rows, reds first #agent #from/sc-9\n- [ ] fix(notes): focus pass, notes: 32 rows, reds first #agent #from/sc-9\n- [ ] fix(ci): focus pass, CI: 65 rows, reds first #agent #from/sc-1\n' ''
  answer '{"n": 1, "action": "dup", "id": "sc-5", "why": "same focus pass"}' \
    '{"n": 2, "action": "dup", "line": 1, "why": "same focus pass"}' \
    '{"n": 3, "action": "dup", "id": "sc-5", "why": "the same line again"}' \
    '{"n": 4, "action": "dup", "id": "sc-5", "why": "same focus pass"}'
  run "$TRIAGE"
  assert_success
  assert_output --partial 'line 1 and sc-5 are two lines of sc-9: filed as its own row, not as a dup'
  assert_output --partial 'line 2 and line 1 are two lines of sc-9: filed as its own row, not as a dup'
  agent="$(agent_rows)"
  # A dup answer carries no brief, so the board's door leaves each line for the planner, unjoined.
  [ "$(grep -c '<!-- id:' "$agent")" = 1 ] || fail "a line the door refuses was filed: $(cat "$agent")"
  ! grep -q 'was: fix(ci): focus pass, CI: 65 rows, reds first #agent #from/sc-9' "$agent" || fail "the CI line was joined: $(cat "$agent")"
  ! grep -q 'was: fix(rest)' "$agent" || fail "the rest line was joined: $(cat "$agent")"
  [ "$(jq -r 'select(.action == "left") | .why' "$HOME/.local/state/notes/ingest.jsonl" | grep -c '^plan: lane agent; the door: ')" = 2 ] \
    || fail "not left for the planner: $(cat "$HOME/.local/state/notes/ingest.jsonl")"
  # NEGATIVE CONTROLS: line 3 (sc-5's own words) and line 4 (another item) join sc-5.
  [ "$(jq -r 'select(.action == "dup") | .id' "$HOME/.local/state/notes/ingest.jsonl" | uniq -c | tr -s ' ')" = ' 2 sc-5' ] || fail "$(cat "$HOME/.local/state/notes/ingest.jsonl")"
  grep -q '  was: fix(ci): focus pass, CI: 65 rows, reds first #agent #from/sc-1' "$agent" || fail "the other item's line did not join: $(cat "$agent")"
  run inbox
  refute_output --partial 'notes: 32 rows'
  refute_output --partial '#from/sc-1'
}

# A systemd unit writes a line on every run, so its second line about one red is no sibling of its first (ar-11563).
# Line 2 is a dup of line 1, the half the triage model judges (triage/route.rs); the row's half is notes-cli's (inbox_tests/closest.rs).
@test "session lines: a systemd unit's second line on one red joins the row its first filed, a unit being no session" {
  sheet '- [ ] fix(asks): the watch store-sync-fresh is red again #agent #from/ask-deliver@home.service\n- [ ] fix(asks): store-sync-fresh tripped once more and waits on a call #agent #from/ask-deliver@home.service\n' ''
  answer '{"n": 1, "action": "file", "rows": ["fix(asks): the watch store-sync-fresh is red again #high #why/runtime-fault #size/s"], "lane": "agent", "goal": "store-sync-fresh reads OK", "check": "the watch reads OK on two probes"}' \
    '{"n": 2, "action": "dup", "line": 1, "why": "the same red"}'
  run "$TRIAGE"
  assert_success
  refute_output --partial 'two lines of'
  grep -q '  was: fix(asks): store-sync-fresh tripped once more' "$(agent_rows)" || fail "the second line did not join: $(cat "$(agent_rows)" "$HOME/.local/state/notes/ingest.jsonl")"
}

@test "session line: on a gated board a new epic whose rows the gate refuses is dropped again, never left with none" {
  sed -i '1i intake_gated = ["scratch"]' "$HOME/.config/notes/config.toml"
  systems ui
  sheet '- [ ] feat(ui): a pause menu mid match #agent #from/ab12cd34\n' ''
  answer '{"n": 1, "action": "file", "rows": ["feat(ui): a pause menu with resume and quit #normal #why/feature #size/m"], "epic": "epic(ui): a pause menu the player can open mid-match", "lane": "agent"}'
  run "$TRIAGE"
  assert_success
  assert_output --partial 'improvements 1'
  run tasks
  refute_output --partial 'epic(ui)'
  # A dropped row leaves the sheet at once for the version note.
  run cat "$PROJ/scratch/agent/versions/v0.1.0.md"
  assert_output --regexp '- \[x\] epic\(ui\): a pause menu the player can open mid-match .*dropped: the board.s intake'
}

@test "improvement verdict: a person's line, and a project not on the board, stay where they are (negative controls)" {
  sheet '- the lobby could use a nicer empty state\n- [ ] chore(x): another #agent #from/ab12cd34\n' ''
  answer '{"n": 1, "action": "improvement", "project": "scratch", "why": "polish"}' \
    '{"n": 2, "action": "improvement", "project": "nosuch", "why": "polish"}'
  run "$TRIAGE"
  assert_success
  assert_output --partial 'improvements 0'
  run inbox
  assert_output --partial 'nicer empty state'
  assert_output --partial 'another'
  [ ! -e "$PROJ/scratch/improvements.md" ] || fail "improvements.md was written"
}

@test "improvement verdict: a failed write leaves the line and records no refusal, so the next sweep retries it" {
  sheet '- [ ] chore(ui): a nicer empty state #agent #from/ab12cd34\n' ''
  answer '{"n": 1, "action": "improvement", "project": "scratch", "why": "polish"}'
  # a directory where improvements.md belongs makes notes improve fail
  mkdir "$PROJ/scratch/improvements.md"
  run "$TRIAGE"
  assert_output --partial 'improvements 0'
  run inbox
  assert_output --partial 'nicer empty state'
  run jq -r 'select(.action == "refused" or .action == "left") | .text' "$HOME/.local/state/notes/ingest.jsonl"
  refute_output --partial 'empty state'
  # fixed, the same line goes through on the next sweep
  rmdir "$PROJ/scratch/improvements.md"
  run "$TRIAGE"
  assert_success
  assert_output --partial 'improvements 1'
  run inbox
  refute_output --partial 'empty state'
  grep -q 'nicer empty state' "$PROJ/scratch/improvements.md" || fail "not kept"
}

@test "improvement verdict: --dry-run says what it would keep and writes nothing" {
  sheet '- [ ] chore(ui): a nicer empty state #agent #from/ab12cd34\n' ''
  answer '{"n": 1, "action": "improvement", "project": "scratch", "why": "polish"}'
  cp "$SHEET" "$BATS_TEST_TMPDIR/before"
  run "$TRIAGE" --dry-run
  assert_success
  assert_output --partial 'would improve [scratch -> scratch]'
  diff "$SHEET" "$BATS_TEST_TMPDIR/before" || fail "a dry run wrote"
  [ ! -e "$PROJ/scratch/improvements.md" ] || fail "a dry run wrote improvements.md"
}

@test "--priority writes the reason with the priority; an unknown reason, or one of another level, writes nothing" {
  sheet '' '- [ ] the save is slow <!-- id:sc-4 -->\n- [ ] the menu flickers <!-- id:sc-5 -->\n- [ ] the jump is floaty <!-- id:sc-6 -->\n- [ ] the logo is off <!-- id:sc-7 -->\n'
  answer '{"n": 1, "priority": "normal", "why": "fault"}' '{"n": 2, "priority": "high", "why": "upkeep"}' '{"n": 3, "priority": "low", "why": "nope"}' '{"n": 4, "priority": "low"}'
  run "$TRIAGE" --priority --project scratch
  assert_success
  assert_output --partial 'priority: tagged 1, left 0, refused 0'
  run tasks
  assert_output --regexp 'the save is slow .*#why/fault.*#normal.*id:sc-4|the save is slow .*#normal.*#why/fault.*id:sc-4'
  # NEGATIVE CONTROL: upkeep is a #low reason, so a #high answer with it, an unlisted slug and no reason are all left untagged.
  assert_output --regexp '\[ \] the menu flickers <!-- id:sc-5 -->'
  assert_output --regexp '\[ \] the jump is floaty <!-- id:sc-6 -->'
  assert_output --regexp '\[ \] the logo is off <!-- id:sc-7 -->'
}

@test "--priority --reasons asks every open row with no #why/, adds the reason and keeps the row's own priority" {
  sheet '' '- [ ] the save is slow #high <!-- id:sc-4 -->\n- [ ] the menu flickers #low #why/upkeep <!-- id:sc-5 -->\n- [/] the plan phase in flight #high <!-- id:sc-6 -->\n- [/] the jump is floaty #normal <!-- id:sc-7 -->\n- [/] the logo is off <!-- id:sc-8 -->\n'
  answer '{"n": 1, "priority": "high", "why": "runtime-fault"}' '{"n": 2, "priority": "low", "why": "upkeep"}' '{"n": 3, "priority": "normal", "why": "fault"}' '{"n": 4, "priority": "low", "why": "upkeep"}'
  answer_call 2 '{"n": 1, "priority": "low", "why": "upkeep"}'
  run "$TRIAGE" --priority --reasons --project scratch
  assert_success
  # the reasoned open row is not asked; the started rows are
  refute grep -q 'menu flickers' "$NOTES_FIXTURE/prompt.1.txt"
  grep -qE '\[sc-6\] \(keeps #high: [a-z, -]*requested[a-z, -]*\) the plan phase in flight' "$NOTES_FIXTURE/prompt.1.txt" || fail "$(cat "$NOTES_FIXTURE/prompt.1.txt")"
  # a kept priority is named with its reasons, so the model answers a reason of it (ar-6771, ar-6525), and an untagged started row its floor
  grep -qE '\[sc-4\] \(keeps #high: [a-z, -]+\) the save is slow' "$NOTES_FIXTURE/prompt.1.txt" || fail "$(cat "$NOTES_FIXTURE/prompt.1.txt")"
  refute grep -qE 'keeps #high: ([a-z-]+, )*(fault|upkeep|feature)[,)]' "$NOTES_FIXTURE/prompt.1.txt"
  grep -qF '[sc-8] (started, never below #normal) the logo is off' "$NOTES_FIXTURE/prompt.1.txt" || fail "$(cat "$NOTES_FIXTURE/prompt.1.txt")"
  # sc-6, answered at another level, is asked once more on its own, and its second wrong answer is said and written with its own level's closest reason
  grep -qE '^1\. \[sc-6\] \(keeps #high: ' "$NOTES_FIXTURE/prompt.2.txt" || fail "$(cat "$NOTES_FIXTURE/prompt.2.txt")"
  refute grep -q 'save is slow' "$NOTES_FIXTURE/prompt.2.txt"
  assert_output --partial 'sc-6 would go #high -> #low (#why/upkeep)'

  run tasks
  assert_output --regexp 'the save is slow .*#why/runtime-fault.*id:sc-4|the save is slow .*#high.*#why/runtime-fault.*id:sc-4'
  # NEGATIVE CONTROL: no priority moves (sc-6 high -> low, untagged sc-8 low); a row whose answer matches its priority gains its reason (sc-7), and sc-6 gains its own level's closest reason.
  assert_output --regexp '\[/\] the plan phase in flight .*#high.*#why/blocks-work.*id:sc-6|\[/\] the plan phase in flight .*#why/blocks-work.*#high.*id:sc-6'
  refute_output --regexp 'the plan phase in flight [^<]*#low'
  assert_output --regexp 'the jump is floaty .*#normal.*#why/fault.*id:sc-7|the jump is floaty .*#why/fault.*#normal.*id:sc-7'
  assert_output --regexp '\[/\] the logo is off <!-- id:sc-8 -->'
}

@test "--priority --reasons asks a row answered at another level once more, then writes its own level's closest reason and leaves it unasked" {
  sheet '' '- [ ] the menu flickers #high <!-- id:sc-5 -->\n'
  answer '{"n": 1, "priority": "normal", "why": "fault"}'
  run "$TRIAGE" --priority --reasons --project scratch
  assert_success
  [ "$(wc -l < "$NOTES_FIXTURE/model.log")" -eq 2 ] || fail "asked $(wc -l < "$NOTES_FIXTURE/model.log") times, want 2"
  assert_output --partial 'sc-5 would go #high -> #normal (#why/fault): --reasons keeps a row'"'"'s own priority, written #high #why/runtime-fault'
  run tasks
  assert_output --regexp 'the menu flickers .*#high.*#why/runtime-fault.*id:sc-5|the menu flickers .*#why/runtime-fault.*#high.*id:sc-5'
  refute_output --regexp 'the menu flickers [^<]*#normal'
  # Subsequent nightly passes leave the row unasked.
  run "$TRIAGE" --priority --reasons --project scratch
  assert_success
  run "$TRIAGE" --priority --reasons --project scratch
  assert_success
  [ "$(wc -l < "$NOTES_FIXTURE/model.log")" -eq 2 ] || fail "re-asked on subsequent pass: $(wc -l < "$NOTES_FIXTURE/model.log") calls"
}

@test "--priority --reasons writes a reason of the kept level, at that level, from either ask (ask 90S7AX)" {
  sheet '' '- [ ] the menu flickers #normal <!-- id:sc-5 -->\n- [ ] the save is slow #high <!-- id:sc-4 -->\n'
  # by line: sc-5 is row 1, sc-4 row 2. sc-5's answer says high but its reason is a normal one;
  # sc-4's says normal, so it is asked again and answers a high reason.
  answer '{"n": 1, "priority": "high", "why": "fault"}' '{"n": 2, "priority": "normal", "why": "feature"}'
  answer_call 2 '{"n": 1, "priority": "high", "why": "requested"}'
  run "$TRIAGE" --priority --reasons --project scratch
  assert_success
  assert_output --partial 'priority: tagged 2,'
  grep -qE '^1\. \[sc-4\] \(keeps #high: ' "$NOTES_FIXTURE/prompt.2.txt" || fail "$(cat "$NOTES_FIXTURE/prompt.2.txt")"
  refute grep -q 'menu flickers' "$NOTES_FIXTURE/prompt.2.txt"
  run tasks
  assert_output --regexp 'the menu flickers [^<]*#why/fault[^<]*<!-- id:sc-5'
  assert_output --regexp 'the menu flickers [^<]*#normal[^<]*<!-- id:sc-5'
  assert_output --regexp 'the save is slow [^<]*#why/requested[^<]*<!-- id:sc-4'
  # NEGATIVE CONTROL: neither priority moved.
  refute_output --regexp 'the menu flickers [^<]*#high'
  refute_output --regexp 'the save is slow [^<]*#normal'
}

@test "--priority asks a row with no id and writes it by its line" {
  # A hand sub-row under a reasoned row, as the person writes them (apociseum, 2026-11-03).
  # Two rows of the same words cannot be told apart by their line, so neither is asked: the write
  # would fail every night.
  sheet '' '- [ ] the fog is thick #normal #why/feature <!-- id:sc-4 -->\n        - [ ] the dust is thin\n- [ ] the wind is loud\n- [ ] the rain is wet\n- [ ] the rain is wet\n'
  answer '{"n": 1, "priority": "normal", "why": "feature"}' '{"n": 2, "priority": "low", "why": "nope"}'
  run "$TRIAGE" --priority --project scratch
  assert_success
  grep -qF '[-] the dust is thin' "$NOTES_FIXTURE/prompt.txt" || fail "$(cat "$NOTES_FIXTURE/prompt.txt")"
  ! grep -qF 'the rain is wet' "$NOTES_FIXTURE/prompt.txt" || fail "$(cat "$NOTES_FIXTURE/prompt.txt")"
  run tasks
  assert_output --regexp '        - \[ \] the dust is thin .*#why/feature'
  # NEGATIVE CONTROL: an unlisted reason writes nothing on a row with no id either.
  assert_output --regexp '- \[ \] the wind is loud'
  refute_output --regexp 'the wind is loud [^<]*#why/'
}

@test "--priority --reasons --retag high says a human row it would lower and keeps a row of another priority" {
  sheet '' '- [ ] the menu flickers #high <!-- id:sc-5 -->\n- [ ] the save is slow #normal <!-- id:sc-4 -->\n'
  answer '{"n": 1, "priority": "normal", "why": "fault"}' '{"n": 2, "priority": "high", "why": "runtime-fault"}'
  answer_call 2 '{"n": 1, "priority": "high", "why": "runtime-fault"}'
  run "$TRIAGE" --priority --reasons --retag high --project scratch
  assert_success
  # the retagged priority is judged again, so only the other row is listed as keeping its own
  grep -qF '[sc-5] the menu flickers' "$NOTES_FIXTURE/prompt.1.txt" || fail "$(cat "$NOTES_FIXTURE/prompt.1.txt")"
  grep -qE '\[sc-4\] \(keeps #normal: [a-z, -]+\) the save is slow' "$NOTES_FIXTURE/prompt.1.txt" || fail "$(cat "$NOTES_FIXTURE/prompt.1.txt")"
  assert_output --partial 'lowering a person'"'"'s row needs the person'
  run tasks
  assert_output --regexp 'the menu flickers #high <!-- id:sc-5 -->'
  # NEGATIVE CONTROL: sc-4 is #normal, not the retagged #high, so its raise is refused too; it keeps #normal with that level's closest reason (ar-7896).
  assert_output --regexp 'the save is slow #why/fault #normal <!-- id:sc-4 -->'
}

@test "--reasons without --priority is refused and asks no model" {
  run "$TRIAGE" --reasons
  assert_failure 2
  assert_output --partial '--reasons goes with --priority'
  [ ! -e "$NOTES_FIXTURE/model.log" ] || fail "the model was asked"
}

@test "the priority rubric: normal is real work with a named benefit, low is upkeep, a nice-to-have is an improvement, on the route call and the priority pass alike" {
  sheet '- the gun sound is off\n' ''
  answer '{"n": 1, "action": "skip"}'
  run "$TRIAGE"
  grep -q $'^feature\tnormal\t' "$NOTES_FIXTURE/prompt.txt" || fail "the route call lost the normal reasons"
  grep -q $'^upkeep\tlow\t' "$NOTES_FIXTURE/prompt.txt" || fail "the route call lost the upkeep low"
  grep -qF 'a missing or client-trusted auth check' "$NOTES_FIXTURE/prompt.txt" || fail "the route call lost the security reason"
  grep -qF 'is an improvement, and it is kept in the project' "$NOTES_FIXTURE/prompt.txt" || fail "the route call lost the improvement rule"
  grep -qF 'improvement: only for a line tagged #from/' "$NOTES_FIXTURE/prompt.txt" || fail "the improvement action is not offered"
  ! grep -qF 'including ideas, polish' "$NOTES_FIXTURE/prompt.txt" || fail "the old catch-all low is back"
}

@test "epic proposal: a file verdict files it #new through epic_new, the line joins it, and #plan/ is on the verdict's event" {
  systems ui
  sheet '' '- [ ] fix(ui): the pause menu flickers <!-- id:sc-4 -->\n'
  propose 'epic(ui): a pause menu the player can open mid-match #plan/pause-menu'
  grep -q '#p:scratch #from/fix-x epic(ui): a pause menu' "$HOME/.notes/outbox.md" || fail "$(cat "$HOME/.notes/outbox.md")"
  answer '{"n": 1, "action": "file", "rows": ["epic(ui): a pause menu the player can open mid-match #high"], "why": "new capability"}'
  run "$TRIAGE"
  assert_success
  grep -qF 'is a proposed epic, not a row' "$NOTES_FIXTURE/prompt.txt" || fail "the proposal rule never reached the model"
  grep -qE 'never asked about\.$' "$NOTES_FIXTURE/prompt.txt" && grep -qE 'always says why\.$' "$NOTES_FIXTURE/prompt.txt" || fail "a session paragraph ends in a stray quote"
  run tasks
  assert_output --regexp 'epic\(ui\): a pause menu the player can open mid-match #new.*id:sc-[0-9]+'
  refute_output --partial '#high'
  assert_output --partial '  was: #from/fix-x epic(ui): a pause menu the player can open mid-match #plan/pause-menu'
  [ "$(grep -c 'epic(ui): a pause menu' "$SHEET")" = 2 ] || fail "one epic and its was: line: $(cat "$SHEET")"
  eid="$(grep -o 'epic(ui): a pause menu the player.*id:sc-[0-9]*' "$SHEET" | grep -o 'sc-[0-9]*$')"
  run inbox
  refute_output --partial 'pause menu'
  run events
  assert_line --regexp "^dup \| $eid \| epic proposal: filed as new epic $eid; model: new capability \| .*#plan/pause-menu"
  run notes log --trace '#plan/pause-menu'
  assert_success
  assert_output --partial "$eid"
  # --json with nothing matched is an empty stream and exit 0, the read plan-epic-verdicts takes as none;
  # the text form still fails, for a human
  run notes log --trace '#plan/never-proposed' --json
  assert_success
  assert_output ''
  run notes log --trace '#plan/never-proposed'
  assert_failure 1
}

@test "epic proposal: one an open epic already covers joins its twin, and a system that is none of the project's is refused and stays" {
  systems ui
  sheet '' '- [ ] epic(ui): a pause menu the player can open mid-match <!-- id:sc-7 -->\n'
  propose 'epic(ui): stop a running game to rest #plan/again'
  propose 'epic(audio): a mixer the player can tune #plan/mixer'
  answer '{"n": 1, "action": "file", "rows": ["epic(ui): a pause menu the player can open mid-match"], "why": "new"}' \
    '{"n": 2, "action": "file", "rows": ["epic(audio): a mixer the player can tune"], "why": "new"}'
  AGENT_CALLER_FAKE='{"kind":"machine","unit":"agentctl@inbox-triage.service"}' run "$TRIAGE"
  assert_success
  assert_output --partial 'refused 1'
  [ "$(grep -c '^- \[ \] epic(' "$SHEET")" = 1 ] || fail "a second epic was filed: $(cat "$SHEET")"
  run events
  assert_line --regexp '^dup \| sc-7 \| epic proposal: twin of open epic sc-7; model: new \| .*#plan/again'
  assert_line --regexp '^refused \| - \| epic proposal not filed: epic\(audio\) names no system of scratch.* \| .*#plan/mixer'
  run inbox
  assert_output --partial 'a mixer the player can tune'
  refute_output --partial 'pause menu'
}

@test "epic proposal: dup joins the open epic it names; a dup of a row that is no epic leaves the line (negative control)" {
  systems ui
  sheet '' '- [ ] epic(ui): menus the player can open <!-- id:sc-7 -->\n- [ ] fix(ui): the pause menu flickers <!-- id:sc-4 -->\n'
  propose 'epic(ui): a pause menu mid-match #plan/dup-ok'
  propose 'epic(ui): a settings menu mid-match #plan/dup-bad'
  answer '{"n": 1, "action": "dup", "id": "sc-7", "why": "menus covers it"}' '{"n": 2, "action": "dup", "id": "sc-4", "why": "same menu"}'
  run "$TRIAGE"
  assert_success
  run events
  assert_line --regexp '^dup \| sc-7 \| epic proposal: joins open epic sc-7; model: menus covers it \| .*#plan/dup-ok'
  assert_line --regexp '^left \| - \| dup of sc-4, which is no open epic \| .*#plan/dup-bad'
  grep -q '  was: #from/fix-x epic(ui): a pause menu mid-match #plan/dup-ok' "$SHEET" || fail "$(cat "$SHEET")"
  run inbox
  assert_output --partial 'a settings menu mid-match'
  [ "$(grep -c '^- \[ \] epic(' "$SHEET")" = 1 ] || fail "an epic was filed: $(cat "$SHEET")"
}

@test "epic proposal: an improvement verdict notes improve refuses as board work files the epic instead of leaving it for every later sweep to skip" {
  systems ui
  sheet '' ''
  propose 'epic(ui): a pause menu the player can open when stuck #plan/menu-x'
  answer '{"n": 1, "action": "improvement", "project": "scratch", "why": "polish"}'
  run "$TRIAGE"
  assert_success
  assert_output --partial 'improvements 0'
  run tasks
  assert_output --regexp 'epic\(ui\): a pause menu the player can open.*id:sc-[0-9]+'
  eid="$(grep -o 'epic(ui): a pause menu the player can open.*id:sc-[0-9]*' "$SHEET" | grep -o 'sc-[0-9]*$')"
  run events
  assert_line --regexp "^dup \| $eid \| epic proposal: filed as new epic $eid; board work, not an improvement; model: polish \| .*#plan/menu-x"
  refute_line --regexp '^left \| .*#plan/menu-x'
  [ ! -e "$PROJ/scratch/improvements.md" ] || fail "kept as an improvement: $(cat "$PROJ/scratch/improvements.md")"
}

@test "epic proposal: skip and improvement drop it with their why and #plan/ on the event; a skip with no why stays" {
  systems ui
  sheet '' ''
  propose 'epic(ui): fix the flicker #plan/skip-me'
  propose 'epic(ui): a nicer lobby colour #plan/improve-me'
  propose 'epic(ui): a lobby the player can browse #plan/no-why'
  answer '{"n": 1, "action": "skip", "why": "a fix, not an outcome"}' \
    '{"n": 2, "action": "improvement", "project": "scratch", "why": "polish nobody asked for"}' \
    '{"n": 3, "action": "skip"}'
  run "$TRIAGE"
  assert_success
  assert_output --partial 'dropped 1'
  assert_output --partial 'improvements 1'
  run events
  assert_line --regexp '^dropped \| - \| model: a fix, not an outcome \| .*#plan/skip-me'
  assert_line --regexp '^dropped \| - \| improvement: kept in scratch improvements.md \| .*#plan/improve-me'
  assert_line --regexp '^left \| - \| skip of an epic proposal with no why \| .*#plan/no-why'
  grep -q 'a nicer lobby colour' "$PROJ/scratch/improvements.md" || fail "not kept"
  run inbox
  assert_output --partial 'a lobby the player can browse'
  refute_output --partial 'flicker'
  refute grep -q '^- \[ \] epic(' "$SHEET"
}

@test "epic proposal: --dry-run says it would file the epic and join the line, and writes nothing" {
  systems ui
  sheet '' ''
  outbox '- [ ] #from/fix-x epic(ui): a pause menu mid-match #plan/dry\n'
  answer '{"n": 1, "action": "file", "project": "scratch", "rows": ["epic(ui): a pause menu mid-match"], "why": "new"}'
  cp "$HOME/.notes/outbox.md" "$BATS_TEST_TMPDIR/outbox.before"
  cp "$SHEET" "$BATS_TEST_TMPDIR/before"
  run "$TRIAGE" --dry-run
  assert_success
  assert_output --partial "would run: notes ptask scratch add -- epic\(ui\):\ a\ pause\ menu\ mid-match\ #new"
  assert_output --regexp 'would file \[scratch\] .*--dup \\<the\\ new\\ epic\\>'
  diff "$SHEET" "$BATS_TEST_TMPDIR/before" || fail "a dry run wrote"
  diff "$HOME/.notes/outbox.md" "$BATS_TEST_TMPDIR/outbox.before" || fail "a dry run moved"
}

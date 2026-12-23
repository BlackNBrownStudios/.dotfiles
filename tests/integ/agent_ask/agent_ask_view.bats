#!/usr/bin/env bats
# agent-ask view: the list TSV and its fields, count, the card, the trace, and a long list.
# One file per ask at ~/.agent/asks/{project}/{id}.md, flat `key: value`; HOME is sandboxed, so ASKS_ROOT lands inside the test tmpdir.
# The setup and helpers are in common.bash beside it.
# shard-seconds: 17 (split from the old agent_ask.bats, pro rata to its lines; an estimate, never measured)

load 'common'

@test "list carries the asking Claude session as its last column" {
  CLAUDE_CODE_SESSION_ID=sid-1 post demo 'merge it?' >/dev/null
  run bash -c '"$AGENT_ASK" list demo | cut -f16'
  assert_output 'sid-1'
}

@test "the question survives the round trip" {
  local id; id="$(post demo 'ship the release?')"
  run "$AGENT_ASK" show "$id"
  assert_output --partial 'ship the release?'
}

@test "a multi-line question is collapsed to one physical line" {
  local id; id="$("$AGENT_ASK" post --project demo "$(printf 'line one\nline two?')")"
  run bash -c '"$AGENT_ASK" show "$1" | grep -c "^question: "' _ "$id"
  assert_output '1'
  run bash -c '"$AGENT_ASK" show "$1" | sed -n "s/^question: //p"' _ "$id"
  assert_output --partial 'line one line two?'
}

@test "post refuses a question that is not one line ending in ?, and says where the detail goes" {
  run --separate-stderr "$AGENT_ASK" post --project demo 'merge it, or wait'
  assert_failure 2
  [[ "$stderr" == *"--context"* ]]
  run --separate-stderr "$AGENT_ASK" post --project demo "$(printf 'x%.0s' $(seq 1 160))?"
  assert_failure 2
  [ -z "$(ls "$HOME/.agent/asks/demo" 2>/dev/null)" ]
  # Negative control: the same post as a short question is filed.
  run "$AGENT_ASK" post --project demo 'merge it?'
  assert_success
}

@test "slug=meaning options keep the slugs alone in options: and the meanings in option_notes:" {
  local id; id="$("$AGENT_ASK" post --project demo --options 'go=run it now|later=after the release' \
    --recommend go --context 'the sweep is ready' 'run the sweep?')"
  run "$AGENT_ASK" show "$id"
  assert_line 'options: go|later'
  assert_line 'option_notes: run it now|after the release'
  assert_line 'context: the sweep is ready'
}

@test "post refuses options with no meanings and names the bare ones" {
  run "$AGENT_ASK" post --project demo --options 'a|b' 'which?'
  assert_failure 2
  assert_output --partial "no meaning: a, b"
  run "$AGENT_ASK" post --project demo --options 'go=run it now|later' 'run it?'
  assert_failure 2
  assert_output --partial "no meaning: later"
  run "$AGENT_ASK" list demo
  assert_output ''
  # Negative controls: every option with its meaning is filed, and so is a gate's default.
  run "$AGENT_ASK" post --project demo --options 'go=run it now|later=after the release' 'run it?'
  assert_success
  run "$AGENT_ASK" post --project demo --kind gate 'merge #3?'
  assert_success
}

@test "card shows the question, numbered options with meanings, the recommendation, context and judge" {
  local id; id="$("$AGENT_ASK" post --project demo --session agent-1 --options 'go=run it now|later=after the release' \
    --recommend later --context 'the sweep is ready' 'run the sweep?')"
  printf 'judge: take-recommend\njudge_reason: the policy says wait\n' >> "$HOME/.agent/asks/demo/$id.md"
  run env COLUMNS=80 "$AGENT_ASK" card "$id"
  assert_success
  assert_line --partial "asking you  demo:1 . "
  assert_line 'run the sweep?'
  assert_line '  1  go     run it now'
  assert_line '  2  later  after the release  (recommended)'
  assert_line 'why: the sweep is ready'
  assert_line --partial 'Judge: would take the recommendation, type not proven - the policy says'
  # No colour off a terminal: the card lands in a session's tool output as plain text.
  ! grep -q $'\e' <<< "$output"
}

@test "card leaves out a session that repeats the project and the kind of a question, and still says the judge deferred" {
  local id; id="$("$AGENT_ASK" post --project demo --session demo --options 'a=the first|b=the second' 'which?')"
  printf 'judge: human\njudge_rule: taste\njudge_reason: only you know\n' >> "$HOME/.agent/asks/demo/$id.md"
  run env COLUMNS=80 "$AGENT_ASK" card "$id"
  assert_success
  assert_line --index 0 --regexp "^asking you  demo \. [0-9]+m ago \. $id\$"
  assert_line 'Judge: deferred (taste) - only you know'
  local g; g="$("$AGENT_ASK" post --project demo --kind gate 'ship it?')"
  run env COLUMNS=80 "$AGENT_ASK" card "$g"
  assert_line --index 0 --partial 'gate - asking you  demo'
}

@test "the card's question block ends with the judge line: not judged, an answer it gave live, an override, an error" {
  local id; id="$(post demo 'which?')"
  run env COLUMNS=200 "$AGENT_ASK" card "$id"
  assert_equal "${lines[-2]}" 'Judge: not judged'
  local f="$HOME/.agent/asks/demo/$id.md"
  # A live answer sets answered_by in place; post wrote it empty, and the first key wins.
  sed -i 's/^answered_by: $/answered_by: judge/' "$f"
  printf 'judge: take-recommend\njudge_rule: ship_deploy\njudge_reason: rules say fix failing CI yourself\n' >> "$f"
  run env COLUMNS=200 "$AGENT_ASK" card "$id"
  assert_equal "${lines[-2]}" 'Judge: answered (ship_deploy) - rules say fix failing CI yourself'
  printf 'judge_override: wrong\n' >> "$f"
  run env COLUMNS=200 "$AGENT_ASK" card "$id"
  assert_line --partial 'Judge: answered, overridden: wrong (ship_deploy)'
  local e; e="$(post demo 'and this?')"
  printf 'judge: error\njudge_reason: the call failed\n' >> "$HOME/.agent/asks/demo/$e.md"
  run env COLUMNS=200 "$AGENT_ASK" card "$e"
  assert_equal "${lines[-2]}" 'Judge: error - the call failed'
}

# An ask the judge called on, its call line in a sandboxed calls.jsonl.
traced_ask() {
  local id; id="$("$AGENT_ASK" post --project demo --session agent-1 'ship it?')"
  printf 'judge: human\njudge_rule: taste\njudge_reason: only you know\njudge_call: c0ffee000001\njudged_at: 2026-11-05T10:00:04Z\n' >> "$HOME/.agent/asks/demo/$id.md"
  export AGENTCTL_CALLS="$BATS_TEST_TMPDIR/calls.jsonl"
  printf '%s\n' '{"id":"c0ffee000000","agent":"other"}' \
    '{"id":"c0ffee000001","agent":"ask-judge","duration_ms":3100,"exit":0,"gen_ai.request.model":"m1","prompt":"judge.md","prompt_sha":"fffabcc1234","session_id":"s-1","gen_ai.usage.input_tokens":2,"gen_ai.usage.output_tokens":76,"cost_usd":0.081,"raw":"VERDICT: human"}' > "$AGENTCTL_CALLS"
  echo "$id"
}

@test "trace shows the timeline, the judge's call and its Langfuse session, and --json the same as one document" {
  local id; id="$(traced_ask)"
  export AGENTCTL_CALLS="$BATS_TEST_TMPDIR/calls.jsonl" AGENT_ASK_LANGFUSE_SESSIONS='https://lf.example/project/p/sessions/'
  run "$AGENT_ASK" answer "$id" no
  run "$AGENT_ASK" trace "$id"
  assert_success
  assert_line "ask $id  demo  answered"
  assert_line 'ship it?'
  assert_line --regexp '^  [0-9-]{5} [0-9:]{8}  posted      by agent-1$'
  assert_line '  11-05 10:00:04  judged      deferred (taste) - only you know'
  assert_line --regexp '^  [0-9-]{5} [0-9:]{8}  answered    no by human$'
  assert_line 'call      c0ffee000001  ask-judge  m1  3.1s  $0.08  2 in / 76 out tokens  prompt fffabcc  exit 0'
  assert_line 'langfuse  https://lf.example/project/p/sessions/s-1'
  assert_line '  VERDICT: human'
  run "$AGENT_ASK" trace "$id" --json
  assert_success
  run jq -r '[.status, .judge, (.events | map(.event) | join(",")), .call.id, .langfuse] | join("|")' <<<"$output"
  assert_output "answered|Judge: deferred (taste) - only you know|posted,judged,answered,queued|c0ffee000001|https://lf.example/project/p/sessions/s-1"
}

@test "trace says when the call line is gone or no Langfuse link is configured, and lists overrides and closes" {
  local id; id="$(traced_ask)"
  export AGENTCTL_CALLS="$BATS_TEST_TMPDIR/calls.jsonl" AGENT_ASK_LANGFUSE_SESSIONS=''
  printf 'judge_override: wrong\njudge_override_note: it was taste\njudge_override_at: 2026-11-05T11:00:00Z\nclosed_at: 2026-11-05T12:00:00Z\nclosed_reason: session ended\n' >> "$HOME/.agent/asks/demo/$id.md"
  run "$AGENT_ASK" trace "$id"
  assert_success
  assert_line '  11-05 11:00:00  overridden  wrong (it was taste)'
  assert_line --regexp '^  11-05 12:00:00  closed      [a-z]+: session ended$'
  assert_line 'session   s-1 (no Langfuse link: SO_LF_URL and SO_LF_PROJECT in nightly-measure.conf)'
  : > "$AGENTCTL_CALLS"
  run "$AGENT_ASK" trace "$id"
  assert_success
  assert_line "call      none (judge_call c0ffee000001 has no line in $AGENTCTL_CALLS)"
  run "$AGENT_ASK" trace nosuch
  assert_failure
}

# The real agentctl-session-outcomes, reading its lib from the repo and its rows from the sandbox.
outcomes_cli() {
  printf '#!/bin/sh\nSO_LIB_DIR="%s/.local/lib" exec "%s/.local/bin/agentctl-session-outcomes" "$@"\n' \
    "$REPO_ROOT" "$REPO_ROOT" > "$SANDBOX/bin/agentctl-session-outcomes"
  chmod +x "$SANDBOX/bin/agentctl-session-outcomes"
}

# The story under the card: where the ask came from, the request, the asking turn's prompt and
# words (agent-panel said, stubbed from a fixture), and the nightly outcome row, which the real
# agentctl-session-outcomes reads from the sandbox.
@test "card tells the story: source, request, the asking turn, its words, telemetry" {
  mkdir -p "$HOME/.claude/sessions" "$HOME/.claude/projects/p" "$HOME/.agent/sessions/demo" "$HOME/.agent/outcomes/demo"
  printf '{"pid":%d,"sessionId":"sid-s"}\n' "$$" > "$HOME/.claude/sessions/$$.json"
  : > "$HOME/.claude/projects/p/sid-s.jsonl"
  printf '{"session_id":"sid-s","title":"merge-queue-review","first_prompt":"cut"}\n' > "$HOME/.agent/sessions/demo/sessions.jsonl"
  printf '%s\n' '{"first":"review the merge queue","prompt":"should we keep it?","said":["Looked at the queue.","Keep it? 1 keep 2 drop"]}' \
    > "$NOTES_FIXTURE/agent-panel.said"
  local now iso; now="$(date +%s)"; iso="$(date -u +%Y-%m-%dT%H:%M:%SZ)"
  { printf '{"session_id":"sid-s","project":"demo","title":"t","updated":"%s","updated_epoch":%d,"observed":"%s","cost_usd":1.5,"duration_s":3720,"prs":[],"prs_merged":1,"prs_open":0,"corrections":{"lessons_written":1}}\n' "$iso" "$now" "$iso"
    printf '{"session_id":"sid-o","project":"demo","title":"o","updated":"%s","updated_epoch":%d,"observed":"%s","prs":[],"corrections":{"interrupts":3}}\n' "$iso" "$now" "$iso"
  } > "$HOME/.agent/outcomes/demo/2026-11.jsonl"
  outcomes_cli
  local id; id="$(CLAUDE_CODE_SESSION_ID=sid-s "$AGENT_ASK" post --project demo --session agent-3 --agent runner-x \
    --task item-y --options 'keep=keep it|drop=drop it' 'keep the merge queue?')"
  run env COLUMNS=110 "$AGENT_ASK" card "$id"
  assert_success
  assert_line 'from      queue item item-y, runner runner-x, tmux agent-3, claude sid-s (live)'
  assert_line 'request   merge-queue-review: review the merge queue'
  assert_line 'you said  should we keep it?'
  # The newest block is where the session stands; the older one is left to the session.
  assert_line 'it said   Keep it? 1 keep 2 drop'
  refute_output --partial 'Looked at the queue.'
  assert_line --regexp '^telemetry friction 2: 2 x 1 lessons written \. \$1\.50 \. 1h02m \. 1 PRs merged \. seen 0m ago$'
  grep -qx "agent-panel said $HOME/.claude/projects/p/sid-s.jsonl --around $id" "$NOTES_FIXTURE/calls.log"
  # The asking pane's own copy is the card alone: that session already holds the story.
  run env CLAUDE_CODE_SESSION_ATTENDED=1 CLAUDE_CODE_SESSION_ID=sid-s "$AGENT_ASK" post --project demo 'again?'
  refute_output --partial 'it said'
}

@test "card leaves out each story block that has no data" {
  mkdir -p "$HOME/.agent/sessions/demo"
  printf '{"session_id":"sid-t","title":"only-a-title"}\n' > "$HOME/.agent/sessions/demo/sessions.jsonl"
  # A session with a registry title but no transcript, no live process and no outcome row.
  local id; id="$(CLAUDE_CODE_SESSION_ID=sid-t "$AGENT_ASK" post --project demo --options 'a=the first|b=the second' 'which?')"
  run env COLUMNS=80 "$AGENT_ASK" card "$id"
  assert_success
  assert_line 'from      claude sid-t (ended)'
  assert_line 'request   only-a-title'
  refute_output --partial 'you said'
  refute_output --partial 'it said'
  refute_output --partial 'telemetry'
  refute_line --partial 'only-a-title:'
  # A registry that cannot be read (a sessions path linked to itself) is unknown, never ended.
  mkdir -p "$HOME/.claude-x"; ln -s sessions "$HOME/.claude-x/sessions"
  run env COLUMNS=200 "$AGENT_ASK" card "$id"
  assert_success
  assert_line 'from      claude sid-t (unknown)'
  assert_output --partial 'if its session has ended (the running sessions cannot be read)'
  refute_output --partial 'session gone'
  rm "$HOME/.claude-x/sessions"
  # A session with no friction still gets the telemetry line from its row.
  mkdir -p "$HOME/.agent/outcomes/demo"; outcomes_cli
  printf '{"session_id":"sid-t","project":"demo","title":"t","updated":"x","updated_epoch":%d,"observed":"%s","prs":[],"prs_merged":0}\n' \
    "$(date +%s)" "$(date -u +%Y-%m-%dT%H:%M:%SZ)" > "$HOME/.agent/outcomes/demo/2026-11.jsonl"
  run env COLUMNS=80 "$AGENT_ASK" card "$id"
  assert_line 'telemetry friction 0 . 0 PRs merged . seen 0m ago'
  # An ask no session owns, posted outside tmux, tells no story at all.
  local loose; loose="$("$AGENT_ASK" post --project demo 'headless?')"
  run env COLUMNS=80 "$AGENT_ASK" card "$loose"
  refute_output --partial 'from'
  refute_output --partial 'request'
}

# The panel's card reads on one screen (human, 2026-11-05): the newest words with the ask itself
# taken out, each story block capped, long meanings hung under themselves. The markdown goes in
# `agent-panel plain` (md.rs, tested there; the stub passes text through), which every block reads
# through.
@test "card fits a page: it said drops the repeated ask, reads through plain, blocks are capped, notes hang" {
  mkdir -p "$HOME/.claude/projects/p" "$HOME/.agent/sessions/demo"
  : > "$HOME/.claude/projects/p/sid-p.jsonl"
  local long; long="$(printf 'word%.0s ' $(seq 1 120))"
  jq -cn --arg long "$long" '{first: $long, prompt: "go on", said: [
    "Older status that still says something.",
    "Merged #1 and rebuilt the hub.\nCheck: unit; Result: ok\nShip it now?\n\n1. yes: ship\n2. no: wait\n\nIt stays open until you answer.",
    "## Ship it now?\n\n1. yes: ship\n2. no: wait"]}' > "$NOTES_FIXTURE/agent-panel.said"
  local id; id="$(CLAUDE_CODE_SESSION_ID=sid-p "$AGENT_ASK" post --project demo \
    --options "yes=ship it to every store today, after the last check is green and the notes are in|no=wait" \
    --recommend no 'Ship it now?')"
  run env COLUMNS=60 "$AGENT_ASK" card "$id"
  assert_success
  # The newest block only repeats the ask, so the one before it speaks; the question and its
  # option list are gone, the rest stays.
  assert_line 'it said   Merged #1 and rebuilt the hub.'
  assert_line '          Check: unit; Result: ok'
  assert_line '          It stays open until you answer.'
  refute_output --partial '1. yes'
  refute_output --partial 'Older status'
  assert_equal "$(grep -c '^agent-panel plain --width 0$' "$NOTES_FIXTURE/calls.log")" 2
  # A request of 120 words keeps three lines, the last cut with "...".
  assert_equal "$(grep -c 'word' <<<"$output")" 3
  assert_line --regexp '^          (word )+\.\.\.$'
  # The long meaning wraps under itself, past the number and slug column.
  assert_line '  1  yes  ship it to every store today, after the last'
  assert_line '          check is green and the notes are in'
  local w; w="$(awk '{ if (length > m) m = length } END { print m }' <<<"$output")"
  [ "$w" -le 60 ]
}

@test "card names an agent session the way the questions panel row does: slug:N, then the project" {
  registry
  local id; id="$("$AGENT_ASK" post --project big-platform --session big-platform-agent-60 'which?')"
  run env COLUMNS=80 "$AGENT_ASK" card "$id"
  assert_line --index 0 --regexp '^asking you  bp:60 \. big-platform \. [0-9]+m ago \. '
}

@test "card of an old ask with bare options and no notes still lists the options" {
  mkdir -p "$HOME/.agent/asks/demo"
  printf 'id: old1\nproject: demo\nkind: question\nstatus: pending\nquestion: a long old paragraph\noptions: x|y\nrecommend: y\n' \
    > "$HOME/.agent/asks/demo/old1.md"
  run "$AGENT_ASK" card old1
  assert_line 'a long old paragraph'
  assert_line '  1  x'
  assert_line '  2  y  (recommended)'
}

@test "ids are unique across rapid successive posts" {
  local a b c
  a="$(post demo one?)"; b="$(post demo two?)"; c="$(post demo three?)"
  local n; n="$(printf '%s\n%s\n%s\n' "$a" "$b" "$c" | sort -u | wc -l)"
  assert_equal "$n" '3'
}

# ── list: the TSV the cockpit's factory view consumes ────────────────────────

@test "list emits 34 tab-separated fields per ask, delivery and its answers after parked_until, previews, audit_of, then judge_level last" {
  post demo 'ship it?' >/dev/null
  run bash -c '"$AGENT_ASK" list demo | awk -F"\t" "{print NF; exit}"'
  assert_output '34'
  local f; f="$(ls "$HOME"/.agent/asks/demo/*.md | awk 'NR<=1')"
  printf 'assume_at: 2026-11-06T14:30:00-0800\n' >> "$f"
  run bash -c '"$AGENT_ASK" list demo | awk -F"\t" "{print \$25; exit}"'
  assert_output '2026-11-06T14:30:00-0800'
}

@test "list carries an audit's audit_of as its last field and leaves it empty on any other ask" {
  "$AGENT_ASK" post --project demo --kind approval --audit-of q1 --options 'yes=keep|no=override' 'The judge answered "a?" with "yes"; your pick?' >/dev/null
  post demo 'plain?' >/dev/null
  run bash -c '"$AGENT_ASK" list demo | awk -F"\t" "{print \$33}" | sort | paste -sd,'
  assert_output ',q1'
}

@test "--preview stores each image's full path, |-joined, as list field 32, and refuses a missing file" {
  mkdir -p "$SANDBOX/img"; : >"$SANDBOX/img/a.png"; : >"$SANDBOX/img/b.png"
  "$AGENT_ASK" post --project demo --preview "$SANDBOX/img/a.png" --preview "$SANDBOX/img/b.png" 'ship it?' >/dev/null
  run bash -c '"$AGENT_ASK" list demo | cut -f32'
  assert_output "$(realpath "$SANDBOX/img/a.png")|$(realpath "$SANDBOX/img/b.png")"
  run "$AGENT_ASK" post --project demo --preview "$SANDBOX/img/none.png" 'ship it?'
  assert_failure 2
  assert_output --partial 'no preview file'
  # a tab in the path would shift every list column after it
  : >"$SANDBOX/img/a"$'\t'"b.png"
  run "$AGENT_ASK" post --project demo --preview "$SANDBOX/img/a"$'\t'"b.png" 'ship it?'
  assert_failure 2
  run "$AGENT_ASK" post --project demo --preview
  assert_failure 2
  assert_output --partial 'no preview file'
}

@test "the last three fields are judge_rule, judge_reason and answer_note, for agent-web's Details fold" {
  local id; id="$(post demo 'ship it?')"
  printf 'judge: human\njudge_rule: taste\njudge_reason: only you know\nanswer_note: in session\n' >> "$HOME/.agent/asks/demo/$id.md"
  run bash -c '"$AGENT_ASK" list demo | cut -f22-24'
  assert_output "$(printf 'taste\tonly you know\tin session')"
}

@test "the last three fields are option_notes, context and recommend_why, for agent-web's answer cards" {
  "$AGENT_ASK" post --project demo --options 'a=prune it|b=grow it' --recommend a --why 'fixes the cause' --context 'disk is full' 'which fix?' >/dev/null
  run bash -c '"$AGENT_ASK" list demo | cut -f19-21'
  assert_output "$(printf 'prune it|grow it\tdisk is full\tfixes the cause')"
}

@test "the last two fields are created and session, for fleet-bench's ask digest" {
  "$AGENT_ASK" post --project demo --session lab/game-agent-1 'ship it?' >/dev/null
  run bash -c '"$AGENT_ASK" list demo | cut -f12,13'
  assert_output --regexp $'^20[0-9-]{8}T[0-9:]{8}[-+][0-9]{4}\tlab/game-agent-1$'
}

# The count is a contract, not trivia. `_factory_view` reads these with a positional
# `read -r a b c ...`, and bash puts every UNNAMED trailing field into the LAST variable —
# so adding a column without widening the reader does not error, it silently glues the new
# data onto whatever the last named field was (here: the ask's task context).
@test "the two trailing fields are answered_at and resumed_at, in that order" {
  local id; id="$(post demo 'ship it?')"
  run bash -c '"$AGENT_ASK" list demo | cut -f9,10'
  assert_output "$(printf '\t')"          # both empty while pending

  "$AGENT_ASK" answer "$id" approve >/dev/null 2>&1
  run bash -c '"$AGENT_ASK" list demo | cut -f9 | grep -c .'
  assert_output '1'                        # answered_at is stamped
  run bash -c '"$AGENT_ASK" list demo | cut -f10'
  assert_output ''                         # resumed_at is NOT — nobody has acted yet

  "$AGENT_ASK" mark-resumed "$id" >/dev/null 2>&1
  run bash -c '"$AGENT_ASK" list demo | cut -f10 | grep -c .'
  assert_output '1'
}

@test "list puts the id first and the status fourth" {
  local id; id="$(post demo 'ship it?')"
  run bash -c '"$AGENT_ASK" list demo | cut -f1'
  assert_output "$id"
  run bash -c '"$AGENT_ASK" list demo | cut -f4'
  assert_output 'pending'
}

@test "list --all spans every project" {
  post alpha 'a?' >/dev/null
  post beta  'b?' >/dev/null
  run bash -c '"$AGENT_ASK" list --all | cut -f2 | sort -u | tr "\n" " "'
  assert_output 'alpha beta '
}

@test "list scoped to one project excludes the others" {
  post alpha 'a?' >/dev/null
  post beta  'b?' >/dev/null
  run bash -c '"$AGENT_ASK" list alpha | cut -f2 | sort -u'
  assert_output 'alpha'
}

@test "list --pending hides answered asks" {
  local id; id="$(post demo 'ship it?')"
  post demo 'second?' >/dev/null
  "$AGENT_ASK" answer "$id" yes 2>/dev/null
  run bash -c '"$AGENT_ASK" list demo --pending | wc -l'
  assert_output '1'
}

@test "list is empty and succeeds for a project with no asks" {
  run "$AGENT_ASK" list nosuchproject
  assert_success
  assert_output ''
}

# ── count: what drives the cockpit's !n attention badges ─────────────────────

@test "count is zero for an empty queue" {
  run "$AGENT_ASK" count demo
  assert_success
  assert_output '0'
}

@test "count tracks pending asks" {
  post demo 'a?' >/dev/null
  post demo 'b?' >/dev/null
  run "$AGENT_ASK" count demo
  assert_output '2'
}

@test "count drops when an ask is answered" {
  local id; id="$(post demo 'a?')"
  post demo 'b?' >/dev/null
  "$AGENT_ASK" answer "$id" yes 2>/dev/null
  run "$AGENT_ASK" count demo
  assert_output '1'
}

@test "count drops when an ask is cancelled" {
  local id; id="$(post demo 'a?')"
  "$AGENT_ASK" drop "$id" 2>/dev/null
  run "$AGENT_ASK" count demo
  assert_output '0'
}

# list and the card read each file once; this is what makes Prefix y open fast.
@test "list reads 400 asks well inside a second and keeps each key's first value" {
  local d="$HOME/.agent/asks/demo" i
  mkdir -p "$d"
  for i in $(seq 1 400); do
    printf 'id: q%03d\nproject: demo\nstatus: %s\nkind: question\nquestion: a: b?\ncreated: 2026-11-05T09:00:00+0000\nstatus: answered\n' \
      "$i" "$([ $((i % 4)) = 0 ] && echo pending || echo answered)" > "$d/q$(printf %03d "$i").md"
  done
  local t0 t1
  t0="$(date +%s%N)"
  run "$AGENT_ASK" list demo --pending
  t1="$(date +%s%N)"
  assert_success
  assert_equal "$(printf '%s\n' "$output" | grep -c .)" 100
  # The first `status:` line wins, and a value holding ": " survives whole.
  assert_line --partial $'\tpending\tquestion\ta: b?\t'
  # Budget: the per-field loop this replaced took about 2.5 s here.
  [ $(( (t1 - t0) / 1000000 )) -lt 1000 ]
}

@test "an empty asks dir lists nothing and succeeds" {
  mkdir -p "$HOME/.agent/asks/demo"
  run "$AGENT_ASK" list demo
  assert_success
  assert_output ''
}

#!/usr/bin/env bats
# agent-ask answer: the answer by agent or human, --quote and said, return, settle-session replies, and the asks a queue item holds.
# One file per ask at ~/.agent/asks/{project}/{id}.md, flat `key: value`; HOME is sandboxed, so ASKS_ROOT lands inside the test tmpdir.
# The setup and helpers are in common.bash beside it.

load 'common'

@test "answer: from an agent session it records agent, and --by human is refused; a board's call records human" {
  local a b c d
  export AGENT_ASK_QUEUE_CMD="$REPO_ROOT/.local/bin/agent-queue"
  for v in CLAUDE_CODE_SESSION_ID=sid-9 AGENT_QUEUE_ITEM=ar-1; do
    a="$(post demo 'run it?')"
    run env "$v" "$AGENT_ASK" answer "$a" go
    assert_success
    run "$AGENT_ASK" show "$a"
    assert_line 'status: answered'; assert_line 'answered_by: agent'
  done
  b="$(post demo 'run it again?')"
  run env AGENT_QUEUE_ITEM=ar-1 "$AGENT_ASK" answer --by human "$b" go
  assert_failure 2
  assert_output --partial 'answers as agent, not human'
  run "$AGENT_ASK" show "$b"; assert_line 'status: pending'
  run env AGENT_QUEUE_ITEM=ar-1 "$AGENT_ASK" answer --by agent "$b" later
  assert_success
  run "$AGENT_ASK" show "$b"; assert_line 'answered_by: agent'
  # A session may not claim another actor either, with either variable set.
  for by in judge shepherd; do
    run env CLAUDE_CODE_SESSION_ID=sid-9 "$AGENT_ASK" answer --by "$by" "$b" go
    assert_failure 2
  done
  # An agent answer fills a pending ask only: it never overwrites a human's.
  c="$(post demo 'already answered?')"
  "$AGENT_ASK" answer "$c" yes 2>/dev/null
  run env AGENT_QUEUE_ITEM=ar-1 "$AGENT_ASK" answer "$c" no
  assert_failure 1
  run "$AGENT_ASK" show "$c"; assert_line 'answer: yes'; assert_line 'answered_by: human'
  # The answer is delivered worded as an agent's: the board row for an unsent one says so.
  "$AGENT_ASK" deliver --all 2>/dev/null
  assert_called "answered: later (answered by an agent session, not the human; to override: agent-ask answer $b <option>)"
  # An agent's answer files no want, so the daily intake cap still holds its row.
  assert_called "(ask $b) #size/s --origin agent-ask"
  assert_not_called "(ask $b) #size/s --origin agent-ask --want"
  # An agent answer is no human decision: `decision` prints nothing for it.
  run "$AGENT_ASK" decision "$b"; assert_output ''
  # Negative control: outside a session (a board) the default is still human.
  c="$(post demo 'board answer?')"
  run "$AGENT_ASK" answer "$c" go
  assert_success
  run "$AGENT_ASK" show "$c"; assert_line 'answered_by: human'
  d="$(post demo 'explicit?')"
  run "$AGENT_ASK" answer --by human "$d" go
  assert_success
  run "$AGENT_ASK" show "$d"; assert_line 'answered_by: human'
}

@test "answer --quote: an attended session records the human's words as theirs, with the proof on the ask" {
  local id; id="$(post demo 'park 611 rows?')"
  relay_fixture answer 'Park them' "Ask $id: park the 611 rows?"
  run env CLAUDE_CODE_SESSION_ID=sid-r "$AGENT_ASK" answer --by human --quote 'park  THEM' "$id" park
  assert_success
  run "$AGENT_ASK" show "$id"
  assert_line 'status: answered'; assert_line 'answered_by: human'; assert_line 'answer: park'
  assert_line 'relayed_by: sid-r'; assert_line 'answer_note: relayed in session sid-r: park THEM'
  grep -q "agent-panel human $HOME/.claude/projects/p/sid-r.jsonl --since " "$NOTES_FIXTURE/calls.log"
  # The id may be in their own typed words instead of what the session showed.
  id="$(post demo 'wait for CI?')"
  relay_fixture typed "wait on $id" "something else"
  run env CLAUDE_CODE_SESSION_ID=sid-r "$AGENT_ASK" answer --quote "wait on $id" --by human "$id" wait
  assert_success
}

@test "said: the human's words in this attended session pass; other words, a dispatched session or none fail (ar-6059)" {
  relay_fixture typed 'Hold critical till tomorrow' ''
  run env CLAUDE_CODE_SESSION_ID=sid-r "$AGENT_ASK" said --since '-1 hour' 'hold  CRITICAL till'
  assert_success
  grep -q "agent-panel human $HOME/.claude/projects/p/sid-r.jsonl --since [0-9-]*T[0-9:]*Z" "$NOTES_FIXTURE/calls.log"
  run env CLAUDE_CODE_SESSION_ID=sid-r "$AGENT_ASK" said --since '-1 hour' 'release it'
  assert_failure 1; assert_output --partial 'contain: release it'
  run env CLAUDE_CODE_SESSION_ID=sid-r AGENT_QUEUE_ITEM=ar-1 "$AGENT_ASK" said --since '-1 hour' 'hold critical'
  assert_failure 1; assert_output --partial 'no human at it'
  run "$AGENT_ASK" said --since '-1 hour' 'hold critical'
  assert_failure 1; assert_output --partial 'no Claude session above this process'
  run env CLAUDE_CODE_SESSION_ID=sid-r "$AGENT_ASK" said 'hold critical'
  assert_failure 2
}

@test "a headless post neither renders nor pages: the briefing pages headless asks" {
  run --separate-stderr "$AGENT_ASK" post --project demo 'merge it?'
  assert_success
  [ -z "$stderr" ]
  ! grep -q '^agent-notify' "$NOTES_FIXTURE/calls.log"
}

@test "settle-session: a reply answers an ask with options when it names exactly one, and cancels it otherwise" {
  local opts='go=run it now|later=run it later' a b c d
  a="$(CLAUDE_CODE_SESSION_ID=sid-1 "$AGENT_ASK" post --project demo --options "$opts" --recommend go 'run the cleanup now?')"
  run "$AGENT_ASK" settle-session sid-1 answered "Go, run it"
  assert_success
  run "$AGENT_ASK" show "$a"
  assert_line 'status: answered'
  assert_line 'answer: go'
  assert_line 'answered_by: human'
  # A reply naming no option, a word that only contains one, or both options records no answer,
  # but still takes the ask off the list: 2026-11-06 "I already clicked that" left one pending.
  for msg in "sorry i already clicked that" "ok how many phases left?" "go now or later, you pick"; do
    b="$(CLAUDE_CODE_SESSION_ID=sid-1 "$AGENT_ASK" post --project demo --options "$opts" 'run the cleanup now?')"
    run --separate-stderr "$AGENT_ASK" settle-session sid-1 answered "$msg"
    assert_output --partial "ask $b ("
    assert_output --partial "was cancelled"
    run "$AGENT_ASK" show "$b"
    assert_line 'status: cancelled'
    assert_line "closed_reason: replied in session: $msg"
    assert_line 'answer: '
  done
  # A one-letter option is named only as a token of its own: "a" before a word is the article.
  for msg in "found a new problem first" "A different plan, then" "a or b, whichever"; do
    c="$(CLAUDE_CODE_SESSION_ID=sid-1 "$AGENT_ASK" post --project demo --options 'a=yes|b=no' 'three?')"
    "$AGENT_ASK" settle-session sid-1 answered "$msg"
    run "$AGENT_ASK" show "$c"
    assert_line 'status: cancelled'
  done
  for msg in "B, it is a better fit" "go with b" "b (a is out of date)"; do
    c="$(CLAUDE_CODE_SESSION_ID=sid-1 "$AGENT_ASK" post --project demo --options 'a=yes|b=no' 'four?')"
    "$AGENT_ASK" settle-session sid-1 answered "$msg"
    run "$AGENT_ASK" show "$c"
    assert_line 'answer: b'
  done
  # A board's typed-in answer settles nothing: `answer` already closed its ask (2026-11-05 it
  # stamped "a" on every other ask of the session).
  c="$(CLAUDE_CODE_SESSION_ID=sid-1 "$AGENT_ASK" post --project demo --options 'a=yes|b=no' 'one?')"
  d="$(CLAUDE_CODE_SESSION_ID=sid-2 "$AGENT_ASK" post --project demo --options 'a=yes|b=no' 'two?')"
  sed -i 's/^claude_session: .*/claude_session: sid-1/' "$HOME/.agent/asks/demo/$d.md"
  "$AGENT_ASK" answer "$c" a 2>/dev/null
  "$AGENT_ASK" settle-session sid-1 answered "Answer to ask $c: a"
  run "$AGENT_ASK" show "$d"
  assert_line 'status: pending'
  run "$AGENT_ASK" count demo
  assert_output 1
}

@test "card: an ask a board row or a queue item holds says which ones its answer releases, and on what" {
  local opts='go=run it now|later=run it later' a
  export AGENT_ASK_QUEUE_CMD="$REPO_ROOT/.local/bin/agent-queue"
  a="$("$AGENT_ASK" post --project demo --options "$opts" 'held?')"
  printf '{"rows":[{"project":"demo","id":"dm-1","state":"open","tags":["ask/%s/go/later"],"tags_cased":["ask/%s/go/later"]}],"done":[]}\n' "$(tr A-Z a-z <<<"$a")" "$a" > "$NOTES_FIXTURE/board.json"
  AQ="$AGENT_ASK_QUEUE_CMD" legacy two "tags: ask:$a=go" --project demo "second" >/dev/null
  run "$AGENT_ASK" card "$a"
  assert_output --partial 'answer releases: dm-1 (on go or later)'
  assert_output --partial 'answer releases: two (on go)'
  refute_output --partial 'board'
}

# 2026-11-10: three items sat for days behind vmToL3 (answered a, the gate wanted b) and VOEW9i
# (cancelled), and queue-starved tripped on them.
@test "a board row gated on an ask reads clear on the answer it waits for, dead on another answer or a cancel, pending until then" {
  local opts='go=run it now|later=run it later' a b c d
  export AGENT_ASK_QUEUE_CMD="$REPO_ROOT/.local/bin/agent-queue"
  a="$("$AGENT_ASK" post --project demo --options "$opts" 'start it?')"
  "$AGENT_ASK" answer "$a" go 2>/dev/null
  run "$AGENT_ASK_QUEUE_CMD" gate "ask/$a/go" "ask/$a/later"
  assert_failure 3
  assert_line --regexp "^clear +ask/$a/go\$"
  assert_line --regexp "^dead +ask/$a/later: .*answered go, not later"
  # 2026-11-13: a cancel decides nothing, so the row keeps its tag and reads dead until someone re-gates it.
  b="$("$AGENT_ASK" post --project demo --options "$opts" 'and the next?')"
  "$AGENT_ASK" drop "$b" 2>/dev/null
  run "$AGENT_ASK_QUEUE_CMD" gate "ask/$b/go"
  assert_line --regexp "^dead +ask/$b/go: .*\(cancelled\)"
  # 2026-11-12: a free-text answer from the human releases.
  d="$("$AGENT_ASK" post --project demo --options "$opts" 'how should it look?')"
  "$AGENT_ASK" answer "$d" "Neither: make it slope toward every ramp" 2>/dev/null
  run "$AGENT_ASK_QUEUE_CMD" gate "ask/$d/go"
  assert_success
  # Negative control: a pending ask holds the row, neither clear nor dead.
  c="$("$AGENT_ASK" post --project demo --options "$opts" 'and after that?')"
  run "$AGENT_ASK_QUEUE_CMD" gate "ask/$c/go"
  assert_failure 3
  assert_line --regexp "^pending +ask/$c/go"
}

# 2026-11-10 audit: an answer to a held ask filed a board row for work the queue already held, and the
# item waited up to 15 minutes for the timer's dispatch pass. Now the answer is a wake (dispatch-event-wake).
@test "answer: the human's answer to an ask queue items hold files no board row and wakes a dispatch kick; a dead-end ask files one row" {
  sandbox_runner_on ask-resume
  export FLEET_DISPATCH_DIR="$SANDBOX/dispatch"
  wake="$FLEET_DISPATCH_DIR/.wake"
  export AGENT_ASK_QUEUE_CMD="$REPO_ROOT/.local/bin/agent-queue"
  local opts='go=run it now|later=run it later' a b c
  a="$("$AGENT_ASK" post --project demo --options "$opts" 'held?')"
  AQ="$AGENT_ASK_QUEUE_CMD" legacy held "tags: ask:$a=go+later" --project demo "the next phase" >/dev/null
  rm -f "$wake"   # the add of the held item is itself a wake
  "$AGENT_ASK" answer "$a" go 2>/dev/null
  [ ! -e "$wake" ] || fail "an answer alone woke a kick before its delivery"
  "$AGENT_ASK" deliver --all 2>/dev/null
  assert_not_called 'chore(ask)'
  [ -s "$wake" ] || fail "the release of held items wrote no wake"
  rm -f "$wake"
  # Negative control: no item waits on it and it has no resume, so the answer is filed where work is picked up.
  b="$("$AGENT_ASK" post --project demo --options "$opts" 'free?')"
  "$AGENT_ASK" answer "$b" later 2>/dev/null; "$AGENT_ASK" deliver --all 2>/dev/null
  assert_called "chore(ask): free? -> answered: later (ask $b)"
  [ ! -e "$wake" ] || fail "an answer that released nothing wrote a wake"
  # Negative control: an answer the held item does not wait for releases nothing, so it is filed too.
  c="$("$AGENT_ASK" post --project demo --options "$opts" 'only on go?')"
  AQ="$AGENT_ASK_QUEUE_CMD" legacy picky "tags: ask:$c=go" --project demo "the go phase" >/dev/null
  rm -f "$wake"
  "$AGENT_ASK" answer "$c" later 2>/dev/null; "$AGENT_ASK" deliver --all 2>/dev/null
  assert_called "chore(ask): only on go? -> answered: later (ask $c)"
  [ ! -e "$wake" ] || fail "an answer the held item does not wait for wrote a wake"
}

# ar-8356 (validate-ar-8356-b1874139): live_row read a failed `agent-panel list` as a dead session, so a
# delivery whose session was only unseen ended done, the answer spent.
@test "answer: a delivery whose session the panel could not show waits, says why, and fails on the board past the cap" {
  sandbox_runner_on ask-resume
  export FLEET_DISPATCH_DIR="$SANDBOX/dispatch"
  local id capped f
  printf '#!/usr/bin/env bash\n[ "${1:-}" != caller ] || exec bash "%s/tests/helpers/stubs/agent-panel" "$@"\n[ "${1:-}" = list ] && [ -f "$NOTES_FIXTURE/unread" ] && exit 3\nexit 0\n' "$REPO_ROOT" >"$SANDBOX/bin/agent-panel"
  chmod +x "$SANDBOX/bin/agent-panel"
  id="$(CLAUDE_CODE_SESSION_ID=sid-1 post demo 'which way?')"
  f="$(ask_file "$id")"
  : >"$NOTES_FIXTURE/unread"
  "$AGENT_ASK" answer "$id" left 2>/dev/null
  "$AGENT_ASK" deliver --all 2>/dev/null
  grep -qx 'delivery: queued' "$f" || fail "the delivery did not wait on the unseen session: $(grep '^delivery' "$f")"
  grep -q '^delivery_wait: agent-panel list failed' "$f"
  run "$AGENT_ASK" deliver "$id"
  assert_output --partial "delivery waits: agent-panel list failed"
  refute_output --partial 'no delivery waiting'
  run "$AGENT_ASK" trace "$id"
  assert_output --partial 'waits: agent-panel list failed'
  assert_not_called 'chore(ask)'
  # Positive control: once the panel reads, the delivery goes (a row: nothing else takes it) and the wait is cleared.
  rm "$NOTES_FIXTURE/unread"
  "$AGENT_ASK" deliver --all 2>/dev/null
  grep -qx 'delivery: done' "$f"
  assert_called 'chore(ask)'
  ! grep -q '^delivery_wait_since: .' "$f" || fail "a delivery that went kept its wait"
  # A panel unread past AGENT_ASK_UNSEEN_MAX ends the delivery failed, so a board shows it with the reason.
  capped="$(CLAUDE_CODE_SESSION_ID=sid-2 post demo 'and the docs?')"
  : >"$NOTES_FIXTURE/unread"
  "$AGENT_ASK" answer "$capped" go 2>/dev/null
  "$AGENT_ASK" deliver --all 2>/dev/null
  grep -qx 'delivery: queued' "$(ask_file "$capped")"
  AGENT_ASK_UNSEEN_MAX=0 "$AGENT_ASK" deliver --all 2>/dev/null
  grep -qx 'delivery: failed' "$(ask_file "$capped")"
  grep -q '^delivery_note: agent-panel list failed.*reached no session' "$(ask_file "$capped")"
  # A human answer beside a judge answer whose delivery waits is refused: queued over it, the judge's
  # delivery would turn beside and its resume never run.
  local judged; judged="$(CLAUDE_CODE_SESSION_ID=sid-7 post demo 'judged?')"
  "$AGENT_ASK" answer --by judge "$judged" go 2>/dev/null
  "$AGENT_ASK" deliver --all 2>/dev/null
  grep -qx 'delivery: queued' "$(ask_file "$judged")"
  run "$AGENT_ASK" answer "$judged" stop
  assert_failure
  assert_output --partial 'still waits to be delivered'
  ! grep -q '^delivery_answer: .' "$(ask_file "$judged")" || fail "the human answer was queued over the judge's"
}

# 2026-11-30 (ar-7267): the human's "why ask me, do it" missed the bare yes, so the drop ask closed
# unanswered and the session posted it again; seven of eleven approvals were such repeats.
@test "settle-session: a longer reply holding a yes phrase answers the recommend; a veto, a lone yes word or a question does not" {
  local opts='close=close it as done|leave=leave it queued' id msg
  for msg in "why ask me, do it" "already landed. go ahead" $'saw it in #4436\ndo it please' "why ask me, do it, thanks"; do
    id="$(CLAUDE_CODE_SESSION_ID=sid-1 "$AGENT_ASK" post --project demo --options "$opts" --recommend close 'drop the duplicate?')"
    "$AGENT_ASK" settle-session sid-1 answered "$msg" >/dev/null
    run "$AGENT_ASK" show "$id"
    assert_line 'status: answered'
    assert_line 'answer: close'
    assert_line 'answered_by: human'
    assert_line --partial '(a yes: the recommendation)'
  done
  # Negative controls: a question anywhere (even before a yes phrase), a veto word anywhere (a no,
  # a hold, a condition or a later; "don't" with a curly apostrophe too), a yes phrase that does
  # not end the reply, a yes word alone in its clause, and a reply naming both options, all cancel
  # with no answer.
  for msg in "ok how many phases left?" "what does the drain delete? go ahead" "don't do it" $'don\u2019t do it' \
             "do it, keep it" "go ahead, but wait for #4436" "do it, but only after the PR merges" \
             "fix the tests, then do it" "go ahead, unless CI is red" "do it. the PR covers the rest" \
             "ok, added the login, please try" "yes, i have two ryzen 9s" "do it? not sure" "do it, close or leave"; do
    id="$(CLAUDE_CODE_SESSION_ID=sid-1 "$AGENT_ASK" post --project demo --options "$opts" --recommend close 'drop the duplicate?')"
    "$AGENT_ASK" settle-session sid-1 answered "$msg" >/dev/null
    run "$AGENT_ASK" show "$id"
    assert_line 'status: cancelled'
    assert_line 'answer: '
  done
  # An ask with no recommend records no answer.
  id="$(CLAUDE_CODE_SESSION_ID=sid-1 "$AGENT_ASK" post --project demo --options "$opts" 'drop the duplicate?')"
  "$AGENT_ASK" settle-session sid-1 answered "why ask me, do it" >/dev/null
  run "$AGENT_ASK" show "$id"
  assert_line 'status: cancelled'
  assert_line 'answer: '
}

# 2026-11-07: "ok thanks, can you wind down" cancelled KZhaE0, and upwork-p2..p5 queued behind it
# could never start.
@test "settle-session: an ask a queue item waits on stays pending on a reply that names no option" {
  local opts='go=run it now|later=run it later' a b
  export AGENT_ASK_QUEUE_CMD="$REPO_ROOT/.local/bin/agent-queue"
  a="$(CLAUDE_CODE_SESSION_ID=sid-1 "$AGENT_ASK" post --project demo --options "$opts" 'start the next phase?')"
  AQ="$AGENT_ASK_QUEUE_CMD" legacy next-phase "tags: tier3 ask:$a=go+later" --project demo "the next phase" >/dev/null
  run "$AGENT_ASK" settle-session sid-1 answered "ok thanks, can you wind down"
  assert_output --partial "ask $a (\"start the next phase?\") stays pending: a queue item waits on its answer"
  assert_output --partial "agent-ask answer --by human --quote '<their words>' $a <one of: go, later>"
  run "$AGENT_ASK" show "$a"
  assert_line 'status: pending'
  # Naming an option still answers it.
  "$AGENT_ASK" settle-session sid-1 answered "go"
  run "$AGENT_ASK" show "$a"
  assert_line 'answer: go'
  # Negative control: an item done with it no longer holds it, so the reply cancels as before.
  b="$(CLAUDE_CODE_SESSION_ID=sid-1 "$AGENT_ASK" post --project demo --options "$opts" 'and the one after?')"
  AQ="$AGENT_ASK_QUEUE_CMD" legacy old "tags: ask:$b=go" --project demo "an old phase" >/dev/null
  "$AGENT_ASK_QUEUE_CMD" move old done --status cancelled >/dev/null
  "$AGENT_ASK" settle-session sid-1 answered "ok thanks"
  run "$AGENT_ASK" show "$b"
  assert_line 'status: cancelled'
}

# 2026-12-31 (ar-13070): the human's reply to IpH0t7 cancelled it while board row hc-2489 was gated
# on it, so fleet-dispatch posted it again as GV6R61 and the human was asked twice.
@test "settle-session: an ask an open board row is gated on stays pending on a reply that settles nothing, and the session is told to record the answer" {
  local opts='start=begin Jan 8|leave=keep as is' msg a b n
  msg='yes turn on stquear yes.. 7446 worei sme ? are thsoe helfpul or shodul we dorp it? will go ovef yoru rec? and ho woften is the asus ahrdawrd faililgn?'
  a="$(CLAUDE_CODE_SESSION_ID=sid-1 "$AGENT_ASK" post --project demo --options "$opts" --recommend start 'may an agent make the cluster refuse pods with no request?')"
  b="$(CLAUDE_CODE_SESSION_ID=sid-1 "$AGENT_ASK" post --project demo --options "$opts" 'and the same for the other cluster?')"
  printf '{"rows":[{"project":"demo","id":"dm-1","state":"open","tags":["ask/%s"]}]}\n' "$(tr A-Z a-z <<<"$a")" > "$NOTES_FIXTURE/board.json"
  n="$(find "$(dirname "$(ask_file "$a")")" -name '*.md' | wc -l)"
  run "$AGENT_ASK" settle-session sid-1 answered "$msg"
  assert_success
  assert_output --partial "ask $a ("
  assert_output --partial "stays pending: an open board row is gated on its answer"
  assert_output --partial "agent-ask answer --by human --quote '<their words>' $a <one of: start, leave>"
  run "$AGENT_ASK" show "$a"
  assert_line 'status: pending'
  assert_line 'answer: '
  [ "$(find "$(dirname "$(ask_file "$a")")" -name '*.md' | wc -l)" -eq "$n" ]
  # Negative control: the session's other ask, which no row waits on, is cancelled as before.
  run "$AGENT_ASK" show "$b"
  assert_line 'status: cancelled'
  # A board that cannot be read keeps the ask, the side that loses no ask.
  rm "$NOTES_FIXTURE/board.json"
  b="$(CLAUDE_CODE_SESSION_ID=sid-2 "$AGENT_ASK" post --project demo --options "$opts" 'and a third?')"
  run "$AGENT_ASK" settle-session sid-2 answered "thanks"
  assert_output --partial "stays pending: the board could not be read"
  run "$AGENT_ASK" show "$b"
  assert_line 'status: pending'
}

@test "settle-session: a free-text ask takes a statement as its answer, a question or slash command only closes it" {
  local a msg
  # 2026-11-03 "were you going to post which ones i could close out" became the answer to a runner-pool ask.
  for msg in "were you going to post which ones i could close out" "whats going on here" "ok, but is it safe?" "/one-shot do the next row" "why"; do
    a="$(CLAUDE_CODE_SESSION_ID=sid-1 post demo 'which runner pool?')"
    "$AGENT_ASK" settle-session sid-1 answered "$msg"
    run "$AGENT_ASK" show "$a"
    assert_line 'status: cancelled'
    assert_line "closed_reason: replied in session: $msg"
    assert_line 'answer: '
  done
  # Negative controls: a statement, a path and a question-word prefix of a longer word still answer.
  for msg in "the big pool, ci-x" "/mnt/nas/builds" "whichever is free" "however you like"; do
    a="$(CLAUDE_CODE_SESSION_ID=sid-1 post demo 'which runner pool?')"
    "$AGENT_ASK" settle-session sid-1 answered "$msg"
    run "$AGENT_ASK" show "$a"
    assert_line 'status: answered'
    assert_line "answer: in session: $msg"
    assert_line "answer_note: in session: $msg"   # the in-chat mark fleet-bench's ask load reads
  done
}

@test "settle-session closes only that session's pending asks" {
  local mine other done_
  done_="$(CLAUDE_CODE_SESSION_ID=sid-1 post demo 'old?')"
  "$AGENT_ASK" answer "$done_" yes 2>/dev/null
  mine="$(CLAUDE_CODE_SESSION_ID=sid-1 post demo 'merge it?')"
  other="$(CLAUDE_CODE_SESSION_ID=sid-2 post demo 'ship it?')"
  run "$AGENT_ASK" settle-session sid-1 answered "yes, go ahead"
  assert_success
  run "$AGENT_ASK" show "$mine"
  assert_line 'status: answered'
  assert_line 'answer: in session: yes, go ahead'
  # Negative controls: another session's ask stays pending, an answered one keeps its answer.
  run "$AGENT_ASK" show "$other"
  assert_line 'status: pending'
  run "$AGENT_ASK" show "$done_"
  assert_line 'answer: yes'
  # Only the human typing settles an ask; there is no session-end close any more.
  run "$AGENT_ASK" settle-session sid-2 stale "session ended (exit)"
  assert_failure 2
  run "$AGENT_ASK" show "$other"
  assert_line 'status: pending'
  run "$AGENT_ASK" settle-session sid-2 bogus
  assert_failure 2
}

# set_ask <question>: a pending ask whose option off sets pace.PACE_SLACK_PCT to 0.
set_ask() {
  "$AGENT_ASK" post --project demo --options 'off=stop release rows|keep=leave them on' \
    --set 'pace.PACE_SLACK_PCT=0|' "$1"
}

@test "answer: the human's pick of an option with a set: applies it, by agent-web from its route; other answers set nothing" {
  local a b c
  unset CLAUDE_CODE_SESSION_ID CLAUDECODE CODEX_THREAD_ID GEMINI_CLI OPENCODE AGENT_QUEUE_ITEM
  # agent-web runs agent-ask with AGENT_AUDITED its own pid (hub_core System); here the test shell is that parent.
  a="$(set_ask 'stop release rows?')"
  AGENT_AUDITED=$BASHPID "$AGENT_ASK" answer "$a" keep 2>/dev/null
  run "$AGENT_ASK" show "$a"; assert_line 'answer: keep'
  run grep -c '^pace\.PACE_SLACK_PCT|' "$SETTINGS_OVERRIDES"; assert_output 0
  b="$(set_ask 'stop release rows now?')"
  AGENT_AUDITED=$BASHPID "$AGENT_ASK" answer "$b" off 2>/dev/null
  run "$AGENT_ASK" show "$b"; assert_line 'answer: off'; assert_line 'answered_by: human'
  run grep '^pace\.PACE_SLACK_PCT|' "$SETTINGS_OVERRIDES"
  assert_output --regexp "^pace\.PACE_SLACK_PCT\|0\|[0-9]+\|\|agent-web \(ask $b\)$"
  run jq -r 'select(.key == "pace.PACE_SLACK_PCT") | "\(.op) \(.value) \(.by)"' "$(dirname "$SETTINGS_OVERRIDES")/history.jsonl"
  assert_output "set 0 agent-web (ask $b)"
  # A second click on an ask already answered moves no setting: the answer stands and no override
  # is recorded.
  : > "$SETTINGS_OVERRIDES"
  run --separate-stderr env AGENT_AUDITED=$BASHPID "$AGENT_ASK" answer "$a" off
  assert_failure 1
  [[ "$stderr" == *"$a is answered already, so its option off does not set pace.PACE_SLACK_PCT now"* ]] || fail "$stderr"
  run "$AGENT_ASK" show "$a"; assert_line 'status: answered'; assert_line 'answer: keep'
  run grep -c '^pace\.PACE_SLACK_PCT|' "$SETTINGS_OVERRIDES"; assert_output 0
  # A refused set leaves the ask pending and says so.
  c="$(set_ask 'stop release rows again?')"
  run --separate-stderr env AGENT_ASK_SETTINGS_CMD=false "$AGENT_ASK" answer "$c" off
  assert_failure 1
  [[ "$stderr" == *"$c is still pending: its option off sets pace.PACE_SLACK_PCT to 0"* ]] || fail "$stderr"
  run "$AGENT_ASK" show "$c"; assert_line 'status: pending'
  # Only the human answers it: an agent's answer is refused, and the judge holds it with no call.
  run --separate-stderr env AGENT_QUEUE_ITEM=ar-1 "$AGENT_ASK" answer "$c" off
  assert_failure 4
  [[ "$stderr" == *"needs the human ("*"sets pace.PACE_SLACK_PCT on its answer, which only the human gives"* ]] || fail "$stderr"
  fake_judge "$(score reversible)"
  "$AGENT_ASK" judge "$c" 2>/dev/null
  run "$AGENT_ASK" show "$c"; assert_line 'judge: human'; assert_line 'status: pending'
  [ ! -s "$BATS_TEST_TMPDIR/judge.calls" ] || fail "the judge was called on a set: ask"
  run grep -c '^pace\.PACE_SLACK_PCT|' "$SETTINGS_OVERRIDES"; assert_output 0
}

@test "settle-session: a chat pick of an option with a set: leaves the ask pending, since the session cannot apply it" {
  local a
  a="$(CLAUDE_CODE_SESSION_ID=sid-9 set_ask 'stop release rows from chat?' 2>/dev/null)"
  # A message that picks no option is no cancel either: the ask waits for the human's click.
  run "$AGENT_ASK" settle-session sid-9 answered "ok thanks, can you wind down"
  assert_output --partial "ask $a (\"stop release rows from chat?\") stays pending: some of its options set a setting only the human applies"
  run "$AGENT_ASK" show "$a"; assert_line 'status: pending'
  # A mention of an option keeps the line that says how to relay a pick made in chat.
  run "$AGENT_ASK" settle-session sid-9 answered "what does keep do?"
  assert_output --partial "names its option 'keep' but does not pick it"
  run "$AGENT_ASK" show "$a"; assert_line 'status: pending'
  run "$AGENT_ASK" settle-session sid-9 answered "off"
  assert_output --partial "ask $a stays pending: its option off sets pace.PACE_SLACK_PCT to 0, which only the human applies"
  run "$AGENT_ASK" show "$a"; assert_line 'status: pending'
  run grep -c '^pace\.PACE_SLACK_PCT|' "$SETTINGS_OVERRIDES"; assert_output 0
  # nor does a session relay that pick, proof or not
  relay_fixture answer 'off' "Ask $a: stop release rows?"
  run --separate-stderr env CLAUDE_CODE_SESSION_ID=sid-r "$AGENT_ASK" answer --by human --quote 'off' "$a" off
  assert_failure 1
  [[ "$stderr" == *"ask $a stays pending: its option off sets pace.PACE_SLACK_PCT to 0"* ]] || fail "$stderr"
  run "$AGENT_ASK" show "$a"; assert_line 'status: pending'
  # an option that sets nothing is a plain answer
  "$AGENT_ASK" settle-session sid-9 answered "keep"
  run "$AGENT_ASK" show "$a"; assert_line 'answer: keep'; assert_line 'answered_by: human'
}

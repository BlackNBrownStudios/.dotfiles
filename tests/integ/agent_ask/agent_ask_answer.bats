#!/usr/bin/env bats
# agent-ask answer: the answer by agent or human, --quote and said, return, settle-session replies, and the asks a queue item holds.
# One file per ask at ~/.agent/asks/{project}/{id}.md, flat `key: value`; HOME is sandboxed, so ASKS_ROOT lands inside the test tmpdir.
# The setup and helpers are in common.bash beside it.
# shard-seconds: 25 (split from the old agent_ask.bats, pro rata to its lines; an estimate, never measured)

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

# An attended session relays the human's answer with proof: its own transcript (agent-panel human,
# stubbed from a fixture here, tested on real lines in agent-core), never the agent's say-so.
relay_fixture() { # <kind> <text> <shown>
  mkdir -p "$HOME/.claude/projects/p"; : > "$HOME/.claude/projects/p/sid-r.jsonl"
  jq -nc --arg k "$1" --arg t "$2" --arg s "$3" '{at:"2026-11-24T10:00:00Z",kind:$k,text:$t,shown:$s}' > "$NOTES_FIXTURE/agent-panel.human"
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

@test "answer --quote: refused unless the transcript proves it, and the ask stays pending" {
  local id; id="$(post demo 'park 611 rows?')"
  relay_fixture answer 'Park them' "Ask $id: park the 611 rows?"
  # Their words are not in the transcript.
  run env CLAUDE_CODE_SESSION_ID=sid-r "$AGENT_ASK" answer --by human --quote 'merge it' "$id" park
  assert_failure 1; assert_output --partial 'contain: merge it'
  refute_output --partial "line per ask"
  # The quote is there but the session showed another ask: a plain ask still takes it (an upfront "do it"
  # covers asks shown later), and one at the human floor does not (ar-7270).
  export AGENT_ASK_PROMPT="$REPO_ROOT/.config/agent-ask/policy.md"
  local fl; fl="$("$AGENT_ASK" post --project demo --options 'go=go|no=no' 'change the ask-judge policy?')"
  relay_fixture typed 'do it' 'Ask zzzzzz: park something else?'
  run env CLAUDE_CODE_SESSION_ID=sid-r "$AGENT_ASK" answer --by human --quote 'do it' "$fl" go
  assert_failure 1; assert_output --partial 'is in neither what the human was shown nor their words'
  run "$AGENT_ASK" show "$fl"; assert_line 'status: pending'; refute_output --partial 'relayed'
  relay_fixture typed 'do it' "Ask $fl: change the ask-judge policy? go or no"
  run env CLAUDE_CODE_SESSION_ID=sid-r "$AGENT_ASK" answer --by human --quote 'do it' "$fl" go
  assert_success
  unset AGENT_ASK_PROMPT
  local pl; pl="$("$AGENT_ASK" post --project demo --options 'park=park them|wait=wait for CI' 'park or wait?')"
  relay_fixture typed 'do it' 'Ask zzzzzz: park something else?'
  run env CLAUDE_CODE_SESSION_ID=sid-r "$AGENT_ASK" answer --by human --quote 'do it' "$pl" park
  assert_success
  relay_fixture answer 'Park them' "Ask $id: park the 611 rows?"
  # No human entry after the ask (agent-panel prints nothing and exits 1): refused.
  rm "$NOTES_FIXTURE/agent-panel.human"
  run env CLAUDE_CODE_SESSION_ID=sid-r "$AGENT_ASK" answer --by human --quote 'park them' "$id" park
  assert_failure 1
  # A dispatched session never relays, even with matching proof (#3152 stays).
  relay_fixture answer 'Park them' "Ask $id: park?"
  run env CLAUDE_CODE_SESSION_ID=sid-r AGENT_QUEUE_ITEM=ar-1 "$AGENT_ASK" answer --by human --quote 'park them' "$id" park
  assert_failure 1; assert_output --partial 'no human at it'
  refute_output --partial "line per ask"
  # --quote with no --by human, or from a board, is a usage error; a bare --by human stays refused.
  run env CLAUDE_CODE_SESSION_ID=sid-r "$AGENT_ASK" answer --quote 'park them' "$id" park
  assert_failure 2
  run "$AGENT_ASK" answer --by human --quote 'park them' "$id" park
  assert_failure 2
  run env CLAUDE_CODE_SESSION_ID=sid-r "$AGENT_ASK" answer --by human "$id" park
  assert_failure 2; assert_output --partial 'relays their words with --by human --quote'
  run "$AGENT_ASK" show "$id"; assert_line 'status: pending'; refute_output --partial 'relayed'
  # The words must come with an answer, be 3+ characters (or the whole message), and, on an ask
  # with options, the answer must be one of them.
  relay_fixture answer 'Park them' "Ask $id: park?"
  run env CLAUDE_CODE_SESSION_ID=sid-r "$AGENT_ASK" answer --by human --quote 'park them' "$id"
  assert_failure 1; assert_output --partial 'no answer given'
  run env CLAUDE_CODE_SESSION_ID=sid-r "$AGENT_ASK" answer --by human --quote 'pa' "$id" park
  assert_failure 1
  id="$("$AGENT_ASK" post --project demo --options 'park=park them|wait=wait for CI' 'park or wait?')"
  relay_fixture answer 'Park them' "Ask $id: park or wait?"
  run env CLAUDE_CODE_SESSION_ID=sid-r "$AGENT_ASK" answer --by human --quote 'park them' "$id" 'merge past red'
  assert_failure 1; assert_output --partial "names none (or more than one) of ask $id's options"
  refute_output --partial "line per ask"
  # Words that name another option pick that one, not this.
  relay_fixture answer 'wait for CI' "Ask $id: park or wait?"
  run env CLAUDE_CODE_SESSION_ID=sid-r "$AGENT_ASK" answer --by human --quote 'wait for CI' "$id" park
  assert_failure 1; assert_output --partial "does not pick 'park'"
  refute_output --partial "line per ask"
  run "$AGENT_ASK" show "$id"; assert_line 'status: pending'; refute_output --partial 'relayed'
  # A fragment of a longer message that names the option does not pick it when the whole message names another.
  relay_fixture answer "don't park them, wait for CI" "Ask $id: park or wait?"
  run env CLAUDE_CODE_SESSION_ID=sid-r "$AGENT_ASK" answer --by human --quote 'park them' "$id" park
  assert_failure 1; assert_output --partial "whole message does not pick 'park'"
  # One message answering several asks a line each is read by the lines naming this id: another
  # line's option is not this ask's (2026-12-07: "2cwwjk return" sat in a list with "jP2iY3 drop").
  local m; m="$("$AGENT_ASK" post --project demo --options 'park=park them|wait=wait for CI' 'park or wait, again?')"
  relay_fixture answer "zzz111 wait"$'\n'"$m park"$'\n'"yyy222 wait" "Ask $m: park or wait, again?"
  run env CLAUDE_CODE_SESSION_ID=sid-r "$AGENT_ASK" answer --by human --quote "$m park" "$m" park
  assert_success
  run "$AGENT_ASK" show "$m"; assert_line 'answer: park'
  # Negative control: the line naming the id picks wait, so park is refused.
  m="$("$AGENT_ASK" post --project demo --options 'park=park them|wait=wait for CI' 'park or wait, once more?')"
  relay_fixture answer "zzz111 park"$'\n'"$m wait" "Ask $m: park or wait, once more?"
  run env CLAUDE_CODE_SESSION_ID=sid-r "$AGENT_ASK" answer --by human --quote 'zzz111 park' "$m" park
  assert_failure 1
  run "$AGENT_ASK" show "$m"; assert_line 'status: pending'
  # Lines naming the id that name no option are read with the rest: "<id>:" then "wait" is no park.
  relay_fixture answer "$m:"$'\n'"wait" "Ask $m: park or wait, once more?"
  run env CLAUDE_CODE_SESSION_ID=sid-r "$AGENT_ASK" answer --by human --quote "$m:" "$m" park
  assert_failure 1; assert_output --partial "whole message does not pick 'park'"
  # The option's meaning alone picks it, when its name is not in the words.
  local id2; id2="$("$AGENT_ASK" post --project demo --options 'keep=leave it as is|drop=remove it' 'keep or drop?')"
  relay_fixture answer 'Yes, leave it as is please' "Ask $id2: keep or drop?"
  run env CLAUDE_CODE_SESSION_ID=sid-r "$AGENT_ASK" answer --by human --quote 'leave it as is' "$id2" keep
  assert_success
  relay_fixture answer 'park them' "Ask $id: park or wait?"
  run env CLAUDE_CODE_SESSION_ID=sid-r "$AGENT_ASK" answer --by human --quote 'park them' "$id" park
  assert_success
  # An ask the human already answered takes no relay: it would rewrite their answer's provenance.
  run env CLAUDE_CODE_SESSION_ID=sid-r "$AGENT_ASK" answer --by human --quote 'park them' "$id" wait
  assert_failure 1; assert_output --partial 'not waiting on the human'
  run "$AGENT_ASK" show "$id"; assert_line 'answer: park'
}

# In a session the human is at, words that name no option are their answer as the session reads it,
# and the note says it was a reading; words that name the option are no reading; words that name
# another option refuse.
@test "answer --quote: words that name no option record the session's reading, and the note says so" {
  local id; id="$("$AGENT_ASK" post --project demo --options 'park=park them|wait=wait for CI' 'park or wait?')"
  relay_fixture typed 'yes or no is fine, go off your recs thanks' "Ask $id: park or wait? My pick: park."
  run env CLAUDE_CODE_SESSION_ID=sid-r "$AGENT_ASK" answer --by human --quote 'go off your recs' "$id" park
  assert_success
  run "$AGENT_ASK" show "$id"; assert_line 'answer: park'; assert_line 'answered_by: human'
  assert_output --partial "answer_note: relayed in session sid-r: the session's reading of their words as 'park': go off your recs"
  # Negative control: words naming the other option are no reading of park.
  local id2; id2="$("$AGENT_ASK" post --project demo --options 'park=park them|wait=wait for CI' 'park or wait?')"
  relay_fixture typed 'go off your recs, but wait for CI' "Ask $id2: park or wait?"
  run env CLAUDE_CODE_SESSION_ID=sid-r "$AGENT_ASK" answer --by human --quote 'go off your recs' "$id2" park
  assert_failure 1; assert_output --partial "whole message does not pick 'park'"
  run "$AGENT_ASK" show "$id2"; assert_line 'status: pending'
  # A fragment of an entry that names park is the human's pick, not the session's reading.
  local id3; id3="$("$AGENT_ASK" post --project demo --options 'park=park them|wait=wait for CI' 'park or wait?')"
  relay_fixture typed 'go off your recs and park it' "Ask $id3: park or wait?"
  run env CLAUDE_CODE_SESSION_ID=sid-r "$AGENT_ASK" answer --by human --quote 'go off your recs' "$id3" park
  assert_success
  run "$AGENT_ASK" show "$id3"; assert_line 'answer: park'
  assert_output --partial 'answer_note: relayed in session sid-r: go off your recs'
  refute_output --partial "session's reading"
}

# An agent answers what does not need the human, and its answer releases what the ask holds
# (2026-11-23: routine retry asks held 40+ rows on the human's list).
@test "answer: an agent answer releases a held ask; an approval, a human-only ask and one at the human floor stay the human's" {
  local opts='go=run it now|later=run it later' a b c d e
  export AGENT_ASK_QUEUE_CMD="$REPO_ROOT/.local/bin/agent-queue"
  a="$("$AGENT_ASK" post --project demo --options "$opts" 'item held?')"
  AQ="$AGENT_ASK_QUEUE_CMD" legacy held "tags: ask:$a=go" --project demo "the next phase" >/dev/null
  run "$AGENT_ASK_QUEUE_CMD" gate --json "ask/$a/go"
  [[ "$output" == *'"state":"pending"'* ]]
  run env AGENT_QUEUE_ITEM=ar-1 "$AGENT_ASK" answer "$a" go
  assert_success
  run "$AGENT_ASK" show "$a"; assert_line 'status: answered'; assert_line 'answered_by: agent'
  run "$AGENT_ASK_QUEUE_CMD" gate --json "ask/$a/go"
  [[ "$output" == *'"state":"clear"'* ]]
  # An approval is the human's: refused, still pending.
  b="$("$AGENT_ASK" post --project demo --kind approval --options "$opts" 'approve the plan?')"
  run env CLAUDE_CODE_SESSION_ID=sid-9 "$AGENT_ASK" answer "$b" go
  assert_failure 1
  assert_output --partial "$b needs the human (it is an approval)"
  run "$AGENT_ASK" show "$b"; assert_line 'status: pending'
  # An ask the judge marked human-only is the human's.
  c="$("$AGENT_ASK" post --project demo --options "$opts" 'rotate the key?')"
  printf 'judge_human_only: true\n' >> "$(ask_file "$c")"
  run env AGENT_QUEUE_ITEM=ar-1 "$AGENT_ASK" answer "$c" go
  assert_failure 1
  assert_output --partial "$c needs the human (the judge marked it human-only)"
  # An ask the judge sent to the human is the human's (ar-5156: MVGdCe was answered "merge" by an agent).
  d="$("$AGENT_ASK" post --project demo --options "$opts" 'approve the look?')"
  printf 'judge: human\njudge_reason: a taste call.\n' >> "$(ask_file "$d")"
  run env CLAUDE_CODE_SESSION_ID=sid-9 "$AGENT_ASK" answer "$d" go
  assert_failure 1
  assert_output --partial "$d needs the human (the judge sent it to the human: a taste call)"
  run "$AGENT_ASK" show "$d"; assert_line 'status: pending'
  # Negative control: an ask the judge would answer itself still takes an agent's answer.
  e="$("$AGENT_ASK" post --project demo --options "$opts" 'retry it?')"
  printf 'judge: take-recommend\n' >> "$(ask_file "$e")"
  run env CLAUDE_CODE_SESSION_ID=sid-9 "$AGENT_ASK" answer "$e" go
  assert_success
  run "$AGENT_ASK" show "$e"; assert_line 'status: answered'; assert_line 'answered_by: agent'
  # Negative control: the human's answer to an approval still lands.
  run "$AGENT_ASK" answer "$b" go
  assert_success
  run "$AGENT_ASK" show "$b"; assert_line 'answered_by: human'
}

# An agent answer given before `answer` refused it goes back to the human (ar-5156).
@test "return: an agent's answer to an ask only the human answers is pending again, the answer kept" {
  local opts='merge=land it|change=hold it' a b c g h id
  a="$("$AGENT_ASK" post --project demo --options "$opts" --recommend change 'approve the look?')"
  b="$("$AGENT_ASK" post --project demo --options "$opts" 'land it?')"
  c="$("$AGENT_ASK" post --project demo --options "$opts" 'merge it?')"
  g="$("$AGENT_ASK" post --project demo --options "$opts" 'ship it?')"
  h="$("$AGENT_ASK" post --project demo --options "$opts" 'approve this one?')"
  for id in "$a" "$b" "$c" "$g"; do "$AGENT_ASK" answer --by agent "$id" merge 2>/dev/null; done
  "$AGENT_ASK" answer "$h" merge 2>/dev/null
  # The judge's verdict landed after the agent's answer: the human's for a and h, the judge's own
  # for c, and for g answerable with no option to take (grounded), which an agent may answer.
  printf 'judge: human\njudge_rule: knowledge\n' >> "$(ask_file "$a")"; printf 'judge: human\n' >> "$(ask_file "$h")"
  printf 'judge_human_only: true\n' >> "$(ask_file "$b")"; printf 'judge: take-recommend\n' >> "$(ask_file "$c")"
  printf 'judge: human\njudge_rule: grounded\n' >> "$(ask_file "$g")"
  # An answer still being delivered is left until that is done.
  run "$AGENT_ASK" return "$a"
  assert_failure 1
  assert_output --partial "$a's answer is still being delivered"
  for id in "$a" "$b" "$c" "$g" "$h"; do sed -i 's/^delivery: queued$/delivery: done/' "$(ask_file "$id")"; done
  printf 'resumed_at: 2026-11-24T10:00:00-0800\n' >> "$(ask_file "$a")"
  run "$AGENT_ASK" return --refused --dry-run
  assert_success
  assert_line "demo	$a	the judge sent it to the human"
  assert_line "demo	$b	the judge marked it human-only"
  for id in "$c" "$g" "$h"; do refute_output --partial "$id"; done
  run "$AGENT_ASK" show "$a"; assert_line 'status: answered'
  run "$AGENT_ASK" return --refused "$a"
  assert_success
  assert_equal "$(grep -c "	$a	" <<<"$output")" 1
  run "$AGENT_ASK" show "$a"
  assert_line 'status: pending'; assert_line 'agent_answer: merge'; assert_line 'recommend: change'
  refute_line --partial 'answered_by:'; refute_line --regexp '^answer: '; refute_line --partial 'delivery:'
  refute_line --partial 'resumed_at:'
  # The agent's answer is never a recommendation the judge could take.
  run "$AGENT_ASK" show "$b"; assert_line 'status: pending'; assert_line 'agent_answer: merge'; refute_line 'recommend: merge'
  run "$AGENT_ASK" list --all --pending
  assert_output --partial "$a"; assert_output --partial "$b"
  # Negative controls: an ask the agent may answer, and the human's own answer, stay answered.
  for id in "$c" "$g"; do run "$AGENT_ASK" show "$id"; assert_line 'status: answered'; assert_line 'answered_by: agent'; done
  run "$AGENT_ASK" show "$h"; assert_line 'status: answered'; assert_line 'answered_by: human'
  run "$AGENT_ASK" return "$c"
  assert_failure 1
  assert_output --partial "$c takes an agent's answer"
  # A returned ask still refuses the agent; the human's answer lands.
  run env CLAUDE_CODE_SESSION_ID=sid-9 "$AGENT_ASK" answer "$a" merge
  assert_failure 1
  run "$AGENT_ASK" answer "$a" change
  assert_success
  run "$AGENT_ASK" show "$a"; assert_line 'answered_by: human'; assert_line 'answer: change'
}

@test "an attended session files its ask and sees it in its pane, with no page per ask" {
  # 2026-10-28: agent-27 asked only in the conversation and waited unflagged; the ask file is
  # the one record every board and the phone read.
  CLAUDE_CODE_SESSION_ATTENDED=1 CLAUDE_CODE_SESSION_ID=sid-1 run --separate-stderr \
    "$AGENT_ASK" post --project demo --options 'now=merge now|later=merge after review' --recommend later 'merge it?'
  assert_success
  local id="$output"
  [ -f "$HOME/.agent/asks/demo/$id.md" ]
  [[ "$stderr" == *"asking you  demo . "*"$id"* ]]
  [[ "$stderr" == *"merge it?"* ]]
  [[ "$stderr" == *"  1  now"* ]]
  [[ "$stderr" == *"  2  later  merge after review  (recommended)"* ]]
  [[ "$stderr" == *"never on 'filed as ask $id'"* ]]
  ! grep -q '^agent-notify' "$NOTES_FIXTURE/calls.log"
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

# 2026-12-06 (ar-7791): "ok waht happenenig? still many rows.. seesm liike queu eis low?" was
# recorded as option rows of the decision sheet ZxtnXD.
@test "settle-session: an option named inside a question or a sentence is no pick and leaves the ask pending; a bare option or card number answers" {
  local opts='all=take every row|rows=row by row|edit=change some' id msg
  for msg in "ok waht happenenig? still many rows.. seesm liike queu eis low?" \
             "still many rows. seems like the queue is low" "not rows" "2 more rows left"; do
    id="$(CLAUDE_CODE_SESSION_ID=sid-1 "$AGENT_ASK" post --project demo --options "$opts" --recommend all 'take the sheet?')"
    run --separate-stderr "$AGENT_ASK" settle-session sid-1 answered "$msg"
    assert_success
    assert_output --partial "ask $id ("
    assert_output --partial "stays pending: the message just sent names its option 'rows' but does not pick it"
    run "$AGENT_ASK" show "$id"
    assert_line 'status: pending'
    assert_line 'answer: '
    "$AGENT_ASK" cancel "$id" 2>/dev/null
  done
  # Negative controls: the option alone, its card number, or the option leading a clause answers.
  for msg in "rows" "2" "Rows." "option 2" "i'd pick rows" "rows, but skip hc-507" "thanks for the sheet. rows" \
             "i think rows" "use rows"; do
    id="$(CLAUDE_CODE_SESSION_ID=sid-1 "$AGENT_ASK" post --project demo --options "$opts" --recommend all 'take the sheet?')"
    "$AGENT_ASK" settle-session sid-1 answered "$msg"
    run "$AGENT_ASK" show "$id"
    assert_line 'status: answered'
    assert_line 'answer: rows'
    assert_line 'answered_by: human'
  done
  # An option holding a dot stays whole, and a decimal is no card number.
  id="$(CLAUDE_CODE_SESSION_ID=sid-1 "$AGENT_ASK" post --project demo --options '0.5.3=the first tag|0.5.4=the next tag' 'which tag?')"
  "$AGENT_ASK" settle-session sid-1 answered "ok 0.5.3"
  run "$AGENT_ASK" show "$id"; assert_line 'answer: 0.5.3'
  id="$(CLAUDE_CODE_SESSION_ID=sid-1 "$AGENT_ASK" post --project demo --options "$opts" 'take the sheet?')"
  "$AGENT_ASK" settle-session sid-1 answered "ok 1.5" >/dev/null
  run "$AGENT_ASK" show "$id"; assert_line 'status: cancelled'; assert_line 'answer: '
  # A number past the last option, and a message naming no option, still cancel as before.
  for msg in "4" "how is the queue"; do
    id="$(CLAUDE_CODE_SESSION_ID=sid-1 "$AGENT_ASK" post --project demo --options "$opts" 'take the sheet?')"
    "$AGENT_ASK" settle-session sid-1 answered "$msg" >/dev/null
    run "$AGENT_ASK" show "$id"
    assert_line 'status: cancelled'
  done
}

# 2026-11-07: dotfiles-agent-10 blanked its session id to post three gates past this check, so
# none of them had an owner and the panel said no session owned them.
@test "post: one open question per session, not counting an ask a queue item holds" {
  local opts='go=run it now|later=run it later' a b
  export AGENT_ASK_QUEUE_CMD="$REPO_ROOT/.local/bin/agent-queue"
  a="$(CLAUDE_CODE_SESSION_ID=sid-1 "$AGENT_ASK" post --project demo --options "$opts" 'first?')"
  # Negative control: held by nothing, it still refuses a second.
  run env CLAUDE_CODE_SESSION_ID=sid-1 "$AGENT_ASK" post --project demo --options "$opts" 'second?'
  assert_failure
  assert_output --partial "already has pending ask $a"
  AQ="$AGENT_ASK_QUEUE_CMD" legacy held "tags: ask:$a=go" --project demo "the next phase" >/dev/null
  b="$(CLAUDE_CODE_SESSION_ID=sid-1 "$AGENT_ASK" post --project demo --options "$opts" 'second?')"
  run "$AGENT_ASK" show "$b"
  assert_line 'claude_session: sid-1'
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
  "$AGENT_ASK" cancel "$b" 2>/dev/null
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

@test "answer: a dead-end answer on a repo with no sheet of its own files its row on the project_board board" {
  sandbox_runner_on ask-resume
  registry
  printf '%s\n' '{"trackers":{"dotfiles":{"owner":"agent-runtime"},"agent-runtime":{"repo":"dotfiles","lab":"x"}}}' > "$PROJECT_MAP_FILE"
  local id; id="$("$AGENT_ASK" post --project dotfiles --options 'go=run it|later=wait' 'free?')"
  "$AGENT_ASK" answer "$id" later 2>/dev/null; "$AGENT_ASK" deliver --all 2>/dev/null
  assert_called 'notes ptask agent-runtime --agent add'
  assert_called "chore(ask): free? -> answered: later (ask $id)"
  refute grep -q 'ptask dotfiles --agent add' "$NOTES_FIXTURE/calls.log"
}

@test "answer: the judge's answer to an ask queue items hold releases them like the human's" {
  sandbox_runner_on ask-resume
  export AGENT_ASK_QUEUE_CMD="$REPO_ROOT/.local/bin/agent-queue"
  local a
  a="$("$AGENT_ASK" post --project demo --options 'go=run it now|later=run it later' 'held?')"
  AQ="$AGENT_ASK_QUEUE_CMD" legacy held "tags: ask:$a=go+later" --project demo "the next phase" >/dev/null
  [ -n "$("$AGENT_ASK_QUEUE_CMD" show held --json | jq -r '.hold // empty')" ] || fail "the pending ask did not hold the item"
  "$AGENT_ASK" answer --by judge "$a" go 2>/dev/null; "$AGENT_ASK" deliver --all 2>/dev/null
  [ -z "$("$AGENT_ASK_QUEUE_CMD" show held --json | jq -r '.hold // empty')" ] || fail "a judge answer left the item held"
}

# ar-6242: VZtnyM's answer ran its reopen resume, which deferred to a board row held on the ask, and
# the asker's own waiting item ar-5519 sat 11 hours unstarted until a session requeued it by hand.
@test "answer: each waiting item the ask names goes back to the queue with the decision; a live or still-asking one stays" {
  sandbox_runner_on ask-resume
  export FLEET_DISPATCH_DIR="$SANDBOX/dispatch"
  export AGENT_ASK_QUEUE_CMD="$REPO_ROOT/.local/bin/agent-queue"
  local AQ="$AGENT_ASK_QUEUE_CMD" id task s
  waiting_item() {
    local slug="$1" sid; shift
    "$AQ" add --project demo --slug "$slug" "work $slug" >/dev/null || return
    for sid; do "$AQ" claim "$slug" --sid "$sid" >/dev/null || return; done
    "$AQ" move "$slug" running >/dev/null && "$AQ" move "$slug" waiting >/dev/null
  }
  printf '#!/usr/bin/env bash\n[ "${1:-}" != caller ] || exec bash "%s/tests/helpers/stubs/agent-panel" "$@"\necho "{\\"session_id\\":\\"sid-6\\",\\"pane\\":\\"%%1\\"}"\n' "$REPO_ROOT" >"$SANDBOX/bin/agent-panel"
  chmod +x "$SANDBOX/bin/agent-panel"
  id="$(CLAUDE_CODE_SESSION_ID=sid-8 post demo 'ship it?')"
  task="$(CLAUDE_CODE_SESSION_ID=sid-5 "$AGENT_ASK" post --project demo --task named 'which way?')"
  CLAUDE_CODE_SESSION_ID=sid-9 post demo 'and the docs?' >/dev/null
  # Named by its latest session, and by the ask's task.
  waiting_item asker sid-1 sid-8
  waiting_item named sid-2
  # Negative controls: one the asks do not name, one another pending ask still names, one with a live
  # session, one the asking session worked before another, and the asker's of an ask that names a task.
  waiting_item stranger sid-3
  waiting_item asking sid-9 sid-8
  waiting_item live sid-6 sid-8
  waiting_item history sid-8 sid-4
  waiting_item tasked sid-5
  # A session a shared blocker attached to the task ask goes back with it (join_blocker's line).
  printf 'claude_session: sid-10\n' >> "$(ask_file "$task")"
  waiting_item joined sid-10
  # Named by the item itself: its ask: field, or the ask: tag a requeue --ask hold kept when reap parked it (ar-7309).
  waiting_item fielded sid-11; "$AQ" set fielded ask="$id" >/dev/null
  waiting_item swept sid-12; "$AQ" set swept "tags=ask:$id" >/dev/null
  "$AGENT_ASK" answer "$id" go 2>/dev/null; "$AGENT_ASK" answer "$task" left 2>/dev/null
  "$AGENT_ASK" deliver --all 2>/dev/null
  for s in asker:"$id" named:"$task" joined:"$task" fielded:"$id" swept:"$id"; do
    run "$AQ" show "${s%%:*}" --json
    assert_equal "${s%%:*} $(jq -r .state <<<"$output")" "${s%%:*} queued"
    [[ " $(jq -r .tags <<<"$output") " == *" ask:${s#*:} "* ]] || fail "${s%%:*} went back without the ask:${s#*:} tag its brief reads the decision from"
  done
  for s in stranger asking live history tasked; do
    assert_equal "$s $("$AQ" show "$s" --json | jq -r .state)" "$s waiting"
  done
  # The requeued item covers its own session only: reopen leaves sid-8 to the queue, not every session.
  run "$AGENT_ASK" reopen "$id"
  assert_success
  assert_output --partial "session sid-8's queue item holds it"
  run "$AGENT_ASK" show "$id"
  assert_line --partial 'back in the queue'
  assert_not_called 'chore(ask)'
  [ -s "$FLEET_DISPATCH_DIR/.wake" ] || fail "the requeue wrote no dispatch wake"
}

# ar-8356: live_row read a failed `agent-panel list` as a dead session, so an item whose worker was only unseen went back to the queue.
@test "answer: a waiting item whose session the panel could not show stays waiting; one it showed gone goes back" {
  sandbox_runner_on ask-resume
  export FLEET_DISPATCH_DIR="$SANDBOX/dispatch"
  export AGENT_ASK_QUEUE_CMD="$REPO_ROOT/.local/bin/agent-queue"
  local AQ="$AGENT_ASK_QUEUE_CMD" unseen gone
  printf '#!/usr/bin/env bash\n[ "${1:-}" != caller ] || exec bash "%s/tests/helpers/stubs/agent-panel" "$@"\n[ "${1:-}" = list ] && [ -f "$NOTES_FIXTURE/unread" ] && exit 3\nexit 0\n' "$REPO_ROOT" >"$SANDBOX/bin/agent-panel"
  chmod +x "$SANDBOX/bin/agent-panel"
  unseen="$(CLAUDE_CODE_SESSION_ID=sid-8 post demo 'ship it?')"
  gone="$(CLAUDE_CODE_SESSION_ID=sid-9 post demo 'and the docs?')"
  local slug sid
  for slug in unseen-item:sid-1:"$unseen" gone-item:sid-2:"$gone"; do
    IFS=: read -r name sid ask <<<"$slug"
    "$AQ" add --project demo --slug "$name" "work $name" >/dev/null
    "$AQ" claim "$name" --sid "$sid" >/dev/null
    "$AQ" move "$name" running >/dev/null; "$AQ" move "$name" waiting >/dev/null
    "$AQ" set "$name" ask="$ask" >/dev/null
  done
  : >"$NOTES_FIXTURE/unread"
  "$AGENT_ASK" answer "$unseen" go 2>/dev/null
  "$AGENT_ASK" deliver --all 2>/dev/null
  assert_equal "$("$AQ" show unseen-item --json | jq -r .state)" waiting
  # The whole delivery waits: no board row and no resume for a session that may be live.
  grep -qx 'delivery: queued' "$(ask_file "$unseen")"
  assert_not_called 'chore(ask)'
  # Positive control: with a panel that reads, both items whose sessions are gone go back.
  rm "$NOTES_FIXTURE/unread"
  "$AGENT_ASK" answer "$gone" go 2>/dev/null
  "$AGENT_ASK" deliver --all 2>/dev/null
  assert_equal "$("$AQ" show gone-item --json | jq -r .state)" queued
  assert_equal "$("$AQ" show unseen-item --json | jq -r .state)" queued
  grep -qx 'delivery: done' "$(ask_file "$unseen")"
}

# ar-8356 (validate-ar-8356-b1874139): an ask naming its item by task, with no session of its own, had no
# session to wait on, so its delivery ended done while requeue_waiting left the item waiting, the answer spent.
@test "answer: a task ask whose item's session the panel could not show waits, says why, and fails on the board past the cap" {
  sandbox_runner_on ask-resume
  export FLEET_DISPATCH_DIR="$SANDBOX/dispatch"
  export AGENT_ASK_QUEUE_CMD="$REPO_ROOT/.local/bin/agent-queue"
  local AQ="$AGENT_ASK_QUEUE_CMD" id capped f s
  printf '#!/usr/bin/env bash\n[ "${1:-}" != caller ] || exec bash "%s/tests/helpers/stubs/agent-panel" "$@"\n[ "${1:-}" = list ] && [ -f "$NOTES_FIXTURE/unread" ] && exit 3\nexit 0\n' "$REPO_ROOT" >"$SANDBOX/bin/agent-panel"
  chmod +x "$SANDBOX/bin/agent-panel"
  for s in tasked:sid-1 capped-item:sid-2; do
    "$AQ" add --project demo --slug "${s%%:*}" "work ${s%%:*}" >/dev/null
    "$AQ" claim "${s%%:*}" --sid "${s#*:}" >/dev/null
    "$AQ" move "${s%%:*}" running >/dev/null; "$AQ" move "${s%%:*}" waiting >/dev/null
  done
  id="$("$AGENT_ASK" post --project demo --task tasked 'which way?')"
  f="$(ask_file "$id")"
  ! grep -q '^claude_session: .' "$f" || fail "the task ask recorded a session"
  # An item with no session, named by its ask: field, would go back on its own: it waits with the unseen one,
  # so a retry finds both and the delivery never forgets one it already requeued.
  "$AQ" add --project demo --slug sessionless "work sessionless" >/dev/null
  "$AQ" move sessionless running >/dev/null; "$AQ" move sessionless waiting >/dev/null
  "$AQ" set sessionless ask="$id" >/dev/null
  : >"$NOTES_FIXTURE/unread"
  "$AGENT_ASK" answer "$id" left 2>/dev/null
  "$AGENT_ASK" deliver --all 2>/dev/null
  assert_equal "$("$AQ" show tasked --json | jq -r .state)" waiting
  assert_equal "$("$AQ" show sessionless --json | jq -r .state)" waiting
  grep -qx 'delivery: queued' "$f" || fail "the delivery did not wait on the unseen item's session: $(grep '^delivery' "$f")"
  grep -q '^delivery_wait: agent-panel list failed' "$f"
  run "$AGENT_ASK" deliver "$id"
  assert_output --partial "delivery waits: agent-panel list failed"
  refute_output --partial 'no delivery waiting'
  run "$AGENT_ASK" trace "$id"
  assert_output --partial 'waits: agent-panel list failed'
  assert_not_called 'chore(ask)'
  # Positive control: once the panel reads, the item goes back and the wait is cleared.
  rm "$NOTES_FIXTURE/unread"
  "$AGENT_ASK" deliver --all 2>/dev/null
  assert_equal "$("$AQ" show tasked --json | jq -r .state)" queued
  assert_equal "$("$AQ" show sessionless --json | jq -r .state)" queued
  grep -qx 'delivery: done' "$f"
  # the note names both requeued items, in the queue listing's order, which is no promise
  grep -qE '^delivery_note: .*(tasked, sessionless|sessionless, tasked) back in the queue' "$f" || fail "the note lost a requeued item: $(grep '^delivery_note' "$f")"
  ! grep -q '^delivery_wait_since: .' "$f" || fail "a delivery that went kept its wait"
  # A panel unread past AGENT_ASK_UNSEEN_MAX ends the delivery failed, so a board shows it with the reason.
  capped="$("$AGENT_ASK" post --project demo --task capped-item 'and the docs?')"
  : >"$NOTES_FIXTURE/unread"
  "$AGENT_ASK" answer "$capped" go 2>/dev/null
  "$AGENT_ASK" deliver --all 2>/dev/null
  grep -qx 'delivery: queued' "$(ask_file "$capped")"
  AGENT_ASK_UNSEEN_MAX=0 "$AGENT_ASK" deliver --all 2>/dev/null
  grep -qx 'delivery: failed' "$(ask_file "$capped")"
  grep -q '^delivery_note: agent-panel list failed.*reached no session' "$(ask_file "$capped")"
  assert_equal "$("$AQ" show capped-item --json | jq -r .state)" waiting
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

@test "decision: the human's answer with its meaning, and nothing before that or from the judge" {
  local id
  id="$("$AGENT_ASK" post --project demo --options 'a=take it|b=leave it' 'which one?')"
  run "$AGENT_ASK" decision "$id"
  assert_success
  assert_output ''
  "$AGENT_ASK" answer "$id" a 2>/dev/null
  run "$AGENT_ASK" decision "$id"
  assert_output 'which one? Answer: a (take it)'
  sed -i 's/^answered_by: .*/answered_by: judge/' "$HOME/.agent/asks/demo/$id.md"
  run "$AGENT_ASK" decision "$id"
  assert_output ''
}

# 2026-11-18 (ar-3091): "yes", "sure do it" and "ok go off your rec" each cancelled an ask that
# marked a recommendation, and a drain the human approved waited 12 hours.
@test "settle-session: a bare yes to an ask with a recommend answers the recommend, anything more still cancels" {
  local opts='a=drain the 110 oldest|b=keep them' id msg
  for msg in "yes" "Sure, do it!" "suer go off youre rec thansk" "ok let's do it" "yes do it rec thansk"; do
    id="$(CLAUDE_CODE_SESSION_ID=sid-1 "$AGENT_ASK" post --project demo --options "$opts" --recommend a 'drain them?')"
    run --separate-stderr "$AGENT_ASK" settle-session sid-1 answered "$msg"
    assert_output ''
    run "$AGENT_ASK" show "$id"
    assert_line 'status: answered'
    assert_line 'answer: a'
    assert_line 'answered_by: human'
    assert_line "answer_note: in session: $msg (a yes: the recommendation)"
  done
  # Negative controls: a yes with a question, a negation or words of its own (an answer to some
  # other part of the ask), and a bare yes to an ask that recommends nothing, all cancel as before.
  for msg in "yes?" "yes but wait" "ok added the login please try" "yes i have two ryzen 9s" "thanks" "no" \
             "continue" "yes kill it" "user ok" "yés"; do
    id="$(CLAUDE_CODE_SESSION_ID=sid-1 "$AGENT_ASK" post --project demo --options "$opts" --recommend a 'drain them?')"
    "$AGENT_ASK" settle-session sid-1 answered "$msg" >/dev/null
    run "$AGENT_ASK" show "$id"
    assert_line 'status: cancelled'
    assert_line 'answer: '
  done
  id="$(CLAUDE_CODE_SESSION_ID=sid-1 "$AGENT_ASK" post --project demo --options "$opts" 'drain them?')"
  "$AGENT_ASK" settle-session sid-1 answered "yes" >/dev/null
  run "$AGENT_ASK" show "$id"
  assert_line 'status: cancelled'
  # A named option still wins over the recommendation.
  id="$(CLAUDE_CODE_SESSION_ID=sid-1 "$AGENT_ASK" post --project demo --options "$opts" --recommend a 'drain them?')"
  "$AGENT_ASK" settle-session sid-1 answered "ok b" >/dev/null
  run "$AGENT_ASK" show "$id"
  assert_line 'answer: b'
  # A yes answers only the one question on screen: with two pending asks, or an ask another
  # session shares, it settles none to its recommend.
  local x y
  x="$(CLAUDE_CODE_SESSION_ID=sid-4 "$AGENT_ASK" post --project demo --options "$opts" --recommend a 'drain them?')"
  y="$(CLAUDE_CODE_SESSION_ID=sid-5 "$AGENT_ASK" post --project other --options "$opts" --recommend a 'rotate it?')"
  sed -i 's/^claude_session: .*/claude_session: sid-4/' "$HOME/.agent/asks/other/$y.md"
  "$AGENT_ASK" settle-session sid-4 answered "yes" >/dev/null
  run "$AGENT_ASK" show "$x"; assert_line 'answer: '
  run "$AGENT_ASK" show "$y"; assert_line 'answer: '
  x="$(CLAUDE_CODE_SESSION_ID=sid-6 "$AGENT_ASK" post --project demo --options "$opts" --recommend a 'drain them?')"
  printf 'claude_session: sid-7\n' >> "$HOME/.agent/asks/demo/$x.md"
  "$AGENT_ASK" settle-session sid-6 answered "yes" >/dev/null
  run "$AGENT_ASK" show "$x"; assert_line 'answer: '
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
  "$AGENT_ASK" settle-session sid-1 answered "ok thanks, can you wind down"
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

# set_ask <question>: a pending ask whose option off sets kinds.release.enabled to false.
set_ask() {
  "$AGENT_ASK" post --project demo --options 'off=stop release rows|keep=leave them on' \
    --set 'kinds.release.enabled=false|' "$1"
}

@test "answer: the human's pick of an option with a set: applies it, by agent-web from its route; other answers set nothing" {
  local a b c
  unset CLAUDE_CODE_SESSION_ID CLAUDECODE CODEX_THREAD_ID GEMINI_CLI OPENCODE AGENT_QUEUE_ITEM
  # agent-web runs agent-ask with AGENT_AUDITED its own pid (hub_core System); here the test shell is that parent.
  a="$(set_ask 'stop release rows?')"
  AGENT_AUDITED=$BASHPID "$AGENT_ASK" answer "$a" keep 2>/dev/null
  run "$AGENT_ASK" show "$a"; assert_line 'answer: keep'
  run grep -c '^kinds\.release\.enabled|' "$SETTINGS_OVERRIDES"; assert_output 0
  b="$(set_ask 'stop release rows now?')"
  AGENT_AUDITED=$BASHPID "$AGENT_ASK" answer "$b" off 2>/dev/null
  run "$AGENT_ASK" show "$b"; assert_line 'answer: off'; assert_line 'answered_by: human'
  run grep '^kinds\.release\.enabled|' "$SETTINGS_OVERRIDES"
  assert_output --regexp "^kinds\.release\.enabled\|false\|[0-9]+\|\|agent-web \(ask $b\)$"
  run jq -r 'select(.key == "kinds.release.enabled") | "\(.op) \(.value) \(.by)"' "$(dirname "$SETTINGS_OVERRIDES")/history.jsonl"
  assert_output "set false agent-web (ask $b)"
  # A second click on an ask already answered moves no setting: the answer stands and no override
  # is recorded.
  : > "$SETTINGS_OVERRIDES"
  run --separate-stderr env AGENT_AUDITED=$BASHPID "$AGENT_ASK" answer "$a" off
  assert_failure 1
  [[ "$stderr" == *"$a is answered already, so its option off does not set kinds.release.enabled now"* ]] || fail "$stderr"
  run "$AGENT_ASK" show "$a"; assert_line 'status: answered'; assert_line 'answer: keep'
  run grep -c '^kinds\.release\.enabled|' "$SETTINGS_OVERRIDES"; assert_output 0
  # A refused set leaves the ask pending and says so.
  c="$(set_ask 'stop release rows again?')"
  run --separate-stderr env AGENT_ASK_SETTINGS_CMD=false "$AGENT_ASK" answer "$c" off
  assert_failure 1
  [[ "$stderr" == *"$c is still pending: its option off sets kinds.release.enabled to false"* ]] || fail "$stderr"
  run "$AGENT_ASK" show "$c"; assert_line 'status: pending'
  # Only the human answers it: an agent's answer is refused, and the judge holds it with no call.
  run --separate-stderr env AGENT_QUEUE_ITEM=ar-1 "$AGENT_ASK" answer "$c" off
  assert_failure 1
  [[ "$stderr" == *"needs the human ("*"sets kinds.release.enabled on its answer, which only the human gives"* ]] || fail "$stderr"
  fake_judge "$(score reversible)"
  "$AGENT_ASK" judge "$c" 2>/dev/null
  run "$AGENT_ASK" show "$c"; assert_line 'judge: human'; assert_line 'status: pending'
  [ ! -s "$BATS_TEST_TMPDIR/judge.calls" ] || fail "the judge was called on a set: ask"
  run grep -c '^kinds\.release\.enabled|' "$SETTINGS_OVERRIDES"; assert_output 0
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
  assert_output --partial "ask $a stays pending: its option off sets kinds.release.enabled to false, which only the human applies"
  run "$AGENT_ASK" show "$a"; assert_line 'status: pending'
  run grep -c '^kinds\.release\.enabled|' "$SETTINGS_OVERRIDES"; assert_output 0
  # nor does a session relay that pick, proof or not
  relay_fixture answer 'off' "Ask $a: stop release rows?"
  run --separate-stderr env CLAUDE_CODE_SESSION_ID=sid-r "$AGENT_ASK" answer --by human --quote 'off' "$a" off
  assert_failure 1
  [[ "$stderr" == *"ask $a stays pending: its option off sets kinds.release.enabled to false"* ]] || fail "$stderr"
  run "$AGENT_ASK" show "$a"; assert_line 'status: pending'
  # an option that sets nothing is a plain answer
  "$AGENT_ASK" settle-session sid-9 answered "keep"
  run "$AGENT_ASK" show "$a"; assert_line 'answer: keep'; assert_line 'answered_by: human'
}

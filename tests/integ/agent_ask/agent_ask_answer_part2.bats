#!/usr/bin/env bats
# A part of agent_ask_answer.bats (see its header), split off so no part of it nears the 175 s per-file ceiling (ar-10231).

load 'common'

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
  # An ask for one protected change (consent.rs) needs its id shown too: an "ok" to something else approves no merge.
  local cl; cl="$("$AGENT_ASK" post --project demo --kind approval --options 'approve=this merges|hold=nothing merges' \
    --context 'Its lines: +a. (change 0123456789ab of o/r#7)' 'Merge o/r#7?')"
  relay_fixture typed 'ok' 'Ask zzzzzz: park something else?'
  run env CLAUDE_CODE_SESSION_ID=sid-r "$AGENT_ASK" answer --by human --quote 'ok' "$cl" approve
  assert_failure 1; assert_output --partial 'is in neither what the human was shown nor their words'
  run "$AGENT_ASK" show "$cl"; assert_line 'status: pending'
  # The gate takes a yes only to the ask as it posted it, so no agent adds a word to it.
  run "$AGENT_ASK" recommend "$cl" approve 'CI is green'
  assert_failure 2; assert_output --partial 'its words stay as they were posted'
  run "$AGENT_ASK" line "$cl" 'one more thing'
  assert_failure 2; assert_output --partial 'its words stay as they were posted'
  run "$AGENT_ASK" edit "$cl" 'Merge the runner change?'
  assert_failure 2; assert_output --partial 'its words stay as they were posted'
  run "$AGENT_ASK" show "$cl"; assert_line 'question: Merge o/r#7?'
  refute_output --partial 'CI is green'; refute_output --partial 'one more thing'
  relay_fixture typed 'ok' "Ask $cl: merge o/r#7?"
  run env CLAUDE_CODE_SESSION_ID=sid-r "$AGENT_ASK" answer --by human --quote 'ok' "$cl" approve
  assert_success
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
  assert_failure 4
  assert_output --partial "$b needs the human (it is an approval)"
  run "$AGENT_ASK" show "$b"; assert_line 'status: pending'
  # An ask the judge marked human-only is the human's.
  c="$("$AGENT_ASK" post --project demo --options "$opts" 'rotate the key?')"
  printf 'judge_human_only: true\n' >> "$(ask_file "$c")"
  run env AGENT_QUEUE_ITEM=ar-1 "$AGENT_ASK" answer "$c" go
  assert_failure 4
  assert_output --partial "$c needs the human (the judge marked it human-only)"
  # An ask the judge sent to the human is the human's (ar-5156: MVGdCe was answered "merge" by an agent).
  d="$("$AGENT_ASK" post --project demo --options "$opts" 'approve the look?')"
  printf 'judge: human\njudge_reason: a taste call.\n' >> "$(ask_file "$d")"
  run env CLAUDE_CODE_SESSION_ID=sid-9 "$AGENT_ASK" answer "$d" go
  assert_failure 4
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
  assert_failure 4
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
    "$AGENT_ASK" drop "$id" 2>/dev/null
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
  id="$(CLAUDE_CODE_SESSION_ID=sid-1 "$AGENT_ASK" post --no-recommend knowledge --project demo --options '0.5.3=the first tag|0.5.4=the next tag' 'which tag?')"
  "$AGENT_ASK" settle-session sid-1 answered "ok 0.5.3"
  run "$AGENT_ASK" show "$id"; assert_line 'answer: 0.5.3'
  id="$(CLAUDE_CODE_SESSION_ID=sid-1 "$AGENT_ASK" post --no-recommend knowledge --project demo --options "$opts" 'take the sheet?')"
  "$AGENT_ASK" settle-session sid-1 answered "ok 1.5" >/dev/null
  run "$AGENT_ASK" show "$id"; assert_line 'status: cancelled'; assert_line 'answer: '
  # A number past the last option, and a message naming no option, still cancel as before.
  for msg in "4" "how is the queue"; do
    id="$(CLAUDE_CODE_SESSION_ID=sid-1 "$AGENT_ASK" post --no-recommend knowledge --project demo --options "$opts" 'take the sheet?')"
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
  a="$(CLAUDE_CODE_SESSION_ID=sid-1 "$AGENT_ASK" post --no-recommend knowledge --project demo --options "$opts" 'first?')"
  # Negative control: held by nothing, it still refuses a second.
  run env CLAUDE_CODE_SESSION_ID=sid-1 "$AGENT_ASK" post --no-recommend knowledge --project demo --options "$opts" 'second?'
  assert_failure
  assert_output --partial "already has pending ask $a"
  AQ="$AGENT_ASK_QUEUE_CMD" legacy held "tags: ask:$a=go" --project demo "the next phase" >/dev/null
  b="$(CLAUDE_CODE_SESSION_ID=sid-1 "$AGENT_ASK" post --no-recommend knowledge --project demo --options "$opts" 'second?')"
  run "$AGENT_ASK" show "$b"
  assert_line 'claude_session: sid-1'
}

@test "answer: a dead-end answer on a repo with no sheet of its own files its row on its project's board" {
  sandbox_runner_on ask-resume
  registry
  printf '%s\n' '{"trackers":{"dotfiles":{"owner":"agent-runtime"},"agent-runtime":{"repo":"dotfiles","lab":"x"}}}' > "$PROJECT_MAP_FILE"
  local id; id="$("$AGENT_ASK" post --project dotfiles --options 'go=run it|later=wait' 'free?')"
  "$AGENT_ASK" answer "$id" later 2>/dev/null; "$AGENT_ASK" deliver --all 2>/dev/null
  assert_called 'notes ptask agent-runtime --owner agent add'
  assert_called "chore(ask): free? -> answered: later (ask $id)"
  refute grep -q 'ptask dotfiles --owner agent add' "$NOTES_FIXTURE/calls.log"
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
# the asker's own item ar-5519 sat 11 hours unstarted. A run that stops on an ask now leaves its item queued
# on the ask's tag (fleet-dispatch queue_on_ask), and the answer is its release (ar-10132).
@test "answer: an item queued on its ask: tag is released by the answer, with no row; one held on another pending ask stays" {
  sandbox_runner_on ask-resume
  export FLEET_DISPATCH_DIR="$SANDBOX/dispatch"
  export AGENT_ASK_QUEUE_CMD="$REPO_ROOT/.local/bin/agent-queue"
  local AQ="$AGENT_ASK_QUEUE_CMD" id other s slug ask sid
  id="$(CLAUDE_CODE_SESSION_ID=sid-8 post demo 'ship it?')"
  other="$(CLAUDE_CODE_SESSION_ID=sid-9 post demo 'and the docs?')"
  for s in asker:"$id":sid-8 asking:"$other":sid-9; do
    IFS=: read -r slug ask sid <<<"$s"
    # queue_on_ask's write: a set on the queued item (an add held on an ask goes to its board row, ar-10197).
    "$AQ" add --project demo --slug "$slug" "work $slug" >/dev/null
    "$AQ" set "$slug" "tags=ask:$ask" >/dev/null
    "$AQ" claim "$slug" --sid "$sid" >/dev/null
    [ -n "$("$AQ" show "$slug" --json | jq -r '.hold // empty')" ] || fail "$slug is not held on its pending ask"
  done
  "$AGENT_ASK" answer "$id" go 2>/dev/null
  "$AGENT_ASK" deliver --all 2>/dev/null
  [ -z "$("$AQ" show asker --json | jq -r '.hold // empty')" ] || fail "the answer left asker held"
  # Negative control: an item held on another ask, still pending, stays held.
  [ -n "$("$AQ" show asking --json | jq -r '.hold // empty')" ] || fail "another ask's answer released asking"
  # The released item covers its own session only: reopen leaves sid-8 to the queue, not every session.
  run "$AGENT_ASK" reopen "$id"
  assert_success
  assert_output --partial "session sid-8's queue item holds it"
  run "$AGENT_ASK" show "$id"
  assert_line --partial 'queue item(s) held on it'
  assert_not_called 'chore(ask)'
  [ -s "$FLEET_DISPATCH_DIR/.wake" ] || fail "the release wrote no dispatch wake"
}

# reopen_codes: the registry names the row codes ar (agent-runtime) and hc (home-config). Kept in this
# file, not common.bash, so the reopen cases run on a base without the fix (tests/fail-before.sh).
reopen_codes() {
  export PROJECT_MAP_FILE="$SANDBOX/project-map.json"
  echo '{"trackers":{"agent-runtime":{"code":"ar"},"home-config":{"code":"hc"}}}' > "$PROJECT_MAP_FILE"
}

# ar-10562: ask stgtVE's option "reopen" meant "reopen ucp-4641 so an agent does P1"; the answer cleared
# the asking row ucp-4642's ask gate, dispatch started ucp-4642 again, and ucp-4641 stayed dropped.
@test "answer: reopen <row> in the picked option reopens that row and holds the asker on it, starting neither its resume nor its held item" {
  queue_stub; reopen_codes
  export FLEET_DISPATCH_DIR="$SANDBOX/dispatch"
  local id
  id="$("$AGENT_ASK" post --project agent-runtime --task ar-2 --resume 'carry on with P2' \
    --options 'reopen=reopen ar-1 so an agent does P1 first|skip=go on without P1' 'P1 is not done; what now?')"
  export AQ_HOLDS="ar-2-run	$id	reopen"
  "$AGENT_ASK" answer "$id" reopen 2>/dev/null; "$AGENT_ASK" deliver --all 2>/dev/null
  assert_called "notes ptask agent-runtime --owner agent reopen --why ask $id answered \"reopen\" ar-1"
  assert_called 'notes ptask agent-runtime --owner agent tag --add after/ar-1 ar-2'
  assert_called "agent-queue return ar-2-run --class wait --why ask $id answered \"reopen\", which reopened another row --gate after/ar-1"
  assert_not_called 'reopen --why ask '"$id"' answered "reopen" ar-2'
  assert_not_called 'chore(ask)'
  [ ! -e "$FLEET_DISPATCH_DIR/.wake" ] || fail "the answer woke dispatch to start the asker's held item"
  run "$AGENT_ASK" show "$id"
  assert_output --partial 'reopened ar-1'
  assert_output --partial 'not its resume: the answer reopened ar-1'
  refute_output --partial 'queue item(s) held on it'
  grep -q '^resumed_at: .' "$(ask_file "$id")" || fail "the asker's resume was left for the resumable queue"
  # Negative control: "skip" names no row, so it releases the held item and wakes dispatch as before.
  : > "$NOTES_FIXTURE/calls.log"
  id="$("$AGENT_ASK" post --project agent-runtime --task ar-2 \
    --options 'reopen=reopen ar-1 so an agent does P1 first|skip=go on without P1' 'P1 again?')"
  export AQ_HOLDS="ar-2-run	$id	skip"
  "$AGENT_ASK" answer "$id" skip 2>/dev/null; "$AGENT_ASK" deliver --all 2>/dev/null
  assert_not_called 'reopen --why'
  assert_not_called 'agent-queue return'
  [ -s "$FLEET_DISPATCH_DIR/.wake" ] || fail "skip did not wake dispatch for the held item"
}

@test "answer: reopen <row> that cannot be reopened files a row saying so, and the asker still waits on it" {
  queue_stub; reopen_codes
  export FLEET_DISPATCH_DIR="$SANDBOX/dispatch"
  printf 'no closed task with id ar-1 on agent-runtime\n' > "$NOTES_FIXTURE/ptask.reopen.err"
  echo 1 > "$NOTES_FIXTURE/ptask.reopen.rc"
  local id
  id="$("$AGENT_ASK" post --project agent-runtime --task ar-2 --options 'reopen=reopen the row P1 sits on|skip=go on without P1' 'P1 is not done; what now?')"
  export AQ_HOLDS="ar-2-run	$id	"
  "$AGENT_ASK" answer "$id" 'reopen ar-1, it holds P1' 2>/dev/null; "$AGENT_ASK" deliver --all 2>/dev/null
  assert_called 'reopen --why'
  assert_called 'could not reopen ar-1: no closed task with id ar-1 on agent-runtime'
  assert_called 'notes ptask agent-runtime --owner agent tag --add after/ar-1 ar-2'
  assert_called "agent-queue return ar-2-run --class wait --why ask $id answered"
  assert_not_called '--gate after/ar-1'
  [ ! -e "$FLEET_DISPATCH_DIR/.wake" ] || fail "the answer woke dispatch to start the asker's held item"
}

@test "answer: reopen <row> reopens it on its own board and gates the slug asker's row, and a reopen it does not lead does nothing" {
  queue_stub; reopen_codes
  export FLEET_DISPATCH_DIR="$SANDBOX/dispatch" AQ_SHOW=running AQ_ROW=agent-runtime:ar-2
  local id
  id="$("$AGENT_ASK" post --project agent-runtime --task ar-2-run 'P1 is not done; what now?')"
  "$AGENT_ASK" answer "$id" 'reopen hc-5 and ar-2' 2>/dev/null; "$AGENT_ASK" deliver --all 2>/dev/null
  assert_called "notes ptask home-config --owner agent reopen --why ask $id answered \"reopen hc-5 and ar-2\" hc-5"
  assert_called 'notes ptask agent-runtime --owner agent tag --add after/hc-5 ar-2'
  assert_not_called 'reopen --why ask '"$id"' answered "reopen hc-5 and ar-2" ar-2'
  assert_not_called 'after/ar-2'
  # A reopen the answer does not lead with is prose, not an instruction.
  : > "$NOTES_FIXTURE/calls.log"
  id="$("$AGENT_ASK" post --project agent-runtime --task ar-2-run 'P1 again?')"
  "$AGENT_ASK" answer "$id" 'do not reopen hc-5, go on' 2>/dev/null; "$AGENT_ASK" deliver --all 2>/dev/null
  assert_not_called 'reopen --why'
  assert_not_called 'tag --add after/'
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
  id="$(CLAUDE_CODE_SESSION_ID=sid-1 "$AGENT_ASK" post --no-recommend knowledge --project demo --options "$opts" 'drain them?')"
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

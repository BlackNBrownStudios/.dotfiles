#!/usr/bin/env bats
# agent-ask: the human<->agent ask queue. One file per ask at ~/.agent/asks/{project}/{id}.md,
# flat `key: value`. The cockpit's attention badges are driven by `agent-ask count`, so the
# TSV shape and the pending/answered lifecycle are a real contract, not an implementation
# detail. HOME is sandboxed, so ASKS_ROOT lands inside the test tmpdir automatically.

setup() {
  bats_require_minimum_version 1.5.0
  load '../../vendor/bats-support/load'
  load '../../vendor/bats-assert/load'
  load '../../helpers/sandbox'
  sandbox_init basic
}

post() { "$AGENT_ASK" post --project "${1:-demo}" "${2:-is this a question?}"; }

# ── post ─────────────────────────────────────────────────────────────────────

@test "post prints an id and creates exactly one ask file" {
  run post demo "ship it?"
  assert_success
  [ -n "$output" ]
  local n; n="$(find "$HOME/.agent/asks" -name '*.md' | wc -l)"
  assert_equal "$n" '1'
}

@test "post files the ask under its project directory" {
  local id; id="$(post demo 'ship it?')"
  assert [ -f "$HOME/.agent/asks/demo/$id.md" ]
}

@test "post warns of session terms its --context does not define, and still files the ask" {
  # 2026-11-09 YVyqvq: the question led with a flag name, the why cited a doc, and the context
  # opened with an item id, so the human could only ask what was going on.
  local q='Which game should turn scale.net.botsPredicted off next?'
  local opts='a=keep botsPredicted on until you play one|b=turn it off now'
  run --separate-stderr "$AGENT_ASK" post --project demo --options "$opts" --recommend a \
    --why 'scaling-net.md says play first' --context 'ucp-526 phase 3 is in' "$q"
  assert_success
  [[ "$stderr" == *"warning: "*"scale.net.botsPredicted, botsPredicted, scaling-net.md"* ]]
  [[ "$stderr" == *"open --context with one plain-words line"* ]]
  [ -n "$(ls "$HOME/.agent/asks/demo" 2>/dev/null)" ]
  # Defined terms warn of nothing (negative control).
  run --separate-stderr "$AGENT_ASK" post --project demo --options "$opts" --recommend a \
    --why 'scaling-net.md says play first' \
    --context 'scale.net.botsPredicted is the switch that runs bots on your machine; scaling-net.md is the netcode doc' "$q"
  assert_success
  [[ "$stderr" != *warning* ]]
  # Plain words and quoted text need no definitions (negative control).
  run "$AGENT_ASK" post --project demo 'PR #1036 is green, merge it after "fix ar-12 in foo.md", e.g. today in utf-8?'
  assert_success
  # A term counts as named only whole: ucp-5260 in the context does not name ucp-526.
  run --separate-stderr "$AGENT_ASK" post --project demo --context 'ucp-5260 is a row' 'land ucp-526?'
  assert_success
  [[ "$stderr" == *"warning: "*"(ucp-526)"* ]]
}

@test "a new ask starts pending" {
  local id; id="$(post demo 'ship it?')"
  run "$AGENT_ASK" show "$id"
  assert_success
  assert_output --partial 'status: pending'
}

@test "post inside tmux records the tmux session unless --session names one" {
  echo agent-10 > "$NOTES_FIXTURE/tmux.session"
  local id
  id="$(TMUX=/tmp/s,1,0 TMUX_PANE=%306 post demo 'merge it?')"
  run "$AGENT_ASK" show "$id"
  assert_line 'session: agent-10'
  id="$(TMUX=/tmp/s,1,0 "$AGENT_ASK" post --project demo --session other 'merge it?')"
  run "$AGENT_ASK" show "$id"
  assert_line 'session: other'
  # outside tmux nothing is guessed
  id="$(post demo 'merge it?')"
  run "$AGENT_ASK" show "$id"
  assert_line 'session: '
}

@test "post records the asking Claude session, even when --session names a tmux session" {
  local id
  id="$(CLAUDE_CODE_SESSION_ID=sid-1 post demo 'merge it?')"
  run "$AGENT_ASK" show "$id"
  assert_line 'claude_session: sid-1'
  # agents pass their own tmux name as --session; the owner is still the poster
  "$AGENT_ASK" cancel "$id" >/dev/null
  id="$(CLAUDE_CODE_SESSION_ID=sid-1 "$AGENT_ASK" post --project demo --session agent-1 'merge it?')"
  run "$AGENT_ASK" show "$id"
  assert_line 'claude_session: sid-1'
  assert_line 'session: agent-1'
}

@test "a session with a pending ask cannot post a second one, and is told how to fold it" {
  local first; first="$(CLAUDE_CODE_SESSION_ID=sid-1 post demo 'merge it?')"
  CLAUDE_CODE_SESSION_ID=sid-1 run --separate-stderr post other 'ship it too?'
  assert_failure 2
  [[ "$stderr" == *"pending ask $first"* ]]
  [[ "$stderr" == *'merge it?'* ]]
  [[ "$stderr" == *"agent-ask cancel $first superseded"* ]]
  assert_equal "$(find "$HOME/.agent/asks" -name '*.md' | wc -l)" '1'
}

@test "once its ask is answered or cancelled, the session can ask again" {
  local id; id="$(CLAUDE_CODE_SESSION_ID=sid-1 post demo 'merge it?')"
  "$AGENT_ASK" answer "$id" yes 2>/dev/null
  id="$(CLAUDE_CODE_SESSION_ID=sid-1 post demo 'ship it?')"
  [ -n "$id" ]
  "$AGENT_ASK" cancel "$id" >/dev/null
  run env CLAUDE_CODE_SESSION_ID=sid-1 "$AGENT_ASK" post --project demo 'tag it?'
  assert_success
}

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
  # The quote is there, but about another ask: the id is in neither what they saw nor said.
  relay_fixture answer 'Park them' 'Ask zzzzzz: park something else?'
  run env CLAUDE_CODE_SESSION_ID=sid-r "$AGENT_ASK" answer --by human --quote 'park them' "$id" park
  assert_failure 1; assert_output --partial 'is in neither what the human was shown nor their words'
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
  assert_output --partial "line per ask and take their yes"
  run "$AGENT_ASK" show "$id"; assert_line 'status: pending'; refute_output --partial 'relayed'
  # A fragment of a longer message that names the option does not pick it when the whole message names another.
  relay_fixture answer "don't park them, wait for CI" "Ask $id: park or wait?"
  run env CLAUDE_CODE_SESSION_ID=sid-r "$AGENT_ASK" answer --by human --quote 'park them' "$id" park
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

@test "another session, or a post with no session id, is not held by someone else's ask" {
  CLAUDE_CODE_SESSION_ID=sid-1 post demo 'merge it?' >/dev/null
  run env CLAUDE_CODE_SESSION_ID=sid-2 "$AGENT_ASK" post --project demo 'ship it?'
  assert_success
  run post demo 'tag it?'
  assert_success
  run post demo 'and this?'
  assert_success
}

# -- one ask per blocker --
# 2026-11-16: GitHub billing on .dotfiles-private drew 9 pending asks, one per session.

blocked() { # <sid> <project> <blocker> [more post flags...]
  local sid="$1" project="$2" key="$3"; shift 3
  CLAUDE_CODE_SESSION_ID="$sid" "$AGENT_ASK" post --project "$project" --blocker "$key" \
    --options 'fix=fix billing|wait=wait for the runners' "$@" 'GitHub billing blocks the private checks: fix it?'
}

@test "post --blocker: a joined post adds its context to the ask once, so one card lists every held case" {
  local first
  first="$(blocked sid-1 demo kblack0610/fleet:gate-change --context 'dotfiles#1: label it' 2>/dev/null)"
  blocked sid-2 demo kblack0610/fleet:gate-change --context 'platform#2: label it' >/dev/null 2>&1
  blocked sid-3 demo kblack0610/fleet:gate-change --context 'dotfiles#1: label it' >/dev/null 2>&1
  # A ref that only ends like a listed one is its own entry; one with a listed key replaces it.
  blocked sid-4 demo kblack0610/fleet:gate-change --context 'x/dotfiles#1: label it' >/dev/null 2>&1
  blocked sid-5 demo kblack0610/fleet:gate-change --context 'platform#2: re-add it' >/dev/null 2>&1
  assert_equal "$(find "$HOME/.agent/asks" -name '*.md' | wc -l)" '1'
  run "$AGENT_ASK" show "$first"
  assert_line 'context: dotfiles#1: label it; x/dotfiles#1: label it; platform#2: re-add it'
}

@test "post --blocker: a second session on the same blocker is recorded on the first ask, not a new one" {
  local first id
  first="$(blocked sid-1 demo Kblack0610/.dotfiles-private:billing 2>/dev/null)"
  run --separate-stderr blocked sid-2 other 'https://github.com/kblack0610/.dotfiles-private.git:Billing'
  assert_success
  assert_output "$first"
  [[ "$stderr" == *"already ask $first"* ]]
  assert_equal "$(find "$HOME/.agent/asks" -name '*.md' | wc -l)" '1'
  run "$AGENT_ASK" show "$first"
  assert_line 'blocker: kblack0610/.dotfiles-private:billing'
  assert_line 'claude_session: sid-1'
  assert_line 'claude_session: sid-2'
  # Once per session, and the asker stays first.
  blocked sid-2 other kblack0610/.dotfiles-private:billing >/dev/null 2>&1
  assert_equal "$(grep -c '^claude_session: sid-2$' "$(ask_file "$first")")" 1
  assert_equal "$("$AGENT_ASK" show "$first" | sed -n 's/^claude_session: //p' | head -1)" sid-1
  # A blocker ask is not the session's own question: it can still ask one.
  run env CLAUDE_CODE_SESSION_ID=sid-2 "$AGENT_ASK" post --project other 'ship it?'
  assert_success
  # Negative controls: another cause, a post with its own resume, and a blocker no ask is pending on.
  id="$(blocked sid-3 demo kblack0610/.dotfiles-private:quota 2>/dev/null)"; [ "$id" != "$first" ]
  id="$(blocked sid-4 demo kblack0610/.dotfiles-private:billing --resume '/captain resume' 2>/dev/null)"; [ "$id" != "$first" ]
  "$AGENT_ASK" answer "$first" wait 2>/dev/null
  id="$(blocked sid-5 demo kblack0610/.dotfiles-private:billing 2>/dev/null)"; [ "$id" != "$first" ]
  run "$AGENT_ASK" post --project demo --blocker billing 'no repo?'
  assert_failure 2
  assert_output --partial '<owner/repo>:<cause>'
  run "$AGENT_ASK" post --project demo --blocker foo:bar 'no owner?'
  assert_failure 2
  # A session already waiting on one blocker is refused a second, different one.
  run blocked sid-5 demo git@github.com:kblack0610/.dotfiles-private.git:outage
  assert_failure 2
  assert_output --partial "already has pending ask $id"
}

@test "post: two sessions asking for the same human-only action share one ask, with no --blocker" {
  export AGENT_ASK_ACTIONS_CONF="$REPO_ROOT/.config/agent-ask/human-actions.conf"
  export AGENT_ASK_PROMPT="$REPO_ROOT/.config/agent-ask/policy.md"
  local first id
  scope() { # <sid> <project> [more post flags...] <question>: the same action, worded two ways
    local sid="$1" project="$2"; shift 2
    CLAUDE_CODE_SESSION_ID="$sid" "$AGENT_ASK" post --project "$project" --options 'run=you run it|skip=leave it' "$@"
  }
  first="$(scope sid-1 demo 'Run gh auth refresh -s workflow on the workstation so PR 1413 can merge?' 2>/dev/null)"
  run --separate-stderr scope sid-2 other 'Add the workflow scope to the workstation GitHub login?'
  assert_success
  assert_output "$first"
  [[ "$stderr" == *"already ask $first"* ]]
  assert_equal "$(find "$HOME/.agent/asks" -name '*.md' | wc -l)" 1
  run "$AGENT_ASK" show "$first"
  assert_line 'blocker: kblack0610/fleet:gh-workflow-scope'
  # A question that only mentions the scope, and a post the human floor makes an approval, stay their own ask.
  id="$(scope sid-8 demo 'Should the release workflow scope cover the docs job?' 2>/dev/null)"; [ "$id" != "$first" ]
  id="$(scope sid-9 demo 'Run gh auth refresh -s workflow and raise the DELAY_RULES limit?' 2>/dev/null)"; [ "$id" != "$first" ]
  assert_line 'claude_session: sid-2'
  # Negative controls: another action, one ask naming two actions, a post with its own resume,
  # and an unrelated question each stay their own ask.
  id="$(scope sid-3 demo 'Label PR 3737 with the gate-change label?' 2>/dev/null)"; [ "$id" != "$first" ]
  id="$(scope sid-4 demo 'Run gh auth refresh -s workflow and apply the gate-change label?' 2>/dev/null)"; [ "$id" != "$first" ]
  id="$(scope sid-5 demo --resume 'run: agent-land 9' 'Run gh auth refresh -s workflow on the workstation?' 2>/dev/null)"; [ "$id" != "$first" ]
  id="$(scope sid-6 demo 'Which name should the new queue lane take?' 2>/dev/null)"; [ "$id" != "$first" ]
  run "$AGENT_ASK" show "$id"
  refute_line --regexp '^blocker: '
  # With no conf the post is its own ask, as before.
  id="$(AGENT_ASK_ACTIONS_CONF=/nonexistent scope sid-7 demo 'Run gh auth refresh -s workflow on the workstation?' 2>/dev/null)"
  [ "$id" != "$first" ]
}

@test "sessions that hit one blocker at once file one ask between them" {
  local s
  for s in 1 2 3 4 5 6; do blocked "sid-$s" demo kblack0610/.dotfiles-private:billing >/dev/null 2>&1 & done
  wait
  assert_equal "$(find "$HOME/.agent/asks" -name '*.md' | wc -l)" 1
  assert_equal "$(grep -c '^claude_session: ' "$(find "$HOME/.agent/asks" -name '*.md')")" 6
}

@test "a session that joins a blocker ask during the judge's call has the judge's live answer delivered" {
  export AGENT_ASK_DELAY_RULES=ship_deploy@repo=0
  unset AGENT_ASK_NO_JUDGE AGENT_ASK_NO_RESUME
  printf '{"session_id":"sid-1","pane":"%%1","status":"idle"}\n{"session_id":"sid-2","pane":"%%2","status":"idle"}\n' \
    > "$NOTES_FIXTURE/agent-panel.list"
  # The judge's call is where the second session joins: it posts the same blocker mid-call.
  cat > "$BATS_TEST_TMPDIR/judge" <<SH
#!/usr/bin/env bash
CLAUDE_CODE_SESSION_ID=sid-2 AGENT_ASK_NO_JUDGE=1 "$AGENT_ASK" post --project other \
  --blocker kblack0610/.dotfiles-private:billing 'GitHub billing blocks the private checks: fix it?' >/dev/null 2>&1
printf '%s\n' '$(score ship_deploy)'
SH
  chmod +x "$BATS_TEST_TMPDIR/judge"
  export AGENT_ASK_JUDGE_CMD="$BATS_TEST_TMPDIR/judge"
  local id; id="$(blocked sid-1 demo kblack0610/.dotfiles-private:billing --recommend fix 2>/dev/null)"
  run "$AGENT_ASK" show "$id"
  assert_line 'status: answered'
  assert_line 'answered_by: judge'
  assert_line 'claude_session: sid-2'
  "$AGENT_ASK" deliver --all 2>/dev/null
  assert_called "agent-panel send --pane %2 "
  # The asker read the answer at post; it is not typed in again.
  assert_not_called "agent-panel send --pane %1 "
}

@test "a shared blocker ask's answer is typed into every live session waiting on it" {
  unset AGENT_ASK_NO_RESUME
  printf '{"session_id":"sid-1","pane":"%%1","status":"idle"}\n{"session_id":"sid-2","pane":"%%2","status":"idle"}\n' \
    > "$NOTES_FIXTURE/agent-panel.list"
  local id; id="$(blocked sid-1 demo kblack0610/.dotfiles-private:billing 2>/dev/null)"
  blocked sid-2 other kblack0610/.dotfiles-private:billing >/dev/null 2>&1
  "$AGENT_ASK" answer "$id" wait 2>/dev/null; "$AGENT_ASK" deliver --all 2>/dev/null
  assert_called "agent-panel send --pane %1 Answer to ask $id: wait"
  assert_called "agent-panel send --pane %2 Answer to ask $id: wait"
  run "$AGENT_ASK" show "$id"
  assert_line 'delivery_note: typed into the 2 live sessions waiting on its blocker'
  assert_not_called 'chore(ask)'
}

@test "settle-session: a reply in an attached session answers the shared ask, or takes only that session off" {
  local id; id="$(blocked sid-1 demo kblack0610/.dotfiles-private:billing 2>/dev/null)"
  blocked sid-2 other kblack0610/.dotfiles-private:billing >/dev/null 2>&1
  blocked sid-3 other kblack0610/.dotfiles-private:billing >/dev/null 2>&1
  run "$AGENT_ASK" settle-session sid-2 answered "whats going on here?"
  assert_success
  assert_output --partial 'no longer waits on blocker ask'
  run "$AGENT_ASK" show "$id"
  assert_line 'status: pending'
  refute_line 'claude_session: sid-2'
  # The asker going off hands the ask to the next session on it.
  "$AGENT_ASK" settle-session sid-1 answered "not now" >/dev/null
  run "$AGENT_ASK" show "$id"
  assert_line 'status: pending'
  assert_equal "$(sed -n "s/^claude_session: //p" "$(ask_file "$id")" | head -1)" sid-3
  # The last session on it: a reply naming an option answers it.
  "$AGENT_ASK" settle-session sid-3 answered "fix" >/dev/null
  run "$AGENT_ASK" show "$id"
  assert_line 'status: answered'
  assert_line 'answer: fix'
}

@test "settle-session: the last session that asked for a reopen leaving clears the reopen resume" {
  local id; id="$(blocked sid-1 demo kblack0610/.dotfiles-private:billing 2>/dev/null)"
  blocked sid-2 demo kblack0610/.dotfiles-private:billing >/dev/null 2>&1
  CLAUDE_CODE_SESSION_ID=sid-1 "$AGENT_ASK" reopen-on-answer "$id" 2>/dev/null
  grep -qx 'resume: run: agent-ask reopen' "$(ask_file "$id")"
  "$AGENT_ASK" settle-session sid-1 answered "not now" >/dev/null
  run "$AGENT_ASK" show "$id"
  assert_line 'status: pending'
  # sid-2 never asked to be reopened, so nothing is left for the answer to reopen.
  refute_line --partial 'reopen'
  # Negative control: sid-2 asking for it sets the resume again.
  CLAUDE_CODE_SESSION_ID=sid-2 "$AGENT_ASK" reopen-on-answer "$id" 2>/dev/null
  grep -qx 'reopen: sid-2' "$(ask_file "$id")"
}

@test "reopen-on-answer: every session that closed over a shared blocker ask is reopened with the answer" {
  local id
  sandbox_worlds
  mkdir -p "$HOME/.dotfiles" "$HOME/.claude/projects/p"
  for s in sid-8 sid-9 sid-10; do
    printf '{"type":"user","cwd":"%s","sessionId":"%s"}\n' "$HOME/.dotfiles" "$s" >"$HOME/.claude/projects/p/$s.jsonl"
  done
  printf '#!/usr/bin/env bash\nprintf "fleet-dispatch %%s\\n" "$*" >>"$NOTES_FIXTURE/calls.log"\n' >"$SANDBOX/bin/fleet-dispatch"
  printf '#!/usr/bin/env bash\nexit 0\n' >"$SANDBOX/bin/agent-panel"
  chmod +x "$SANDBOX/bin/fleet-dispatch" "$SANDBOX/bin/agent-panel"
  id="$(blocked sid-8 demo kblack0610/.dotfiles-private:billing 2>/dev/null)"
  blocked sid-9 demo kblack0610/.dotfiles-private:billing >/dev/null 2>&1
  blocked sid-10 demo kblack0610/.dotfiles-private:billing >/dev/null 2>&1
  CLAUDE_CODE_SESSION_ID=sid-9 run "$AGENT_ASK" reopen-on-answer "$id"
  assert_success
  CLAUDE_CODE_SESSION_ID=sid-8 run "$AGENT_ASK" reopen-on-answer "$id"
  assert_success
  grep -qx 'resume: run: agent-ask reopen' "$(ask_file "$id")"
  "$AGENT_ASK" answer "$id" wait >/dev/null 2>&1
  queue_stub
  run "$AGENT_ASK" reopen "$id"
  assert_success
  assert_called "--window ask-$id --cwd $HOME/.dotfiles --resume sid-8 --prompt Answer to ask $id: wait"
  assert_called "--window ask-$id-sid-9 --cwd $HOME/.dotfiles --resume sid-9 --prompt Answer to ask $id: wait"
  # Each session works the answer under its own item.
  assert_called "--item ask-$id-sid-9"
  # Negative control: a session that never closed over it is left alone (its window still has it).
  assert_not_called '--resume sid-10'
}

# -- a gh-login ask is checked against the live login --
# 2026-11-17: gh was back by 16:30, and asks filed at 17:00, 17:02 and 18:18 saying it was signed out
# waited 6h on the human (uvpJYi, WZSUYM, mPaMUq, G0quqU).

@test "post: an ask that says gh is signed out is refused while gh auth status is clean, and filed while it is not" {
  local q='gh is signed out on the workstation: can you run gh auth login so the soccer work can land?'
  run --separate-stderr "$AGENT_ASK" post --project demo "$q"
  [ "$status" -eq 2 ]
  [[ "$stderr" == *"gh auth status is clean on"*"Rerun the step that failed"* ]]
  [ -z "$(ls "$HOME/.agent/asks/demo" 2>/dev/null)" ]
  assert_called 'gh auth status --hostname github.com --active'
  # A blocker on the gh login is the same ask, whatever its question says.
  run --separate-stderr "$AGENT_ASK" post --project demo --blocker ws/gh:auth 'can you sign the workstation in?'
  [ "$status" -eq 2 ]
  [[ "$stderr" == *"gh auth status is clean on"* ]]
  [ -z "$(ls "$HOME/.agent/asks/demo" 2>/dev/null)" ]
  touch "$GH_FIXTURE/auth.fail"
  local id; id="$(FLEET_HOST=ws "$AGENT_ASK" post --project demo "$q")"
  run "$AGENT_ASK" show "$id"
  assert_line 'login: gh'
  assert_line 'host: ws'
  # Negative controls: an ask about anything else, one that quotes someone saying it, an approval
  # and an audit neither run gh nor carry the fields.
  : > "$NOTES_FIXTURE/calls.log"; rm "$GH_FIXTURE/auth.fail"
  for q in 'should fleet-node print gh auth status?' 'should fleet-bootstrap run gh auth login on new workers?' \
    'the judge answered "gh is signed out: will you run gh auth login?" with "a"; your pick?'; do
    id="$("$AGENT_ASK" post --project other "$q")"
    run "$AGENT_ASK" show "$id"
    refute_line --partial 'login:'
  done
  id="$("$AGENT_ASK" post --project other --kind approval 'gh is signed out: approve rotating the runner token?')"
  "$AGENT_ASK" post --project other --audit-of "$id" 'gh is signed out: was that right?' >/dev/null
  assert_not_called 'gh auth'
}

@test "assume-due answers a pending gh-login ask as the judge once gh auth status is clean on its host" {
  touch "$GH_FIXTURE/auth.fail"
  local id; id="$(FLEET_HOST=ws "$AGENT_ASK" post --project demo 'gh is logged out here: will you run gh auth login?')"
  FLEET_HOST=ws "$AGENT_ASK" assume-due
  run "$AGENT_ASK" show "$id"
  assert_line 'status: pending'
  rm "$GH_FIXTURE/auth.fail"
  # Another machine's ask is not this one's to check: it stays pending here (the roster has no ws).
  sandbox_fleet
  "$AGENT_ASK" assume-due
  run "$AGENT_ASK" show "$id"
  assert_line 'status: pending'
  # A parked ask is answered too: what it waits on is done. The post-time judge's cell goes, so an
  # override of this answer counts against no type.
  "$AGENT_ASK" park "$id" --until 2099-01-01 >/dev/null 2>&1
  grep -q '^parked_until: 2099' "$HOME/.agent/asks/demo/$id.md"
  printf 'judge_type: engineering_design\njudge_level: repo\n' >> "$HOME/.agent/asks/demo/$id.md"
  FLEET_HOST=ws "$AGENT_ASK" assume-due 2>/dev/null
  run "$AGENT_ASK" show "$id"
  assert_line 'status: answered'
  assert_line 'answered_by: judge'
  assert_line 'judge_rule: gh-login'
  refute_line --partial 'judge_type:'
  refute_line --partial 'judge_level:'
  assert_line --regexp '^answer: gh is signed in again on ws \(gh auth status clean at [0-9:]+\)\. Rerun the step that needed it\.$'
  assert_line 'delivery: queued'
}

@test "a gh-login ask from a roster worker is checked there, and sweep answers it too" {
  sandbox_fleet w1 1
  touch "$GH_FIXTURE/auth.fail"
  local id; id="$(FLEET_HOST=w1 "$AGENT_ASK" post --project demo 'GitHub CLI lost its login on w1: run gh auth login?')"
  "$AGENT_ASK" assume-due
  assert_called 'ssh'
  run "$AGENT_ASK" show "$id"
  assert_line 'status: pending'
  sandbox_fleet w1 0
  run "$AGENT_ASK" sweep demo
  assert_output --partial "$id	answered gh-login	gh-login	gh auth status is clean on w1"
  run "$AGENT_ASK" show "$id"
  assert_line 'answered_by: judge'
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
  unset AGENT_ASK_NO_RESUME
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

@test "answer: the judge's answer to an ask queue items hold releases them like the human's" {
  unset AGENT_ASK_NO_RESUME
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
  unset AGENT_ASK_NO_RESUME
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
  "$AGENT_ASK" answer "$id" go 2>/dev/null; "$AGENT_ASK" answer "$task" left 2>/dev/null
  "$AGENT_ASK" deliver --all 2>/dev/null
  for s in asker:"$id" named:"$task" joined:"$task"; do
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
    assert_line "answer_note: in session: $msg (a bare yes: the recommendation)"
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
  assert_line --regexp '^telemetry friction 2: 2 x 1 lessons written \. \$1\.50 \. 1h2m \. 1 PRs merged \. seen 0m ago$'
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
  local f; f="$(ls "$HOME"/.agent/asks/demo/*.md | head -1)"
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
  "$AGENT_ASK" cancel "$id" 2>/dev/null
  run "$AGENT_ASK" count demo
  assert_output '0'
}

# ── park: off the boards until a date, still pending ─────────────────────────

# days_ahead <utc stamp>: whole days from now to the stamp, rounded.
days_ahead() { echo $(( ($(date -d "$1" +%s) - $(date +%s) + 43200) / 86400 )); }

@test "park keeps the ask pending but out of --pending and count; --parked and --open list it; unpark brings it back" {
  local id; id="$(post demo 'wear the headset?')"
  post demo 'other?' >/dev/null
  run "$AGENT_ASK" park "$id" --until '+2 days'
  assert_success
  assert_output --partial "parked $id until"
  run "$AGENT_ASK" show "$id"
  assert_line 'status: pending'
  assert_line --regexp '^parked_until: 20[0-9-]{8}T[0-9:]{8}Z$'
  assert_equal "$("$AGENT_ASK" count demo)" 1
  run bash -c '"$AGENT_ASK" list demo --pending | cut -f1'
  refute_output --partial "$id"
  run bash -c '"$AGENT_ASK" list demo --parked | cut -f1'
  assert_output "$id"
  run bash -c '"$AGENT_ASK" list demo --open | wc -l'
  assert_output '2'
  run bash -c '"$AGENT_ASK" list demo --parked | cut -f27'
  assert_output --regexp '^20[0-9-]{8}T[0-9:]{8}Z$'
  run "$AGENT_ASK" unpark "$id"
  assert_success
  assert_equal "$("$AGENT_ASK" count demo)" 2
  run "$AGENT_ASK" show "$id"
  refute_line --partial 'parked_until:'
}

@test "a parked ask whose date has passed is back on --pending and count with no write" {
  local id; id="$(post demo 'fly the drone?')"
  printf 'parked_until: %s\n' "$(date -u -d '-1 hour' +%Y-%m-%dT%H:%M:%SZ)" >> "$HOME/.agent/asks/demo/$id.md"
  assert_equal "$("$AGENT_ASK" count demo)" 1
  run bash -c '"$AGENT_ASK" list demo --pending | cut -f1'
  assert_output "$id"
  run bash -c '"$AGENT_ASK" list demo --parked'
  assert_output ''
  # list fills parked_until only while parked, so no reader compares it with the clock.
  run bash -c '"$AGENT_ASK" list demo | cut -f27'
  assert_output ''
  # Negative control: the same field a day ahead hides it.
  sed -i "s/^parked_until: .*/parked_until: $(date -u -d '+1 day' +%Y-%m-%dT%H:%M:%SZ)/" "$HOME/.agent/asks/demo/$id.md"
  assert_equal "$("$AGENT_ASK" count demo)" 0
}

@test "park with no --until takes PARK_DAYS for the held item's priority, normal when no item holds it" {
  export AGENT_ASK_QUEUE_CMD="$REPO_ROOT/.local/bin/agent-queue"
  printf 'PARK_DAYS="urgent=1 high=3 normal=7 low=14"\n' > "$BATS_TEST_TMPDIR/park.conf"
  export AGENT_ASK_PARK_CONF="$BATS_TEST_TMPDIR/park.conf"
  local held free
  held="$("$AGENT_ASK" post --project demo --kind gate 'go?')"
  free="$("$AGENT_ASK" post --project other --kind gate 'go too?')"
  AQ="$AGENT_ASK_QUEUE_CMD" legacy held "tags: ask:$held=approve" --project demo --priority high "the next phase" >/dev/null
  "$AGENT_ASK" park "$held" 2>/dev/null
  "$AGENT_ASK" park "$free" 2>/dev/null
  assert_equal "$(days_ahead "$("$AGENT_ASK" show "$held" | sed -n 's/^parked_until: //p')")" 3
  assert_equal "$(days_ahead "$("$AGENT_ASK" show "$free" | sed -n 's/^parked_until: //p')")" 7
}

@test "park refuses a past date, a bad date and an ask that is not pending" {
  local id done; id="$(post demo 'a?')"; done="$(post other 'b?')"
  "$AGENT_ASK" answer "$done" yes 2>/dev/null
  run "$AGENT_ASK" park "$id" --until '-1 day'
  assert_failure 2
  run "$AGENT_ASK" park "$id" --until 'not a date at all'
  assert_failure 2
  run "$AGENT_ASK" park "$id" --until
  assert_failure 2
  assert_output --partial '--until needs a date'
  printf 'PARK_DAYS="normal=abc"\n' > "$BATS_TEST_TMPDIR/bad.conf"
  AGENT_ASK_PARK_CONF="$BATS_TEST_TMPDIR/bad.conf" run "$AGENT_ASK" park "$id"
  assert_failure 2
  assert_output --partial 'not a whole number of days'
  run "$AGENT_ASK" park "$done" --until '+1 day'
  assert_failure 1
  assert_output --partial 'only a pending ask parks'
  run "$AGENT_ASK" show "$id"
  refute_line --partial 'parked_until:'
}

@test "settle-session leaves a parked ask on other talk in its session, and a named option still answers it" {
  local id other
  id="$(CLAUDE_CODE_SESSION_ID=sid-p "$AGENT_ASK" post --project demo --options 'worn=it is on|later=not yet' 'wear the headset?')"
  "$AGENT_ASK" park "$id" --until '+2 days' 2>/dev/null
  "$AGENT_ASK" settle-session sid-p answered "can you also fix the lint?"
  run "$AGENT_ASK" show "$id"
  assert_line 'status: pending'
  # Negative control: the same reply cancels an ask that is not parked.
  other="$(CLAUDE_CODE_SESSION_ID=sid-q "$AGENT_ASK" post --project demo --options 'worn=it is on|later=not yet' 'wear it now?')"
  "$AGENT_ASK" settle-session sid-q answered "can you also fix the lint?"
  run "$AGENT_ASK" show "$other"
  assert_line 'status: cancelled'
  "$AGENT_ASK" settle-session sid-p answered "worn"
  run "$AGENT_ASK" show "$id"
  assert_line 'status: answered'; assert_line 'answer: worn'
}

@test "park drops a judge arm, sweep passes a parked ask by, and answering it still closes it" {
  export AGENT_ASK_DELAY_RULES=ship_deploy@repo=0
  local parked open
  parked="$("$AGENT_ASK" post --project demo --options 'fix=fix it|wait=wait' --recommend fix 'fix the flake?')"
  open="$("$AGENT_ASK" post --project other --options 'fix=fix it|wait=wait' --recommend fix 'fix the other flake?')"
  printf 'assume_answer: fix\nassume_at: 2099-01-01T00:00:00-0800\n' >> "$HOME/.agent/asks/demo/$parked.md"
  "$AGENT_ASK" park "$parked" --until '+1 day' 2>/dev/null
  run "$AGENT_ASK" show "$parked"
  refute_line --partial 'assume_answer:'
  refute_line --partial 'assume_at:'
  fake_judge "$(score ship_deploy "" "rules say fix failing CI yourself.")"
  export AGENT_ASK_JUDGE_CMD="$BATS_TEST_TMPDIR/judge"
  : > "$BATS_TEST_TMPDIR/judge.calls"
  run "$AGENT_ASK" sweep --all
  assert_success
  refute_output --partial "$parked"
  assert_line --regexp "^other	$open	answered fix	"
  run grep -c 'fix the flake?' "$BATS_TEST_TMPDIR/judge.calls"
  assert_output '0'
  "$AGENT_ASK" answer "$parked" wait 2>/dev/null
  run "$AGENT_ASK" show "$parked"
  assert_line 'status: answered'; assert_line 'answer: wait'
}

# ── answer / cancel lifecycle ────────────────────────────────────────────────

@test "answer flips status and records the answer text" {
  local id; id="$(post demo 'ship it?')"
  "$AGENT_ASK" answer "$id" "yes, ship it" 2>/dev/null
  run "$AGENT_ASK" show "$id"
  assert_output --partial 'status: answered'
  assert_output --partial 'answer: yes, ship it'
}

@test "answer stamps answered_at" {
  local id; id="$(post demo 'ship it?')"
  "$AGENT_ASK" answer "$id" yes 2>/dev/null
  run bash -c '"$AGENT_ASK" show "$1" | sed -n "s/^answered_at: //p"' _ "$id"
  assert_output --regexp '^[0-9]{4}-[0-9]{2}-[0-9]{2}T'
}

@test "answer does not page the human about their own answer" {
  local id; id="$(post demo 'ship it?')"
  : > "$NOTES_FIXTURE/calls.log"
  "$AGENT_ASK" answer "$id" yes 2>/dev/null
  ! grep -q '^agent-notify' "$NOTES_FIXTURE/calls.log"
}

@test "answering does not destroy the original question" {
  local id; id="$(post demo 'the original question?')"
  "$AGENT_ASK" answer "$id" yes 2>/dev/null
  run "$AGENT_ASK" show "$id"
  assert_output --partial 'the original question?'
}

@test "cancel flips status to cancelled" {
  local id; id="$(post demo 'ship it?')"
  "$AGENT_ASK" cancel "$id" 2>/dev/null
  run "$AGENT_ASK" show "$id"
  assert_output --partial 'status: cancelled'
}

@test "answering a second time overwrites rather than appending a duplicate key" {
  local id; id="$(post demo 'ship it?')"
  "$AGENT_ASK" answer "$id" first  2>/dev/null
  "$AGENT_ASK" answer "$id" second 2>/dev/null
  run bash -c '"$AGENT_ASK" show "$1" | grep -c "^answer: "' _ "$id"
  assert_output '1'
  run bash -c '"$AGENT_ASK" show "$1" | sed -n "s/^answer: //p"' _ "$id"
  assert_output 'second'
}

# ── error paths ──────────────────────────────────────────────────────────────

@test "show on an unknown id fails rather than printing nothing and succeeding" {
  run "$AGENT_ASK" show nope-not-real
  assert_failure
}

@test "answer on an unknown id fails" {
  run "$AGENT_ASK" answer nope-not-real yes
  assert_failure
}

@test "answer with no answer text is a usage error, not a silent no-op" {
  local id; id="$(post demo 'ship it?')"
  run "$AGENT_ASK" answer "$id"
  assert_failure
  run "$AGENT_ASK" show "$id"
  assert_output --partial 'status: pending'
}

@test "an unknown subcommand fails and prints usage" {
  run "$AGENT_ASK" definitely-not-a-subcommand
  assert_failure
}

# ── containment ──────────────────────────────────────────────────────────────

@test "every write stays inside the sandboxed HOME" {
  post demo 'ship it?' >/dev/null
  local outside
  outside="$(find "$HOME/.agent/asks" -name '*.md' | grep -vcF "$HOME" || true)"
  assert_equal "$outside" '0'
  assert [ -d "$HOME/.agent/asks" ]
  [[ "$HOME" == *"$BATS_TEST_TMPDIR"* ]]
}

# ── change signal ────────────────────────────────────────────────────────────
# fleet-state.path watches ~/.agent/asks/.changed: without the rewrite a new ask waits up to
# 10 minutes to reach the fleet state document and the phone.


@test "post, answer and cancel each rewrite the queue's change signal" {
  local id id2
  [ ! -e "$HOME/.agent/asks/.changed" ]
  id="$(post demo 'ship it?')"
  assert [ -f "$HOME/.agent/asks/.changed" ]
  rm "$HOME/.agent/asks/.changed"
  AGENT_ASK_NO_RESUME=1 "$AGENT_ASK" answer "$id" yes 2>/dev/null
  assert [ -f "$HOME/.agent/asks/.changed" ]
  id2="$(post demo 'and this?')"
  rm "$HOME/.agent/asks/.changed"
  "$AGENT_ASK" cancel "$id2" 2>/dev/null
  assert [ -f "$HOME/.agent/asks/.changed" ]
}

@test "negative control: reading the queue does not signal a change" {
  post demo 'ship it?' >/dev/null
  rm "$HOME/.agent/asks/.changed"
  "$AGENT_ASK" list --all >/dev/null
  "$AGENT_ASK" count --all >/dev/null
  assert [ ! -e "$HOME/.agent/asks/.changed" ]
}

# ── reopen on answer ────────────────────────────────────────────────────────
# A session that closes over its own pending ask (/wind-down auto, close rule "only its own ask is
# open") sets the ask to reopen it: the answer starts the ended conversation again with the answer.

# queue_stub: AGENT_ASK_QUEUE_CMD as a logging agent-queue: no live item records a session (mine
# fails, unless AQ_MINE names one), an add prints its slug running (AQ_REFUSE: it files nothing), and
# any other call succeeds silent.
queue_stub() {
  # agent-ask runs the command unquoted, so the stub lives outside the sandbox (its path has a space).
  cat >"$BATS_TEST_TMPDIR/aq-stub" <<'STUB'
#!/usr/bin/env bash
printf 'agent-queue %s | sid=%s item=%s\n' "$*" "${CLAUDE_CODE_SESSION_ID:-}" "${AGENT_QUEUE_ITEM:-}" >>"$NOTES_FIXTURE/calls.log"
case "$1" in
  mine) [ -n "${AQ_MINE:-}" ] && { echo "$AQ_MINE"; exit 0; }; exit 1 ;;
  add) [ -z "${AQ_REFUSE:-}" ] || exit 1
       while [ $# -gt 0 ]; do [ "$1" = --slug ] && { echo "running $2 -> running/$2.md"; exit 0; }; shift; done; exit 1 ;;
  list) echo '[]' ;;
  show) [ -n "${AQ_SHOW:-}" ] || exit 1; printf '{"state":"%s"}\n' "$AQ_SHOW" ;;
esac
exit 0
STUB
  chmod +x "$BATS_TEST_TMPDIR/aq-stub"
  export AGENT_ASK_QUEUE_CMD="$BATS_TEST_TMPDIR/aq-stub"
}

@test "reopen-on-answer: the answer reopens the ended session with it, unless it runs or the queue holds the ask" {
  local id other loose
  sandbox_worlds
  mkdir -p "$HOME/.dotfiles" "$HOME/.claude/projects/p"
  printf '{"type":"user","cwd":"%s","sessionId":"sid-8"}\n' "$HOME/.dotfiles" >"$HOME/.claude/projects/p/sid-8.jsonl"
  printf '#!/usr/bin/env bash\nprintf "fleet-dispatch %%s\\n" "$*" >>"$NOTES_FIXTURE/calls.log"\n' >"$SANDBOX/bin/fleet-dispatch"
  printf '#!/usr/bin/env bash\n[ "${1:-}" != caller ] || exec bash "%s/tests/helpers/stubs/agent-panel" "$@"\n[ -f "$NOTES_FIXTURE/live" ] && echo "{\\"session_id\\":\\"sid-8\\",\\"pane\\":\\"%%1\\"}"; exit 0\n' "$REPO_ROOT" >"$SANDBOX/bin/agent-panel"
  chmod +x "$SANDBOX/bin/fleet-dispatch" "$SANDBOX/bin/agent-panel"
  id="$(CLAUDE_CODE_SESSION_ID=sid-8 post demo 'ship it?')"
  run "$AGENT_ASK" reopen-on-answer "$id"
  assert_success
  assert_line --partial "$id reopens its session on the answer"
  grep -qx 'resume: run: agent-ask reopen' "$(ask_file "$id")"
  run "$AGENT_ASK" reopen-on-answer "$id"
  assert_success
  run "$AGENT_ASK" card "$id"
  assert_output --partial 'session gone: the answer reopens the session with it'
  # The resume is the answer's route, so no board row is filed for it.
  "$AGENT_ASK" answer "$id" go >/dev/null 2>&1
  assert_not_called 'chore(ask)'
  queue_stub
  run "$AGENT_ASK" reopen "$id"
  assert_success
  # On an item it is agent work: lab, its own session, never a window in the main checkout's hub one (ar-6754).
  assert_called "fleet-dispatch start --project demo --server lab --session dotfiles-ask-$id --window ask-$id --cwd $HOME/.dotfiles --resume sid-8 --prompt Answer to ask $id: go"
  assert_called "--item ask-$id"
  assert_not_called "--server hub"
  # Negative controls: a live session already had the answer typed in; nothing starts.
  : >"$NOTES_FIXTURE/calls.log"; : >"$NOTES_FIXTURE/live"
  run "$AGENT_ASK" reopen "$id"
  assert_success
  assert_output --partial 'is live'
  assert_not_called 'fleet-dispatch start'
  assert_not_called 'agent-queue add'
  rm "$NOTES_FIXTURE/live"
  # A queue item tagged with the ask is the queue's to restart.
  export AGENT_ASK_QUEUE_CMD="$REPO_ROOT/.local/bin/agent-queue"
  "$AGENT_ASK_QUEUE_CMD" add --project demo --slug held --tags "ask:$id" "the next phase" >/dev/null
  run "$AGENT_ASK" reopen "$id"
  assert_success
  assert_output --partial 'a queue item holds it'
  assert_not_called 'fleet-dispatch start'
  # A reopen that fails puts the answer's item in the queue, which starts a fresh session on it: one
  # record, so no board row besides it.
  local failed; failed="$(CLAUDE_CODE_SESSION_ID=sid-8 post demo 'and this?')"
  "$AGENT_ASK" reopen-on-answer "$failed" 2>/dev/null
  "$AGENT_ASK" answer "$failed" yes >/dev/null 2>&1
  printf '#!/usr/bin/env bash\nexit 1\n' >"$SANDBOX/bin/fleet-dispatch"
  queue_stub
  run "$AGENT_ASK" reopen "$failed"
  assert_success
  assert_output --partial "its queue item ask-$failed is queued for a fresh session"
  assert_called "agent-queue move ask-$failed queued"
  assert_not_called 'did not reopen: claude --resume'
  # With no item filed, the answer gets the board row naming the conversation to resume.
  local refused; refused="$(CLAUDE_CODE_SESSION_ID=sid-8 post demo 'and that?')"
  "$AGENT_ASK" reopen-on-answer "$refused" 2>/dev/null
  "$AGENT_ASK" answer "$refused" yes >/dev/null 2>&1
  AQ_REFUSE=1 run "$AGENT_ASK" reopen "$refused"
  assert_failure
  assert_output --partial "agent-queue filed no item for session sid-8"
  assert_called 'and that? -> answered: yes; its session ended and did not reopen: claude --resume sid-8'
  # An ask that already resumes some other way keeps its resume and succeeds: ask-resume runs it
  # headless on the answer, so a close over it loses nothing (ar-4271: the shepherd kept that window).
  other="$(CLAUDE_CODE_SESSION_ID=sid-8 "$AGENT_ASK" post --project demo --resume '/captain resume' 'other?')"
  run "$AGENT_ASK" reopen-on-answer "$other"
  assert_success
  assert_output --partial 'already resumes with: /captain resume; the answer runs that'
  grep -qx 'resume: /captain resume' "$(ask_file "$other")"
  run grep -c '^reopen: ' "$(ask_file "$other")"
  assert_output 0
  run "$AGENT_ASK" reopen-on-answer "$("$AGENT_ASK" post --project demo --resume 'run: elsewhere' 'loose with resume?')"
  assert_success
  # Refused: one with no session, one not pending.
  loose="$(post demo 'loose?')"
  run "$AGENT_ASK" reopen-on-answer "$loose"
  assert_failure
  assert_output --partial 'names no session'
  run "$AGENT_ASK" reopen-on-answer "$id"
  assert_failure
  assert_output --partial 'answered, not pending'
}

@test "reopen-on-answer: a worktree reaped at the close is put back on its branch before the reopen" {
  # ucp-11 ask AB1Dru: wind-down reaped the clean tree, so the answer found the cwd gone and
  # filed a board row; claude --resume finds a conversation only in the directory it ran in.
  local id taken main wt
  sandbox_worlds
  export GIT_AUTHOR_NAME=t GIT_AUTHOR_EMAIL=t@example.com GIT_COMMITTER_NAME=t GIT_COMMITTER_EMAIL=t@example.com
  export WT_ROOT="$SANDBOX/worktrees" WT_PROJECT_MAP="$SANDBOX/map.json"
  : >"$NOTES_FIXTURE/tmux.no-session"
  main="$SANDBOX/demo" wt="$WT_ROOT/demo-agent-3"
  git init --quiet --bare -b main "$SANDBOX/origin.git"
  git init --quiet -b main "$main"
  git -C "$main" commit --quiet --allow-empty -m seed
  git -C "$main" remote add origin "$SANDBOX/origin.git"
  git -C "$main" push --quiet -u origin main
  printf '{"paths":{"%s":"demo"}}\n' "$main" >"$WT_PROJECT_MAP"
  # The session's branch survives only on origin: reap took the local one.
  git -C "$main" worktree add --quiet "$wt" -b agent-3-x
  git -C "$wt" commit --quiet --allow-empty -m work
  git -C "$wt" push --quiet -u origin agent-3-x
  git -C "$main" worktree remove "$wt"
  git -C "$main" branch --quiet -D agent-3-x
  mkdir -p "$HOME/.claude/projects/p"
  printf '{"type":"user","cwd":"%s","sessionId":"sid-7","gitBranch":"main"}\n{"type":"user","cwd":"%s","sessionId":"sid-7","gitBranch":"agent-3-x"}\n' \
    "$wt" "$wt" >"$HOME/.claude/projects/p/sid-7.jsonl"
  # A message that quotes the key is not the branch the session ran on.
  printf '{"type":"assistant","message":{"content":[{"type":"tool_use","input":{"gitBranch":"quoted"}}]}}\n' \
    >>"$HOME/.claude/projects/p/sid-7.jsonl"
  printf '#!/usr/bin/env bash\nprintf "fleet-dispatch %%s\\n" "$*" >>"$NOTES_FIXTURE/calls.log"\n' >"$SANDBOX/bin/fleet-dispatch"
  printf '#!/usr/bin/env bash\nexit 0\n' >"$SANDBOX/bin/agent-panel"
  # The repo's wt, never the stowed copy.
  printf '#!/bin/sh\nexec "%s/.local/src/tmux/worktree.sh" "$@"\n' "$REPO_ROOT" >"$SANDBOX/bin/wt"
  chmod +x "$SANDBOX/bin/fleet-dispatch" "$SANDBOX/bin/agent-panel" "$SANDBOX/bin/wt"
  id="$(CLAUDE_CODE_SESSION_ID=sid-7 post demo 'ship it?')"
  "$AGENT_ASK" reopen-on-answer "$id" 2>/dev/null
  "$AGENT_ASK" answer "$id" go >/dev/null 2>&1
  queue_stub
  run "$AGENT_ASK" reopen "$id"
  assert_success
  assert_equal "$(git -C "$wt" branch --show-current)" agent-3-x
  assert_called "fleet-dispatch start --project demo --server lab --session demo-agent-3 --window ask-$id --cwd $wt --resume sid-7 --prompt Answer to ask $id: go"
  assert_not_called 'chore(ask)'
  # Negative control: a slot wt new re-cut for another session is not resumed into; the answer's
  # item goes to the queue for a fresh session instead.
  git -C "$wt" switch --quiet -c agent-3-other main
  : >"$NOTES_FIXTURE/calls.log"
  taken="$(CLAUDE_CODE_SESSION_ID=sid-7 post demo 'and this?')"
  "$AGENT_ASK" reopen-on-answer "$taken" 2>/dev/null
  "$AGENT_ASK" answer "$taken" yes >/dev/null 2>&1
  run "$AGENT_ASK" reopen "$taken"
  assert_success
  assert_output --partial 'demo-agent-3 is taken'
  assert_not_called 'fleet-dispatch start'
  assert_called "agent-queue move ask-$taken queued"
  assert_not_called 'chore(ask)'
}

# ar-4670: KERild (judge: split) reopened its shepherd session with the answer and no queue item; the
# session closed without building the split, nothing recorded the work, and the red re-tripped daily.
@test "reopen: the reopened session works the answer under a queue item from the ask; one with a live item keeps it" {
  local id
  sandbox_worlds
  mkdir -p "$HOME/.dotfiles" "$HOME/.claude/projects/p"
  printf '{"type":"user","cwd":"%s","sessionId":"sid-8"}\n' "$HOME/.dotfiles" >"$HOME/.claude/projects/p/sid-8.jsonl"
  cat >"$SANDBOX/bin/fleet-dispatch" <<'STUB'
#!/usr/bin/env bash
printf 'fleet-dispatch %s START_ORIGIN=%s\n' "$*" "${START_ORIGIN:-}" >>"$NOTES_FIXTURE/calls.log"
STUB
  # Nothing else of agent-panel is called here, but the caller is: it keeps the sandbox stub's answer.
  printf '#!/usr/bin/env bash\n[ "${1:-}" != caller ] || exec bash "%s/tests/helpers/stubs/agent-panel" "$@"\nexit 0\n' "$REPO_ROOT" >"$SANDBOX/bin/agent-panel"
  chmod +x "$SANDBOX/bin/fleet-dispatch" "$SANDBOX/bin/agent-panel"
  id="$(CLAUDE_CODE_SESSION_ID=sid-8 post demo 'beam-free trips a red daily; which way?')"
  "$AGENT_ASK" reopen-on-answer "$id" 2>/dev/null
  "$AGENT_ASK" answer "$id" split >/dev/null 2>&1
  queue_stub
  CLAUDE_CODE_SESSION_ID=answerer AGENT_QUEUE_ITEM=answerer-item run "$AGENT_ASK" reopen "$id"
  assert_success
  # The item is the ask's, not the caller's, and its task is the decision.
  assert_called "agent-queue add --running --repeat --project demo --from ask:$id --slug ask-$id --title chore(asks): carry out the answer to ask $id Carry out the answer to ask $id: beam-free trips a red daily; which way? Answer: split. Build,"
  run grep '^agent-queue add' "$NOTES_FIXTURE/calls.log"
  assert_output --partial ' | sid= item='
  assert_called "agent-queue set ask-$id origin=ask"
  assert_called "agent-queue claim ask-$id --sid sid-8"
  # The session starts on it as the ask's work, and its first message names it.
  assert_called "--resume sid-8 --prompt Answer to ask $id: split. Queue item ask-$id holds the work this answer decides"
  assert_called "--item ask-$id START_ORIGIN=ask"
  # Negative control: a session a live item records keeps that item; fleet-dispatch start --resume
  # re-attaches it, so none is filed and none is passed.
  : >"$NOTES_FIXTURE/calls.log"
  AQ_MINE=ar-12 run "$AGENT_ASK" reopen "$id"
  assert_success
  assert_not_called 'agent-queue add'
  assert_called "--resume sid-8 --prompt Answer to ask $id: split START_ORIGIN="
  assert_not_called '--item'
  # A second reopen reuses the item the first filed: a running one is started on again, a queued one
  # is the queue's to start.
  : >"$NOTES_FIXTURE/calls.log"
  AQ_SHOW=running run "$AGENT_ASK" reopen "$id"
  assert_success
  assert_not_called 'agent-queue add'
  assert_called "--item ask-$id START_ORIGIN=ask"
  : >"$NOTES_FIXTURE/calls.log"
  AQ_SHOW=queued run "$AGENT_ASK" reopen "$id"
  assert_success
  assert_output --partial "its queue item ask-$id is queued; the queue starts it"
  assert_not_called 'agent-queue add'
  assert_not_called 'fleet-dispatch start'
  # A process still holding the session outside tmux gets no item, so no second worker; its answer is a row.
  : >"$NOTES_FIXTURE/calls.log"
  mkdir -p "$HOME/.claude/sessions"
  printf '{"sessionId":"sid-8"}\n' >"$HOME/.claude/sessions/$$.json"
  run "$AGENT_ASK" reopen "$id"
  assert_failure
  assert_output --partial 'session sid-8 still runs outside tmux'
  assert_not_called 'agent-queue add'
  assert_not_called 'fleet-dispatch start'
}

@test "a session live on a fleet worker is never reopened here, and target says where it runs" {
  local id
  sandbox_worlds
  sandbox_fleet hp
  mkdir -p "$HOME/.dotfiles" "$HOME/.claude/projects/p"
  printf '{"type":"user","cwd":"%s","sessionId":"sid-9"}\n' "$HOME/.dotfiles" >"$HOME/.claude/projects/p/sid-9.jsonl"
  printf '#!/usr/bin/env bash\nprintf "fleet-dispatch %%s\\n" "$*" >>"$NOTES_FIXTURE/calls.log"\n' >"$SANDBOX/bin/fleet-dispatch"
  chmod +x "$SANDBOX/bin/fleet-dispatch"
  printf '{"session_id":"sid-9","target":"lab/dotfiles:2","pane":"lab/%%4"}\n' >"$SANDBOX/hp/agent-panel.list"
  id="$(CLAUDE_CODE_SESSION_ID=sid-9 post demo 'ship it?')"
  run --separate-stderr "$AGENT_ASK" target --reopen "$id"
  assert_failure
  assert_equal "$stderr" "session runs on hp at hp@lab/dotfiles:2; go to it there"
  "$AGENT_ASK" answer "$id" go >/dev/null 2>&1
  queue_stub
  run "$AGENT_ASK" reopen "$id"
  assert_success
  assert_output --partial 'is live'
  assert_not_called 'fleet-dispatch start'
  # Negative control: once it is gone from the worker too, the reopen starts it here.
  : >"$SANDBOX/hp/agent-panel.list"
  run "$AGENT_ASK" reopen "$id"
  assert_success
  assert_called "fleet-dispatch start --project demo --server lab --session dotfiles-ask-$id --window ask-$id"
  # Negative control: the human's own jump (target --reopen) carries no item and keeps the route, hub.
  : >"$NOTES_FIXTURE/calls.log"
  run "$AGENT_ASK" target --reopen "$id"
  assert_success
  assert_called "fleet-dispatch start --project demo --server hub --session dotfiles --window ask-$id"
  assert_not_called "--item"
}

@test "a worker's session is read from the published snapshot, with no ssh to read it" {
  local id
  sandbox_worlds
  sandbox_fleet hp
  mkdir -p "$HOME/.dotfiles" "$HOME/.claude/projects/p" "$XDG_STATE_HOME/fleet"
  printf '{"type":"user","cwd":"%s","sessionId":"sid-9"}\n' "$HOME/.dotfiles" >"$HOME/.claude/projects/p/sid-9.jsonl"
  printf '#!/usr/bin/env bash\nprintf "fleet-dispatch %%s\\n" "$*" >>"$NOTES_FIXTURE/calls.log"\n' >"$SANDBOX/bin/fleet-dispatch"
  chmod +x "$SANDBOX/bin/fleet-dispatch"
  printf '{"at":%s,"ttl":180,"rows":[{"session_id":"sid-9","target":"hp@lab/dotfiles:2","pane":"lab/%%4","host":"hp"}]}\n' \
    "$(date +%s)" >"$XDG_STATE_HOME/fleet/worker-panel.json"
  id="$(CLAUDE_CODE_SESSION_ID=sid-9 post demo 'ship it?')"
  : >"$NOTES_FIXTURE/calls.log"
  run --separate-stderr "$AGENT_ASK" target --reopen "$id"
  assert_failure
  assert_equal "$stderr" "session runs on hp at hp@lab/dotfiles:2; go to it there"
  assert_not_called 'ssh'
}

# ── lifecycle: one home ──────────────────────────────────────────────────────
# An ask stays pending until the human answers or drops it, however old and whether or not its
# session lives. Nothing marks it stale or copies it to a board.

ask_file() { find "$HOME/.agent/asks" -name "$1.md"; }

@test "stale is gone, and an old ask stays pending through a session end" {
  local id; id="$(post demo 'ship it?')"
  sed -i "s/^created: .*/created: 2026-01-01T00:00:00+0000/" "$(ask_file "$id")"
  run "$AGENT_ASK" stale "$id"
  assert_failure
  grep -q '^status: pending$' "$(ask_file "$id")"
  assert_equal "$("$AGENT_ASK" count demo)" 1
}

# aged <id> <date offset>: the ask was posted that long ago.
aged() { sed -i "s/^created: .*/created: $(date -d "$2" +%Y-%m-%dT%H:%M:%S%z)/" "$(ask_file "$1")"; }

# human_hold <name> <by> <reason>: a hold file, as agent-hold set writes one.
human_hold() {
  mkdir -p "$HOME/.agent/holds"
  printf 'resource: %s\nkind: resource\nsince: 2026-11-19T16:39:08-0800\nby: %s\nroster: \ngranted: \nreason: %s\n' \
    "$1" "$2" "$3" > "$HOME/.agent/holds/$1"
}

@test "expire cancels an audit unreviewed past AUDIT_HOURS and keeps a younger one; --dry-run writes nothing" {
  local old young
  old="$("$AGENT_ASK" post --project demo --kind approval --audit-of q1 --options 'yes=keep|no=override' 'The judge answered "a?" with "yes"; your pick?')"
  young="$("$AGENT_ASK" post --project demo --kind approval --audit-of q2 --options 'yes=keep|no=override' 'The judge answered "b?" with "yes"; your pick?')"
  aged "$old" '-25 hours'; aged "$young" '-23 hours'
  run "$AGENT_ASK" expire --dry-run
  assert_success
  assert_output --regexp "^demo	$old	cancel	expired: an audit unreviewed after 24h"
  refute_output --partial "$young"
  grep -qx 'status: pending' "$(ask_file "$old")"
  run "$AGENT_ASK" expire
  assert_success
  run "$AGENT_ASK" show "$old"
  assert_line 'status: cancelled'
  assert_line --regexp '^closed_reason: expired: an audit unreviewed after 24h scores as silence'
  grep -qx 'status: pending' "$(ask_file "$young")"
  # AUDIT_HOURS is read from park.conf.
  printf 'AUDIT_HOURS=12\n' > "$BATS_TEST_TMPDIR/park.conf"
  AGENT_ASK_PARK_CONF="$BATS_TEST_TMPDIR/park.conf" "$AGENT_ASK" expire >/dev/null
  grep -qx 'status: cancelled' "$(ask_file "$young")"
}

@test "expire parks an idle ask once and cancels it back from that park; a live session, a queue hold or a young ask keep theirs" {
  export AGENT_ASK_QUEUE_CMD="$REPO_ROOT/.local/bin/agent-queue"
  mkdir -p "$HOME/.claude/sessions"
  printf '{"pid":%d,"sessionId":"sid-live"}\n' "$$" > "$HOME/.claude/sessions/$$.json"
  local idle live held young hand
  idle="$(CLAUDE_CODE_SESSION_ID=sid-gone post demo 'put the headset on?')"
  live="$(CLAUDE_CODE_SESSION_ID=sid-live post demo 'plug the drone in?')"
  held="$(post other 'start the next phase?')"
  young="$(CLAUDE_CODE_SESSION_ID=sid-new post third 'flash the board?')"
  hand="$(CLAUDE_CODE_SESSION_ID=sid-hand post fourth 'swap the cable?')"
  AQ="$AGENT_ASK_QUEUE_CMD" legacy held "tags: ask:$held=approve" --project other "the next phase" >/dev/null
  aged "$idle" '-4 days'; aged "$live" '-4 days'; aged "$held" '-4 days'; aged "$young" '-2 days'; aged "$hand" '-4 days'
  run "$AGENT_ASK" expire
  assert_success
  assert_line --regexp "^demo	$idle	park	idle 4d with no session waiting$"
  assert_line --regexp "^fourth	$hand	park	"
  refute_output --partial "$live"; refute_output --partial "$held"; refute_output --partial "$young"
  run "$AGENT_ASK" show "$idle"
  assert_line 'status: pending'; assert_line 'parked_by: idle'
  assert_equal "$(days_ahead "$("$AGENT_ASK" show "$idle" | sed -n 's/^parked_until: //p')")" 7
  # Parked, it is left alone until it is back.
  run "$AGENT_ASK" expire
  refute_output --partial "$idle"
  # A hand unpark is the human's: the mark goes, so the next pass parks it again, not closes it.
  "$AGENT_ASK" unpark "$hand" 2>/dev/null
  refute grep -q '^parked_by:' "$(ask_file "$hand")"
  # Back from its park and still idle, it is cancelled, the file kept.
  sed -i "s/^parked_until: .*/parked_until: 2020-01-01T00:00:00Z/" "$(ask_file "$idle")"
  run "$AGENT_ASK" expire
  assert_line --regexp "^demo	$idle	cancel	closed: unanswered 4d with no session waiting"
  assert_line --regexp "^fourth	$hand	park	"
  run "$AGENT_ASK" show "$idle"
  assert_line 'status: cancelled'
  assert_line --regexp '^closed_reason: closed: unanswered 4d'
  for id in "$live" "$held" "$young" "$hand"; do grep -qx 'status: pending' "$(ask_file "$id")"; done
  # A resume command of its own keeps an ask, and so does a queue whose holds cannot be read.
  local resumes free
  resumes="$(CLAUDE_CODE_SESSION_ID=sid-gone2 "$AGENT_ASK" post --project fifth --resume 'run: true' 'run it?')"
  free="$(CLAUDE_CODE_SESSION_ID=sid-gone3 post sixth 'still there?')"
  aged "$resumes" '-4 days'; aged "$free" '-4 days'
  run env AGENT_ASK_QUEUE_CMD=false "$AGENT_ASK" expire
  refute_output --partial "$free"
  run "$AGENT_ASK" expire
  refute_output --partial "$resumes"
  assert_line --regexp "^sixth	$free	park	"
}

@test "expire leaves a parked audit until it is back" {
  local a
  a="$("$AGENT_ASK" post --project demo --kind approval --audit-of q1 --options 'yes=keep|no=override' 'The judge answered "a?" with "yes"; your pick?')"
  aged "$a" '-25 hours'
  "$AGENT_ASK" park "$a" --until '+2 days' 2>/dev/null
  run "$AGENT_ASK" expire
  refute_output --partial "$a"
  grep -qx 'status: pending' "$(ask_file "$a")"
}

# row_map: a registry whose trackers give the row-id codes ar and hc.
row_map() {
  export PROJECT_MAP_FILE="$SANDBOX/project-map.json"
  printf '%s\n' '{"trackers":{"agent-runtime":{"code":"ar"},"home-config":{"code":"hc"},"demo":{}}}' > "$PROJECT_MAP_FILE"
}
# rpost <project> [flags...] <question>: post with the question as its context, which names its row ids.
rpost() { "$AGENT_ASK" post --project "$1" --context "About: ${*: -1}" "${@:2}"; }

@test "expire cancels an ask on a row the human answered after it was posted, however worded; not before, not another row, not a live or held one" {
  export AGENT_ASK_QUEUE_CMD="$REPO_ROOT/.local/bin/agent-queue"
  row_map
  mkdir -p "$HOME/.claude/sessions"
  printf '{"pid":%d,"sessionId":"sid-live"}\n' "$$" > "$HOME/.claude/sessions/$$.json"
  local first dup audit live held other two inword later id
  first="$(rpost home-config --kind approval 'CI row hc-820 is moot since lending was deleted; drop it?')"
  dup="$(CLAUDE_CODE_SESSION_ID=sid-gone rpost home-config --kind approval 'Cancel hc-820 as moot, since PR 1355 deleted seat lending?')"
  audit="$(rpost home-config --kind approval --audit-of q1 --options 'a=keep|b=override' 'The judge answered "CI row hc-820 is moot; drop it?" with "a"; your pick?')"
  live="$(CLAUDE_CODE_SESSION_ID=sid-live rpost home-config 'Is hc-820 still needed?')"
  held="$(rpost home-config 'Close hc-820 now?')"
  # agent-queue wants a checkout for a project the registry names, so the item is filed with none.
  PROJECT_MAP_FILE= AQ="$AGENT_ASK_QUEUE_CMD" legacy held "tags: ask:$held=approve" --project other "the hc-820 work" >/dev/null
  other="$(rpost agent-runtime 'Start board row ar-4328 again after its last 2 runs failed?')"
  two="$(rpost home-config 'Fold hc-820 into hc-821?')"
  # A row id inside another word is not the row.
  inword="$(rpost home-config 'Merge the xhc-820 and hc-820b notes?')"
  for id in "$dup" "$audit" "$live" "$held" "$other" "$two" "$inword"; do aged "$id" '-1 hour'; done
  "$AGENT_ASK" answer --by human "$first" approve 2>/dev/null
  # Posted after the answer: a new question on the row, not a duplicate.
  later="$(rpost home-config 'hc-820 cancel failed again; retry it?')"
  aged "$later" '+1 hour'
  run "$AGENT_ASK" expire --dry-run
  assert_success
  assert_line "home-config	$dup	cancel	duplicate of $first: the human answered \"approve\" on row hc-820 after this was asked"
  assert_line --regexp "^home-config	$audit	cancel	duplicate of $first: "
  for id in "$live" "$held" "$other" "$two" "$inword" "$later"; do refute_output --partial "$id"; done
  grep -qx 'status: pending' "$(ask_file "$dup")"
  run "$AGENT_ASK" expire
  run "$AGENT_ASK" show "$dup"
  assert_line 'status: cancelled'
  assert_line --regexp "^closed_reason: duplicate of $first: "
  for id in "$live" "$held" "$other" "$two" "$inword" "$later"; do grep -qx 'status: pending' "$(ask_file "$id")"; done
  # Only the human's answer settles a row: the judge's or an agent's does not.
  local q77 r77 q78 r78
  q77="$(rpost agent-runtime 'Cancel ar-77 as built?')"; r77="$(rpost agent-runtime 'Retry ar-77?')"
  q78="$(rpost agent-runtime 'Cancel ar-78 as built?')"; r78="$(rpost agent-runtime 'Retry ar-78?')"
  aged "$r77" '-1 hour'; aged "$r78" '-1 hour'
  "$AGENT_ASK" answer --by judge "$q77" yes 2>/dev/null
  "$AGENT_ASK" answer --by agent "$q78" yes 2>/dev/null
  run "$AGENT_ASK" expire --dry-run
  refute_output --partial "$r77"; refute_output --partial "$r78"
  # A registry with no tracker codes names no rows.
  local bare; bare="$(rpost agent-runtime 'Drop ar-4328 for good?')"
  aged "$bare" '-1 hour'
  "$AGENT_ASK" answer --by human "$other" retry 2>/dev/null
  printf '{"trackers":{}}\n' > "$PROJECT_MAP_FILE"
  run "$AGENT_ASK" expire --dry-run
  refute_output --partial "$bare"
  # Negative control: the same tree with the codes back closes it.
  row_map
  run "$AGENT_ASK" expire --dry-run
  assert_line --regexp "^agent-runtime	$bare	cancel	duplicate of $other: "
}

@test "expire cancels an audit on a row whose item landed after it was posted; not a question or approval, a failed item, a later audit, a live or held one" {
  # 2026-11-23: audit 9sW8iy of the judge's retry of tr-186 stayed pending after tr-186 landed.
  row_map
  mkdir -p "$HOME/.claude/sessions" "$SANDBOX/items"
  printf '{"pid":%d,"sessionId":"sid-live"}\n' "$$" > "$HOME/.claude/sessions/$$.json"
  # A queue stand-in: ask-holds prints the holds file, show the item's JSON as agent-queue show --json does.
  : > "$SANDBOX/holds"
  # The command is a word list (agent-ask splits it), so it lives outside the sandbox path, which has a space.
  cat > "$BATS_TEST_TMPDIR/aq" <<FAKE
#!/usr/bin/env bash
case "\$1" in
  ask-holds) cat "$SANDBOX/holds" ;;
  show) cat "$SANDBOX/items/\$2.json" 2>/dev/null || { echo "agent-queue: no item: \$2" >&2; exit 1; } ;;
esac
FAKE
  chmod +x "$BATS_TEST_TMPDIR/aq"
  export AGENT_ASK_QUEUE_CMD="$BATS_TEST_TMPDIR/aq"
  # item <slug> <outcome> <finished offset> <pr number>
  item() { printf '{"slug":"%s","outcome":"%s","finished":"%s","pr":"o/r#%s"}\n' "$1" "$2" "$(date -u -d "$3" +%FT%TZ)" "$4" > "$SANDBOX/items/$1.json"; }
  # aud <n> <question>: an audit of the judge's answer to it, the session id from the caller's env.
  aud() { rpost agent-runtime --kind approval --audit-of "q$1" --options 'retry=keep|drop=override' "The judge answered \"$2\" with \"retry\"; your pick?"; }
  local audit gone deploy live held failed later id
  audit="$(aud 1 'Start board row ar-186 again after its last 2 runs failed?')"
  gone="$(CLAUDE_CODE_SESSION_ID=sid-gone aud 2 'Retry ar-186?')"
  # A question or approval on the row is about what comes after it, so the landing settles neither.
  deploy="$(CLAUDE_CODE_SESSION_ID=sid-gone2 rpost agent-runtime --kind approval 'ar-186 is about to merge; deploy it?')"
  live="$(CLAUDE_CODE_SESSION_ID=sid-live aud 3 'Is ar-186 still needed?')"
  held="$(aud 4 'Close ar-186 now?')"
  printf 'x\t%s\t\n' "$held" > "$SANDBOX/holds"
  failed="$(aud 5 'Start board row ar-187 again after its last 2 runs failed?')"
  later="$(aud 6 'Deploy ar-186?')"
  for id in "$audit" "$gone" "$deploy" "$live" "$held" "$failed"; do aged "$id" '-2 hours'; done
  aged "$later" '-30 minutes'
  # Negative control: no item has landed yet, so nothing closes.
  run "$AGENT_ASK" expire --dry-run
  assert_success
  for id in "$audit" "$gone" "$deploy" "$live" "$held" "$failed" "$later"; do refute_output --partial "$id"; done
  item ar-186 landed '-1 hour' 1411
  item ar-187 failed '-1 hour' 1412
  run "$AGENT_ASK" expire --dry-run
  assert_success
  assert_line "agent-runtime	$audit	cancel	moot: row ar-186 landed (o/r#1411) after this was asked"
  assert_line "agent-runtime	$gone	cancel	moot: row ar-186 landed (o/r#1411) after this was asked"
  for id in "$deploy" "$live" "$held" "$failed" "$later"; do refute_output --partial "$id"; done
  grep -qx 'status: pending' "$(ask_file "$audit")"
  # A queue that cannot be read closes nothing.
  run env AGENT_ASK_QUEUE_CMD=false "$AGENT_ASK" expire
  refute_output --partial "$audit"
  run "$AGENT_ASK" expire
  assert_success
  run "$AGENT_ASK" show "$audit"
  assert_line 'status: cancelled'
  assert_line 'closed_reason: moot: row ar-186 landed (o/r#1411) after this was asked'
  for id in "$deploy" "$live" "$held" "$failed" "$later"; do grep -qx 'status: pending' "$(ask_file "$id")"; done
}

@test "expire cancels a today or tonight ask once its day is over and DATED_HOURS have passed; an undated or held one stays" {
  export AGENT_ASK_QUEUE_CMD="$REPO_ROOT/.local/bin/agent-queue"
  mkdir -p "$HOME/.claude/sessions"
  printf '{"pid":%d,"sessionId":"sid-live"}\n' "$$" > "$HOME/.claude/sessions/$$.json"
  local past fresh late plain held live resumes id
  past="$(CLAUDE_CODE_SESSION_ID=sid-gone "$AGENT_ASK" post --project demo --resume 'run: agent-ask reopen' 'Who gets a Steam key for todays playtest?')"
  live="$(CLAUDE_CODE_SESSION_ID=sid-live "$AGENT_ASK" post --project demo 'Hand out the keys today?')"
  resumes="$("$AGENT_ASK" post --project demo --resume 'run: true' 'Cut the build today?')"
  fresh="$("$AGENT_ASK" post --project demo 'Ship the build tonight?')"
  late="$("$AGENT_ASK" post --project demo 'Run the backup this evening?')"
  plain="$("$AGENT_ASK" post --project demo 'Which playtest build ships?')"
  held="$("$AGENT_ASK" post --project other 'Start the today phase?')"
  AQ="$AGENT_ASK_QUEUE_CMD" legacy held "tags: ask:$held=approve" --project other "the today phase" >/dev/null
  for id in "$past" "$plain" "$held" "$live" "$resumes"; do aged "$id" '-2 days'; done
  # Posted at the end of yesterday: its day is over, so DATED_HOURS since the post decide it.
  sed -i "s/^created: .*/created: $(date -d 'yesterday 23:59' +%Y-%m-%dT%H:%M:%S%z)/" "$(ask_file "$late")"
  printf 'DATED_HOURS=48\n' > "$BATS_TEST_TMPDIR/park.conf"
  export AGENT_ASK_PARK_CONF="$BATS_TEST_TMPDIR/park.conf"
  run "$AGENT_ASK" expire
  assert_success
  assert_output "demo	$past	cancel	expired: it asked about today on $(date -d '-2 days' +%F), which has passed"
  grep -qx 'status: cancelled' "$(ask_file "$past")"
  printf 'DATED_HOURS=0\n' > "$AGENT_ASK_PARK_CONF"
  run "$AGENT_ASK" expire
  assert_output --regexp "^demo	$late	cancel	expired: it asked about this evening on [0-9-]+, which has passed$"
  for id in "$fresh" "$plain" "$held" "$live" "$resumes"; do grep -qx 'status: pending' "$(ask_file "$id")"; done
}

@test "a hold the human set is no judge input, and a verdict naming one settles nothing" {
  export AGENT_ASK_QUEUE_CMD="$REPO_ROOT/.local/bin/agent-queue"
  unset AGENT_ASK_NO_JUDGE
  human_hold release-cut human 'No playground release until epic ucp-2709 lands'
  local opts='tag=cut the tag now|wait=wait for the release cleanup' id
  # A hold narrows by agent-hold grant, which the queue's gate reads, never by its reason text.
  fake_judge "$(score external wait | jq -c '.settled_by = "hold:release-cut"')"
  id="$("$AGENT_ASK" post --project demo --options "$opts" --recommend tag 'cut the release tag?' 2>/dev/null)"
  run "$AGENT_ASK" show "$id"
  assert_line 'status: pending'
  refute_line 'answered_by: hold'
  refute grep -q 'release-cut' "$BATS_TEST_TMPDIR/judge.calls"
  run "$AGENT_ASK" sweep demo
  refute_output --partial 'hold release-cut'
  grep -qx 'status: pending' "$(ask_file "$id")"
}

@test "a verdict naming an older ask on the same question joins it and cancels the new one" {
  export AGENT_ASK_QUEUE_CMD="$REPO_ROOT/.local/bin/agent-queue"
  unset AGENT_ASK_NO_JUDGE
  local first second third opts='done=I logged it in|later=not now'
  first="$(AGENT_ASK_NO_JUDGE=1 CLAUDE_CODE_SESSION_ID=sid-a "$AGENT_ASK" post --project demo --options "$opts" 'log Codex in on razer?')"
  aged "$first" '-1 hour'
  fake_judge "$(score knowledge "" | jq -c --arg t "ask:$first" '.settled_by = $t')"
  run --separate-stderr env CLAUDE_CODE_SESSION_ID=sid-b "$AGENT_ASK" post --project other --options "$opts" 'sign Codex in on razer?'
  assert_success
  assert_output "$first"
  [[ "$stderr" == *"the same question is already ask $first"* ]]
  grep -q -- "- $first (demo): log Codex in on razer?" "$BATS_TEST_TMPDIR/judge.calls"
  run "$AGENT_ASK" show "$first"
  assert_line 'status: pending'; assert_line 'claude_session: sid-a'; assert_line 'claude_session: sid-b'
  second="$(grep -l 'sign Codex in' "$HOME"/.agent/asks/other/*.md)"
  grep -qx 'status: cancelled' "$second"
  grep -qx "closed_reason: joined $first: the same question" "$second"
  # sweep: a session that closed over its ask (reopen-on-answer) is reopened by the one it joined.
  third="$(AGENT_ASK_NO_JUDGE=1 CLAUDE_CODE_SESSION_ID=sid-c "$AGENT_ASK" post --project third --options "$opts" 'codex login on razer?')"
  CLAUDE_CODE_SESSION_ID=sid-c "$AGENT_ASK" reopen-on-answer "$third" 2>/dev/null
  run "$AGENT_ASK" sweep third
  assert_line --regexp "^third	$third	joined $first	"
  run "$AGENT_ASK" show "$first"
  assert_line 'claude_session: sid-c'; assert_line 'reopen: sid-c'; assert_line 'resume: run: agent-ask reopen'
  # An ask with no session to move is not joined: nothing would get the answer.
  run --separate-stderr "$AGENT_ASK" post --project fifth --options "$opts" 'codex on razer, headless?'
  refute_output "$first"
  grep -qx 'status: pending' "$(ask_file "$output")"
  # Negative control: an ask that is no longer pending takes no one.
  "$AGENT_ASK" answer "$first" done 2>/dev/null
  run env CLAUDE_CODE_SESSION_ID=sid-d "$AGENT_ASK" post --project fourth --options "$opts" 'codex on razer again?'
  refute_output "$first"
  grep -qx 'status: pending' "$(ask_file "$output")"
}

@test "the card says where the answer goes once the session is gone" {
  local gone live loose resumed
  # A live session is a Claude process file naming it whose pid runs (this test's own pid).
  mkdir -p "$HOME/.claude/sessions"
  printf '{"pid":%d,"sessionId":"sid-1"}\n' "$$" > "$HOME/.claude/sessions/$$.json"
  # sid-9's and sid-8's files name pids that are not running, so they are gone all the same.
  printf '{"pid":999999999,"sessionId":"sid-9"}\n' > "$HOME/.claude/sessions/999999999.json"
  printf '{"pid":999999998,"sessionId":"sid-8"}\n' > "$HOME/.claude/sessions/999999998.json"
  live="$(CLAUDE_CODE_SESSION_ID=sid-1 post demo 'live?')"
  gone="$(CLAUDE_CODE_SESSION_ID=sid-9 post demo 'gone?')"
  resumed="$(CLAUDE_CODE_SESSION_ID=sid-8 "$AGENT_ASK" post --project demo --resume '/captain resume' 'resumed?')"
  loose="$(post demo 'headless?')"
  # Only sid-8 is a Claude conversation claude --resume can open: it has a transcript. sid-9 has
  # none, like a Codex thread that posted under its own id, so nothing offers to reopen it.
  mkdir -p "$HOME/.claude/projects/p"
  printf '{"type":"user","cwd":"%s","sessionId":"sid-8"}\n' "$HOME" >"$HOME/.claude/projects/p/sid-8.jsonl"
  run "$AGENT_ASK" card "$gone"
  assert_output --partial 'session gone: the answer becomes a row on the demo board'
  refute_output --partial 'g reopens'
  run "$AGENT_ASK" target "$gone"
  assert_failure
  assert_output 'no Claude conversation sid-9 to reopen; answer it here'
  run "$AGENT_ASK" card "$resumed"
  assert_output --partial 'session gone: the answer starts `/captain resume`'
  assert_output --partial 'g reopens the session'
  # Negative controls: a live session, and an ask no session owns.
  run "$AGENT_ASK" card "$live"
  assert_output --partial 'the answer goes to the asking session'
  refute_output --partial 'session gone'
  refute_output --partial 'g reopens'
  run "$AGENT_ASK" card "$loose"
  assert_output --partial 'no session is waiting: the answer becomes a row on the demo board'
  refute_output --partial 'session gone'
  refute_output --partial 'g reopens'
  # The questions panel's gone mark reads the same source.
  run "$AGENT_ASK" live-sessions
  assert_output 'sid-1'
}

@test "the card says a live session hears the answer and a prompt resume starts only once it has ended" {
  local id
  mkdir -p "$HOME/.claude/sessions"
  printf '{"pid":%d,"sessionId":"sid-1"}\n' "$$" > "$HOME/.claude/sessions/$$.json"
  id="$(CLAUDE_CODE_SESSION_ID=sid-1 "$AGENT_ASK" post --project demo --resume '/captain resume' 'both?')"
  run "$AGENT_ASK" card "$id"
  assert_output --partial 'the answer goes to the asking session; `/captain resume` starts only if it has ended'
  refute_output --partial 'session gone'
  # Negative control: a `run:` resume is the asking script's own step, so it starts beside the session.
  "$AGENT_ASK" cancel "$id" moot 2>/dev/null
  id="$(CLAUDE_CODE_SESSION_ID=sid-1 "$AGENT_ASK" post --project demo --resume 'run: own-step' 'both again?')"
  run "$AGENT_ASK" card "$id"
  assert_output --partial 'the answer goes to the asking session and starts `run: own-step`'
}

@test "cancel records its reason" {
  local id; id="$(post demo 'ship it?')"
  "$AGENT_ASK" cancel "$id" superseded by the v1.19 gate 2>/dev/null
  grep -q '^closed_reason: superseded by the v1.19 gate$' "$(ask_file "$id")"
}

# ── post: where an ask is filed ──────────────────────────────────────────────

registry() {
  mkdir -p "$HOME/.config/shared-hooks"
  ln -sf "$REPO_ROOT/.config/shared-hooks/project-name.sh" "$HOME/.config/shared-hooks/project-name.sh"
  export PROJECT_MAP_FILE="$SANDBOX/project-map.json"
  printf '%s\n' '{"paths":{"/r/big":"big-platform"},
    "trackers":{"_comment":"x","notes-cockpit":{"repo":"dotfiles"},"big-platform":{"names":["monorepo"]},
      "shop":{"repo":"big-platform","path":"apps/shop"}}}' > "$PROJECT_MAP_FILE"
}

@test "post refuses an explicit project the registry does not know, or another spelling of one" {
  registry
  run "$AGENT_ASK" post --project shpo 'typo?'
  assert_failure 2
  run "$AGENT_ASK" post --project monorepo 'alias?'
  assert_failure 2
  # negative control: canonical names from every part of the registry are accepted
  for p in big-platform shop notes-cockpit; do
    run "$AGENT_ASK" post --project "$p" 'ok?'
    assert_success
  done
}

# ── the answer judge (shadow) ────────────────────────────────────────────────

# fake_judge <json>: a judge command that prints <json>, as agentctl-run prints a schema reply, and logs its prompt.
# Outside the sandbox dir: its path has a space, and the judge command is a word list.
# score <what> [answer] [reason]: a schema reply whose criteria derive <what>. `not-<id>` takes a
# needed criterion away, a criterion id sets it, and anything else is the ask's type, which an
# answerable verdict names. SCORE_TYPE sets the type beside a criterion, SCORE_LEVEL the impact (self).
score() {
  jq -cn --arg c "$1" --arg a "${2:-}" --arg r "${3:-x}" --arg t "${SCORE_TYPE:-ship_deploy}" --arg l "${SCORE_LEVEL:-self}" '
    ["knowledge", "external", "taste", "unclear-ask", "against-precedent", "reversible", "grounded"] as $ids
    | {decision: "d", impact: {evidence: "q impact", level: $l}}
    + ({knowledge: 0, external: 0, taste: 0, "unclear-ask": 0, "against-precedent": 0, reversible: 1, grounded: 1}
       | with_entries(.value = {evidence: (if .value == 1 then "q \(.key)" else "" end), met: (.value == 1)}))
    | if ($c | startswith("not-")) then .[$c[4:]] = {evidence: "q not", met: false}
      elif ($ids | index($c)) then .[$c] = {evidence: "q \($c)", met: true} else . end
    | {type: (if ($ids | index($c)) or ($c | startswith("not-")) then $t else $c end), decisions: [.], reason: $r, answer: $a}'
}

fake_judge() {
  cat > "$BATS_TEST_TMPDIR/judge" <<SH
#!/usr/bin/env bash
printf '%s\n' "\$*" >> "$BATS_TEST_TMPDIR/judge.calls"
printf '%s\n' "\$AGENTCTL_CALL_ID" > "$BATS_TEST_TMPDIR/judge.id"
printf '%s\n' '$1'
SH
  chmod +x "$BATS_TEST_TMPDIR/judge"
  export AGENT_ASK_JUDGE_CMD="$BATS_TEST_TMPDIR/judge"
}

@test "a judge budget stop leaves the ask not judged, with no stale verdict; any other exit is an error" {
  fake_judge "$(score ship_deploy "" "landing is standing authorization")"
  local id; id="$("$AGENT_ASK" post --project demo --options 'yes=do it|no=leave it' --recommend yes 'open the PR?')"
  run "$AGENT_ASK" judge "$id"
  assert_success
  printf '#!/usr/bin/env bash\nexit 75\n' > "$BATS_TEST_TMPDIR/judge"
  run "$AGENT_ASK" judge "$id"
  assert_failure 75
  run "$AGENT_ASK" show "$id"
  refute_line --regexp '^judge(_reason|_rule|_call|d_at)?: '
  assert_line 'status: pending'
  run env COLUMNS=200 "$AGENT_ASK" card "$id"
  assert_equal "${lines[-2]}" 'Judge: not judged'
  # negative control: a call that failed is still an error verdict
  printf '#!/usr/bin/env bash\nexit 7\n' > "$BATS_TEST_TMPDIR/judge"
  run "$AGENT_ASK" judge "$id"
  assert_failure 1
  run "$AGENT_ASK" show "$id"
  assert_line 'judge: error'
}

@test "judge records its call and reason, and leaves the ask pending" {
  fake_judge "$(score ship_deploy "" "landing is standing authorization")"
  local id; id="$("$AGENT_ASK" post --project demo --options 'yes=do it|no=leave it' --recommend yes 'open the PR?')"
  run "$AGENT_ASK" judge "$id"
  assert_success
  run "$AGENT_ASK" show "$id"
  assert_line 'judge: take-recommend'
  assert_line 'judge_reason: landing is standing authorization'
  assert_line 'judge_rule: ship_deploy'
  assert_line "judge_call: $(cat "$BATS_TEST_TMPDIR/judge.id")"
  assert_line 'status: pending'
  assert_line --regexp '^judged_at: .+'
  # the input carries the ask; the policy is the agent's PROMPT, added by agentctl-run
  run cat "$BATS_TEST_TMPDIR/judge.calls"
  assert_output --partial 'open the PR?'
  refute_output --partial 'Always `human`'
}

@test "judge never sends an approval to the model, and the approval's judge is the human" {
  fake_judge '{"call":"answer","answer":"approve","reason":"x"}'
  local id; id="$("$AGENT_ASK" post --project demo --kind approval 'merge #1?')"
  run "$AGENT_ASK" judge "$id"
  assert_success
  assert [ ! -e "$BATS_TEST_TMPDIR/judge.calls" ]
  run "$AGENT_ASK" show "$id"
  assert_line 'judge: human'
  refute_line --partial 'answer: approve'
}

@test "judge turns a call the ask cannot carry out into human" {
  fake_judge "$(score engineering_design)"
  local id; id="$(post demo 'no recommendation here?')"
  "$AGENT_ASK" judge "$id"
  run "$AGENT_ASK" show "$id"
  assert_line 'judge: human'
}

@test "judge scores a pending ask again and replaces its old verdict, but leaves an answered one" {
  fake_judge "$(score knowledge "" "only you know")"
  local id; id="$("$AGENT_ASK" post --project demo --options 'yes=do it|no=leave it' --recommend yes 'open the PR?')"
  "$AGENT_ASK" judge "$id"
  run "$AGENT_ASK" show "$id"; assert_line 'judge: human'; assert_line 'judge_rule: knowledge'
  fake_judge "$(score ship_deploy "" "landing is standing authorization")"
  "$AGENT_ASK" judge "$id"
  run "$AGENT_ASK" show "$id"
  assert_line 'judge: take-recommend'
  assert_line 'judge_rule: ship_deploy'
  assert_line 'judge_reason: landing is standing authorization'
  assert_equal "$(grep -c '^judge_rule: ' "$HOME/.agent/asks/demo/$id.md")" 1
  # negative control: an answered ask keeps the verdict it is scored on, and no call is made
  "$AGENT_ASK" answer "$id" no 2>/dev/null
  rm -f "$BATS_TEST_TMPDIR/judge.calls"
  run "$AGENT_ASK" judge "$id"
  assert_failure
  assert [ ! -e "$BATS_TEST_TMPDIR/judge.calls" ]
  run "$AGENT_ASK" show "$id"; assert_line 'judge: take-recommend'
}

@test "sweep judges the pending queue again, answers live classes as the judge and leaves the rest" {
  export AGENT_ASK_DELAY_RULES=ship_deploy@repo=0
  local live shadow gate done
  live="$("$AGENT_ASK" post --project demo --options 'fix=fix it|wait=wait' --recommend fix 'fix the flake?')"
  shadow="$("$AGENT_ASK" post --project other --options 'a=one|b=two' --recommend a 'which mic?')"
  gate="$("$AGENT_ASK" post --project demo --kind approval 'merge #9?')"
  done="$("$AGENT_ASK" post --project demo --options 'x=x|y=y' --recommend x 'old?')"
  "$AGENT_ASK" answer "$done" y 2>/dev/null
  # the stale verdict an older policy left on the live one
  printf 'judge: human\njudge_reason: options are unlabeled\n' >> "$HOME/.agent/asks/demo/$live.md"
  cat > "$BATS_TEST_TMPDIR/judge" <<SH
#!/usr/bin/env bash
printf '%s\n' "\$*" >> "$BATS_TEST_TMPDIR/judge.calls"
case "\$*" in
  *'fix the flake?'*) printf '%s\n' '$(score ship_deploy "" "rules say fix failing CI yourself.")' ;;
  *) printf '%s\n' '$(score knowledge "" "only you can test the mic")' ;;
esac
SH
  chmod +x "$BATS_TEST_TMPDIR/judge"
  export AGENT_ASK_JUDGE_CMD="$BATS_TEST_TMPDIR/judge"
  run "$AGENT_ASK" sweep --all
  assert_success
  assert_line "demo	$live	answered fix	ship_deploy	rules say fix failing CI yourself."
  assert_line "other	$shadow	yours	knowledge	only you can test the mic"
  assert_line --regexp "^demo	$gate	yours	gate	"
  refute_output --partial "$done"
  run "$AGENT_ASK" show "$live"
  assert_line 'status: answered'; assert_line 'answer: fix'; assert_line 'answered_by: judge'
  refute_line 'judge_reason: options are unlabeled'
  run "$AGENT_ASK" show "$shadow"; assert_line 'status: pending'
  run "$AGENT_ASK" show "$gate"; assert_line 'status: pending'
  # an ask with no live session and no resume is filed as a row, saying the judge answered
  "$AGENT_ASK" deliver --all 2>/dev/null
  assert_called "notes ptask"
  assert_equal "$("$AGENT_ASK" list --all --pending | grep -c .)" 2
}

@test "count --all is Home's Question figure through hub-figure, ? when unread; a project's count is its own pending files" {
  post demo 'ship it?' >/dev/null
  printf '#!/bin/sh\n[ "$1" = needs_question ] && echo 17 || echo "?"\n' >"$SANDBOX/bin/hub-figure"
  chmod +x "$SANDBOX/bin/hub-figure"
  assert_equal "$("$AGENT_ASK" count --all)" 17
  assert_equal "$("$AGENT_ASK" count demo)" 1
  # Negative control: an unread figure, no count; never a 0. A reader that fails, not a removed
  # one: removed, PATH found the workstation's own hub-figure and its live count (ar-4589).
  printf '#!/bin/sh\nexit 1\n' >"$SANDBOX/bin/hub-figure"
  assert_equal "$("$AGENT_ASK" count --all)" '?'
}

# 2026-11-07: the judge answered itX9A3 under a queued phase, and agent-queue releases an ask only
# on the human's answer, so the phase would have waited for good.
@test "sweep answers live an ask a queue item waits on, as it does a free one" {
  export AGENT_ASK_DELAY_RULES=ship_deploy@repo=0 AGENT_ASK_QUEUE_CMD="$REPO_ROOT/.local/bin/agent-queue"
  local held free
  held="$("$AGENT_ASK" post --project demo --options 'fix=fix it|wait=wait' --recommend fix 'fix the flake?')"
  free="$("$AGENT_ASK" post --project other --options 'fix=fix it|wait=wait' --recommend fix 'fix the flake too?')"
  AQ="$AGENT_ASK_QUEUE_CMD" legacy p3 "tags: ask:$held=fix tier3" --project demo "the live phase" >/dev/null
  fake_judge "$(score ship_deploy "" "rules say fix failing CI yourself.")"
  run "$AGENT_ASK" sweep --all
  assert_success
  run "$AGENT_ASK" show "$held"; assert_line 'answered_by: judge'
  run "$AGENT_ASK" show "$free"; assert_line 'answered_by: judge'
}

@test "a judge answer typed into a live session names the judge, its rule and its reason" {
  unset AGENT_ASK_NO_RESUME
  export AGENT_ASK_DELAY_RULES=ship_deploy@repo=0
  printf '{"session_id":"sid-7","pane":"%%7","status":"idle"}\n' > "$NOTES_FIXTURE/agent-panel.list"
  local id; id="$(CLAUDE_CODE_SESSION_ID=sid-7 "$AGENT_ASK" post --project demo --options 'fix=fix it|wait=wait' --recommend fix 'fix it here?')"
  fake_judge "$(score ship_deploy "" "rules say fix failing CI yourself.")"
  "$AGENT_ASK" sweep demo >/dev/null; "$AGENT_ASK" deliver --all 2>/dev/null
  assert_called "agent-panel send --pane %7 Answer to ask $id: fix (the judge, ship_deploy: rules say fix failing CI yourself; the human can override in this session)"
  # negative control: a human answer keeps the plain text
  id="$(CLAUDE_CODE_SESSION_ID=sid-7 "$AGENT_ASK" post --project demo --options 'a=a|b=b' 'pick?')"
  "$AGENT_ASK" answer "$id" b 2>/dev/null; "$AGENT_ASK" deliver --all 2>/dev/null
  assert_called "agent-panel send --pane %7 Answer to ask $id: b"
}

@test "judge records a free answer, and a reply with no verdict is an error verdict" {
  fake_judge "$(score engineering_design "the simpler one" "no product effect")"
  local id; id="$(post demo 'which way?')"
  "$AGENT_ASK" judge "$id"
  run "$AGENT_ASK" show "$id"
  assert_line 'judge: answer:the simpler one'
  fake_judge 'not json'
  id="$(post demo 'again?')"
  run "$AGENT_ASK" judge "$id"
  assert_failure
  run "$AGENT_ASK" show "$id"
  assert_line 'judge: error'
  assert_line 'judge_reason: the reply had no verdict: not json'
  assert_line --regexp '^judge_call: [0-9a-f]{12}$'
}

@test "judge: prose around a verdict is an error (negative control)" {
  fake_judge 'thinking...
ASK-JUDGE-START
{"call":"human","rule":"taste","answer":"","reason":"x"}
ASK-JUDGE-END'
  id="$(AGENT_ASK_NO_JUDGE=1 post demo 'wrapped?')"
  run "$AGENT_ASK" judge "$id"
  assert_failure
  run "$AGENT_ASK" show "$id"
  assert_line 'judge: error'
}

@test "judge: a partial score and a failed call are error verdicts with their reason" {
  fake_judge "$(score engineering_design | jq -c 'del(.decisions[0].knowledge)')"
  local id; id="$("$AGENT_ASK" post --project demo --options 'yes=do it|no=leave it' --recommend yes 'open the PR?')"
  run "$AGENT_ASK" judge "$id"
  assert_failure
  run "$AGENT_ASK" show "$id"
  assert_line 'judge: error'
  assert_line --partial 'judge_reason: the reply had no verdict'
  refute_line --partial 'judge_rule:'
  # no decisions is no score, never clear
  fake_judge '{"decisions":[],"reason":"x","answer":""}'
  id="$(post demo 'empty?')"
  run "$AGENT_ASK" judge "$id"
  assert_failure
  run "$AGENT_ASK" show "$id"
  assert_line 'judge: error'
  # a call that fails says how, from its stderr
  printf '#!/usr/bin/env bash\necho "rate limited" >&2; exit 7\n' > "$BATS_TEST_TMPDIR/judge"
  id="$(post demo 'again?')"
  run "$AGENT_ASK" judge "$id"
  assert_failure
  run "$AGENT_ASK" show "$id"
  assert_line 'judge: error'
  assert_line 'judge_reason: call failed (exit 7): rate limited'
}

@test "judge derives the call from the score" {
  check() {
    fake_judge "$(score "$1")"
    local id; id="$("$AGENT_ASK" post --project demo --options 'yes=do it|no=leave it' --recommend yes --context "$1 is the case under test" "case $1?")"
    "$AGENT_ASK" judge "$id"
    run "$AGENT_ASK" show "$id"
    assert_line "judge: $2"
    assert_line "judge_rule: $3"
  }
  check knowledge human knowledge
  check external human external
  check taste human taste
  check unclear-ask human unclear-ask
  check not-reversible human reversible
  check not-grounded take-recommend ship_deploy
  check against-precedent human against-precedent
  check ship_deploy take-recommend ship_deploy
  check other take-recommend other
}

@test "judge: every human criterion beats the type, however safe the type looks" {
  export AGENT_ASK_DELAY_RULES=ship_deploy@repo=0
  unset AGENT_ASK_NO_JUDGE
  fake_judge "$(SCORE_TYPE=ship_deploy score external)"
  local id; id="$("$AGENT_ASK" post --project demo --options 'yes=do it|no=leave it' --recommend yes 'ship it?' 2>/dev/null)"
  run "$AGENT_ASK" show "$id"
  assert_line 'status: pending'
  assert_line 'judge_rule: external'
  assert_line 'judge_type: ship_deploy'
  assert_line 'judge_evidence: q external'
  # negative control: the same score with external clear is answered
  fake_judge "$(score ship_deploy)"
  id="$("$AGENT_ASK" post --project demo --options 'yes=do it|no=leave it' --recommend yes 'land it?' 2>/dev/null)"
  run "$AGENT_ASK" show "$id"
  assert_line 'status: answered'
  assert_line 'judge_evidence: q grounded'
}

@test "judge: grounded is noted, never a stop: a live type answers, a shadow type only says so" {
  export AGENT_ASK_DELAY_RULES=ship_deploy@repo=0
  unset AGENT_ASK_NO_JUDGE
  fake_judge "$(SCORE_TYPE=ship_deploy score not-grounded)"
  local id; id="$("$AGENT_ASK" post --project demo --options 'yes=do it|no=leave it' --recommend yes 'ship it?' 2>/dev/null)"
  run "$AGENT_ASK" show "$id"
  assert_line 'status: answered'
  assert_line 'answered_by: judge'
  assert_line 'judge_met: reversible'
  # negative control: the same score on a type that is not live stays with the human
  fake_judge "$(SCORE_TYPE=ci_capacity_ops score not-grounded)"
  id="$("$AGENT_ASK" post --project demo --options 'yes=do it|no=leave it' --recommend yes 'quarantine it?' 2>/dev/null)"
  run "$AGENT_ASK" show "$id"
  assert_line 'status: pending'
  assert_line 'judge_rule: ci_capacity_ops'
}

@test "judge: the hour-gate rule is in the policy; a repo-level ci_capacity_ops ask is answered, a fleet-level one is not" {
  export AGENT_ASK_DELAY_RULES=ci_capacity_ops@repo=0
  unset AGENT_ASK_NO_JUDGE
  local policy="$REPO_ROOT/.config/agent-ask/policy.md"
  # the model reads this text, so the test pins only its anchors: the hour, the cause fix, the doc, the young and unstated gate
  run grep -E '^- A merge gate the ask states has queued or run past about an hour' "$policy"
  assert_success
  assert_output --partial 'investigate and fix its cause'
  assert_output --partial '~/.local/src/docs/ci.md'
  assert_output --partial 'only minutes old, or one with no age stated, is not this rule'
  refute_output --regexp '[^ -~]'
  # a gate past an hour, grounded and reversible at repo level: the judge answers the recommendation
  fake_judge "$(SCORE_TYPE=ci_capacity_ops SCORE_LEVEL=repo score ci_capacity_ops)"
  local id; id="$("$AGENT_ASK" post --project demo --options 'wait=leave it open|investigate=find why the gate queued over an hour' --recommend investigate 'PR 12 gate queued over an hour: wait or investigate?' 2>/dev/null)"
  run "$AGENT_ASK" show "$id"
  assert_line 'status: answered'
  assert_line 'answered_by: judge'
  assert_line 'answer: investigate'
  assert_line 'judge_type: ci_capacity_ops'
  # negative control: the same gate scored fleet-wide is not answered, since only repo is live
  fake_judge "$(SCORE_TYPE=ci_capacity_ops SCORE_LEVEL=fleet score ci_capacity_ops)"
  id="$("$AGENT_ASK" post --project demo --options 'wait=leave it open|investigate=find why the pool queued over an hour' --recommend investigate 'every gate queued over an hour: wait or investigate?' 2>/dev/null)"
  run "$AGENT_ASK" show "$id"
  assert_line 'status: pending'
  assert_line 'judge_type: ci_capacity_ops'
}

@test "judge: other is never live, even when DELAY_RULES names it" {
  export AGENT_ASK_DELAY_RULES='other@self=0 ship_deploy@repo=0'
  unset AGENT_ASK_NO_JUDGE
  fake_judge "$(score other)"
  local id; id="$("$AGENT_ASK" post --project demo --options 'yes=do it|no=leave it' --recommend yes 'no type fits?' 2>/dev/null)"
  run "$AGENT_ASK" show "$id"
  assert_line 'status: pending'
  assert_line 'judge: take-recommend'
  assert_line 'judge_rule: other'
  # negative control: the type beside it in the same list answers
  fake_judge "$(score ship_deploy)"
  id="$("$AGENT_ASK" post --project demo --options 'yes=do it|no=leave it' --recommend yes 'land it?' 2>/dev/null)"
  run "$AGENT_ASK" show "$id"; assert_line 'status: answered'
}

@test "judge: an answerable type that is not live says so on the card" {
  fake_judge "$(score ship_deploy "" "landing is standing")"
  local id; id="$("$AGENT_ASK" post --project demo --options 'yes=do it|no=leave it' --recommend yes 'land it?')"
  "$AGENT_ASK" judge "$id"
  run env COLUMNS=200 "$AGENT_ASK" card "$id"
  assert_equal "${lines[-2]}" 'Judge: would take the recommendation, type not proven (ship_deploy) - landing is standing'
}

@test "judge: a reply with no type is no verdict" {
  fake_judge "$(score ship_deploy | jq -c 'del(.type)')"
  local id; id="$(post demo 'which?')"
  run "$AGENT_ASK" judge "$id"
  assert_failure
  run "$AGENT_ASK" show "$id"; assert_line 'judge: error'
}

@test "judge: a bundle scores its worst item" {
  bundle() { jq -cs '{type: .[0].type, decisions: map(.decisions[0]), reason: "x", answer: ""}' <(score engineering_design) <(score "$1"); }
  check() {
    fake_judge "$(bundle "$1")"
    local id; id="$("$AGENT_ASK" post --project demo --options 'yes=do it|no=leave it' --recommend yes --context "$1 is the item under test" "bundle $1?")"
    "$AGENT_ASK" judge "$id"
    run "$AGENT_ASK" show "$id"
    assert_line "judge: $2"
    assert_line "judge_rule: $3"
  }
  check external human external
  check not-reversible human reversible
  # the type is the whole ask's, so an answerable bundle names it
  check ship_deploy take-recommend engineering_design
}

@test "judge: a reply scored on the picked act derives a park or a wait answerable and an outside act human-only" {
  # The derive layer only: the model's reading of policy.md (How to score) is checked live, by re-judging asks.
  # act <type> <criterion> <act>: a reply scoring one decision, the act the picked answer commits to (policy, How to score)
  act() { SCORE_TYPE=$1 score "$2" | jq -c --arg a "$3" '.decisions[0].decision = $a'; }
  check() {
    fake_judge "$1"
    local id; id="$("$AGENT_ASK" post --project demo --options "$2" --recommend "${2%%=*}" "$3")"
    "$AGENT_ASK" judge "$id"
    run "$AGENT_ASK" show "$id"
    assert_line "judge: $4"
    if [ "$4" = human ]; then assert_line 'judge_human_only: true'; else refute_line --partial 'judge_human_only'; fi
  }
  # rBINiU: park 611 rows, each kept with its links, is not bulk
  check "$(act cleanup_restructure cleanup_restructure 'park 611 rows, every row kept')" 'park=move them off the board, each kept|keep=leave them' 'what of the 611 old low rows?' take-recommend
  # fPyHyd: wait for the stuck check; the merge past it is the option turned down
  check "$(act proceed_or_hold proceed_or_hold 'wait for the queued DB job')" 'wait=wait for the job|admin=merge past it' 'wait for the stuck check or merge past it?' take-recommend
  # negative controls: the merge past red picked, and a public post, are outside acts
  check "$(act ship_deploy external 'merge PR 1661 past the unrun check')" 'admin=merge past it|wait=wait for the job' 'merge past the stuck check?' human
  check "$(act other external 'post the release note publicly')" 'post=post it publicly|hold=hold it' 'post the release note?' human
}

@test "judge: its own answer wins over the recommendation, and judge_met lists what held" {
  fake_judge "$(score engineering_design no)"
  local id; id="$("$AGENT_ASK" post --project demo --options 'yes=do it|no=leave it' --recommend yes 'which?')"
  "$AGENT_ASK" judge "$id"
  run "$AGENT_ASK" show "$id"
  assert_line 'judge: answer:no'
  assert_line 'judge_met: reversible grounded'
}

@test "judge: the policy, the schema and judge_derive name the same criteria and types" {
  . "$REPO_ROOT/.local/lib/judge.sh"
  local policy schema derive="$REPO_ROOT/.local/lib/judge.sh" file="$REPO_ROOT/.config/agent-ask/policy.md"
  local verdict="$REPO_ROOT/.config/agent-ask/verdict.schema.json"
  policy=$(judge_rules "$file" | grep -vx gate | sort)
  schema=$(jq -r '.properties.decisions.items.properties | keys[] | select(. != "decision" and . != "impact")' "$verdict" | sort)
  assert_equal "$policy" "$schema"
  assert_equal "$(printf '%s\n' $JUDGE_HUMAN_CRITERIA $JUDGE_NEEDED_CRITERIA grounded | sort)" "$schema"
  types() { sed -n 's/^- `\([a-z_]*\)`: .*/\1/p' "$1" | sort; }
  assert_equal "$(types "$file")" "$(jq -r '.properties.type.enum[]' "$verdict" | sort)"
  assert [ "$(types "$file" | wc -l)" -ge 13 ]
  # negative control: a type dropped from the policy no longer matches the schema
  sed '/^- `ship_deploy`/d' "$file" > "$BATS_TEST_TMPDIR/policy.md"
  refute [ "$(types "$BATS_TEST_TMPDIR/policy.md")" = "$(jq -r '.properties.type.enum[]' "$verdict" | sort)" ]
}

@test "judge: every policy rule id is a hard stop, so no DELAY_RULES row can name one" {
  . "$REPO_ROOT/.local/lib/judge.sh"
  local id; for id in $(judge_rules "$REPO_ROOT/.config/agent-ask/policy.md"); do
    [[ " $JUDGE_HARD_STOPS " == *" $id "* ]] || fail "$id is not in JUDGE_HARD_STOPS"
  done
  local t; for t in product_taste human_fact human_physical_action credential_or_account other; do
    [[ " $JUDGE_HARD_STOPS " == *" $t "* ]] || fail "$t is not in JUDGE_HARD_STOPS"
  done
}

@test "judge: an approval names the gate rule and no call" {
  local id; id="$("$AGENT_ASK" post --project demo --kind approval 'merge #2?')"
  "$AGENT_ASK" judge "$id"
  run "$AGENT_ASK" show "$id"
  assert_line 'judge_rule: gate'
  refute_line --partial 'judge_call:'
}

# -- knowledge asks, routed at post --

# the_ask [project]: the path of the one ask file a test posted.
the_ask() { find "$HOME/.agent/asks/${1:-demo}" -name '*.md'; }

@test "post: a credential for a service we run is refused with its admin path; an outside account is asked" {
  unset AGENT_ASK_NO_JUDGE
  # The capability gate after this check has its own test below.
  export AGENT_ASK_CAPABILITIES_DOC="$BATS_TEST_TMPDIR/absent.md"
  printf '%s\n' '# Credentials' '' '| Service | Admin path | Steps |' '|---|---|---|' \
    '| mem0 API keys | `POST /api-keys` with the admin JWT | x |' '' '## Other accounts' '| Steam | the human | x |' \
    > "$BATS_TEST_TMPDIR/credentials.md"
  export AGENT_ASK_CREDENTIALS_DOC="$BATS_TEST_TMPDIR/credentials.md"
  touch "$NOTES_FIXTURE/locked"
  fake_judge "$(SCORE_TYPE=credential_or_account score knowledge)"
  run --separate-stderr "$AGENT_ASK" post --project demo 'mint me a MEM0 key for the panel?'
  assert_failure 2
  assert_output ''
  [[ "$stderr" == *'a credential for mem0, a service we run'*'(POST /api-keys with the admin JWT)'* ]]
  run cat "$(the_ask)"
  assert_line 'status: cancelled'
  assert_line --regexp '^closed_reason: refused at post: a credential for mem0'
  rm -rf "$HOME/.agent/asks/demo"
  # negative controls: a gate and a resume ask each need the ask, so a held service does not cancel them
  run "$AGENT_ASK" post --project demo --kind gate 'mint me a MEM0 key for the panel?'
  assert_success
  run cat "$(the_ask)"
  assert_line 'status: pending'
  rm -rf "$HOME/.agent/asks/demo"
  run "$AGENT_ASK" post --project demo --resume 'echo go' 'mint me a MEM0 key for the panel?'
  assert_success
  run cat "$(the_ask)"
  assert_line 'status: pending'
  rm -rf "$HOME/.agent/asks/demo"
  # negative controls: a service named only past the first table, a word that only contains a
  # service's name, a service named only in the context, and a missing doc are no match
  for q in 'log in to Steam on the mini?' 'add mem0x to the panel?'; do
    run "$AGENT_ASK" post --project demo "$q"
    assert_success
    run cat "$(the_ask)"
    assert_line 'status: pending'
    rm -rf "$HOME/.agent/asks/demo"
  done
  run "$AGENT_ASK" post --project demo --context 'for the mem0 mirror' 'a Steam partner login?'
  assert_success
  run cat "$(the_ask)"
  assert_line 'status: pending'
  rm -rf "$HOME/.agent/asks/demo"
  export AGENT_ASK_CREDENTIALS_DOC="$BATS_TEST_TMPDIR/absent.md"
  run "$AGENT_ASK" post --project demo 'mint me a mem0 key?'
  assert_success
  # and the same text under another type is not a credential ask
  rm -rf "$HOME/.agent/asks/demo"
  export AGENT_ASK_CREDENTIALS_DOC="$BATS_TEST_TMPDIR/credentials.md"
  fake_judge "$(SCORE_TYPE=ship_deploy score knowledge)"
  run "$AGENT_ASK" post --project demo 'mint me a mem0 key?'
  assert_success
}

@test "post: a credential held in rbw is refused with its rbw get; a locked vault or a bare word is asked" {
  unset AGENT_ASK_NO_JUDGE
  export AGENT_ASK_CAPABILITIES_DOC="$BATS_TEST_TMPDIR/absent.md"
  export AGENT_ASK_CREDENTIALS_DOC="$BATS_TEST_TMPDIR/absent.md"
  printf '%s\n' github github-runner-exporter-pat > "$NOTES_FIXTURE/rbw.list"
  fake_judge "$(SCORE_TYPE=credential_or_account score knowledge)"
  run --separate-stderr "$AGENT_ASK" post --project demo 'can I have the GitHub-Runner-Exporter-PAT?'
  assert_failure 2
  [[ "$stderr" == *'a credential we hold in rbw: rbw get github-runner-exporter-pat'* ]]
  run cat "$(the_ask)"
  assert_line 'status: cancelled'
  rm -rf "$HOME/.agent/asks/demo"
  # negative control: a bare item name is too broad to match
  run "$AGENT_ASK" post --project demo 'a github token for the runner?'
  assert_success
  run cat "$(the_ask)"
  assert_line 'status: pending'
  rm -rf "$HOME/.agent/asks/demo"
  # negative control: a locked vault matches nothing
  touch "$NOTES_FIXTURE/locked"
  run "$AGENT_ASK" post --project demo 'can I have the github-runner-exporter-pat?'
  assert_success
  run cat "$(the_ask)"
  assert_line 'status: pending'
}

@test "post: a physical action becomes a hold and a sheet row, with no ask; a blocker or resume stays an ask" {
  unset AGENT_ASK_NO_JUDGE
  printf '%s\n' '- [ ] chore(demo): plug in the drive <!-- id:sh-9 -->' > "$NOTES_FIXTURE/ptask.added"
  printf '#!/usr/bin/env bash\nprintf "%%s\\n" "$*" >> "%s"\n' "$BATS_TEST_TMPDIR/hold.calls" > "$BATS_TEST_TMPDIR/hold"
  chmod +x "$BATS_TEST_TMPDIR/hold"
  export AGENT_ASK_HOLD_CMD="$BATS_TEST_TMPDIR/hold"
  fake_judge "$(SCORE_TYPE=human_physical_action score knowledge)"
  local ctx=$'the backup drive is in the drawer\ncapability: physical'
  run --separate-stderr "$AGENT_ASK" post --project demo --context "$ctx" 'plug in the drive?'
  assert_failure 2
  local f; f="$(the_ask)"
  local id; id="$(basename "$f" .md)"
  assert_output ""
  [[ "$stderr" == *"Filed sheet row sh-9 and hold human-$id"* ]]
  assert_called 'notes ptask demo add'
  assert_called "agent-hold release human-$id"
  run cat "$BATS_TEST_TMPDIR/hold.calls"
  assert_output "set human-$id --kind resource --by agent-ask the human must: plug in the drive? (agent-ask $id, a row on the demo sheet); release when done"
  run cat "$f"
  assert_line 'status: cancelled'
  assert_line --regexp '^closed_reason: routed at post: .*sheet row sh-9, hold human-'
  rm -rf "$HOME/.agent/asks/demo" "$BATS_TEST_TMPDIR/hold.calls"
  : > "$NOTES_FIXTURE/calls.log"
  # negative controls: a resume runs on the answer and a gate is the asker's to read, so each
  # stays an ask
  run "$AGENT_ASK" post --project demo --context "$ctx" --resume 'echo go' 'plug in the drive?'
  assert_success
  run cat "$(the_ask)"
  assert_line 'status: pending'
  rm -rf "$HOME/.agent/asks/demo"
  run "$AGENT_ASK" post --project demo --context "$ctx" --kind gate 'plug in the drive?'
  assert_success
  run cat "$(the_ask)"
  assert_line 'status: pending'
  assert_line 'kind: gate'
  assert [ ! -e "$BATS_TEST_TMPDIR/hold.calls" ]
  rm -rf "$HOME/.agent/asks/demo"
  # negative control: a row that cannot be added takes the hold back and leaves the ask
  echo 1 > "$NOTES_FIXTURE/ptask.add.rc"
  run "$AGENT_ASK" post --project demo --context "$ctx" 'plug in the drive?'
  assert_success
  run cat "$(the_ask)"
  assert_line 'status: pending'
  run tail -n1 "$BATS_TEST_TMPDIR/hold.calls"
  assert_output --regexp '^release human-'
  rm -rf "$HOME/.agent/asks/demo" "$NOTES_FIXTURE/ptask.add.rc"
  # negative control: a hold that cannot be set adds no row and leaves the ask
  printf '#!/usr/bin/env bash\nexit 1\n' > "$BATS_TEST_TMPDIR/hold"
  : > "$NOTES_FIXTURE/calls.log"
  run "$AGENT_ASK" post --project demo --context "$ctx" 'plug in the drive?'
  assert_success
  run cat "$(the_ask)"
  assert_line 'status: pending'
  refute grep -q 'ptask demo add' "$NOTES_FIXTURE/calls.log"
  rm -rf "$HOME/.agent/asks/demo"
  # negative control: another type is not routed
  export AGENT_ASK_HOLD_CMD="$BATS_TEST_TMPDIR/hold-unused"
  : > "$NOTES_FIXTURE/calls.log"
  fake_judge "$(SCORE_TYPE=ci_capacity_ops score knowledge)"
  run "$AGENT_ASK" post --project demo --context "$ctx" 'plug in the drive?'
  assert_success
  run cat "$(the_ask)"
  assert_line 'status: pending'
  refute grep -q 'ptask demo add' "$NOTES_FIXTURE/calls.log"
}

@test "post: an action ask names a human-only capability key, or it is refused; a missing doc refuses nothing" {
  unset AGENT_ASK_NO_JUDGE
  export AGENT_ASK_CREDENTIALS_DOC="$BATS_TEST_TMPDIR/absent.md" AGENT_ASK_HOLD_CMD="$BATS_TEST_TMPDIR/hold"
  printf '#!/usr/bin/env bash\nprintf "%%s\\n" "$*" >> "%s"\n' "$BATS_TEST_TMPDIR/hold.calls" > "$BATS_TEST_TMPDIR/hold"
  chmod +x "$BATS_TEST_TMPDIR/hold"
  touch "$NOTES_FIXTURE/locked"
  fake_judge "$(SCORE_TYPE=human_physical_action score knowledge)"
  run --separate-stderr "$AGENT_ASK" post --project demo 're-run forgejo run 65?'
  assert_failure 2
  assert_output ''
  [[ "$stderr" == *'no ask filed: an action ask with no capability: line'*'capabilities.md is yours'*'one of: sudo-workstation gate-label '*'security-click.'* ]]
  run cat "$(the_ask)"
  assert_line 'status: cancelled'
  assert_line 'closed_reason: refused at post: an action ask with no capability: line'
  refute grep -q 'ptask demo add' "$NOTES_FIXTURE/calls.log"
  assert [ ! -e "$BATS_TEST_TMPDIR/hold.calls" ]
  rm -rf "$HOME/.agent/asks/demo"
  # a word that is no key of the human-only table is refused
  for key in forgejo none; do
    run --separate-stderr "$AGENT_ASK" post --project demo --context $'the run is red on a flake\ncapability: '"$key" 're-run forgejo run 65?'
    assert_failure 2
    [[ "$stderr" == *"capability $key is no key of the human-only table"* ]]
    rm -rf "$HOME/.agent/asks/demo"
  done
  # a credential ask is held to the same key
  fake_judge "$(SCORE_TYPE=credential_or_account score knowledge)"
  run "$AGENT_ASK" post --project demo 'a Steam partner login?'
  assert_failure 2
  rm -rf "$HOME/.agent/asks/demo"
  # negative control: a human-only key posts
  run "$AGENT_ASK" post --project demo --context $'Steam is a service we do not run; rbw and SOPS hold none\ncapability: outside-credential' 'a Steam partner login?'
  assert_success
  run cat "$(the_ask)"
  assert_line 'status: pending'
  rm -rf "$HOME/.agent/asks/demo"
  # a prose mention of capability: before the key line does not hide the key
  run "$AGENT_ASK" post --project demo --context $'no capability: sso here, a plain partner login\ncapability: outside-credential' 'a Steam partner login?'
  assert_success
  rm -rf "$HOME/.agent/asks/demo"
  # negative control: another type needs no key
  fake_judge "$(SCORE_TYPE=ship_deploy score knowledge)"
  run "$AGENT_ASK" post --project demo 're-run forgejo run 65?'
  assert_success
  rm -rf "$HOME/.agent/asks/demo"
  # negative control: a doc that cannot be read refuses nothing and says so; the ask routes as before
  fake_judge "$(SCORE_TYPE=human_physical_action score knowledge)"
  export AGENT_ASK_CAPABILITIES_DOC="$BATS_TEST_TMPDIR/absent.md"
  printf '%s\n' '- [ ] chore(demo): re-run forgejo run 65 <!-- id:sh-9 -->' > "$NOTES_FIXTURE/ptask.added"
  run --separate-stderr "$AGENT_ASK" post --project demo 're-run forgejo run 65?'
  assert_failure 2
  [[ "$stderr" == *"no human-only keys read from $BATS_TEST_TMPDIR/absent.md"* ]]
  [[ "$stderr" == *"Filed sheet row sh-9"* ]]
}

@test "judge: a human_fact verdict is judged once more with what the human already said; no hits, one call" {
  unset AGENT_ASK_NO_JUDGE
  printf '#!/usr/bin/env bash\necho "the razer monitor runs at 144 Hz"\n' > "$BATS_TEST_TMPDIR/mem0"
  chmod +x "$BATS_TEST_TMPDIR/mem0"
  export AGENT_ASK_MEM0_CMD="$BATS_TEST_TMPDIR/mem0"
  fake_judge "$(SCORE_TYPE=human_fact score knowledge)"
  "$AGENT_ASK" post --project demo 'what refresh rate is the razer monitor?' >/dev/null
  run grep -c '^## What the human already said' "$BATS_TEST_TMPDIR/judge.calls"
  assert_output '1'
  run grep -c 'what refresh rate is the razer monitor?' "$BATS_TEST_TMPDIR/judge.calls"
  assert_output '2'
  grep -qF -- '- mem0: the razer monitor runs at 144 Hz' "$BATS_TEST_TMPDIR/judge.calls"
  local f; f="$(the_ask)"
  run cat "$f"
  assert_line 'status: pending'
  assert_line 'judge_human_said: 1 lines'
  # a later pass judges it with the section, in one call
  : > "$BATS_TEST_TMPDIR/judge.calls"
  "$AGENT_ASK" judge "$(basename "$f" .md)"
  run grep -c 'what refresh rate is the razer monitor?' "$BATS_TEST_TMPDIR/judge.calls"
  assert_output '1'
  grep -q '^## What the human already said' "$BATS_TEST_TMPDIR/judge.calls"
  rm -rf "$HOME/.agent/asks/demo" "$BATS_TEST_TMPDIR/judge.calls"
  # a second call that fails leaves the first verdict
  cat > "$BATS_TEST_TMPDIR/judge-once" <<SH
#!/usr/bin/env bash
printf '%s\n' "\$*" >> "$BATS_TEST_TMPDIR/judge.calls"
[ "\$(grep -c 'what refresh rate' "$BATS_TEST_TMPDIR/judge.calls")" -le 1 ] || exit 7
printf '%s\n' '$(SCORE_TYPE=human_fact score knowledge "" "first verdict")'
SH
  chmod +x "$BATS_TEST_TMPDIR/judge-once"
  AGENT_ASK_JUDGE_CMD="$BATS_TEST_TMPDIR/judge-once" "$AGENT_ASK" post --project demo 'what refresh rate is the razer monitor?' >/dev/null
  run grep -c 'what refresh rate is the razer monitor?' "$BATS_TEST_TMPDIR/judge.calls"
  assert_output '2'
  run cat "$(the_ask)"
  assert_line 'judge: human'
  assert_line 'judge_reason: first verdict'
  refute_line --partial 'judge_human_said'
  assert [ ! -e "$(the_ask).first" ]
  rm -rf "$HOME/.agent/asks/demo" "$BATS_TEST_TMPDIR/judge.calls"
  # the project's lessons are the other source, with pick's heading left out
  printf '#!/usr/bin/env bash\nexit 0\n' > "$BATS_TEST_TMPDIR/mem0"
  mkdir -p "$BATS_TEST_TMPDIR/lessons"
  printf '%s\n' '# demo' '' '- **2026-11-01** The razer desk monitor is a 1440p panel at 144 Hz.' > "$BATS_TEST_TMPDIR/lessons/demo.md"
  export AGENT_ASK_LESSONS_DIR="$BATS_TEST_TMPDIR/lessons" AGENT_ASK_LESSONS_CMD="$REPO_ROOT/.local/bin/lessons"
  "$AGENT_ASK" post --project demo 'what refresh rate is the razer monitor?' >/dev/null
  grep -qF -- '- lesson: **2026-11-01** The razer desk monitor is a 1440p panel at 144 Hz.' "$BATS_TEST_TMPDIR/judge.calls"
  refute grep -q 'lesson: ## ' "$BATS_TEST_TMPDIR/judge.calls"
  rm -rf "$HOME/.agent/asks/demo" "$BATS_TEST_TMPDIR/judge.calls" "$BATS_TEST_TMPDIR/lessons"
  # negative control: no hits, one call and no section
  "$AGENT_ASK" post --project demo 'what refresh rate is the razer monitor?' >/dev/null
  run grep -c 'what refresh rate is the razer monitor?' "$BATS_TEST_TMPDIR/judge.calls"
  assert_output '1'
  refute grep -q 'What the human already said' "$BATS_TEST_TMPDIR/judge.calls"
  rm -rf "$HOME/.agent/asks/demo" "$BATS_TEST_TMPDIR/judge.calls"
  # negative control: another type with hits is judged once
  printf '#!/usr/bin/env bash\necho "the razer monitor runs at 144 Hz"\n' > "$BATS_TEST_TMPDIR/mem0"
  fake_judge "$(SCORE_TYPE=ship_deploy score knowledge)"
  "$AGENT_ASK" post --project demo 'what refresh rate is the razer monitor?' >/dev/null
  run grep -c 'what refresh rate is the razer monitor?' "$BATS_TEST_TMPDIR/judge.calls"
  assert_output '1'
}

@test "post runs the judge before it returns, unless AGENT_ASK_NO_JUDGE is set" {
  fake_judge "$(score taste "" taste)"
  unset AGENT_ASK_NO_JUDGE
  local id; id="$(post demo 'pick a colour?')"
  run grep -c 'pick a colour?' "$BATS_TEST_TMPDIR/judge.calls"
  assert_output '1'
  run "$AGENT_ASK" show "$id"
  assert_line 'judge: human'
  assert_line 'status: pending'
  # negative control: with the guard, no call
  rm -f "$BATS_TEST_TMPDIR/judge.calls"
  export AGENT_ASK_NO_JUDGE=1
  id="$(post demo 'pick a shape?')"
  assert [ ! -e "$BATS_TEST_TMPDIR/judge.calls" ]
  run "$AGENT_ASK" show "$id"
  refute_line --partial 'judge:'
}

@test "judge: impact is recorded as judge_level, a bundle takes its widest item, external or irreversible is human-only beside it" {
  local id
  id="$("$AGENT_ASK" post --project demo --options 'yes=do it|no=leave it' --recommend yes 'open the PR?')"
  fake_judge "$(SCORE_LEVEL=repo score ship_deploy)"
  "$AGENT_ASK" judge "$id"
  run "$AGENT_ASK" show "$id"
  assert_line 'judge_level: repo'; assert_line 'judge_level_evidence: q impact'; assert_line 'judge_level_raised: false'
  refute_line --partial 'judge_human_only'
  fake_judge "$(jq -cs '{type: .[0].type, decisions: map(.decisions[0]), reason: "x", answer: ""}' \
    <(score ship_deploy) <(SCORE_LEVEL=fleet score ship_deploy))"
  "$AGENT_ASK" judge "$id"
  run "$AGENT_ASK" show "$id"
  assert_line 'judge_level: fleet'; assert_line 'judge_level_raised: false'
  assert_equal "$(grep -c '^judge_level: ' "$(ask_file "$id")")" 1
  local c; for c in external not-reversible; do
    fake_judge "$(SCORE_LEVEL=repo score "$c")"
    "$AGENT_ASK" judge "$id"
    run "$AGENT_ASK" show "$id"
    # human-only is a flag beside the judge's own level, never a level, and no floor raised it
    assert_line 'judge_level: repo'; assert_line 'judge_level_evidence: q impact'; assert_line 'judge_level_raised: false'
    assert_line 'judge_human_only: true'; assert_line 'judge: human'
  done
  assert_line 'judge_human_only_evidence: q not'
  assert_equal "$(grep -c '^judge_human_only: ' "$(ask_file "$id")")" 1
  run "$AGENT_ASK" trace "$id" --json
  assert_output --partial 'level repo; human-only'
  refute_output --partial 'raised by a floor name'
  # negative control: the next verdict with no human-stop rule drops the flag
  fake_judge "$(score ship_deploy)"
  "$AGENT_ASK" judge "$id"
  run "$AGENT_ASK" show "$id"
  assert_line 'judge: take-recommend'; refute_line --partial 'judge_human_only'
}

@test "judge: a reply without an impact level, or with one the judge may not give, is no verdict" {
  local id; id="$("$AGENT_ASK" post --project demo --options 'yes=do it|no=leave it' --recommend yes 'open the PR?')"
  fake_judge "$(score ship_deploy | jq -c 'del(.decisions[0].impact)')"
  run "$AGENT_ASK" judge "$id"
  assert_failure
  run "$AGENT_ASK" show "$id"
  assert_line 'judge: error'; refute_line --partial 'judge_level'
  fake_judge "$(SCORE_LEVEL=critical score ship_deploy)"
  run "$AGENT_ASK" judge "$id"
  assert_failure
  # negative control: the same reply with a level it may give is a verdict
  fake_judge "$(score ship_deploy)"
  "$AGENT_ASK" judge "$id"
  run "$AGENT_ASK" show "$id"
  assert_line 'judge: take-recommend'; assert_line 'judge_level: self'
}

@test "judge: an ask naming a fleet floor name is fleet at least, whatever the judge rated" {
  export AGENT_ASK_PROMPT="$REPO_ROOT/.config/agent-ask/policy.md"
  fake_judge "$(score ship_deploy)"
  local id; id="$("$AGENT_ASK" post --project demo --context 'CLAUDE.md says landing is authorized' --options 'yes=do it|no=leave it' --recommend yes 'open the PR?')"
  "$AGENT_ASK" judge "$id"
  run "$AGENT_ASK" show "$id"
  assert_line 'kind: question'; assert_line 'judge: take-recommend'
  assert_line 'judge_level: fleet'; assert_line 'judge_level_evidence: the ask names CLAUDE.md'; assert_line 'judge_level_raised: true'
  run "$AGENT_ASK" trace "$id" --json
  assert_output --partial 'level fleet (raised by a floor name)'
  # negative control: the same ask naming no floor keeps the judge's rating
  id="$("$AGENT_ASK" post --project demo --context 'the repo rules say landing is authorized' --options 'yes=do it|no=leave it' --recommend yes 'open the PR?')"
  "$AGENT_ASK" judge "$id"
  run "$AGENT_ASK" show "$id"
  assert_line 'judge_level: self'; assert_line 'judge_level_raised: false'
}

# ar-4765: a cancel of work the human asked for is judged like any ask; agent-queue's cancel_guard
# takes any answer naming the item, and the policy's reversible criterion keeps a bulk one human.
@test "post: an ask that would cancel work the human asked for goes to the judge like any ask" {
  export AGENT_ASK_QUEUE_CMD="$REPO_ROOT/.local/bin/agent-queue" AGENT_ASK_PROMPT="$REPO_ROOT/.config/agent-ask/policy.md"
  "$AGENT_ASK_QUEUE_CMD" add --project demo --slug theirs --from human "chore(x): the human's" >/dev/null
  unset AGENT_ASK_NO_JUDGE
  fake_judge "$(score cleanup_restructure)"
  run --separate-stderr "$AGENT_ASK" post --project demo --options 'a=cancel theirs|b=keep it' --recommend a 'cut the queue back?'
  assert_success
  refute_regex "$stderr" 'approval for the human'
  run "$AGENT_ASK" show "$output"
  assert_line 'kind: question'
  assert [ -e "$BATS_TEST_TMPDIR/judge.calls" ]
  # negative control: the bulk rule that keeps a 10+ record cancel with the human is still the policy's
  run grep -c 'closing, moving or deleting 10 or more records' "$AGENT_ASK_PROMPT"
  assert_output 1
}

@test "post: an ask naming the judge's own authority is an approval and never reaches the judge" {
  export AGENT_ASK_PROMPT="$REPO_ROOT/.config/agent-ask/policy.md"
  unset AGENT_ASK_NO_JUDGE
  fake_judge "$(score agent_policy)"
  run --separate-stderr "$AGENT_ASK" post --project demo --options 'a=add ship_deploy=0 to DELAY_RULES|b=leave it' --recommend a --context 'ship_deploy is the type of ask that ships a change; DELAY_RULES lists the types the judge answers' 'let the judge answer more?'
  assert_success
  assert_equal "$stderr" "agent-ask post: the ask names DELAY_RULES, the judge's own authority, so it is an approval for the human"
  local id="$output"
  run "$AGENT_ASK" show "$id"
  assert_line 'kind: approval'; assert_line 'judge: human'; assert_line 'judge_rule: gate'
  assert [ ! -e "$BATS_TEST_TMPDIR/judge.calls" ]
  # a gate naming one is raised to an approval the same way
  rm -f "$BATS_TEST_TMPDIR/judge.calls"
  id="$("$AGENT_ASK" post --project demo --kind gate --options 'a=raise the cap in ask-judge.conf|b=leave it' --recommend a --context 'ask-judge.conf is the judge settings file' 'raise the judge cap?' 2>/dev/null)"
  run "$AGENT_ASK" show "$id"; assert_line 'kind: approval'; assert_line 'judge_rule: gate'
  assert [ ! -e "$BATS_TEST_TMPDIR/judge.calls" ]
  # negative control: an ask naming no authority name goes to the judge as a question
  id="$("$AGENT_ASK" post --project demo --options 'a=add the test|b=leave it' --recommend a 'add the missing test?' 2>/dev/null)"
  run "$AGENT_ASK" show "$id"
  assert_line 'kind: question'
  assert [ -e "$BATS_TEST_TMPDIR/judge.calls" ]
  # a question posted before the floor existed is held to it when judged again
  rm "$BATS_TEST_TMPDIR/judge.calls"
  id="$(AGENT_ASK_PROMPT=/nonexistent AGENT_ASK_NO_JUDGE=1 "$AGENT_ASK" post --project demo --options 'a=raise JUDGE_HARD_STOPS|b=leave it' --recommend a --context 'JUDGE_HARD_STOPS lists the asks the judge never answers' 'trim the hard stops?')"
  run "$AGENT_ASK" show "$id"; assert_line 'kind: question'
  "$AGENT_ASK" judge "$id"
  run "$AGENT_ASK" show "$id"
  assert_line 'judge: human'; assert_line 'judge_rule: gate'; refute_line --partial 'judge_level'
  assert [ ! -e "$BATS_TEST_TMPDIR/judge.calls" ]
}

# drop_ask <slug> [<resume>]: PVqj0D's shape (ar-5962), an ask whose resume cancels a queue item.
drop_ask() {
  CLAUDE_CODE_SESSION_ID="sid-$1" "$AGENT_ASK" post --project demo --options 'drop=drop the row as moot|keep=keep it open' --recommend drop \
    --context "$1 is a queue item" --resume "${2:-run: agent-queue cancel $1 --why moot --ask <id>}" "$1 is moot; drop it?"
}
# drop_items: hc-820, a #requested row dispatch promoted as in 67SUbf; mine, the human's own add; chore, a shepherd's.
drop_items() {
  export AGENT_ASK_QUEUE_CMD="$REPO_ROOT/.local/bin/agent-queue"
  AGENT_CALLER_FAKE='{"kind":"dispatch"}' "$AGENT_ASK_QUEUE_CMD" add --project demo --from board:demo:hc-820 --tags requested --slug hc-820 "take back a lent seat" >/dev/null
  "$AGENT_ASK_QUEUE_CMD" add --project demo --from human --slug mine "the human's own add" >/dev/null
  AGENT_CALLER_FAKE='{"kind":"dispatch"}' "$AGENT_ASK_QUEUE_CMD" add --project demo --from shepherd --slug chore "a shepherd chore" >/dev/null
}

@test "post: an ask that could take the human's work off the queue is an approval the judge never answers; other work is judged (ar-5962)" {
  drop_items
  unset AGENT_ASK_NO_JUDGE
  export AGENT_ASK_DELAY_RULES=ship_deploy@repo=0
  fake_judge "$(score ship_deploy "" "the lending code is gone.")"
  # The 67SUbf case: the resume cancels a #requested row.
  run --separate-stderr drop_ask hc-820
  assert_success
  local id="$output"
  assert_equal "$stderr" "agent-ask post: the ask could take hc-820 off the queue, work the human asked for, so it is an approval for the human"
  run "$AGENT_ASK" show "$id"
  assert_line 'kind: approval'; assert_line 'status: pending'; assert_line 'judge: human'; assert_line 'judge_rule: gate'
  refute_line 'answered_by: judge'
  assert_equal "$("$AGENT_ASK" count demo)" 1
  # from: human and a return --drop: the same.
  id="$(drop_ask mine 'run: agent-queue return mine --why moot --drop' 2>/dev/null)"
  run "$AGENT_ASK" show "$id"; assert_line 'kind: approval'; assert_line 'status: pending'
  # A drop option on an ask naming the item, with no resume, is the answer cancel_guard reads: the same.
  id="$(CLAUDE_CODE_SESSION_ID=sid-o "$AGENT_ASK" post --project demo --options 'drop=drop hc-820|keep=keep it' --recommend drop \
    --context 'hc-820 is a queue item' 'drop hc-820 as moot?' 2>/dev/null)"
  run "$AGENT_ASK" show "$id"; assert_line 'kind: approval'; assert_line 'status: pending'
  assert [ ! -e "$BATS_TEST_TMPDIR/judge.calls" ]
  # An agent answer is refused on it, as on any approval.
  run env AGENT_QUEUE_ITEM=ar-1 "$AGENT_ASK" answer "$id" drop
  assert_failure 1
  # With no options it offers drop|keep, so the human's drop lets the session's cancel through cancel_guard.
  id="$(CLAUDE_CODE_SESSION_ID=sid-n "$AGENT_ASK" post --project demo --context 'hc-820 is a queue item' \
    --resume 'run: agent-queue cancel hc-820 --why moot --ask <id>' 'is hc-820 moot now?' 2>/dev/null)"
  run "$AGENT_ASK" show "$id"; assert_line 'kind: approval'; assert_line 'options: drop|keep'
  "$AGENT_ASK" answer "$id" drop
  run "$AGENT_ASK_QUEUE_CMD" cancel hc-820 --why moot --ask "$id"
  assert_success
  # Negative control: the same ask for work the human did not ask for stays a question the judge answers.
  run --separate-stderr drop_ask chore
  assert_success
  run "$AGENT_ASK" show "$output"
  assert_line 'kind: question'; assert_line 'answered_by: judge'; assert_line 'answer: drop'
  assert [ -e "$BATS_TEST_TMPDIR/judge.calls" ]
  # PVqj0D's a|b options: no answer of the human's could pass cancel_guard, so post refuses it and files nothing.
  local n; n="$(find "$HOME/.agent/asks" -name '*.md' | wc -l)"
  run --separate-stderr env CLAUDE_CODE_SESSION_ID=sid-ab "$AGENT_ASK" post --project demo --options 'a=drop it|b=keep it' \
    --context 'mine is a queue item' --resume 'run: agent-queue cancel mine --why moot --ask <id>' 'drop mine?'
  assert_failure 2
  [[ "$stderr" == *"post it again with --options 'drop="* ]]
  assert_equal "$(find "$HOME/.agent/asks" -name '*.md' | wc -l)" "$n"
  # A queue it cannot read holds an ask that runs agent-queue for the human; one that does not stays a question.
  id="$(AGENT_ASK_QUEUE_CMD=false drop_ask chore 2>/dev/null)"
  run "$AGENT_ASK" show "$id"; assert_line 'kind: approval'
  id="$(AGENT_ASK_QUEUE_CMD=false CLAUDE_CODE_SESSION_ID=sid-q "$AGENT_ASK" post --project demo 'is the lint green?' 2>/dev/null)"
  run "$AGENT_ASK" show "$id"; assert_line 'kind: question'
}

@test "assume-due and sweep hold for the human an older ask that could take their work off the queue (ar-5962)" {
  drop_items
  unset AGENT_ASK_NO_JUDGE
  export AGENT_ASK_DELAY_RULES=ship_deploy@repo=30
  fake_judge "$(score ship_deploy "" "the lending code is gone.")"
  # Posted before the rule, which found no human work: a question, armed.
  local a b
  a="$(AGENT_ASK_QUEUE_CMD=true drop_ask hc-820 2>/dev/null)"; b="$(AGENT_ASK_QUEUE_CMD=true drop_ask chore 2>/dev/null)"
  run "$AGENT_ASK" show "$a"; assert_line 'kind: question'; assert_line 'assume_answer: drop'
  due "$a"
  run --separate-stderr "$AGENT_ASK" assume-due
  assert_success
  [[ "$stderr" == *"$a not assumed: it could take hc-820 off the queue, work the human asked for"* ]]
  run "$AGENT_ASK" show "$a"; assert_line 'status: pending'; refute_line --partial 'assume_at:'
  # sweep judges it again and holds it for the human, never answered live.
  export AGENT_ASK_DELAY_RULES=ship_deploy@repo=0
  "$AGENT_ASK" sweep demo >/dev/null
  run "$AGENT_ASK" show "$a"
  assert_line 'status: pending'; assert_line 'judge: human'; assert_line 'judge_rule: gate'
  refute_line 'answered_by: judge'
  # Negative control: the same sweep answers the chore's ask.
  run "$AGENT_ASK" show "$b"; assert_line 'status: answered'; assert_line 'answered_by: judge'
}

# ── live answers ─────────────────────────────────────────────────────────────

# live_post <claude_session> <question>: a post from that Claude session, the way an agent asks.
live_post() {
  CLAUDE_CODE_SESSION_ID="$1" "$AGENT_ASK" post --project demo \
    --options 'fix=fix the test in its own PR|wait=park until the row is fixed' --recommend fix --context "$2 is the case under test" "$2"
}

@test "a live rule's take-recommend is answered by the judge at post, and the asker is told to proceed" {
  fake_judge "$(score ship_deploy "" "rules say fix failing CI yourself.")"
  unset AGENT_ASK_NO_JUDGE
  export AGENT_ASK_DELAY_RULES=ship_deploy@repo=0
  run --separate-stderr live_post sid-1 'fix the flaky test here?'
  assert_success
  local id="$output"
  assert_regex "$id" '^[A-Za-z0-9]{6}$'
  assert_equal "$stderr" "Answered by the judge (ship_deploy): fix - rules say fix failing CI yourself. Proceed; the human can override in this session."
  run "$AGENT_ASK" show "$id"
  assert_line 'status: answered'
  assert_line 'answer: fix'
  assert_line 'answered_by: judge'
  assert_line "judge_call: $(cat "$BATS_TEST_TMPDIR/judge.id")"
  assert_equal "$("$AGENT_ASK" count demo)" 0
}

@test "live answers: a shadow rule, an empty DELAY_RULES, an approval and a human call all stay with the human" {
  unset AGENT_ASK_NO_JUDGE
  export AGENT_ASK_DELAY_RULES=ship_deploy@repo=0
  fake_judge "$(score engineering_design)"
  local id; id="$(live_post sid-a 'shadow rule?')"
  run "$AGENT_ASK" show "$id"; assert_line 'status: pending'; assert_line 'judge: take-recommend'
  export AGENT_ASK_DELAY_RULES=
  fake_judge "$(score ship_deploy)"
  id="$(live_post sid-b 'nothing live?')"
  run "$AGENT_ASK" show "$id"; assert_line 'status: pending'
  export AGENT_ASK_DELAY_RULES=ship_deploy@repo=0
  id="$("$AGENT_ASK" post --project demo --kind approval 'merge #4?')"
  assert [ "$(grep -c 'merge #4' "$BATS_TEST_TMPDIR/judge.calls")" = 0 ]
  run "$AGENT_ASK" show "$id"; assert_line 'status: pending'
  fake_judge "$(score knowledge)"
  id="$(live_post sid-c 'human call?')"
  run "$AGENT_ASK" show "$id"; assert_line 'status: pending'
  # A demoted rule is out of the live set even while the conf lists it.
  fake_judge "$(score ship_deploy)"
  mkdir -p "$(dirname "$HOME/.local/state/agent-ask/demoted")"
  printf 'ship_deploy@self\t2026-11-05T00:00:00+0000\tx\n' > "$HOME/.local/state/agent-ask/demoted"
  id="$(live_post sid-d 'demoted?')"
  run "$AGENT_ASK" show "$id"; assert_line 'status: pending'
  # negative control: the same verdict with the demote gone is answered
  rm "$HOME/.local/state/agent-ask/demoted"
  id="$(live_post sid-e 'live again?')"
  run "$AGENT_ASK" show "$id"; assert_line 'answered_by: judge'
}

@test "live answers: a row answers its type at every level up to its own, never above it" {
  unset AGENT_ASK_NO_JUDGE
  export AGENT_ASK_DELAY_RULES=engineering_design@repo=0
  local id l
  for l in self repo; do
    fake_judge "$(SCORE_LEVEL=$l score engineering_design)"
    id="$(live_post "sid-$l" "at $l?" 2>/dev/null)"
    run "$AGENT_ASK" show "$id"; assert_line 'answered_by: judge'; assert_line "judge_level: $l"
  done
  fake_judge "$(SCORE_LEVEL=fleet score engineering_design)"
  id="$(live_post sid-f 'at fleet?' 2>/dev/null)"
  run "$AGENT_ASK" show "$id"; assert_line 'status: pending'; assert_line 'judge: take-recommend'; assert_line 'judge_level: fleet'
  run "$AGENT_ASK" sweep demo
  run "$AGENT_ASK" show "$id"; assert_line 'status: pending'
  # positive control: the same fleet verdict under a fleet row is answered
  export AGENT_ASK_DELAY_RULES=engineering_design@fleet=0
  id="$(live_post sid-f2 'at fleet again?' 2>/dev/null)"
  run "$AGENT_ASK" show "$id"; assert_line 'answered_by: judge'
}

# ar-4074 P1: one type, one row per level band: the grace window waits only where the reach is wider.
@test "live answers: a type's second row waits at the wider level, the first answers at post, and human-only is never armed" {
  unset AGENT_ASK_NO_JUDGE
  export AGENT_ASK_DELAY_RULES='engineering_design@repo=0 engineering_design@fleet=240'
  local id l
  for l in self repo; do
    fake_judge "$(SCORE_LEVEL=$l score engineering_design)"
    id="$(live_post "sid-$l" "at $l?" 2>/dev/null)"
    run "$AGENT_ASK" show "$id"; assert_line 'answered_by: judge'; refute_line --partial 'assume_at:'
  done
  fake_judge "$(SCORE_LEVEL=fleet score engineering_design)"
  id="$(live_post sid-f 'at fleet?' 2>/dev/null)"
  run "$AGENT_ASK" show "$id"
  assert_line 'status: pending'; assert_line 'assume_answer: fix'; assert_line --regexp '^assume_at: 20[0-9-]+T[0-9:]+[-+][0-9]{4}$'
  # the 240 minutes are the row's: the deadline is about 4 hours out
  local at; at="$(date -d "$(sed -n 's/^assume_at: //p' "$(ask_file "$id")")" +%s)"
  local left=$((at - $(date +%s))); [ "$left" -gt 14000 ]; [ "$left" -le 14400 ]
  # negative control: an external ask in the same cell is human-only, so it is never armed or answered
  fake_judge "$(SCORE_TYPE=engineering_design SCORE_LEVEL=fleet score external)"
  id="$(live_post sid-c 'external at fleet?' 2>/dev/null)"
  run "$AGENT_ASK" show "$id"
  assert_line 'status: pending'; assert_line 'judge_level: fleet'; assert_line 'judge_human_only: true'; refute_line --partial 'assume_at:'
  run "$AGENT_ASK" sweep demo
  run "$AGENT_ASK" show "$id"; assert_line 'status: pending'; refute_line --partial 'assume_at:'
}

@test "delay: a second row for a type must reach a higher level than its first, or it is refused and the first stands" {
  unset AGENT_ASK_NO_JUDGE
  local rows n=0
  for rows in 'engineering_design@fleet=0 engineering_design@repo=240' 'engineering_design@repo=0 engineering_design@repo=240' 'engineering_design@repo=0 engineering_design@self=240'; do n=$((n + 1))
    fake_judge "$(SCORE_LEVEL=repo score engineering_design)"
    run --separate-stderr env AGENT_ASK_DELAY_RULES="$rows" CLAUDE_CODE_SESSION_ID="sid-row$n" "$AGENT_ASK" post \
      --project demo --options 'fix=do it|wait=leave it' --recommend fix --context "$rows is the row under test" "row $rows?"
    assert_success
    assert_regex "$stderr" "refuses 'engineering_design@(repo|self)=240'"
    run "$AGENT_ASK" show "${output##*$'\n'}"
    # the first row stands: a repo verdict is answered at post, never armed
    assert_line 'answered_by: judge'; refute_line --partial 'assume_at:'
  done
}

@test "the shipped DELAY_RULES: the grace-window types answer at repo and wait 240 minutes at fleet, and no row is refused" {
  local priv="${DOTFILES_PRIVATE:-$(eval echo ~"$(id -un)")/.dotfiles-private}"
  [ -f "$priv/.config/agentctl/agents/ask-judge.conf" ] || skip "private: no ask-judge.conf under $priv, its rows unchecked"
  unset AGENT_ASK_NO_JUDGE
  AGENT_ASK_DELAY_RULES="$(. "$priv/.config/agentctl/agents/ask-judge.conf"; printf '%s' "$DELAY_RULES")"
  export AGENT_ASK_DELAY_RULES
  local type id at
  for type in ci_capacity_ops engineering_design accept_recommendations session_status cleanup_restructure; do
    fake_judge "$(SCORE_TYPE=$type SCORE_LEVEL=repo score "$type")"
    run --separate-stderr live_post "sid-$type-r" "$type at repo?"
    assert_success
    refute_regex "$stderr" 'refuses'
    run "$AGENT_ASK" show "${output##*$'\n'}"; assert_line 'answered_by: judge'; refute_line --partial 'assume_at:'
    fake_judge "$(SCORE_TYPE=$type SCORE_LEVEL=fleet score "$type")"
    id="$(live_post "sid-$type-f" "$type at fleet?" 2>/dev/null)"
    run "$AGENT_ASK" show "$id"; assert_line 'status: pending'; assert_line 'assume_answer: fix'
    at="$(date -d "$(sed -n 's/^assume_at: //p' "$(ask_file "$id")")" +%s)"
    left=$((at - $(date +%s))); [ "$left" -gt 14000 ]; [ "$left" -le 14400 ]
  done
  # negative control: ship_deploy has a repo row only, so at fleet it stays with the human, unarmed
  fake_judge "$(SCORE_LEVEL=fleet score ship_deploy)"
  id="$(live_post sid-ship-f 'ship_deploy at fleet?' 2>/dev/null)"
  run "$AGENT_ASK" show "$id"; assert_line 'status: pending'; refute_line --partial 'assume_at:'
}

# ar-1766: a stop a session chose for itself goes to the judge like a question; approvals do not.
@test "live answers: a session's gate is judged and answered under its cell's ceiling, a fleet one stays human" {
  unset AGENT_ASK_NO_JUDGE
  export AGENT_ASK_DELAY_RULES=ship_deploy@repo=0
  local gate=(--project demo --kind gate --options 'approve=merge the PR|hold=leave it open' --recommend approve
    --context 'the PR is the change under test')
  fake_judge "$(SCORE_LEVEL=repo score ship_deploy "" "landing is standing authorization")"
  local id; id="$(CLAUDE_CODE_SESSION_ID=sid-g1 "$AGENT_ASK" post "${gate[@]}" 'merge #5?' 2>/dev/null)"
  assert [ "$(grep -c 'merge #5' "$BATS_TEST_TMPDIR/judge.calls")" = 1 ]
  run "$AGENT_ASK" show "$id"
  assert_line 'kind: gate'; assert_line 'answered_by: judge'; assert_line 'answer: approve'
  assert_line 'judge_rule: ship_deploy'; assert_line 'judge_level: repo'
  # Rated fleet, the same gate under an @repo row stays with the human, and a sweep keeps it there.
  fake_judge "$(SCORE_LEVEL=fleet score ship_deploy)"
  id="$(CLAUDE_CODE_SESSION_ID=sid-g2 "$AGENT_ASK" post "${gate[@]}" 'merge #6?' 2>/dev/null)"
  run "$AGENT_ASK" show "$id"
  assert_line 'status: pending'; assert_line 'judge: take-recommend'; assert_line 'judge_level: fleet'
  "$AGENT_ASK" sweep demo >/dev/null
  run "$AGENT_ASK" show "$id"; assert_line 'status: pending'
  # A human criterion on a gate is the human's, as on a question.
  fake_judge "$(SCORE_LEVEL=repo score knowledge)"
  id="$(CLAUDE_CODE_SESSION_ID=sid-g3 "$AGENT_ASK" post "${gate[@]}" 'merge #7?' 2>/dev/null)"
  run "$AGENT_ASK" show "$id"; assert_line 'status: pending'; assert_line 'judge_rule: knowledge'
  # Negative control: the same repo verdict on an approval never reaches the model.
  fake_judge "$(SCORE_LEVEL=repo score ship_deploy)"
  rm -f "$BATS_TEST_TMPDIR/judge.calls"
  local approval=(--project demo --kind approval --options 'approve=merge the PR|hold=leave it open' --recommend approve
    --context 'the PR is the change under test')
  id="$(CLAUDE_CODE_SESSION_ID=sid-g4 "$AGENT_ASK" post "${approval[@]}" 'merge #8?' 2>/dev/null)"
  assert [ ! -e "$BATS_TEST_TMPDIR/judge.calls" ]
  run "$AGENT_ASK" show "$id"; assert_line 'kind: approval'; assert_line 'status: pending'; assert_line 'judge_rule: gate'
}

# judged_ask <id> <level>: a pending ship_deploy ask the judge would answer `fix`, at <level>.
judged_ask() {
  mkdir -p "$HOME/.agent/asks/demo"
  printf 'id: %s\nproject: demo\nkind: question\nstatus: pending\nquestion: is %s fixed here?\noptions: fix|wait\noption_notes: fix the test in its own PR|park until the row is fixed\ncontext: the flaky test is the case under test\nrecommend: fix\njudge: take-recommend\njudge_rule: ship_deploy\njudge_level: %s\njudge_reason: x\n' \
    "$1" "$1" "$2" > "$HOME/.agent/asks/demo/$1.md"
}

@test "a live judge answer posts no audit back to the human (ar-4765)" {
  export AGENT_ASK_DELAY_RULES=ship_deploy@repo=0
  local d="$HOME/.agent/asks/demo" i
  for i in $(seq 1 12); do judged_ask "S$i" self; "$AGENT_ASK" answer --by judge "S$i" fix 2>/dev/null; done
  for i in $(seq 1 6); do judged_ask "R$i" repo; "$AGENT_ASK" answer --by judge "R$i" fix 2>/dev/null; done
  run "$AGENT_ASK" show S10; assert_line 'answered_by: judge'; refute_line --partial 'judge_audit'
  assert_equal "$(grep -lx 'kind: approval' "$d"/*.md 2>/dev/null | wc -l)" 0
  # an answer the judge gives at post posts none either
  unset AGENT_ASK_NO_JUDGE
  fake_judge "$(SCORE_LEVEL=repo score ship_deploy)"
  local id; id="$(live_post sid-p 'posted live?' 2>/dev/null)"
  run "$AGENT_ASK" show "$id"; assert_line 'answered_by: judge'; refute_line --partial 'judge_audit'
}

# audit_of <id of the live answer>: an audit as audit_sample posted them before ar-4765.
audit_of() {
  "$AGENT_ASK" post --project demo --kind approval --audit-of "$1" --options 'fix=fix the test in its own PR|wait=park until the row is fixed' \
    "The judge answered \"is $1 fixed here?\" with \"fix\"; your pick?" 2>/dev/null
}

@test "audit: an audit posted before ar-4765 is the review: the judge's option keeps it, another overrides it and reaches the asker" {
  export AGENT_ASK_DELAY_RULES=ship_deploy@repo=0
  local audit
  judged_ask K1 repo; "$AGENT_ASK" answer --by judge K1 fix 2>/dev/null
  audit="$(audit_of K1)"
  : > "$NOTES_FIXTURE/calls.log"
  run "$AGENT_ASK" answer "$audit" fix
  assert_success
  run "$AGENT_ASK" show K1; assert_line 'judge_override: kept'; assert_line 'judge_override_note: audit: fix'
  run "$AGENT_ASK" show "$audit"; assert_line 'status: answered'; assert_line 'answer: fix'
  # a kept answer files nothing: the asker already has it
  assert_not_called 'notes ptask'
  judged_ask W1 repo; "$AGENT_ASK" answer --by judge W1 fix 2>/dev/null
  audit="$(audit_of W1)"
  run "$AGENT_ASK" answer "$audit" wait
  assert_success
  run "$AGENT_ASK" show W1
  assert_line 'judge_override: wait'; assert_line 'answer: fix'; assert_line 'answered_by: judge'
  "$AGENT_ASK" deliver --all 2>/dev/null
  assert_called 'is W1 fixed here? -> answered: wait'
  # an answer naming no option reviews nothing (negative control)
  judged_ask N1 repo; "$AGENT_ASK" answer --by judge N1 fix 2>/dev/null
  audit="$(audit_of N1)"
  run --separate-stderr "$AGENT_ASK" answer "$audit" "not sure"
  assert_success; [[ "$stderr" == *"names no option of ask N1"* ]]
  run "$AGENT_ASK" show N1; refute_line --partial 'judge_override'
}

@test "live answers: malformed output is an error verdict, and a stuck call times out to one; both stay pending" {
  unset AGENT_ASK_NO_JUDGE
  export AGENT_ASK_DELAY_RULES=ship_deploy@repo=0
  fake_judge 'not json'
  run --separate-stderr live_post sid-1 'garbled?'
  assert_success
  run "$AGENT_ASK" show "$output"
  assert_line 'judge: error'; assert_line 'status: pending'
  # A judge that never returns: it blocks opening a fifo nobody writes, and the guard kills it.
  mkfifo "$BATS_TEST_TMPDIR/never"
  printf '#!/usr/bin/env bash\nread -r _ < "%s"\n' "$BATS_TEST_TMPDIR/never" > "$BATS_TEST_TMPDIR/judge"
  export AGENT_ASK_JUDGE_TIMEOUT=1
  run --separate-stderr env CLAUDE_CODE_SESSION_ID=sid-2 "$AGENT_ASK" post --project demo \
    --options 'fix=fix it|wait=wait' --recommend fix 'stuck?'
  assert_success
  run "$AGENT_ASK" show "$output"
  assert_line 'judge: error'
  assert_line 'judge_reason: the judge call timed out after 1s'
  assert_line 'status: pending'
}

@test "assume-due judges a post-timeout ask once more and answers it live; a second timeout is not tried again" {
  # 2026-11-23 oXQO9i: post's guard ended the call, and nothing judged the ask again, so it
  # stayed the human's and held the runner-score watch red (ar-2553).
  unset AGENT_ASK_NO_JUDGE
  export AGENT_ASK_DELAY_RULES=ship_deploy@repo=0 AGENT_ASK_JUDGE_TIMEOUT=1
  mkfifo "$BATS_TEST_TMPDIR/never"
  stuck_judge() {
    printf '#!/usr/bin/env bash\necho call >> "%s"\nread -r _ < "%s"\n' \
      "$BATS_TEST_TMPDIR/stuck.calls" "$BATS_TEST_TMPDIR/never" > "$BATS_TEST_TMPDIR/judge"
    chmod +x "$BATS_TEST_TMPDIR/judge"; export AGENT_ASK_JUDGE_CMD="$BATS_TEST_TMPDIR/judge"
  }
  stuck_judge
  local a b
  a="$(live_post sid-1 'stuck once?' 2>/dev/null)"
  run "$AGENT_ASK" show "$a"; assert_line 'judge_reason: the judge call timed out after 1s'
  # The pass that judges it again gets a guard the judge's own writes fit in on a loaded runner:
  # at 1s the guard ended one after `judge` and before `judge_rule` (run 45675382228).
  fake_judge "$(score ship_deploy "" "rules say fix it yourself.")"
  AGENT_ASK_JUDGE_TIMEOUT=30 "$AGENT_ASK" assume-due 2>/dev/null
  run "$AGENT_ASK" show "$a"
  assert_line 'judge: take-recommend'; assert_line 'answered_by: judge'; assert_line 'status: answered'
  # A call that stalls again keeps the error, says so, and is not tried a third time.
  stuck_judge
  b="$(live_post sid-2 'stuck twice?' 2>/dev/null)"
  "$AGENT_ASK" assume-due 2>/dev/null
  run "$AGENT_ASK" show "$b"
  assert_line 'judge_reason: the judge call timed out after 1s, at post and again on the next pass'
  assert_line 'status: pending'
  # The third pass calls nothing: no new call line and the same judged_at. Not a total of 3, since a
  # 1s guard on a loaded runner can end a stub before its first line logs the call (run 46159532473).
  local calls judged; calls=$(wc -l < "$BATS_TEST_TMPDIR/stuck.calls"); judged=$(grep '^judged_at:' <<<"$output")
  "$AGENT_ASK" assume-due 2>/dev/null
  assert_equal "$(wc -l < "$BATS_TEST_TMPDIR/stuck.calls")" "$calls"
  run "$AGENT_ASK" show "$b"
  assert_line "$judged"
}

@test "override: the human's next message naming another option labels the live answer; one miss does not demote" {
  unset AGENT_ASK_NO_JUDGE
  export AGENT_ASK_DELAY_RULES=ship_deploy@repo=0
  fake_judge "$(score ship_deploy)"
  local id; id="$(live_post sid-1 'fix it here?' 2>/dev/null)"
  "$AGENT_ASK" settle-session sid-1 answered "no, wait for the row to be fixed"
  run "$AGENT_ASK" show "$id"
  assert_line 'judge_override: wait'
  assert_line 'judge_override_note: in session: no, wait for the row to be fixed'
  assert_line 'answer: fix'
  # 1 live answer is under AGENT_ASK_DEMOTE_MIN: the type stays live and the next one is answered
  assert [ ! -e "$HOME/.local/state/agent-ask/demoted" ]
  assert_not_called 'agent-notify'
  id="$(live_post sid-2 'and this one?' 2>/dev/null)"
  run "$AGENT_ASK" show "$id"; assert_line 'answered_by: judge'
}

@test "override: a message naming no option closes the review with none, one naming the judge's option with kept" {
  unset AGENT_ASK_NO_JUDGE
  export AGENT_ASK_DELAY_RULES=ship_deploy@repo=0
  fake_judge "$(score ship_deploy)"
  local a b
  a="$(live_post sid-1 'fix it here?' 2>/dev/null)"
  "$AGENT_ASK" settle-session sid-1 answered "ok how many phases left?"
  run "$AGENT_ASK" show "$a"; assert_line 'judge_override: none'
  # a later message naming the other option is about something else now
  "$AGENT_ASK" settle-session sid-1 answered "wait"
  run "$AGENT_ASK" show "$a"; assert_line 'judge_override: none'
  b="$(live_post sid-3 'fix that one too?' 2>/dev/null)"
  "$AGENT_ASK" settle-session sid-3 answered "yes, fix it"
  run "$AGENT_ASK" show "$b"; assert_line 'judge_override: kept'
  assert_line 'judge_override_note: in session: yes, fix it'
  # kept closes the review: a later pick of the other option is about something else
  "$AGENT_ASK" settle-session sid-3 answered "wait"
  run "$AGENT_ASK" show "$b"; assert_line 'judge_override: kept'
  assert [ ! -e "$HOME/.local/state/agent-ask/demoted" ]
  assert_not_called 'agent-notify'
}

# live_answer_file <n> <minute> <override> [level]: a reviewed live ship_deploy answer on disk, at
# level repo unless named.
live_answer_file() {
  mkdir -p "$HOME/.agent/asks/demo"
  printf 'id: L%05d\nproject: demo\nstatus: answered\noptions: fix|wait\nanswer: fix\nanswered_by: judge\nanswered_at: 2026-11-05T09:%02d:00+0000\njudge_rule: ship_deploy\njudge_level: %s\njudge_override: %s\n' \
    "$1" "$2" "${4:-repo}" "$3" > "$HOME/.agent/asks/demo/L$(printf %05d "$1").md"
}

@test "override: a cell demotes when precision over its last live answers falls under the bar, once it has the minimum" {
  export AGENT_ASK_DELAY_RULES=ship_deploy@repo=0 AGENT_ASK_LIVE_BAR=5 AGENT_ASK_DEMOTE_MIN=3 AGENT_ASK_DEMOTE_PRECISION=85
  local d="$HOME/.agent/asks/demo" i
  # An old override outside the window of 5, then four kept answers.
  live_answer_file 1 1 wait
  for i in 2 3 4 5; do live_answer_file "$i" "$i" kept; done
  # The sixth is overridden: the window is answers 2-6, 4 of 5 is 80%, under 85.
  printf 'id: L00006\nproject: demo\nclaude_session: sid-9\nstatus: answered\noptions: fix|wait\nanswer: fix\nanswered_by: judge\nanswered_at: 2026-11-05T09:06:00+0000\njudge_rule: ship_deploy\njudge_level: repo\n' > "$d/L00006.md"
  "$AGENT_ASK" settle-session sid-9 answered "wait"
  run cat "$HOME/.local/state/agent-ask/demoted"
  assert_output --regexp "^ship_deploy@repo	.+	override on ask L00006: 1 of its last 5 live answers overridden, under 85%$"
  assert_called 'agent-notify -p high -t Judge demoted'
  assert_called 'notes ptask agent-runtime --agent add check(judge): ask-judge ship_deploy@repo went back to shadow'
  # negative control: at a 75% bar the same override keeps the cell live, and an override at
  # another level is not in its window (counted, answers 3-7 would be 3 of 5, under 75)
  rm "$HOME/.local/state/agent-ask/demoted"
  sed -i '/^judge_override/d' "$d/L00006.md"
  live_answer_file 7 7 wait self
  export AGENT_ASK_DEMOTE_PRECISION=75
  "$AGENT_ASK" settle-session sid-9 answered "wait"
  run "$AGENT_ASK" show L00006; assert_line 'judge_override: wait'
  assert [ ! -e "$HOME/.local/state/agent-ask/demoted" ]
  # silence is not a review: with 2-5 unreviewed the window is answers 1 and 6, under the minimum
  rm "$HOME/.local/state/agent-ask/demoted" 2>/dev/null || true
  for i in 2 3 4 5; do live_answer_file "$i" "$i" none; done
  sed -i '/^judge_override/d' "$d/L00006.md"
  "$AGENT_ASK" settle-session sid-9 answered "wait"
  assert [ ! -e "$HOME/.local/state/agent-ask/demoted" ]
  # under the minimum nothing demotes, even at 0%: the window counts only these two
  rm "$d"/L0000[1-4].md "$d/L00007.md"
  sed -i '/^judge_override/d' "$d/L00006.md"
  export AGENT_ASK_DEMOTE_PRECISION=85
  "$AGENT_ASK" settle-session sid-9 answered "wait"
  assert [ ! -e "$HOME/.local/state/agent-ask/demoted" ]
}

@test "override: standing-order answers overridden by the human are not in a judge cell's window" {
  export AGENT_ASK_DELAY_RULES=ship_deploy@repo=0 AGENT_ASK_LIVE_BAR=5 AGENT_ASK_DEMOTE_MIN=3 AGENT_ASK_DEMOTE_PRECISION=75
  local d="$HOME/.agent/asks/demo" i
  for i in 1 2 3 4 5; do live_answer_file "$i" "$i" kept; done
  # two newer answers of a standing order, both overridden: counted, the window 4-8 would be 3 of 5 over
  for i in 7 8; do live_answer_file "$i" "$i" wait; echo 'standing_order: demo/question/x' >> "$d/L0000$i.md"; done
  printf 'id: L00006\nproject: demo\nclaude_session: sid-9\nstatus: answered\noptions: fix|wait\nanswer: fix\nanswered_by: judge\nanswered_at: 2026-11-05T09:06:00+0000\njudge_rule: ship_deploy\njudge_level: repo\n' > "$d/L00006.md"
  "$AGENT_ASK" settle-session sid-9 answered "wait"
  assert [ ! -e "$HOME/.local/state/agent-ask/demoted" ]
  # negative control: without the standing_order lines the same files demote the cell
  sed -i '/^standing_order/d' "$d"/L0000[78].md
  sed -i '/^judge_override/d' "$d/L00006.md"
  "$AGENT_ASK" settle-session sid-9 answered "wait"
  assert [ -s "$HOME/.local/state/agent-ask/demoted" ]
}

@test "precedents: a disagreement older than the ask reaches the judge, a newer one and an agreement do not" {
  local d="$HOME/.agent/asks/demo"
  mkdir -p "$d"
  old() { printf 'id: %s\nproject: demo\nkind: question\nstatus: answered\nquestion: %s\noptions: fix|wait\noption_notes: fix it now|leave it\nrecommend: fix\nanswer: %s\nanswered_at: %s\nanswered_by: %s\n%s' "$1" "$2" "$3" "$4" "${5:-human}" "${6:-}" > "$d/$1.md"; }
  old P1 'quarantine the flake?' wait 2026-11-01T10:00:00-0800
  old P2 'same but agreed?' fix 2026-11-01T11:00:00-0800
  old P3 'same but with a note?' 'wait, and tell me why' 2026-11-01T12:00:00-0800
  old P7 'free text naming none?' 'tell me more first' 2026-11-01T12:30:00-0800
  old P4 'overridden live?' fix 2026-11-01T13:00:00-0800 judge $'judge_override: wait\njudge_override_at: 2026-11-02T09:00:00-0800\n'
  old P5 'reviewed live?' fix 2026-11-01T14:00:00-0800 judge $'judge_override: none\n'
  old P6 'typed in the session?' 'in session: no, wait for it' 2026-11-01T15:00:00-0800
  old N1 'decided later?' wait 2026-11-03T10:00:00-0800
  run "$AGENT_ASK" precedents 2026-11-02T18:00:00+0000
  assert_success
  assert_equal "${lines[0]}" 'P4 (demo): overridden live? | recommended: fix (fix it now) | the human chose: wait (leave it)'
  assert_equal "${lines[1]}" 'P6 (demo): typed in the session? | recommended: fix (fix it now) | the human chose: wait (leave it)'
  assert_equal "${lines[2]}" 'P3 (demo): same but with a note? | recommended: fix (fix it now) | the human chose: wait (leave it)'
  assert_equal "${lines[3]}" 'P1 (demo): quarantine the flake? | recommended: fix (fix it now) | the human chose: wait (leave it)'
  assert_equal "${#lines[@]}" 4
  # an offset is read, not compared as text: 16:59 UTC is before P4's override at 17:00 UTC
  run "$AGENT_ASK" precedents 2026-11-02T16:59:00+0000
  refute_output --partial 'P4'
  # the cap keeps the newest
  AGENT_ASK_PRECEDENTS=1 run "$AGENT_ASK" precedents 2026-11-02T18:00:00+0000
  assert_output --partial 'P4'
  assert_equal "${#lines[@]}" 1
  # in the judge's input, by the ask's own created time
  fake_judge "$(score knowledge)"
  local id; id="$(post demo 'quarantine this flake?')"
  sed -i 's/^created: .*/created: 2026-11-02T10:00:00-0800/' "$d/$id.md"
  "$AGENT_ASK" judge "$id"
  run cat "$BATS_TEST_TMPDIR/judge.calls"
  assert_output --partial '## Past disagreements'
  assert_output --partial 'P1 (demo): quarantine the flake?'
  refute_output --partial 'decided later?'
  # negative control: no earlier disagreement, no section
  rm "$BATS_TEST_TMPDIR/judge.calls"
  id="$(post demo 'first of its kind?')"
  sed -i 's/^created: .*/created: 2026-10-01T10:00:00-0800/' "$d/$id.md"
  "$AGENT_ASK" judge "$id"
  run cat "$BATS_TEST_TMPDIR/judge.calls"
  refute_output --partial '## Past disagreements'
}

@test "precedents: the jq count does not grow with the asks, so the judge's 30s guard is not spent on them" {
  # ar-2553: a jq, grep and subshell per answered ask cost about 3.5s of every judge call at
  # 750 asks, more under load, and the guard timed calls out before the model was reached.
  local d="$HOME/.agent/asks/demo" real; real="$(command -v jq)"
  mkdir -p "$d" "$BATS_TEST_TMPDIR/shim"
  printf '#!/usr/bin/env bash\necho x >> "%s"\nexec "%s" "$@"\n' "$BATS_TEST_TMPDIR/jq.calls" "$real" > "$BATS_TEST_TMPDIR/shim/jq"
  chmod +x "$BATS_TEST_TMPDIR/shim/jq"
  many() { local i; for i in $(seq "$1" "$2"); do
    printf 'id: M%s\nproject: demo\nstatus: answered\nquestion: q%s?\noptions: fix|wait-for-it\nrecommend: fix\nanswer: go with wait-for-it\nanswered_at: 2026-11-01T10:00:00-0800\n' "$i" "$i" > "$d/M$i.md"
  done; }
  count() { rm -f "$BATS_TEST_TMPDIR/jq.calls"
    PATH="$BATS_TEST_TMPDIR/shim:$PATH" run "$AGENT_ASK" precedents 2026-11-02T10:00:00-0800
    assert_success; wc -l < "$BATS_TEST_TMPDIR/jq.calls"; }
  many 1 5; local few; few="$(count)"
  many 6 60; local lots; lots="$(count)"
  assert_equal "$lots" "$few"
  run "$AGENT_ASK" precedents 2026-11-02T10:00:00-0800
  assert_equal "${#lines[@]}" 30
  assert_line --partial 'M60 (demo): q60? | recommended: fix | the human chose: wait-for-it'
}

@test "answer-names: a multi-letter option is named as a whole word, as grep -wF reads one" {
  local d="$HOME/.agent/asks/demo" id
  mkdir -p "$d"
  names() { printf 'id: W1\nproject: demo\nstatus: answered\nquestion: q?\noptions: %s\nanswer: %s\n' "$1" "$2" > "$d/W1.md"
    run "$AGENT_ASK" answer-names W1; }
  names 'ship|hold' 'Ship, then tell me'; assert_output 'ship'
  names 'ship|hold' 'shipping it'; assert_output ''
  names 'ship|hold' 'reship_it or ship'; assert_output 'ship'
  names 'ship|hold' 'ship_it'; assert_output ''
  names 'go-live|hold' 'the go-live.'; assert_output 'go-live'
  names 'a.b|hold' 'pick axb'; assert_output ''
  names 'approve|approve-with-edits' 'approve-with-edits please'; assert_output 'approve-with-edits'
  names 'ship|hold' 'hold and ship'; assert_output $'ship\nhold'
  # an option is text, never a glob over the cwd
  touch "$BATS_TEST_TMPDIR/ship-x"
  (cd "$BATS_TEST_TMPDIR" && names 'ship-*|hold' 'ship-*' && assert_output 'ship-*')
}

@test "every answer path records answered_by" {
  local a b c
  a="$(post demo 'one?')"; b="$(post demo 'two?')"
  "$AGENT_ASK" answer "$a" yes 2>/dev/null
  "$AGENT_ASK" answer --by shepherd "$b" no 2>/dev/null
  run "$AGENT_ASK" show "$a"; assert_line 'answered_by: human'
  run "$AGENT_ASK" show "$b"; assert_line 'answered_by: shepherd'
  run "$AGENT_ASK" answer --by robot "$b" no
  assert_failure 2
  c="$("$AGENT_ASK" post --project demo --session s 'three?')"
  sed -i 's/^claude_session: .*/claude_session: sid-1/' "$HOME/.agent/asks/demo/$c.md"
  "$AGENT_ASK" settle-session sid-1 answered ok
  run "$AGENT_ASK" show "$c"; assert_line 'answered_by: human'
}

# ── assume on delay: a DELAY_RULES wait arms an ask, assume-due fires it ────────

# armed <sid> <question>: a ship_deploy ask armed at post with a 30 minute wait. Prints its id.
armed() { live_post "$@" 2>/dev/null; }
# due <id>: its wait has passed.
due() { sed -i 's/^assume_at: .*/assume_at: 2026-01-01T00:00:00+0000/' "$(ask_file "$1")"; }

delay_setup() {
  unset AGENT_ASK_NO_JUDGE
  export AGENT_ASK_DELAY_RULES=ship_deploy@repo=30
  fake_judge "$(score ship_deploy "" "rules say fix failing CI yourself.")"
}

@test "delay: a wait arms the ask at post: it stays pending, and the card names the answer and deadline" {
  delay_setup
  run --separate-stderr armed sid-1 'fix the flake?'
  assert_success
  local id="$output"
  refute [ -n "$stderr" ]
  run "$AGENT_ASK" show "$id"
  assert_line 'status: pending'
  assert_line 'assume_answer: fix'
  assert_line --regexp '^assume_at: 20[0-9-]+T[0-9:]+[-+][0-9]{4}$'
  run "$AGENT_ASK" card "$id"
  assert_output --regexp 'assumes "fix" at [0-9]{2}:[0-9]{2} unless you reply'
  run bash -c '"$AGENT_ASK" list demo | awk -F"\t" "{print \$25}"'
  assert_output --regexp '^20'
  # negative control: at 0 the same verdict answers at post
  export AGENT_ASK_DELAY_RULES=ship_deploy@repo=0
  id="$(armed sid-2 'fix that flake?')"
  run "$AGENT_ASK" show "$id"
  assert_line 'answered_by: judge'
  refute_line --partial 'assume_at:'
}

@test "delay: assume-due fires a due ask once as the judge, and leaves one not yet due" {
  delay_setup
  local a b; a="$(armed sid-1 'fix the flake?')"; b="$(armed sid-2 'fix the other?')"
  due "$a"
  run "$AGENT_ASK" assume-due
  assert_success
  "$AGENT_ASK" deliver --all 2>/dev/null
  run "$AGENT_ASK" show "$a"
  assert_line 'status: answered'; assert_line 'answer: fix'; assert_line 'answered_by: judge'
  assert_line 'assume_at: 2026-01-01T00:00:00+0000'
  run "$AGENT_ASK" show "$b"; assert_line 'status: pending'; assert_line 'assume_answer: fix'
  assert_equal "$(grep -c 'answered: fix (the judge; to override: agent-ask answer' "$NOTES_FIXTURE/calls.log")" 1
  # The judge's answer is no human want, so the daily intake cap still holds its row.
  assert_not_called "(ask $a) #size/s --origin agent-ask --want"
  # a second pass changes nothing and files nothing
  local at; at="$(grep '^answered_at: ' "$HOME/.agent/asks/demo/$a.md")"
  "$AGENT_ASK" assume-due; "$AGENT_ASK" deliver --all 2>/dev/null
  assert_equal "$(grep '^answered_at: ' "$HOME/.agent/asks/demo/$a.md")" "$at"
  assert_equal "$(grep -c 'answered: fix (the judge; to override: agent-ask answer' "$NOTES_FIXTURE/calls.log")" 1
}

@test "delay: assume-due answers nothing whose verdict or rule moved inside the window" {
  delay_setup
  local d="$HOME/.agent/asks/demo" id
  # check <how>: an armed, due ask broken by <how> stays with the human and loses its arm.
  check() {
    id="$(armed "sid-$1" "case $1?")"; due "$id"
    "$2" "$d/$id.md"
    run --separate-stderr "$AGENT_ASK" assume-due
    assert_success
    run "$AGENT_ASK" show "$id"
    assert_line 'status: pending'
    refute_line --partial 'assume_at:'
    assert [ -n "$stderr" ]
  }
  errored() { sed -i 's/^judge: .*/judge: error/' "$1"; }
  empty() { sed -i 's/^judge: .*/judge: /' "$1"; }
  approval() { sed -i 's/^kind: .*/kind: approval/' "$1"; }
  rerecommended() { sed -i 's/^recommend: .*/recommend: wait/' "$1"; }
  unleveled() { sed -i '/^judge_level: /d' "$1"; }
  # a human-only flag planted on a live verdict: live_answer refuses it, whatever its cell
  humanonly() { printf 'judge_human_only: true\n' >> "$1"; }
  check errored errored
  check empty empty
  check approval approval
  check rerecommended rerecommended
  check unleveled unleveled
  check humanonly humanonly
  # a demoted type, a removed row, a hard stop in the table and malformed rows
  mkdir -p "$HOME/.local/state/agent-ask"
  demote() { printf 'ship_deploy@self\t2026-11-05T00:00:00+0000\tx\n' > "$HOME/.local/state/agent-ask/demoted"; }
  check demoted demote
  rm "$HOME/.local/state/agent-ask/demoted"
  id="$(armed sid-rr 'removed row?')"; due "$id"
  AGENT_ASK_DELAY_RULES=engineering_design@repo=30 "$AGENT_ASK" assume-due 2>/dev/null
  run "$AGENT_ASK" show "$id"; assert_line 'status: pending'; refute_line --partial 'assume_at:'
  local rows; for rows in 'ship_deploy@self=soon' 'ship_deploy' 'ship_deploy@self=-5' 'ship_deploy=0' 'ship_deploy@critical=0' 'ship_deploy@nope=0'; do
    id="$(armed "sid-$rows" "malformed $rows?")"; due "$id"
    run --separate-stderr env AGENT_ASK_DELAY_RULES="$rows" "$AGENT_ASK" assume-due
    assert_regex "$stderr" "refuses '$rows'"
    run "$AGENT_ASK" show "$id"; assert_line 'status: pending'
  done
  id="$(armed sid-hs 'hard stop?')"; due "$id"
  sed -i 's/^judge_rule: .*/judge_rule: product_taste/' "$d/$id.md"
  run --separate-stderr env AGENT_ASK_DELAY_RULES='product_taste@self=0' "$AGENT_ASK" assume-due
  assert_regex "$stderr" 'refuses product_taste'
  run "$AGENT_ASK" show "$id"; assert_line 'status: pending'
  # positive control: an untouched due ask under the same table fires
  id="$(armed sid-u 'untouched?')"; due "$id"
  "$AGENT_ASK" assume-due
  run "$AGENT_ASK" show "$id"; assert_line 'answered_by: judge'
}

@test "delay: a hard stop or a malformed row in DELAY_RULES never makes a type live at post" {
  unset AGENT_ASK_NO_JUDGE
  local rows; for rows in 'gate@self=0' 'reversible@self=0' 'credential_or_account@repo=0' 'ship_deploy' 'ship_deploy=soon' 'ship_deploy=0' 'ship_deploy@critical=0'; do
    case "$rows" in ship_deploy*) fake_judge "$(score ship_deploy)" ;; *) fake_judge "$(score "${rows%%[@=]*}")" ;; esac
    run --separate-stderr env AGENT_ASK_DELAY_RULES="$rows" CLAUDE_CODE_SESSION_ID="sid-$rows" "$AGENT_ASK" post \
      --project demo --options 'yes=do it|no=leave it' --recommend yes --context "$rows is the row under test"$'\ncapability: outside-credential' "row $rows?"
    assert_success
    assert_regex "$stderr" 'refuses'
    run "$AGENT_ASK" show "${output##*$'\n'}"
    assert_line 'status: pending'
    refute_line --partial 'assume_at:'
  done
}

# A board answers outside the asking session, so the stub below strips its variables.
@test "delay: a human answer during the judge's call stands; the judge writes nothing over it" {
  unset AGENT_ASK_NO_JUDGE
  export AGENT_ASK_DELAY_RULES=ship_deploy@repo=0
  # The judge's call is where the human answers: it finds the ask by its question and answers it.
  cat > "$BATS_TEST_TMPDIR/judge" <<SH
#!/usr/bin/env bash
grep -l '^question: race' "$HOME"/.agent/asks/demo/*.md | while IFS= read -r f; do
  grep -qx 'status: pending' "\$f" && env -u CLAUDE_CODE_SESSION_ID -u AGENT_QUEUE_ITEM "$AGENT_ASK" answer "\$(sed -n 's/^id: //p' "\$f")" wait >/dev/null 2>&1
done
printf '%s\n' '$(score ship_deploy)'
SH
  chmod +x "$BATS_TEST_TMPDIR/judge"
  export AGENT_ASK_JUDGE_CMD="$BATS_TEST_TMPDIR/judge"
  run --separate-stderr armed sid-r 'race at post?'
  local id="$output"
  refute_regex "$stderr" 'Answered by the judge'
  run "$AGENT_ASK" show "$id"
  assert_line 'answer: wait'; assert_line 'answered_by: human'
  assert_equal "$(grep -c '^status: ' "$HOME/.agent/asks/demo/$id.md")" 1
  # the same race in a sweep
  export AGENT_ASK_NO_JUDGE=1
  id="$(armed sid-r 'race in a sweep?')"
  unset AGENT_ASK_NO_JUDGE
  run "$AGENT_ASK" sweep demo
  assert_line --regexp "^demo	$id	yours	"
  run "$AGENT_ASK" show "$id"
  assert_line 'answer: wait'; assert_line 'answered_by: human'
}

@test "delay: a session in a dialog keeps its armed ask until the dialog closes" {
  delay_setup
  unset AGENT_ASK_NO_RESUME
  printf '{"session_id":"sid-w","pane":"%%9","status":"waiting"}\n' > "$NOTES_FIXTURE/agent-panel.list"
  local id; id="$(armed sid-w 'fix it in the dialog?')"; due "$id"
  "$AGENT_ASK" assume-due
  run "$AGENT_ASK" show "$id"
  assert_line 'status: pending'; assert_line 'assume_at: 2026-01-01T00:00:00+0000'
  assert_not_called "agent-panel send --pane %9"
  # negative control: once idle, the next pass fires it into the session
  printf '{"session_id":"sid-w","pane":"%%9","status":"idle"}\n' > "$NOTES_FIXTURE/agent-panel.list"
  "$AGENT_ASK" assume-due; "$AGENT_ASK" deliver --all 2>/dev/null
  run "$AGENT_ASK" show "$id"; assert_line 'answered_by: judge'
  assert_called "agent-panel send --pane %9 Answer to ask $id: fix (the judge, ship_deploy"
}

@test "delay: recommend drops the arm, and sweep arms again keeping the clock on the same answer" {
  unset AGENT_ASK_NO_JUDGE
  export AGENT_ASK_DELAY_RULES=ship_deploy@repo=30
  fake_judge "$(score ship_deploy fix)"
  local id f; id="$(armed sid-1 'fix or wait?')"; f="$HOME/.agent/asks/demo/$id.md"
  run "$AGENT_ASK" show "$id"; assert_line 'judge: answer:fix'; assert_line 'assume_answer: fix'
  "$AGENT_ASK" recommend "$id" wait 2>/dev/null
  run "$AGENT_ASK" show "$id"; refute_line --partial 'assume_'
  # a hand-run sweep arms it again; the same answer on the next sweep keeps the clock
  run "$AGENT_ASK" sweep demo
  assert_line --regexp "^demo	$id	armed fix	ship_deploy	"
  sed -i 's/^assume_at: .*/assume_at: 2030-01-01T00:00:00+0000/' "$f"
  "$AGENT_ASK" sweep demo >/dev/null
  run "$AGENT_ASK" show "$id"; assert_line 'assume_at: 2030-01-01T00:00:00+0000'
  # a different answer starts a full window
  fake_judge "$(score ship_deploy wait)"
  "$AGENT_ASK" sweep demo >/dev/null
  run "$AGENT_ASK" show "$id"
  assert_line 'assume_answer: wait'
  refute_line 'assume_at: 2030-01-01T00:00:00+0000'
}

@test "delay override: in the window, another option is an override and the human's answer records" {
  delay_setup
  local a b; a="$(armed sid-1 'fix the flake?')"; b="$(armed sid-2 'fix this flake?')"
  "$AGENT_ASK" settle-session sid-1 answered "no, wait for the row"
  run "$AGENT_ASK" show "$a"
  assert_line 'judge_override: wait'
  assert_line 'judge_override_note: in session: no, wait for the row'
  assert_line --regexp '^judge_override_at: .+'
  assert_line 'answer: wait'; assert_line 'answered_by: human'
  # the same option agrees
  "$AGENT_ASK" settle-session sid-2 answered "yes fix it"
  run "$AGENT_ASK" show "$b"
  assert_line 'judge_override: kept'; assert_line 'answer: fix'; assert_line 'answered_by: human'
  # neither fires later
  due "$a"; due "$b"
  "$AGENT_ASK" assume-due
  run "$AGENT_ASK" show "$a"; assert_line 'answered_by: human'
}

@test "delay override: a message naming no option cancels the session's own armed ask, so nothing assumes it" {
  delay_setup
  local id; id="$(armed sid-1 'fix the flake?')"
  "$AGENT_ASK" settle-session sid-1 answered "what is going on here?"
  run "$AGENT_ASK" show "$id"
  assert_line 'status: cancelled'
  refute_line --partial 'assume_disarmed'
  # neither assume-due nor a sweep answers it
  "$AGENT_ASK" assume-due
  AGENT_ASK_DELAY_RULES=ship_deploy@repo=0 "$AGENT_ASK" sweep demo >/dev/null
  run "$AGENT_ASK" show "$id"; assert_line 'status: cancelled'; assert_line 'answer: '
}

@test "delay override: a message naming no option leaves a queue-held armed ask armed, and assume-due answers it (ar-4765)" {
  delay_setup
  export AGENT_ASK_QUEUE_CMD="$REPO_ROOT/.local/bin/agent-queue"
  local id; id="$(armed sid-1 'fix the flake?')"
  AQ="$AGENT_ASK_QUEUE_CMD" legacy held "tags: ask:$id=fix" --project demo "the next phase" >/dev/null
  "$AGENT_ASK" settle-session sid-1 answered "what is going on here?"
  run "$AGENT_ASK" show "$id"
  assert_line 'status: pending'; assert_line 'assume_answer: fix'
  assert_line --regexp '^assume_at: .+'; refute_line --partial 'assume_disarmed'
  due "$id"
  "$AGENT_ASK" assume-due
  run "$AGENT_ASK" show "$id"; assert_line 'answered_by: judge'; assert_line 'answer: fix'
}

@test "delay override: after it fires, a later session pick still overrides, past an unrelated first message" {
  delay_setup
  local id; id="$(armed sid-1 'fix the flake?')"; due "$id"
  "$AGENT_ASK" assume-due
  "$AGENT_ASK" settle-session sid-1 answered "ok how many phases left?"
  run "$AGENT_ASK" show "$id"; assert_line 'judge_override: none'
  "$AGENT_ASK" settle-session sid-1 answered "wait, park it"
  run "$AGENT_ASK" show "$id"
  assert_line 'judge_override: wait'
  assert_line 'answer: fix'; assert_line 'answered_by: judge'
  # one override closes it
  "$AGENT_ASK" settle-session sid-1 answered "fix"
  run "$AGENT_ASK" show "$id"; assert_line 'judge_override: wait'
}

@test "delay override: a board answer on a fired ask stamps the override and keeps the judge's answer" {
  delay_setup
  local a b; a="$(armed sid-1 'fix the flake?')"; b="$(armed sid-2 'fix this flake?')"
  due "$a"; due "$b"
  "$AGENT_ASK" assume-due
  "$AGENT_ASK" answer "$a" wait 2>/dev/null; "$AGENT_ASK" deliver --all 2>/dev/null
  run "$AGENT_ASK" show "$a"
  assert_line 'judge_override: wait'; assert_line 'judge_override_note: from a board: wait'
  assert_line 'answer: fix'; assert_line 'answered_by: judge'
  assert_called "answered: wait (ask $a)"
  # the same option keeps it: the review judge-eval scores as agreement, and the answer stays
  "$AGENT_ASK" answer "$b" fix 2>/dev/null
  run "$AGENT_ASK" show "$b"
  assert_line 'judge_override: kept'; assert_line 'judge_override_note: from a board: fix'
  assert_line 'answer: fix'; assert_line 'answered_by: judge'
  # a board answer on a pending armed ask records the human's and the override
  local c; c="$(armed sid-3 'fix one more?')"
  "$AGENT_ASK" answer "$c" wait 2>/dev/null
  run "$AGENT_ASK" show "$c"
  assert_line 'judge_override: wait'; assert_line 'answered_by: human'; assert_line 'answer: wait'
}

@test "override: a nested option names one option, not two" {
  unset AGENT_ASK_NO_JUDGE
  export AGENT_ASK_DELAY_RULES=ship_deploy@repo=0
  fake_judge "$(score ship_deploy)"
  local id; id="$(CLAUDE_CODE_SESSION_ID=sid-n "$AGENT_ASK" post --project demo \
    --options 'approve=ship it|approve-with-edits=ship with edits|redo=start over' --recommend approve 'ship?' 2>/dev/null)"
  "$AGENT_ASK" settle-session sid-n answered "approve-with-edits please"
  run "$AGENT_ASK" show "$id"; assert_line 'judge_override: approve-with-edits'
  # negative control: two separate options named is no pick
  id="$(CLAUDE_CODE_SESSION_ID=sid-m "$AGENT_ASK" post --project demo \
    --options 'approve=ship it|approve-with-edits=ship with edits|redo=start over' --recommend approve 'ship again?' 2>/dev/null)"
  "$AGENT_ASK" settle-session sid-m answered "redo or approve-with-edits"
  run "$AGENT_ASK" show "$id"; assert_line 'judge_override: none'
}

@test "delay: demote counts in-window answers, agreeing or not, and precedents read an in-window override" {
  delay_setup
  export AGENT_ASK_LIVE_BAR=5 AGENT_ASK_DEMOTE_MIN=2 AGENT_ASK_DEMOTE_PRECISION=85
  local a b; a="$(armed sid-1 'fix the flake?')"; b="$(armed sid-2 'fix this flake?')"
  "$AGENT_ASK" settle-session sid-1 answered "fix"
  assert [ ! -e "$HOME/.local/state/agent-ask/demoted" ]
  "$AGENT_ASK" settle-session sid-2 answered "wait"
  # 1 of 2 overridden, under 85%: without the agreeing one the window would be under the minimum
  run cat "$HOME/.local/state/agent-ask/demoted"
  assert_output --regexp "^ship_deploy@self	.+	override on ask $b: 1 of its last 2 live answers overridden"
  run "$AGENT_ASK" precedents 2030-01-01T00:00:00+0000
  assert_output --partial "$b (demo): fix this flake? | recommended: fix"
  assert_output --partial 'the human chose: wait'
  refute_output --partial "$a (demo)"
  assert_equal "$(grep -c "$b (demo)" <<<"$output")" 1
  # an in-window override that picks the recommendation over the judge's own answer is kept
  rm "$HOME/.local/state/agent-ask/demoted"
  fake_judge "$(score ship_deploy wait)"
  local c; c="$(armed sid-3 'park the flake?')"
  run "$AGENT_ASK" show "$c"; assert_line 'assume_answer: wait'
  AGENT_ASK_DEMOTE_MIN=99 "$AGENT_ASK" settle-session sid-3 answered "fix"
  run "$AGENT_ASK" precedents 2030-01-01T00:00:00+0000
  assert_output --partial "$c (demo): park the flake? | recommended: wait (park until the row is fixed) | the human chose: fix"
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

# -- standing orders from precedent --

# seed_answered <project> <kind> <question> <answer> [<answered_by>] [<resume>] [<days old>] [<status>]: one answered ask file.
seed_answered() {
  local d="$HOME/.agent/asks/$1" id; mkdir -p "$d"
  id="s$(find "$HOME/.agent/asks" -name 's*.md' | wc -l)"
  printf 'id: %s\nproject: %s\nkind: %s\nstatus: %s\nquestion: %s\noptions: yes|no\nrecommend: yes\nanswer: %s\nanswered_by: %s\nanswered_at: %s\nresume: %s\ncreated: %s\n' \
    "$id" "$1" "$2" "${8-answered}" "$3" "$4" "${5-human}" "$(date -d "${7-0} days ago" +%Y-%m-%dT%H:%M:%S%z)" "${6-}" "$(date +%Y-%m-%dT%H:%M:%S%z)" > "$d/$id.md"
}

@test "standing: the same human answer three times running to one ask shape is a candidate; nothing else is" {
  local n
  for n in 11 12 13; do seed_answered demo approval "Start board row demo-$n again after its last $n runs failed?" yes; done
  # negative controls: two answers only; the last three differ; the judge's answers; a resume of its own;
  # an answer the human gave in another kind; a shape that is already an order
  for n in 1 2; do seed_answered two approval "Open the door $n?" yes; done
  for n in yes no yes; do seed_answered mixed approval "Pick a door $n?" "$n"; done
  for n in 1 2 3; do seed_answered judged question "Merge PR $n?" yes judge; done
  for n in 1 2 3; do seed_answered resumed approval "Send the post \"title $n\"?" yes human 'run: mkt answer x'; done
  for n in 1 2 3; do seed_answered ordered approval "Rebase branch $n?" yes; done
  # ... another kind; answers older than STANDING_DAYS; a cancelled ask; long questions that differ only past 140 characters
  for n in 1 2 3; do seed_answered notice info "Read the notice $n?" yes; done
  for n in 1 2 3; do seed_answered stale approval "Prune cache $n?" yes human '' 90; done
  for n in 1 2 3; do seed_answered gone approval "Drop table $n?" yes human '' 0 cancelled; done
  local long="Start the very long board row again after the flaky test in the shared harness failed in its last runs on the nightly and the fix is still waiting on review from the owner so"
  for n in alpha beta gamma; do seed_answered longq approval "$long $n?" yes; done
  printf '%s\n' 'ordered/approval/rebase branch N?=yes' > "$BATS_TEST_TMPDIR/standing.conf"
  export AGENT_ASK_STANDING_FILE="$BATS_TEST_TMPDIR/standing.conf"
  run "$AGENT_ASK" standing
  assert_success
  assert_equal "$(grep -c . <<<"$output")" 1
  assert_output --regexp '^demo	approval	start board row demo-N again after its last N runs failed\?	yes	3	'
  # the bar is the conf's: at 4 the three are not enough
  AGENT_ASK_STANDING_BAR=4 run "$AGENT_ASK" standing
  assert_success
  assert_output ''
}

@test "standing --propose files each candidate once as a queue-verb proposal; nothing reaches the conf" {
  local n
  for n in 11 12 13; do seed_answered demo approval "Start board row demo-$n again after its last $n runs failed?" yes; done
  printf '#!/usr/bin/env bash\nprintf "%%s\\n" "$*" >> "%s"\n' "$BATS_TEST_TMPDIR/propose.calls" > "$BATS_TEST_TMPDIR/propose"
  chmod +x "$BATS_TEST_TMPDIR/propose"
  export AGENT_ASK_PROPOSE_CMD="$BATS_TEST_TMPDIR/propose" AGENT_ASK_STANDING_FILE="$BATS_TEST_TMPDIR/standing.conf"
  run "$AGENT_ASK" standing --propose
  assert_success
  assert_output ''
  run cat "$BATS_TEST_TMPDIR/propose.calls"
  assert_equal "$(grep -c . <<<"$output")" 1
  assert_output --partial 'add --stream standing-orders --project agent-runtime --verb queue --key standing/demo/approval/'
  assert_output --partial 'demo/approval/start board row demo-N again after its last N runs failed?=yes'
  assert [ ! -e "$BATS_TEST_TMPDIR/standing.conf" ]
}

@test "post: a standing order answers a plain ask of its shape at post; a resume, a critical ask, a floor ask or an answer outside the options stays the human's" {
  unset AGENT_ASK_NO_JUDGE
  fake_judge "$(score ship_deploy "" "fine")"
  export AGENT_ASK_STANDING_FILE="$BATS_TEST_TMPDIR/standing.conf"
  printf '%s\n' 'demo/approval/start board row demo-N again after its last N runs failed?=YES' \
    'demo/question/start board row demo-N again after its last N runs failed?=yes' > "$BATS_TEST_TMPDIR/standing.conf"
  run --separate-stderr "$AGENT_ASK" post --project demo --kind approval --options 'yes=go|no=stop' \
    'Start board row demo-14 again after its last 4 runs failed?'
  assert_success
  local f; f="$(the_ask)"
  [[ "$output" == "$(basename "$f" .md)" ]]
  [[ "$stderr" == *"Answered by a standing order (demo/approval/start board row demo-N again after its last N runs failed?): yes."* ]]
  run cat "$f"
  assert_line 'status: answered'
  assert_line 'answer: yes'
  assert_line 'answered_by: judge'
  assert_line --partial 'standing_order: demo/approval/start board row demo-N'
  rm -rf "$HOME/.agent/asks/demo"
  # negative control: an ask with a resume of its own is a send or a step, so the human answers it
  run "$AGENT_ASK" post --project demo --kind approval --options 'yes=go|no=stop' --resume 'echo go' \
    'Start board row demo-14 again after its last 4 runs failed?'
  assert_success
  run cat "$(the_ask)"
  assert_line 'status: pending'
  rm -rf "$HOME/.agent/asks/demo"
  # negative control: another project's ask of the same words
  run "$AGENT_ASK" post --project other --kind approval --options 'yes=go|no=stop' \
    'Start board row demo-14 again after its last 4 runs failed?'
  assert_success
  run cat "$(the_ask other)"
  assert_line 'status: pending'
  rm -rf "$HOME/.agent/asks/other"
  # negative control: the judge sent it to the human as critical (external), whatever the order says
  fake_judge "$(score external "" "it posts")"
  run "$AGENT_ASK" post --project demo --options 'yes=go|no=stop' --recommend yes \
    'Start board row demo-14 again after its last 4 runs failed?'
  assert_success
  run cat "$(the_ask)"
  assert_line 'status: pending'
  rm -rf "$HOME/.agent/asks/demo"
  # negative control: an answer that is not one of the ask's options
  fake_judge "$(score ship_deploy "" "fine")"
  printf '%s\n' 'demo/approval/start board row demo-N again after its last N runs failed?=maybe' > "$BATS_TEST_TMPDIR/standing.conf"
  run "$AGENT_ASK" post --project demo --kind approval --options 'yes=go|no=stop' \
    'Start board row demo-14 again after its last 4 runs failed?'
  assert_success
  run cat "$(the_ask)"
  assert_line 'status: pending'
  rm -rf "$HOME/.agent/asks/demo"
  # negative control: a row with no answer
  printf '%s\n' 'demo/approval/start board row demo-N again after its last N runs failed?=' > "$BATS_TEST_TMPDIR/standing.conf"
  run "$AGENT_ASK" post --project demo --kind approval --options 'yes=go|no=stop' \
    'Start board row demo-14 again after its last 4 runs failed?'
  assert_success
  run cat "$(the_ask)"
  assert_line 'status: pending'
  rm -rf "$HOME/.agent/asks/demo"
  # negative control: no order file, no answer
  rm -f "$BATS_TEST_TMPDIR/standing.conf"
  run "$AGENT_ASK" post --project demo --kind approval --options 'yes=go|no=stop' \
    'Start board row demo-14 again after its last 4 runs failed?'
  assert_success
  run cat "$(the_ask)"
  assert_line 'status: pending'
}

@test "judge-eval and the demote check leave a standing order's answer out" {
  local d="$HOME/.agent/asks/demo"; mkdir -p "$d"
  printf 'id: so1\nproject: demo\nkind: question\nstatus: answered\nquestion: pick?\noptions: yes|no\nrecommend: yes\nanswer: yes\nanswered_by: judge\nanswered_at: %s\njudge: human\njudge_rule: external\njudge_type: ship_deploy\njudge_level: repo\njudge_call: c1\njudged_at: %s\nstanding_order: demo/question/pick?\ncreated: %s\n' \
    "$(date +%Y-%m-%dT%H:%M:%S%z)" "$(date +%Y-%m-%dT%H:%M:%S%z)" "$(date +%Y-%m-%dT%H:%M:%S%z)" > "$d/so1.md"
  # the human overrides it in the session: recorded, and no cell is demoted for it
  run "$AGENT_ASK" answer --by human so1 no
  assert_success
  run cat "$d/so1.md"
  assert_line 'judge_override: no'
  assert [ ! -s "$HOME/.local/state/agent-ask/demoted" ]
}

# ── batch: the daily Decisions batch ─────────────────────────────────────────

# batch_ask <project> <level> <question> [recommend]: a pending question the judge levelled.
batch_ask() {
  local id; id="$("$AGENT_ASK" post --project "$1" --options 'yes=do it|no=skip it' ${4:+--recommend "$4"} "$3")"
  printf 'judge_level: %s\n' "$2" >> "$(ask_file "$id")"
  printf '%s' "$id"
}

@test "batch lists only self, repo and fleet asks that are not approvals or audits" {
  export AGENT_ASK_BATCH="$BATS_TEST_TMPDIR/batch" AGENT_ASK_PARK_CONF="$BATS_TEST_TMPDIR/park.conf"
  printf 'PARK_DAYS="urgent=1 high=3 normal=7 low=14"\n' > "$AGENT_ASK_PARK_CONF"
  local a b c d
  a="$(batch_ask demo repo 'pick a?' yes)"
  b="$(batch_ask demo critical 'pick b?' yes)"
  c="$(post demo 'unlevelled?')"
  d="$("$AGENT_ASK" post --project demo --kind approval 'approve d?')"
  printf 'judge_level: repo\n' >> "$(ask_file "$d")"
  run "$AGENT_ASK" batch
  assert_success
  assert_output --partial "$a"
  refute_output --partial "$b"
  refute_output --partial "$c"
  refute_output --partial "$d"
}

@test "batch parks what the last batch listed and nobody answered, and is idempotent within a day" {
  export AGENT_ASK_BATCH="$BATS_TEST_TMPDIR/batch" AGENT_ASK_PARK_CONF="$BATS_TEST_TMPDIR/park.conf"
  printf 'PARK_DAYS="urgent=1 high=3 normal=7 low=14"\n' > "$AGENT_ASK_PARK_CONF"
  local old new
  old="$(batch_ask demo repo 'old?' yes)"
  printf '2000-01-01\t%s\tdemo\tyes\told?\n' "$old" > "$AGENT_ASK_BATCH"
  new="$(batch_ask demo fleet 'new?' no)"
  run "$AGENT_ASK" batch
  assert_success
  assert_equal "$("$AGENT_ASK" show "$old" | sed -n 's/^parked_until: //p' | cut -c1-1)" 2
  run bash -c '"$AGENT_ASK" batch 2>/dev/null | cut -f1'
  assert_output "$new"
  assert_equal "$(cut -f1 "$AGENT_ASK_BATCH" | sort -u)" "$(date +%F)"
  # a second pass the same day parks nothing more and prints the same batch
  local late; late="$(batch_ask demo repo 'late?' yes)"
  run bash -c '"$AGENT_ASK" batch 2>/dev/null | cut -f1'
  assert_output "$new"
  assert_equal "$("$AGENT_ASK" show "$late" | sed -n 's/^parked_until: //p')" ''
}

@test "batch --take answers each pending pick with its recommendation and skips an ask with none" {
  export AGENT_ASK_BATCH="$BATS_TEST_TMPDIR/batch" AGENT_ASK_PARK_CONF="$BATS_TEST_TMPDIR/park.conf"
  printf 'PARK_DAYS="urgent=1 high=3 normal=7 low=14"\n' > "$AGENT_ASK_PARK_CONF"
  local a b
  a="$(batch_ask demo repo 'pick a?' yes)"
  b="$(batch_ask demo repo 'pick b?')"
  "$AGENT_ASK" batch >/dev/null 2>&1
  run "$AGENT_ASK" batch --take
  assert_success
  assert_equal "$("$AGENT_ASK" show "$a" | sed -n 's/^status: //p')" answered
  assert_equal "$("$AGENT_ASK" show "$b" | sed -n 's/^status: //p')" pending
}

@test "batch refuses an unknown argument" {
  run "$AGENT_ASK" batch --bogus
  assert_failure 2
}

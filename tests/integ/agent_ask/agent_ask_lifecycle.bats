#!/usr/bin/env bats
# agent-ask lifecycle: park, answer and cancel, the error paths, containment, the change signal, and what the card says of the answer.
# One file per ask at ~/.agent/asks/{project}/{id}.md, flat `key: value`; HOME is sandboxed, so ASKS_ROOT lands inside the test tmpdir.
# The setup and helpers are in common.bash beside it.
# shard-seconds: 12 (split from the old agent_ask.bats, pro rata to its lines; an estimate, never measured)

load 'common'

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

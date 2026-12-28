#!/usr/bin/env bats
# agentctl-inbox-triage, the vague class of a skip (ar-10727): a line the person wrote that the sweep
# cannot read is put to them in ONE batched approval ask per sweep; an answer with words edits the
# line in place, `drop` drops it, and an ask left unanswered INBOX_VAGUE_ASK_DAYS drops its lines as
# vague. A skip of any other class keeps the `left` path. The real notes and agent-ask against a
# sandbox vault; without NOTES_BIN every case skips. The clock is INBOX_NOW, never a sleep.

load 'common'

# the_ask_id: the id of the one posted ask.
the_ask_id() { basename "$(the_ask)" .md; }

# record <action>: the ingest records of one action, as `from | why | text`.
record() { jq -r --arg a "$1" 'select(.action == $a) | .from + " | " + (.why // "") + " | " + .text' "$HOME/.local/state/notes/ingest.jsonl"; }

# held: the lines put to the person, the `asked` records whose `to` is vague.
held() { jq -r 'select(.action == "asked" and .to == "vague") | .from + " | " + .why + " | " + .text' "$HOME/.local/state/notes/ingest.jsonl"; }

# vague_setup: two vague lines in the outbox and one in the sheet's inbox, one model verdict each.
vague_setup() {
  ask_setup
  sheet '- the thing with the other thing\n' ''
  outbox '- [ ] do the stuff\n- [ ] fix it\n'
  answer '{"n": 1, "action": "skip", "class": "vague", "why": "no verb or object"}' \
    '{"n": 2, "action": "skip", "class": "vague", "why": "no object"}' \
    '{"n": 3, "action": "skip", "class": "vague", "why": "nothing to act on"}'
}

@test "vague: the vague skips of one sweep post ONE approval ask listing each line, and a later sweep asks nothing" {
  vague_setup
  run "$TRIAGE"
  assert_success
  [ "$(the_ask | wc -l)" = 1 ] || fail "not one ask: $(the_ask)"
  grep -q '^kind: approval' "$(the_ask)" || fail "not an approval: $(cat "$(the_ask)")"
  for w in 'do the stuff' 'fix it' 'the thing with the other thing'; do grep -q "$w" "$(the_ask)" || fail "no $w in the ask"; done
  [ "$(held | wc -l)" = 3 ] || fail "$(held)"
  # the lines stay where they were, waiting on the ask, and the model is not asked about them again
  grep -q 'do the stuff' <<<"$(notes outbox list)" || fail "a vague line left before its answer"
  run "$TRIAGE"
  assert_success
  [ "$(wc -l <"$NOTES_FIXTURE/model.log")" = 1 ] || fail "the model read a line again"
  [ "$(the_ask | wc -l)" = 1 ] || fail "a second ask posted"
}

@test "vague: a skip of class note, or of no class, still leaves the line and posts no ask (negative control)" {
  ask_setup
  sheet '- maybe the boss is too easy?\n- remember the milk\n' ''
  answer '{"n": 1, "action": "skip", "class": "note", "why": "a thought"}' '{"n": 2, "action": "skip"}'
  run "$TRIAGE"
  assert_success
  [ -z "$(the_ask)" ] || fail "an ask posted: $(the_ask)"
  run inbox
  assert_output --partial 'maybe the boss is too easy?'
  assert_output --partial 'remember the milk'
  [ "$(held | wc -l)" = 0 ] || fail "a line was asked"
  grep -q 'a thought' <<<"$(record left)" || fail "not left with why: $(record left)"
}

@test "vague: an answer with words edits the line in place and the next sweep files it; drop for an entry drops that line" {
  vague_setup
  run "$TRIAGE"
  assert_success
  id="$(the_ask_id)"
  agent-ask answer "$id" "1: rename the boss to Gus; 2: drop; 3: the menu flickers after a match"
  run "$TRIAGE" --answer "$id"
  assert_success
  run notes outbox list
  assert_output --partial 'rename the boss to Gus'
  refute_output --partial 'do the stuff'
  refute_output --partial 'fix it'
  run inbox
  assert_output --partial 'the menu flickers after a match'
  refute_output --partial 'the thing with the other thing'
  grep -q "fix it" <<<"$(record dropped)" || fail "entry 2 not dropped: $(record dropped)"
  grep -q "vague (ask $id answered drop)" <<<"$(record dropped)" || fail "no drop why: $(record dropped)"
  grep -q "do the stuff" <<<"$(record dropped)" || fail "entry 1 not closed: $(record dropped)"
  grep -q "the thing with the other thing" <<<"$(record dropped)" || fail "entry 3 not closed: $(record dropped)"
  # the edited lines are new words: the next sweep routes them
  answer '{"n": 1, "action": "skip", "class": "note", "why": "stub"}' '{"n": 2, "action": "skip", "class": "note", "why": "stub"}'
  run "$TRIAGE"
  assert_success
  grep -q 'rename the boss to Gus' "$NOTES_FIXTURE/prompt.txt" || fail "the edited line was not routed: $(cat "$NOTES_FIXTURE/prompt.txt")"
}

@test "vague: an answer starting with a dash is applied, and one repeating a line's words leaves it" {
  vague_setup
  run "$TRIAGE"
  assert_success
  id="$(the_ask_id)"
  agent-ask answer "$id" "1: - rename the menu; 2: fix  it; 3: - the menu flickers"
  run "$TRIAGE" --answer "$id"
  assert_success
  run notes outbox list
  assert_output --partial '- rename the menu'
  assert_output --partial 'fix it'
  run inbox
  assert_output --partial '- the menu flickers'
  [ -z "$(record refused)" ] || fail "$(record refused)"
  grep -q "ask $id's answer repeats the line | fix it" <<<"$(record left)" || fail "$(record left)"
}

@test "vague: the reply option picked with no words keeps a one-line ask's line" {
  ask_setup
  sheet '- the thing with the other thing\n' ''
  answer '{"n": 1, "action": "skip", "class": "vague", "why": "no object"}'
  run "$TRIAGE"
  assert_success
  id="$(the_ask_id)"
  agent-ask answer "$id" reply
  run "$TRIAGE" --answer "$id"
  assert_success
  run inbox
  assert_output --partial 'the thing with the other thing'
  grep -q "ask $id named no entry 1" <<<"$(record left)" || fail "$(record left)"
}

@test "vague: an answer of drop alone drops every line of the ask" {
  vague_setup
  run "$TRIAGE"
  assert_success
  id="$(the_ask_id)"
  agent-ask answer "$id" drop
  run "$TRIAGE" --answer "$id"
  assert_success
  run notes outbox list
  refute_output --partial 'do the stuff'
  refute_output --partial 'fix it'
  run inbox
  refute_output --partial 'the other thing'
  [ "$(record dropped | grep -c "vague (ask $id answered drop)")" = 3 ] || fail "$(record dropped)"
}

@test "vague: an ask unanswered for the setting's days drops its lines as vague and closes it; one day short drops nothing" {
  vague_setup
  run "$TRIAGE"
  assert_success
  id="$(the_ask_id)"
  now="$(date +%s)"
  INBOX_NOW=$((now + 3 * 86400 - 3600)) run "$TRIAGE"
  assert_success
  grep -q 'do the stuff' <<<"$(notes outbox list)" || fail "dropped before its days ran out"
  [ -z "$(record dropped)" ] || fail "$(record dropped)"
  INBOX_NOW=$((now + 3 * 86400 + 3600)) run "$TRIAGE"
  assert_success
  run notes outbox list
  refute_output --partial 'do the stuff'
  refute_output --partial 'fix it'
  run inbox
  refute_output --partial 'the other thing'
  [ "$(record dropped | grep -c "vague (ask $id unanswered 3d)")" = 3 ] || fail "$(record dropped)"
  grep -q '^status: cancelled' "$(the_ask)" || fail "the ask stayed open: $(cat "$(the_ask)")"
}

@test "vague: an expired ask that will not close keeps its lines and fails the sweep with why; a later sweep closes it" {
  vague_setup
  run "$TRIAGE"
  assert_success
  later=$(($(date +%s) + 4 * 86400))
  # this agent-ask refuses the close; every other verb is the real one (rm first: a write follows the link)
  rm "$SANDBOX/bin/agent-ask"
  printf '#!/usr/bin/env bash\n[ "$1" != drop ] || { echo "agent-ask: the store refused" >&2; exit 1; }\nexec %q "$@"\n' "$AGENT_ASK" >"$SANDBOX/bin/agent-ask"
  chmod +x "$SANDBOX/bin/agent-ask"
  INBOX_NOW=$later run "$TRIAGE"
  assert_failure
  assert_output --partial 'not closed: agent-ask: the store refused'
  grep -q 'do the stuff' <<<"$(notes outbox list)" || fail "a line left while its ask stayed open"
  [ -z "$(record dropped)" ] || fail "$(record dropped)"
  grep -q '^status: pending' "$(the_ask)" || fail "$(cat "$(the_ask)")"
  ln -sf "$AGENT_ASK" "$SANDBOX/bin/agent-ask"
  INBOX_NOW=$later run "$TRIAGE"
  assert_success
  grep -q '^status: cancelled' "$(the_ask)" || fail "the ask stayed open: $(cat "$(the_ask)")"
  run notes outbox list
  refute_output --partial 'do the stuff'
}

@test "vague: a line that will not drop after its ask closed is dropped by a later sweep" {
  vague_setup
  run "$TRIAGE"
  assert_success
  id="$(the_ask_id)"
  later=$(($(date +%s) + 4 * 86400))
  # this notes refuses the outbox drop; every other verb is the real one (rm first: a write follows the link)
  rm "$SANDBOX/bin/notes"
  printf '#!/usr/bin/env bash\n[[ "$*" != "outbox drop "* ]] || exit 1\nexec %q "$@"\n' "$NOTES_BIN" >"$SANDBOX/bin/notes"
  chmod +x "$SANDBOX/bin/notes"
  INBOX_NOW=$later run "$TRIAGE"
  assert_failure
  grep -q '^status: cancelled' "$(the_ask)" || fail "the ask stayed open: $(cat "$(the_ask)")"
  grep -q 'do the stuff' <<<"$(notes outbox list)" || fail "the stub did not hold the line: $output"
  ln -sf "$NOTES_BIN" "$SANDBOX/bin/notes"
  INBOX_NOW=$later run "$TRIAGE"
  assert_success
  run notes outbox list
  refute_output --partial 'do the stuff'
  refute_output --partial 'fix it'
  [ "$(record dropped | grep -c "vague (ask $id unanswered 3d)")" = 3 ] || fail "$(record dropped)"
}

@test "vague: an expired line removed or reworded by hand is retried no more, and the same words typed again are new" {
  vague_setup
  run "$TRIAGE"
  assert_success
  id="$(the_ask_id)"
  later=$(($(date +%s) + 4 * 86400))
  outbox '- [ ] fix it\n'
  sheet '- the thing with the other gadget\n' ''
  answer '{"n": 1, "action": "skip", "class": "note", "why": "stub"}'
  INBOX_NOW=$later run "$TRIAGE"
  assert_success
  grep -q '^status: cancelled' "$(the_ask)" || fail "the ask stayed open: $(cat "$(the_ask)")"
  [ "$(record dropped | grep -c "vague (ask $id): the line was already gone")" = 2 ] || fail "$(record dropped)"
  [ -z "$(record refused)" ] || fail "$(record refused)"
  records="$(record dropped)"
  INBOX_NOW=$later run "$TRIAGE"
  assert_success
  [ "$(record dropped)" = "$records" ] || fail "settled lines were tried again: $(record dropped)"
  outbox '- [ ] do the stuff\n'
  sheet '- the thing with the other thing\n' ''
  answer '{"n": 1, "action": "skip", "class": "vague", "why": "no verb or object"}' \
    '{"n": 2, "action": "skip", "class": "vague", "why": "nothing to act on"}'
  run "$TRIAGE"
  assert_success
  [ "$(the_ask | wc -l)" = 2 ] || fail "the retyped line was not put to the person anew: $(record dropped)"
  # the lines are the new ask's: the expired one must not drop them
  run "$TRIAGE"
  assert_success
  grep -q 'do the stuff' <<<"$(notes outbox list)" || fail "the retyped line was dropped: $(record dropped)"
  run inbox
  assert_output --partial 'the thing with the other thing'
}

@test "vague: an expired line the person ticked, or typed twice, is dropped by its whole line" {
  vague_setup
  run "$TRIAGE"
  assert_success
  id="$(the_ask_id)"
  outbox '- [x] do the stuff\n- [ ] fix it\n- [ ] fix it\n'
  answer '{"n": 1, "action": "skip", "class": "note", "why": "stub"}'
  INBOX_NOW=$(($(date +%s) + 4 * 86400)) run "$TRIAGE"
  assert_success
  [ "$(record dropped | grep -c "vague (ask $id unanswered 3d)")" = 3 ] || fail "$(record dropped)"
  [ -z "$(record refused)" ] || fail "$(record refused)"
  run notes outbox list
  refute_output --partial 'do the stuff'
  [ "$(grep -c 'fix it' <<<"$output")" = 1 ] || fail "$output"
}

@test "vague: a pending ask whose every line was dropped on its own is closed, parked or not" {
  vague_setup
  run "$TRIAGE"
  assert_success
  notes outbox drop --exact --why "not needed" -- 'do the stuff'
  notes outbox drop --exact --why "not needed" -- 'fix it'
  notes ptask scratch --exact inbox drop --why "not needed" -- 'the thing with the other thing'
  # parked, as agent-web's Park button writes it: hidden from --pending, still waiting to come back
  sed -i '/^status: pending/a parked_until: 2999-01-01T00:00:00Z' "$(the_ask)"
  run "$TRIAGE"
  assert_success
  grep -q '^status: cancelled' "$(the_ask)" || fail "the ask stayed open: $(cat "$(the_ask)")"
  grep -q '^closed_reason: vague: its lines are settled' "$(the_ask)" || fail "$(cat "$(the_ask)")"
}

@test "vague: an answer for a line removed by hand settles it with no refused record" {
  vague_setup
  run "$TRIAGE"
  assert_success
  id="$(the_ask_id)"
  outbox '- [ ] fix it\n'
  agent-ask answer "$id" drop
  run "$TRIAGE" --answer "$id"
  assert_success
  grep -q "vague (ask $id): the line was already gone | do the stuff" <<<"$(record dropped)" || fail "$(record dropped)"
  [ -z "$(record refused)" ] || fail "$(record refused)"
  run notes outbox list
  refute_output --partial 'fix it'
}

@test "vague: a line whose project is gone is recorded dropped, expired or answered, and no sweep fails on it" {
  vague_setup
  run "$TRIAGE"
  assert_success
  id="$(the_ask_id)"
  mv "$PROJ/scratch" "$SANDBOX/scratch-archived"
  later=$(($(date +%s) + 4 * 86400))
  INBOX_NOW=$later run "$TRIAGE"
  assert_success
  grep -q '^status: cancelled' "$(the_ask)" || fail "the ask stayed open: $(cat "$(the_ask)")"
  grep -q "vague (ask $id): the line was already gone | the thing with the other thing" <<<"$(record dropped)" || fail "$(record dropped)"
  records="$(record dropped)"
  INBOX_NOW=$later run "$TRIAGE"
  assert_success
  [ "$(record dropped)" = "$records" ] || fail "settled lines were tried again: $(record dropped)"

  # the answered path, on an ask of its own for the other project
  printf '# other\n\nVersion: v0.1.0\n\n## Inbox\n- polish the whatsit\n\n## Tasks\n' >"$PROJ/other/README.md"
  answer '{"n": 1, "action": "skip", "class": "vague", "why": "no object"}'
  run "$TRIAGE"
  assert_success
  id="$(basename "$(grep -rl 'polish the whatsit' "$HOME/.agent/asks")" .md)"
  mv "$PROJ/other" "$SANDBOX/other-archived"
  agent-ask answer "$id" "1: polish the menu"
  run "$TRIAGE" --answer "$id"
  assert_success
  grep -q "vague (ask $id): the line was already gone | polish the whatsit" <<<"$(record dropped)" || fail "$(record dropped)"
}

@test "vague: an answer whose lines cannot be listed fails and records nothing, and a later run applies it" {
  vague_setup
  run "$TRIAGE"
  assert_success
  id="$(the_ask_id)"
  agent-ask answer "$id" "1: drop; 2: drop; 3: the menu flickers after a match"
  # this notes cannot list scratch's inbox; every other verb is the real one (rm first: a write follows the link)
  rm "$SANDBOX/bin/notes"
  printf '#!/usr/bin/env bash\n[ "$*" != "ptask scratch inbox --json" ] || { echo "Error: the disk said no" >&2; exit 1; }\nexec %q "$@"\n' "$NOTES_BIN" >"$SANDBOX/bin/notes"
  chmod +x "$SANDBOX/bin/notes"
  run "$TRIAGE" --answer "$id"
  assert_failure
  assert_output --partial 'cannot read its lines'
  if grep -q 'the other thing' <<<"$(record dropped)"; then fail "recorded gone on a failed read: $(record dropped)"; fi
  ln -sf "$NOTES_BIN" "$SANDBOX/bin/notes"
  run "$TRIAGE" --answer "$id"
  assert_success
  run inbox
  assert_output --partial 'the menu flickers after a match'
}

@test "vague: an ask someone else closed with no answer keeps its lines, left with why" {
  vague_setup
  run "$TRIAGE"
  assert_success
  id="$(the_ask_id)"
  agent-ask drop "$id" "not needed"
  INBOX_NOW=$(($(date +%s) + 4 * 86400)) run "$TRIAGE"
  assert_success
  grep -q 'do the stuff' <<<"$(notes outbox list)" || fail "a line dropped: $(record dropped)"
  [ -z "$(record dropped)" ] || fail "$(record dropped)"
  grep -q "its vague ask $id ended cancelled with no answer" <<<"$(record left)" || fail "$(record left)"
}

@test "vague: an expired ask the sweep cannot settle sets no wake, so the watcher does not rerun every second" {
  rec="$SANDBOX/ingest.jsonl"
  printf '%s\n' '{"action":"asked","to":"vague","from":"outbox","text":"do the stuff","why":"A1","ts":"1970-01-01T00:16:40+00:00"}' >"$rec"
  # an ask that cannot be read, seen one day in and then four days in; 260200 is its third day
  run bash -c '
    . "$1/.local/lib/fmt.sh"; . "$1/.local/src/inbox-triage/lib/vague.sh"
    say() { :; }; agent-ask() { return 1; }
    RECORD=$2 INBOX_VAGUE_ASK_DAYS=3 DRY=0
    for day in 1 4; do INBOX_NOW=$((1000 + day * 86400)); vague_expire; echo "day $day wake=$(vague_wake)"; done
  ' _ "$REPO_ROOT" "$rec"
  assert_success
  assert_line 'day 1 wake=260200'
  assert_line 'day 4 wake='
}

@test "vague: --dry-run says what it would ask and writes nothing" {
  vague_setup
  run "$TRIAGE" --dry-run
  assert_success
  assert_output --partial 'would ask [vague]'
  [ -z "$(the_ask)" ] || fail "a dry run posted an ask"
  [ "$(held | wc -l)" = 0 ] || fail "a dry run recorded"
}

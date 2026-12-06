#!/usr/bin/env bats
# fleet-dispatch, the refill (plan id-like-to-go-fluffy-pelican P1, ar-7496): a human-rule skip reaches the human
# only when its verdict names the person's part (`capability`), and an answered human row moves back to the agent board.
# One of the tests/unit/fleet_dispatch/*.bats files, split so CI shards can spread them (ar-6688);
# the fixtures and setup they share are in main.bash beside it.
# shard-seconds: 12 (estimated at 1.6 s a test, the rate its sibling files measured; tests/shard.sh reads it until main's table lists this file)

load 'main'

# cap_fixture -- three game agent rows a needs-person skip covers: the judge named no person (gc-1), named the
# physical step (gc-2, assigned #worker/razer), and named it but marked the row agent_only (gc-3)
cap_fixture() {
  printf '%s\n' '- (needs-person) a device run' >> "$DISPATCH_POLICY"
  project game beta "$SANDBOX/repos/game"
  local k
  : > "$NOTES_FIXTURE/board.rows"
  for k in gc-1 gc-2 gc-3; do
    local w=''; [ "$k" != gc-2 ] || w='#worker/razer '
    row game agent "$k" "- [ ] check(game): run it $k $w$T <!-- id:$k -->"; board_row game agent "$k" '[]' '[]'
  done
  SKIPV_CAP='' skipv gc-1 needs-person
  skipv gc-2 needs-person
  SKIPV_AO=true skipv gc-3 needs-person
  stub systemctl 'echo "$*" >> "$NOTES_FIXTURE/systemctl.log"'
}

@test "skip_exits: a needs-person skip naming no capability takes the inbox exit (a wait while route is off); one naming physical takes the sheet" {
  cap_fixture
  run skip_exits --dry-run
  assert_success
  assert_output 'inbox-wait	game	gc-1	needs-person
sheet	game	gc-2	needs-person
inbox-wait	game	gc-3	needs-person
exits: inbox-wait 2 sheet 1'
  # negative control: the same verdict with its key removed is agent work, so it goes to the Inbox
  jq -c 'if .key == "gc-2" then .capability = "" else . end' "$FLEET_DISPATCH_DIR/verdicts.jsonl" > "$SANDBOX/v"
  cp "$FLEET_DISPATCH_DIR/verdicts.jsonl" "$SANDBOX/keyed"; mv "$SANDBOX/v" "$FLEET_DISPATCH_DIR/verdicts.jsonl"
  run skip_exits --dry-run
  assert_line 'inbox-wait	game	gc-2	needs-person'
  # a verdict recorded before the field existed (no capability key) goes to the Inbox, so the planner reads it again (ar-7699)
  jq -c 'if .key == "gc-2" then del(.capability) else . end' "$SANDBOX/keyed" > "$FLEET_DISPATCH_DIR/verdicts.jsonl"
  run skip_exits --dry-run
  assert_line 'inbox-wait	game	gc-2	needs-person'
  # the row itself moves to the human lane, id kept, saying which step is the person's (ar-7495): no copy, no drop
  mv "$SANDBOX/keyed" "$FLEET_DISPATCH_DIR/verdicts.jsonl"
  skip_exits
  grep -qxF 'notes --profile bnb ptask game lane human --detail capability: physical gc-2' "$NOTES_FIXTURE/calls.log" ||
    fail "$(grep 'ptask game' "$NOTES_FIXTURE/calls.log")"
  # its #worker/ tag comes off on the human lane, after the move, so a refused move leaves the agent row as it was
  run grep -nE 'ptask game (lane human|tag --remove worker/razer gc-2)' "$NOTES_FIXTURE/calls.log"
  [[ ${lines[0]} == *'lane human'* && ${lines[1]} == *'tag --remove worker/razer gc-2' ]] || fail "order: $output"
  grep -q 'id:gc-2 ' "$NOTES_FIXTURE/rows.game.human" || fail "gc-2 not on the human lane"
  run grep -E 'ptask game (add|--agent drop)' "$NOTES_FIXTURE/calls.log"
  assert_failure
}

@test "skip_exits: a needs-person skip naming a decision class takes the ask exit, gated on one gate ask; an act key still takes the sheet (ar-7699)" {
  cap_fixture
  row game agent gc-4 "- [ ] check(game): run it gc-4 #low $T <!-- id:gc-4 -->"; board_row game agent gc-4 '[]' '[]'
  SKIPV_CAP=taste skipv gc-1 needs-person 'how the menu should feel'
  SKIPV_CAP=external skipv gc-4 needs-person 'posts to the store'
  stub agent-ask 'printf "%s\n" "agent-ask $*" >> "$NOTES_FIXTURE/calls.log"; [ "$1" = post ] && echo "ask-$(grep -c "^agent-ask post" "$NOTES_FIXTURE/calls.log")"; exit 0'
  run skip_exits --dry-run
  assert_success
  assert_output 'ask	game	gc-1	needs-person
sheet	game	gc-2	needs-person
inbox-wait	game	gc-3	needs-person
ask	game	gc-4	needs-person
exits: ask 2 inbox-wait 1 sheet 1'
  : > "$NOTES_FIXTURE/calls.log"
  skip_exits
  # one ask each for gc-1 and gc-4 (a #low row is asked too: no improvements.md exit any more)
  [ "$(grep -c '^agent-ask post' "$NOTES_FIXTURE/calls.log")" = 2 ] || fail "two asks: $(grep '^agent-ask post' "$NOTES_FIXTURE/calls.log")"
  local post; post=$(grep '^agent-ask post.*gc-1' "$NOTES_FIXTURE/calls.log")
  [[ $post == *'--kind gate --project game'* ]] || fail "not a gate for game: $post"
  [[ $post == *"start=start the row as it reads now, past the judge's skip|drop=drop the row from the board"* ]] || fail "options: $post"
  [[ $post == *'as a taste decision it cannot make: how the menu should feel'* ]] || fail "context: $post"
  [[ $post == *'Board row gc-1 waits on a taste decision: start it as it reads, or drop it?'* ]] || fail "question: $post"
  grep -q '#ask/ask-1/start <!-- id:gc-1 -->' "$NOTES_FIXTURE/rows.game.agent" || fail "gc-1 not gated on its ask"
  # it stays on the agent board: no sheet row and no drop for gc-1
  run grep -E 'ptask game lane human .*gc-1$|drop gc-1' "$NOTES_FIXTURE/calls.log"
  assert_failure
  assert_equal "$(jq -r 'select(.key == "gc-1" and .exit != null) | "\(.exit) \(.ask)"' "$FLEET_DISPATCH_DIR/verdicts.jsonl")" 'ask ask-1'
  # NEGATIVE CONTROL: the act key (physical) still files gc-2 on the sheet
  grep -qF 'ptask game lane human --detail capability: physical gc-2' "$NOTES_FIXTURE/calls.log" ||
    fail "gc-2 not on the sheet: $(grep 'ptask game' "$NOTES_FIXTURE/calls.log")"
  # the exits are on record, so a second pass asks nothing again; gc-3 still waits for route
  run skip_exits --dry-run
  assert_output 'inbox-wait	game	gc-3	needs-person
exits: inbox-wait 1'
}

@test "skip_exits: a decision ask that would not gate its row is cancelled and records no exit, so a later pass asks again" {
  cap_fixture
  SKIPV_CAP=taste skipv gc-1 needs-person 'how the menu should feel'
  stub agent-ask 'printf "%s\n" "agent-ask $*" >> "$NOTES_FIXTURE/calls.log"; [ "$1" = post ] && echo "ask-$(grep -c "^agent-ask post" "$NOTES_FIXTURE/calls.log")"; exit 0'
  mv "$SANDBOX/bin/notes" "$SANDBOX/bin/notes-real"
  stub notes '[[ " $* " == *" tag --add ask/"* ]] && exit 1; exec notes-real "$@"'
  run skip_exits
  assert_success
  assert_output --partial 'skip_exits: could not gate game gc-1 on ask ask-1, so a later pass asks again'
  grep -q '^agent-ask cancel ask-1' "$NOTES_FIXTURE/calls.log" || fail "ask not cancelled"
  run jq -r 'select(.key == "gc-1" and .exit != null) | .exit' "$FLEET_DISPATCH_DIR/verdicts.jsonl"
  assert_output ''
}

@test "judge: capability is one of the capabilities.md keys, the decision classes or empty; anything else is recorded empty" {
  DISPATCH_SCHEMA="$REPO_ROOT/.config/fleet-dispatch/verdicts.schema.json"
  printf '%s\n' '# caps' '## The human'"'"'s' '| Key | What |' '|---|---|' '| `physical` | hands |' '| `pay` | money |' \
    '## Agents' '| `ssh` | not the human'"'"'s |' > "$SANDBOX/caps.md"
  DISPATCH_CAPABILITIES_DOC="$SANDBOX/caps.md"
  assert_equal "$(capability_names)" '["","external","knowledge","pay","physical","taste"]'
  v() { printf '{"project":"game","lane":"agent","key":"%s","verdict":"skip","rule":"unclear","area":"a","agent_only":false,"capability":"%s"}' "$1" "$2"; }
  printf '{"verdicts":[%s,%s,%s]}\n' "$(v a physical)" "$(v b wizard)" "$(v c ssh)" > "$NOTES_FIXTURE/reply"
  stub judge-stub '[ "$1" = --schema ] && cp "$2" "$NOTES_FIXTURE/schema.json"; cat "$NOTES_FIXTURE/reply"'
  c() { jq -cn --arg k "$1" '{project: "game", stage: "beta", lane: "agent", key: $k, text: "- [ ] \($k)", tier: 1, line: $k}'; }
  run judge "$(c a; c b; c c)"
  assert_success
  assert_equal "$(jq -r '"\(.key)=\(.capability)"' "$FLEET_DISPATCH_DIR/verdicts.jsonl" | paste -sd,)" 'a=physical,b=,c='
  assert_equal "$(jq -c '.properties.verdicts.items.properties.capability.enum' "$NOTES_FIXTURE/schema.json")" \
    '["","external","knowledge","pay","physical","taste"]'
  # each class is a bullet of the ask policy's "The human's", so a renamed class fails here
  local cl
  for cl in $DISPATCH_HUMAN_CLASSES; do
    sed -n "/^## The human's/,/^## /p" "$REPO_ROOT/.config/agent-ask/policy.md" | grep -q "^- ($cl) " || fail "no ($cl) in the ask policy's The human's"
  done
  # a doc that cannot be read leaves the classes, so the judge can still name a person
  DISPATCH_CAPABILITIES_DOC="$SANDBOX/missing.md"
  assert_equal "$(capability_names)" '["","external","knowledge","taste"]'
}

# approved_fixture -- open human rows of game, each gated on an ask: answered with the option it names (gh-1),
# a bare ask answered (gh-2), the option's ask still pending (gh-3), answered the other way (gh-4), and an
# answered row naming a human-merge word (gh-5), and the answered option's row on a draft project (gi-1)
approved_fixture() {
  project game beta "$SANDBOX/repos/game"
  project idea draft "$SANDBOX/repos/app"
  local d="$HOME/.agent/asks/game"
  mkdir -p "$d"
  ask() { printf 'id: %s\nstatus: %s\nanswered_by: human\nkind: question\nanswer: %s\nquestion: q?\noptions: a|b\n' "$@" > "$d/$1.md"; }
  ask ok1 answered 'a: take it'; ask bare1 answered 'a: take it'; ask wait1 pending ''; ask no1 answered 'b: not yet'
  row game human gh-1 "- [ ] feat(game): the porch #ask/ok1/a <!-- id:gh-1 -->"
  row game human gh-2 "- [ ] feat(game): the roof #ask/bare1 <!-- id:gh-2 -->"
  row game human gh-3 "- [ ] feat(game): the door #ask/wait1/a <!-- id:gh-3 -->"
  row game human gh-4 "- [ ] feat(game): the shed #ask/no1/a <!-- id:gh-4 -->"
  row game human gh-5 "- [ ] feat(game): rotate the prod credentials #ask/ok1/a <!-- id:gh-5 -->"
  row idea human gi-1 "- [ ] feat(idea): the porch #ask/ok1/a <!-- id:gi-1 -->"
  mkdir -p "$FLEET_DISPATCH_DIR"
}

@test "take_approved_rows: a human row whose #ask/<id>/<option> the human answered that way moves to the agent board, id kept (ar-7495)" {
  approved_fixture
  GATES_LOADED=''; load_gates
  run take_approved_rows
  assert_success
  grep -q 'take_approved_rows: human row gh-1 is answered, moved to the game agent board' "$LOG" || fail "no log line: $(cat "$LOG")"
  grep -q 'id:gh-1 ' "$NOTES_FIXTURE/rows.game.agent" || fail "gh-1 not on the agent board"
  run grep -q 'id:gh-1 ' "$NOTES_FIXTURE/rows.game.human"
  assert_failure
  # dispatch ranks it from the agent board like any row; this step queues nothing itself
  [ -z "$(agent-queue list --state queued --json)" ] || fail "take_approved_rows queued an item"
  # negative controls: a bare ask approves nothing, a pending or other answer holds, a human-merge row and a
  # draft project's row stay
  local k
  for k in gh-2 gh-3 gh-4 gh-5; do grep -q "id:$k " "$NOTES_FIXTURE/rows.game.human" || fail "$k left the sheet"; done
  grep -q 'id:gi-1 ' "$NOTES_FIXTURE/rows.idea.human" || fail "gi-1 left the sheet"
}

@test "take_approved_rows: moves nothing while promote is held; a full queue still moves the row" {
  approved_fixture
  stub agent-hold '[ "$2" = promote ] && { echo "held: promote since 2026-12-03T09:00 by human: audit"; exit 1; }; exit 0'
  GATES_LOADED=''; load_gates
  run take_approved_rows
  grep -q 'id:gh-1 ' "$NOTES_FIXTURE/rows.game.human" || fail "a held promote moved a row"
  stub agent-hold 'exit 0'
  queue_headroom() { echo 0; }
  run take_approved_rows
  grep -q 'id:gh-1 ' "$NOTES_FIXTURE/rows.game.agent" || fail "a full queue kept an approved row on the sheet"
}

@test "take_approved_rows: a verdict naming a capabilities.md key keeps the row on the sheet; a decision class moves it" {
  approved_fixture
  row game human gh-6 "- [ ] feat(game): plug in the cable #ask/ok1/a <!-- id:gh-6 -->"
  printf '%s\n' '## The human'"'"'s' '| Key | What |' '|---|---|' '| `physical` | hands |' > "$SANDBOX/caps.md"
  DISPATCH_CAPABILITIES_DOC="$SANDBOX/caps.md"
  verdict game human gh-6 skip
  jq -c 'if .key == "gh-6" then .rule = "needs-person" | .agent_only = false | .capability = "physical" else . end' \
    "$FLEET_DISPATCH_DIR/verdicts.jsonl" > "$SANDBOX/v" && mv "$SANDBOX/v" "$FLEET_DISPATCH_DIR/verdicts.jsonl"
  GATES_LOADED=''; load_gates
  run take_approved_rows
  assert_success
  grep -q 'human row gh-6 stays on the sheet: the judge names capability: physical' "$LOG" || fail "no log line: $(cat "$LOG")"
  grep -q 'id:gh-6 ' "$NOTES_FIXTURE/rows.game.human" || fail "gh-6 left the sheet"
  grep -q 'id:gh-1 ' "$NOTES_FIXTURE/rows.game.agent" || fail "gh-1 not moved"
  # negative control: a decision class, not a key, is what the answer settles, so the row moves
  jq -c 'if .key == "gh-6" then .capability = "taste" else . end' "$FLEET_DISPATCH_DIR/verdicts.jsonl" > "$SANDBOX/v" &&
    mv "$SANDBOX/v" "$FLEET_DISPATCH_DIR/verdicts.jsonl"
  GATES_LOADED=''; load_gates
  run take_approved_rows
  grep -q 'id:gh-6 ' "$NOTES_FIXTURE/rows.game.agent" || fail "a taste skip with an answered ask was not moved: $output"
}

@test "skip_exits: a release is no person's act (ar-7792): no shipped rule or key names one; a money skip naming pay and a compliance skip still take the sheet" {
  # the shipped policy and capabilities.md: CD ships a release, so neither has a release rule or key
  run judge_rules "$REPO_ROOT/.config/fleet-dispatch/policy.md"
  assert_line money
  refute_line release
  run capability_keys "$REPO_ROOT/.local/src/docs/capabilities.md"
  assert_line pay
  refute_line release-button
  run grep -n 'release-button' "$REPO_ROOT/.config/fleet-dispatch/policy.md"
  assert_failure   # the judge is never told the retired key exists
  # every rule the human exit lists is a rule the shipped policy has, so a renamed rule cannot drop its skips
  local r rules
  rules=$(judge_rules "$REPO_ROOT/.config/fleet-dispatch/policy.md")
  for r in $DISPATCH_HUMAN_RULES; do grep -qx "$r" <<<"$rules" || fail "DISPATCH_HUMAN_RULES lists $r, which policy.md has no rule for"; done
  printf '%s\n' '- (money) a payment' '- (compliance) privacy' >> "$DISPATCH_POLICY"
  project game beta "$SANDBOX/repos/game"
  : > "$NOTES_FIXTURE/board.rows"
  local k
  for k in gm-1 gm-2 gm-3; do row game agent "$k" "- [ ] feat(game): ship it $k $T <!-- id:$k -->"; board_row game agent "$k" '[]' '[]'; done
  SKIPV_CAP=pay skipv gm-1 money
  skipv gm-2 compliance
  # a money skip naming no person (a release read as a payment) is agent work: the Inbox, never the sheet
  SKIPV_CAP='' skipv gm-3 money
  stub systemctl 'echo "$*" >> "$NOTES_FIXTURE/systemctl.log"'
  DISPATCH_ROUTE='' run skip_exits --dry-run   # route off: the Inbox exit reads inbox-wait
  assert_success
  assert_output 'sheet	game	gm-1	money
sheet	game	gm-2	compliance
inbox-wait	game	gm-3	money
exits: inbox-wait 1 sheet 2'
}

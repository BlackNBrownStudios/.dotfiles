#!/usr/bin/env bats
# fleet-dispatch, the refill (plan id-like-to-go-fluffy-pelican P1, ar-7496): a human-rule skip reaches the human
# only when its verdict names the person's part (`capability`), and an answered human row moves back to the agent board.
# One of the tests/unit/fleet_dispatch/*.bats files, split so CI shards can spread them (ar-6688);
# the fixtures and setup they share are in main.bash beside it.
# shard-seconds: 10 (estimated at 1.6 s a test, the rate its sibling files measured; tests/shard.sh reads it until main's table lists this file)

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

@test "skip_exits: a needs-person skip naming no capability takes the shape exit; one naming physical takes the sheet" {
  cap_fixture
  run skip_exits --dry-run
  assert_success
  assert_output 'shape	game	gc-1	needs-person
sheet	game	gc-2	needs-person
shape	game	gc-3	needs-person
exits: shape 2 sheet 1'
  # negative control: the same verdict with its key removed is agent work, so one shaping session gets it
  jq -c 'if .key == "gc-2" then .capability = "" else . end' "$FLEET_DISPATCH_DIR/verdicts.jsonl" > "$SANDBOX/v"
  cp "$FLEET_DISPATCH_DIR/verdicts.jsonl" "$SANDBOX/keyed"; mv "$SANDBOX/v" "$FLEET_DISPATCH_DIR/verdicts.jsonl"
  run skip_exits --dry-run
  assert_line 'shape	game	gc-2	needs-person'
  # a verdict recorded before the field existed (no capability key) is shaped too, so it is read again (ar-7699)
  jq -c 'if .key == "gc-2" then del(.capability) else . end' "$SANDBOX/keyed" > "$FLEET_DISPATCH_DIR/verdicts.jsonl"
  run skip_exits --dry-run
  assert_line 'shape	game	gc-2	needs-person'
  # the row itself moves to the human lane, id kept, saying which step is the person's (ar-7495): no copy, no drop
  mv "$SANDBOX/keyed" "$FLEET_DISPATCH_DIR/verdicts.jsonl"
  shape_stub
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

@test "skip_exits: a needs-person skip naming a decision class takes the sheet with its class named, and no exit posts an ask (ar-7699, P9)" {
  cap_fixture
  row game agent gc-4 "- [ ] check(game): run it gc-4 #low $T <!-- id:gc-4 -->"; board_row game agent gc-4 '[]' '[]'
  SKIPV_CAP=taste skipv gc-1 needs-person 'how the menu should feel'
  SKIPV_CAP=external skipv gc-4 needs-person 'posts to the store'
  stub agent-ask 'printf "%s\n" "agent-ask $*" >> "$NOTES_FIXTURE/calls.log"; echo ask-1; exit 0'
  shape_stub
  run skip_exits --dry-run
  assert_success
  assert_output 'sheet	game	gc-1	needs-person
sheet	game	gc-2	needs-person
shape	game	gc-3	needs-person
sheet	game	gc-4	needs-person
exits: shape 1 sheet 3'
  : > "$NOTES_FIXTURE/calls.log"
  skip_exits
  # each decision row moves to the human lane as it is, id kept, its class the capability line (a #low row too)
  local k
  for k in 'taste gc-1' 'external gc-4'; do
    grep -qxF "notes --profile bnb ptask game lane human --detail capability: ${k% *} ${k#* }" "$NOTES_FIXTURE/calls.log" ||
      fail "${k#* } not on the sheet: $(grep 'ptask game' "$NOTES_FIXTURE/calls.log")"
    grep -q "id:${k#* } " "$NOTES_FIXTURE/rows.game.human" || fail "${k#* } not on the human lane"
  done
  # NEGATIVE CONTROL (P9): no ask, no #ask/ gate and no drop, for any row
  run grep -E '^agent-ask|tag --add ask/|--agent drop' "$NOTES_FIXTURE/calls.log"
  assert_failure
  assert_equal "$(jq -r 'select(.exit != null) | "\(.key)=\(.exit)"' "$FLEET_DISPATCH_DIR/verdicts.jsonl" | sort | paste -sd,)" \
    'gc-1=sheet,gc-2=sheet,gc-3=shape,gc-4=sheet'
  # the exits are on record, so a second pass moves nothing again
  run skip_exits --dry-run
  assert_output --regexp '^exits: *$'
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

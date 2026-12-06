#!/usr/bin/env bats
# fleet-dispatch, the refill (plan id-like-to-go-fluffy-pelican P1, ar-7496): a human-rule skip reaches the human
# only when its verdict names the person's part (`capability`), and an answered human row comes back as agent work.
# One of the tests/unit/fleet_dispatch/*.bats files, split so CI shards can spread them (ar-6688);
# the fixtures and setup they share are in main.bash beside it.
# shard-seconds: 10 (estimated at 1.6 s a test, the rate its sibling files measured; tests/shard.sh reads it until main's table lists this file)

load 'main'

# cap_fixture -- three game agent rows a needs-person skip covers: the judge named no person (gc-1), named the
# physical step (gc-2), and named it but marked the row agent_only (gc-3)
cap_fixture() {
  printf '%s\n' '- (needs-person) a device run' >> "$DISPATCH_POLICY"
  project game beta "$SANDBOX/repos/game"
  local k
  : > "$NOTES_FIXTURE/board.rows"
  for k in gc-1 gc-2 gc-3; do row game agent "$k" "- [ ] check(game): run it $k $T <!-- id:$k -->"; board_row game agent "$k" '[]' '[]'; done
  SKIPV_CAP='' skipv gc-1 needs-person
  skipv gc-2 needs-person
  SKIPV_AO=true skipv gc-3 needs-person
  stub systemctl 'echo "$*" >> "$NOTES_FIXTURE/systemctl.log"'
}

@test "skip_exits: a needs-person skip naming no capability takes the plan exit; one naming physical takes the sheet" {
  cap_fixture
  run skip_exits --dry-run
  assert_success
  assert_output 'plan	game	gc-1	needs-person
sheet	game	gc-2	needs-person
plan	game	gc-3	needs-person
exits: plan 2 sheet 1'
  # negative control: the same verdict with its key removed is agent work, so it goes to plan
  jq -c 'if .key == "gc-2" then .capability = "" else . end' "$FLEET_DISPATCH_DIR/verdicts.jsonl" > "$SANDBOX/v"
  cp "$FLEET_DISPATCH_DIR/verdicts.jsonl" "$SANDBOX/keyed"; mv "$SANDBOX/v" "$FLEET_DISPATCH_DIR/verdicts.jsonl"
  run skip_exits --dry-run
  assert_line 'plan	game	gc-2	needs-person'
  # a verdict recorded before the field existed (no capability key) is planned, so the judge reads it again (ar-7699)
  jq -c 'if .key == "gc-2" then del(.capability) else . end' "$SANDBOX/keyed" > "$FLEET_DISPATCH_DIR/verdicts.jsonl"
  run skip_exits --dry-run
  assert_line 'plan	game	gc-2	needs-person'
  # the sheet row says which step is the person's
  mv "$SANDBOX/keyed" "$FLEET_DISPATCH_DIR/verdicts.jsonl"
  skip_exits
  grep -qxF 'notes --profile bnb ptask game add check(game): run it gc-2 #tier/1 (agent row gc-2) --detail capability: physical --origin fleet-dispatch' "$NOTES_FIXTURE/calls.log" ||
    fail "$(grep 'ptask game add' "$NOTES_FIXTURE/calls.log")"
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
plan	game	gc-3	needs-person
improve	game	gc-4	needs-person
exits: ask 1 improve 1 plan 1 sheet 1'
  : > "$NOTES_FIXTURE/calls.log"
  skip_exits
  local post; post=$(grep '^agent-ask post' "$NOTES_FIXTURE/calls.log")
  [ "$(grep -c . <<<"$post")" = 1 ] || fail "one ask, for gc-1: $post"
  [[ $post == *'--kind gate --project game'* ]] || fail "not a gate for game: $post"
  [[ $post == *"start=start the row as it reads now, past the judge's skip|drop=drop the row from the board"* ]] || fail "options: $post"
  [[ $post == *'as a taste decision it cannot make: how the menu should feel'* ]] || fail "context: $post"
  [[ $post == *'Board row gc-1 waits on a taste decision: start it as it reads, or drop it?'* ]] || fail "question: $post"
  grep -q '#ask/ask-1/start <!-- id:gc-1 -->' "$NOTES_FIXTURE/rows.game.agent" || fail "gc-1 not gated on its ask"
  # it stays on the agent board: no sheet row and no drop for gc-1
  run grep -E 'ptask game add .*agent row gc-1|drop gc-1' "$NOTES_FIXTURE/calls.log"
  assert_failure
  assert_equal "$(jq -r 'select(.key == "gc-1" and .exit != null) | "\(.exit) \(.ask)"' "$FLEET_DISPATCH_DIR/verdicts.jsonl")" 'ask ask-1'
  # NEGATIVE CONTROL: the act key (physical) still files gc-2 on the sheet
  grep -qF 'ptask game add check(game): run it gc-2 #tier/1 (agent row gc-2) --detail capability: physical' "$NOTES_FIXTURE/calls.log" ||
    fail "gc-2 not on the sheet: $(grep 'ptask game add' "$NOTES_FIXTURE/calls.log")"
  # the exits are on record, so a second pass asks nothing again
  run skip_exits --dry-run
  assert_output --regexp '^exits: *$'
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

@test "take_approved_rows: a human row whose #ask/<id>/<option> the human answered that way is queued as agent work" {
  approved_fixture
  GATES_LOADED=''; load_gates
  run take_approved_rows
  assert_success
  grep -q 'take_approved_rows: human row gh-1 is answered, queued as gh-1' "$LOG" || fail "no log line: $(cat "$LOG")"
  assert_equal "$(agent-queue list --state queued --json | jq -r .slug | paste -sd,)" 'gh-1'
  [[ " $(item_tags gh-1) " == *" ask:ok1=a "* ]] || fail "the answer is not on the item: $(item_tags gh-1)"
  # negative controls: a bare ask approves nothing, a pending or other answer holds, a human-merge row and a
  # draft project's row stay
  refute_output --partial 'gi-1'
  refute_output --partial 'gh-2'
  refute_output --partial 'gh-3'
  refute_output --partial 'gh-4'
  refute_output --partial 'gh-5'
}

@test "take_approved_rows: takes no more rows than the queue has room for, and none while promote is held" {
  approved_fixture
  stub agent-hold '[ "$2" = promote ] && { echo "held: promote since 2026-12-03T09:00 by human: audit"; exit 1; }; exit 0'
  GATES_LOADED=''; load_gates
  run take_approved_rows
  [ -z "$(agent-queue list --state queued --json)" ] || fail "a held promote queued a row"
  stub agent-hold 'exit 0'
  queue_headroom() { echo 0; }
  run take_approved_rows
  [ -z "$(agent-queue list --state queued --json)" ] || fail "a full queue took a row"
}

@test "take_approved_rows: a verdict naming a capabilities.md key or a failed session holds the row, said once; the item carries its area and tier" {
  approved_fixture
  row game human gh-6 "- [ ] feat(game): plug in the cable #ask/ok1/a <!-- id:gh-6 -->"
  row game human gh-7 "- [ ] feat(game): the gate #ask/ok1/a <!-- id:gh-7 -->"
  printf '%s\n' '## The human'"'"'s' '| Key | What |' '|---|---|' '| `physical` | hands |' > "$SANDBOX/caps.md"
  DISPATCH_CAPABILITIES_DOC="$SANDBOX/caps.md"
  verdict game human gh-1 dispatch S 1 porch
  verdict game human gh-6 skip
  verdict game human gh-7 failed
  # gh-7's failure holds at once (hold: true, as promote records a cause a retry cannot change), so it is in force;
  # like promote_refused's, it carries no line
  jq -c 'if .key == "gh-6" then .rule = "needs-person" | .agent_only = false | .capability = "physical"
    elif .key == "gh-7" then .hold = true | del(.line) else . end' \
    "$FLEET_DISPATCH_DIR/verdicts.jsonl" > "$SANDBOX/v" && mv "$SANDBOX/v" "$FLEET_DISPATCH_DIR/verdicts.jsonl"
  # a busy area waits: nothing is taken while an active item holds game/porch
  queue_areas() { echo Game/Porch; }
  GATES_LOADED=''; load_gates
  run take_approved_rows
  assert_success
  [ -z "$(agent-queue list --state queued --json)" ] || fail "a row was taken on a busy area"
  assert_output --partial 'human row gh-6 stays on the sheet: the judge names capability: physical'
  assert_output --partial 'human row gh-7 stays on the sheet: its last session failed'
  # a pass a full queue stops before the held rows keeps what was said of them
  local qh; qh=$(declare -f queue_headroom)
  queue_headroom() { echo 0; }
  run take_approved_rows
  eval "$qh"
  unset -f queue_areas
  GATES_LOADED=''; load_gates
  run take_approved_rows
  assert_success
  assert_equal "$(agent-queue list --state queued --json | jq -r .slug | paste -sd,)" 'gh-1'
  assert_equal "$(sed -n 's/^area: //p' "$AGENT_QUEUE_DIR"/*/*-gh-1.md)" 'porch'
  [[ " $(item_tags gh-1) " == *" tier1 "* ]] || fail "no tier on the item: $(item_tags gh-1)"
  # each held row was said once, not again on this pass
  refute_output --partial 'gh-6'
  refute_output --partial 'gh-7'
  # negative control: a decision class, not a key, is what the answer settles, so the row is taken
  jq -c 'if .key == "gh-6" then .capability = "taste" else . end' "$FLEET_DISPATCH_DIR/verdicts.jsonl" > "$SANDBOX/v" &&
    mv "$SANDBOX/v" "$FLEET_DISPATCH_DIR/verdicts.jsonl"
  GATES_LOADED=''; load_gates
  run take_approved_rows
  [[ ",$(agent-queue list --state queued --json | jq -r .slug | paste -sd,)," == *,gh-6,* ]] || fail "a taste skip with an answered ask was not taken: $output"
}

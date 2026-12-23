#!/usr/bin/env bats
# fleet-dispatch, the refill (plan id-like-to-go-fluffy-pelican P1, ar-7496): a human-rule skip reaches the human
# only when its verdict names the person's part (`capability`), and an answered human row moves back to the agent board.
# One of the tests/unit/fleet_dispatch/*.bats files, split so CI shards can spread them (ar-6688);
# the fixtures and setup they share are in main.bash beside it.
# shard-seconds: 47 (measured, PR run 47917843970; tests/shard.sh reads it until main's table lists this file)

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
  stub agentctl 'exit 0'
  kpi_bar 0
}

# moves -- `<key> <move>` per game agent row, sorted: the move row-state gives each (route_rows takes it), `-` for none
moves() { { cmd_row_state --dry-run --json || true; } | jq -r '.rows[] | select(.project == "game") | "\(.key) \(.move // "-")"' | sort; }
# gc2_sheet -- `<move> <rule> <rec>` row-state gives gc-2: its move, the sheet rule and the recommendation on its line
gc2_sheet() { { cmd_row_state --dry-run --json || true; } | jq -r '.rows[] | select(.key == "gc-2") | "\(.move // "-") \(.rule // "-") \(.rec // "-")"'; }

@test "row-state: a needs-person skip naming no capability is shaped; one naming physical goes to the sheet" {
  cap_fixture
  run moves
  assert_output $'gc-1 shape\ngc-2 sheet\ngc-3 shape'
  # negative control: the same verdict with its key removed is agent work, never a capability line on the sheet (here
  # no worker takes its #worker/razer tag, so it joins the sheet by rule nobody, recommended leave, ar-7864)
  jq -c 'if .key == "gc-2" then .capability = "" else . end' "$FLEET_DISPATCH_DIR/verdicts.jsonl" > "$SANDBOX/v"
  cp "$FLEET_DISPATCH_DIR/verdicts.jsonl" "$SANDBOX/keyed"; mv "$SANDBOX/v" "$FLEET_DISPATCH_DIR/verdicts.jsonl"
  run gc2_sheet
  assert_output 'sheet nobody leave'
  # a verdict recorded before the field existed (no capability key) is agent work too, never a capability line (ar-7699)
  jq -c 'if .key == "gc-2" then del(.capability) else . end' "$SANDBOX/keyed" > "$FLEET_DISPATCH_DIR/verdicts.jsonl"
  run gc2_sheet
  assert_output 'sheet nobody leave'
  # route puts it on the decision sheet, recommended to the human lane with the person's step (plan naur P4); the
  # board is read from the rows from here on, so their gates show
  mv "$SANDBOX/keyed" "$FLEET_DISPATCH_DIR/verdicts.jsonl"
  rm "$NOTES_FIXTURE/board.rows"
  sheet_asks
  run cmd_route
  assert_success
  grep -q '#ask/sheet1/line <!-- id:gc-2 -->' "$NOTES_FIXTURE/rows.game.agent" || fail "$(cat "$NOTES_FIXTURE/rows.game.agent")"
  grep -q ' - gc-2 (sheet, capability: physical): ' "$HOME/.agent/asks/game/sheet1.md"
  run grep 'owner gc-2 human' "$NOTES_FIXTURE/calls.log"
  assert_failure
  # the human takes the recommendation: the row itself becomes the human's (ptask owner), id kept, saying which step is the
  # person's (ar-7495): no copy, no drop
  sheet_answer sheet1 recs
  run settle_answered_gates
  assert_success
  grep -qxF 'notes --profile bnb ptask game owner gc-2 human --detail capability: physical' "$NOTES_FIXTURE/calls.log" ||
    fail "$(grep 'ptask game' "$NOTES_FIXTURE/calls.log")"
  # its #worker/ tag comes off on the human lane, after the move, so a refused move leaves the agent row as it was
  run grep -nE 'ptask game (owner gc-2 human|tag --remove worker/razer gc-2)' "$NOTES_FIXTURE/calls.log"
  [[ ${lines[0]} == *'owner gc-2 human'* && ${lines[1]} == *'tag --remove worker/razer gc-2' ]] || fail "order: $output"
  grep -q 'id:gc-2 ' "$NOTES_FIXTURE/rows.game.human" || fail "gc-2 not on the human lane"
  run grep -E 'ptask game (add|--owner agent drop|--owner agent unfile)' "$NOTES_FIXTURE/calls.log"
  assert_failure
}

# A decision class is a choice, which is an ask and never a sheet row (capabilities.md): 30 lines recommended the human
# sheet for capability external alone, and a recs answer moved them there (plan show-me-all-347-keen-karp P4).
@test "row-state: a sheet line cites a capabilities.md key; a skip naming a decision class or any other non-key goes to an ask by a shaping item (plan show-me-all-347 P4)" {
  cap_fixture
  row game agent gc-4 "- [ ] check(game): run it gc-4 #low $T <!-- id:gc-4 -->"; board_row game agent gc-4 '[]' '[]'
  SKIPV_CAP=taste skipv gc-1 needs-person 'how the menu should feel'
  SKIPV_CAP=external skipv gc-4 needs-person 'posts to the store'
  sheet_asks
  run moves
  assert_output $'gc-1 shape\ngc-2 sheet\ngc-3 shape\ngc-4 shape'
  { cmd_row_state --dry-run --json || true; } > "$SANDBOX/rs.json"
  assert_equal "$(jq -r '.rows[] | select(.project == "game") | "\(.key)=\(.rec // "-")/\(.cap // "-")"' "$SANDBOX/rs.json" | sort | paste -sd,)" \
    'gc-1=ask/taste,gc-2=sheet, capability: physical/physical,gc-3=-/-,gc-4=ask/external'
  # a capability that is no key and no class (a stale verdict's label) is no sheet line either
  SKIPV_CAP=prod-write skipv gc-4 needs-person 'posts to the store'
  run moves
  assert_output $'gc-1 shape\ngc-2 sheet\ngc-3 shape\ngc-4 shape'
  SKIPV_CAP=external skipv gc-4 needs-person 'posts to the store'
  # a doc with no key read is unreadable, never every keyed row turned into an ask
  DISPATCH_CAPABILITIES_DOC="$SANDBOX/missing.md" run cmd_row_state --dry-run --json
  assert_equal "$status" 2
  assert_output --partial 'unreadable: no key in the human-only table'
  : > "$NOTES_FIXTURE/calls.log"
  run cmd_route
  assert_success
  # one sheet, one line: the keyed row alone
  run grep -c '^agent-ask post ' "$NOTES_FIXTURE/calls.log"
  assert_output 1
  run grep -c '^agent-ask line sheet1 ' "$NOTES_FIXTURE/calls.log"
  assert_output 0
  grep -q ' - gc-2 (sheet, capability: physical): ' "$HOME/.agent/asks/game/sheet1.md" || fail "$(cat "$HOME/.agent/asks/game/sheet1.md")"
  run grep -E 'gc-1|gc-4|taste|external' "$HOME/.agent/asks/game/sheet1.md"
  assert_failure
  # each class row is a shaping item whose brief posts the decision as one ask and gates the row on it
  local k; for k in gc-1 gc-4; do
    grep -q "Its human step is a decision, which is an ask (capabilities.md), never a sheet line\..*agent-ask post --recommend.*tag --add ask/<its id> $k" "$(qitem queued "$k")" ||
      fail "no ask brief for $k: $(cat "$(qitem queued "$k")" 2>/dev/null)"
  done
  # NEGATIVE CONTROL: the no-capability shaping row gets the plain split brief, no ask
  run grep -c 'which is an ask' "$(qitem queued gc-3)"
  assert_output 0
  grep -q 'Split it into agent rows' "$(qitem queued gc-3)"
  # nothing changes owner or drops
  run grep -E 'owner [^ ]+ human|ptask game .*drop' "$NOTES_FIXTURE/calls.log"
  assert_failure
}

@test "judge: capability is one of the capabilities.md keys, the decision classes or empty; anything else is recorded empty" {
  DISPATCH_SCHEMA="$REPO_ROOT/.config/fleet-dispatch/verdicts.schema.json"
  printf '%s\n' '# caps' '## The human'"'"'s' '| Key | What |' '|---|---|' '| `physical` | hands |' '| `pay` | money |' \
    '## Agents' '| `ssh` | not the human'"'"'s |' > "$SANDBOX/caps.md"
  DISPATCH_CAPABILITIES_DOC="$SANDBOX/caps.md"
  # shellcheck disable=SC2086 # the classes are a word list
  capability_names() { dispatch_store capability-names -- $DISPATCH_HUMAN_CLASSES <<<"$(capability_keys "$DISPATCH_CAPABILITIES_DOC")"; }
  assert_equal "$(capability_names)" '["","external","knowledge","pay","physical","taste"]'
  v() { printf '{"project":"game","owner":"agent","key":"%s","verdict":"skip","rule":"unclear","area":"a","agent_only":false,"capability":"%s"}' "$1" "$2"; }
  printf '{"verdicts":[%s,%s,%s]}\n' "$(v a physical)" "$(v b wizard)" "$(v c ssh)" > "$NOTES_FIXTURE/reply"
  stub judge-stub '[ "$1" = --schema ] && cp "$2" "$NOTES_FIXTURE/schema.json"; cat "$NOTES_FIXTURE/reply"'
  c() { jq -cn --arg k "$1" '{project: "game", stage: "beta", owner: "agent", key: $k, text: "- [ ] \($k)", tier: 1, line: $k}'; }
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

@test "take_approved_rows: a human row whose #ask/<id>/<option> the human answered that way becomes the agent's, id kept (ar-7495)" {
  approved_fixture
  GATES_LOADED=''; load_gates
  run take_approved_rows
  assert_success
  grep -q 'take_approved_rows: human row gh-1 is answered, now #owner/agent on game' "$FLEET_DISPATCH_JOURNAL" || fail "no log line: $(cat "$FLEET_DISPATCH_JOURNAL")"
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

@test "take_approved_rows: a row whose signature cannot be read stays on the sheet for a later pass (ar-10975)" {
  approved_fixture
  GATES_LOADED=''; load_gates
  run store_fails walk-facts take_approved_rows
  assert_success
  assert_output --partial 'the store could not read the facts of this row: - [ ] feat(game): the porch'
  grep -q 'id:gh-1 ' "$NOTES_FIXTURE/rows.game.human" || fail "gh-1 left the sheet with no signature read"
  # Control: the next pass, its store answering, takes it.
  run take_approved_rows
  assert_success
  grep -q 'id:gh-1 ' "$NOTES_FIXTURE/rows.game.agent" || fail "gh-1 not moved: $output"
}

@test "take_approved_rows: an answered #owner/human row is handed to the agent by ptask owner; a row the agent owns already is left as it is (ar-7683)" {
  approved_fixture
  row game human ga-7 "- [ ] feat(game): the gate #owner/human #ask/ok1/a <!-- id:ga-7 -->"
  row game agent gh-8 "- [ ] feat(game): the fence #owner/agent #ask/ok1/a <!-- id:gh-8 -->"
  GATES_LOADED=''; load_gates
  run take_approved_rows
  assert_success
  grep -qxF 'notes --profile bnb ptask game owner ga-7 agent' "$NOTES_FIXTURE/calls.log" || fail "no ptask owner call: $(cat "$NOTES_FIXTURE/calls.log")"
  grep -q '#owner/agent .*id:ga-7 ' "$NOTES_FIXTURE/rows.game.agent" || fail "ga-7 kept #owner/human"
  # NEGATIVE CONTROL: the agent's own row is not handed over again (dispatch takes it as committed work)
  grep -q 'id:gh-8 ' "$NOTES_FIXTURE/rows.game.agent" || fail "gh-8 moved"
  run grep -q 'ptask game owner gh-8' "$NOTES_FIXTURE/calls.log"
  assert_failure
}

@test "take_approved_rows: moves nothing while promote is held, and moves the row once it is lifted" {
  approved_fixture
  stub agent-hold '[ "$2" = promote ] && { echo "held: promote since 2026-12-03T09:00 by human: audit"; exit 1; }; exit 0'
  GATES_LOADED=''; load_gates
  run take_approved_rows
  grep -q 'id:gh-1 ' "$NOTES_FIXTURE/rows.game.human" || fail "a held promote moved a row"
  stub agent-hold 'exit 0'
  run take_approved_rows
  grep -q 'id:gh-1 ' "$NOTES_FIXTURE/rows.game.agent" || fail "a lifted promote hold kept an approved row on the sheet"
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
  grep -q 'human row gh-6 stays on the sheet: the judge names capability: physical' "$FLEET_DISPATCH_JOURNAL" || fail "no log line: $(cat "$FLEET_DISPATCH_JOURNAL")"
  grep -q 'id:gh-6 ' "$NOTES_FIXTURE/rows.game.human" || fail "gh-6 left the sheet"
  grep -q 'id:gh-1 ' "$NOTES_FIXTURE/rows.game.agent" || fail "gh-1 not moved"
  # negative control: a decision class, not a key, is what the answer settles, so the row moves
  jq -c 'if .key == "gh-6" then .capability = "taste" else . end' "$FLEET_DISPATCH_DIR/verdicts.jsonl" > "$SANDBOX/v" &&
    mv "$SANDBOX/v" "$FLEET_DISPATCH_DIR/verdicts.jsonl"
  GATES_LOADED=''; load_gates
  run take_approved_rows
  grep -q 'id:gh-6 ' "$NOTES_FIXTURE/rows.game.agent" || fail "a taste skip with an answered ask was not moved: $output"
}

@test "row-state: a release is no person's act (ar-7792): no shipped rule or key names one; a money skip naming pay and a compliance skip still go to the sheet" {
  # the shipped policy and capabilities.md: CD ships a release, so neither has a release rule or key
  run judge_rules "$REPO_ROOT/.config/fleet-dispatch/policy.md"
  assert_line money
  refute_line release
  run capability_keys "$REPO_ROOT/.local/src/docs/capabilities.md"
  assert_line pay
  refute_line release-button
  run grep -n 'release-button' "$REPO_ROOT/.config/fleet-dispatch/policy.md"
  assert_failure   # the judge is never told the retired key exists
  # every rule the sheet move reads is a rule the shipped policy has, so a renamed rule cannot drop its skips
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
  # a money skip naming no person (a release read as a payment) is agent work: shaped, never the sheet
  SKIPV_CAP='' skipv gm-3 money
  stub systemctl 'echo "$*" >> "$NOTES_FIXTURE/systemctl.log"'
  stub agentctl 'exit 0'
  kpi_bar 0
  run moves
  assert_output $'gm-1 sheet\ngm-2 sheet\ngm-3 shape'
}

# The judge skipped a Steam default promotion three times (prod-write, then "no PR, so there is no merge path") until the
# row's own brief argued for it (ucp-4722, 2026-12-22): the policy itself says both.
@test "policy: a proof-exit row needs no PR, and the Steam default click of a beta-verified build is no prod-write or needs-person skip (ar-11386)" {
  local pol="$REPO_ROOT/.config/fleet-dispatch/policy.md" k kinds
  # every enabled kind kinds.json closes on proof is named as one that opens no PR
  kinds=$(jq -r 'to_entries[] | select((.value | type) == "object" and .value.exit == "proof" and .value.enabled) | .key' "$REPO_ROOT/.config/fleet-dispatch/kinds.json")
  [ -n "$kinds" ] || fail "kinds.json has no enabled kind with a proof exit"
  for k in $kinds; do
    grep -qF "A \`$k(...)\` row opens no PR: its kind exits on proof" "$pol" || fail "policy.md does not say a $k row closes on proof"
  done
  run grep -E '^- \(prod-write\) ' "$pol"
  assert_output --partial 'setting a Steam build live on `default` is the agent'"'"'s click by standing permission (`~/.local/src/docs/release.md`, "Who takes the public step")'
  assert_output --partial 'A build never verified on `beta` is still prod-write'
  run grep -E '^- \(needs-person\) ' "$pol"
  assert_output --partial 'The Steam `default` click that prod-write excepts is not one'
  # the permission the exception cites is still in the doc it links
  run grep -E '^\| Steam \|.*standing permission' <(sed -n '/^## Who takes the public step$/,/^## Stores$/p' "$REPO_ROOT/.local/src/docs/release.md")
  assert_success
}

@test "route: a compliance skip with an empty capability joins the decision sheet and is never shaped (ar-10102)" {
  printf '%s\n' '- (compliance) privacy' >> "$DISPATCH_POLICY"
  project game beta "$SANDBOX/repos/game"
  row game agent gm-1 "- [ ] feat(game): privacy check gm-1 $T <!-- id:gm-1 -->"
  SKIPV_CAP='' skipv gm-1 compliance
  # a compliance skip the judge read as agent-only (its cap blanked by the cache) is agent work: shaped, never sheeted
  row game agent gm-2 "- [ ] feat(game): redact pii in logs gm-2 $T <!-- id:gm-2 -->"
  SKIPV_AO=true SKIPV_CAP='' skipv gm-2 compliance
  stub systemctl 'echo "$*" >> "$NOTES_FIXTURE/systemctl.log"'
  stub agentctl 'exit 0'
  kpi_bar 0
  run moves
  assert_output $'gm-1 sheet\ngm-2 shape'
  sheet_asks
  run cmd_route
  assert_success
  grep -q '#ask/sheet1/line <!-- id:gm-1 -->' "$NOTES_FIXTURE/rows.game.agent" || fail "$(cat "$NOTES_FIXTURE/rows.game.agent")"
  grep -q ' - gm-1 (leave): ' "$HOME/.agent/asks/game/sheet1.md" || fail "$(cat "$HOME/.agent/asks/game/sheet1.md")"
  run qitem queued gm-1
  assert_failure
  # a second route pass does not shape it either
  run cmd_route
  assert_success
  run qitem queued gm-1
  assert_failure
}

@test "route: a compliance skip does not hold a row whose human sign-off is recorded on it; a row without one still joins the sheet (ar-10103)" {
  printf '%s\n' '- (compliance) privacy' >> "$DISPATCH_POLICY"
  project game beta "$SANDBOX/repos/game"
  sheet_asks
  local a
  for a in 'ok1|q?' 'bare1|q?' 'sht1|Decision sheet: game rows'; do
    printf 'id: %s\nstatus: answered\nanswered_by: human\nkind: question\nanswer: a: take it\nquestion: %s\noptions: a|b\n' "${a%%|*}" "${a#*|}" > "$HOME/.agent/asks/game/${a%%|*}.md"
  done
  # take_approved_rows' move: same id, the answer tag added after the judge's skip, so the row is committed work and no skip holds it
  row game agent gm-1 "- [ ] docs(security): draft the audit note gm-1 $T <!-- id:gm-1 -->"
  # NEGATIVE CONTROL: pmp-422, re-filed with #requested and no answer tag (an agent may write #requested): held
  row game agent gm-2 "- [ ] docs(security): draft the privacy note gm-2 #requested $T <!-- id:gm-2 -->"
  # NEGATIVE CONTROL: no sign-off on the row at all
  row game agent gm-3 "- [ ] feat(game): privacy check gm-3 $T <!-- id:gm-3 -->"
  # NEGATIVE CONTROL (ar-10537): an #after/ gate added after the skip and since cleared makes the row gated, which is no sign-off: held
  row game agent gm-0 "- [ ] feat(game): the base gm-0 $T <!-- id:gm-0 -->"
  row game agent gm-4 "- [ ] docs(security): the privacy note after the base gm-4 $T <!-- id:gm-4 -->"
  # the human answered start on a decision sheet, which leaves a bare #ask/<sheet> (settle_sheet_line): signed off
  row game agent gm-5 "- [ ] docs(security): the privacy note the sheet started gm-5 $T <!-- id:gm-5 -->"
  # NEGATIVE CONTROL (ar-10537): a bare #ask/<id> that is no decision sheet clears on any answer, so it signs nothing: held
  row game agent gm-6 "- [ ] docs(security): the privacy note on a bare ask gm-6 $T <!-- id:gm-6 -->"
  local k
  for k in gm-1 gm-2 gm-3 gm-4 gm-5 gm-6; do SKIPV_CAP='' skipv "$k" compliance; done
  sed -i -e 's|<!-- id:gm-1 -->|#ask/ok1/a &|' -e 's|<!-- id:gm-4 -->|#after/gm-0 &|' -e 's|<!-- id:gm-5 -->|#ask/sht1 &|' \
    -e 's|<!-- id:gm-6 -->|#ask/bare1 &|' "$NOTES_FIXTURE/rows.game.agent"
  notes ptask game --owner agent done gm-0
  stub systemctl 'echo "$*" >> "$NOTES_FIXTURE/systemctl.log"'
  stub agentctl 'exit 0'
  kpi_bar 0
  run moves
  assert_output $'gm-1 -\ngm-2 sheet\ngm-3 sheet\ngm-4 sheet\ngm-5 -\ngm-6 sheet'
  # the tagged rows read gated, and the tag changed their text, so no skip holds them out of the candidates; picks takes only the signed-off ones
  local cands
  cands=$(cmd_candidates)
  assert_equal "$(jq -r 'select(.gated) | "\(.key) \(.gates) \(.signed)"' <<<"$cands" | sort)" \
    $'gm-1 ask/ok1/a true\ngm-4 after/gm-0 false\ngm-5 ask/sht1 true\ngm-6 ask/bare1 false'
  run jq -r '.[].key' <<<"$(picks_store day-ranked "$cands")"
  assert_output $'gm-1\ngm-5'
  run jq -c '.rows[] | select(.key == "gm-1") | [(.state | IN("human", "shaping")), ((.why // "") | test("compliance"))]' <<<"$({ cmd_row_state --dry-run --json || true; })"
  assert_output '[false,false]'
}

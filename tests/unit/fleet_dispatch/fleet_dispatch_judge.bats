#!/usr/bin/env bats
# fleet-dispatch, how the judge rules on rows, and fill and promote queueing what it passes.
# One of the tests/unit/fleet_dispatch/*.bats files, split so CI shards can spread them (ar-6688);
# the fixtures and setup they share are in main.bash beside it.

load 'main'

@test "judge schema requires an area and the verdict keeps it" {
  stub judge-stub 'printf "%s\n" "{\"verdicts\":[{\"project\":\"p\",\"lane\":\"agent\",\"key\":\"k\",\"verdict\":\"skip\",\"rule\":\"unclear\",\"area\":\"wilds\"}]}"'
  run judge '{"project":"p","stage":"beta","lane":"agent","key":"k","text":"- [ ] k","prio":2}'
  assert_success
  assert_equal "$(jq -r .area "$FLEET_DISPATCH_DIR/verdicts.jsonl")" wilds
  jq -e '.properties.verdicts.items.required | index("area")' "$BATS_TEST_DIRNAME/../../../.config/fleet-dispatch/verdicts.schema.json" >/dev/null ||
    fail "the schema does not ask for an area"
}

@test "picks: a verdict that judged the row a higher tier than its tag, or gave no tier, does not launch" {
  c() { jq -cn --arg p "$1" --arg k "$2" '{profile: "bnb", project: $p, stage: "beta", lane: "human", key: $k, prio: 1, tier: 1, line: ""}'; }
  cands=$(c ok a; c higher b; c notier n)
  verdict ok human a dispatch S 1
  verdict higher human b dispatch S 3
  verdict notier human n dispatch S null
  run picks "$cands" 3
  assert_success
  assert_equal "$(jq -r .project <<<"$output" | paste -sd' ')" 'ok'
}

@test "picks: a dispatch verdict from an older policy still launches while its rule stands, not once the rule is gone" {
  verdict game human k dispatch
  echo 'policy v2' >> "$DISPATCH_POLICY"
  run picks '{"project":"game","stage":"beta","lane":"human","key":"k","prio":1,"tier":1,"line":""}' 1
  assert_equal "$(jq -r .key <<<"$output")" k
  printf '%s\n' 'policy' '- (other) another rule' > "$DISPATCH_POLICY"
  run picks '{"project":"game","stage":"beta","lane":"human","key":"k","prio":1,"tier":1,"line":""}' 1
  assert_output ''
}

@test "picks: no room means no picks" {
  verdict game human k dispatch
  run picks '{"project":"game","stage":"beta","lane":"human","key":"k","prio":1}' 0
  assert_output ''
}

@test "judge keeps well-formed verdicts from the reply object and drops the rest" {
  cat > "$NOTES_FIXTURE/judge.out" <<'EOF'
{"verdicts":[{"project":"game","lane":"human","key":"fix crash","tier":1,"size":"S","clear":true,"agent_only":true,"verdict":"dispatch","rule":"fits","reason":"small bug"},{"project":"game","lane":"human","key":"other","verdict":"maybe"}]}
EOF
  run judge '{"project":"game","stage":"beta","lane":"human","key":"fix crash","text":"- [ ] fix crash","tier":1,"line":"abc"}'
  assert_success
  assert_equal "$(wc -l < "$FLEET_DISPATCH_DIR/verdicts.jsonl")" 1
  assert_equal "$(jq -r '"\(.verdict) \(.tier) \(.line) \(.policy == "'"$(policy_sig)"'")"' "$FLEET_DISPATCH_DIR/verdicts.jsonl")" 'dispatch 1 abc true'
}

@test "judge: the old marker-wrapped reply yields no verdicts" {
  printf '%s\n' DISPATCH-VERDICTS-START '{"project":"game","lane":"human","key":"a","verdict":"dispatch","rule":"fits"}' DISPATCH-VERDICTS-END > "$NOTES_FIXTURE/judge.out"
  run judge '{"project":"game","stage":"beta","lane":"human","key":"a","text":"- [ ] a","tier":1,"line":"a"}'
  assert_failure
  assert_equal "$(jq -r '"\(.verdict) \(.reason)"' "$FLEET_DISPATCH_DIR/verdicts.jsonl")" 'error the reply had no verdicts'
}

@test "judge fails loudly when the model returns no verdicts at all" {
  echo 'UserPromptSubmit operation blocked by hook' > "$NOTES_FIXTURE/judge.out"
  run judge '{"project":"game","stage":"beta","lane":"human","key":"fix crash","text":"- [ ] fix crash","prio":2}'
  assert_failure
  assert_output --partial 'no verdicts for 1 row(s)'
}

@test "judge: each verdict names its policy rule and the call it came from" {
  stub judge-stub 'echo "$AGENTCTL_CALL_ID" >> "$NOTES_FIXTURE/call.id"; cat "$NOTES_FIXTURE/judge.out"'
  cat > "$NOTES_FIXTURE/judge.out" <<'EOF'
{"verdicts":[{"project":"game","lane":"human","key":"a","tier":1,"size":"S","clear":true,"agent_only":true,"verdict":"dispatch","rule":"fits","reason":"small"},{"project":"game","lane":"human","key":"b","verdict":"skip","rule":"vibes","reason":"x"},{"project":"game","lane":"human","key":"c","verdict":"skip","reason":"no rule"}]}
EOF
  c() { jq -cn --arg k "$1" '{project: "game", stage: "beta", lane: "human", key: $k, text: "- [ ] \($k)", tier: 1, line: $k}'; }
  run judge "$(c a; c b; c c; c d)"
  assert_success
  local id retry; id=$(sed -n 1p "$NOTES_FIXTURE/call.id"); retry=$(sed -n 2p "$NOTES_FIXTURE/call.id")
  [ -n "$id" ] && [ -n "$retry" ] && [ "$id" != "$retry" ]
  v() { jq -r --arg k "$1" --arg id "$id" 'select(.key == $k) | "\(.verdict) \(.rule // "-") \(.judge_call == $id) \(.reason)"' "$FLEET_DISPATCH_DIR/verdicts.jsonl"; }
  assert_equal "$(v a)" 'dispatch fits true small'
  assert_equal "$(v b)" 'error - true rule "vibes" is not in the policy'
  assert_equal "$(v c)" 'error - true rule "" is not in the policy'
  # d was left out twice (the retry's reply has no d either), so its error names the retry's call
  assert_equal "$(v d)" 'error - false neither the reply nor its retry had a verdict for this row'
  assert_equal "$(jq -r 'select(.key == "d") | .judge_call' "$FLEET_DISPATCH_DIR/verdicts.jsonl")" "$retry"
  # An error holds nothing: those rows are judged again; the dispatch verdict holds.
  assert_equal "$(judged_keys | cut -f3 | paste -sd' ')" 'a'
}

@test "judge: a row the reply left out is asked for again, alone, and the retry's verdict leaves no error (ar-1645)" {
  # First call: a verdict for a only. Second call: one for b. Each call's id and prompt are kept.
  stub judge-stub 'n=$(( $(cat "$NOTES_FIXTURE/n" 2>/dev/null || echo 0) + 1 )); echo "$n" > "$NOTES_FIXTURE/n"
    echo "$AGENTCTL_CALL_ID" >> "$NOTES_FIXTURE/call.id"; printf "%s" "$2" > "$NOTES_FIXTURE/prompt.$n"
    cat "$NOTES_FIXTURE/judge.out.$n"'
  r() { jq -cn --arg k "$1" '{verdicts: [{project: "game", lane: "human", key: $k, tier: 1, size: "S", clear: true, agent_only: true, verdict: "dispatch", rule: "fits", reason: "small"}]}'; }
  r a > "$NOTES_FIXTURE/judge.out.1"; r b > "$NOTES_FIXTURE/judge.out.2"
  c() { jq -cn --arg k "$1" '{project: "game", stage: "beta", lane: "human", key: $k, text: "- [ ] \($k)", tier: 1, line: $k}'; }
  run judge "$(c a; c b)"
  assert_success
  assert_output --partial 'left out 1 row(s), asking again'
  assert_equal "$(cat "$NOTES_FIXTURE/n")" 2
  # the retry sends only the row left out, counted as such
  grep -qF 'There are 1 rows above. Return exactly 1 verdicts' "$NOTES_FIXTURE/prompt.2" || fail "$(cat "$NOTES_FIXTURE/prompt.2")"
  run grep -c '"key":"a"' "$NOTES_FIXTURE/prompt.2"
  assert_output 0
  # no error line; each verdict names the call that made it, and both rows are judged
  assert_equal "$(jq -r 'select(.verdict == "error")' "$FLEET_DISPATCH_DIR/verdicts.jsonl")" ''
  assert_equal "$(jq -r 'select(.key == "b") | .judge_call' "$FLEET_DISPATCH_DIR/verdicts.jsonl")" "$(sed -n 2p "$NOTES_FIXTURE/call.id")"
  assert_equal "$(judged_keys | cut -f3 | sort | paste -sd' ')" 'a b'
}

@test "judge: a row the retry leaves out too is an error verdict; a retry that fails names why, one stopped at its budget leaves none (negative control)" {
  stub judge-stub 'n=$(( $(cat "$NOTES_FIXTURE/n" 2>/dev/null || echo 0) + 1 )); echo "$n" > "$NOTES_FIXTURE/n"
    [ "$n" = 1 ] || [ -z "${RETRY_EXIT:-}" ] || { echo "rate limited" >&2; exit "$RETRY_EXIT"; }
    echo "{\"verdicts\":[{\"project\":\"game\",\"lane\":\"human\",\"key\":\"a\",\"verdict\":\"skip\",\"rule\":\"unclear\",\"reason\":\"x\"}]}"'
  c() { jq -cn --arg k "$1" '{project: "game", stage: "beta", lane: "human", key: $k, text: "- [ ] \($k)", tier: 1, line: $k}'; }
  e() { jq -r 'select(.verdict == "error") | "\(.key) \(.reason)"' "$FLEET_DISPATCH_DIR/verdicts.jsonl"; }
  run judge "$(c a; c b)"
  assert_success
  assert_equal "$(cat "$NOTES_FIXTURE/n")" 2
  assert_equal "$(e)" 'b neither the reply nor its retry had a verdict for this row'
  assert_equal "$(judged_keys | cut -f3 | paste -sd' ')" 'a'
  # the retry call fails: b's error says so
  rm -f "$NOTES_FIXTURE/n" "$FLEET_DISPATCH_DIR/verdicts.jsonl"
  RETRY_EXIT=7 run judge "$(c a; c b)"
  assert_success
  assert_equal "$(e)" 'b the reply had no verdict for this row, and the retry call failed (exit 7): rate limited '
  # the retry stops at its budget: no verdict on b at all, so the next pass judges it, and the
  # pass gets the budget code (settle names the stop) while a's verdict stands
  rm -f "$NOTES_FIXTURE/n" "$FLEET_DISPATCH_DIR/verdicts.jsonl"
  RETRY_EXIT=75 run judge "$(c a; c b)"
  assert_equal "$status" 75
  assert_output --partial 'the retry for 1 left-out row(s) stopped at its budget'
  assert_equal "$(e)" ''
  assert_equal "$(jq -r .key "$FLEET_DISPATCH_DIR/verdicts.jsonl")" 'a'
}

@test "judge: the prompt numbers the rows and asks for exactly that many verdicts" {
  stub judge-stub 'printf "%s" "$2" > "$NOTES_FIXTURE/prompt"; echo "{\"verdicts\":[]}"'
  c() { jq -cn --arg k "$1" '{project: "game", stage: "beta", lane: "human", key: $k, text: "- [ ] \($k)", tier: 1, line: $k}'; }
  run judge "$(c a; c b; c c)"   # an empty reply fails the pass; only the prompt matters here
  run grep -c '^[0-9]*\. {"project":"game"' "$NOTES_FIXTURE/prompt"
  assert_output 3
  grep -q '^3\. {"project":"game","stage":"beta","lane":"human","key":"c"' "$NOTES_FIXTURE/prompt" || fail "$(cat "$NOTES_FIXTURE/prompt")"
  grep -qF 'There are 3 rows above. Return exactly 3 verdicts' "$NOTES_FIXTURE/prompt" || fail "$(cat "$NOTES_FIXTURE/prompt")"
}

@test "judge: the prompt lists each capabilities.md key with its act, so a key means that act (ar-7495)" {
  stub judge-stub 'printf "%s" "$2" > "$NOTES_FIXTURE/prompt"; echo "{\"verdicts\":[]}"'
  printf '%s\n' '## The human'"'"'s' '| Key | Action | Why |' '|---|---|---|' '| `store-credential` | make a store upload key | store-console |' '## Other' '| `not-a-key` | x | y |' > "$SANDBOX/caps.md"
  DISPATCH_CAPABILITIES_DOC="$SANDBOX/caps.md"
  c() { jq -cn --arg k "$1" '{project: "game", stage: "beta", lane: "agent", key: $k, text: "- [ ] \($k)", tier: 1, line: $k}'; }
  run judge "$(c a)"
  grep -qxF '## Human-only acts (capabilities.md)' "$NOTES_FIXTURE/prompt" || fail "$(cat "$NOTES_FIXTURE/prompt")"
  grep -qxF -- '- store-credential: make a store upload key' "$NOTES_FIXTURE/prompt" || fail "$(cat "$NOTES_FIXTURE/prompt")"
  run grep -c 'not-a-key' "$NOTES_FIXTURE/prompt"
  assert_output 0
  # the block ends before a blank line, so ## Answer stays its own section
  run grep -B1 -xF '## Answer' "$NOTES_FIXTURE/prompt"
  assert_output $'\n## Answer'
  # NEGATIVE CONTROL: with no readable doc the prompt carries no acts block, and the rows still go
  DISPATCH_CAPABILITIES_DOC="$SANDBOX/missing.md"
  run judge "$(c a)"
  run grep -c 'Human-only acts' "$NOTES_FIXTURE/prompt"
  assert_output 0
  grep -qF 'There are 1 rows above.' "$NOTES_FIXTURE/prompt" || fail "$(cat "$NOTES_FIXTURE/prompt")"
}

@test "judge: each row is shown the queue items near it, so a row with an open twin or an earlier fix is judged with them (ar-8733)" {
  stub judge-stub 'printf "%s" "$2" > "$NOTES_FIXTURE/prompt"; echo "{\"verdicts\":[]}"'
  agent-queue add --project game --slug twin-open "fix(game): the menu crashes on resume" >/dev/null
  agent-queue add --project game --slug fix-landed "fix(game): menu crashes on resume from sleep" >/dev/null
  agent-queue set fix-landed pr=o/game#5 merged=0123abcd >/dev/null
  agent-queue move fix-landed done --status ok >/dev/null
  # a landed item with no PR is left out: agent-queue drop can cite only a live item or a PR
  agent-queue add --project game --slug done-no-pr "fix(game): the menu crashes on resume early" >/dev/null
  agent-queue move done-no-pr done --status ok >/dev/null
  agent-queue add --project game --slug fix-dropped "fix(game): the menu crashes on resume again" >/dev/null
  agent-queue move fix-dropped done --status cancelled >/dev/null
  agent-queue add --project app --slug app-twin "fix(app): the menu crashes on resume" >/dev/null
  agent-queue add --project game --slug other-work "feat(game): leaderboard sounds" >/dev/null
  agent-queue add --project game --slug gm-7 "fix(game): the menu crashes on resume" >/dev/null
  r() { jq -cn --arg k "$1" --arg t "$2" '{project: "game", stage: "beta", lane: "agent", key: $k, text: "- [ ] \($t) #size/s <!-- id:\($k) -->", tier: 1, line: $k}'; }
  # what the real `notes row parse` answers for each text the judge sends it: the title, with no type, area or tag
  p() { printf '%s\t%s\t%s\t%s\t1\n' "$1" "$2" "$3" "$4" >> "$NOTES_FIXTURE/row.parse"; }
  p '- [ ] fix(game): the menu crashes on resume #size/s <!-- id:gm-7 -->' fix game 'the menu crashes on resume'
  p '- [ ] chore(docs): tidy the glossary #size/s <!-- id:gm-8 -->' chore docs 'tidy the glossary'
  p 'fix(game): the menu crashes on resume' fix game 'the menu crashes on resume'
  p 'fix(game): menu crashes on resume from sleep' fix game 'menu crashes on resume from sleep'
  p 'fix(game): the menu crashes on resume early' fix game 'the menu crashes on resume early'
  p 'fix(game): the menu crashes on resume again' fix game 'the menu crashes on resume again'
  p 'feat(game): leaderboard sounds' feat game 'leaderboard sounds'
  run judge "$(r gm-7 'fix(game): the menu crashes on resume'; r gm-8 'chore(docs): tidy the glossary')"
  grep -qxF '## Queue items near each row (queued, running, waiting, in review, or landed in the last 14 days)' "$NOTES_FIXTURE/prompt" || fail "$(cat "$NOTES_FIXTURE/prompt")"
  run sed -n '/^## Queue items near each row/,/^## Answer/p' "$NOTES_FIXTURE/prompt"
  assert_output $'## Queue items near each row (queued, running, waiting, in review, or landed in the last 14 days)\n\nRow 1:\n- twin-open (queued): the menu crashes on resume\n- fix-landed (landed, o/game#5): menu crashes on resume from sleep\n\n## Answer'
  # NEGATIVE CONTROL: with DISPATCH_TWIN_TOP 0 no row is shown the queue, and the rows still go
  DISPATCH_TWIN_TOP=0 run judge "$(r gm-7 'fix(game): the menu crashes on resume')"
  run grep -c 'Queue items near' "$NOTES_FIXTURE/prompt"
  assert_output 0
  grep -qF 'There are 1 rows above.' "$NOTES_FIXTURE/prompt" || fail "$(cat "$NOTES_FIXTURE/prompt")"
}

@test "judge: the call's schema holds the reply to exactly as many verdicts as rows (ucp-469)" {
  DISPATCH_SCHEMA="$REPO_ROOT/.config/fleet-dispatch/verdicts.schema.json"
  stub judge-stub '[ "$1" = --schema ] && cp "$2" "$NOTES_FIXTURE/schema.json"; echo "{\"verdicts\":[]}"'
  c() { jq -cn --arg k "$1" '{project: "game", stage: "beta", lane: "human", key: $k, text: "- [ ] \($k)", tier: 1, line: $k}'; }
  run judge "$(c a; c b; c c)"
  assert_equal "$(jq -c '.properties.verdicts | [.minItems, .maxItems]' "$NOTES_FIXTURE/schema.json")" '[3,3]'
  # the rule is one of the policy's ids, so "(stage-scope)" with the policy's parentheses cannot be answered
  assert_equal "$(jq -c '.properties.verdicts.items.properties.rule.enum' "$NOTES_FIXTURE/schema.json")" \
    '["fits","unclear"]'
  # the rest is the conf's schema, unchanged
  assert_equal "$(jq -S 'del(.properties.verdicts.minItems, .properties.verdicts.maxItems, .properties.verdicts.items.properties.rule.enum, .properties.verdicts.items.properties.capability.enum)' "$NOTES_FIXTURE/schema.json")" \
    "$(jq -S . "$DISPATCH_SCHEMA")"
  # negative control: a schema that cannot be read makes no call and no verdict, so the rows are judged again
  rm -f "$NOTES_FIXTURE/schema.json" "$FLEET_DISPATCH_DIR/verdicts.jsonl"; DISPATCH_SCHEMA="$SANDBOX/missing.json"
  run judge "$(c a)"
  assert_failure
  assert_output --partial 'no readable schema'
  assert [ ! -e "$NOTES_FIXTURE/schema.json" ]
  assert [ ! -s "$FLEET_DISPATCH_DIR/verdicts.jsonl" ]
  # and so does one whose verdicts are not where the reply puts them
  echo '{"type":"object","properties":{"rows":{"type":"array"}}}' > "$SANDBOX/moved.json"; DISPATCH_SCHEMA="$SANDBOX/moved.json"
  run judge "$(c a)"
  assert_failure
  assert [ ! -e "$NOTES_FIXTURE/schema.json" ]
}

@test "judge: a failed call is an error verdict for every row, with its reason, and the rows are judged again" {
  stub judge-stub 'echo "rate limited" >&2; exit 7'
  run judge '{"project":"game","stage":"beta","lane":"human","key":"a","text":"- [ ] a","tier":1,"line":"a"}'
  assert_failure
  assert_output --partial 'judge call failed'
  assert_equal "$(jq -r '"\(.verdict) \(.reason)"' "$FLEET_DISPATCH_DIR/verdicts.jsonl")" 'error call failed (exit 7): rate limited '
  assert_equal "$(judged_keys)" ''
  # negative control: a reply that is not the schema object is an error verdict too, never silence
  rm -f "$FLEET_DISPATCH_DIR/verdicts.jsonl"
  stub judge-stub 'echo "UserPromptSubmit operation blocked by hook"'
  run judge '{"project":"game","stage":"beta","lane":"human","key":"a","text":"- [ ] a","tier":1,"line":"a"}'
  assert_failure
  assert_equal "$(jq -r '"\(.verdict) \(.reason)"' "$FLEET_DISPATCH_DIR/verdicts.jsonl")" 'error the reply had no verdicts'
}

@test "judge runs the model call outside the caller's directory and cleans up after it" {
  stub judge-stub 'pwd > "$NOTES_FIXTURE/judge.cwd"; cat "$NOTES_FIXTURE/judge.out" 2>/dev/null'
  echo 'not the schema object' > "$NOTES_FIXTURE/judge.out"
  run judge '{"project":"game","stage":"beta","lane":"human","key":"fix crash","text":"- [ ] fix crash","prio":2}'
  cwd=$(cat "$NOTES_FIXTURE/judge.cwd")
  [ "$cwd" != "$PWD" ]
  [ ! -e "$cwd" ]
}

@test "judge sends rows in rank order when the batch is capped: prod before alpha at one feed rank, a sooner alpha first" {
  stub judge-stub 'printf "%s" "$2" > "$NOTES_FIXTURE/prompt"
    printf "%s\n" "{\"verdicts\":[{\"project\":\"p\",\"lane\":\"human\",\"key\":\"p1\",\"verdict\":\"skip\",\"rule\":\"unclear\"}]}"'
  DISPATCH_JUDGE_MAX=1 run judge '{"project":"a","stage":"alpha","lane":"human","key":"a1","text":"- [ ] a1","frank":21000000}
{"project":"p","stage":"prod","lane":"human","key":"p1","text":"- [ ] p1","frank":21000000}'
  assert_success
  run grep -c '"project":"p"' "$NOTES_FIXTURE/prompt"
  assert_output 1
  run grep -c '"project":"a"' "$NOTES_FIXTURE/prompt"
  assert_output 0
  # The same cap picks the picks order, not a second one: the feed rank comes before stage.
  DISPATCH_JUDGE_MAX=1 run judge '{"project":"a","stage":"alpha","lane":"human","key":"a1","text":"- [ ] a1","frank":19000000}
{"project":"p","stage":"prod","lane":"human","key":"p1","text":"- [ ] p1","frank":21000000}'
  run grep -c '"project":"a"' "$NOTES_FIXTURE/prompt"
  assert_output 1
}

@test "end-reasons.sh: the ends that say nothing about the model, one list for every reader" {
  . "$REPO_ROOT/.local/lib/end-reasons.sh"
  unrated_end limit || fail "limit is unrated"
  unrated_end handoff || fail "a handoff (agent-queue handoff) is unrated"
  ! unrated_end timeout || fail "a timeout rates the model"   # negative control
  ! unrated_end "" || fail "no end is not unrated"
  unrated_end landed_by_other || fail "a phase other work landed (settle_landed) is unrated"
  assert_equal "$(unrated_json)" '["refused","limit","provider","cut","handoff","landed_by_other"]'
}

@test "judged_keys: a failure expires the row's verdicts; DISPATCH_FIX_TRIES since its last cleared hold it" {
  mkdir -p "$FLEET_DISPATCH_DIR"
  v() { jq -cn --arg k "$1" --arg v "$2" '{project: "game", lane: "human", key: $k, verdict: $v, reason: "t", at: "2026-11-10T00:00:00Z"}' >> "$FLEET_DISPATCH_DIR/verdicts.jsonl"; }
  verdict game human a dispatch; v a failed   # one failure: no hold, and the dispatch before it is gone
  verdict game human b dispatch; v b failed; verdict game human b dispatch   # judged again after it: that verdict stands
  v c failed; v c failed                       # at the limit: held
  v d failed; v d failed; v d cleared          # the ask's cleared starts the count again
  v e failed; v e failed; v e cleared; v e failed; v e failed   # and two more failures hold again
  echo '{"project": "game", "lane": "hu' >> "$FLEET_DISPATCH_DIR/verdicts.jsonl"   # a torn append
  v f failed; v f failed                       # a line after it is still read
  assert_equal "$(judged_keys | cut -f3,4 | paste -sd' ')" "$(printf 'b\t%s c\t* e\t* f\t*' "$(line_of game human b)")"
  # latest_verdicts agrees: a held row reads failed, an expired one reads nothing, a re-judged one its new verdict
  assert_equal "$(latest_verdicts | jq -r '"\(.key)=\(.verdict)"' | paste -sd' ')" 'b=dispatch c=failed e=failed f=failed'
  # DISPATCH_FIX_TRIES=1 is the old rule: one failure holds
  DISPATCH_FIX_TRIES=1
  assert_equal "$(judged_keys | awk -F'\t' '$4 == "*" { print $3 }' | paste -sd' ')" 'a b c e f'
}

@test "run claims a row at the top of a board too big for one pipe buffer" {
  game_ready
  # A real board: grep -q stops at the first line while notes is still writing the rest.
  awk 'BEGIN { for (i = 1; i <= 4000; i++) printf "filler row %d\t- [ ] filler row %d padded to make the board larger\n", i, i }' \
    >> "$NOTES_FIXTURE/rows.game.human"
  run promote "$(jq -cn --arg t "- [ ] fix crash on load #high $T" '{profile: "bnb", project: "game", lane: "human",
    key: "fix crash on load", text: $t, area: "load"}')" "" "fix crash on load"
  assert_success
  assert_output --partial 'queued game: gm-1'
}

# 2026-11-23 (ar-5954): a returned row gained #at/2026-12-02/0900 after the pass read its gates, and the fill
# started it anyway: promote ignored every gate tag GATE_ST did not know, so the item had no at: hold.
@test "promote: a gate the row gained after the pass read its gates is read now, and the row waits on it (ar-5954)" {
  project game beta "$SANDBOX/repos/game"
  row game agent ga-1 "- [ ] fix(game): returned row $T <!-- id:ga-1 -->"
  GATES_LOADED=''; load_gates   # the pass's one read: the row has no gate yet
  : > "$NOTES_FIXTURE/rows.game.agent"
  row game agent ga-1 "- [ ] fix(game): returned row $T #at/2099-01-01/0000 <!-- id:ga-1 -->"
  run promote "$(jq -cn '{profile: "bnb", project: "game", lane: "agent", key: "ga-1"}')" "" task
  assert_failure
  assert_output --partial 'skip game: ga-1 waits on at 2099-01-01T00:00'
  [ -z "$(qitem queued ga-1)" ] || fail "the gated row was queued"
  assert_equal "$(cut -f2 "$NOTES_FIXTURE/rows.game.agent")" "- [ ] fix(game): returned row $T #at/2099-01-01/0000 <!-- id:ga-1 -->"
}

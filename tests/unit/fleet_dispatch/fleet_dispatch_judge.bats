#!/usr/bin/env bats
# fleet-dispatch, how the judge rules on rows, and fill and promote queueing what it passes.
# One of the tests/unit/fleet_dispatch/*.bats files, split so CI shards can spread them (ar-6688);
# the fixtures and setup they share are in main.bash beside it.

load 'main'

@test "judge schema requires an area and the verdict keeps it" {
  stub judge-stub 'printf "%s\n" "{\"verdicts\":[{\"project\":\"p\",\"owner\":\"agent\",\"key\":\"k\",\"verdict\":\"skip\",\"rule\":\"unclear\",\"area\":\"wilds\"}]}"'
  run judge '{"project":"p","stage":"beta","owner":"agent","key":"k","text":"- [ ] k","prio":2}'
  assert_success
  assert_equal "$(jq -r .area "$FLEET_DISPATCH_DIR/verdicts.jsonl")" wilds
  jq -e '.properties.verdicts.items.required | index("area")' "$BATS_TEST_DIRNAME/../../../.config/fleet-dispatch/verdicts.schema.json" >/dev/null ||
    fail "the schema does not ask for an area"
}

@test "picks: a verdict that judged the row a higher tier than its tag, or gave no tier, does not launch" {
  c() { jq -cn --arg p "$1" --arg k "$2" '{profile: "bnb", project: $p, stage: "beta", owner: "human", key: $k, prio: 1, tier: 1, line: ""}'; }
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
  run picks '{"project":"game","stage":"beta","owner":"human","key":"k","prio":1,"tier":1,"line":""}' 1
  assert_equal "$(jq -r .key <<<"$output")" k
  printf '%s\n' 'policy' '- (other) another rule' > "$DISPATCH_POLICY"
  run picks '{"project":"game","stage":"beta","owner":"human","key":"k","prio":1,"tier":1,"line":""}' 1
  assert_output ''
}

@test "picks: no room means no picks" {
  verdict game human k dispatch
  run picks '{"project":"game","stage":"beta","owner":"human","key":"k","prio":1}' 0
  assert_output ''
}

@test "judge keeps well-formed verdicts from the reply object and drops the rest" {
  cat > "$NOTES_FIXTURE/judge.out" <<'EOF'
{"verdicts":[{"project":"game","owner":"human","key":"fix crash","tier":1,"size":"S","clear":true,"agent_only":true,"verdict":"dispatch","rule":"fits","reason":"small bug"},{"project":"game","owner":"human","key":"other","verdict":"maybe"}]}
EOF
  run judge '{"project":"game","stage":"beta","owner":"human","key":"fix crash","text":"- [ ] fix crash","tier":1,"line":"abc"}'
  assert_success
  assert_equal "$(wc -l < "$FLEET_DISPATCH_DIR/verdicts.jsonl")" 1
  assert_equal "$(jq -r '"\(.verdict) \(.tier) \(.line) \(.policy == "'"$(policy_sig)"'")"' "$FLEET_DISPATCH_DIR/verdicts.jsonl")" 'dispatch 1 abc true'
}

@test "judge: the old marker-wrapped reply yields no verdicts" {
  printf '%s\n' DISPATCH-VERDICTS-START '{"project":"game","owner":"human","key":"a","verdict":"dispatch","rule":"fits"}' DISPATCH-VERDICTS-END > "$NOTES_FIXTURE/judge.out"
  run judge '{"project":"game","stage":"beta","owner":"human","key":"a","text":"- [ ] a","tier":1,"line":"a"}'
  assert_failure
  assert_equal "$(jq -r '"\(.verdict) \(.reason)"' "$FLEET_DISPATCH_DIR/verdicts.jsonl")" 'error the reply had no verdicts'
}

@test "judge fails loudly when the model returns no verdicts at all" {
  echo 'UserPromptSubmit operation blocked by hook' > "$NOTES_FIXTURE/judge.out"
  run judge '{"project":"game","stage":"beta","owner":"human","key":"fix crash","text":"- [ ] fix crash","prio":2}'
  assert_failure
  assert_output --partial 'no verdicts for 1 row(s)'
}

@test "judge: each verdict names its policy rule and the call it came from" {
  stub judge-stub 'echo "$AGENTCTL_CALL_ID" >> "$NOTES_FIXTURE/call.id"; cat "$NOTES_FIXTURE/judge.out"'
  cat > "$NOTES_FIXTURE/judge.out" <<'EOF'
{"verdicts":[{"project":"game","owner":"human","key":"a","tier":1,"size":"S","clear":true,"agent_only":true,"verdict":"dispatch","rule":"fits","reason":"small"},{"project":"game","owner":"human","key":"b","verdict":"skip","rule":"vibes","reason":"x"},{"project":"game","owner":"human","key":"c","verdict":"skip","reason":"no rule"}]}
EOF
  c() { jq -cn --arg k "$1" '{project: "game", stage: "beta", owner: "human", key: $k, text: "- [ ] \($k)", tier: 1, line: $k}'; }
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
  r() { jq -cn --arg k "$1" '{verdicts: [{project: "game", owner: "human", key: $k, tier: 1, size: "S", clear: true, agent_only: true, verdict: "dispatch", rule: "fits", reason: "small"}]}'; }
  r a > "$NOTES_FIXTURE/judge.out.1"; r b > "$NOTES_FIXTURE/judge.out.2"
  c() { jq -cn --arg k "$1" '{project: "game", stage: "beta", owner: "human", key: $k, text: "- [ ] \($k)", tier: 1, line: $k}'; }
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
    echo "{\"verdicts\":[{\"project\":\"game\",\"owner\":\"human\",\"key\":\"a\",\"verdict\":\"skip\",\"rule\":\"unclear\",\"reason\":\"x\"}]}"'
  c() { jq -cn --arg k "$1" '{project: "game", stage: "beta", owner: "human", key: $k, text: "- [ ] \($k)", tier: 1, line: $k}'; }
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
  c() { jq -cn --arg k "$1" '{project: "game", stage: "beta", owner: "human", key: $k, text: "- [ ] \($k)", tier: 1, line: $k}'; }
  run judge "$(c a; c b; c c)"   # an empty reply fails the pass; only the prompt matters here
  run grep -c '^[0-9]*\. {"project":"game"' "$NOTES_FIXTURE/prompt"
  assert_output 3
  grep -q '^3\. {"project":"game","stage":"beta","owner":"human","key":"c"' "$NOTES_FIXTURE/prompt" || fail "$(cat "$NOTES_FIXTURE/prompt")"
  grep -qF 'There are 3 rows above. Return exactly 3 verdicts' "$NOTES_FIXTURE/prompt" || fail "$(cat "$NOTES_FIXTURE/prompt")"
}

@test "judge: the prompt lists each capabilities.md key with its act, so a key means that act (ar-7495)" {
  stub judge-stub 'printf "%s" "$2" > "$NOTES_FIXTURE/prompt"; echo "{\"verdicts\":[]}"'
  printf '%s\n' '## The human'"'"'s' '| Key | Action | Why |' '|---|---|---|' '| `store-credential` | make a store upload key | store-console |' '## Other' '| `not-a-key` | x | y |' > "$SANDBOX/caps.md"
  DISPATCH_CAPABILITIES_DOC="$SANDBOX/caps.md"
  c() { jq -cn --arg k "$1" '{project: "game", stage: "beta", owner: "agent", key: $k, text: "- [ ] \($k)", tier: 1, line: $k}'; }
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
  r() { jq -cn --arg k "$1" --arg t "$2" '{project: "game", stage: "beta", owner: "agent", key: $k, text: "- [ ] \($t) #size/s <!-- id:\($k) -->", tier: 1, line: $k}'; }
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
  grep -qxF '## Queue items near each row (queued, running, in review, or landed in the last 14 days)' "$NOTES_FIXTURE/prompt" || fail "$(cat "$NOTES_FIXTURE/prompt")"
  run sed -n '/^## Queue items near each row/,/^## Answer/p' "$NOTES_FIXTURE/prompt"
  assert_output $'## Queue items near each row (queued, running, in review, or landed in the last 14 days)\n\nRow 1:\n- twin-open (queued): the menu crashes on resume\n- fix-landed (landed, o/game#5): menu crashes on resume from sleep\n\n## Answer'
  # NEGATIVE CONTROL: with DISPATCH_TWIN_TOP 0 no row is shown the queue, and the rows still go
  DISPATCH_TWIN_TOP=0 run judge "$(r gm-7 'fix(game): the menu crashes on resume')"
  run grep -c 'Queue items near' "$NOTES_FIXTURE/prompt"
  assert_output 0
  grep -qF 'There are 1 rows above.' "$NOTES_FIXTURE/prompt" || fail "$(cat "$NOTES_FIXTURE/prompt")"
}

@test "judge: queue titles past the 128 KB argument limit still show the row its twin, and log nothing (ar-9637)" {
  stub judge-stub 'printf "%s" "$2" > "$NOTES_FIXTURE/prompt"; echo "{\"verdicts\":[]}"'
  agent-queue add --project game --slug twin-open "fix(game): the menu crashes on resume" >/dev/null
  # two titles of 70 KB: jq --arg took every title as one argument, past MAX_ARG_STRLEN (128 KB)
  local long; long=$(printf 'x%.0s' $(seq 1 70000))
  agent-queue add --project game --slug long-a "feat(game): $long" >/dev/null
  agent-queue add --project game --slug long-b "feat(game): $long" >/dev/null
  r() { jq -cn --arg k "$1" --arg t "$2" '{project: "game", stage: "beta", owner: "agent", key: $k, text: "- [ ] \($t) #size/s <!-- id:\($k) -->", tier: 1, line: $k}'; }
  run judge "$(r gm-7 'fix(game): the menu crashes on resume')"
  refute_output --partial 'Argument list too long'
  refute_output --partial 'could not match the rows to the queue'
  run sed -n '/^## Queue items near each row/,/^## Answer/p' "$NOTES_FIXTURE/prompt"
  assert_output $'## Queue items near each row (queued, running, in review, or landed in the last 14 days)\n\nRow 1:\n- twin-open (queued): the menu crashes on resume\n\n## Answer'
}

@test "judge: the call's schema holds the reply to exactly as many verdicts as rows (ucp-469)" {
  DISPATCH_SCHEMA="$REPO_ROOT/.config/fleet-dispatch/verdicts.schema.json"
  stub judge-stub '[ "$1" = --schema ] && cp "$2" "$NOTES_FIXTURE/schema.json"; echo "{\"verdicts\":[]}"'
  c() { jq -cn --arg k "$1" '{project: "game", stage: "beta", owner: "human", key: $k, text: "- [ ] \($k)", tier: 1, line: $k}'; }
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
  run judge '{"project":"game","stage":"beta","owner":"human","key":"a","text":"- [ ] a","tier":1,"line":"a"}'
  assert_failure
  assert_output --partial 'judge call failed'
  assert_equal "$(jq -r '"\(.verdict) \(.reason)"' "$FLEET_DISPATCH_DIR/verdicts.jsonl")" 'error call failed (exit 7): rate limited '
  assert_equal "$(judged_keys)" ''
  # negative control: a reply that is not the schema object is an error verdict too, never silence
  rm -f "$FLEET_DISPATCH_DIR/verdicts.jsonl"
  stub judge-stub 'echo "UserPromptSubmit operation blocked by hook"'
  run judge '{"project":"game","stage":"beta","owner":"human","key":"a","text":"- [ ] a","tier":1,"line":"a"}'
  assert_failure
  assert_equal "$(jq -r '"\(.verdict) \(.reason)"' "$FLEET_DISPATCH_DIR/verdicts.jsonl")" 'error the reply had no verdicts'
}

@test "judge runs the model call outside the caller's directory and cleans up after it" {
  stub judge-stub 'pwd > "$NOTES_FIXTURE/judge.cwd"; cat "$NOTES_FIXTURE/judge.out" 2>/dev/null'
  echo 'not the schema object' > "$NOTES_FIXTURE/judge.out"
  run judge '{"project":"game","stage":"beta","owner":"human","key":"fix crash","text":"- [ ] fix crash","prio":2}'
  cwd=$(cat "$NOTES_FIXTURE/judge.cwd")
  [ "$cwd" != "$PWD" ]
  [ ! -e "$cwd" ]
}

@test "judge sends rows in rank order: prod before alpha at one feed rank, a sooner alpha first" {
  # the first call's prompt: the rows it leaves out are asked for again in a second one
  stub judge-stub '[ -e "$NOTES_FIXTURE/prompt" ] || printf "%s" "$2" > "$NOTES_FIXTURE/prompt"
    printf "%s\n" "{\"verdicts\":[{\"project\":\"p\",\"owner\":\"human\",\"key\":\"p1\",\"verdict\":\"skip\",\"rule\":\"unclear\"}]}"'
  asked() { grep -o '"key":"[a-z0-9]*"' "$NOTES_FIXTURE/prompt" | cut -d'"' -f4 | paste -sd, -; }
  run judge '{"project":"a","stage":"alpha","owner":"human","key":"a1","text":"- [ ] a1","frank":21000000}
{"project":"p","stage":"prod","owner":"human","key":"p1","text":"- [ ] p1","frank":21000000}'
  assert_success
  assert_equal "$(asked)" 'p1,a1'
  # The picks order, not a second one: the feed rank comes before stage.
  rm "$NOTES_FIXTURE/prompt"
  run judge '{"project":"a","stage":"alpha","owner":"human","key":"a1","text":"- [ ] a1","frank":19000000}
{"project":"p","stage":"prod","owner":"human","key":"p1","text":"- [ ] p1","frank":21000000}'
  assert_equal "$(asked)" 'a1,p1'
}

judge_n() {
  judge "$(seq "$1" | jq -c '{project: "p", stage: "beta", owner: "human", key: "k\(.)", text: "- [ ] k\(.)", prio: 2, line: "k\(.)"}')"
}

@test "judge: 60 waiting rows all get a verdict in one pass, 40 a call; a failed call fails its own rows alone; a budget stop leaves the rest unmarked" {
  stub judge-stub 'keys=$(grep -oE "\"key\":\"k[0-9]+\"" <<<"$2" | cut -d"\"" -f4 | sort -u)
    wc -l <<<"$keys" >> "$NOTES_FIXTURE/judge.calls"
    [ "$(wc -l < "$NOTES_FIXTURE/judge.calls")" != "${FAIL_CALL:-0}" ] || exit "${FAIL_RC:-7}"
    jq -Rnc "{verdicts: [inputs | {project: \"p\", owner: \"human\", key: ., verdict: \"skip\", rule: \"unclear\", reason: \"r\"}]}" <<<"$keys"'
  run judge_n 60
  assert_success
  assert_equal "$(paste -sd, "$NOTES_FIXTURE/judge.calls")" 40,20
  assert_equal "$(jq -r .verdict "$FLEET_DISPATCH_DIR/verdicts.jsonl" | sort | uniq -c | xargs)" '60 skip'
  rm "$NOTES_FIXTURE/judge.calls" "$FLEET_DISPATCH_DIR/verdicts.jsonl"
  FAIL_CALL=1 run judge_n 60
  assert_failure 1
  assert_equal "$(jq -r .verdict "$FLEET_DISPATCH_DIR/verdicts.jsonl" | sort | uniq -c | xargs)" '40 error 20 skip'
  rm "$NOTES_FIXTURE/judge.calls" "$FLEET_DISPATCH_DIR/verdicts.jsonl"
  FAIL_CALL=1 FAIL_RC=75 run judge_n 60
  assert_failure 75
  assert_equal "$(wc -l < "$NOTES_FIXTURE/judge.calls")" 1
  [ ! -s "$FLEET_DISPATCH_DIR/verdicts.jsonl" ] || fail "a budget stop marked rows"
}

@test "judge: two failed calls in a row end the calls, and the rows not asked keep no error line" {
  stub judge-stub 'echo call >> "$NOTES_FIXTURE/judge.calls"; exit 7'
  run judge_n 200
  assert_failure 1
  assert_equal "$(wc -l < "$NOTES_FIXTURE/judge.calls")" 2
  assert_equal "$(jq -r .verdict "$FLEET_DISPATCH_DIR/verdicts.jsonl" | sort | uniq -c | xargs)" '80 error'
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
  v() { jq -cn --arg k "$1" --arg v "$2" '{project: "game", owner: "human", key: $k, verdict: $v, reason: "t", at: "2026-11-10T00:00:00Z"}' >> "$FLEET_DISPATCH_DIR/verdicts.jsonl"; }
  verdict game human a dispatch; v a failed   # one failure: no hold, and the dispatch before it is gone
  verdict game human b dispatch; v b failed; verdict game human b dispatch   # judged again after it: that verdict stands
  v c failed; v c failed                       # at the limit: held
  v d failed; v d failed; v d cleared          # the ask's cleared starts the count again
  v e failed; v e failed; v e cleared; v e failed; v e failed   # and two more failures hold again
  echo '{"project": "game", "owner": "hu' >> "$FLEET_DISPATCH_DIR/verdicts.jsonl"   # a torn append
  v f failed; v f failed                       # a line after it is still read
  assert_equal "$(judged_keys | cut -f3,4 | paste -sd' ')" "$(printf 'b\t%s c\t* e\t* f\t*' "$(line_of game human b)")"
  # latest_verdicts agrees: a held row reads failed, an expired one reads nothing, a re-judged one its new verdict
  assert_equal "$(latest_verdicts | jq -r '"\(.key)=\(.verdict)"' | paste -sd' ')" 'b=dispatch c=failed e=failed f=failed'
  # DISPATCH_FIX_TRIES=1 is the old rule: one failure holds
  DISPATCH_FIX_TRIES=1
  assert_equal "$(judged_keys | awk -F'\t' '$4 == "*" { print $3 }' | paste -sd' ')" 'a b c e f'
}

@test "judged_keys reads the verdict picks reads: a row edited back to an older judged text is judged again (ucp-4659)" {
  project game beta "$SANDBOX/repos/game"
  row game agent ga-1 "- [ ] row ga-1 first text $T <!-- id:ga-1 -->"
  verdict game agent ga-1 dispatch
  local a; a=$(line_of game agent ga-1)
  : > "$NOTES_FIXTURE/rows.game.agent"
  row game agent ga-1 "- [ ] row ga-1 second text $T <!-- id:ga-1 -->"
  verdict game agent ga-1 dispatch
  local b; b=$(line_of game agent ga-1)
  [ "$a" != "$b" ] || fail "the two texts share a line sig"
  # 2026-12-18: the row went A -> B -> A; judged_keys read A's old verdict as judged while picks read B's
  assert_equal "$(judged_keys | cut -f3,4)" "$(printf 'ga-1\t%s' "$b")"
  assert_equal "$(latest_verdicts | jq -r .line)" "$b"
}

@test "run claims a row at the top of a board too big for one pipe buffer" {
  game_ready
  # A real board: grep -q stops at the first line while notes is still writing the rest.
  awk 'BEGIN { for (i = 1; i <= 4000; i++) printf "filler row %d\t- [ ] filler row %d padded to make the board larger\n", i, i }' \
    >> "$NOTES_FIXTURE/rows.game.human"
  run promote "$(jq -cn --arg t "- [ ] fix crash on load #high $T" '{profile: "bnb", project: "game", owner: "human",
    key: "fix crash on load", text: $t, area: "load"}')" "" "fix crash on load"
  assert_success
  assert_output --partial 'queued game: gm-1'
}

# 2026-11-23 (ar-5954): a returned row gained #at/2026-12-02/0900 after the pass read its gates, and the fill
# started it anyway: promote ignored every gate tag the pass had not read, so the item had no at: hold.
@test "promote: a gate the row gained after the pass read its gates is read now, and the row waits on it (ar-5954)" {
  project game beta "$SANDBOX/repos/game"
  row game agent ga-1 "- [ ] fix(game): returned row $T <!-- id:ga-1 -->"
  GATES_LOADED=''; load_gates   # the pass's one read: the row has no gate yet
  : > "$NOTES_FIXTURE/rows.game.agent"
  row game agent ga-1 "- [ ] fix(game): returned row $T #at/2099-01-01/0000 <!-- id:ga-1 -->"
  run promote "$(jq -cn '{profile: "bnb", project: "game", owner: "agent", key: "ga-1"}')" "" task
  assert_failure
  assert_output --partial 'skip game: ga-1 waits on at 2099-01-01T00:00'
  [ -z "$(qitem queued ga-1)" ] || fail "the gated row was queued"
  assert_equal "$(cut -f2 "$NOTES_FIXTURE/rows.game.agent")" "- [ ] fix(game): returned row $T #at/2099-01-01/0000 <!-- id:ga-1 -->"
}

@test "fill: a store that cannot be brought up to origin promotes no row and says so; a dry run still reads the board (ar-5954)" {
  game_ready
  stub store-sync 'exit 1'
  DRY=0 JUDGE_RC='' fill_day
  assert_equal "$FILLED" 0
  assert_equal "$FILL_HELD" 'this store could not be brought up to origin, so no row is promoted from a board that may be behind'
  grep -q 'fill held: this store could not be brought up to origin' "$FLEET_DISPATCH_JOURNAL" || fail "the hold is not in the journal"
  assert_equal "$(cut -f2 "$NOTES_FIXTURE/rows.game.human")" "- [ ] fix crash on load #high $T"
  FRESH_BOARD='' DRY=1 JUDGE_RC='' run fill_day
  assert_success
  assert_output --partial 'would queue: game'
}

@test "run: each real pass records whether its fill held on a board behind origin, and a fresh one ends the count (fill_held_record)" {
  game_ready
  stub store-sync 'exit 1'
  local i; for i in 1 2; do
    run "$REPO_ROOT/.local/bin/fleet-dispatch" run
    assert_equal "$(cut -d' ' -f1 "$FILL_HELD_REC")" "$i"
  done
  # NEGATIVE CONTROL: the store up to origin, and the count is 0.
  stub store-sync 'exit 0'
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  assert_equal "$(cut -d' ' -f1 "$FILL_HELD_REC")" 0
}

@test "fill: a board behind origin holds the fill whole, a #requested row included (ar-5954; the ask floor's exemption went with the floor, ar-11031)" {
  game_ready
  stub store-sync 'exit 1'
  DRY=0 JUDGE_RC='' fill_day
  [ -n "$FILL_HELD" ] || fail "a stale board did not hold the fill"
  assert_equal "$FILLED" 0
  # NEGATIVE CONTROL: the store up to origin, the same board promotes.
  stub store-sync 'exit 0'
  FRESH_BOARD=''   # the store check is read once a process
  DRY=0 JUDGE_RC='' fill_day
  assert_equal "$FILL_HELD" ''
  assert_equal "$FILLED" 1
}

@test "fill: a store brought up to origin reads each store by an origin fetch, never a full sync or a sync.log age, then promotes (ar-5954, ar-8263)" {
  game_ready
  stub store-sync 'echo "sync $*" >> "$NOTES_FIXTURE/calls.log"'
  stub store-sync-age 'echo "age $*" >> "$NOTES_FIXTURE/calls.log"'
  DRY=0 JUDGE_RC='' fill_day
  assert_equal "$FILLED" 1
  grep -qx 'sync fresh' "$NOTES_FIXTURE/calls.log" || fail "the agent store was not read by a fetch"
  grep -qx 'sync --store notes fresh' "$NOTES_FIXTURE/calls.log" || fail "the notes store was not read by a fetch"
  # Backup is the bulk timer's: no full sync (it pushes backup under the lock) and no age check on a log line.
  ! grep -qxE 'sync ?|sync --store notes|age .*' "$NOTES_FIXTURE/calls.log" || fail "the read waited on a full sync or a sync.log age: $(cat "$NOTES_FIXTURE/calls.log")"
}

@test "fill: the notes store not at origin holds the fill though the agent store is current (ar-8263)" {
  game_ready
  stub store-sync '[ "$1" != --store ]'   # the agent store reads current, the notes one does not
  DRY=0 JUDGE_RC='' fill_day
  assert_equal "$FILLED" 0
  assert_equal "$FILL_HELD" 'this store could not be brought up to origin, so no row is promoted from a board that may be behind'
}

@test "promote: a row an open sprint holds gets the sprint tag from any path, a queued sprint's row and a plain row do not" {
  project game beta "$SANDBOX/repos/game"
  row game human sp-1 '- [ ] in the sprint #urgent <!-- id:sp-1 -->'
  row game human sp-2 '- [ ] in a queued sprint #urgent <!-- id:sp-2 -->'
  row game human sp-3 '- [ ] plain #urgent <!-- id:sp-3 -->'
  jq -nc '[{project: "game", queued: false, tasks: [{id: "sp-1", state: "open"}]},
           {project: "game", queued: true, tasks: [{id: "sp-2", state: "open"}]}]' > "$NOTES_FIXTURE/board.sprints"
  local k
  for k in sp-1 sp-2 sp-3; do
    run promote "$(jq -cn --arg k "$k" '{profile: "bnb", project: "game", owner: "human", key: $k}')" "" task
    assert_success
  done
  grep -q '^tags:.*sprint' "$(qitem queued sp-1)" || fail "the sprint row has no sprint tag: $(cat "$(qitem queued sp-1)")"
  ! grep -q '^tags:.*sprint' "$(qitem queued sp-2)" || fail "a queued sprint's row got the tag"
  ! grep -q '^tags:.*sprint' "$(qitem queued sp-3)" || fail "a plain row got the tag"
}

@test "promote: the slug is the row's id, the from joins on it, and the priority is the row's" {
  project game beta "$SANDBOX/repos/game"
  row game human 'urgent one' '- [ ] urgent one #urgent <!-- id:gm-7 -->'
  row game human 'low one' '- [ ] low one #low <!-- id:gm-8 -->'
  row game human 'bare one' '- [ ] bare one <!-- id:gm-9 -->'
  row game human 'normal one' '- [ ] normal one #normal <!-- id:gm-10 -->'
  row game human 'high one' '- [ ] high one #high <!-- id:gm-11 -->'
  # A bare row is the row grammar's default, normal (priority.md), as is a #normal one.
  for k in 7:urgent 8:low 9:normal 10:normal 11:high; do
    run promote "$(jq -cn --arg k "gm-${k%:*}" '{profile: "bnb", project: "game", owner: "human", key: $k}')" "" task
    assert_success
    assert_output --partial "queued game: gm-${k%:*}"
    f=$(qitem queued "gm-${k%:*}")
    [ -n "$f" ] || fail "no item for gm-${k%:*}"
    assert_equal "$(qfield "$f" priority) $(qfield "$f" from)" "${k#*:} board:game:gm-${k%:*}"
  done
  # each queued human row handed to the agent (ptask owner), id kept (ar-7495)
  assert_equal "$(grep -c 'id:gm-' "$NOTES_FIXTURE/rows.game.agent")" 5
  assert_equal "$(grep -c 'id:gm-' "$NOTES_FIXTURE/rows.game.human")" 0
}

@test "promote: a row whose item already finished ok is never queued again; a human row goes back recorded failed" {
  project game beta "$SANDBOX/repos/game"
  for k in gm-7 gm-8; do
    agent-queue add --project game --from "board:game:$k" --slug "$k" "x" >/dev/null
    agent-queue move "$k" done --status ok >/dev/null
  done
  # Rows written after the close: an ok close now closes its row, and these model rows left open before it did.
  row game human 'landed one' '- [ ] landed one <!-- id:gm-7 -->'
  row game agent 'landed two' '- [ ] landed two <!-- id:gm-8 -->'
  run promote "$(jq -cn '{profile: "bnb", project: "game", owner: "human", key: "gm-7"}')" "" task
  assert_failure
  assert_output --partial 'row un-started, recorded failed: gm-7 already finished ok'
  grep -qF -- '- [ ] landed one' "$NOTES_FIXTURE/rows.game.human" || fail "human row left started"
  assert_equal "$(tail -1 "$FLEET_DISPATCH_DIR/verdicts.jsonl" | jq -r '.key + " " + .verdict')" "gm-7 failed"
  # a retry cannot change it, so this one failure holds the row (hold, in_force)
  assert_equal "$(judged_keys | awk -F'\t' '$4 == "*" { print $3 }')" gm-7
  # An agent row stays started for the orphan pass, which closes it on its item's merge proof.
  run promote "$(jq -cn '{profile: "bnb", project: "game", owner: "agent", key: "gm-8"}')" "" task
  assert_failure
  assert_output --partial 'row left started for the orphan pass: gm-8 already finished ok'
  grep -qF -- '- [/] landed two' "$NOTES_FIXTURE/rows.game.agent" || fail "agent row un-started"
  [ -z "$(ls "$AGENT_QUEUE_DIR/queued" 2>/dev/null)" ] || fail "a finished row was queued again"
}

@test "promote: a row whose item finished ok under another slug is not queued again" {
  project game beta "$SANDBOX/repos/game"
  agent-queue add --project game --from "board:game:gm-9" --slug game-gm-9 "x" >/dev/null
  agent-queue move game-gm-9 done --status ok >/dev/null
  # Written after the close, which now closes its row: a row left open before it did.
  row game agent 'landed three' '- [ ] landed three <!-- id:gm-9 -->'
  run promote "$(jq -cn '{profile: "bnb", project: "game", owner: "agent", key: "gm-9"}')" "" task
  assert_failure
  assert_output --partial 'gm-9 already finished ok on its own item game-gm-9'
  [ -z "$(ls "$AGENT_QUEUE_DIR/queued" 2>/dev/null)" ] || fail "a finished row was queued again"
}

@test "promote: a failed item, or an ok one on a row with a longer key, leaves the row to be queued" {
  project game beta "$SANDBOX/repos/game"
  row game agent 'retry' '- [ ] retry <!-- id:gm-9 -->'
  agent-queue add --project game --from "board:game:gm-9" --slug game-gm-9 "x" >/dev/null
  agent-queue move game-gm-9 done --status failed >/dev/null
  agent-queue add --project game --from "board:game:gm-9x" --slug game-gm-9x "x" >/dev/null
  agent-queue move game-gm-9x done --status ok >/dev/null
  run promote "$(jq -cn '{profile: "bnb", project: "game", owner: "agent", key: "gm-9"}')" "" task
  assert_success
  assert_output --partial 'queued game: gm-9'
}

@test "fleet-dispatch promote: the human's Start queues a row whose item finished ok, as a repeat" {
  project game beta "$SANDBOX/repos/game"
  row game human 'landed one' '- [ ] landed one <!-- id:gm-7 -->'
  agent-queue add --project game --from "board:game:gm-7" --slug gm-7 "x" >/dev/null
  agent-queue move gm-7 done --status ok >/dev/null
  run "$REPO_ROOT/.local/bin/fleet-dispatch" promote --project game --profile bnb --raw '- [ ] landed one <!-- id:gm-7 -->'
  assert_success
  assert_output --partial "queued game: gm-7"
  [ -n "$(qitem queued gm-7)" ] || fail "the human's Start did not queue the row"
}

@test "promote: a row start could not give an id is un-started and refused, with no item" {
  project game beta "$SANDBOX/repos/game"
  row game human 'the row' '- [ ] the row'
  touch "$NOTES_FIXTURE/nocode.game"
  run promote "$(jq -cn '{profile: "bnb", project: "game", owner: "human", key: "the row"}')" "" "the row"
  assert_failure
  assert_output --partial 'row has no id and start gave it none'
  grep -qF -- '- [ ] the row' "$NOTES_FIXTURE/rows.game.human" || fail "row left started"
  [ -z "$(ls "$AGENT_QUEUE_DIR/queued" 2>/dev/null)" ] || fail "an id-less row got an item"
}

@test "fleet-dispatch promote --raw queues the row the Board showed; a row that changed or started is refused" {
  project game beta "$SANDBOX/repos/game"
  row game human 'the row' '- [ ] the row #low <!-- id:gm-3 -->'
  row game human 'taken' '- [/] taken <!-- id:gm-4 -->'
  run "$REPO_ROOT/.local/bin/fleet-dispatch" promote --project game --profile bnb --raw '- [ ] the row as it read before <!-- id:gm-3 -->'
  assert_failure
  assert_output --partial 'so it changed'
  run "$REPO_ROOT/.local/bin/fleet-dispatch" promote --project game --profile bnb --raw '- [/] taken <!-- id:gm-4 -->'
  assert_failure
  assert_output --partial 'row no longer open'
  [ -z "$(ls "$AGENT_QUEUE_DIR/queued" 2>/dev/null)" ] || fail "a refused row got an item"
  run "$REPO_ROOT/.local/bin/fleet-dispatch" promote --project game --profile bnb --raw '- [ ] the row #low <!-- id:gm-3 -->'
  assert_success
  assert_output --partial 'queued game: gm-3'
  f=$(qitem queued gm-3)
  # the human's Start makes the row agent work: it and its item move to the agent board (ar-7495)
  assert_equal "$(qfield "$f" priority) $(qfield "$f" from) $(qfield "$f" owner)" 'low board:game:gm-3 agent'
  grep -qF -- '- [/] the row #low' "$NOTES_FIXTURE/rows.game.agent" || fail "row not started"
}

@test "fleet-dispatch promote --tags puts the tags on the item; without it the item has none" {
  project game beta "$SANDBOX/repos/game"
  row game human 'fix one' '- [ ] fix one #low <!-- id:gm-5 -->'
  row game human 'fix two' '- [ ] fix two #low <!-- id:gm-6 -->'
  run "$REPO_ROOT/.local/bin/fleet-dispatch" promote --project game --profile bnb --tags ui --raw '- [ ] fix one #low <!-- id:gm-5 -->'
  assert_success
  assert_equal "$(qfield "$(qitem queued gm-5)" tags)" ui
  run "$REPO_ROOT/.local/bin/fleet-dispatch" promote --project game --profile bnb --raw '- [ ] fix two #low <!-- id:gm-6 -->'
  assert_success
  assert_equal "$(qfield "$(qitem queued gm-6)" tags)" ""
  run "$REPO_ROOT/.local/bin/fleet-dispatch" promote --project game --tags
  assert_failure 2
}

# A dispatched session's add --plan files one row naming the plan (plan_row_task). NEGATIVE CONTROL:
# before ar-3262 promote queued that row as one oneshot item, gm-7, whose session ran every phase.
@test "promote: a plan row is queued as the plan's chain, the row on its rows: line and left started" {
  project game beta "$SANDBOX/repos/game"
  printf '# pp\n\nepic: gm-1\n\n## Phases\n\n- [x] P1 done (#1)\n- [ ] P2 two\n' > "$SANDBOX/pp.md"
  row game agent 'plan pp' '- [ ] plan pp: run its open phases #low <!-- id:gm-7 -->'
  board_row game agent gm-7 '[]' "$(jq -cn --arg d "$(plan_row_task "$SANDBOX/pp.md")" '[$d]')"
  # Called, not run: PROMOTED is what a caller (cmd_start, pull-after) reads after it.
  promote "$(jq -cn '{profile: "bnb", project: "game", owner: "agent", key: "gm-7"}')" "" "plan pp: run its open phases" > "$SANDBOX/out" ||
    fail "promote failed: $(cat "$SANDBOX/out")"
  grep -qF 'queued game: gm-7' "$SANDBOX/out" || fail "no queued line: $(cat "$SANDBOX/out")"
  [ -z "$(qitem queued gm-7)" ] || fail "the plan row was queued as one item"
  f=$(qitem queued pp-p2)
  [ -n "$f" ] || fail "no chain item for P2"
  assert_equal "$(qfield "$f" plan) $(qfield "$f" phases) $(qfield "$f" from) $(qfield "$f" priority)" "$(realpath "$SANDBOX/pp.md") 2 auto:plan-row low"
  assert_equal "$PROMOTED" pp-p2
  assert_equal "$(plan_rows "$SANDBOX/pp.md")" gm-7
  grep -qF -- '- [/] plan pp' "$NOTES_FIXTURE/rows.game.agent" || fail "the plan row is not left started"
  # A row whose plan is gone is handed back with a failed verdict, never queued as one item for every phase.
  row game agent 'plan gone' '- [ ] plan gone: run its open phases <!-- id:gm-8 -->'
  board_row game agent gm-8 '[]' "$(jq -cn --arg d "$(plan_row_task "$SANDBOX/gone.md")" '[$d]')"
  run promote "$(jq -cn '{profile: "bnb", project: "game", owner: "agent", key: "gm-8"}')" "" "plan gone: run its open phases"
  assert_failure
  assert_output --partial 'row un-started, recorded failed: its plan'
  [ -z "$(qitem queued gm-8)" ] || fail "a row whose plan is gone was queued as one item"
  grep -qF -- '- [ ] plan gone' "$NOTES_FIXTURE/rows.game.agent" || fail "a row whose plan is gone was left started"
  assert_equal "$(tail -1 "$FLEET_DISPATCH_DIR/verdicts.jsonl" | jq -r '.key + " " + .verdict')" "gm-8 failed"
  # A plan row whose phases all landed has no item for the orphan pass to close it on: it goes back the same way.
  printf '# one\n\n## Phases\n\n- [ ] P1 one\n' > "$SANDBOX/one.md"
  agent-queue add --project game --from human --slug one-p1 "x" >/dev/null
  agent-queue move one-p1 done --status ok >/dev/null
  row game agent 'plan one' '- [ ] plan one: run its open phases <!-- id:gm-10 -->'
  board_row game agent gm-10 '[]' "$(jq -cn --arg d "$(plan_row_task "$SANDBOX/one.md")" '[$d]')"
  run promote "$(jq -cn '{profile: "bnb", project: "game", owner: "agent", key: "gm-10"}')" "" "plan one: run its open phases"
  assert_failure
  assert_output --partial 'row un-started, recorded failed: every phase of'
  grep -qF -- '- [ ] plan one' "$NOTES_FIXTURE/rows.game.agent" || fail "an all-landed plan row was left started"
  [ -z "$(plan_rows "$SANDBOX/one.md")" ] || fail "an all-landed plan got a rows: line"
}

# lifecycle.md "Taking an epic on" (take_epic). NEGATIVE CONTROL: before ar-2977 the human's Start
# queued the epic row as one item, gm-20, whose one session held the whole epic.
@test "promote: an epic on the board path is never one item; the human's Start tags its s and m stories #requested" {
  epic_fixture gm-21:feat:s gm-22:fix:m gm-23:feat:l gm-25:design:s
  epic_take repeat > "$SANDBOX/out" || fail "promote failed: $(cat "$SANDBOX/out")"
  grep -qF 'took game epic gm-20: its stories dispatch leaf by leaf from the board, 2 tagged #requested; gm-23 need a plan' "$SANDBOX/out" ||
    fail "no took line: $(cat "$SANDBOX/out")"
  [ -z "$(qitem queued gm-20)" ] || fail "the epic was queued as one item"
  assert_equal "$PROMOTED" ""
  grep -qF -- '- [ ] epic(ui)' "$NOTES_FIXTURE/rows.game.human" || fail "the epic row was started"
  assert_equal "$(grep -c '#requested' "$NOTES_FIXTURE/rows.game.agent")" 2
  [ -n "$(grep -F 'gm-23' "$NOTES_FIXTURE/rows.game.agent" | grep -vF '#requested')" ] || fail "the l story was tagged #requested"
  [ -n "$(grep -F 'gm-25' "$NOTES_FIXTURE/rows.game.agent" | grep -vF '#requested')" ] || fail "a story whose kind does not dispatch was tagged #requested"
  # a take that is not the human's Start (a pull after its gate cleared) tags nothing
  epic_fixture gm-31:feat:s
  epic_take > "$SANDBOX/out" || fail "promote failed: $(cat "$SANDBOX/out")"
  ! grep -qF '#requested' <<<"$(grep -F 'gm-31' "$NOTES_FIXTURE/rows.game.agent")" || fail "a take that was not the human's Start tagged a story"
}

@test "promote: an epic with an open decide leaf, or no story and no plan, waits and takes nothing" {
  epic_fixture gm-21:feat:s gm-24:decide:s
  run epic_take repeat
  assert_failure
  assert_output --partial 'epic gm-20 waits on the human: open decide row gm-24'
  ! grep -qF '#requested' "$NOTES_FIXTURE/rows.game.agent" || fail "a story of a held epic was tagged"
  rm -f "$NOTES_FIXTURE/rows.game.agent"
  epic_fixture
  run epic_take repeat
  assert_failure
  assert_output --partial 'epic gm-20 has nothing to take'
  [ -z "$(ls "$AGENT_QUEUE_DIR"/queued/ 2>/dev/null)" ] || fail "something was queued: $(ls "$AGENT_QUEUE_DIR"/queued/)"
}

@test "promote: an epic whose only plan is superseded has nothing to take, not a plan to wait on (ar-3466)" {
  stub agent-ask 'echo other-session'
  epic_fixture
  printf '# ep\n\nSuperseded by #9\n\nepic: gm-20\n\n## Phases\n\n- [ ] P1 one\n' > "$PLAN_DIRS/old.md"
  run epic_take repeat
  assert_failure
  refute_output --partial 'waits on the human: its plan old.md'
}

@test "promote: an epic with an approved plan is queued as its chain once; an unapproved plan holds it" {
  stub agent-ask 'echo other-session'
  epic_fixture gm-21:feat:s
  printf '# ep\n\nepic: gm-20\n\n## Phases\n\n- [ ] P1 one\n' > "$PLAN_DIRS/wait.md"
  run epic_take repeat
  assert_failure
  assert_output --partial 'waits on the human: its plan wait.md has no approval in the last 30 days'
  rm "$PLAN_DIRS/wait.md"
  approved_plan ep gone-session "- [x] one\n- [ ] two"
  sed -i 's/^# Plan$/# Plan\n\nepic: gm-20/' "$SANDBOX/ep.md"
  mv "$SANDBOX/ep.md" "$PLAN_DIRS/ep.md"
  jq -c --arg p "$PLAN_DIRS/ep.md" '.plan = $p' "$PLAN_LEDGER" > "$SANDBOX/l" && mv "$SANDBOX/l" "$PLAN_LEDGER"
  epic_take repeat > "$SANDBOX/out" || fail "promote failed: $(cat "$SANDBOX/out")"
  grep -qF 'took game epic gm-20: the chain of ep.md' "$SANDBOX/out" || fail "no took line: $(cat "$SANDBOX/out")"
  f=$(qitem queued ep-p2)
  [ -n "$f" ] || fail "no chain item for P2: $(ls "$AGENT_QUEUE_DIR"/queued/)"
  assert_equal "$(qfield "$f" from) $(qfield "$f" priority)" "auto:epics low"
  [ -z "$(qitem queued gm-20)" ] || fail "the epic was queued as one item"
  grep -qF -- '- [ ] epic(ui)' "$NOTES_FIXTURE/rows.game.human" || fail "the epic row was started"
  ! grep -qF '#requested' "$NOTES_FIXTURE/rows.game.agent" || fail "the chain path tagged a board story"
  # taken again: its chain is in flight, so nothing is queued twice
  n=$(ls "$AGENT_QUEUE_DIR"/queued/ | wc -l)
  epic_take repeat > "$SANDBOX/out" || fail "a second take failed: $(cat "$SANDBOX/out")"
  assert_equal "$(ls "$AGENT_QUEUE_DIR"/queued/ | wc -l)" "$n"
  # a chain whose phases were filed on their gated board rows (agent-queue exit 5) is taken, never a failure
  stub agent-queue 'case "$1" in list | gate) exit 0 ;; add) exit 5 ;; *) exit 1 ;; esac'
  epic_take repeat > "$SANDBOX/out" || fail "a held chain read as a failure: $(cat "$SANDBOX/out")"
  grep -qF 'took game epic gm-20: the chain of ep.md' "$SANDBOX/out" || fail "no took line for a held chain: $(cat "$SANDBOX/out")"
}

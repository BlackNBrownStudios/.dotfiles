#!/usr/bin/env bats
# The harness contract (QUEUE.md "Harnesses", private overlay): every harness in harnesses.json says
# whether a later run can take up its session (`resume`) and which facts its runs report (`reports`:
# end_reason, tokens, cost, hard_errors, tests, effort). A false names its reason in `why_not`; a true
# is proved here by the reader that fact comes from, run on this harness's fixture under
# tests/fixtures/harness-contract/, giving a value that is not null, zero or empty. A launcher with no
# reader proves no true, and harnesses on one launcher state the same facts. An optional `max_tier`
# (the harness's trust ceiling, which fleet-dispatch enforces) is 1, 2 or 3. `end_classifier` names the
# reader fleet-dispatch's item_end uses to say why a run of the harness ended (codex, opencode, agy or claude):
# a harness has one exactly when `reports.end_reason` is true, so the two cannot disagree.
# The use-case contract (P9 of the codex-audit plan): tests/fixtures/harness-contract/use-cases.json names the
# use cases a run must keep (an ask tied to its session, an answer that reaches the work, liveness, panel state,
# close and land, a limit end, an end before close, resume) and, for each run mode a harness declares in its
# `modes` (headless, interactive, cloud), the existing test that proves each one, optionally only for some
# launchers. A mode with a use case no test proves for the harness's launcher fails here, so a new harness or mode
# (interactive Codex, P10) is held until its tests exist. A use case that `needs` a fact (reports.end_reason,
# resume) is declined by a harness that states it false, whose why_not the facts contract already requires.
# `claude` is an entry too, for its `ready` and the capabilities it has (P4 of the harness-adapters plan, ar-6693): it is
# the baseline, so the facts, modes and launcher clauses skip it, and the Claude baseline test below holds it to them.
# Every harness, claude included, states `ready` (lib launch-ready.sh: when its launched pane takes the brief), checked
# by ready_problems: a Claude TUI pane waits on pane-text, every other launcher's run has its brief as an argument (none).
# The real map is checked where the private overlay is (the Stop fast tier); public CI skips that one
# test, and the fixture map and negative controls below run everywhere.

setup() {
  load '../vendor/bats-support/load'
  load '../vendor/bats-assert/load'
  REPO_ROOT="$(cd "${BATS_TEST_DIRNAME}/../.." && pwd)"
  FIX="$REPO_ROOT/tests/fixtures/harness-contract"
  MAP="${HARNESS_CONTRACT_MAP:-${ACCOUNT_HOME:-/nonexistent}/.dotfiles-private/.config/agentctl/harnesses.json}"
  SANDBOX="$BATS_TEST_TMPDIR"
  export SO_PROJECT_LIB="$SANDBOX/project-name.sh"
  # The readers source fleet-dispatch, which reads pace.* settings; the registry is private, so the
  # fixture copy (the sandbox helper this file does not load sets the same).
  export SETTINGS_REGISTRY="$REPO_ROOT/tests/fixtures/settings/settings.json"
  # The same readers load the dispatch conf, whose off list and shares are the project pages' tags (`notes projects --switches`): none here.
  export DISPATCH_SWITCHES_CMD=true
  echo 'resolve_project_name() { basename "$1"; }' > "$SO_PROJECT_LIB"
}

KEYS="end_reason tokens cost hard_errors tests effort"

# reader <launcher> <map> -> the facts that launcher's reader gives on its fixture, as one JSON object
# with a key per contract fact it proves (null when the reader gave none); {} for a launcher with no reader.
# Read once per launcher, map and fixture dir: several harnesses share a launcher (opencode-go and opencode).
reader() {
  local w="$BATS_TEST_TMPDIR/reader/$1/$(printf '%s\n' "$2" "$FIX" | md5sum | cut -c1-12)"
  [ -f "$w.json" ] || { mkdir -p "$w"; read_facts "$1" "$2" "$w" > "$w.json"; }
  cat "$w.json"
}

read_facts() {
  local w="$3"
  case "$1" in
    codex)
      mkdir -p "$w/s"
      cp "$FIX/codex-rollout.jsonl" "$w/s/rollout-2026-11-09T12-00-00-cx-contract.jsonl"
      local row end thread
      row=$(bash -c '. "$1/.local/lib/session-outcomes.sh" && so_codex_rows "$2" "$3" "$4"' _ "$REPO_ROOT" "$w/s" "$w" "$2")
      end=$(jq -rs --argjson timeout_s 0 -f "$REPO_ROOT/.local/lib/codex-rollout.jq" "$FIX/codex-rollout.jsonl")
      # resume: agent-codex resume hands codex the thread id the rollout's reader gives.
      thread=$(jq -r .session_id <<<"$row")
      printf '#!/bin/sh\necho "$*" > "%s/codex.args"\n' "$w" > "$w/codex"; chmod +x "$w/codex"
      (unset AGENT_QUEUE_ITEM; CODEX_BIN="$w/codex" "$REPO_ROOT/.local/bin/agent-codex" resume "$thread" "go on" >/dev/null 2>&1)
      jq -c --arg end "$end" --arg args "$(cat "$w/codex.args" 2>/dev/null)" --arg t "$thread" '
        {resume: (if $t != "" and ($args | startswith("exec resume --json \($t) ")) then $t else null end),
         end_reason: (if $end == "" then null else $end end), tokens: .tokens.total, cost: .cost_usd,
         hard_errors: .metrics.hard_errors, tests: .metrics.activity.test_runs, effort}' <<<"$row" ;;
    opencode)
      sqlite3 "$w/oc.db" < "$FIX/opencode.sql"
      local row end
      row=$(bash -c '. "$1/.local/lib/session-outcomes.sh" && so_opencode_rows "$2" "$3"' _ "$REPO_ROOT" "$w/oc.db" "$w")
      # end_reason: fleet-dispatch's item_oc_end on an item that claimed the session the row names, its
      # DB the fixture's, in a sandboxed HOME so no lane's own opencode.db is read. LAB_STAGES is the
      # ladder sourcing fleet-dispatch would ask notes for, the one the fleet_dispatch tests give it. Its tuning is the fixture conf and its tier-3 regexes the repo's classes.json.
      end=$(HOME="$w" DISPATCH_CONF="$REPO_ROOT/tests/fixtures/fleet-dispatch.conf" DISPATCH_CLASSES="$REPO_ROOT/.config/fleet-dispatch/classes.json" LAB_STAGES="draft dev alpha beta prod" DISPATCH_OPENCODE_DB="$w/oc.db" DISPATCH_HARNESSES="$2" \
        DISPATCH_OPENCODE_SESSION_JQ="$REPO_ROOT/.local/lib/opencode-session.jq" \
        bash -c '. "$1/.local/src/fleet-dispatch/fleet-dispatch" && item_oc_end "$(jq -cn --arg s "$2" "{sessions: \$s}")" 0' \
        _ "$REPO_ROOT" "$(jq -r .session_id <<<"$row")")
      jq -c --arg end "$end" '{end_reason: (if $end == "" then null else $end end), tokens: .tokens.total, cost: .cost_usd}' <<<"$row" ;;
    agy)
      # end_reason: fleet-dispatch's item_agy_end on an item that claimed the run, its log the fixture's.
      mkdir -p "$w/r"
      cp "$FIX/agy-success.jsonl" "$w/r/agy_1.jsonl"
      cp "$FIX/agy-tests.jsonl" "$w/r/agy_2.jsonl"
      local row end
      # agy-success has the end, tokens and effort; agy-tests, the one stream that fails a test and a tool.
      row=$(bash -c '. "$1/.local/lib/session-outcomes.sh" && so_agy_rows "$2" "$3"' _ "$REPO_ROOT" "$w/r" "$w" |
        jq -sc '(map(select(.session_id == "agy_1"))[0]) + (map(select(.session_id == "agy_2"))[0] | {metrics})')
      end=$(HOME="$w" DISPATCH_CONF="$REPO_ROOT/tests/fixtures/fleet-dispatch.conf" DISPATCH_CLASSES="$REPO_ROOT/.config/fleet-dispatch/classes.json" LAB_STAGES="draft dev alpha beta prod" DISPATCH_AGY_RUNS="$w/r" DISPATCH_HARNESSES="$2" \
        DISPATCH_AGY_RESULT_JQ="$REPO_ROOT/.local/lib/agy-result.jq" \
        bash -c '. "$1/.local/src/fleet-dispatch/fleet-dispatch" && item_agy_end "{\"sessions\": \"agy_1\"}" 0' _ "$REPO_ROOT")
      jq -c --arg end "$end" '{end_reason: (if $end == "" then null else $end end), tokens: .tokens.total, cost: .cost_usd,
        hard_errors: .metrics.hard_errors, tests: .metrics.activity.test_runs, effort}' <<<"$row" ;;
    claude-lazer)
      # end_reason: fleet-dispatch's item_claude_end on an item that claimed the session, its transcript the fixture's.
      mkdir -p "$w/p/-proj"
      cp "$FIX/claude-api-error.jsonl" "$w/p/-proj/cl-contract.jsonl"
      local end
      end=$(HOME="$w" DISPATCH_CONF="$REPO_ROOT/tests/fixtures/fleet-dispatch.conf" DISPATCH_CLASSES="$REPO_ROOT/.config/fleet-dispatch/classes.json" LAB_STAGES="draft dev alpha beta prod" DISPATCH_CLAUDE_PROJECTS="$w/p" DISPATCH_HARNESSES="$2" \
        bash -c '. "$1/.local/src/fleet-dispatch/fleet-dispatch" && item_claude_end "{\"sessions\": \"cl-contract\"}"' _ "$REPO_ROOT")
      bash -c '. "$1/.local/lib/session-outcomes.sh" && so_transcript_metrics "$2"' _ "$REPO_ROOT" "$FIX/claude-transcript.jsonl" |
        jq -c --arg end "$end" '{end_reason: (if $end == "" then null else $end end), tokens: .activity.tokens, hard_errors, tests: .activity.test_runs}' ;;
    *) echo '{}' ;;
  esac
}

# A fact is proved by a value that shows the reader read it: the fixtures hold one of each, so a zero,
# an empty string or an all-zero count object is a reader that read nothing.
PROVED='def read: if type == "object" then any(.[]; read) else . != null and . != 0 and . != "" and . != false end; .[$k] | read'

# problems <map> -> one line per broken clause of the contract; nothing when the map keeps it.
problems() {
  local map="$1" h l facts k v
  for h in $(jq -r '.harnesses | keys[] | select(. != "claude")' "$map"); do
    l=$(jq -r --arg h "$h" '.harnesses[$h].launcher // $h' "$map")
    facts=$(reader "$l" "$map")
    for k in resume $KEYS; do
      v=$(jq -c --arg h "$h" --arg k "$k" '.harnesses[$h] | if $k == "resume" then .resume else .reports[$k] end' "$map")
      case "$v" in
        true) jq -e --arg k "$k" "$PROVED" <<<"$facts" >/dev/null || echo "$h $k: true, but the $l reader gives no value on its fixture" ;;
        false) jq -e --arg h "$h" --arg k "$k" '.harnesses[$h].why_not[$k] | type == "string" and test("\\S")' "$map" >/dev/null || echo "$h $k: false with no why_not" ;;
        *) echo "$h $k: not stated (${v})" ;;
      esac
    done
    jq -r --arg h "$h" --arg keys "$KEYS" '.harnesses[$h] as $e | (($e.reports // {}) | (keys - ($keys | split(" ")))[] | "\($h) reports.\(.): not a contract fact"),
      (($e.why_not // {}) | keys[] | select((if . == "resume" then $e.resume else $e.reports[.] end) != false) | "\($h) why_not.\(.): the fact is not false"),
      ($e | select(has("max_tier") and ([1, 2, 3] | index($e.max_tier) | not)) | "\($h) max_tier: \(.max_tier | tojson) is not 1, 2 or 3")' "$map"
    # route() reads `capabilities` (fleet-dispatch harness_needs_why): a harness lists, from the map's vocabulary, each one it has.
    jq -r --arg h "$h" '.harnesses[$h].capabilities as $c | (.capabilities // {}) as $voc
      | (select($c | type != "array") | "\($h) capabilities: not a list (\($c | tojson))"),
        (select($c | type == "array") | $c[] | select(. as $n | ($voc | has($n | tostring)) | not) | "\($h) capabilities: \(. | tojson) is not in the map'"'"'s capabilities")' "$map"
    jq -r --arg h "$h" '.harnesses[$h] as $e | ($e.end_classifier // "") as $c
      | (select(($e.reports.end_reason == true) != ($c != "")) | "\($h) end_classifier: \(if $c == "" then "none" else $c end) disagrees with reports.end_reason \($e.reports.end_reason)"),
        (select($c != "" and (["codex", "opencode", "agy", "claude"] | index($c) | not)) | "\($h) end_classifier: \($c | tojson) is not codex, opencode, agy or claude")' "$map"
  done
  # Harnesses on one launcher read their facts from one reader, so they state the same ones.
  jq -r '.harnesses | to_entries | sort_by(.key) | group_by(.value.launcher // .key)[] | select(length > 1)
    | (.[0] | {key, f: {resume: .value.resume, reports: .value.reports}}) as $a | .[1:][]
    | select({resume: .value.resume, reports: .value.reports} != $a.f) | "\(.key): states other facts than \($a.key) on the same launcher"' "$map"
}

# ready_problems <map> -> one line per harness whose `ready` launch_ready cannot read, or does not fit its launcher:
# a Claude TUI pane (claude, claude-lazer and its siblings) waits on the text its bypass mode shows, and every other
# launcher's run takes its brief as an argument, so it states `none`.
ready_problems() {
  local map="$1" h out s l
  for h in $(jq -r '.harnesses | keys[]' "$map"); do
    out=$(bash -c '. "$1/.local/lib/launch-ready.sh"; launch_ready "$2" "$3" bypassPermissions' _ "$REPO_ROOT" "$map" "$h") ||
      { echo "$h ready: $out"; continue; }
    l=$(jq -r --arg h "$h" '.harnesses[$h].launcher // $h' "$map")
    s=$(jq -r --arg h "$h" '.harnesses[$h].ready.signal' "$map")
    case "$l" in
      claude|claude-lazer) [ "$s" = pane-text ] && [ -n "$out" ] || echo "$h ready: a Claude TUI pane waits on the text bypass mode shows (pane-text), not ${s}${out:+ }" ;;
      *) [ "$s" = none ] || echo "$h ready: a $l run takes its brief as an argument, so it states none, not $s" ;;
    esac
  done
}

# ready_map -> a map with Claude's entry (ready and capabilities only), its lazer harnesses and one headless harness
# per launcher, each stating its ready as the real map does; the facts clauses are not under test here.
ready_map() {
  local tui='{signal: "pane-text", text: {bypassPermissions: "bypass permissions on", plan: "plan mode on"}}'
  local none='{signal: "none", why: "its brief is an argument of its command"}'
  jq -n "{capabilities: {code_review: {why: \"w\"}}, harnesses: {
    claude: {capabilities: [\"code_review\"], ready: $tui},
    \"claude-lazer\": {ready: $tui}, \"lazer-reserve\": {launcher: \"claude-lazer\", ready: $tui},
    codex: {launcher: \"codex\", ready: $none}, \"opencode-go\": {launcher: \"opencode\", ready: $none},
    agy: {launcher: \"agy\", ready: $none}, \"claude-cloud\": {launcher: \"claude-cloud\", ready: $none}}}" > "$SANDBOX/ready.json"
}

# fixture_map -> a map with one harness of each reader kept, to doctor in the negative controls.
fixture_map() {
  jq -n '{capabilities: {code_review: {why: "w"}, unity_gate: {stack: "unity", why: "w"}}, harnesses: {
    codex: {launcher: "codex", capabilities: [], end_classifier: "codex", resume: true, reports: {end_reason: true, tokens: true, cost: true, hard_errors: true, tests: true, effort: true},
            prices: {"gpt-6.1-sol": {input: 2, cached_input: 0.1, output: 10}}},
    "opencode-go": {launcher: "opencode", capabilities: [], end_classifier: "opencode", resume: false, reports: {end_reason: true, tokens: true, cost: true, hard_errors: false, tests: false, effort: false},
          why_not: {resume: "r", hard_errors: "h", tests: "t", effort: "f"}},
    "lazer-reserve": {launcher: "claude-lazer", capabilities: ["code_review", "unity_gate"], end_classifier: "claude", resume: false, reports: {end_reason: true, tokens: true, cost: false, hard_errors: true, tests: true, effort: false},
                     why_not: {resume: "r", cost: "c", effort: "f"}},
    "claude-lazer": {capabilities: ["code_review", "unity_gate"], end_classifier: "claude", resume: false, reports: {end_reason: true, tokens: true, cost: false, hard_errors: true, tests: true, effort: false},
                     why_not: {resume: "r", cost: "c", effort: "f"}},
    agy: {launcher: "agy", capabilities: [], end_classifier: "agy", resume: false, reports: {end_reason: true, tokens: true, cost: false, hard_errors: true, tests: true, effort: true},
          why_not: {resume: "r", cost: "c"}}}}' > "$SANDBOX/harnesses.json"
}

@test "the real harnesses.json keeps the contract: every fact stated, a why_not on each false, a fixture for each true" {
  [ -f "$MAP" ] || skip "no private overlay map at $MAP"
  run problems "$MAP"
  assert_success
  assert_output ''
  # The point of the contract: codex reports why its runs end, and resumes.
  jq -e '.harnesses.codex | .reports.end_reason == true and .resume == true' "$MAP"
}

@test "a map with one harness per reader keeps the contract" {
  fixture_map
  run problems "$SANDBOX/harnesses.json"
  assert_success
  assert_output ''
}

@test "each reader gives its facts on its fixture: codex all six and resume, opencode end_reason, tokens and cost, claude transcripts end_reason, tokens, errors and tests, agy end_reason, tokens and effort" {
  fixture_map
  assert_equal "$(reader codex "$SANDBOX/harnesses.json" | jq -c '[.resume, .end_reason, .tokens, .cost, .hard_errors.tool_errors, .tests, .effort]')" '["cx-contract","limit",240,0.00061,1,2,"medium"]'
  # cost in thousandths: jq 1.6 prints the stored 0.042 as 0.0420000000000000026.
  assert_equal "$(reader opencode "$SANDBOX/harnesses.json" | jq -c '[.end_reason, .tokens, (.cost * 1000 | round)]')" '["stopped",480,42]'
  assert_equal "$(reader claude-lazer "$SANDBOX/harnesses.json" | jq -c '[.end_reason, .tokens, .hard_errors.tool_errors, .tests]')" '["provider",35,1,1]'
  assert_equal "$(reader agy "$SANDBOX/harnesses.json" | jq -c '[.end_reason, .tokens, .effort, .hard_errors.tool_errors, .hard_errors.api_error, .tests]')" '["stopped",17998,"low",2,1,1]'
}

@test "negative controls: a false with no why, a true no reader proves, an unstated fact, a stray key, a stale why, a max_tier that is no tier and launcher siblings that disagree each fail" {
  fixture_map
  jq '.harnesses["opencode-go"].why_not |= del(.tests, .effort)
      | .harnesses["opencode-go"].reports.effort = true
      | .harnesses.codex.reports |= del(.effort)
      | .harnesses.codex.reports.vibes = true
      | .harnesses.codex.why_not = {tokens: "stale"}
      | .harnesses["lazer-reserve"].reports.cost = true | .harnesses["lazer-reserve"].why_not |= del(.cost)
      | .harnesses["opencode-go"].max_tier = "1"
      | .harnesses.cloud = {capabilities: [], resume: false, reports: {end_reason: false, tokens: true, cost: false, hard_errors: false, tests: false, effort: false},
                            why_not: {resume: "r", end_reason: "e", cost: "c", hard_errors: "h", tests: "t", effort: "f"}}' \
    "$SANDBOX/harnesses.json" > "$SANDBOX/bad.json"
  run problems "$SANDBOX/bad.json"
  assert_line 'opencode-go tests: false with no why_not'
  assert_line 'opencode-go effort: true, but the opencode reader gives no value on its fixture'
  assert_line 'codex effort: not stated (null)'
  assert_line 'codex reports.vibes: not a contract fact'
  assert_line 'codex why_not.tokens: the fact is not false'
  assert_line 'cloud tokens: true, but the cloud reader gives no value on its fixture'
  assert_line 'lazer-reserve cost: true, but the claude-lazer reader gives no value on its fixture'
  assert_line 'lazer-reserve: states other facts than claude-lazer on the same launcher'
  assert_line 'opencode-go max_tier: "1" is not 1, 2 or 3'
  assert_equal "${#lines[@]}" 9
}

@test "negative control: a capability the map's vocabulary lacks, a harness with none stated and a non-list each fail" {
  fixture_map
  jq '.harnesses.codex.capabilities = ["unity_gat"] | del(.harnesses.agy.capabilities) | .harnesses["opencode-go"].capabilities = "code_review"' \
    "$SANDBOX/harnesses.json" > "$SANDBOX/bad.json"
  run problems "$SANDBOX/bad.json"
  assert_line 'codex capabilities: "unity_gat" is not in the map'"'"'s capabilities'
  assert_line 'agy capabilities: not a list (null)'
  assert_line 'opencode-go capabilities: not a list ("code_review")'
  assert_equal "${#lines[@]}" 3
}

@test "negative control: reports.end_reason and end_classifier disagree either way, or the classifier is no reader, and each fails" {
  fixture_map
  jq 'del(.harnesses.codex.end_classifier)
      | .harnesses.agy.reports.end_reason = false | .harnesses.agy.why_not.end_reason = "e" | .harnesses.agy.end_classifier = "agy"
      | .harnesses["opencode-go"].end_classifier = "vibes"' "$SANDBOX/harnesses.json" > "$SANDBOX/bad.json"
  run problems "$SANDBOX/bad.json"
  assert_line 'codex end_classifier: none disagrees with reports.end_reason true'
  assert_line 'agy end_classifier: agy disagrees with reports.end_reason false'
  assert_line 'opencode-go end_classifier: "vibes" is not codex, opencode, agy or claude'
  assert_equal "${#lines[@]}" 3
}

@test "negative control: a claude transcript with no assistant message proves no end_reason, and still its tokens" {
  fixture_map
  FIX="$BATS_TEST_TMPDIR/fix"; mkdir -p "$FIX"; cp "$REPO_ROOT/tests/fixtures/harness-contract/"* "$FIX/"
  jq -c 'select(.type != "assistant")' "$REPO_ROOT/tests/fixtures/harness-contract/claude-api-error.jsonl" > "$FIX/claude-api-error.jsonl"
  run problems "$SANDBOX/harnesses.json"
  assert_line 'lazer-reserve end_reason: true, but the claude-lazer reader gives no value on its fixture'
  assert_line 'claude-lazer end_reason: true, but the claude-lazer reader gives no value on its fixture'
  assert_equal "${#lines[@]}" 2
}

@test "negative control: a codex fixture with no turn, no token count and no tool run proves no end_reason, tokens, cost, hard_errors or tests" {
  fixture_map
  FIX="$BATS_TEST_TMPDIR/fix"; mkdir -p "$FIX"; cp "$REPO_ROOT/tests/fixtures/harness-contract/"* "$FIX/"
  jq -c 'select(.type == "session_meta" or .type == "turn_context")' "$REPO_ROOT/tests/fixtures/harness-contract/codex-rollout.jsonl" > "$FIX/codex-rollout.jsonl"
  run problems "$SANDBOX/harnesses.json"
  assert_line 'codex end_reason: true, but the codex reader gives no value on its fixture'
  assert_line 'codex tokens: true, but the codex reader gives no value on its fixture'
  assert_line 'codex cost: true, but the codex reader gives no value on its fixture'
  assert_line 'codex hard_errors: true, but the codex reader gives no value on its fixture'
  assert_line 'codex tests: true, but the codex reader gives no value on its fixture'
}

@test "negative control: an opencode fixture whose session has no assistant message proves no end_reason, and still its tokens and cost" {
  fixture_map
  FIX="$BATS_TEST_TMPDIR/fix"; mkdir -p "$FIX"; cp "$REPO_ROOT/tests/fixtures/harness-contract/"* "$FIX/"
  echo "DELETE FROM session_message WHERE type = 'assistant';" >> "$FIX/opencode.sql"
  run problems "$SANDBOX/harnesses.json"
  assert_output 'opencode-go end_reason: true, but the opencode reader gives no value on its fixture'
}

@test "negative control: an agy fixture whose stream lost its result event proves no end_reason and no tokens, and still its effort" {
  fixture_map
  FIX="$BATS_TEST_TMPDIR/fix"; mkdir -p "$FIX"; cp "$REPO_ROOT/tests/fixtures/harness-contract/"* "$FIX/"
  jq -c 'select(.event != "result")' "$REPO_ROOT/tests/fixtures/harness-contract/agy-success.jsonl" > "$FIX/agy-success.jsonl"
  run problems "$SANDBOX/harnesses.json"
  assert_line 'agy end_reason: true, but the agy reader gives no value on its fixture'
  assert_line 'agy tokens: true, but the agy reader gives no value on its fixture'
  assert_equal "${#lines[@]}" 2
}

@test "so_agy_rows: a log with no cwd and a usage with no input count still gives its row, and the good log beside it keeps its own" {
  local r="$BATS_TEST_TMPDIR/r"; mkdir -p "$r"
  cp "$REPO_ROOT/tests/fixtures/harness-contract/agy-success.jsonl" "$r/agy_1.jsonl"
  jq -c 'del(.init.cwd) | if .event == "result" then del(.result.usage.input_tokens) else . end' \
    "$REPO_ROOT/tests/fixtures/harness-contract/agy-success.jsonl" > "$r/agy_2.jsonl"
  run bash -c '. "$1/.local/lib/session-outcomes.sh" && so_agy_rows "$2" "$3" | jq -sc "map([.session_id, .project, .tokens.input]) | sort_by(.[2])"' \
    _ "$REPO_ROOT" "$r" "$BATS_TEST_TMPDIR"
  assert_success
  assert_output '[["agy_2",null,null],["agy_1","proj",4236]]'
}

# ---- the use-case contract ----

UC="$BATS_TEST_DIRNAME/../fixtures/harness-contract/use-cases.json"

# has_test <file> <name> -> 0 when the bats file (repo-relative) holds a test of exactly that name that does not
# skip unconditionally (a test that always skips proves nothing).
has_test() {
  grep -qxF "@test \"$2\" {" "$REPO_ROOT/$1" 2>/dev/null || return 1
  ! awk -v want="@test \"$2\" {" '$0 == want {f=1; next} f && /^}/ {exit} f && /^[[:space:]]+skip( |$)/ {bad=1} END {exit !bad}' "$REPO_ROOT/$1"
}

# uc_catalog_problems [use-cases file] -> one line per broken clause of the use-case file itself: a use case that
# does not list every mode of the vocabulary (a proof array, or a string saying why it does not apply) or lists
# one outside it, and a proof whose file or test is gone or always skips.
uc_catalog_problems() {
  local uc="${1:-$UC}" u f t
  jq -r '.modes as $voc | .use_cases | to_entries[] | .key as $u | .value.modes as $m
    | ($voc | keys[] | select(. as $k | $m | has($k) | not) | "\($u): mode \(.) is not listed (a proof array, or a string saying why it does not apply)"),
      ($m | keys[] | select(in($voc) | not) | "\($u): mode \(.) is not in the vocabulary")' "$uc"
  while IFS=$'\t' read -r u f t; do
    has_test "$f" "$t" || echo "$u: no test \"$t\" in $f, or it skips unconditionally"
  done < <(jq -r '.use_cases | to_entries[] | .key as $u | .value.modes[] | select(type == "array") | .[] | [$u, .file, .test] | @tsv' "$uc")
}

# uc_problems <map> [use-cases file] -> one line per harness and mode with a use case no test proves for the
# harness's launcher and no `use_case_gaps` entry owns; a gap on a use case that has a proof (stale) or that does
# not exist; and a `modes` that is missing, outside the vocabulary or at odds with `headless`.
uc_problems() {
  jq -r --slurpfile uc "${2:-$UC}" '$uc[0] as $c | .harnesses | to_entries[] | select(.key != "claude") | .key as $h | .value as $e | ($e.launcher // $h) as $l
    | ($e.modes // null) as $ms | ($e.use_case_gaps // {}) as $g
    | if ($ms | type) != "array" or ($ms | length) == 0 then "\($h) modes: not stated (\($ms | tojson))"
      else
        ($ms[] | select(in($c.modes) | not) | "\($h) modes: \(. | tojson) is not in the vocabulary"),
        (select((($ms | index("headless")) != null) != ($e.headless == true)) | "\($h) modes: \($ms | tojson) disagrees with headless \($e.headless // false)"),
        ($g | keys[] | select(in($c.use_cases) | not) | "\($h) use_case_gaps: \(.) is not a use case"),
        ($ms[] | select(in($c.modes)) as $m | $c.use_cases | to_entries[] | .key as $u | .value as $v | select(($v.modes[$m] | type) == "array")
          | select(($v.needs // "") as $n | $n == "" or (($n | split(".")) as $p | ($e | getpath($p)) != false))
          | ([$v.modes[$m][] | select((.launchers // [$l]) | index($l))] | length) as $n
          | if $n == 0 and ($g[$u] | not) then "\($h) \($m): \($u) has no proof for the \($l) launcher"
            elif $n > 0 and ($g[$u] | type) == "string" then "\($h) \($m): \($u) has a proof, so its use_case_gaps entry is stale"
            else empty end)
      end' "$1"
}

# Claude is the baseline, and its entry in the real map states only its ready and capabilities: a stub holding it as an interactive run that reports
# its end and resumes, so every interactive use case applies to it.
claude_map() {
  jq -n '{harnesses: {claude: {modes: ["interactive"], resume: true, reports: {end_reason: true}}}}' > "$SANDBOX/claude.json"
}

# modes_map -> the fixture map with each harness's modes declared (the three headless ones, headless: true).
modes_map() {
  fixture_map
  jq '.harnesses.codex.headless = true | .harnesses.codex.modes = ["headless"]
      | .harnesses["opencode-go"].headless = true | .harnesses["opencode-go"].modes = ["headless"]
      | .harnesses.agy.headless = true | .harnesses.agy.modes = ["headless"]
      | .harnesses.agy.use_case_gaps = {liveness: "g", limit_end: "g", ended_before_close: "g"}
      | .harnesses["claude-lazer"].modes = ["interactive"] | .harnesses["lazer-reserve"].modes = ["interactive"]' "$SANDBOX/harnesses.json" > "$SANDBOX/m.json"
}

@test "the real harnesses.json states a ready for every harness, claude included, that launch_ready reads and the launcher fits" {
  [ -f "$MAP" ] || skip "no private overlay map at $MAP"
  run ready_problems "$MAP"
  assert_success
  assert_output ''
  jq -e '.harnesses.claude | .ready.signal == "pane-text" and (.capabilities | sort) == (input | .capabilities | keys | sort)' "$MAP" "$MAP"
}

@test "ready: a map with a Claude TUI pane, its lazer siblings and headless runs of each launcher keeps it" {
  ready_map
  run ready_problems "$SANDBOX/ready.json"
  assert_success
  assert_output ''
}

@test "negative control: a harness with no ready, an unknown signal, a none with no why, a pane-text with no bypass text, a text that is no string, a TUI that states none and a headless run that waits on a pane each fail" {
  ready_map
  jq 'del(.harnesses.codex.ready)
      | .harnesses["opencode-go"].ready.signal = "sleep"
      | .harnesses.agy.ready.why = "  "
      | .harnesses["lazer-reserve"].ready.text |= del(.bypassPermissions)
      | .harnesses["claude-lazer"].ready.text.plan = 1
      | .harnesses.claude.ready = {signal: "none", why: "w"}
      | .harnesses["claude-cloud"].ready = {signal: "pane-text", text: {bypassPermissions: "up"}}' "$SANDBOX/ready.json" > "$SANDBOX/bad.json"
  run ready_problems "$SANDBOX/bad.json"
  assert_line --partial 'codex ready: it states no ready'
  assert_line --partial 'opencode-go ready: its ready signal is not pane-text or none'
  assert_line --partial 'agy ready: its ready none names no why'
  assert_line --partial 'lazer-reserve ready: a Claude TUI pane waits on the text bypass mode shows'
  assert_line --partial 'claude-lazer ready: its ready text is not an object of strings'
  assert_line --partial 'claude ready: a Claude TUI pane waits on the text bypass mode shows (pane-text), not none'
  assert_line --partial 'claude-cloud ready: a claude-cloud run takes its brief as an argument, so it states none, not pane-text'
  assert_equal "${#lines[@]}" 7
}

@test "negative control: claude is skipped by the facts clauses, any other harness without them is not" {
  ready_map
  run problems "$SANDBOX/ready.json"
  assert_line 'codex resume: not stated (null)'
  refute_line --regexp '^claude '
}

@test "the use-case file's proofs exist: each names a bats file with a test of that exact name, and each use case lists every mode" {
  run uc_catalog_problems
  assert_success
  assert_output ''
}

@test "the use-case contract: Claude, the baseline, keeps every interactive use case" {
  claude_map
  run uc_problems "$SANDBOX/claude.json"
  assert_success
  assert_output ''
}

@test "the real harnesses.json keeps the use-case contract: every harness declares its modes and each mode's use cases have a proof or a stated gap" {
  [ -f "$MAP" ] || skip "no private overlay map at $MAP"
  run uc_problems "$MAP"
  assert_success
  assert_output ''
}

@test "the use-case contract on a fixture map: headless codex, opencode-go and agy and Claude's lazer harnesses keep it" {
  modes_map
  run uc_problems "$SANDBOX/m.json"
  assert_success
  assert_output ''
}

@test "negative control: a stub harness missing a use case fails, and so do interactive Codex, an undeclared mode and a modes that disagrees with headless" {
  modes_map
  jq '.harnesses.codex.modes = ["headless", "interactive"]
      | .harnesses["opencode-go"].headless = false
      | .harnesses.agy.modes = ["headless", "voice"]
      | del(.harnesses["lazer-reserve"].modes)' "$SANDBOX/m.json" > "$SANDBOX/bad.json"
  run uc_problems "$SANDBOX/bad.json"
  # Codex declares interactive, and no interactive test is for its launcher: the session-tied use cases are missing.
  assert_line 'codex interactive: ask_session has no proof for the codex launcher'
  assert_line 'codex interactive: answer_reaches_work has no proof for the codex launcher'
  assert_line 'codex interactive: ended_before_close has no proof for the codex launcher'
  assert_line 'codex interactive: resume has no proof for the codex launcher'
  refute_line --partial 'codex headless:'
  assert_line 'opencode-go modes: ["headless"] disagrees with headless false'
  assert_line 'agy modes: "voice" is not in the vocabulary'
  assert_line 'lazer-reserve modes: not stated (null)'
  # claude-lazer shares Claude's interactive tests, so its interactive mode keeps the contract.
  refute_line --partial 'claude-lazer'
}

@test "negative control: a launcher-specific proof is not credited to another launcher, and a gap owns a missing proof only until one exists" {
  modes_map
  # agy has no liveness proof of its own: without its gap the contract fails, with a stale gap on a proven use case too.
  jq 'del(.harnesses.agy.use_case_gaps.liveness) | .harnesses.agy.use_case_gaps.panel_state = "g" | .harnesses.agy.use_case_gaps.nope = "g"' "$SANDBOX/m.json" > "$SANDBOX/g.json"
  run uc_problems "$SANDBOX/g.json"
  assert_line 'agy headless: liveness has no proof for the agy launcher'
  assert_line 'agy headless: panel_state has a proof, so its use_case_gaps entry is stale'
  assert_line 'agy use_case_gaps: nope is not a use case'
}

@test "negative control: a use case a harness's false fact declines is not required, and one it states true is" {
  modes_map
  jq '.use_cases.resume.modes.headless[0].launchers = ["opencode"]' "$UC" > "$SANDBOX/uc.json"
  run uc_problems "$SANDBOX/m.json" "$SANDBOX/uc.json"
  assert_line 'codex headless: resume has no proof for the codex launcher'
  jq '.harnesses.codex.resume = false | .harnesses.codex.why_not = {resume: "r"}' "$SANDBOX/m.json" > "$SANDBOX/m2.json"
  run uc_problems "$SANDBOX/m2.json" "$SANDBOX/uc.json"
  [[ "$output" != *'codex headless: resume'* ]]
}

@test "negative control: a proof naming a test or file that is not there, an unlisted mode and one outside the vocabulary fail the catalog" {
  jq '.use_cases.liveness.modes.headless[0].test = "no such test" | .use_cases.liveness.modes.interactive[0].file = "tests/unit/nope.bats" | .use_cases.liveness.modes.voice = []
      | del(.use_cases.liveness.modes.cloud)' "$UC" > "$SANDBOX/uc.json"
  run uc_catalog_problems "$SANDBOX/uc.json"
  assert_line --partial 'liveness: no test "no such test" in tests/unit/fleet_dispatch/fleet_dispatch_reap_settle.bats'
  assert_line --partial 'liveness: no test "reap leaves a live session'
  assert_line 'liveness: mode voice is not in the vocabulary'
  assert_line --partial 'liveness: mode cloud is not listed'
}

@test "negative control: a proof whose test skips unconditionally is not a proof" {
  printf '@test "always skips" {\n  skip "later"\n  true\n}\n@test "skips on a condition" {\n  [ -f /nope ] || skip "no file"\n  true\n}\n' > "$SANDBOX/s.bats"
  REPO_ROOT="$SANDBOX" run has_test s.bats "always skips"
  assert_failure
  REPO_ROOT="$SANDBOX" run has_test s.bats "skips on a condition"
  assert_success
}

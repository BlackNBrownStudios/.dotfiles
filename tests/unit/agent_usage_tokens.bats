#!/usr/bin/env bats
# agent-usage tokens: the nightly token-usage snapshot, its one-line row and the drift check.
#
# The snapshot runs the REAL claude-recall tool-output and agent-usage burn over the burn
# fixture (tests/fixtures/burn/home: one day, 2026-01-01 UTC), so it pins the join, not a copy
# of either scanner. The check runs over
# hand-written snapshots, with a day inside the band as the negative control.

setup() {
  load '../vendor/bats-support/load'
  load '../vendor/bats-assert/load'
  load '../helpers/sandbox'
  sandbox_init basic
  export TZ=UTC TOKENS_TODAY=2026-01-02 TOKENS_DIR="$HOME/.agent/token-usage"
  export CLAUDE_TRANSCRIPTS="$HOME/.claude/projects"
  AU="$REPO_ROOT/.local/bin/agent-usage"
  export TOKENS_RECALL_CMD="$REPO_ROOT/.local/bin/claude-recall tool-output" TOKENS_BURN_CMD="$AU burn"
  export TOKENS_CALLS_CMD="$REPO_ROOT/.local/bin/claude-recall tool-calls"
  export TOKENS_LANGFUSE_CMD="sh -c 'echo null' langfuse"
  export PROM_LIB="$REPO_ROOT/tests/fixtures/burn/prom-stub.sh"   # s1 billed $4, h1 $1
  cp -r "$REPO_ROOT/tests/fixtures/burn/home/." "$HOME/"
}

snap() { jq -c "$1" "$TOKENS_DIR/2026-01-01.json"; }

# Golden output recorded from the Python implementation at f453338042, plus the model-kind cut the Rust
# snapshot added (ar-11319); only generated_at varies.
parity_sources() {
  export TOKEN_PARITY_FIXTURES="$BATS_TEST_TMPDIR/token-sources"
  cp -r "$REPO_ROOT/tests/fixtures/agent-usage-tokens" "$TOKEN_PARITY_FIXTURES"
  export TOKENS_RECALL_CMD="sh -c 'cat \"\$TOKEN_PARITY_FIXTURES/recall.json\"' recall"
  export TOKENS_BURN_CMD="sh -c 'cat \"\$TOKEN_PARITY_FIXTURES/burn.json\"' burn"
  export TOKENS_CALLS_CMD="sh -c 'cat \"\$TOKEN_PARITY_FIXTURES/calls.json\"' calls"
  export TOKENS_LANGFUSE_CMD="sh -c 'cat \"\$TOKEN_PARITY_FIXTURES/langfuse.json\"' langfuse"
  export SENTINEL_SINCE=0
}

@test "tokens: all four verbs match the recorded Python output" {
  parity_sources
  run "$AU" tokens snapshot
  assert_success
  assert_line --index 0 "$TOKENS_DIR/2026-01-01.json"
  assert_line --index 1 "$(jq -r .line "$TOKEN_PARITY_FIXTURES/snapshot.json")"
  run jq -e --slurpfile expected "$TOKEN_PARITY_FIXTURES/snapshot.json" 'del(.generated_at) == $expected[0]' "$TOKENS_DIR/2026-01-01.json"
  assert_success
  run "$AU" tokens line --date 2026-01-01
  assert_success
  assert_output "$(jq -r .line "$TOKEN_PARITY_FIXTURES/snapshot.json")"
  "$AU" tokens json --date 2026-01-01 > "$BATS_TEST_TMPDIR/json-output"
  run jq -e --slurpfile expected "$TOKEN_PARITY_FIXTURES/snapshot.json" 'del(.generated_at) == $expected[0]' "$BATS_TEST_TMPDIR/json-output"
  assert_success
  run "$AU" tokens check
  assert_success
  assert_output "$(cat "$TOKEN_PARITY_FIXTURES/check.txt")"
}

@test "tokens: changed source data changes all four recorded outputs (negative control)" {
  parity_sources
  jq '.totals.turns = 12' "$TOKEN_PARITY_FIXTURES/recall.json" > "$BATS_TEST_TMPDIR/changed"
  mv "$BATS_TEST_TMPDIR/changed" "$TOKEN_PARITY_FIXTURES/recall.json"
  jq '.gateway.by_error = {BadRequestError: 1}' "$TOKEN_PARITY_FIXTURES/langfuse.json" > "$BATS_TEST_TMPDIR/changed"
  mv "$BATS_TEST_TMPDIR/changed" "$TOKEN_PARITY_FIXTURES/langfuse.json"
  run "$AU" tokens snapshot
  assert_success
  assert_line --index 1 --partial 'over 12 responses, 100/response'
  run jq -e --slurpfile expected "$TOKEN_PARITY_FIXTURES/snapshot.json" 'del(.generated_at) == $expected[0]' "$TOKENS_DIR/2026-01-01.json"
  assert_failure 1
  run "$AU" tokens line
  assert_success
  refute_output "$(jq -r .line "$TOKEN_PARITY_FIXTURES/snapshot.json")"
  "$AU" tokens json --date 2026-01-01 > "$BATS_TEST_TMPDIR/json-output"
  run jq -e '.totals.responses == 12 and .context_per_response == 100' "$BATS_TEST_TMPDIR/json-output"
  assert_success
  run "$AU" tokens check
  assert_failure 1
  assert_output --partial 'gateway BadRequestError x1'
  refute_output "$(cat "$TOKEN_PARITY_FIXTURES/check.txt")"
}

@test "snapshot: totals and ratios come from claude-recall, cost, PRs and start context from burn" {
  run "$AU" tokens snapshot
  assert_success
  assert_line --index 0 "$TOKENS_DIR/2026-01-01.json"
  assert_equal "$(snap '[.totals.responses, .totals.context, .totals.tool_chars, .context_per_response, .carried_x]')" '[6,179025,4,29837,2]'
  assert_equal "$(snap '[.start_context_median, .merged_prs, .cost_per_merged_pr, .totals.cost_usd, .compactions, .context_per_merged_pr]')" '[27008,2,2.5,5.0,1,89512]'
  assert_equal "$(snap '.hand_to_compact | [.sessions, .compacted, .prompts_median, .responses_median]')" '[1,1,1,3]'
  assert_equal "$(snap '.start_context_by_origin')" '{"run":{"sessions":1,"median":50010},"runner":{"sessions":1,"median":4007}}'
  assert_equal "$(snap '[.window.start, .window.end, .errors]')" '["2026-01-01T00:00:00+00:00","2026-01-02T00:00:00+00:00",[]]'
  assert_equal "$(snap '[.fleet_cost.total.usd + 0, (.fleet_cost.by_session | length)]')" '[5,2]'
}

@test "snapshot: burn with no dollar figure leaves cost null and says why in errors" {
  { cat "$PROM_LIB"; echo 'vm_q() { return 7; }'; } > "$HOME/prom-down.sh"
  PROM_LIB="$HOME/prom-down.sh" run "$AU" tokens snapshot
  assert_equal "$(snap '[.cost_per_merged_pr, .fleet_cost, (.errors | map(test("^burn: no dollar figure [(]VictoriaMetrics")) | any)]')" '[null,null,true]'
}

@test "snapshot: a fleet peer burn could not read is carried in peers and named in errors" {
  printf '#!/bin/sh\necho "ssh: connect to host $1: No route to host" >&2; exit 255\n' > "$HOME/peer-run"
  chmod +x "$HOME/peer-run"
  BURN_PEERS="echo gone" BURN_PEER_RUN="$(printf %q "$HOME/peer-run")" run "$AU" tokens snapshot
  assert_success
  assert_equal "$(snap '[.peers.read, (.peers.unread | keys), (.errors | map(test("^burn: peer gone unread, its sessions count by bill only [(]rc 255: ssh")) | any)]')" '[[],["gone"],true]'
}

@test "snapshot: by tool, by command head, cost by project, and the stretches between compactions" {
  "$AU" tokens snapshot >/dev/null
  assert_equal "$(snap '[.by_command[0].head, .by_project.demo.cost_usd]')" '["sleep",5.0]'
  # every tool call lands in exactly one by_tool row, so the rows sum to the total
  assert_equal "$(snap '[(.by_tool | map(.calls) | add) == .totals.tool_calls, (.by_tool[0] | keys)]')" '[true,["allocated_cost_usd","calls","carried_tokens","chars","ms","timed","tool"]]'
  assert_equal "$(snap '.long_runs | [.turns_over, .stretches, .long]')" '[150,4,0]'
}

@test "snapshot: each session's cost is allocated over its tools by carried share, and one with none allocates nothing" {
  "$AU" tokens snapshot >/dev/null
  # s1 ($4) carried Bash output, so all of it is Bash's; h1 ($1) carried no tool output (negative control)
  assert_equal "$(snap '[.by_tool[] | [.tool, .allocated_cost_usd]]')" '[["Bash",4.0]]'
  assert_equal "$(snap '.by_tool_unallocated_usd')" '1.0'
  assert_equal "$(snap '((.by_tool | map(.allocated_cost_usd) | add) + .by_tool_unallocated_usd - .totals.cost_usd) | fabs < 0.01')" true
}

@test "snapshot: a session's cost splits over its tools in proportion to the output each carried" {
  stub="$BATS_TEST_TMPDIR/stub"; mkdir -p "$stub"
  cat > "$stub/recall" <<'EOS'
#!/bin/sh
echo '{"totals":{"turns":2,"calls":3},"rows":{"project":[],"command":[],"session,tool":[{"key":["a","Bash"],"calls":2,"chars":8,"carried":300},{"key":["a","Read"],"calls":1,"chars":4,"carried":100},{"key":["b","Read"],"calls":1,"chars":4,"carried":0}]}}'
EOS
  cat > "$stub/burn" <<'EOS'
#!/bin/sh
echo '{"fleet_cost":{"total":{"usd":11,"unattributed":1,"sessions":2},"by_session":[{"sid":"a","usd":8},{"sid":"b","usd":2}]},"registry":{"sessions":1,"cost_usd":3}}'
EOS
  chmod +x "$stub"/*
  TOKENS_RECALL_CMD="$stub/recall" TOKENS_BURN_CMD="$stub/burn" "$AU" tokens snapshot >/dev/null
  # a: $8 over Bash 300 and Read 100 carried; b: $2 with nothing carried, and the $1 no session row
  # carries (the gateway), stay unallocated. The registry's billed $3 is not the base (negative control).
  assert_equal "$(snap '[.by_tool[] | [.tool, .allocated_cost_usd]], .by_tool_unallocated_usd, .totals.cost_usd')" $'[["Bash",6.0],["Read",2.0]]\n3.0\n11'
}

@test "snapshot: by skill splits each session's cost over its skill spans by weighted tokens; one with no response allocates nothing" {
  stub="$BATS_TEST_TMPDIR/stub"; mkdir -p "$stub"
  cat > "$stub/recall" <<'EOS'
#!/bin/sh
echo '{"totals":{"turns":5},"rows":{"session,skill":[{"key":["a","one-shot"],"turns":3,"spans":1,"input_tokens":0,"cache_creation_input_tokens":0,"cache_read_input_tokens":1000,"output_tokens":20},{"key":["a","(no skill)"],"turns":2,"spans":0,"input_tokens":50,"cache_creation_input_tokens":0,"cache_read_input_tokens":500,"output_tokens":0}]}}'
EOS
  cat > "$stub/burn" <<'EOS'
#!/bin/sh
echo '{"fleet_cost":{"total":{"usd":10,"unattributed":0,"sessions":2},"by_session":[{"sid":"a","usd":9},{"sid":"b","usd":1}]}}'
EOS
  chmod +x "$stub"/*
  TOKENS_RECALL_CMD="$stub/recall" TOKENS_BURN_CMD="$stub/burn" "$AU" tokens snapshot >/dev/null
  # a: one-shot weighs 1000*0.1 + 20*5 = 200, no skill 50 + 500*0.1 = 100, so $9 splits 6 and 3; b ($1) had no response
  assert_equal "$(snap '[.by_skill[] | [.skill, .spans, .sessions, .responses, .context, .allocated_cost_usd]], .by_skill_unallocated_usd')" $'[["one-shot",1,1,3,1000,6.0],["(no skill)",0,1,2,550,3.0]]\n1.0'
}

@test "snapshot: by skill on the real fixture sums to the day's cost" {
  "$AU" tokens snapshot >/dev/null
  assert_equal "$(snap '[((.by_skill | map(.responses) | add) == .totals.responses), ((((.by_skill | map(.allocated_cost_usd) | add) + .by_skill_unallocated_usd - .totals.cost_usd) | fabs) < 0.01)]')" '[true,true]'
}

@test "snapshot: the six recall cuts come from one tool-output scan" {
  stub="$BATS_TEST_TMPDIR/stub"; mkdir -p "$stub"
  printf '#!/bin/sh\necho "$*" >> "%s/calls"\necho "{\\"totals\\":{\\"turns\\":1},\\"rows\\":{}}"\n' "$stub" > "$stub/recall"
  printf '#!/bin/sh\necho {}\n' > "$stub/burn"
  chmod +x "$stub"/*
  TOKENS_RECALL_CMD="$stub/recall" TOKENS_BURN_CMD="$stub/burn" "$AU" tokens snapshot >/dev/null
  assert_equal "$(grep -c -- '--by' "$stub/calls")" 1
  assert_equal "$(grep -o -- '--by [a-z,-]*' "$stub/calls" | tr '\n' ' ')" '--by project --by model-kind --by command --by session,tool --by session,skill --by tool,filetype '
}

@test "snapshot: each tool splits by file type, its largest 20 kept" {
  stub="$BATS_TEST_TMPDIR/stub"; mkdir -p "$stub"
  rows="$(jq -nc '[range(25) | {key: ["Read", "t\(.)"], calls: 1, chars: (100 - .), carried: 8}] + [{key: ["Bash", "code .rs"], calls: 2, chars: 5, carried: 4}]')"
  printf '#!/bin/sh\necho %s\n' "'{\"totals\":{\"turns\":1},\"rows\":{\"tool,filetype\":$rows}}'" > "$stub/recall"
  printf '#!/bin/sh\necho {}\n' > "$stub/burn"
  chmod +x "$stub"/*
  TOKENS_RECALL_CMD="$stub/recall" TOKENS_BURN_CMD="$stub/burn" "$AU" tokens snapshot >/dev/null
  assert_equal "$(snap '[(.by_tool_filetype.Read | length), .by_tool_filetype.Read[0], .by_tool_filetype.Bash[0].filetype]')" '[20,{"filetype":"t0","calls":1,"chars":100,"carried_tokens":2,"ms":0,"timed":0},"code .rs"]'
}

@test "snapshot: the command cut is trimmed to the top 50 here, since recall is asked for every row" {
  stub="$BATS_TEST_TMPDIR/stub"; mkdir -p "$stub"
  rows="$(jq -nc '[range(55) | {key: "c\(.)", calls: 1, chars: (100 - .), carried: 0}]')"
  printf '#!/bin/sh\necho %s\n' "'{\"totals\":{\"turns\":1},\"rows\":{\"command\":$rows}}'" > "$stub/recall"
  printf '#!/bin/sh\necho {}\n' > "$stub/burn"
  chmod +x "$stub"/*
  TOKENS_RECALL_CMD="$stub/recall" TOKENS_BURN_CMD="$stub/burn" "$AU" tokens snapshot >/dev/null
  assert_equal "$(snap '[(.by_command | length), .by_command[0].head, .by_command[-1].head]')" '[50,"c0","c49"]'
}

@test "snapshot: wall time rides every row, by_tool summing its sessions, and an untimed row reads 0" {
  stub="$BATS_TEST_TMPDIR/stub"; mkdir -p "$stub"
  cat > "$stub/recall" <<'EOS'
#!/bin/sh
echo '{"totals":{"turns":1},"rows":{"command":[{"key":"rg","calls":3,"chars":9,"carried":0,"timed":3,"ms_total":5250},{"key":"ls","calls":1,"chars":1,"carried":0}],"session,tool":[{"key":["a","Bash"],"calls":2,"chars":8,"carried":0,"timed":2,"ms_total":300},{"key":["b","Bash"],"calls":1,"chars":4,"carried":0,"timed":1,"ms_total":700}],"tool,filetype":[{"key":["Read","md"],"calls":1,"chars":5,"carried":0,"timed":1,"ms_total":20}]}}'
EOS
  printf '#!/bin/sh\necho {}\n' > "$stub/burn"
  chmod +x "$stub"/*
  TOKENS_RECALL_CMD="$stub/recall" TOKENS_BURN_CMD="$stub/burn" "$AU" tokens snapshot >/dev/null
  assert_equal "$(snap '[(.by_command | map([.head, .ms, .timed])), (.by_tool[0] | [.ms, .timed]), (.by_tool_filetype.Read[0] | [.ms, .timed])]')" '[[["rg",5250,3],["ls",0,0]],[1000,3],[20,1]]'
}

@test "snapshot: no per-session cost from burn keeps every by_tool field, the allocations null" {
  stub="$BATS_TEST_TMPDIR/stub"; mkdir -p "$stub"
  cat > "$stub/recall" <<'EOS'
#!/bin/sh
echo '{"totals":{"turns":1,"calls":1},"rows":{"project":[],"command":[],"session,tool":[{"key":["a","Bash"],"calls":1,"chars":8,"carried":40}]}}'
EOS
  printf '#!/bin/sh\necho {}\n' > "$stub/burn"
  chmod +x "$stub"/*
  TOKENS_RECALL_CMD="$stub/recall" TOKENS_BURN_CMD="$stub/burn" "$AU" tokens snapshot >/dev/null
  assert_equal "$(snap '[.by_tool[] | [.tool, has("allocated_cost_usd"), .allocated_cost_usd]], .by_tool_unallocated_usd')" $'[["Bash",true,null]]\nnull'
}

@test "snapshot: the burn map keys add up to the totals they split" {
  "$AU" tokens snapshot >/dev/null
  assert_equal "$(snap '[(.context_split | add) == .totals.context, (.cache_write_by_cause | add) == .totals.cache_write]')" '[true,true]'
  assert_equal "$(snap '[(.responses_per_session | keys), (.hook_turns | keys), (.reads | has("read_rule_doc"))]')" '[["count","p50","p90","single"],["stop_feedback","tool_denied"],true]'
}

@test "snapshot: sessions by kind and by account, and json serves the day for day-log" {
  "$AU" tokens snapshot >/dev/null
  assert_equal "$(snap '[(.by_kind | to_entries | map(.value.sessions) | add > 0), (.by_account | length > 0)]')" '[true,true]'
  run "$AU" tokens json --date 2026-01-01
  assert_success
  assert_equal "$(jq -r .date <<<"$output")" 2026-01-01
  run "$AU" tokens json --date 2026-01-02
  assert_failure 1
}

@test "snapshot: the one-line row" {
  "$AU" tokens snapshot >/dev/null
  assert_equal "$(snap '.line')" '"tokens 2026-01-01: 179.0k context over 6 responses, 29.8k/response, carried 0% (2x its size), start median 27.0k, $2.50/merged PR (2), 0 long runs without compaction"'
  assert_equal "$(snap 'has("token_filter") or has("by_method")')" false
}

@test "snapshot: responses per merged PR, chars per call, and the read-discipline counts from tool-calls" {
  "$AU" tokens snapshot >/dev/null
  assert_equal "$(snap '[.responses_per_merged_pr == 3, .tool_chars_per_call, .reads.reads, .locate_read_share]')" '[true,4,0,null]'
  printf '%s' '{"buckets":{"all":{"reads":8,"locate_then_read":4,"reread_same_lines":1,"locate_then_read_ctx":400,"reread_same_lines_ctx":90}},"groups":{"hot_target":[{"key":"~/a.md","calls":3,"ctx":700}]}}' > "$BATS_TEST_TMPDIR/calls.json"
  TOKENS_CALLS_CMD="sh -c 'cat $BATS_TEST_TMPDIR/calls.json' calls" "$AU" tokens snapshot >/dev/null
  assert_equal "$(snap '[.reads.locate_then_read_ctx, .locate_read_share, .reread_share, .hot_targets]')" '[400,0.5,0.125,[{"path":"~/a.md","sessions":3,"ctx":700}]]'
}

@test "snapshot: a source that fails is named, and the rest of the day is still written" {
  TOKENS_BURN_CMD=false run "$AU" tokens snapshot
  assert_success
  assert_equal "$(snap '[.totals.responses, .merged_prs, (.errors | length), (.errors[0] | startswith("burn: "))]')" '[6,null,1,true]'
}

@test "snapshot: no recall totals is a failed run, and the row says unreadable" {
  TOKENS_RECALL_CMD=false run "$AU" tokens snapshot
  assert_failure 1
  assert_line --index 1 --partial 'tokens 2026-01-01: unreadable (recall'
}

@test "snapshot refuses a day that is not over" {
  run "$AU" tokens snapshot --date 2026-01-02
  assert_failure 2
}

@test "line: the newest snapshot's row, or a named day; none is an error" {
  run "$AU" tokens line
  assert_failure 1
  "$AU" tokens snapshot >/dev/null
  run "$AU" tokens line
  assert_success
  assert_output --partial 'tokens 2026-01-01: 179.0k context'
  run "$AU" tokens line --date 2025-12-31
  assert_failure 1
}

# day <date> <context/response> <carried share> <run start median> [<runner start median> <fleet median>]:
# a hand-written snapshot, the ratios both fleet-wide and as the one model and session kind it ran;
# runner sessions default to 17,000 at first turn, the fleet median to 30,000
day() {
  mkdir -p "$TOKENS_DIR"
  jq -n --arg d "$1" --argjson c "$2" --argjson s "$3" --argjson m "$4" --argjson r "${5:-17000}" --argjson f "${6:-30000}" \
    '{date: $d, context_per_response: $c, carried_share: $s, start_context_median: $f, line: "tokens \($d)",
      context_by_model_kind: {"claude-opus-5-5 dispatched": {responses: 6000, context_per_response: $c, carried_share: $s}},
      start_context_by_origin: {run: {sessions: 100, median: $m}, runner: {sessions: 100, median: $r}, ask: {sessions: 2, median: 90000}}}' > "$TOKENS_DIR/$1.json"
}
week() { for d in 25 26 27 28 29 30 31; do day "2025-12-$d" 100000 0.15 40000; done; }

@test "check: within the band of the 7-day median is quiet (negative control)" {
  week; day 2026-01-01 120000 0.17 44000
  run "$AU" tokens check --drift
  assert_success
  assert_output --partial 'carried share (claude-opus-5-5 dispatched) 0.17 vs 7-day median 0.15 (+13%)'
}

@test "check: a rise past the band against the 7-day median trips, naming the number" {
  week; day 2026-01-01 100000 0.3 40000
  run "$AU" tokens check --drift
  assert_failure 1
  assert_output '2026-01-01: worse past 25%: carried share (claude-opus-5-5 dispatched) 0.3 vs 7-day median 0.15 (+100%)'
  day 2026-01-01 127000 0.15 40000
  run "$AU" tokens check --drift
  assert_failure 1
  assert_output --partial 'worse past 25%: context per response (claude-opus-5-5 dispatched) 127,000 vs 7-day median 100,000 (+27%)'
}

@test "check: a drop is an improvement and stays quiet, unless it is past 50% and reads as a broken counter" {
  week; day 2026-01-01 73000 0.15 40000
  run "$AU" tokens check --drift
  assert_success
  assert_output --partial 'context per response (claude-opus-5-5 dispatched) 73,000 vs 7-day median 100,000 (-27%)'
  day 2026-01-01 40000 0.15 40000
  run "$AU" tokens check --drift
  assert_failure 1
  assert_output --partial 'better past 50%, measurement suspect: context per response (claude-opus-5-5 dispatched) 40,000 vs 7-day median 100,000 (-60%)'
}

@test "check: start context drifts per origin, never on a fleet median the mix of origins moved (ar-10126)" {
  # 2026-12-16: the fleet median went 19,278 -> 33,314 (+73%) as full sessions' share rose, each origin flat
  week; day 2026-01-01 100000 0.15 38672 17081 52000
  run "$AU" tokens check --drift
  assert_success
  refute_output --regexp 'start-context median [0-9]'
  assert_output --partial 'start-context median (run) 38,672 vs 7-day median 40,000 (-3%)'
  assert_output --partial 'start-context median (runner) 17,081 vs 7-day median 17,000 (+0%)'
  refute_output --partial '(ask)'
  day 2026-01-01 100000 0.15 52000
  run "$AU" tokens check --drift
  assert_failure 1
  assert_output '2026-01-01: worse past 25%: start-context median (run) 52,000 vs 7-day median 40,000 (+30%)'
}

@test "check: a new model that reads more moves the fleet's ratios, not a model's own, and is no drift (ar-11319)" {
  # 2026-12-21: the 5.6 models arrived, Opus 5.5 stayed flat, and the fleet-wide ratios rose 26% and 35%
  week; day 2026-01-01 102000 0.16 40000
  jq -c '.context_per_response = 126000 | .carried_share = 0.2 | .context_by_model_kind += {
      "claude-opus-5-6 dispatched": {responses: 3402, context_per_response: 150000, carried_share: 0.25},
      "claude-opus-5-5 hand": {responses: 1999, context_per_response: 300000, carried_share: 0.9}}' \
    "$TOKENS_DIR/2026-01-01.json" > "$BATS_TEST_TMPDIR/s"
  mv "$BATS_TEST_TMPDIR/s" "$TOKENS_DIR/2026-01-01.json"
  run "$AU" tokens check --drift
  assert_success
  assert_output --partial 'context per response (claude-opus-5-5 dispatched) 102,000 vs 7-day median 100,000 (+2%)'
  assert_output --partial 'context per response (claude-opus-5-6 dispatched) 150,000 (baseline 0 days)'
  refute_output --partial '(claude-opus-5-5 hand)'
}

@test "check: a snapshot with no start context by origin says so and is not a drift" {
  week; day 2026-01-01 100000 0.15 40000
  jq -c 'del(.start_context_by_origin)' "$TOKENS_DIR/2026-01-01.json" > "$BATS_TEST_TMPDIR/s"
  mv "$BATS_TEST_TMPDIR/s" "$TOKENS_DIR/2026-01-01.json"
  run "$AU" tokens check --drift
  assert_success
  assert_output --partial 'start-context median: no row with 20 sessions'
}

@test "check: fewer than 3 earlier days is a baseline still building, not a drift" {
  day 2025-12-31 100000 0.15 40000; day 2026-01-01 300000 0.6 90000
  run "$AU" tokens check --drift
  assert_success
  assert_output --partial '(baseline 1 days)'
}

@test "check: no snapshot, or a stale one, exits 2 so the watch trips" {
  run "$AU" tokens check
  assert_failure 2
  week
  TOKENS_TODAY=2026-01-05 run "$AU" tokens check
  assert_failure 2
  assert_output --partial 'the token-usage step of the nightly-measure runner stopped'
}

@test "snapshot: the langfuse section is what the reader printed" {
  echo '{"gateway":{"calls":3}}' > "$BATS_TEST_TMPDIR/lf.json"
  TOKENS_LANGFUSE_CMD="sh -c 'cat $BATS_TEST_TMPDIR/lf.json' langfuse" "$AU" tokens snapshot >/dev/null
  assert_equal "$(snap '.langfuse.gateway.calls')" 3
}

@test "snapshot: Langfuse down leaves a null section, a named error and a good exit" {
  TOKENS_LANGFUSE_CMD=false run "$AU" tokens snapshot
  assert_success
  assert_equal "$(snap '[.langfuse, .totals.responses > 0, (.errors | map(select(startswith("langfuse: "))) | length)]')" '[null,true,1]'
}

# check with no flag: the gateway-errors watch runs all three, and any one tripping trips it.
@test "check: no flag runs drift, langfuse and gateway errors, and one tripping trips the whole check" {
  week; day 2026-01-01 100000 0.15 40000
  run "$AU" tokens check
  assert_success
  assert_output --partial 'carried share (claude-opus-5-5 dispatched) 0.15 vs 7-day median 0.15'
  assert_output --partial 'langfuse read ok'
  assert_output --partial 'no gateway figures'
  refute_output --partial 'reason: '
  jq -c '.langfuse = {gateway: {calls: 100, errors: 2, by_error: {BadRequestError: 2}}}' "$TOKENS_DIR/2026-01-01.json" > "$BATS_TEST_TMPDIR/s"
  mv "$BATS_TEST_TMPDIR/s" "$TOKENS_DIR/2026-01-01.json"
  run "$AU" tokens check
  assert_failure 1
  assert_output --partial 'gateway BadRequestError x2'
  assert_output --partial 'carried share (claude-opus-5-5 dispatched) 0.15 vs 7-day median 0.15'
  assert_equal "${lines[-1]}" 'reason: 2026-01-01: gateway BadRequestError x2 (0 other errors, not listed) (exit 1)'
  run "$AU" tokens check --drift
  assert_success
  day 2026-01-01 100000 0.3 40000
  run "$AU" tokens check
  assert_failure 1
  assert_output --partial 'worse past 25%: carried share (claude-opus-5-5 dispatched) 0.3'
  assert_equal "${lines[-1]}" 'reason: 2026-01-01: worse past 25%: carried share (claude-opus-5-5 dispatched) 0.3 vs 7-day median 0.15 (+100%) (exit 1)'
}

# check --langfuse: the read-health watch trips on two nights of a null section in a row.
lf_day() {
  mkdir -p "$TOKENS_DIR"
  jq -n --arg d "$1" --argjson l "$2" --argjson e "$3" '{date: $d, errors: $e, langfuse: $l}' > "$TOKENS_DIR/$1.json"
}
lf_nokey() { mkdir -p "$TOKENS_DIR"; echo "{\"date\":\"$1\",\"errors\":[]}" > "$TOKENS_DIR/$1.json"; }

@test "check --langfuse: two null nights in a row trip, naming both days and the reader's reason" {
  lf_day 2025-12-31 null '["langfuse: no key (rbw langfuse-api)"]'; lf_day 2026-01-01 null '["langfuse: no key (rbw langfuse-api)","recall: x"]'
  run "$AU" tokens check --langfuse
  assert_failure 1
  assert_output 'langfuse unread on 2025-12-31 and 2026-01-01: no key (rbw langfuse-api)'
}

@test "check --langfuse: figures on either night are quiet (negative control)" {
  lf_day 2025-12-31 '{"gateway":{"calls":3}}' '[]'; lf_day 2026-01-01 null '["langfuse: curl exit 7"]'
  run "$AU" tokens check --langfuse
  assert_success
  lf_day 2025-12-31 null '["langfuse: x"]'; lf_day 2026-01-01 '{"gateway":{"calls":3}}' '[]'
  run "$AU" tokens check --langfuse
  assert_success
}

@test "check --langfuse: a gap day or an empty object is not two null nights" {
  lf_day 2025-12-30 null '["langfuse: x"]'; lf_day 2026-01-01 null '["langfuse: x"]'
  run "$AU" tokens check --langfuse
  assert_success
  lf_day 2025-12-31 '{}' '[]'; rm "$TOKENS_DIR/2025-12-30.json"
  run "$AU" tokens check --langfuse
  assert_success
}

@test "check --langfuse: a snapshot from before the reader is not a null night" {
  lf_nokey 2025-12-31; lf_day 2026-01-01 null '["langfuse: x"]'
  run "$AU" tokens check --langfuse
  assert_success
  lf_nokey 2026-01-01
  run "$AU" tokens check --langfuse
  assert_success
}

@test "check --langfuse: one snapshot is not two nights, and no or a stale snapshot still exits 2" {
  lf_day 2026-01-01 null '["langfuse: x"]'
  run "$AU" tokens check --langfuse
  assert_success
  TOKENS_TODAY=2026-01-05 run "$AU" tokens check --langfuse
  assert_failure 2
  rm "$TOKENS_DIR"/*.json
  run "$AU" tokens check --langfuse
  assert_failure 2
}

# check --gateway-errors: a trip-listed error class in the newest snapshot, auth probes quiet.
gw_day() { lf_day "$1" "{\"gateway\":{\"calls\":100,\"errors\":$2,\"by_error\":$3}}" '[]'; }

@test "check --gateway-errors: BadRequestError trips, naming the count and the unlisted rest" {
  gw_day 2026-01-01 12 '{"BadRequestError":8,"HTTPException":4}'
  run "$AU" tokens check --gateway-errors
  assert_failure 1
  assert_output '2026-01-01: gateway BadRequestError x8 (4 other errors, not listed)'
}

@test "check --gateway-errors: auth probes, budget and rate limits are quiet (negative control)" {
  gw_day 2026-01-01 400 '{"HTTPException":300,"KeyNotFoundError":80,"BudgetExceededError":15,"ProxyRateLimitError":5}'
  run "$AU" tokens check --gateway-errors
  assert_success
  assert_output '2026-01-01: no BadRequestError in the gateway errors (400 errors in 100 calls)'
  TOKENS_GATEWAY_TRIP=KeyNotFoundError run "$AU" tokens check --gateway-errors
  assert_failure 1
}

@test "check --gateway-errors: a null langfuse section or no by_error is quiet, only the newest night counts" {
  lf_day 2025-12-31 '{"gateway":{"by_error":{"BadRequestError":5}}}' '[]'; lf_day 2026-01-01 null '["langfuse: x"]'
  run "$AU" tokens check --gateway-errors
  assert_success
  assert_output --partial 'no gateway figures'
  lf_day 2026-01-01 '{"gateway":{"calls":3,"errors":0,"by_error":{}}}' '[]'
  run "$AU" tokens check --gateway-errors
  assert_success
  TOKENS_GATEWAY_MIN=2 run "$AU" tokens check --gateway-errors
  assert_success
}

# A call llm-probe sent (tag probe) probes a route on purpose; free-routes owns what it finds (ar-10126).
gw_probe() { lf_day "$1" "{\"gateway\":{\"calls\":100,\"errors\":$2,\"by_error\":$3,\"probe_by_error\":$4}}" '[]'; }

@test "check --gateway-errors: a BadRequestError from llm-probe alone is quiet and named apart (ar-10126)" {
  gw_probe 2026-01-01 3 '{"BadRequestError":1,"HTTPException":2}' '{"BadRequestError":1}'
  run "$AU" tokens check --gateway-errors
  assert_success
  assert_output '2026-01-01: no BadRequestError in the gateway errors (3 errors in 100 calls; from llm-probe, not counted: BadRequestError x1)'
}

@test "check --gateway-errors: callers' BadRequestErrors still trip beside probe ones, counting only the callers'" {
  gw_probe 2026-01-01 12 '{"BadRequestError":9,"HTTPException":3}' '{"BadRequestError":1}'
  run "$AU" tokens check --gateway-errors
  assert_failure 1
  assert_output '2026-01-01: gateway BadRequestError x8 (4 other errors, not listed; from llm-probe, not counted: BadRequestError x1)'
}

# A resolve watermark after the snapshot's day began: only the live window since the fix counts.
gw_live() {
  printf '#!/bin/sh\necho "$*" > "%s/lf-args"\nprintf %%s %s\n' "$BATS_TEST_TMPDIR" "'$1'" > "$BATS_TEST_TMPDIR/lf"
  chmod +x "$BATS_TEST_TMPDIR/lf"
  export TOKENS_LANGFUSE_CMD="$BATS_TEST_TMPDIR/lf"
}

@test "check --gateway-errors: a fix after the snapshot's day began reads only the window since the fix" {
  gw_day 2026-01-01 12 '{"BadRequestError":8,"HTTPException":4}'
  gw_live '{"gateway":{"calls":50,"errors":2,"by_error":{"HTTPException":2}}}'
  SENTINEL_SINCE=1767268800 run "$AU" tokens check --gateway-errors
  assert_success
  assert_output 'since the fix at 2026-01-01 12:00: no BadRequestError in the gateway errors (2 errors in 50 calls)'
  run cat "$BATS_TEST_TMPDIR/lf-args"
  assert_output --partial '--since 2026-01-01T12:00:00+00:00 --until '
  gw_live '{"gateway":{"calls":50,"errors":3,"by_error":{"BadRequestError":3}}}'
  SENTINEL_SINCE=1767268800 run "$AU" tokens check --gateway-errors
  assert_failure 1
  assert_output 'since the fix at 2026-01-01 12:00: gateway BadRequestError x3 (0 other errors, not listed)'
}

@test "check --gateway-errors: no watermark, or one before the snapshot's day, keeps the snapshot verdict (negative control)" {
  gw_day 2026-01-01 12 '{"BadRequestError":8,"HTTPException":4}'
  gw_live '{"gateway":{"calls":50,"errors":0,"by_error":{}}}'
  SENTINEL_SINCE=0 run "$AU" tokens check --gateway-errors
  assert_failure 1
  assert_output --partial '2026-01-01: gateway BadRequestError x8'
  SENTINEL_SINCE=1767139200 run "$AU" tokens check --gateway-errors
  assert_failure 1
  [ ! -e "$BATS_TEST_TMPDIR/lf-args" ]
}

@test "check --gateway-errors: an unreadable live window is exit 2, never a quiet pass" {
  gw_day 2026-01-01 12 '{"BadRequestError":8}'
  gw_live 'null'
  SENTINEL_SINCE=1767268800 run "$AU" tokens check --gateway-errors
  assert_failure 2
  assert_output --partial 'since the fix at 2026-01-01 12:00: no gateway figures'
  gw_live '{"gateway":{"calls":50,"errors":30000,"by_error":{"HTTPException":20000},"truncated":true}}'
  SENTINEL_SINCE=1767268800 run "$AU" tokens check --gateway-errors
  assert_failure 2
  assert_output --partial 'truncated'
}

@test "check --gateway-errors: a watermark that is not an epoch is ignored, never a crash that reads as a trip" {
  gw_day 2026-01-01 3 '{"HTTPException":3}'
  SENTINEL_SINCE=abc run "$AU" tokens check --gateway-errors
  assert_success
  assert_output '2026-01-01: no BadRequestError in the gateway errors (3 errors in 100 calls)'
}

@test "check --gateway-errors: a zero minimum or an empty class list falls back instead of tripping or crashing" {
  gw_day 2026-01-01 3 '{"HTTPException":3}'
  TOKENS_GATEWAY_MIN=0 run "$AU" tokens check --gateway-errors
  assert_success
  TOKENS_GATEWAY_TRIP= run "$AU" tokens check --gateway-errors
  assert_success
  assert_output --partial 'no BadRequestError'
}

@test "check --gateway-errors: no or a stale snapshot still exits 2, and it combines with --langfuse" {
  gw_day 2026-01-01 1 '{"BadRequestError":1}'
  TOKENS_TODAY=2026-01-05 run "$AU" tokens check --gateway-errors
  assert_failure 2
  run "$AU" tokens check --gateway-errors --langfuse
  assert_failure 1
  assert_output --partial 'langfuse read ok'
  assert_output --partial 'BadRequestError x1'
  rm "$TOKENS_DIR"/*.json
  run "$AU" tokens check --gateway-errors
  assert_failure 2
}

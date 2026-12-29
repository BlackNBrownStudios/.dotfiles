#!/usr/bin/env bats
# claude-acct usage sources (store usage, src/acct/fetch.rs): the Codex and agy rows of sources.conf: rollouts, windows, refusals and their cache.
# claude-acct reads no network: usage is seeded as cache files and curl is stubbed. The setup and stubs every claude_acct_*.bats loads are in claude_acct/common.bash.
# shard-seconds: 29 (estimate from the test count of claude_acct.bats, which main run 46508954763 did not measure; tests/shard.sh reads it until main's table lists this file)

bats_require_minimum_version 1.5.0

load 'common'

@test "sources: codex shows its plan and week, and the keys their dollars, in status --json" {
  src_setup
  week main 30 84
  rollout 1 0 84
  budget sk-lazer key 40 100
  budget sk-res key 5 20
  budget team team 40 100
  run --separate-stderr "$ACCT" status --json
  assert_success
  [ "$(field codex .kind <<<"$output")" = codex ]
  [ "$(field codex .plan <<<"$output")" = plus ]
  [ "$(field codex .week_used <<<"$output")" = 1 ]
  [ "$(field codex .room.ok <<<"$output")" = true ]
  [ "$(field res .usd_used <<<"$output")" = 5 ]
  [ "$(field res .usd_max <<<"$output")" = 20 ]
  [ "$(field res .paced <<<"$output")" = false ]
  [ "$(field res .parent <<<"$output")" = lazer ]
  [ "$(field res .room.ok <<<"$output")" = true ]
  [ "$(field lazer .usd_used <<<"$output")" = 40 ]
  # the Claude row is untouched by the sources beside it
  [ "$(field main .kind <<<"$output")" = claude ]
}

@test "sources: a rollout with the week spent gives no room, reason capped" {
  src_setup
  rollout 100 40 84
  run --separate-stderr "$ACCT" status --json
  assert_success
  [ "$(field codex .room.ok <<<"$output")" = false ]
  [ "$(field codex .room.reason <<<"$output")" = capped ]
  run --separate-stderr "$ACCT" room --source codex
  assert_failure 1
}

# agy_setup -- src_setup plus an agy row on the gemini group and an agy stub that answers /usage
# from $SANDBOX/agy.json (exit $SANDBOX/agy.rc, 0 when absent) and records its argv.
agy_setup() {
  src_setup
  echo "agy     agy           gemini      reserve=5" >> "$CLAUDE_ACCT_SOURCES"
  cat > "$SANDBOX/bin/agy" <<'EOS'
#!/usr/bin/env bash
echo "$*" >> "$SANDBOX/agy.argv"
cat "$SANDBOX/agy.json"
exit "$(cat "$SANDBOX/agy.rc" 2>/dev/null || echo 0)"
EOS
  chmod +x "$SANDBOX/bin/agy"
}

# agy_usage <gemini week remaining> <gemini 5h remaining> <hours until the week resets> -- the shape of
# the real /usage answer (tests/fixtures/harness-contract/agy-usage.json, 2026-11-19) with the
# gemini group's buckets set, the other groups untouched, and the cached reading dropped
agy_usage() {
  jq -c --argjson w "$1" --argjson s "$2" --arg wr "$(date -u -d "@$((NOW + $3 * 3600))" +%FT%TZ)" \
     --arg sr "$(date -u -d "@$((NOW + 3600))" +%FT%TZ)" \
     '.command.data.groups |= map(.buckets |= map(
        if .id == "gemini-weekly" then .remaining_fraction = $w | .reset_time = $wr
        elif .id == "gemini-5h" then .remaining_fraction = $s | .reset_time = $sr else . end))' \
     "$REPO_ROOT/tests/fixtures/harness-contract/agy-usage.json" > "$SANDBOX/agy.json"
  rm -f "$XDG_CACHE_HOME/claude-acct/agy.json"
}

@test "sources: agy reads its group's week and 5h from agy -p /usage, and has room on pace" {
  agy_setup
  agy_usage 0.7 0.94 84
  run --separate-stderr "$ACCT" status --json
  assert_success
  [ "$(field agy .kind <<<"$output")" = agy ]
  [ "$(field agy .state <<<"$output")" = ok ]
  [ "$(field agy .week_used <<<"$output")" = 30 ]
  [ "$(field agy .five_hour <<<"$output")" = 6 ]
  [ "$(field agy .paced <<<"$output")" = true ]
  [ "$(field agy .room.ok <<<"$output")" = true ]
  grep -qF -- '--output-format json -p /usage' "$SANDBOX/agy.argv"
  # the 3p group (100% left) is not the gemini source's: a spent 3p week leaves it alone
  jq '.command.data.groups |= map(.buckets |= map(if .id == "3p-weekly" then .remaining_fraction = 0 else . end))' \
    "$SANDBOX/agy.json" > "$SANDBOX/agy.3p" && mv "$SANDBOX/agy.3p" "$SANDBOX/agy.json"
  rm -f "$XDG_CACHE_HOME/claude-acct/agy.json"
  run --separate-stderr "$ACCT" status --json
  [ "$(field agy .room.ok <<<"$output")" = true ]
}

@test "sources: agy-3p reads the Claude and GPT group, and each agy source is gated on its own week alone (ar-3990)" {
  agy_setup
  echo "agy-3p  agy           3p          reserve=5" >> "$CLAUDE_ACCT_SOURCES"
  agy_usage 0.7 0.94 84
  jq --arg wr "$(date -u -d "@$((NOW + 84 * 3600))" +%FT%TZ)" \
    '.command.data.groups |= map(.buckets |= map(if .id == "3p-weekly" then .remaining_fraction = 0.8 | .reset_time = $wr else . end))' \
    "$SANDBOX/agy.json" > "$SANDBOX/agy.x" && mv "$SANDBOX/agy.x" "$SANDBOX/agy.json"
  run --separate-stderr "$ACCT" status --json
  assert_success
  [ "$(field agy-3p .kind <<<"$output")" = agy ]
  [ "$(field agy-3p .state <<<"$output")" = ok ]
  [ "$(field agy-3p .week_used <<<"$output")" = 20 ]
  [ "$(field agy .week_used <<<"$output")" = 30 ]
  [ "$(field agy-3p .room.ok <<<"$output")" = true ]
  # a spent 3p week refuses the 3p source only: the gemini source keeps its room
  jq '.command.data.groups |= map(.buckets |= map(if .id == "3p-weekly" then .remaining_fraction = 0 else . end))' \
    "$SANDBOX/agy.json" > "$SANDBOX/agy.x" && mv "$SANDBOX/agy.x" "$SANDBOX/agy.json"
  rm -f "$XDG_CACHE_HOME/claude-acct/agy.json" "$XDG_CACHE_HOME/claude-acct/agy-3p.json"
  run --separate-stderr "$ACCT" room --source agy-3p
  assert_failure 1
  run --separate-stderr "$ACCT" status --json
  [ "$(field agy-3p .room.reason <<<"$output")" = capped ]
  [ "$(field agy .room.ok <<<"$output")" = true ]
}

@test "sources: agy reads unread, and refuses a start, when /usage fails or names no bucket of its stem" {
  agy_setup
  agy_usage 0.7 0.94 84
  echo 124 > "$SANDBOX/agy.rc"   # a logged-out agy waits for a login and is killed by the timeout
  run --separate-stderr "$ACCT" status --json
  [ "$(field agy .state <<<"$output")" = unread ]
  [ "$(field agy .room.ok <<<"$output")" = false ]
  [[ "$stderr" == *'agy: /usage failed or timed out (exit 124)'* ]]
  # the failure is remembered for TTL: the next status waits on no second agy, and still reads unread
  rm "$SANDBOX/agy.rc"
  run --separate-stderr "$ACCT" status --json
  [ "$(field agy .state <<<"$output")" = unread ]
  [ "$(wc -l < "$SANDBOX/agy.argv")" -eq 1 ]
  [[ "$stderr" == *'s ago; retried after'* ]]
  rm "$XDG_CACHE_HOME/claude-acct/agy-gemini.failed"
  sed -i 's/ gemini / nope /' "$CLAUDE_ACCT_SOURCES"
  run --separate-stderr "$ACCT" status --json
  [ "$(field agy .state <<<"$output")" = unread ]
  [[ "$stderr" == *'no bucket nope-weekly'* ]]
  # negative control: the same answer read through its own stem is ok
  sed -i 's/ nope / gemini /' "$CLAUDE_ACCT_SOURCES"
  run --separate-stderr "$ACCT" status --json
  [ "$(field agy .state <<<"$output")" = ok ]
}

@test "sources: the codex reading is cached for the TTL like every other kind" {
  src_setup
  rollout 40 10 84
  run --separate-stderr "$ACCT" status --json
  [ "$(field codex .week_used <<<"$output")" = 40 ]
  # a newer rollout behind the cache's back is not read until the cache is older than the TTL
  local f="$BATS_TEST_TMPDIR/codex/2026/11/rollout-a.jsonl"
  sed -i 's/"used_percent":40/"used_percent":70/' "$f"
  touch -d "@$NOW" "$f"    # sed restamps it at the real time, outside the week of $NOW
  run --separate-stderr "$ACCT" status --json
  [ "$(field codex .week_used <<<"$output")" = 40 ]
  CLAUDE_ACCT_TTL=0 run --separate-stderr "$ACCT" status --json
  [ "$(field codex .week_used <<<"$output")" = 70 ]
}

@test "sources: a codex refusal dated after the cached reading is read at once; a newer reading or an older refusal waits for the TTL" {
  src_setup
  rollout 40 10 84
  run --separate-stderr "$ACCT" room --source codex
  assert_success
  # codex_log drops the cache, so each step puts the 40% one back, dated by $NOW rather than the
  # wall clock; from here a fresh read refuses (the week reads 100%), so only the cache says room
  local cache="$XDG_CACHE_HOME/claude-acct/codex.json" d="$BATS_TEST_TMPDIR/codex/2026/11"
  cp "$cache" "$BATS_TEST_TMPDIR/codex-cache"
  keep_cache() { cp "$BATS_TEST_TMPDIR/codex-cache" "$cache"; touch -d "@$((NOW - 60))" "$cache"; }
  sed -i 's/"used_percent":40/"used_percent":100/' "$d/rollout-a.jsonl"; touch -d "@$NOW" "$d/rollout-a.jsonl"
  keep_cache
  CLAUDE_ACCT_TTL=999999999 run --separate-stderr "$ACCT" room --source codex
  assert_success
  # a file written since the cache whose refusal is older than it keeps the cache
  codex_refused "$d/rollout-c.jsonl" $((NOW - 120)); touch -d "@$NOW" "$d/rollout-c.jsonl"; keep_cache
  CLAUDE_ACCT_TTL=999999999 run --separate-stderr "$ACCT" room --source codex
  assert_success
  # a refusal after it does not: the next start reads the source again and is refused
  codex_refused "$d/rollout-d.jsonl" $((NOW + 1)); keep_cache
  CLAUDE_ACCT_TTL=999999999 run --separate-stderr "$ACCT" room --source codex
  assert_failure 1
}

# Reads the shipped sources file on purpose: the human, 2026-12-08 (ar-8419), cost and machine load are the
# only caps, so the shipped codex row carries no session count and its weekly pace alone stops starts.
@test "sources: the shipped codex row has no live-session cap; many live starts leave room while its week has it" {
  export CLAUDE_ACCT_NOW=$NOW CLAUDE_ACCT_SOURCES="$REPO_ROOT/.config/claude-acct/sources" CLAUDE_ACCT_HOST=cachyos-x8664-main
  export CLAUDE_ACCT_HARNESSES="$SANDBOX/harnesses.json"
  echo '{"gateway":{"url":"http://gw.test"},"harnesses":{"codex":{"source":"codex"}}}' > "$CLAUDE_ACCT_HARNESSES"
  mkdir -p "$HOME/.codex/sessions/2026/11"
  printf '{"payload":{"type":"token_count","rate_limits":{"plan_type":"plus","primary":{"used_percent":1,"window_minutes":300,"resets_at":%s},"secondary":{"used_percent":1,"window_minutes":10080,"resets_at":%s},"rate_limit_reached_type":null}}}\n' \
    $((NOW + 3600)) $((NOW + 84 * 3600)) | codex_log "$HOME/.codex/sessions/2026/11/rollout-a.jsonl"
  week main 30 84
  # queue_running <n>: the queue holds n running codex items (lives.rs running_agents counts them)
  queue_running() {
    local i items=()
    for ((i = 1; i <= $1; i++)); do items+=("$(item "c$i" codex running)"); done
    queue_items "${items[@]}"
  }
  queue_running 1
  run --separate-stderr "$ACCT" status --json
  assert_success
  [ "$(field codex .max_live <<<"$output")" = null ]
  # twenty live, past the old hand-set 6: no count refuses them; only the week's pace and burn may
  queue_running 20
  run --separate-stderr "$ACCT" status --json
  assert_success
  [ "$(field codex .live <<<"$output")" = 20 ]
  [ "$(field codex '.room.reasons | index("max_live") == null' <<<"$output")" = true ]
}

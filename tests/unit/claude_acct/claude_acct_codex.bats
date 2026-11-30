#!/usr/bin/env bats
# claude-acct usage sources (lib/usage.sh): the Codex and agy rows of sources.conf: rollouts, windows, refusals and their cache.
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

@test "sources: a codex week inside its own reserve is refused for reserve, not capped" {
  src_setup
  rollout 96 0 84
  run --separate-stderr "$ACCT" status --json
  [ "$(field codex .room.ok <<<"$output")" = false ]
  [ "$(field codex .room.reason <<<"$output")" = reserve ]
}

@test "sources: the fleet line sums Claude accounts only, a codex point is another budget" {
  # 2026-11-09: codex in the sum read 1.6/h vs 1.7/h, carries ~52; Claude alone was 1.3 vs 1.15.
  src_setup
  week main 80 84   # 10 above the reserve over 84h: 0.12 an hour
  rollout 1 0 84    # codex: 99 left, 1.18 an hour, which the old sum added
  run --separate-stderr "$ACCT" status
  assert_success
  assert_line --regexp '^codex '
  assert_line --regexp '^fleet: 0 live \(0 working\), burn 0/h vs 0\.1/h sustainable .*, lasts to the resets, '
}

# The shape of a real Pro rollout (2026-11-09 12:29, plan_type prolite): the week is primary and
# there is no 5h window. pro_rollout <week-used%> <hours-until-week-reset> [window minutes]
pro_rollout() {
  printf '{"payload":{"type":"token_count","rate_limits":{"limit_id":"codex","limit_name":null,"primary":{"used_percent":%s,"window_minutes":%s,"resets_at":%s},"secondary":null,"credits":{"has_credits":false,"unlimited":false,"balance":"0"},"plan_type":"prolite","rate_limit_reached_type":null}}}\n' \
    "$1" "${3:-10080}" "$((NOW + $2 * 3600))" | codex_log "$BATS_TEST_TMPDIR/codex/2026/11/rollout-a.jsonl"
}

@test "sources: a Pro rollout's primary week reads as the week, with no 5h window" {
  src_setup
  pro_rollout 30 84
  run --separate-stderr "$ACCT" status --json
  assert_success
  [ "$(field codex .plan <<<"$output")" = prolite ]
  [ "$(field codex .week_used <<<"$output")" = 30 ]
  [ "$(field codex .five_hour <<<"$output")" = null ]
  [ "$(field codex .room.ok <<<"$output")" = true ]
  # negative control: past its pace line, the week is paced (before, it sat under 5H, never paced)
  pro_rollout 90 84
  run --separate-stderr "$ACCT" status --json
  [ "$(field codex .room.ok <<<"$output")" = false ]
  [ "$(field codex '.room.reasons | index("pace") != null' <<<"$output")" = true ]
}

# agy_setup -- src_setup plus an agy row on the gemini group and an agy stub that answers /usage
# from $SANDBOX/agy.json (exit $SANDBOX/agy.rc, 0 when absent) and records its argv.
agy_setup() {
  src_setup
  echo "agy     agy           gemini      reserve=5 max_live=2" >> "$CLAUDE_ACCT_SOURCES"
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
  echo "agy-3p  agy           3p          reserve=5 max_live=2" >> "$CLAUDE_ACCT_SOURCES"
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

@test "sources: an agy week at 0 remaining is reached and refuses a start, reason capped" {
  agy_setup
  agy_usage 0 0.5 84
  run --separate-stderr "$ACCT" status --json
  [ "$(field agy .reached <<<"$output")" = true ]
  [ "$(field agy .room.ok <<<"$output")" = false ]
  [ "$(field agy .room.reason <<<"$output")" = capped ]
  run --separate-stderr "$ACCT" room --source agy
  assert_failure 1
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

@test "sources: an agy group with no weekly bucket, or a bucket with no number left, reads unread, never unpaced room" {
  agy_setup
  agy_usage 0.7 0.94 84
  jq '.command.data.groups |= map(.buckets |= map(select(.id != "gemini-weekly")))' "$SANDBOX/agy.json" > "$SANDBOX/agy.x" && mv "$SANDBOX/agy.x" "$SANDBOX/agy.json"
  run --separate-stderr "$ACCT" status --json
  [ "$(field agy .state <<<"$output")" = unread ]
  [ "$(field agy .room.ok <<<"$output")" = false ]
  [[ "$stderr" == *'no bucket gemini-weekly'* ]]
  agy_usage 0.7 0.94 84
  rm -f "$XDG_CACHE_HOME/claude-acct/agy-gemini.failed"
  jq '.command.data.groups |= map(.buckets |= map(if .id == "gemini-5h" then del(.remaining_fraction) else . end))' "$SANDBOX/agy.json" > "$SANDBOX/agy.x" && mv "$SANDBOX/agy.x" "$SANDBOX/agy.json"
  run --separate-stderr "$ACCT" status --json
  [ "$(field agy .state <<<"$output")" = unread ]
  [[ "$stderr" == *'a bucket of gemini with no remaining_fraction'* ]]
}

@test "sources: a codex window of a length it does not know is unread, not guessed" {
  src_setup
  pro_rollout 30 84 1440
  run --separate-stderr "$ACCT" status --json
  [ "$(field codex .state <<<"$output")" = unread ]
  [ "$(field codex .room.ok <<<"$output")" = false ]
}

@test "sources: a codex week logged as 10081 minutes is still the week" {
  src_setup
  pro_rollout 30 84 10081
  run --separate-stderr "$ACCT" status --json
  [ "$(field codex .state <<<"$output")" = ok ]
  [ "$(field codex .week_used <<<"$output")" = 30 ]
}

@test "sources: a codex window with no length is unread, and the stderr names it" {
  src_setup
  printf '{"payload":{"type":"token_count","rate_limits":{"limit_id":"codex","plan_type":"plus","primary":{"used_percent":10,"window_minutes":300,"resets_at":%s},"secondary":{"used_percent":40,"resets_at":%s}}}}\n' \
    "$((NOW + 3600))" "$((NOW + 84 * 3600))" | codex_log "$BATS_TEST_TMPDIR/codex/2026/11/rollout-a.jsonl"
  run --separate-stderr "$ACCT" status --json
  [ "$(field codex .state <<<"$output")" = unread ]
  [[ "$stderr" == *"unknown length [300,null]"* ]]
}

@test "sources: a codex record with only a 5h window has no week reading" {
  src_setup
  printf '{"payload":{"type":"token_count","rate_limits":{"limit_id":"codex","plan_type":"plus","primary":{"used_percent":20,"window_minutes":300,"resets_at":%s},"secondary":null}}}\n' \
    "$((NOW + 3600))" | codex_log "$BATS_TEST_TMPDIR/codex/2026/11/rollout-a.jsonl"
  run --separate-stderr "$ACCT" status --json
  [ "$(field codex .five_hour <<<"$output")" = 20 ]
  [ "$(field codex .week_used <<<"$output")" = null ]
}

@test "sources: a windowed record of another limit_id is not the plan's usage" {
  src_setup
  rollout 40 10 84
  printf '{"payload":{"type":"token_count","rate_limits":{"limit_id":"premium","plan_type":"plus","primary":{"used_percent":95,"window_minutes":300,"resets_at":%s},"secondary":null,"rate_limit_reached_type":null}}}\n' \
    "$((NOW + 3600))" | codex_log -a "$BATS_TEST_TMPDIR/codex/2026/11/rollout-a.jsonl"
  run --separate-stderr "$ACCT" status --json
  [ "$(field codex .week_used <<<"$output")" = 40 ]
  [ "$(field codex .five_hour <<<"$output")" = 10 ]
}

@test "sources: codex reads the last record with a window, past a windowless premium one" {
  src_setup
  rollout 40 10 84
  printf '{"payload":{"type":"token_count","rate_limits":{"limit_id":"premium","plan_type":"plus","primary":null,"secondary":null,"rate_limit_reached_type":null}}}\n' \
    | codex_log -a "$BATS_TEST_TMPDIR/codex/2026/11/rollout-a.jsonl"
  run --separate-stderr "$ACCT" status --json
  assert_success
  [ "$(field codex .state <<<"$output")" = ok ]
  [ "$(field codex .week_used <<<"$output")" = 40 ]
}

@test "sources: codex skips a newer rollout with no windowed record, and a torn last line" {
  src_setup
  rollout 40 10 84
  local d="$BATS_TEST_TMPDIR/codex/2026/11"
  printf '{"payload":{"type":"token_count","rate_limits":{"limit_id":"premium","primary":null,"secondary":null}}}\n{"payload":{"rate_limits":{"prim' \
    | codex_log "$d/rollout-b.jsonl"
  touch -d "@$((NOW - 3600))" "$d/rollout-a.jsonl"
  run --separate-stderr "$ACCT" status --json
  assert_success
  [ "$(field codex .state <<<"$output")" = ok ]
  [ "$(field codex .week_used <<<"$output")" = 40 ]
}

@test "sources: codex reads past a run of windowless rollouts, however long" {
  src_setup
  rollout 40 10 84
  local d="$BATS_TEST_TMPDIR/codex/2026/11" i
  touch -d "@$((NOW - 7200))" "$d/rollout-a.jsonl"
  for i in $(seq 1 25); do
    printf '{"payload":{"type":"token_count","rate_limits":{"limit_id":"premium","primary":null,"secondary":null}}}\n' \
      | codex_log "$d/rollout-windowless-$i.jsonl"
  done
  run --separate-stderr "$ACCT" status --json
  assert_success
  [ "$(field codex .state <<<"$output")" = ok ]
  [ "$(field codex .week_used <<<"$output")" = 40 ]
}

@test "sources: codex with no windowed record in any rollout is unread" {
  src_setup
  printf '{"payload":{"type":"token_count","rate_limits":{"limit_id":"premium","primary":null,"secondary":null}}}\n' \
    | codex_log "$BATS_TEST_TMPDIR/codex/2026/11/rollout-a.jsonl"
  run --separate-stderr "$ACCT" status --json
  [ "$(field codex .state <<<"$output")" = unread ]
}

@test "sources: codex reads only rollouts of the last week, and an idle one reads unused" {
  src_setup
  rollout 40 10 84
  local f="$BATS_TEST_TMPDIR/codex/2026/11/rollout-a.jsonl"
  touch -d "@$((NOW - 604800 - 60))" "$f"
  run --separate-stderr "$ACCT" status --json
  assert_success
  [ "$(field codex .state <<<"$output")" = ok ]
  [ "$(field codex .week_used <<<"$output")" = 0 ]
  [ "$(field codex .plan <<<"$output")" = null ]
  [ "$(field codex .room.ok <<<"$output")" = true ]
  # negative control: the same rollout a minute inside the week is read
  touch -d "@$((NOW - 604800 + 60))" "$f"
  rm -f "$XDG_CACHE_HOME/claude-acct/codex.json"
  run --separate-stderr "$ACCT" status --json
  [ "$(field codex .week_used <<<"$output")" = 40 ]
}

@test "sources: codex with no sessions dir is unread" {
  src_setup
  rm -rf "$BATS_TEST_TMPDIR/codex"
  run --separate-stderr "$ACCT" status --json
  [ "$(field codex .state <<<"$output")" = unread ]
}

@test "sources: a codex refusal holds until its window can reset, then the next run is the probe" {
  src_setup
  rollout 40 10 84                       # the 5h window resets at NOW+1h
  local d="$BATS_TEST_TMPDIR/codex/2026/11"
  touch -d "@$((NOW - 7200))" "$d/rollout-a.jsonl"
  codex_refused "$d/rollout-b.jsonl" $((NOW - 3600))
  # past that reset, the refusal is spent and the window reads unused
  CLAUDE_ACCT_NOW=$((NOW + 7200)) run --separate-stderr "$ACCT" status --json
  [ "$(field codex .five_hour <<<"$output")" = 0 ]
  [ "$(field codex .reached <<<"$output")" = false ]
  [ "$(field codex .room.ok <<<"$output")" = true ]
  # refused again after that reset: no logged reset follows it, so it holds one 5h window
  codex_refused "$d/rollout-b.jsonl" $((NOW + 5400))
  CLAUDE_ACCT_NOW=$((NOW + 7200)) run --separate-stderr "$ACCT" status --json
  [ "$(field codex .five_hour <<<"$output")" = 100 ]
  [ "$(field codex .five_hour_resets <<<"$output")" = $((NOW + 5400 + 18000)) ]
  [ "$(field codex .room.reason <<<"$output")" = capped ]
}

@test "sources: a Pro refusal holds the week, its only window" {
  src_setup
  pro_rollout 60 84
  local d="$BATS_TEST_TMPDIR/codex/2026/11"
  touch -d "@$((NOW - 7200))" "$d/rollout-a.jsonl"
  codex_refused "$d/rollout-b.jsonl" $((NOW - 3600))
  run --separate-stderr "$ACCT" status --json
  [ "$(field codex .week_used <<<"$output")" = 100 ]
  [ "$(field codex .five_hour <<<"$output")" = null ]
  [ "$(field codex .room.reason <<<"$output")" = capped ]
}

@test "sources: codex refusals with no reading in the week read reached, not unread" {
  src_setup
  codex_refused "$BATS_TEST_TMPDIR/codex/2026/11/rollout-a.jsonl" $((NOW - 600))
  run --separate-stderr "$ACCT" status --json
  assert_success
  [ "$(field codex .state <<<"$output")" = ok ]
  [ "$(field codex .reached <<<"$output")" = true ]
  [ "$(field codex .week_used <<<"$output")" = null ]
  [ "$(field codex .room.reason <<<"$output")" = capped ]
}

@test "sources: codex refusals with no reading lapse after the shortest window, and an undated one is unread" {
  src_setup
  codex_refused "$BATS_TEST_TMPDIR/codex/2026/11/rollout-a.jsonl" $((NOW - 5 * 3600 - 60))
  run --separate-stderr "$ACCT" status --json
  [ "$(field codex .reached <<<"$output")" = false ]
  [ "$(field codex .room.ok <<<"$output")" = true ]
  # a refusal Codex logged with no time cannot be held to any reset, so it blocks
  printf '{"payload":{"type":"task_complete","error":{"codex_error_info":"usage_limit_exceeded"}}}\n' \
    | codex_log "$BATS_TEST_TMPDIR/codex/2026/11/rollout-b.jsonl"
  run --separate-stderr "$ACCT" status --json
  [ "$(field codex .state <<<"$output")" = unread ]
  [[ "$stderr" == *"a refusal with no time"* ]]
}

@test "sources: a codex refusal in an older file still counts when it is newer than the reading" {
  # Two concurrent runs: A is refused at NOW-1h and stops; B logged its last reading at NOW-2h and
  # kept writing other events, so its file is the newer one.
  src_setup
  local d="$BATS_TEST_TMPDIR/codex/2026/11"
  codex_refused "$d/rollout-a.jsonl" $((NOW - 3600))
  printf '{"timestamp":"%s","payload":{"type":"token_count","rate_limits":{"limit_id":"codex","plan_type":"plus","primary":{"used_percent":10,"window_minutes":300,"resets_at":%s},"secondary":{"used_percent":40,"window_minutes":10080,"resets_at":%s},"rate_limit_reached_type":null}}}\n{"timestamp":"x","payload":{"type":"agent_message"}}\n' \
    "$(date -u -d "@$((NOW - 7200))" +%FT%T.000Z)" $((NOW + 3600)) $((NOW + 84 * 3600)) | codex_log "$d/rollout-b.jsonl" $((NOW - 600))
  run --separate-stderr "$ACCT" status --json
  [ "$(field codex .five_hour <<<"$output")" = 100 ]
  [ "$(field codex .room.reason <<<"$output")" = capped ]
}

@test "sources: a torn last line does not hide the codex reading before it" {
  src_setup
  rollout 40 10 84
  printf '{"payload":{"rate_limits":{"prim' | codex_log -a "$BATS_TEST_TMPDIR/codex/2026/11/rollout-a.jsonl"
  run --separate-stderr "$ACCT" status --json
  [ "$(field codex .state <<<"$output")" = ok ]
  [ "$(field codex .week_used <<<"$output")" = 40 ]
}

@test "sources: a codex sessions tree that cannot be listed is unread, never idle" {
  src_setup
  local d="$BATS_TEST_TMPDIR/codex/2026/11"
  rollout 40 10 84
  chmod 000 "$d"
  run --separate-stderr "$ACCT" status --json
  chmod 755 "$d"
  [ "$(field codex .state <<<"$output")" = unread ]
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

# Reads the shipped sources file on purpose: parallel codex starts drain a plan window, so the shipped
# codex row must carry a live cap. The number is provisional (rules.jsonl), so this reads it.
@test "sources: the shipped codex row caps live starts at its max_live" {
  export CLAUDE_ACCT_NOW=$NOW CLAUDE_ACCT_SOURCES="$REPO_ROOT/.config/claude-acct/sources" CLAUDE_ACCT_HOST=cachyos-x8664-main
  export CLAUDE_ACCT_HARNESSES="$SANDBOX/harnesses.json"
  echo '{"gateway":{"url":"http://gw.test"},"harnesses":{"codex":{"source":"codex"}}}' > "$CLAUDE_ACCT_HARNESSES"
  mkdir -p "$HOME/.codex/sessions/2026/11"
  printf '{"payload":{"type":"token_count","rate_limits":{"plan_type":"plus","primary":{"used_percent":1,"window_minutes":300,"resets_at":%s},"secondary":{"used_percent":1,"window_minutes":10080,"resets_at":%s},"rate_limit_reached_type":null}}}\n' \
    $((NOW + 3600)) $((NOW + 84 * 3600)) | codex_log "$HOME/.codex/sessions/2026/11/rollout-a.jsonl"
  week main 30 84
  # agent-queue answers only the call source_live makes, with n running codex items
  queue_running() {
    printf '#!/usr/bin/env bash\n[[ "$*" == "list --json --state running" ]] || exit 2\nfor i in $(seq 1 %s); do echo "{\\"slug\\":\\"c$i\\",\\"agent\\":\\"codex\\"}"; done\n' "$1" > "$SANDBOX/bin/agent-queue"
    chmod +x "$SANDBOX/bin/agent-queue"
  }
  queue_running 1
  run --separate-stderr "$ACCT" status --json
  assert_success
  cap=$(field codex .max_live <<<"$output")
  [[ "$cap" =~ ^[1-9][0-9]*$ ]]
  # one under the cap: the next start has room
  queue_running $((cap - 1))
  run --separate-stderr "$ACCT" status --json
  assert_success
  [ "$(field codex .live <<<"$output")" = $((cap - 1)) ]
  [ "$(field codex .room.ok <<<"$output")" = true ]
  # at the cap: the next start waits, with weeks of allowance left
  queue_running "$cap"
  run --separate-stderr "$ACCT" status --json
  assert_success
  [ "$(field codex .live <<<"$output")" = "$cap" ]
  [ "$(field codex .room.ok <<<"$output")" = false ]
  [ "$(field codex '.room.reasons | index("max_live") != null' <<<"$output")" = true ]
}

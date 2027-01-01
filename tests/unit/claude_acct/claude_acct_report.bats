#!/usr/bin/env bats
# claude-acct report (the fleet crate, src/acct/cli.rs): the room verdict, status, textfile, live sessions and burn, and pace.conf, the one source of the pace rule.
# claude-acct reads no network: usage is seeded as cache files and curl is stubbed. The setup and stubs every claude_acct_*.bats loads are in claude_acct/common.bash.

bats_require_minimum_version 1.5.0

load 'common'

@test "status: a table row per account, with email and 24h dollars from Prometheus" {
  export CLAUDE_ACCT_NOW=$NOW
  week main 30 84
  week alt 80 84
  echo '{"oauthAccount":{"emailAddress":"m@x"}}' > "$HOME/.claude.json"
  echo '{"oauthAccount":{"emailAddress":"a@x"}}' > "$ALT/.claude.json"
  printf '#!/usr/bin/env bash\necho %s\n' "'{\"status\":\"success\",\"data\":{\"result\":[{\"metric\":{\"user_email\":\"m@x\"},\"value\":[0,\"600.4\"]}]}}'" > "$SANDBOX/bin/curl"
  run "$ACCT" status
  assert_success
  assert_line --regexp '^main +- +30% +50% +.*\$600 +0 +0\.83 +now +ok +claude +m@x$'
  assert_line --regexp '^alt +- +80% +50% +.*\$0 +0 +0\.24 +[A-Z][a-z]{2} [0-9:]{5} +pace +claude +a@x$'
}

@test "textfile: publishes each account, marks a failed read, and leaves no temp file" {
  export CLAUDE_ACCT_NOW=$NOW
  week main 30 84
  mkdir -p "$SANDBOX/tf"
  rm -f "$XDG_CACHE_HOME/claude-acct/alt.json"
  # a session another machine runs counts, from the fleet state document
  echo '{"generated_epoch":9999999999,"silent":[],"sessions":[{"host":"b","account":"main","harness":"claude","activity":"busy","idle_min":0,"model":"opus"}]}' > "$FLEET_STATE_FILE"
  run "$ACCT" textfile "$SANDBOX/tf"
  assert_success
  run cat "$SANDBOX/tf/claude_acct.prom"
  assert_line 'claude_account_read_ok{account="main",kind="claude"} 1'
  assert_line 'claude_account_week_used_percent{account="main",kind="claude"} 30'
  assert_line 'claude_account_week_gone_percent{account="main",kind="claude"} 50'
  assert_line 'claude_account_room{account="main",kind="claude"} 1'
  refute_line --partial 'over_pace'
  assert_line 'claude_account_working_cost{account="main",kind="claude"} 1'
  refute_line --partial 'five_hour'
  assert_line 'claude_account_read_ok{account="alt",kind="claude"} 0'
  refute_line --partial 'week_used_percent{account="alt",kind="claude"}'
  # negative control: an unread account publishes no burn or pace figure
  refute_line --regexp '(burn|sustain|on_pace).*account="alt"'
  assert_line --regexp '^claude_account_sustain_points_per_hour\{account="main",kind="claude"\} 0\.833'
  [ -z "$(find "$SANDBOX/tf" -name '.claude_acct*')" ]
  # negative control: with no document the count is short, so no working cost is published
  rm "$FLEET_STATE_FILE"
  run "$ACCT" textfile "$SANDBOX/tf"
  assert_output --partial 'no working cost published: no state document at'
  run cat "$SANDBOX/tf/claude_acct.prom"
  refute_line --partial 'working_cost'
}

@test "room: the emptier account under pace wins; main prints empty, alt its dir" {
  export CLAUDE_ACCT_NOW=$NOW
  week main 40 84
  week alt 20 84
  run --separate-stderr "$ACCT" room
  assert_success
  assert_output "$ALT"
  week main 10 84
  run --separate-stderr "$ACCT" room
  assert_success
  assert_output ''
}

@test "room: over pace on both accounts is exit 1" {
  export CLAUDE_ACCT_NOW=$NOW
  week main 70 84
  week alt 60 84
  run --separate-stderr "$ACCT" room
  assert_failure 1
  [[ "$stderr" == *'no account has room'* ]]
}

@test "room: the machine-mode level scales slack and reserve; pick, which cl uses, does not move" {
  export CLAUDE_ACCT_NOW=$NOW TZ=UTC
  week main 96 50
  week alt 13 152   # 1 point under mid's 5 of slack
  run --separate-stderr "$ACCT" pick
  local mid_pick="$output"
  run --separate-stderr "$ACCT" room
  assert_success
  assert_output "$ALT"
  mkdir -p "$HOME/.agent"
  echo MACHINE_MODE=full > "$HOME/.agent/machine-mode.env"   # full runs mid: the same 5 of slack
  run --separate-stderr "$ACCT" room
  assert_success
  assert_output "$ALT"
  echo MACHINE_MODE=reserved > "$HOME/.agent/machine-mode.env"   # low: 1 of slack, 19 kept back
  run --separate-stderr "$ACCT" room
  assert_failure 1
  [[ "$stderr" == *'3 points over its weekly pace (13% used, 9% of its week gone, 1 point of slack)'* ]] || fail "$stderr"
  run --separate-stderr "$ACCT" pick
  assert_output "$mid_pick"
  week main 94 2
  week alt 97 100
  run --separate-stderr "$ACCT" room
  assert_failure 1
  [[ "$stderr" == *'94% of its week used, inside the last 19% kept for the human'* ]] || fail "$stderr"
}

@test "check usage: trips on a failed read, naming the account, clears when both read" {
  export CLAUDE_ACCT_NOW=$NOW
  rbw_stub
  vault_put claude-oauth-main "$TOK_MAIN"
  ratelimit_curl 'anthropic-ratelimit-unified-7d-utilization: 0.3' 'anthropic-ratelimit-unified-7d-reset: 1795208400'
  run "$ACCT" check usage
  assert_failure 1
  assert_output 'cannot read usage of alt'
  vault_put claude-oauth-alt "$TOK_ALT"
  run "$ACCT" check usage
  assert_success
  assert_output 'usage read on 2 accounts'
}

@test "check usage: judges the live read, so a fresh cached success does not hide a failing fetch" {
  # 2026-11-18: the judge read through the TTL cache, so a recent success made a failing fetch invisible
  export CLAUDE_ACCT_NOW=$NOW
  rbw_stub
  vault_put claude-oauth-main "$TOK_MAIN"
  vault_put claude-oauth-alt "$TOK_ALT"
  week main 30 84
  week alt 30 84
  # the default curl stub fails: the live read of both accounts fails
  run --separate-stderr "$ACCT" check usage
  assert_failure 1
  assert_output 'cannot read usage of main, alt'
  # negative control: the starts' own read (status) still takes the cache, so only the judge changed
  run "$ACCT" status --json
  assert_success
  [ "$(jq -r '[.[] | select(.kind == "claude") | .state] | unique | join(",")' <<< "$output")" = ok ]
}

@test "cost: each session's dollars over the window, by id; Prometheus unreachable is exit 2" {
  cat > "$SANDBOX/bin/curl" <<'STUB'
#!/usr/bin/env bash
echo "$*" > "$HOME/curl.args"
echo '{"status":"success","data":{"result":[{"metric":{"session_id":"s1"},"value":[0,"12.345"]},{"metric":{},"value":[0,"9"]}]}}'
STUB
  run "$ACCT" cost
  assert_success
  assert_output '{"s1":12.35}'
  grep -q 'USD_total\[7d\]' "$HOME/curl.args"
  # 5 seconds a read, not the reader's own 10, unless PROM_TIMEOUT says
  grep -q -- '-m 5 ' "$HOME/curl.args"
  PROM_TIMEOUT=2 run "$ACCT" cost
  assert_success
  grep -q -- '-m 2 ' "$HOME/curl.args"
  printf '#!/usr/bin/env bash\nexit 22\n' > "$SANDBOX/bin/curl"
  run "$ACCT" cost
  assert_failure 2
}

@test "check: an unknown name is a usage error, not a pass" {
  run "$ACCT" check nonsense
  assert_failure 2
}

# --- the room verdict is one field of each usage row -------------------------------------------
# Every surface reads the `room` object of `store usage`; none re-derives "over pace".
@test "a corrupt settings override row stops claude-acct and names the file, as a bad pace.conf line does" {
  echo 'pace.RESERVE_PCT|lots|0||hand' > "$SETTINGS_OVERRIDES"
  run --separate-stderr "$ACCT" room
  assert_failure 1
  [[ "$stderr" == *"a pace.RESERVE_PCT row in $SETTINGS_OVERRIDES is not key|value|from|until|by"* ]] || fail "$stderr"
  # settings end is the way out, and the default is back
  "$SETTINGS_BIN" end pace.RESERVE_PCT
  run --separate-stderr "$ACCT" room
  [[ "$stderr" != *"$SETTINGS_OVERRIDES"* ]] || fail "$stderr"
}

@test "room object: the old env overrides move nothing; pace.conf is the one source" {
  export CLAUDE_ACCT_NOW=$NOW
  week main 22 141
  week alt 22 141
  CLAUDE_ACCT_PACE_SLACK_PCT=100 CLAUDE_ACCT_RESERVE_PCT=0 run --separate-stderr "$ACCT" room --json
  assert_failure 1
  [[ "$(field main .room.slack <<< "$output")" == 5 ]]
  [[ "$(field main .room.reserve <<< "$output")" == 10 ]]
  f=$(acct_rust); [ -s "$f" ]
  run grep -nE 'var(_os)?\("CLAUDE_ACCT_(PACE_SLACK|RESERVE)_PCT"' "$f"
  assert_failure
}

@test "room --json: exit codes match room, an unread account is not a room verdict, and a window at the reserve refuses" {
  export CLAUDE_ACCT_NOW=$NOW
  week main 10 84
  run --separate-stderr "$ACCT" room --json
  assert_success
  [[ "$(field alt .room.reason <<< "$output")" == unread ]]
  [[ "$(field main .room.ok <<< "$output")" == true ]]
  assert_equal "$(jq -r '"\(.pick) \(.why)"' <<< "$output")" 'main null'
  week main 70 84
  run --separate-stderr "$ACCT" room --json
  assert_failure 2
  assert_equal "$(jq -r '"\(.pick) \(.why)"' <<< "$output")" 'null no account has room and one cannot be read'
  week main 10 84
  week alt 20 84
  printf '%s' "$(jq -c '.five_hour = {utilization: 97}' "$XDG_CACHE_HOME/claude-acct/main.json")" > "$XDG_CACHE_HOME/claude-acct/main.json"
  run --separate-stderr "$ACCT" room --json
  assert_success
  [[ "$(field main .room.reason <<< "$output")" == five_hour ]]
  [[ "$(field alt .room.ok <<< "$output")" == true ]]
}

@test "one verdict: room, status, the textfile and pick's hint all follow the same row" {
  export CLAUDE_ACCT_NOW=$NOW TZ=UTC
  week main 22 141
  week alt 22 141
  mkdir -p "$SANDBOX/prom"
  run --separate-stderr "$ACCT" room
  assert_failure 1
  [[ "$stderr" == *'main is the closest, 1 point over its weekly pace'* ]] || fail "$stderr"
  run "$ACCT" status
  assert_line --regexp '^main .* pace +claude +[^ ]*$'
  run --separate-stderr "$ACCT" pick
  [[ "$stderr" == *'main would be refused an automatic start, 1 point over its weekly pace'* ]] || fail "$stderr"
  "$ACCT" textfile "$SANDBOX/prom"
  grep -q '^claude_account_room{account="main",kind="claude"} 0$' "$SANDBOX/prom/claude_acct.prom"
  grep -q '^claude_account_room_headroom_points{account="main",kind="claude"} -0\.9' "$SANDBOX/prom/claude_acct.prom"
  grep -q '^claude_account_room_reason{account="main",kind="claude",reason="pace"} 1$' "$SANDBOX/prom/claude_acct.prom"
  # the one number lives in pace.conf: lift the slack there and every surface moves with it
  sed 's/^PACE_SLACK_PCT=.*/PACE_SLACK_PCT=10/' "$REPO_ROOT/.config/claude-acct/pace.conf" > "$SANDBOX/pace.conf"
  export CLAUDE_ACCT_PACE_CONF="$SANDBOX/pace.conf"
  run --separate-stderr "$ACCT" room
  assert_success
  run --separate-stderr "$ACCT" pick
  [[ "$stderr" != *'no room'* ]] || fail "$stderr"
  "$ACCT" textfile "$SANDBOX/prom"
  grep -q '^claude_account_room{account="main",kind="claude"} 1$' "$SANDBOX/prom/claude_acct.prom"
  grep -q '^claude_account_room_reason{account="main",kind="claude",reason="ok"} 1$' "$SANDBOX/prom/claude_acct.prom"
  run grep -c '^claude_account_room_reason{account="main",kind="claude",' "$SANDBOX/prom/claude_acct.prom"
  assert_output 1
}

@test "pace.conf: a number missing from it stops claude-acct and names the file" {
  grep -v '^RESERVE_PCT=' "$REPO_ROOT/.config/claude-acct/pace.conf" > "$SANDBOX/pace.conf"
  CLAUDE_ACCT_PACE_CONF="$SANDBOX/pace.conf" run --separate-stderr "$ACCT" room
  assert_failure 1
  [[ "$stderr" == *"pace.RESERVE_PCT is not set to a whole number in $SANDBOX/pace.conf"* ]] || fail "$stderr"
}

@test "pace.conf: a value with a trailing comment is refused, and room takes no unknown argument" {
  sed 's/^PACE_SLACK_PCT=.*/PACE_SLACK_PCT=5 # note/' "$REPO_ROOT/.config/claude-acct/pace.conf" > "$SANDBOX/bad.conf"
  CLAUDE_ACCT_PACE_CONF="$SANDBOX/bad.conf" run --separate-stderr "$ACCT" room
  assert_failure 1
  [[ "$stderr" == *'pace.PACE_SLACK_PCT is not set to a whole number'* ]] || fail "$stderr"
  run --separate-stderr "$ACCT" room --jsn
  assert_failure 3
}

@test "no second copy: the pace numbers and the room rule are written once, in pace.conf and the usage row" {
  # a literal default beside the conf, or a second pace comparison in the verbs, is a second source
  f=$(acct_rust); [ -s "$f" ]
  run grep -nE 'const (PACE_)?SLACK|const RESERVE' "$f"
  assert_failure
  # the pace comparison lives once, in the Rust row
  [[ "$(grep -cE 'used <= gone \+ slack' "$REPO_ROOT/.local/src/fleet/src/acct/usage.rs")" == 1 ]]
  # the plain used-past-gone flag is gone: it called an account over that dispatch still starts on
  run grep -n '"over_pace"' "$f"
  assert_failure
  [[ "$(grep -c 'RESERVE_PCT=' "$REPO_ROOT/.config/claude-acct/pace.conf")" == 1 ]]
}

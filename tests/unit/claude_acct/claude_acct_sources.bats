#!/usr/bin/env bats
# claude-acct usage sources (lib/usage.sh): the gateway rows of sources.conf (teams, keys, route budgets), the gateway snapshot, models, and check pace and underuse.
# claude-acct reads no network: usage is seeded as cache files and curl is stubbed. The setup and stubs every claude_acct_*.bats loads are in claude_acct/common.bash.
# shard-seconds: 59 (estimate from the test count of claude_acct.bats, which main run 46508954763 did not measure; tests/shard.sh reads it until main's table lists this file)

bats_require_minimum_version 1.5.0

load 'common'

@test "sources: the textfile publishes the fleet line's own sum, and no burn when no Claude row is read" {
  # ar-1149: hub-core burn.rs re-summed the rows with its own copy of this filter; it reads these now.
  src_setup
  session_rates 0.1
  week main 80 84   # 10 above the reserve over 84h: 0.12 an hour
  rollout 1 0 84    # codex: 99 left, 1.18 an hour, another budget
  live "" 3
  live "$ALT" 2     # alt has no usage read: its sessions are live, its burn is not summed
  rm -f "$XDG_CACHE_HOME/claude-acct/alt.json"
  mkdir -p "$SANDBOX/prom"
  "$ACCT" textfile "$SANDBOX/prom"
  run cat "$SANDBOX/prom/claude_acct.prom"
  assert_line 'claude_account_read_ok{account="alt",kind="claude"} 0'
  assert_line 'claude_fleet_live_sessions 5'
  refute_output --partial 'working_sessions'
  assert_line 'claude_account_working_cost{account="main",kind="claude"} 3'
  assert_line 'claude_fleet_session_rate_points_per_hour 0.1'
  assert_line --regexp '^claude_fleet_burn_points_per_hour 0\.3(0000|$)'
  assert_line --regexp '^claude_fleet_sustain_points_per_hour 0\.119'
  # 10 points at 0.3 an hour: 33.3h, before main's reset in 84h
  assert_line 'claude_fleet_run_out_timestamp_seconds 1800120000'
  run --separate-stderr "$ACCT" status
  assert_line --regexp '^fleet: 5 live \(5 working\), burn 0\.3/h vs 0\.1/h sustainable'
  # negative control: with no Claude account read, live stays and burn and sustain are not written
  rm -f "$XDG_CACHE_HOME/claude-acct/main.json"
  "$ACCT" textfile "$SANDBOX/prom"
  run cat "$SANDBOX/prom/claude_acct.prom"
  assert_line 'claude_account_read_ok{account="main",kind="claude"} 0'
  assert_line 'claude_fleet_live_sessions 5'
  refute_line --partial 'claude_fleet_burn'
  refute_line --partial 'claude_fleet_sustain'
  refute_line --partial 'claude_fleet_run_out'
}

@test "sources: a week whose reset has passed reads as unused" {
  src_setup
  rollout 100 0 -2
  run --separate-stderr "$ACCT" status --json
  [ "$(field codex .week_used <<<"$output")" = 0 ]
  [ "$(field codex .room.ok <<<"$output")" = true ]
}

# 2026-12-02 to 12-05: razer-laptop held the lease, the agy rows named the workstation, and razer listed no agy source (ar-7623).
@test "sources: a host= row is read on the first host it names: another host asks that one, and names it when it cannot" {
  src_setup
  sed -i 's/^codex   codex         \(.*\)$/codex   codex         \1 host=ws,other/' "$CLAUDE_ACCT_SOURCES"
  rollout 40 10 84
  CLAUDE_ACCT_HOST=ws run "$ACCT" source-host codex
  assert_output ''
  CLAUDE_ACCT_HOST=razer run "$ACCT" source-host codex
  assert_output ws
  CLAUDE_ACCT_HOST=razer run "$ACCT" source-host lazer
  assert_output ''
  # razer asks ws (fleet_host_run, here since FLEET_HOST is ws), whose claude-acct reads the row as its own
  mkdir -p "$HOME/.local/bin"
  ln -s "$ACCT" "$HOME/.local/bin/claude-acct"
  CLAUDE_ACCT_HOST=razer FLEET_HOST=ws run --separate-stderr "$ACCT" status --json
  [ "$(field codex .state <<<"$output")" = ok ]
  [ "$(field codex .week_used <<<"$output")" = 40 ]
  CLAUDE_ACCT_HOST=razer FLEET_HOST=ws run --separate-stderr "$ACCT" usage-source codex
  assert_success
  # negative control: ws cannot be asked, so the row is unread and the stderr names the host
  rm -f "$XDG_CACHE_HOME/claude-acct/codex.json"
  : > "$SANDBOX/empty.yml"
  CLAUDE_ACCT_HOST=razer FLEET_HOST=other FLEET_INVENTORY="$SANDBOX/empty.yml" run --separate-stderr "$ACCT" status --json
  [ "$(field codex .state <<<"$output")" = unread ]
  [[ "$stderr" == *"codex: its host ws did not read it"* ]] || fail "$stderr"
  # ws that did not answer is not asked again within the TTL, though it would answer now
  CLAUDE_ACCT_HOST=razer FLEET_HOST=ws run --separate-stderr "$ACCT" status --json
  [ "$(field codex .state <<<"$output")" = unread ]
  [[ "$stderr" == *"codex: its host ws did not answer"*"asked again after 300 s"* ]] || fail "$stderr"
  touch -d '@1' "$XDG_CACHE_HOME/claude-acct/host-ws.failed"
  CLAUDE_ACCT_HOST=razer FLEET_HOST=ws run --separate-stderr "$ACCT" status --json
  [ "$(field codex .state <<<"$output")" = ok ]
  # a name no row has is a fault, for usage-source and the underuse watch
  run --separate-stderr "$ACCT" usage-source nosuch
  assert_failure 3
  CLAUDE_ACCT_HOST=razer run --separate-stderr "$ACCT" check underuse nosuch
  assert_output 'not a paced source: nosuch'
  # the shipped file has razer-laptop ask the workstation for both agy rows
  CLAUDE_ACCT_SOURCES="$REPO_ROOT/.config/claude-acct/sources" CLAUDE_ACCT_HOST=razer-laptop run "$ACCT" source-host agy-3p
  assert_output cachyos-x8664-main
}

@test "sources: a gateway source with no key file is unread and the stderr names the file" {
  src_setup
  rm "$SRC/res.key"
  run --separate-stderr "$ACCT" status --json
  [ "$(field res .state <<<"$output")" = unread ]
  [[ "$stderr" == *"res: no key file $SRC/res.key"* ]] || fail "$stderr"
}

@test "sources: a gateway that gives no key info is unread and the stderr says so" {
  src_setup
  echo '{}' > "$SANDBOX/gw/sk-res.json"
  run --separate-stderr "$ACCT" status --json
  [ "$(field res .state <<<"$output")" = unread ]
  [[ "$stderr" == *"res: could not read the key's info from the gateway"* ]] || fail "$stderr"
  # negative control: a key with info reads, and says nothing
  budget sk-res key 5 20
  rm -f "$XDG_CACHE_HOME"/claude-acct/*.json
  run --separate-stderr "$ACCT" status --json
  [ "$(field res .state <<<"$output")" = ok ]
  [[ "$stderr" != *"res:"* ]] || fail "$stderr"
}

@test "sources: a refusal newer than the reading fills the 5h window until its reset" {
  src_setup
  rollout 40 10 84
  local d="$BATS_TEST_TMPDIR/codex/2026/11"
  touch -d "@$((NOW - 7200))" "$d/rollout-a.jsonl"
  codex_refused "$d/rollout-b.jsonl" $((NOW - 3600))
  run --separate-stderr "$ACCT" status --json
  assert_success
  [ "$(field codex .state <<<"$output")" = ok ]
  [ "$(field codex .five_hour <<<"$output")" = 100 ]
  [ "$(field codex .five_hour_resets <<<"$output")" = $((NOW + 3600)) ]
  [ "$(field codex .week_used <<<"$output")" = 40 ]
  [ "$(field codex .reached <<<"$output")" = true ]
  [ "$(field codex .room.reason <<<"$output")" = capped ]
  # negative control: a refusal older than the reading changes nothing
  codex_refused "$d/rollout-b.jsonl" $((NOW - 3 * 3600))
  run --separate-stderr "$ACCT" status --json
  [ "$(field codex .five_hour <<<"$output")" = 10 ]
  [ "$(field codex .room.ok <<<"$output")" = true ]
}

@test "sources: two rows on one Codex plan split it by reserve, and room --source --json prints the row" {
  src_setup
  printf 'codex-core codex %s/codex reserve=5\n' "$SRC" >> "$SANDBOX/sources"
  sed -i '/^codex /s/reserve=5/reserve=30/' "$SANDBOX/sources"
  grep -q '^codex .*reserve=30' "$SANDBOX/sources" || fail "fixture: the codex row did not take reserve=30"
  rollout 75 10 84
  run --separate-stderr "$ACCT" room --source codex --json
  assert_failure 1
  jq -e '.name == "codex" and (.room.reasons | index("reserve"))' <<<"$output" >/dev/null || fail "codex at 75% is not held by its 30% reserve: $output"
  run --separate-stderr "$ACCT" room --source codex-core --json
  jq -e '.name == "codex-core" and (.room.reasons | index("reserve") | not)' <<<"$output" >/dev/null || fail "codex-core at 75% is held by a reserve: $output"
}

@test "sources: a source.<name>.<opt> override wins over the sources line, and a bad one stops the read naming it" {
  src_setup
  rollout 75 10 84
  run --separate-stderr "$ACCT" room --source codex --json
  jq -e '.name == "codex" and (.room.reasons | index("reserve") | not)' <<<"$output" >/dev/null || fail "fixture: codex at 75% is already held by its reserve=5: $output"
  echo "source.codex.reserve|30|$NOW||test" >> "$SETTINGS_OVERRIDES"
  run --separate-stderr "$ACCT" room --source codex --json
  assert_failure 1
  jq -e '.name == "codex" and (.room.reasons | index("reserve"))' <<<"$output" >/dev/null || fail "the reserve=30 override did not hold codex at 75%: $output"
  echo "source.codex.reserve|lots|$NOW||test" >> "$SETTINGS_OVERRIDES"
  run --separate-stderr "$ACCT" status --json
  assert_failure 1
  [[ "$stderr" == *source.codex.reserve* ]] || fail "a bad override was not named: $stderr"
}

@test "sources: a key at its cap has no room" {
  src_setup
  budget sk-lazer key 10 100
  budget team team 10 100
  budget sk-res key 20 20
  run --separate-stderr "$ACCT" status --json
  [ "$(field res .room.ok <<<"$output")" = false ]
  [ "$(field res .room.reason <<<"$output")" = capped ]
  run --separate-stderr "$ACCT" room --source res
  assert_failure 1
}

@test "sources: a key whose parent is spent has no room, reason parent after its own" {
  src_setup
  budget sk-lazer key 100 100
  budget team team 100 100
  budget sk-res key 1 20
  run --separate-stderr "$ACCT" status --json
  [ "$(field lazer .room.ok <<<"$output")" = false ]
  [ "$(field res .room.ok <<<"$output")" = false ]
  [ "$(field res .room.reason <<<"$output")" = parent ]
  [[ "$(field res .room.why <<<"$output")" == *lazer* ]]
  # its own cap still names itself first
  budget sk-res key 20 20
  rm -f "$XDG_CACHE_HOME/claude-acct/res.json"
  run --separate-stderr "$ACCT" status --json
  [ "$(field res .room.reason <<<"$output")" = capped ]
}

@test "sources: dollar budgets carry no pace verdict, and the key never reaches argv" {
  src_setup
  budget sk-lazer key 90 100
  budget team team 90 100
  budget sk-res key 1 20
  run --separate-stderr "$ACCT" status --json
  [ "$(field lazer '.room.reasons | index("pace")' <<<"$output")" = null ]
  [ "$(field lazer .week_gone <<<"$output")" = null ]
  run grep -c 'sk-' "$SANDBOX/curl.argv"
  assert_output 0
  grep -q 'Bearer sk-res' "$SANDBOX/curl.stdin" || fail "the key did not arrive on stdin"
}

@test "sources: the textfile covers every row, dollars included" {
  src_setup
  rollout 1 0 84
  budget sk-lazer key 40 100
  budget team team 40 100
  budget sk-res key 5 20
  mkdir -p "$SANDBOX/prom"
  "$ACCT" textfile "$SANDBOX/prom"
  run cat "$SANDBOX/prom/claude_acct.prom"
  assert_line 'claude_account_room{account="codex",kind="codex"} 1'
  assert_line 'claude_account_usd_used{account="res",kind="litellm-key"} 5'
  assert_line 'claude_account_usd_budget{account="res",kind="litellm-key"} 20'
  assert_line 'claude_account_usd_used{account="lazer",kind="litellm-team"} 40'
  refute_line --regexp 'claude_account_sustain_points_per_hour.*account="(lazer|res)"'
  # what the Burn rows print beside the figures: the reserve, whether it is paced, its pool
  assert_line 'claude_account_reserve_percent{account="codex",kind="codex"} 5'
  assert_line 'claude_account_paced{account="codex",kind="codex"} 1'
  assert_line 'claude_account_paced{account="res",kind="litellm-key"} 0'
  assert_line 'claude_account_parent{account="res",kind="litellm-key",parent="lazer"} 1'
  refute_line --regexp 'claude_account_parent\{account="(codex|lazer)"'
}

@test "check pace: every source on pace is quiet; one past its line or in its reserve trips, by name" {
  src_setup
  week main 30 84
  rollout 1 0 84
  budget sk-lazer key 40 100
  budget team team 40 100
  budget sk-res key 5 20
  run --separate-stderr "$ACCT" check pace
  assert_success
  assert_output 'every source on pace (5 sources)'
  # the same sources with codex well past its weekly line and the key inside its reserve
  rollout 90 0 84
  budget sk-res key 19.5 20
  rm -f "$XDG_CACHE_HOME"/claude-acct/*.json
  run --separate-stderr "$ACCT" check pace
  assert_failure 1
  assert_output 'over pace: codex pace, res reserve'
}

@test "check underuse: a paced source near its reset with its use far under the week gone trips; far from the reset, or near pace, it is quiet" {
  src_setup
  week main 30 84
  budget sk-lazer key 40 100
  budget team team 40 100
  budget sk-res key 5 20
  # 84h left: half the week gone, 10% used, but the reset is far off
  rollout 10 0 84
  run --separate-stderr "$ACCT" check underuse codex
  assert_success
  assert_output 'no source under-used near its reset (1 sources)'
  # 24h left, 85% of the week gone, 10% used: the rest is lost at the reset
  rollout 10 0 24
  rm -f "$XDG_CACHE_HOME"/claude-acct/*.json
  run --separate-stderr "$ACCT" check underuse codex
  assert_failure 1
  assert_output 'under-used near its reset: codex 10% used, 85% of its week gone, resets in 24h'
  # dollar budgets are not paced, so the default set is codex alone
  run --separate-stderr "$ACCT" check underuse
  assert_failure 1
  assert_output --partial 'codex 10% used'
  # 24h left and 70% used: within UNDERUSE_GAP_PCT of the week gone
  rollout 70 0 24
  rm -f "$XDG_CACHE_HOME"/claude-acct/*.json
  run --separate-stderr "$ACCT" check underuse codex
  assert_success
  # a reset already past reads as a fresh window with no reset (the codex source), so nothing is lost
  rollout 10 0 -1
  rm -f "$XDG_CACHE_HOME"/claude-acct/*.json
  run --separate-stderr "$ACCT" check underuse codex
  assert_success
  # a name that is no paced source is nothing read; a missing number stops the check
  run --separate-stderr "$ACCT" check underuse lazer
  assert_failure 1
  assert_output 'not a paced source: lazer'
  grep -v '^UNDERUSE_HOURS=' "$REPO_ROOT/.config/claude-acct/pace.conf" > "$SANDBOX/pace.conf"
  CLAUDE_ACCT_PACE_CONF="$SANDBOX/pace.conf" run --separate-stderr "$ACCT" check underuse codex
  assert_failure 2
  [[ "$stderr" == *'pace.UNDERUSE_HOURS is not set to a whole number'* ]] || fail "$stderr"
}

@test "check pace: a source source.ALERT leaves out never trips it, and dispatch still keeps to its room" {
  src_setup
  week main 30 84
  rollout 1 0 84
  budget sk-lazer key 40 100
  budget team team 40 100
  # the key deep in its reserve
  budget sk-res key 19.5 20
  sed -i 's/^source\.ALERT|.*/source.ALERT|codex,lazer|0||test/' "$SETTINGS_OVERRIDES"
  run --separate-stderr "$ACCT" check pace
  assert_success
  assert_output 'every source on pace (5 sources)'
  [[ -z "$stderr" ]] || fail "$stderr"
  run --separate-stderr "$ACCT" room --json
  assert_success
  [[ "$(jq -r '.sources[] | select(.name == "res") | "\(.room.reason) \(.alert)"' <<< "$output")" == "reserve false" ]] || fail "$output"
  # a key that cannot be read still trips: muting low is not muting broken
  rm "$SANDBOX/gw/sk-res.json"
  rm -f "$XDG_CACHE_HOME"/claude-acct/*.json
  run --separate-stderr "$ACCT" check pace
  assert_failure 1
  assert_output 'unread: res'
  budget sk-res key 19.5 20
  rm -f "$XDG_CACHE_HOME"/claude-acct/*.json
  # a name in the list that is no source is named; res, still left out, does not trip
  sed -i 's/^source\.ALERT|.*/source.ALERT|codex,lazer,rse|0||test/' "$SETTINGS_OVERRIDES"
  run --separate-stderr "$ACCT" check pace
  assert_success
  [[ "$stderr" == *"source.ALERT names rse, which is no source in"* ]] || fail "$stderr"
  [[ "$(grep -c 'source.ALERT names rse' <<< "$stderr")" == 1 ]] || fail "named more than once: $stderr"
  # negative control: listed, res trips inside its reserve
  sed -i 's/^source\.ALERT|.*/source.ALERT|codex,lazer,res|0||test/' "$SETTINGS_OVERRIDES"
  run --separate-stderr "$ACCT" check pace
  assert_failure 1
  [[ "$output" == *"res reserve"* ]] || fail "$output"
  # an alert= token on a sources line is no option any more: it is named, never read
  sed -i 's/parent=lazer$/parent=lazer alert=off/' "$CLAUDE_ACCT_SOURCES"
  run --separate-stderr "$ACCT" check pace
  assert_failure 1
  [[ "$stderr" == *"res: unknown option 'alert=off'"* ]] || fail "$stderr"
}

@test "check pace: the shipped source.ALERT names every source but the two agy rows, which flip over pace with each run" {
  # A capped lazer-core team 429s every key in it (the classifier, knowledge-engine), so it must trip; agy and
  # agy-3p ride their pace line, so they stay out (the sources file says why).
  run env SETTINGS_OVERRIDES=/dev/null "$REPO_ROOT/.local/bin/settings" get source.ALERT
  assert_success
  local want got
  want=$(awk '!/^[ \t]*#/ && NF >= 3 && $1 != "agy" && $1 != "agy-3p" { print $1 }' "$REPO_ROOT/.config/claude-acct/sources" | sort | paste -sd,)
  got=$(tr , '\n' <<< "$output" | sort | paste -sd,)
  [[ "$got" == "$want" ]] || fail "source.ALERT $got, want $want"
}

@test "check pace: with no source.ALERT readable the watch reads unknown (2) and names why; room still reads" {
  src_setup
  week main 30 84
  rollout 1 0 84
  budget sk-lazer key 95 100
  budget team team 95 100
  budget sk-res key 5 20
  jq 'del(.settings[] | select(.key == "source.ALERT"))' "$SETTINGS_REGISTRY" > "$SANDBOX/registry.json"
  SETTINGS_REGISTRY="$SANDBOX/registry.json" run --separate-stderr "$ACCT" check pace
  assert_failure 2
  [[ "$stderr" == *"source.ALERT is not a setting"* ]] || fail "$stderr"
  [[ "$stderr" == *"source.ALERT is unreadable"* ]] || fail "$stderr"
  # dispatch never reads it: room answers as before
  SETTINGS_REGISTRY="$SANDBOX/registry.json" run --separate-stderr "$ACCT" room --source codex --json
  assert_success
}

@test "check pace: a team source source.ALERT names trips inside its reserve, and trips on nothing else" {
  src_setup
  week main 30 84
  rollout 1 0 84
  budget sk-lazer key 95 100
  budget team team 95 100
  budget sk-res key 5 20
  run --separate-stderr "$ACCT" check pace
  assert_failure 1
  [[ "$output" == *"over pace: "*"lazer reserve"* ]] || fail "$output"
  budget sk-lazer key 40 100
  budget team team 40 100
  rm -f "$XDG_CACHE_HOME"/claude-acct/*.json
  week main 30 84
  run --separate-stderr "$ACCT" check pace
  assert_success
}

@test "check pace: the Claude accounts are one pool, so one past its own line trips nothing while the pool lasts to the resets" {
  # 2026-11-10 (ar-1529): main, alt and bnb past their own lines kept the watch red for days while
  # the four weeks, each refilled at its reset, carried the fleet's burn.
  export CLAUDE_ACCT_NOW=$NOW
  session_rates 0.1
  week main 81 50   # 70% of its week gone: past its line
  week alt 93 27    # inside its reserve
  live "" 1
  live "$ALT" 1
  run --separate-stderr "$ACCT" check pace
  assert_success
  assert_output 'every source on pace (2 sources)'
  # dispatch still keeps to each account's own room
  run --separate-stderr "$ACCT" room --json
  [[ "$(field main .room.reason <<< "$output") $(field alt .room.reason <<< "$output")" == "pace reserve" ]] || fail "$output"
  # 9 points above the reserve at 1 an hour last 9h, before alt's reset in 27h: that trips
  live "" 4
  live "$ALT" 4
  run --separate-stderr "$ACCT" check pace
  assert_failure 1
  assert_output --regexp '^the Claude accounts run into the reserve [A-Z][a-z]{2} [0-9]{2}:[0-9]{2}, before the resets$'
}

@test "check pace: a cached read from before its reset counts a fresh week once, not its old left as well" {
  export CLAUDE_ACCT_NOW=$NOW
  session_rates 0.1
  week main 81 50    # 9 above the reserve, resets in 50h
  week alt 40 -1     # read before its reset an hour ago: fresh now, 90 above the reserve
  live "" 13
  live "$ALT" 12     # 2.5 an hour: 99 points last 39.6h, short of main's reset in 50h
  run --separate-stderr "$ACCT" check pace
  assert_failure 1
  assert_output --regexp '^the Claude accounts run into the reserve '
  # negative control: at 1 an hour the 99 points last past main's reset, and the 189 after it past alt's
  rm -rf "$CLAUDE_ACCT_PROC"/*
  live "" 5
  live "$ALT" 5
  run --separate-stderr "$ACCT" check pace
  assert_success
}

@test "check pace: the pool keeps the machine-mode level's reserve, as each room does" {
  export CLAUDE_ACCT_NOW=$NOW
  session_rates 0.1
  week main 82 20    # 8 above mid's 10 kept back, 1 inside the reserved level's 19
  week alt 85 100
  live "" 3          # 0.3 an hour: 8 points last 26.7h; main resets in 20h
  live "$ALT" 0
  echo MACHINE_MODE=full > "$HOME/.agent/machine-mode.env"   # full runs mid
  run --separate-stderr "$ACCT" check pace
  assert_success
  echo MACHINE_MODE=reserved > "$HOME/.agent/machine-mode.env"
  run --separate-stderr "$ACCT" check pace
  assert_failure 1
  assert_output --regexp '^the Claude accounts run into the reserve '
}

@test "check pace: no source at all is nothing read, never a quiet green" {
  src_setup
  : > "$CLAUDE_ACCT_CONFIG"
  : > "$CLAUDE_ACCT_SOURCES"
  run --separate-stderr "$ACCT" check pace
  assert_failure 1
  assert_output 'no sources read'
}

@test "check pace: an unread source trips, but a Claude account's unread is check usage's" {
  src_setup
  week main 30 84
  rollout 1 0 84
  budget team team 40 100
  budget sk-res key 5 20
  # no reply for the pool's own key: the team read fails
  run --separate-stderr "$ACCT" check pace
  assert_failure 1
  assert_output "unread: lazer"
  [[ "$output" != *alt* ]] || fail "a Claude account named: $output"
}

@test "sources: room --json keeps pick and accounts Claude-only and lists every source beside them" {
  src_setup
  week main 30 84
  week alt 80 84
  rollout 96 0 84
  budget sk-lazer key 40 100
  budget sk-res key 5 20
  budget team team 40 100
  run --separate-stderr "$ACCT" room --json
  assert_success
  [ "$(jq -r '[.accounts[].name] | join(",")' <<<"$output")" = "main,alt" ]
  [ "$(jq -r .pick <<<"$output")" = main ]
  assert_equal "$(jq -c '[.sources[] | [.name, .kind, .room.ok, .room.reason, .max_live]]' <<<"$output")" \
    '[["codex","codex",false,"reserve",null],["lazer","litellm-team",true,"ok",null],["res","litellm-key",true,"ok",null]]'
  jq -e 'all(.sources[]; .rank | type == "number")' <<<"$output"
  # the sentence form stays about the accounts
  run --separate-stderr "$ACCT" room
  assert_success
  refute_output --partial codex
}

@test "sources: an unknown kind, a bad line, and a name that is also an account are named, not rowed" {
  src_setup
  printf 'bogus  nope  /x\nmain codex /y\nbad\n' >> "$SANDBOX/sources"
  week main 30 84
  run --separate-stderr "$ACCT" status --json
  assert_success
  [[ "$stderr" == *"main is also an account"* ]] || fail "$stderr"
  [[ "$stderr" == *"unknown kind 'nope'"* ]] || fail "$stderr"
  [ "$(field bogus .state <<<"$output")" = unread ]
  run --separate-stderr "$ACCT" room --source nosuch
  assert_failure 3
}

@test "sources: a team the gateway refuses reads the spend it refused at, and is capped, under a lower recorded spend" {
  src_setup
  budget sk-lazer key 0 100
  budget team team 203.7 250
  budget sk-res key 50 100
  # Negative control: admitted, the row is the recorded spend
  run --separate-stderr "$ACCT" status --json
  [ "$(field lazer .usd_used <<<"$output")" = 203.7 ]
  [ "$(field lazer .room.capped <<<"$output")" = false ]
  rm -f "$XDG_CACHE_HOME"/claude-acct/*.json
  refused sk-lazer 'Budget has been exceeded! Team=t1 Current cost: 380.0063406899994, Max budget: 250.0'
  run --separate-stderr "$ACCT" status --json
  [ "$(field lazer .usd_used <<<"$output")" = 380.0063406899994 ]
  [ "$(field lazer .room.capped <<<"$output")" = true ]
  [ "$(field res .usd_used <<<"$output")" = 50 ]
  # the probe bills nothing and names a model the key may call
  grep -q 'v1/messages/count_tokens' "$SANDBOX/curl.argv"
  grep -q '"model":"m1"' "$SANDBOX/curl.argv"
  run grep -c 'sk-lazer' "$SANDBOX/curl.argv"
  assert_output 0
}

@test "sources: a refusal counts only for the budget it names" {
  src_setup
  budget sk-lazer key 0 100
  budget team team 100 250
  budget sk-res key 50 100
  # the probe key's own ceiling is not the team's, and the team's is not the key's
  refused sk-lazer 'Budget has been exceeded! Current cost: 101.5, Max budget: 100.0'
  refused sk-res 'Budget has been exceeded! Team=t1 Current cost: 380, Max budget: 250.0'
  run --separate-stderr "$ACCT" status --json
  [ "$(field lazer .usd_used <<<"$output")" = 100 ]
  [ "$(field res .usd_used <<<"$output")" = 50 ]
  rm -f "$XDG_CACHE_HOME"/claude-acct/*.json
  refused sk-res 'Budget has been exceeded! Current cost: 104.25, Max budget: 100.0'
  run --separate-stderr "$ACCT" status --json
  [ "$(field res .usd_used <<<"$output")" = 104.25 ]
  [ "$(field res .room.capped <<<"$output")" = true ]
}

@test "sources: a probe that cannot tell warns and keeps the recorded spend" {
  src_setup
  budget sk-lazer key 0 100
  budget team team 203.7 250
  budget sk-res key 50 100
  # Negative control: an admitted probe says nothing
  run --separate-stderr "$ACCT" status --json
  [[ "$stderr" != *"budget probe"* ]] || fail "$stderr"
  rm -f "$XDG_CACHE_HOME"/claude-acct/*.json
  refused sk-lazer 'key not allowed to access model m1'
  run --separate-stderr "$ACCT" status --json
  [ "$(field lazer .usd_used <<<"$output")" = 203.7 ]
  [[ "$stderr" == *"the budget probe could not tell"* ]] || fail "$stderr"
  rm -f "$XDG_CACHE_HOME"/claude-acct/*.json "$SANDBOX/gw/refused.sk-lazer"
  jq '.info.models = []' "$SANDBOX/gw/sk-lazer.json" > "$SANDBOX/gw/k" && mv "$SANDBOX/gw/k" "$SANDBOX/gw/sk-lazer.json"
  run --separate-stderr "$ACCT" status --json
  [ "$(field lazer .usd_used <<<"$output")" = 203.7 ]
  [[ "$stderr" == *"no model to run the budget probe with"* ]] || fail "$stderr"
}

@test "sources: a gateway that cannot be reached leaves the key unread, not zero" {
  src_setup
  printf '#!/usr/bin/env bash\nexit 22\n' > "$SANDBOX/bin/curl"
  run --separate-stderr "$ACCT" status --json
  [ "$(field res .state <<<"$output")" = unread ]
  [ "$(field res .room.reason <<<"$output")" = unread ]
  run --separate-stderr "$ACCT" room --source res
  assert_failure 2
}

@test "sources: a name listed twice is rowed once and the repeat is named" {
  src_setup
  printf 'codex litellm-key %s/res.key\n' "$SRC" >> "$SANDBOX/sources"
  week main 30 84
  rollout 1 0 84
  budget sk-lazer key 40 100
  budget sk-res key 5 20
  budget team team 40 100
  run --separate-stderr "$ACCT" status --json
  assert_success
  [[ "$stderr" == *"codex is listed twice"* ]] || fail "$stderr"
  [ "$(jq '[.[] | select(.name == "codex")] | length' <<<"$output")" = 1 ]
  [ "$(field codex .kind <<<"$output")" = codex ]
}

@test "sources: a parent that is not a source refuses the key, naming the parent" {
  src_setup
  printf 'orphan litellm-key %s/res.key parent=nosuch\n' "$SRC" >> "$SANDBOX/sources"
  week main 30 84
  budget sk-res key 5 20
  budget sk-lazer key 40 100
  budget team team 40 100
  run --separate-stderr "$ACCT" room --source orphan
  assert_failure 1
  [[ "$output" == *"parent nosuch is not a source"* ]] || fail "$output"
  # negative control: a key whose parent exists is not refused on that account
  run --separate-stderr "$ACCT" room --source res
  assert_success
}

# route_info -- the gateway's model info: "m1 (glm)" has a 5h deployment budget of $2.85, "m1 (kimi)" none
route_info() {
  echo '{"data":[{"model_name":"m1 (glm)","litellm_params":{"max_budget":2.85,"budget_duration":"5h"}},
    {"model_name":"m1 (kimi)","litellm_params":{},"model_info":{"id":"kimi-id"}}]}' > "$SANDBOX/gw/model-info.json"
}

@test "sources: room --source --model refuses a route past its deployment budget the key budget admits" {
  src_setup
  route_info
  budget sk-res key 5 20
  budget sk-lazer key 40 100
  budget team team 40 100
  # The router's refusal, in the live shape of 2026-11-18 (go glm-5.3).
  echo '{"error":{"message":"No deployments available - crossed budget: Exceeded budget for deployment model_name: m1 (glm), litellm_params.model: openai/glm, model_id: abc: 3.050827799999999 >= 5h","code":"429"}}' > "$SANDBOX/gw/route-spent"
  run --separate-stderr "$ACCT" room --source res --model "m1 (glm)"
  assert_failure 1
  assert_output 'res: the gateway refuses m1 (glm): its deployment budget of $2.85 per 5h is spent ($3.05)'
  run --separate-stderr "$ACCT" room --source res --model "m1 (glm)" --json
  assert_failure 1
  [ "$(jq -r '.room.reason' <<<"$output")" = route ]
  # Negative control: without --model the key's budget alone answers, room, and no completion is sent.
  : > "$SANDBOX/curl.argv"
  run --separate-stderr "$ACCT" room --source res
  assert_success
  ! grep -q 'chat/completions' "$SANDBOX/curl.argv"
}

@test "sources: room --source --model sends no probe for a route with no deployment budget, nor on a spent key" {
  src_setup
  route_info
  budget sk-res key 5 20
  budget sk-lazer key 40 100
  budget team team 40 100
  echo '{"error":{"message":"crossed budget: x: 9.0 >= 5h"}}' > "$SANDBOX/gw/route-spent"
  run --separate-stderr "$ACCT" room --source res --model "m1 (kimi)"
  assert_success
  ! grep -q 'chat/completions' "$SANDBOX/curl.argv"
  # A route the gateway admits is room.
  rm "$SANDBOX/gw/route-spent"
  run --separate-stderr "$ACCT" room --source res --model "m1 (glm)"
  assert_success
  grep -q 'chat/completions' "$SANDBOX/curl.argv"
  # The verdict is cached for TTL: a second ask sends no second probe.
  : > "$SANDBOX/curl.argv"
  run --separate-stderr "$ACCT" room --source res --model "m1 (glm)"
  assert_success
  ! grep -q 'chat/completions' "$SANDBOX/curl.argv"
  # A probe that answers neither a completion nor a refusal says so, and is not read as a refusal.
  rm -f "$XDG_CACHE_HOME/claude-acct/route-"*
  echo '{"error":{"message":"upstream timeout"}}' > "$SANDBOX/gw/route-spent"
  run --separate-stderr "$ACCT" room --source res --model "m1 (glm)"
  assert_success
  [[ "$stderr" == *'the route probe for m1 (glm) could not tell'* ]] || fail "no warning: $stderr"
  # A key already at its cap answers on its own: no route probe is spent on it.
  budget sk-res key 20 20
  rm -f "$XDG_CACHE_HOME/claude-acct/res.json"
  : > "$SANDBOX/curl.argv"
  run --separate-stderr "$ACCT" room --source res --model "m1 (glm)"
  assert_failure 1
  ! grep -q 'chat/completions' "$SANDBOX/curl.argv"
}

@test "sources: room --source --model refuses a route with no budget the gateway sheds on an upstream 429" {
  src_setup
  route_info
  budget sk-res key 5 20
  budget sk-lazer key 40 100
  budget team team 40 100
  # The upstream's refusal, in the live shape of 2026-11-21 (ocfree beam-free past its daily quota).
  echo '{"error":{"message":"litellm.RateLimitError: RateLimitError: OpenAIException - Rate limit exceeded. Please try again later.","code":"429"}}' > "$SANDBOX/gw/route-spent"
  # Healthy in Prometheus: no probe is sent, and the route is room.
  echo '{"status":"success","data":{"resultType":"vector","result":[]}}' > "$SANDBOX/gw/shed.json"
  run --separate-stderr "$ACCT" room --source res --model "m1 (kimi)"
  assert_success
  ! grep -q 'chat/completions' "$SANDBOX/curl.argv"
  grep -qF 'model_id="kimi-id"' "$SANDBOX/curl.argv"
  # The healthy reading is cached for TTL: a second ask reads Prometheus no second time.
  : > "$SANDBOX/curl.argv"
  run --separate-stderr "$ACCT" room --source res --model "m1 (kimi)"
  assert_success
  ! grep -q 'litellm_deployment_state' "$SANDBOX/curl.argv"
  # A budgeted route's 429 that Prometheus does not show is no refusal: it may be a passing one.
  run --separate-stderr "$ACCT" room --source res --model "m1 (glm)"
  assert_success
  # Shed: the probe is sent and its 429 refuses the start.
  echo '{"status":"success","data":{"resultType":"vector","result":[{"metric":{},"value":[0,"1"]}]}}' > "$SANDBOX/gw/shed.json"
  rm -f "$XDG_CACHE_HOME/claude-acct/route-"*
  run --separate-stderr "$ACCT" room --source res --model "m1 (kimi)"
  assert_failure 1
  assert_output 'res: the upstream refuses m1 (kimi): it answers 429, a rate limit or a spent quota'
  grep -q 'chat/completions' "$SANDBOX/curl.argv"
  # Shed but the upstream answers again: room (the probe's 200 is what clears the shed state).
  rm -f "$XDG_CACHE_HOME/claude-acct/route-"* "$SANDBOX/gw/route-spent"
  run --separate-stderr "$ACCT" room --source res --model "m1 (kimi)"
  assert_success
  # Prometheus unreadable: read as not shed, no probe, and said on stderr.
  rm -f "$XDG_CACHE_HOME/claude-acct/route-"* "$SANDBOX/gw/shed.json"
  : > "$SANDBOX/curl.argv"
  run --separate-stderr "$ACCT" room --source res --model "m1 (kimi)"
  assert_success
  ! grep -q 'chat/completions' "$SANDBOX/curl.argv"
  [[ "$stderr" == *'Prometheus is unreadable, so whether the gateway sheds m1 (kimi) is not read'* ]] || fail "$stderr"
}

@test "sources: room --source --model refuses a budgeted route whose upstream says its plan's usage limit is spent" {
  src_setup
  route_info
  budget sk-res key 5 20
  budget sk-lazer key 40 100
  budget team team 40 100
  # OpenCode Go's refusal past its monthly window, in the live shape of 2026-11-28 (ar-4225).
  echo '{"error":{"message":"litellm.RateLimitError: RateLimitError: OpenAIException - OpenCode Go usage limit reached (monthly, resets in 13d 5h). To keep going now, turn on Extra Usage or upgrade to Go Plus.","type":"throttling_error","code":"429"}}' > "$SANDBOX/gw/route-spent"
  run --separate-stderr "$ACCT" room --source res --model "m1 (glm)"
  assert_failure 1
  assert_output 'res: the upstream refuses m1 (glm): its monthly usage limit is spent, resets in 13d 5h'
  # Held until the reset it names, past TTL: each probe is a failed request the failure-rate alert counts.
  : > "$SANDBOX/curl.argv"
  CLAUDE_ACCT_TTL=0 run --separate-stderr "$ACCT" room --source res --model "m1 (glm)"
  assert_failure 1
  assert_output 'res: the upstream refuses m1 (glm): its monthly usage limit is spent, resets in 13d 5h'
  run grep -q 'chat/completions' "$SANDBOX/curl.argv"
  assert_failure
  # Rounded up by its smallest unit: 13d 5h, plus 1h.
  hold=$(( $(cat "$XDG_CACHE_HOME/claude-acct/route-m1__glm_.txt.until") - $(date +%s) ))
  (( hold > 13 * 86400 + 5 * 3600 + 3000 && hold <= 13 * 86400 + 6 * 3600 )) || fail "hold $hold"
  # Negative control: a hold whose reset has passed probes again, and a route that admits clears it.
  echo 1 > "$XDG_CACHE_HOME/claude-acct/route-m1__glm_.txt.until"
  rm "$SANDBOX/gw/route-spent"
  CLAUDE_ACCT_TTL=0 run --separate-stderr "$ACCT" room --source res --model "m1 (glm)"
  assert_success
  grep -q 'chat/completions' "$SANDBOX/curl.argv"
  [ ! -e "$XDG_CACHE_HOME/claude-acct/route-m1__glm_.txt.until" ] || fail "hold kept after the route admitted"
  # A reset it cannot read holds nothing.
  echo '{"error":{"message":"OpenCode Go usage limit reached (monthly, resets in 13 days)","code":"429"}}' > "$SANDBOX/gw/route-spent"
  CLAUDE_ACCT_TTL=0 run --separate-stderr "$ACCT" room --source res --model "m1 (glm)"
  assert_failure 1
  [ ! -e "$XDG_CACHE_HOME/claude-acct/route-m1__glm_.txt.until" ] || fail "hold written for an unread reset"
  [[ "$stderr" == *'which is not read'* ]] || fail "$stderr"
  # Negative control: a plain 429 on the same budgeted route is still read as a passing one, room.
  rm -f "$XDG_CACHE_HOME/claude-acct/route-"*
  echo '{"error":{"message":"litellm.RateLimitError: RateLimitError: OpenAIException - Rate limit exceeded. Please try again later.","code":"429"}}' > "$SANDBOX/gw/route-spent"
  run --separate-stderr "$ACCT" room --source res --model "m1 (glm)"
  assert_success
}

# rpd_reads <requests> -- Prometheus answers store route-rpd's query with that many requests today
rpd_reads() { jq -nc --arg n "$1" '{status: "success", data: {resultType: "vector", result: [{metric: {}, value: [0, $n]}]}}' > "$SANDBOX/gw/rpd.json"; }

@test "sources: room --source --model refuses a route once its requests since 00:00 UTC reach the source's rpd" {
  src_setup
  route_info
  printf 'free litellm-key %s/res.key rpd=1800\n' "$SRC" >> "$SANDBOX/sources"
  budget sk-res key 5 20
  budget sk-lazer key 40 100
  budget team team 40 100
  echo '{"status":"success","data":{"resultType":"vector","result":[]}}' > "$SANDBOX/gw/shed.json"
  # Below the cap: room, and the line counts today's requests against it.
  rpd_reads 1799.6
  run --separate-stderr "$ACCT" room --source free --model "m1 (kimi)"
  assert_success
  assert_output --partial ', 1799 of its rpd 1800 requests today'
  grep -qF 'requested_model="m1 (kimi)"' "$SANDBOX/curl.argv"
  # At the cap: refused, reason route_rpd, the why naming the count and the cap.
  rpd_reads 1800
  run --separate-stderr "$ACCT" room --source free --model "m1 (kimi)" --json
  assert_failure 1
  [ "$(jq -r .room.ok <<<"$output")" = false ]
  [ "$(jq -r .room.reason <<<"$output")" = route_rpd ]
  [ "$(jq -r .room.why <<<"$output")" = '1800 requests on m1 (kimi) since 00:00 UTC, at its rpd of 1800; it takes starts again after midnight UTC' ]
  # The window is the UTC day: just after midnight the range is the seconds since it, and 0 requests is room.
  rpd_reads 0
  : > "$SANDBOX/curl.argv"
  CLAUDE_ACCT_NOW=$(( NOW - NOW % 86400 + 30 )) run --separate-stderr "$ACCT" room --source free --model "m1 (kimi)"
  assert_success
  grep -qF '[30s]' "$SANDBOX/curl.argv"
  # Prometheus unreadable: room, said on stderr.
  rm "$SANDBOX/gw/rpd.json"
  run --separate-stderr "$ACCT" room --source free --model "m1 (kimi)"
  assert_success
  [[ "$stderr" == *"today's requests on m1 (kimi) are not read against its rpd 1800"* ]] || fail "$stderr"
  # Negative controls: without --model, or on a source with no rpd, no request count is read.
  rpd_reads 5000
  : > "$SANDBOX/curl.argv"
  run --separate-stderr "$ACCT" room --source free
  assert_success
  run --separate-stderr "$ACCT" room --source res --model "m1 (kimi)"
  assert_success
  ! grep -q litellm_proxy_total_requests "$SANDBOX/curl.argv"
}

@test "sources: an rpd that is not a whole number over 0, or on a source that is not a gateway key, is named and left out" {
  src_setup
  printf 'free litellm-key %s/res.key rpd=0\nfree2 litellm-key %s/res.key rpd=1.5\n' "$SRC" "$SRC" >> "$SANDBOX/sources"
  budget sk-res key 5 20
  budget sk-lazer key 40 100
  budget team team 40 100
  run --separate-stderr "$ACCT" status --json
  assert_success
  [[ "$stderr" == *"free: rpd is not a whole number over 0"* && "$stderr" == *"free2: rpd is not a whole number over 0"* ]] || fail "$stderr"
  [ "$(field free .rpd <<<"$output")" = null ]
  # rpd caps a gateway route: on a codex source it is named and left out.
  printf 'codex2 codex %s/codex rpd=10\n' "$SRC" >> "$SANDBOX/sources"
  run --separate-stderr "$ACCT" status --json
  [[ "$stderr" == *"codex2: rpd caps a gateway route, so a codex source has none"* ]] || fail "$stderr"
}

# queue_items <item json>... -- agent-queue answers source_live (--state running) and store route-paced
# (--state all --since) from these items, and nothing else
queue_items() {
  printf '%s\n' "$@" > "$SANDBOX/queue.jsonl"
  cat > "$SANDBOX/bin/agent-queue" <<'EOS'
#!/usr/bin/env bash
[[ "$1 $2" == "list --json" ]] || exit 2
case " $* " in
  *" --state running "*) jq -c 'select(.state == "running")' "$SANDBOX/queue.jsonl" ;;
  *" --state all --since "*) cat "$SANDBOX/queue.jsonl" ;;
  *) exit 2 ;;
esac
EOS
  chmod +x "$SANDBOX/bin/agent-queue"
}

# trainee-steady-queue P3: a trainee harness's slots are its source's cap, computed from the provider's
# published rpm, less every item live on it; the canaries share the key, so they leave it fewer.
@test "sources: rpm over run_rpm caps live items, a max_live= token is no option (ar-8419); a source with canaries live gets the smaller cap" {
  src_setup
  echo sk-nim > "$SRC/nim.key"
  printf 'nim litellm-key %s/nim.key rpm=40 run_rpm=13\nnimlo litellm-key %s/nim.key rpm=40 run_rpm=13 max_live=2\nnimbad litellm-key %s/nim.key rpm=40\n' "$SRC" "$SRC" "$SRC" >> "$SANDBOX/sources"
  budget sk-nim key 0 100
  echo '{"gateway":{"url":"http://gw.test"},"harnesses":{"nim":{"source":"nim"},"codex":{"source":"codex"}}}' > "$CLAUDE_ACCT_HARNESSES"
  # Negative control: nothing live, so the trainee has all 3 slots (40 / 13, rounded down).
  queue_items "$(item c0 codex running canary)"
  run --separate-stderr "$ACCT" status --json
  assert_success
  assert_equal "$(field nim '[.max_live, .max_live_basis, .live, .room.ok]' <<<"$output" | jq -c .)" '[3,"40 rpm over 13 a run",0,true]'
  # A hand-set max_live= is named as an unknown option and caps nothing; an rpm with no run_rpm is named and caps nothing.
  assert_equal "$(field nimlo '[.max_live, .max_live_basis]' <<<"$output" | jq -c .)" '[3,"40 rpm over 13 a run"]'
  [[ "$stderr" == *"nimlo: unknown option 'max_live=2'"* ]] || fail "max_live= was not named: $stderr"
  assert_equal "$(field nimbad .max_live <<<"$output")" null
  [[ "$stderr" == *'nimbad: rpm and run_rpm are both numbers over 0, or neither is set'* ]] || fail "no warning: $stderr"
  # Two canaries live on the key: one slot is left, so a trainee starts.
  queue_items "$(item c1 nim running canary)" "$(item c2 nim running canary)" "$(item w1 nim review)"
  run --separate-stderr "$ACCT" room --source nim
  assert_success
  # A third canary takes the last: the source refuses the trainee's start though no trainee runs.
  queue_items "$(item c1 nim running canary)" "$(item c2 nim running canary)" "$(item c3 nim running canary)"
  run --separate-stderr "$ACCT" room --source nim --json
  assert_failure 1
  assert_equal "$(jq -c '[.live, .max_live, .room.reason]' <<<"$output")" '[3,3,"max_live"]'
  # The refusal names the provider limit that set the cap.
  assert_equal "$(jq -r .room.why <<<"$output")" 'its 3 live sessions are all it takes (40 rpm over 13 a run)'
}

# ar-4935: a dispatch round picks its starts before it launches any, so the room each pick reads has to count the
# round's earlier picks; claude-acct counts them, as it owns the room rule.
@test "room counts the starts a dispatch round picked and has not launched (CLAUDE_ACCT_PENDING) live on their account or source (ar-4935)" {
  src_setup
  echo sk-nim > "$SRC/nim.key"
  printf 'nim litellm-key %s/nim.key rpm=40 run_rpm=20\n' "$SRC" >> "$SANDBOX/sources"
  budget sk-nim key 0 100
  echo '{"gateway":{"url":"http://gw.test"},"harnesses":{"nim":{"source":"nim"}}}' > "$CLAUDE_ACCT_HARNESSES"
  queue_items "$(item n1 nim running)"
  week main 30 84
  week alt 30 84
  # Negative control: one live of two, so nim has room, and no account has a session.
  run --separate-stderr "$ACCT" room --source nim --json
  assert_success
  run --separate-stderr "$ACCT" status --json
  assert_equal "$(field main '[.live, .working]' <<<"$output" | jq -c .) $(field alt '[.live, .working]' <<<"$output" | jq -c .)" '[0,0] [0,0]'
  # One nim start pending takes nim's last slot.
  CLAUDE_ACCT_PENDING=$'nim\t\n' run --separate-stderr "$ACCT" room --source nim --json
  assert_failure 1
  assert_equal "$(jq -c '[.live, .room.reason]' <<<"$output")" '[2,"max_live"]'
  # Claude starts pending are live and working on the account each picked (main's dir is empty).
  CLAUDE_ACCT_PENDING="claude"$'\t\n'"claude"$'\t'"$ALT"$'\n'"claude"$'\t'"$ALT"$'\n' run --separate-stderr "$ACCT" status --json
  assert_success
  assert_equal "$(field main '[.live, .working]' <<<"$output" | jq -c .) $(field alt '[.live, .working]' <<<"$output" | jq -c .)" '[1,1] [2,2]'
}

# ar-10060: a dispatch round's picks share the room inputs (CLAUDE_ACCT_BASE): the first room read writes them, each later
# one reads them, and each still lays the round's earlier picks (CLAUDE_ACCT_PENDING) on them, so none overcommits.
@test "room shares its inputs through CLAUDE_ACCT_BASE, and the second of two pending picks is still refused on a one-slot source (ar-10060)" {
  src_setup
  echo sk-nim > "$SRC/nim.key"
  printf 'nim litellm-key %s/nim.key rpm=20 run_rpm=20\n' "$SRC" >> "$SANDBOX/sources"
  budget sk-nim key 0 100
  echo '{"gateway":{"url":"http://gw.test"},"harnesses":{"nim":{"source":"nim"}}}' > "$CLAUDE_ACCT_HARNESSES"
  week main 30 84
  week alt 30 84
  local base="$SANDBOX/round/acct-base" nim='.sources[] | select(.name == "nim") | [.live, .max_live, .room.reason]'
  mkdir -p "$SANDBOX/round"
  # A room --source reads two rows: it neither writes the base nor reads one.
  CLAUDE_ACCT_BASE=$base run --separate-stderr "$ACCT" room --source nim --json
  assert_success
  [ ! -e "$base" ] || fail "room --source wrote the base"
  # The round's first pick: nothing pending, one free slot. Its read writes the base, the seconds it took on its read line.
  CLAUDE_ACCT_BASE=$base run --separate-stderr "$ACCT" room --json
  assert_equal "$(jq -c "$nim" <<<"$output")" '[0,1,"ok"]'
  grep -qE $'^read\037[0-9]+\\.[0-9]{3}$' "$base" || fail "no read line: $(cat -v "$base")"
  # A nim item starts outside the round: the base, read seconds ago, still answers, so the read was shared.
  queue_items "$(item n1 nim running)"
  CLAUDE_ACCT_BASE=$base run --separate-stderr "$ACCT" room --json
  assert_equal "$(jq -c "$nim" <<<"$output")" '[0,1,"ok"]'
  # The second pick: the first pending on nim takes its one slot, read from the shared inputs.
  CLAUDE_ACCT_BASE=$base CLAUDE_ACCT_PENDING=$'nim\t\n' run --separate-stderr "$ACCT" room --json
  assert_equal "$(jq -c "$nim" <<<"$output")" '[1,1,"max_live"]'
  # Claude picks pending are live and working on their account over the shared inputs too.
  CLAUDE_ACCT_BASE=$base CLAUDE_ACCT_PENDING="claude"$'\t'"$ALT"$'\n' run --separate-stderr "$ACCT" room --json
  assert_equal "$(jq -c '.accounts[] | select(.name == "alt") | [.live, .working]' <<<"$output")" '[1,1]'
  # Negative control: with no base the inputs are read live, and the running nim item fills the slot.
  run --separate-stderr "$ACCT" room --json
  assert_equal "$(jq -c "$nim" <<<"$output")" '[1,1,"max_live"]'
}

# 2026-11-19: the go canary lane started 8 runs into one $2.85 window, each refused at its first message (ar-3902).
@test "sources: room --source --model paces a priced route at its budget over run_usd, counting the runs started on it in its window, canaries too" {
  src_setup
  route_info
  budget sk-res key 5 20
  budget sk-lazer key 40 100
  budget team team 40 100
  sed -i 's/^res .*/& run_usd=1.2/' "$SANDBOX/sources"
  echo '{"gateway":{"url":"http://gw.test"},"harnesses":{"gotrain":{"source":"res","launcher":"opencode","models":{"glm":"go/m1 (glm)","kimi":"go/m1 (kimi)"}},"other":{"source":"lazer","launcher":"opencode","models":{"glm":"go/m1 (glm)"}}}}' > "$CLAUDE_ACCT_HARNESSES"
  # $2.85 over $1.2 a run is 2 runs a 5h window. Negative control: one run in it, one 6h ago, one on kimi,
  # one on another source: room.
  queue_items "$(item g1 gotrain done canary glm $((NOW - 3600)))" "$(item g0 gotrain done '' glm $((NOW - 6 * 3600)))" \
    "$(item k1 gotrain running '' kimi)" "$(item o1 other running '' glm)"
  run --separate-stderr "$ACCT" room --source res --model "m1 (glm)"
  assert_success
  # A second run on the route, a trainee beside the canary: the window carries no third.
  queue_items "$(item g1 gotrain done canary glm $((NOW - 3600)))" "$(item g2 gotrain running '' glm $((NOW - 60)))"
  run --separate-stderr "$ACCT" room --source res --model "m1 (glm)"
  assert_failure 1
  assert_output 'res: 2 runs started on m1 (glm) in the last 5h, all its $2.85 a window carries at $1.2 a run'
  run --separate-stderr "$ACCT" room --source res --model "m1 (glm)" --json
  assert_failure 1
  [ "$(jq -r '.room.reason' <<<"$output")" = route_pace ]
  # The route with no deployment budget, and the source asked with no model, have room.
  run --separate-stderr "$ACCT" room --source res --model "m1 (kimi)"
  assert_success
  run --separate-stderr "$ACCT" room --source res
  assert_success
}

@test "sources: room --source reads that source and its parent, not another key or a Claude account" {
  src_setup
  echo sk-other > "$SRC/other.key"
  printf 'other litellm-key %s/other.key parent=lazer\n' "$SRC" >> "$SANDBOX/sources"
  budget sk-res key 5 20
  budget sk-lazer key 40 100
  budget team team 40 100
  run --separate-stderr "$ACCT" room --source res
  assert_success
  # the key and the parent's key, each read and probed, and the team: five calls, none for sk-other or the usage endpoint
  [ "$(wc -l < "$SANDBOX/curl.argv")" = 5 ]
  grep -q 'sk-res' "$SANDBOX/curl.stdin"
  ! grep -q 'sk-other' "$SANDBOX/curl.stdin"
  ! grep -q 'anthropic' "$SANDBOX/curl.argv"
}

# gw_setup -- src_setup with a viewer key, a gateway config, and a gateway that answers the team and
# key lists in the live shape: a key object carries its secret (token, key_name) beside the fields kept.
gw_setup() {
  src_setup
  echo sk-viewer > "$SRC/viewer.key"
  jq --arg r "$SRC/viewer.key" '.gateway.reader_key_file = $r' "$CLAUDE_ACCT_HARNESSES" > "$SRC/h.json" && mv "$SRC/h.json" "$CLAUDE_ACCT_HARNESSES"
  printf 'codex codex %s/codex reserve=30 priority=low\ncore litellm-team %s/lazer.key\nres litellm-key %s/res.key parent=core\n' "$SRC" "$SRC" "$SRC" > "$CLAUDE_ACCT_SOURCES"
  cat > "$SRC/litellm.yaml" <<'EOS'
router_settings:
  model_group_alias: {fast: "fast (gpt-oss-120b)"}
  fallbacks:
    - {"fast (gpt-oss-120b)": ["assist (gemini-flash)"]}
EOS
  export CLAUDE_ACCT_GATEWAY_CONFIG="$SRC/litellm.yaml"
  echo '[{"team_id":"t1","team_alias":"lazer-pool","spend":60,"max_budget":50,"blocked":false,"budget_duration":"1mo","metadata":{"priority":"low"}}]' > "$SANDBOX/gw/team-list.json"
  echo '{"keys":[{"token":"hash-abc123","key_name":"sk-...wxyz","key_alias":"comms-triage","team_id":"t1","spend":1.5,"max_budget":25,"blocked":false,"budget_duration":"30d","models":["fast"],"metadata":{"consumer":"comms tier 2","priority":"must"}}]}' > "$SANDBOX/gw/key-list.json"
  cat > "$SANDBOX/bin/curl" <<'EOS'
#!/usr/bin/env bash
cat > /dev/null
case "${*: -1}" in
  */team/list) cat "$SANDBOX/gw/team-list.json" ;;
  */key/list*) cat "$SANDBOX/gw/key-list.json" ;;
  */key/info) echo '{"info":{"key_alias":"comms-triage","token":"hash-abc123"}}' ;;
  *) exit 22 ;;
esac
EOS
  chmod +x "$SANDBOX/bin/curl"
}

@test "gateway: the snapshot joins teams, keys, sources and the config's fallbacks, with no key secret" {
  gw_setup
  run "$ACCT" gateway --out "$SRC/gw.json"
  assert_success
  run jq -c '[.keys[0].alias, .keys[0].team, .keys[0].priority, .teams[0].priority, (.sources | map([.priority, .key])), .fallbacks["fast (gpt-oss-120b)"][0], .aliases.fast]' "$SRC/gw.json"
  assert_output '["comms-triage","lazer-pool","must","low",[["low",null],[null,null],[null,"comms-triage"]],"assist (gemini-flash)","fast (gpt-oss-120b)"]'
  run grep -c 'hash-abc123\|wxyz\|sk-' "$SRC/gw.json"
  assert_output 0
}

@test "gateway: a gateway that cannot be read keeps the old snapshot and exits 1" {
  gw_setup
  echo '{"old":true}' > "$SRC/gw.json"
  printf '#!/usr/bin/env bash\nexit 22\n' > "$SANDBOX/bin/curl"
  run "$ACCT" gateway --out "$SRC/gw.json"
  assert_failure 1
  assert_output --partial 'is unchanged'
  run cat "$SRC/gw.json"
  assert_output '{"old":true}'
  run bash -c 'ls -A "$1" | grep -c "^.gateway"' _ "$SRC"
  assert_output 0
}

@test "gateway: a key list longer than one page keeps the old snapshot and exits 1" {
  gw_setup
  echo '{"old":true}' > "$SRC/gw.json"
  jq -c '. + {total_count: 101, current_page: 1, total_pages: 2}' "$SANDBOX/gw/key-list.json" > "$SRC/kl.json" && mv "$SRC/kl.json" "$SANDBOX/gw/key-list.json"
  run "$ACCT" gateway --out "$SRC/gw.json"
  assert_failure 1
  assert_output --partial 'more keys than one page'
  run cat "$SRC/gw.json"
  assert_output '{"old":true}'
}

@test "gateway: the config comes from the home-config clone's upstream tip, not its working tree" {
  gw_setup
  unset CLAUDE_ACCT_GATEWAY_CONFIG
  export HOME_CONFIG="$SRC/hc"
  git init -q --bare "$SRC/hc.git"
  git clone -q "$SRC/hc.git" "$HOME_CONFIG" 2>/dev/null
  mkdir -p "$HOME_CONFIG/apps/litellm"
  cp "$SRC/litellm.yaml" "$HOME_CONFIG/apps/litellm/config.yaml"
  git -C "$HOME_CONFIG" -c user.name=t -c user.email=t@t add -A
  git -C "$HOME_CONFIG" -c user.name=t -c user.email=t@t commit -qm tip
  git -C "$HOME_CONFIG" push -q origin HEAD 2>/dev/null
  git -C "$HOME_CONFIG" branch -q -u "origin/$(git -C "$HOME_CONFIG" branch --show-current)"
  echo 'router_settings: {}' > "$HOME_CONFIG/apps/litellm/config.yaml"
  run "$ACCT" gateway --out "$SRC/gw.json"
  assert_success
  run jq -c '[(.aliases | length > 0), (.fallbacks | length > 0)]' "$SRC/gw.json"
  assert_output '[true,true]'
}

@test "gateway: no config to read leaves aliases and fallbacks null and still writes the snapshot" {
  gw_setup
  unset CLAUDE_ACCT_GATEWAY_CONFIG
  export HOME_CONFIG="$SRC/no-such-clone"
  run "$ACCT" gateway --out "$SRC/gw.json"
  assert_success
  assert_output --partial 'aliases and fallbacks are null'
  run jq -c '[.aliases, .fallbacks, .keys[0].alias]' "$SRC/gw.json"
  assert_output '[null,null,"comms-triage"]'
}

@test "textfile: with no dir it writes into the one the machine's node_exporter reads, a k3s node's included" {
  export CLAUDE_ACCT_NOW=$NOW
  week main 30 84
  local ws="$SANDBOX/node_exporter/textfile" k3s="$SANDBOX/node-exporter-textfile"
  unset PROM_TEXTFILE_DIR
  export PROM_TEXTFILE_DIRS="$ws:$k3s"
  mkdir -p "$HOME/.local/bin"; printf '#!/usr/bin/env bash\nexit 0\n' > "$HOME/.local/bin/fleet-lease"; chmod +x "$HOME/.local/bin/fleet-lease"
  # no collector on this machine: skipped, nothing written, status 0
  run "$ACCT" textfile
  assert_success
  [ ! -e "$ws" ] && [ ! -e "$k3s" ]
  mkdir -p "$k3s"
  run "$ACCT" textfile
  assert_success
  run cat "$k3s/claude_acct.prom"
  assert_line 'claude_account_read_ok{account="main",kind="claude"} 1'
  [ ! -e "$ws" ]
}

@test "textfile: with no dir only the fleet-lease holder publishes; another machine or one that cannot tell writes nothing" {
  # a fleet worker's copy read every source unread and, merged by account, blanked every Burn row
  export CLAUDE_ACCT_NOW=$NOW
  week main 30 84
  export PROM_TEXTFILE_DIR="$SANDBOX/tf"
  mkdir -p "$PROM_TEXTFILE_DIR" "$HOME/.local/bin"
  # the check runs ~/.local/bin/fleet-lease, as the units do, never a PATH lookup: a fleet
  # worker's systemd PATH has no ~/.local/bin, and its 127 kept the copy that blanked the rows
  printf '#!/usr/bin/env bash\nexit 0\n' > "$SANDBOX/bin/fleet-lease"; chmod +x "$SANDBOX/bin/fleet-lease"
  lease() { printf '#!/usr/bin/env bash\n[ "$1" = claude-acct-usage ] || exit 9\nexit %s\n' "$1" > "$HOME/.local/bin/fleet-lease"; chmod +x "$HOME/.local/bin/fleet-lease"; }
  echo 'old 1' > "$PROM_TEXTFILE_DIR/claude_acct.prom"
  lease 2
  run "$ACCT" textfile
  assert_success
  assert_output --partial 'fleet-lease cannot tell who holds the lease (exit 2)'
  run cat "$PROM_TEXTFILE_DIR/claude_acct.prom"
  assert_output 'old 1'
  lease 1
  run env PATH="$SANDBOX/bin:/usr/bin:/bin" "$ACCT" textfile
  assert_success
  # not written; `fleet-lease renew` removes the copy (fleet_lease.bats)
  run cat "$PROM_TEXTFILE_DIR/claude_acct.prom"
  assert_output 'old 1'
  # an explicit dir is not the collector's, so it publishes on any machine
  mkdir -p "$SANDBOX/own"
  run "$ACCT" textfile "$SANDBOX/own"
  assert_success
  [ -s "$SANDBOX/own/claude_acct.prom" ]
  lease 0
  run "$ACCT" textfile
  assert_success
  run cat "$PROM_TEXTFILE_DIR/claude_acct.prom"
  assert_line 'claude_account_read_ok{account="main",kind="claude"} 1'
}

# --- models: the catalog a litellm key may call (ladder-scout) --------------------------
@test "models: a litellm-key source lists the ids its key may call, one a line" {
  src_setup
  sed -i 's|\*/team/info\*) cat|*/v1/models) cat "$SANDBOX/gw/models.$key.json" ;;\n  */team/info*) cat|' "$SANDBOX/bin/curl"
  echo '{"data":[{"id":"m1 (glm)"},{"id":"m1 (kimi)"}]}' > "$SANDBOX/gw/models.sk-res.json"
  run --separate-stderr "$ACCT" models res
  assert_success
  assert_output $'m1 (glm)\nm1 (kimi)'
  # The key went in on stdin, never on the command line.
  run grep -c 'sk-res' "$SANDBOX/curl.argv"
  assert_output 0
}

@test "models: a source that is no litellm-key row exits 3, and an unreadable gateway exits 1" {
  src_setup
  run --separate-stderr "$ACCT" models codex
  assert_failure 3
  run --separate-stderr "$ACCT" models nosuch
  assert_failure 3
  run --separate-stderr "$ACCT" models res
  assert_failure 1
  [[ "$stderr" == *"could not read res's models"* ]] || fail "$stderr"
}

@test "models: a key the gateway lists no models for is an empty catalog, exit 0" {
  src_setup
  sed -i 's|\*/team/info\*) cat|*/v1/models) cat "$SANDBOX/gw/models.$key.json" ;;\n  */team/info*) cat|' "$SANDBOX/bin/curl"
  echo '{"data":[]}' > "$SANDBOX/gw/models.sk-res.json"
  run --separate-stderr "$ACCT" models res
  assert_success
  assert_output ""
}

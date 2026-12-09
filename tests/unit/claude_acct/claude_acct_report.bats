#!/usr/bin/env bats
# claude-acct report (lib/report.sh): the room verdict, status, textfile, live sessions and burn, and pace.conf, the one source of the pace rule.
# claude-acct reads no network: usage is seeded as cache files and curl is stubbed. The setup and stubs every claude_acct_*.bats loads are in claude_acct/common.bash.
# shard-seconds: 55 (estimate from the test count of claude_acct.bats, which main run 46508954763 did not measure; tests/shard.sh reads it until main's table lists this file)

bats_require_minimum_version 1.5.0

load 'common'

@test "status --json: run_out is when the live sessions empty the week at their burn now" {
  # 2026-11-09: a straight line from the week start said main ran out Tue 21:12; its burn then ran
  # it out Wed night to Thu morning (backtest: .59 points/h off over 6h, live x rate .32).
  export CLAUDE_ACCT_NOW=$NOW
  session_rates 0.1
  week main 30 84
  week alt 80 84
  live "$ALT" 10   # 1 point an hour, 20 left
  run --separate-stderr "$ACCT" status --json
  assert_success
  [ "$(field main .week_gone <<<"$output")" = 50 ]
  [ "$(field main .room.ok <<<"$output")" = true ]
  # no live sessions, no burn: it lasts to the reset
  [ "$(field main .run_out <<<"$output")" = null ]
  [ "$(field alt .room.reason <<<"$output")" = pace ]
  [ "$(field alt .run_out <<<"$output")" = "$((NOW + 20 * 3600))" ]
  # Negative control: a burn that lasts past the reset is null, not a time after it.
  live "" 1        # 0.1 an hour, 70 left: 700h, past the reset in 84h
  run --separate-stderr "$ACCT" status --json
  [ "$(field main .run_out <<<"$output")" = null ]
}

@test "status --json: the first hour of a week, and an account past its limit" {
  export CLAUDE_ACCT_NOW=$NOW
  week main 0 167
  week alt 104 10
  live "$ALT" 1
  run --separate-stderr "$ACCT" status --json
  assert_success
  [ "$(field main .room.ok <<<"$output")" = true ]
  [ "$(field main .run_out <<<"$output")" = null ]
  [ "$(field alt .room.ok <<<"$output")" = false ]
  [ "$(field alt '.run_out < '$NOW <<<"$output")" = true ]
}

@test "status --json: a failed read says so instead of a number" {
  run --separate-stderr "$ACCT" status --json
  assert_success
  [ "$(field main .state <<<"$output")" = unread ]
  [ "$(field main .week_used <<<"$output")" = null ]
}

@test "status: a table row per account, with email and 24h dollars from Prometheus" {
  export CLAUDE_ACCT_NOW=$NOW
  week main 30 84
  week alt 80 84
  echo '{"oauthAccount":{"emailAddress":"m@x"}}' > "$HOME/.claude.json"
  echo '{"oauthAccount":{"emailAddress":"a@x"}}' > "$ALT/.claude.json"
  printf '#!/usr/bin/env bash\necho %s\n' "'{\"status\":\"success\",\"data\":{\"result\":[{\"metric\":{\"user_email\":\"m@x\"},\"value\":[0,\"600.4\"]}]}}'" > "$SANDBOX/bin/curl"
  export CC_PROM_URL=http://prom.test
  run "$ACCT" status
  assert_success
  assert_line --regexp '^main +- +30% +50% +.*\$600 +0 +0\.83 +now +ok +claude +m@x$'
  assert_line --regexp '^alt +- +80% +50% +.*\$0 +0 +0\.24 +[A-Z][a-z]{2} [0-9:]{5} +pace +claude +a@x$'
}

@test "status: Prometheus down leaves the percents and blanks only the dollars" {
  export CLAUDE_ACCT_NOW=$NOW
  week main 30 84
  echo '{"oauthAccount":{"emailAddress":"m@x"}}' > "$HOME/.claude.json"
  export CC_PROM_URL=http://prom.test   # the curl stub fails
  run "$ACCT" status
  assert_success
  assert_line --regexp '^main +- +30% +50% +.* - +0 +0\.83 +now +ok +claude +m@x$'
}

@test "live sessions count per account, only claude processes" {
  export CLAUDE_ACCT_NOW=$NOW CLAUDE_ACCT_PROC="$SANDBOX/proc"
  week main 30 84
  week alt 30 84
  local p
  # main last too: its line once came out empty and $(...) dropped it
  for p in 1:claude:"" 2:claude:"" 3:claude:"$ALT" 4:bash:"$ALT" 5:claude:"" 6:claude:""; do
    IFS=: read -r pid comm dir <<<"$p"
    mkdir -p "$SANDBOX/proc/$pid"
    echo "$comm" > "$SANDBOX/proc/$pid/comm"
    [ -z "$dir" ] && : > "$SANDBOX/proc/$pid/environ" || printf 'CLAUDE_CONFIG_DIR=%s\0' "$dir" > "$SANDBOX/proc/$pid/environ"
  done
  # a claude-lazer session (no CLAUDE_CONFIG_DIR, on the gateway) spends no account
  printf 'ANTHROPIC_BASE_URL=https://llm.example\0' > "$SANDBOX/proc/6/environ"
  run --separate-stderr "$ACCT" status --json
  [ "$(field main .live <<<"$output")" = 3 ]
  [ "$(field alt .live <<<"$output")" = 1 ]
}

@test "an idle or waiting session is live but burns nothing; busy, shell and unregistered ones work" {
  # 2026-11-11 (ar-1682): max4 carried 27 claudes, 11 of them idle, and its burn read 1.4/h against
  # a measured 1.0/h; bnb read committed only through its idle and waiting ones, and dispatch stopped.
  export CLAUDE_ACCT_NOW=$NOW CLAUDE_ACCT_PROC="$SANDBOX/proc"
  session_rates 0.1
  week main 50 50
  week alt 50 50   # 1 point an hour to spare
  mkdir -p "$HOME/.claude/sessions"
  local p
  for p in 1:idle 2:waiting 3:busy 4:shell 5:none 6:idle 7:idle 8:idle 9:idle 10:idle 11:idle 12:idle; do
    IFS=: read -r pid st <<<"$p"
    mkdir -p "$SANDBOX/proc/$pid"
    echo claude > "$SANDBOX/proc/$pid/comm"
    printf 'CLAUDE_CONFIG_DIR=%s\0' "$ALT" > "$SANDBOX/proc/$pid/environ"
    # the registry writes compact JSON; pid 2 is spaced, which the match allows too
    [ "$st" = none ] || printf '{"pid":%s,"kind":"interactive","status":%s"%s","statusUpdatedAt":%s}\n' "$pid" "$([ "$pid" = 2 ] && echo ' ')" "$st" "$((NOW * 1000))" > "$HOME/.claude/sessions/$pid.json"
  done
  run --separate-stderr "$ACCT" status --json
  [ "$(field alt .live <<<"$output")" = 12 ]
  [ "$(field alt .working <<<"$output")" = 3 ]
  [ "$(field alt '.burn * 10 | round' <<<"$output")" = 3 ]
  [ "$(field alt .room.ok <<<"$output")" = true ]
  # counted live, 12 x 0.1 would read committed
  for p in 1 2 6 7 8 9 10 11 12; do sed -i -E 's/"status": ?"[a-z]*"/"status":"busy"/' "$HOME/.claude/sessions/$p.json"; done
  run --separate-stderr "$ACCT" status --json
  [ "$(field alt .working <<<"$output")" = 12 ]
  [ "$(field alt .room.reason <<<"$output")" = committed ]
}

@test "BURN_OVER_PCT lets working sessions burn past what the week sustains before committed refuses" {
  export CLAUDE_ACCT_NOW=$NOW CLAUDE_ACCT_PROC="$SANDBOX/proc"
  session_rates 0.1
  week main 50 50
  week alt 50 50   # 1 point an hour to spare
  mkdir -p "$HOME/.claude/sessions"
  local pid
  for pid in 1 2 3 4 5 6 7 8 9 10 11 12; do   # 12 working x 0.1 = 1.2/h, past the 1/h it sustains
    mkdir -p "$SANDBOX/proc/$pid"
    echo claude > "$SANDBOX/proc/$pid/comm"
    printf 'CLAUDE_CONFIG_DIR=%s\0' "$ALT" > "$SANDBOX/proc/$pid/environ"
    printf '{"pid":%s,"kind":"interactive","status":"busy","statusUpdatedAt":%s}\n' "$pid" "$((NOW * 1000))" > "$HOME/.claude/sessions/$pid.json"
  done
  run --separate-stderr "$ACCT" status --json
  [ "$(field alt .room.reason <<<"$output")" = committed ]
  # the env pre-set is gone: only settings_get's value moves it (#3308 review)
  CLAUDE_ACCT_BURN_OVER_PCT=50 run --separate-stderr "$ACCT" status --json
  [ "$(field alt .room.reason <<<"$output")" = committed ]
  "$SETTINGS_BIN" set pace.BURN_OVER_PCT 50
  run --separate-stderr "$ACCT" status --json
  [ "$(field alt .room.ok <<<"$output")" = true ]
  # a window over the standing value wins while it is in force
  "$SETTINGS_BIN" set pace.BURN_OVER_PCT 0 --until '+2 hours'
  run --separate-stderr "$ACCT" status --json
  [ "$(field alt .room.reason <<<"$output")" = committed ]
}

@test "a busy or shell session whose status is older than ACTIVE_MIN is live but not working (ar-1018)" {
  # 2026-11-07: 5 of 33 claudes were a LANDED or CHAT session idle for hours, still on "shell", counted as burn.
  export CLAUDE_ACCT_NOW=$NOW CLAUDE_ACCT_PROC="$SANDBOX/proc"
  session_rates 0.1
  week main 50 50
  week alt 50 50
  mkdir -p "$HOME/.claude/sessions"
  local p pid st age
  # age is minutes since the last status change: 19 is inside the 20 minute window, 21 and 600 outside, "none" has no registry file
  # updatedAt is fresh on every one: a write that is not a status change must not make a stale session work
  for p in 1:busy:19 2:shell:19 3:busy:21 4:shell:600 5:none:0; do
    IFS=: read -r pid st age <<<"$p"
    mkdir -p "$SANDBOX/proc/$pid"
    echo claude > "$SANDBOX/proc/$pid/comm"
    printf 'CLAUDE_CONFIG_DIR=%s\0' "$ALT" > "$SANDBOX/proc/$pid/environ"
    [ "$st" = none ] || printf '{"pid":%s,"kind":"interactive","status":"%s","updatedAt":%s,"statusUpdatedAt":%s}\n' "$pid" "$st" "$((NOW * 1000))" "$(((NOW - age * 60) * 1000))" > "$HOME/.claude/sessions/$pid.json"
  done
  run --separate-stderr "$ACCT" status --json
  [ "$(field alt .live <<<"$output")" = 5 ]
  [ "$(field alt .working <<<"$output")" = 3 ]
}

@test "live_of forks no tool per process" {
  # pick runs this loop on every agentctl-run call; a fork per /proc entry cost 2.3s of 2.5s (ar-1007).
  local p
  for p in 1:claude:"" 2:bash:"" 3:claude:"$ALT" 4:claude:gw; do
    IFS=: read -r pid comm dir <<<"$p"
    mkdir -p "$SANDBOX/proc/$pid"
    echo "$comm" > "$SANDBOX/proc/$pid/comm"
    case "$dir" in
      "") printf 'HOME=/h\0' ;;
      gw) printf 'ANTHROPIC_BASE_URL=https://llm.example\0' ;;
      *) printf 'A=1\0CLAUDE_CONFIG_DIR=%s/\0CLAUDE_CONFIG_DIR=/not-first\0' "$dir" ;;
    esac > "$SANDBOX/proc/$pid/environ"
  done
  printf 'claude\0--model\0sonnet\0-p\0x\0' > "$SANDBOX/proc/3/cmdline"
  mkdir -p "$SANDBOX/proc/5"   # a process gone between the glob and the read: no comm, no environ
  echo claude > "$SANDBOX/proc/5/comm"; rm "$SANDBOX/proc/5/comm"
  mkdir -p "$SANDBOX/shim"
  for p in cat head tr sed awk grep; do
    printf '#!/bin/sh\necho "%s $*" >> "%s/fork.log"\nexec /usr/bin/env -i PATH=/usr/bin:/bin %s "$@"\n' "$p" "$SANDBOX" "$p" > "$SANDBOX/shim/$p"
    chmod +x "$SANDBOX/shim/$p"
  done
  src
  PATH="$SANDBOX/shim:$PATH" run --separate-stderr live_of
  assert_success
  [ -z "$stderr" ]
  # each line ends in a tab and its model's weight: pid 3 runs --model sonnet, pid 1 has no cmdline (1)
  [ "$(sort <<<"$output" | paste -sd' ')" = "@"$'\t'"1 @$ALT"$'\t'"0.6" ]
  [ ! -e "$SANDBOX/fork.log" ] || { cat "$SANDBOX/fork.log"; false; }
}

@test "store: the core the libs call answers one process, one dir, one account's email and refuses a call it does not know" {
  mkdir -p "$SANDBOX/proc/7" "$SANDBOX/proc/8"
  printf 'A=1\0CLAUDE_CONFIG_DIR=%s/\0' "$ALT" > "$SANDBOX/proc/7/environ"
  printf 'ANTHROPIC_BASE_URL=https://llm.example\0' > "$SANDBOX/proc/8/environ"
  src
  run acct_store config-dir 7; assert_output "$ALT"
  run acct_store config-dir 8; assert_output ''
  run acct_store gateway 8; assert_output https://llm.example
  run acct_store gateway 7; assert_output ''
  run acct_store gateway 99; assert_output ''
  run acct_store norm-dir "$HOME/.claude/"; assert_output ''
  run acct_store norm-dir "$ALT/"; assert_output "$ALT"
  run acct_store email "$ALT"; assert_output ''
  echo '{"oauthAccount":{"emailAddress":"alt@example.com"}}' > "$ALT/.claude.json"
  echo '{"oauthAccount":{"emailAddress":"main@example.com"}}' > "$HOME/.claude.json"
  run acct_store email "$ALT"; assert_output alt@example.com
  run acct_store email ''; assert_output main@example.com
  run acct_store gateway ../x; assert_failure 64
  run acct_store nope; assert_failure 64
}

@test "store: a core that cannot run gives no live rows, never an idle fleet" {
  src
  ACCT_BIN="$SANDBOX/no-front"
  run -127 live_of  # the missing front: sh's own 127, kept by `|| return`
}

@test "textfile: publishes each account, marks a failed read, and leaves no temp file" {
  export CLAUDE_ACCT_NOW=$NOW
  week main 30 84
  mkdir -p "$SANDBOX/tf"
  rm -f "$XDG_CACHE_HOME/claude-acct/alt.json"
  run "$ACCT" textfile "$SANDBOX/tf"
  assert_success
  run cat "$SANDBOX/tf/claude_acct.prom"
  assert_line 'claude_account_read_ok{account="main",kind="claude"} 1'
  assert_line 'claude_account_week_used_percent{account="main",kind="claude"} 30'
  assert_line 'claude_account_week_gone_percent{account="main",kind="claude"} 50'
  assert_line 'claude_account_room{account="main",kind="claude"} 1'
  refute_line --partial 'over_pace'
  refute_line --partial 'five_hour'
  assert_line 'claude_account_read_ok{account="alt",kind="claude"} 0'
  refute_line --partial 'week_used_percent{account="alt",kind="claude"}'
  # negative control: an unread account publishes no burn or pace figure
  refute_line --regexp '(burn|sustain|on_pace).*account="alt"'
  assert_line --regexp '^claude_account_sustain_points_per_hour\{account="main",kind="claude"\} 0\.833'
  [ -z "$(find "$SANDBOX/tf" -name '.claude_acct*')" ]
}

@test "textfile: a reported five hour window publishes its percent and its reset" {
  export CLAUDE_ACCT_NOW=$NOW
  week main 30 84
  printf '%s' "$(jq -c '.five_hour = {utilization: 26, resets_at: "2026-11-04T03:39:59.658454+00:00"}' "$XDG_CACHE_HOME/claude-acct/main.json")" > "$XDG_CACHE_HOME/claude-acct/main.json"
  mkdir -p "$SANDBOX/tf"
  run "$ACCT" textfile "$SANDBOX/tf"
  assert_success
  run cat "$SANDBOX/tf/claude_acct.prom"
  assert_line 'claude_account_five_hour_percent{account="main",kind="claude"} 26'
  assert_line 'claude_account_five_hour_resets_timestamp_seconds{account="main",kind="claude"} 1793763599'
}

@test "textfile: every claude_account_ row carries the account's email, and a row with none carries no email label" {
  export CLAUDE_ACCT_NOW=$NOW
  week main 30 84
  week alt 40 84
  echo '{"oauthAccount":{"emailAddress":"m@x"}}' > "$HOME/.claude.json"
  rm -f "$ALT/.claude.json"
  mkdir -p "$SANDBOX/tf"
  run "$ACCT" textfile "$SANDBOX/tf"
  assert_success
  run cat "$SANDBOX/tf/claude_acct.prom"
  assert_line 'claude_account_week_used_percent{account="main",kind="claude",email="m@x"} 30'
  assert_line --regexp '^claude_account_(burn_points_per_hour|resets_timestamp_seconds|room_reason)\{account="main",kind="claude",email="m@x"'
  # every main row has it
  [ "$(grep -c '^claude_account_.*account="main"' <<< "$output")" = "$(grep -c '^claude_account_.*account="main".*email="m@x"' <<< "$output")" ]
  # negative control: alt has no .claude.json, so no email label on any of its rows
  refute_line --regexp 'account="alt".*email='
  assert_line 'claude_account_week_used_percent{account="alt",kind="claude"} 40'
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

@test "room: of the accounts under pace the sooner reset wins" {
  export CLAUDE_ACCT_NOW=$NOW
  week main 10 150
  week alt 20 30
  run --separate-stderr "$ACCT" room
  assert_success
  assert_output "$ALT"
}

@test "the live sessions an account already carries count against what it has left" {
  # 2026-11-04: alt at 95% resetting in 5h carried 12 live and still won on its reset alone,
  # while main sat idle at 89% with 27h to go and was on course to lose its 11% at the reset.
  export CLAUDE_ACCT_NOW=$NOW
  session_rates 0.07
  week main 89 27   # carries 0.41 an hour
  week alt 95 5     # carries 1 an hour
  run --separate-stderr "$ACCT" pick
  assert_output "$ALT"
  live "$ALT" 12    # burns 0.84 of it: 0.16 spare against main's 0.41
  run --separate-stderr "$ACCT" pick
  assert_output ''
  run --separate-stderr "$ACCT" status --json
  [ "$(field alt '.burn * 100 | round' <<<"$output")" = 84 ]
  [ "$(field main .burn <<<"$output")" = 0 ]
}

@test "every account overcommitted: the one with less burn per point left takes the next start" {
  export CLAUDE_ACCT_NOW=$NOW
  session_rates 0.1
  week main 50 50   # carries 1 an hour
  week alt 50 50
  live "" 20        # twice what it carries
  live "$ALT" 15    # 1.5 times
  run --separate-stderr "$ACCT" pick
  assert_output "$ALT"
  live "$ALT" 10
  run --separate-stderr "$ACCT" pick
  assert_output ''
}

@test "every account overcommitted: the next start goes where it keeps running longest" {
  # 2026-11-05: alt fresh at 19% with 26 live caps in 27h, bnb at 89% with 9 live caps in 10h.
  # Burn per spare point an hour sent cl to bnb, which its own sessions empty first.
  export CLAUDE_ACCT_NOW=$NOW
  session_rates 0.118
  week main 89 30
  week alt 19 150
  live "" 9
  live "$ALT" 26
  run --separate-stderr "$ACCT" pick
  assert_success
  assert_output "$ALT"
}

@test "room: under pace, the account with spare room after its live sessions wins" {
  export CLAUDE_ACCT_NOW=$NOW
  session_rates 0.1
  week main 10 150  # sooner reset elsewhere would win with nothing live
  week alt 20 30
  live "$ALT" 30    # 3 an hour against 2.7 it can carry
  run --separate-stderr "$ACCT" room
  assert_success
  assert_output ''
}

@test "room: an account under pace that its live sessions already overcommit has none" {
  export CLAUDE_ACCT_NOW=$NOW
  session_rates 0.1
  week main 50 50
  week alt 50 50   # both under pace, 1 point an hour to spare
  live "$ALT" 15
  run --separate-stderr "$ACCT" room
  assert_success
  assert_output ''
  live "" 12
  run --separate-stderr "$ACCT" room
  assert_failure 1
  [[ "$stderr" == *'working sessions use the rest of its week before the reset'* ]]
  # a hand start is told, never refused
  run --separate-stderr "$ACCT" pick
  assert_success
}

@test "the session rate comes from Prometheus, is cached, falls back when unreadable, and a pick never asks" {
  cat > "$SANDBOX/bin/curl" <<'STUB'
#!/usr/bin/env bash
case "$*" in *working_cost*) echo '{"status":"success","data":{"result":[{"metric":{},"value":[0,"0.31"]}]}}' ;; *) exit 22 ;; esac
STUB
  export CC_PROM_URL=http://prom.test
  # a pick (nospend) never asks Prometheus, so `cl` off the LAN does not wait
  run bash -c "source '$ACCT_SRC'; session_rate nospend"
  assert_output "$(sed -n "s/^CLAUDE_SESSION_RATE=//p" "$REPO_ROOT/.config/claude-acct/pace.conf")"
  [ ! -e "$XDG_CACHE_HOME/claude-acct/session_rate" ]
  run bash -c "source '$ACCT_SRC'; session_rate"
  assert_output 0.31
  touch -d '-1 day' "$XDG_CACHE_HOME/claude-acct/session_rate"
  run bash -c "source '$ACCT_SRC'; session_rate nospend"
  assert_output 0.31
  touch "$XDG_CACHE_HOME/claude-acct/session_rate"
  printf '#!/usr/bin/env bash\nexit 22\n' > "$SANDBOX/bin/curl"
  run bash -c "source '$ACCT_SRC'; session_rate"
  assert_output 0.31
  rm "$XDG_CACHE_HOME/claude-acct/session_rate"
  run bash -c "source '$ACCT_SRC'; session_rate"
  assert_output "$(sed -n "s/^CLAUDE_SESSION_RATE=//p" "$REPO_ROOT/.config/claude-acct/pace.conf")"
  # a source keeps the queue-item rate: the Claude one is a different unit (ar-1018)
  run bash -c "source '$ACCT_SRC'; session_rate '' codex"
  assert_output "$(sed -n "s/^SESSION_RATE=//p" "$REPO_ROOT/.config/claude-acct/pace.conf")"
}

@test "the session rate collapses each account to one series, so a new metric label still has a partner 6h back" {
  cat > "$SANDBOX/bin/curl" <<'STUB'
#!/usr/bin/env bash
printf '%s\n' "$@" >> "$SANDBOX/prom.args"
echo '{"status":"success","data":{"result":[{"metric":{},"value":[0,"0.06"]}]}}'
STUB
  export CC_PROM_URL=http://prom.test SANDBOX
  run bash -c "source '$ACCT_SRC'; session_rate; session_rate '' codex"
  assert_success
  run grep -cF 'max by (account) (claude_account_week_used_percent{kind=~"claude|"} offset 6h)' "$SANDBOX/prom.args"
  assert_output 1
  run grep -cF 'max by (account) (claude_account_week_used_percent{account="codex"} offset 6h)' "$SANDBOX/prom.args"
  assert_output 1
  run grep -cF 'avg_over_time((max by (account) (claude_account_working_cost{account="codex"}))[6h:5m]) and on (account)' "$SANDBOX/prom.args"
  assert_output 1
}

@test "room: today's numbers refuse main and take alt" {
  export CLAUDE_ACCT_NOW=$NOW
  week main 66 102   # 39% of the week gone
  week alt 32 79     # 53% gone
  run --separate-stderr "$ACCT" room
  assert_success
  assert_output "$ALT"
}

@test "room: over pace on both accounts is exit 1" {
  export CLAUDE_ACCT_NOW=$NOW
  week main 70 84
  week alt 60 84
  run --separate-stderr "$ACCT" room
  assert_failure 1
  [[ "$stderr" == *'no account has room'* ]]
}

@test "status and room: a reset more than 6 days out prints its date, not a weekday" {
  # 2026-11-26 (ar-2755): a week that just reset lands on the weekday of today, so "Thu 16:00" read
  # as this Thursday. Exactly 6 days (144h) keeps the weekday.
  export CLAUDE_ACCT_NOW=$NOW TZ=UTC
  rm -rf "${CLAUDE_ACCT_PROC:?}"/*
  week alt 97 100
  week main 20 144
  run "$ACCT" status
  assert_line --regexp "^main +- +20% +[0-9]+% +- +$(date -u -d "@$((NOW + 144 * 3600))" '+%a %H:%M') "
  week main 20 145
  run "$ACCT" status
  assert_line --regexp "^main +- +20% +[0-9]+% +- +$(date -u -d "@$((NOW + 145 * 3600))" '+%m-%d %H:%M') "
  week main 96 145
  week alt 97 145
  run --separate-stderr "$ACCT" room
  assert_failure 1
  [[ "$stderr" == *"lasts to its reset $(date -u -d "@$((NOW + 145 * 3600))" '+%m-%d %H:%M')" ]]
}

@test "room: with none, the line names the closest account, how far past its pace, and when it runs out" {
  # 2026-11-05 12:33: alt 15% used with 9% of its week gone, 1 point past the 5 of slack; bnb (here
  # main) at 96%, inside its reserve. "no account has room" alone read as every account full.
  export CLAUDE_ACCT_NOW=$NOW TZ=UTC
  week main 96 50
  week alt 15 152
  # Running out before the reset at its burn is committed too, so both carry 10 live (1 point an
  # hour) and alt, with 85 left against main's 4, stays the closest.
  session_rates 0.1
  live "" 10
  live "$ALT" 10
  run --separate-stderr "$ACCT" room
  assert_failure 1
  assert_output ''
  assert_equal "$stderr" 'claude-acct: no account has room; alt is the closest, 1 point over its weekly pace (15% used, 9% of its week gone, 5 points of slack), runs out Mon 21:00 at this rate'
  # the same row status prints
  run "$ACCT" status
  assert_line --regexp '^alt +- +15% +9% +Mon 21:00 '
  # the reserve, when that is what refuses the closest one; it lasts to its reset
  # no live sessions from here: a row with no burn lasts to its reset
  rm -rf "${CLAUDE_ACCT_PROC:?}"/*
  week main 96 2
  week alt 97 100
  run --separate-stderr "$ACCT" room
  assert_failure 1
  assert_equal "$stderr" 'claude-acct: no account has room; main is the closest, 96% of its week used, inside the last 10% kept for the human, lasts to its reset Fri 10:00'
}

@test "room: with none, an account refused while within its weekly pace is named too, not only the closest" {
  # 2026-11-10 01:24: the line named bnb, over its pace, and never max4, 15% used with 38% of its week
  # gone, refused because its 13 live sessions at the fleet's 0.072 an hour emptied it before the reset.
  export CLAUDE_ACCT_NOW=$NOW TZ=UTC
  session_rates 0.072
  week main 77 65    # 61% gone, 11 points past the line, no live sessions: the closest
  week alt 15 104    # 38% gone, under its line
  live "$ALT" 13
  run --separate-stderr "$ACCT" room
  assert_failure 1
  assert_equal "$stderr" 'claude-acct: no account has room; main is the closest, 11 points over its weekly pace (77% used, 61% of its week gone, 5 points of slack), lasts to its reset Mon 01:00; alt is within its weekly pace but its 13 working sessions use the rest of its week before the reset, runs out Tue 02:48 at this rate'
  # an account over its pace is not named again: the closest already says what pace refuses
  rm -rf "${CLAUDE_ACCT_PROC:?}"/*
  # its 5h window alone: named, with no week clock, which is not what refuses it
  week alt 15 104
  printf '%s' "$(jq -c '.five_hour = {utilization: 97}' "$XDG_CACHE_HOME/claude-acct/alt.json")" > "$XDG_CACHE_HOME/claude-acct/alt.json"
  run --separate-stderr "$ACCT" room
  assert_failure 1
  assert_equal "$stderr" 'claude-acct: no account has room; main is the closest, 11 points over its weekly pace (77% used, 61% of its week gone, 5 points of slack), lasts to its reset Mon 01:00; alt is within its weekly pace but its 5h window at 97%'
  week alt 80 104
  run --separate-stderr "$ACCT" room
  assert_failure 1
  assert_equal "$stderr" 'claude-acct: no account has room; main is the closest, 11 points over its weekly pace (77% used, 61% of its week gone, 5 points of slack), lasts to its reset Mon 01:00'
}

@test "room: the slack is the edge of the pace line" {
  export CLAUDE_ACCT_NOW=$NOW   # the test conf's 5 of slack (common.bash)
  week main 55 84
  week alt 56 84
  run --separate-stderr "$ACCT" room
  assert_success
  assert_output ''
  week main 56 84
  run --separate-stderr "$ACCT" room
  assert_failure 1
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

@test "room: the reserve holds late in the week, even under pace" {
  export CLAUDE_ACCT_NOW=$NOW
  week main 90 2
  week alt 97 2
  run --separate-stderr "$ACCT" room
  assert_failure 1
  week main 89 2
  run --separate-stderr "$ACCT" room
  assert_success
  assert_output ''
}

@test "room: a nearly spent five hour window refuses when it is reported" {
  export CLAUDE_ACCT_NOW=$NOW
  week main 10 84
  week alt 20 84
  printf '%s' "$(jq -c '.five_hour = {utilization: 97}' "$XDG_CACHE_HOME/claude-acct/main.json")" > "$XDG_CACHE_HOME/claude-acct/main.json"
  run --separate-stderr "$ACCT" room
  assert_success
  assert_output "$ALT"
}

@test "room: a failed read with no room elsewhere is exit 2" {
  export CLAUDE_ACCT_NOW=$NOW
  week main 70 84
  run --separate-stderr "$ACCT" room
  assert_failure 2
}

@test "room: one account unread does not stop a start on the other" {
  export CLAUDE_ACCT_NOW=$NOW
  week main 10 84
  run --separate-stderr "$ACCT" room
  assert_success
  assert_output ''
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

@test "status: the fleet line names an unread account, since its last read and with its sessions" {
  export CLAUDE_ACCT_NOW=$NOW
  session_rates 0.1
  week main 30 84
  week alt 30 84
  touch -d @1790000000 "$XDG_CACHE_HOME/claude-acct/alt.json"   # older than the TTL, and no token: alt is not read
  live "$ALT" 3
  run "$ACCT" status
  assert_success
  assert_line --partial "; alt unread since $(date -d @1790000000 '+%a %H:%M'), its 3 working sessions not in the burn"
  # every account read: the line stays as it was
  week alt 30 84
  run "$ACCT" status
  refute_output --partial 'unread since'
}

@test "cost: each session's dollars over the window, by id; Prometheus unreachable is exit 2" {
  cat > "$SANDBOX/bin/curl" <<'STUB'
#!/usr/bin/env bash
echo "$*" > "$HOME/curl.args"
echo '{"status":"success","data":{"result":[{"metric":{"session_id":"s1"},"value":[0,"12.345"]},{"metric":{},"value":[0,"9"]}]}}'
STUB
  export CC_PROM_URL=http://prom.test
  run "$ACCT" cost
  assert_success
  assert_output '{"s1":12.35}'
  grep -q 'USD_total\[7d\]' "$HOME/curl.args"
  printf '#!/usr/bin/env bash\nexit 22\n' > "$SANDBOX/bin/curl"
  run "$ACCT" cost
  assert_failure 2
}

@test "check: an unknown name is a usage error, not a pass" {
  run "$ACCT" check nonsense
  assert_failure 2
}

@test "back on pace: over pace and burning past the line is never at this burn, and the idle time is the clock catching up" {
  # 2026-11-06: 39 live burned 4.5 points an hour against the 1.4 the three weeks could carry
  export CLAUDE_ACCT_NOW=$NOW
  session_rates 0.1
  week main 30 84   # under pace: on pace now either way
  week alt 80 84    # 30 points over, half the week gone
  live "$ALT" 10    # 1.0 an hour, over the 0.595 the week refills
  run --separate-stderr "$ACCT" status --json
  assert_success
  [ "$(field main .on_pace_idle <<<"$output")" = "$NOW" ]
  [ "$(field main .on_pace_burn <<<"$output")" = "$NOW" ]
  [ "$(field alt .on_pace_burn <<<"$output")" = null ]
  # 25 points past the 5 of slack at 100 a week is 42h
  [ "$(field alt .on_pace_idle <<<"$output")" = "$((NOW + 151200))" ]
  [ "$(field alt '.sustain * 84 | round' <<<"$output")" = 20 ]
}

@test "back on pace: a burn under the line closes the gap, and one that closes after the reset says null" {
  export CLAUDE_ACCT_NOW=$NOW
  session_rates 0.1
  week main 60 84   # 10 points over, 5 past the slack
  week alt 80 84    # 25 past the slack: 84.7h at this burn, past the reset in 84h
  live "" 3
  live "$ALT" 3     # 0.3 an hour: the gap closes at 0.295 an hour
  run --separate-stderr "$ACCT" status --json
  assert_success
  # 5 / (100/168 - 0.3) = 16.935h
  [ "$(field main '.on_pace_burn - '$NOW' | . >= 60960 and . <= 60970' <<<"$output")" = true ]
  [ "$(field alt .on_pace_burn <<<"$output")" = null ]
}

@test "back on pace: is when room drops pace, so inside the slack is on pace now" {
  # 2026-11-09: on_pace compared used with gone and ignored the slack, so ON-PACE read about 16h
  # after the gate would let dispatch start on alt again.
  export CLAUDE_ACCT_NOW=$NOW
  session_rates 0.1
  week main 55 84   # 5 points over: inside the slack
  week alt 56 84    # 6 over: one point past it
  run --separate-stderr "$ACCT" status --json
  assert_success
  [ "$(field main .room.reasons <<<"$output" | jq -c .)" = '[]' ]
  [ "$(field main .on_pace_idle <<<"$output")" = "$NOW" ]
  [ "$(field alt .room.reason <<<"$output")" = pace ]
  # 1 point at 100 a week is 1.68h
  [ "$(field alt .on_pace_idle <<<"$output")" = "$((NOW + 6048))" ]
}

@test "status: the fleet line sums live, burn and what the pool carries, says when it runs into the reserve, and names the first back on pace" {
  export CLAUDE_ACCT_NOW=$NOW
  session_rates 0.1
  week main 80 84
  week alt 80 84
  live "" 10
  live "$ALT" 10
  run "$ACCT" status
  assert_success
  assert_line --partial 'after-reset'
  # 10 points above the reserve on each, both reset in 84h: 20 over 84h is 0.24 an hour, under the
  # 90 a week each gives for good; at 2 an hour the pool is into the reserve in 10h, before the resets
  assert_line --regexp '^fleet: 20 live \(20 working\), burn 2/h vs 0\.2/h sustainable \(8\.4x, carries ~2 Opus, allowance 0% \(override\), no room\), into the reserve [A-Z][a-z]{2} [0-9]{2}:[0-9]{2} before the resets, back on pace: not at this burn; if idle (main|alt) '
}

# --- the room verdict is one field of each usage row -------------------------------------------
# Every surface reads usage_json's `room` object; none re-derives "over pace". Each case below
# failed against the old script, where room.reason did not exist and the pick hint, the PACE column
# and the select in cmd_room each held their own rule.
@test "room object: inside the slack is ok, one point past it is no room by one point" {
  export CLAUDE_ACCT_NOW=$NOW
  week alt 18 141   # 27h of 168 gone = 16.07%, so 21.07 is the edge with 5 of slack
  week main 22 141
  run --separate-stderr "$ACCT" status --json
  assert_success
  [[ "$(field alt .room.ok <<< "$output")" == true ]]
  [[ "$(field alt .room.reason <<< "$output")" == ok ]]
  [[ "$(field main .room.ok <<< "$output")" == false ]]
  [[ "$(field main .room.reason <<< "$output")" == pace ]]
  [[ "$(field main '.room.over_points | ceil' <<< "$output")" == 1 ]]
  [[ "$(field alt '.room.headroom_points | floor' <<< "$output")" == 3 ]]
}

@test "room --json: fleet carries the sessions the pool sustains at pace, the same figure as the status line" {
  export CLAUDE_ACCT_NOW=$NOW
  session_rates 0.1
  week main 80 84
  week alt 80 84
  live "" 10
  live "$ALT" 10
  run --separate-stderr "$ACCT" room --json
  # the status line's "carries ~2": 0.24 an hour over 0.1 a session
  assert_equal "$(jq -c '[.fleet.carries, .fleet.rate]' <<<"$output")" '[2,0.1]'
}

@test "a working session burns by its model: Sonnet and Haiku count less than Opus, so the spend has more spare" {
  # 2026-11-18 (ar-3230): carries counted every working session at one averaged rate, so Sonnet and
  # Haiku sessions held as much of the pace target as Opus ones.
  export CLAUDE_ACCT_NOW=$NOW
  session_rates 0.025
  week main 80 84
  week alt 80 84
  live "" 1                         # no --model: counted as Opus
  live "$ALT" 1 claude-sonnet-5-5   # pace.conf MODEL_WEIGHT_SONNET 0.6
  live "$ALT" 1 haiku               # MODEL_WEIGHT_HAIKU 0.2
  run --separate-stderr "$ACCT" status --json
  [ "$(field main .working_cost <<<"$output")" = 1 ]
  [ "$(field alt .working <<<"$output")" = 2 ]
  [ "$(field alt '.working_cost * 10 | round' <<<"$output")" = 8 ]
  [ "$(field alt '.burn * 1000 | round' <<<"$output")" = 20 ]
  run --separate-stderr "$ACCT" room --json
  # keeps 0.24: (0.24 - 1.8 x 0.025) / 0.025 = 7.8
  assert_equal "$(jq -c '[.fleet.spare, (.fleet.working_cost * 10 | round)]' <<<"$output")" '[7,18]'
  run --separate-stderr "$ACCT" status
  assert_line --regexp '^fleet: 3 live \(3 working, 1\.8 at Opus cost\), .*, room for ~7 more\)'
  # negative control: the same three on Opus leave less spare, (0.24 - 0.075) / 0.025 = 6.6
  find "$CLAUDE_ACCT_PROC" -name cmdline -delete
  run --separate-stderr "$ACCT" room --json
  assert_equal "$(jq -c '[.fleet.spare, .fleet.working_cost]' <<<"$output")" '[6,3]'
  run --separate-stderr "$ACCT" status
  assert_line --regexp '^fleet: 3 live \(3 working\), '
}

@test "spare and the fleet line follow the allowance in force: above 0 it carries more, and the line names its source" {
  # #3308 review: spare had no test above 0, and the fleet line did not say which allowance it used
  export CLAUDE_ACCT_NOW=$NOW
  session_rates 0.025
  week main 80 84
  week alt 80 84
  live "" 1
  live "$ALT" 1 claude-sonnet-5-5
  live "$ALT" 1 haiku
  run --separate-stderr "$ACCT" room --json
  assert_equal "$(jq -c '.fleet.spare' <<<"$output")" 7   # the standing 0 keeps the old figure
  run --separate-stderr "$ACCT" status
  assert_line --regexp '^fleet: .*, allowance 0% \(override\), room for ~7 more\)'
  "$SETTINGS_BIN" set pace.BURN_OVER_PCT 200
  run --separate-stderr "$ACCT" room --json
  # keeps x 3 less the burn, over the rate: the pool carries more sessions at 200%
  assert_equal "$(jq '.fleet | (((.keeps * 3 - .burn) / .rate | floor) == .spare) and .spare > 7' <<<"$output")" true
  local spare; spare=$(jq '.fleet.spare' <<<"$output")
  run --separate-stderr "$ACCT" status
  assert_line --regexp "^fleet: .*, allowance 200% \\(override\\), room for ~$spare more\\)"
  mkdir -p "$SANDBOX/prom" && "$ACCT" textfile "$SANDBOX/prom"
  run cat "$SANDBOX/prom/claude_acct.prom"
  assert_line "claude_fleet_spare_sessions $spare"
  assert_line --regexp '^claude_fleet_allowed_points_per_hour 0\.7[12]'
  # a window names its end; with no override at all the line says the default is in force
  "$SETTINGS_BIN" set pace.BURN_OVER_PCT 300 --until '+2 hours'
  run --separate-stderr "$ACCT" status
  assert_line --regexp '^fleet: .*, allowance 300% to [A-Z][a-z]{2} [0-9]{2}:[0-9]{2}, room for ~[0-9]+ more\)'
  rm -f "$SETTINGS_OVERRIDES"
  run --separate-stderr "$ACCT" status
  assert_line --regexp "^fleet: .*, allowance $(sed -n 's/^BURN_OVER_PCT=//p' "$REPO_ROOT/.config/claude-acct/pace.conf")% \\(default\\), "
}

@test "a corrupt settings override row stops claude-acct and names the file, as a bad pace.conf line does" {
  echo 'pace.BURN_OVER_PCT|lots|0||hand' > "$SETTINGS_OVERRIDES"
  run --separate-stderr "$ACCT" room
  assert_failure 1
  [[ "$stderr" == *"a pace.BURN_OVER_PCT row in $SETTINGS_OVERRIDES is not key|value|from|until|by"* ]] || fail "$stderr"
  # settings end is the way out, and the default is back
  "$SETTINGS_BIN" end pace.BURN_OVER_PCT
  run --separate-stderr "$ACCT" room
  [[ "$stderr" != *"$SETTINGS_OVERRIDES"* ]] || fail "$stderr"
}

@test "room object: the reserve, the capped week and the live sessions each get their own reason" {
  export CLAUDE_ACCT_NOW=$NOW
  session_rates 0.1
  week main 97 2
  week alt 100 2
  run --separate-stderr "$ACCT" room --json
  assert_failure 1
  [[ "$(field main .room.reason <<< "$output")" == reserve ]]
  [[ "$(field main .room.capped <<< "$output")" == false ]]
  [[ "$(field alt .room.reason <<< "$output")" == capped ]]
  [[ "$(field alt .room.capped <<< "$output")" == true ]]
  week main 50 84
  week alt 50 84
  live "" 12
  run --separate-stderr "$ACCT" room --json
  [[ "$(field main .room.reason <<< "$output")" == committed ]]
  [[ "$(field alt .room.reason <<< "$output")" == ok ]]
}

@test "room object: reasons lists every refusal, so a floor can tell pace alone from pace and more" {
  export CLAUDE_ACCT_NOW=$NOW
  session_rates 0.1
  week main 22 141   # 1 point past its line and nothing else
  week alt 22 141
  printf '%s' "$(jq -c '.five_hour = {utilization: 97}' "$XDG_CACHE_HOME/claude-acct/alt.json")" > "$XDG_CACHE_HOME/claude-acct/alt.json"
  run --separate-stderr "$ACCT" room --json
  assert_failure 1
  [[ "$(field main '.room.reasons | join(",")' <<< "$output")" == pace ]]
  [[ "$(field alt '.room.reasons | join(",")' <<< "$output")" == pace,five_hour ]]
  [[ "$(field alt .room.reason <<< "$output")" == pace ]]
  # the textfile carries every reason, so the chip can say what else holds alt
  mkdir -p "$SANDBOX/prom" && "$ACCT" textfile "$SANDBOX/prom"
  grep -q '^claude_account_room_reason{account="alt",kind="claude",reason="pace"} 1$' "$SANDBOX/prom/claude_acct.prom"
  grep -q '^claude_account_room_reason{account="alt",kind="claude",reason="five_hour"} 1$' "$SANDBOX/prom/claude_acct.prom"
  [[ "$(field main .room.why <<< "$output")" == '1 point over its weekly pace (22% used, 16% of its week gone, 5 points of slack)' ]]
  # the refusal sentence is claude-acct's own, in the answer, so no reader rebuilds or parses it
  assert_equal "$(jq -r .pick <<< "$output")" null
  [[ "$(jq -r .why <<< "$output")" == 'no account has room; main is the closest, 1 point over its weekly pace (22% used, 16% of its week gone, 5 points of slack)'* ]]
  assert_equal "$stderr" ''
  # early in the week the reserve is past the line too, and both are named
  week main 97 141
  run --separate-stderr "$ACCT" room --json
  [[ "$(field main '.room.reasons | join(",")' <<< "$output")" == reserve,pace ]]
  [[ "$(field main .room.why <<< "$output")" == '97% of its week used, inside the last 10% kept for the human' ]]
  week main 10 84
  run --separate-stderr "$ACCT" room --json
  assert_success
  [[ "$(field main '.room.reasons | length' <<< "$output")" == 0 ]]
  [[ "$(field main .room.why <<< "$output")" == 'it has room' ]]
}

@test "room object: the old env overrides move nothing; pace.conf is the one source" {
  export CLAUDE_ACCT_NOW=$NOW
  week main 22 141
  week alt 22 141
  CLAUDE_ACCT_PACE_SLACK_PCT=100 CLAUDE_ACCT_RESERVE_PCT=0 run --separate-stderr "$ACCT" room --json
  assert_failure 1
  [[ "$(field main .room.slack <<< "$output")" == 5 ]]
  [[ "$(field main .room.reserve <<< "$output")" == 10 ]]
  run grep -nE 'CLAUDE_ACCT_(PACE_SLACK|RESERVE|BURN_OVER)_PCT:-' "$(tool_file claude-acct)"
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

@test "room object: the machine-mode level scales what the published verdict says, and pick's rank does not" {
  export CLAUDE_ACCT_NOW=$NOW
  week main 20 141   # 1 point under mid's 5 of slack
  week alt 20 141
  run "$ACCT" status --json
  [[ "$(field main .room.slack <<< "$output")" == 5 ]]
  [[ "$(field main .room.ok <<< "$output")" == true ]]
  mkdir -p "$HOME/.agent"
  echo MACHINE_MODE=full > "$HOME/.agent/machine-mode.env"   # full runs mid
  run "$ACCT" status --json
  [[ "$(field main .room.slack <<< "$output")" == 5 ]]
  echo MACHINE_MODE=reserved > "$HOME/.agent/machine-mode.env"   # low: 1 of slack
  run "$ACCT" status --json
  [[ "$(field main .room.slack <<< "$output")" == 1 ]]
  [[ "$(field main .room.ok <<< "$output")" == false ]]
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

@test "no second copy: the pace numbers and the room rule are written once, in pace.conf and the Rust row (usage.rs)" {
  # a literal default beside the conf, or a second pace comparison in the verbs, is a second source
  run grep -nE 'SLACK_PCT:-[0-9]|RESERVE_PCT:-[0-9]|SESSION_RATE:-[0-9]' "$(tool_file claude-acct)"
  assert_failure
  # the pace comparison lives once, in the Rust row; no bash file carries it
  run grep -rnE '\$u > \$g \+ \$slack' "$(dirname "$(tool_file claude-acct)")"
  assert_failure
  [[ "$(grep -cE 'used <= gone \+ slack' "$REPO_ROOT/.local/src/fleet/src/acct/usage.rs")" == 1 ]]
  # the plain used-past-gone flag is gone: it called an account over that dispatch still starts on
  run grep -n 'over_pace' "$(tool_file claude-acct)"
  assert_failure
  [[ "$(grep -c 'RESERVE_PCT=' "$REPO_ROOT/.config/claude-acct/pace.conf")" == 1 ]]
}

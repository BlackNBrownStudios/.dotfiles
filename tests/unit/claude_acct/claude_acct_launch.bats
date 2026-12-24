#!/usr/bin/env bats
# claude-acct launch (the binary's own verbs, the fleet crate's src/acct/): pick starts each session on the account with the most room left, and link, run, scope, tokens and plans-store.
# claude-acct reads no network: usage is seeded as cache files and curl is stubbed. The setup and stubs every claude_acct_*.bats loads are in claude_acct/common.bash.
# shard-seconds: 79 (measured, PR run 47917843970; tests/shard.sh reads it until main's table lists this file)

bats_require_minimum_version 1.5.0

load 'common'

@test "the account whose fuller window is lower wins when resets are unknown" {
  usage main 10 80   # weekly nearly spent
  usage alt 50 50
  run "$ACCT" pick
  assert_success
  assert_line "$ALT"
  assert_output --partial 'claude-acct: alt (5h 50%, 7d 50%)'
}

@test "the default account wins and prints an empty dir" {
  usage main 20 10
  usage alt 60 30
  run --separate-stderr "$ACCT" pick
  assert_success
  assert_output ''
  [[ "$stderr" == *'claude-acct: main'* ]]
}

@test "every account spent: the Lazer reserve is named, the pick stays on the subscription" {
  usage main 100 40
  usage alt 20 100
  run --separate-stderr "$ACCT" pick
  assert_success
  [[ "$stderr" == *'cl --lazer runs Sonnet on the Lazer reserve'* ]]
  [[ "$output" != *lazer* ]]
}

@test "an account with room left: no Lazer hint" {
  usage main 100 40
  usage alt 20 99
  run --separate-stderr "$ACCT" pick
  assert_success
  [[ "$stderr" != *lazer* ]]
}

@test "a sooner reset beats a lower percent used" {
  export CLAUDE_ACCT_NOW=1800000000
  usage main 10 70 "$(date -u -d @$((1800000000 + 6 * 86400)) +%Y-%m-%dT%H:%M:%S+00:00)"
  usage alt 10 75 "$(date -u -d @$((1800000000 + 2 * 3600)) +%Y-%m-%dT%H:%M:%S+00:00)"
  run "$ACCT" pick
  assert_line "$ALT"
}

@test "an account with its five hour window nearly full loses to one that can run now" {
  export CLAUDE_ACCT_NOW=1800000000
  r1=$(date -u -d @$((1800000000 + 2 * 3600)) +%Y-%m-%dT%H:%M:%S+00:00)
  r2=$(date -u -d @$((1800000000 + 6 * 86400)) +%Y-%m-%dT%H:%M:%S+00:00)
  usage main 97 75 "$r1"
  usage alt 10 70 "$r2"
  run "$ACCT" pick
  assert_line "$ALT"
  usage main 89 75 "$r1"
  run --separate-stderr "$ACCT" pick
  assert_output ''
}

@test "a null five_hour window still scores on the weekly one" {
  printf '{"five_hour":null,"seven_day":{"utilization":65.0}}\n' > "$XDG_CACHE_HOME/claude-acct/main.json"
  printf '{"five_hour":null,"seven_day":{"utilization":32.0}}\n' > "$XDG_CACHE_HOME/claude-acct/alt.json"
  { env SHELLOPTS=xtrace "$ACCT" accounts-json 2>&1 >/dev/null | rg -a '[+] json=|[+] rc=|store usage|[+] state=' | cut -c1-330 | sed 's/^/DEBUGP76 /' >&3; "$ACCT" --version >&3 2>&1; type -a bash >&3; bash --version | awk 'NR<=1' >&3; jq --version >&3; } || true
  run "$ACCT" pick
  assert_success
  assert_line "$ALT"
  assert_output --partial 'claude-acct: alt (5h -, 7d 32%)'
}

@test "usage read: the setup token's rate-limit headers give the week and the 5h window" {
  rbw_stub
  vault_put claude-oauth-main "$TOK_MAIN"
  ratelimit_curl 'anthropic-ratelimit-unified-7d-utilization: 0.65' 'anthropic-ratelimit-unified-7d-reset: 1795208400' \
    'anthropic-ratelimit-unified-5h-utilization: 0.2' 'anthropic-ratelimit-unified-5h-reset: 1795100000' \
    'anthropic-ratelimit-unified-status: allowed'
  run --separate-stderr "$ACCT" status --json
  assert_success
  [ "$(jq -r '.[] | select(.name == "main") | "\(.state) \(.week_used) \(.five_hour) \(.resets) \(.five_hour_resets)"' <<< "$output")" = "ok 65 20 1795208400 1795100000" ]
  # the token goes in on stdin, never on the argument list
  grep -qF "$TOK_MAIN" "$SANDBOX/curl.stdin"
  ! grep -qF "$TOK_MAIN" "$SANDBOX/curl.argv"
  grep -qF 'v1/messages' "$SANDBOX/curl.argv"
  grep -qF '"model":"claude-probe-test"' "$SANDBOX/curl.argv"
}

@test "usage read: a harnesses.json that names no models.claude.haiku makes no call and says so (negative control)" {
  rbw_stub
  vault_put claude-oauth-main "$TOK_MAIN"
  ratelimit_curl 'anthropic-ratelimit-unified-7d-utilization: 0.65' 'anthropic-ratelimit-unified-7d-reset: 1795208400'
  echo '{"harnesses":{}}' > "$CLAUDE_ACCT_HARNESSES"
  run --separate-stderr "$ACCT" status
  assert_line --regexp '^main .*fetch failed'
  [[ "$stderr" == *"$CLAUDE_ACCT_HARNESSES names no models.claude.haiku for the probe"* ]]
  ! grep -qF 'v1/messages' "$SANDBOX/curl.argv" 2>/dev/null
}

@test "usage read: a week header alone is a fresh answer, with no 5h window, its fraction read to the point" {
  rbw_stub
  vault_put claude-oauth-main "$TOK_MAIN"
  ratelimit_curl 'anthropic-ratelimit-unified-7d-utilization: 0.29' 'anthropic-ratelimit-unified-7d-reset: 1795208400'
  run "$ACCT" status
  assert_success
  assert_line --regexp '^main +- +29%'
  refute_line --regexp '^main .*fetch failed'
}

@test "usage read: an answer with no week header (a refused call) is a failed fetch" {
  rbw_stub
  vault_put claude-oauth-main "$TOK_MAIN"
  ratelimit_curl 'content-type: application/json'
  run --separate-stderr "$ACCT" status
  assert_line --regexp '^main .*fetch failed'
  [[ ! -e "$XDG_CACHE_HOME/claude-acct/main.json" ]]
  # it says what answered, so a refused probe does not read as a dead network
  [[ "$stderr" == *"main usage read failed: HTTP/2 200"* ]]
}

@test "usage read: a locked vault with no pushed copy is a failed fetch that names the fix, with no call" {
  rbw_stub
  vault_put claude-oauth-main "$TOK_MAIN"
  touch "$SANDBOX/vault/locked"
  run --separate-stderr "$ACCT" status
  assert_line --regexp '^main .*fetch failed'
  [[ "$stderr" == *'rbw is locked and this machine has no pushed copy, so main starts with no setup token: rbw unlock, or claude-acct token push here'* ]]
}

@test "usage read: a call refused at the limit still reads its windows, and is capped" {
  rbw_stub
  vault_put claude-oauth-main "$TOK_MAIN"
  ratelimit_curl 'anthropic-ratelimit-unified-7d-utilization: 1.0' 'anthropic-ratelimit-unified-7d-reset: 1795208400' \
    'anthropic-ratelimit-unified-status: rejected'
  run --separate-stderr "$ACCT" status --json
  [ "$(jq -r '.[] | select(.name == "main") | "\(.state) \(.week_used) \(.reached) \(.room.reason)"' <<< "$output")" = "ok 100 true capped" ]
}

@test "a tie goes to the first account in the file" {
  usage main 40 40
  usage alt 40 40
  run --separate-stderr "$ACCT" pick
  assert_output ''
}

@test "an account whose usage cannot be read is never picked, and reads unread" {
  usage main 40 70
  # negative control: alt read at less use wins
  usage alt 10 10
  run --separate-stderr "$ACCT" pick
  assert_output "$ALT"
  # alt with no setup token and no cached answer is not read, so it is never the pick
  rm -f "$XDG_CACHE_HOME/claude-acct/alt.json"
  run --separate-stderr "$ACCT" pick
  assert_success
  assert_output ''
  run "$ACCT" status --json
  [[ "$(jq -r '.[] | select(.name == "alt") | .state' <<< "$output")" == unread ]]
}

@test "an account that never logged in is skipped, not picked" {
  usage main 90 90
  run --separate-stderr "$ACCT" pick
  assert_output ''
}

@test "no usage data at all falls back to the default account" {
  run --separate-stderr "$ACCT" pick
  assert_success
  assert_output ''
  [[ "$stderr" == *'no usage data'* ]]
}

@test "link shares the main setup and parks what was already there" {
  mkdir -p "$HOME/.claude/skills" "$HOME/.claude/projects" "$ALT/projects/old"
  echo '{}' > "$HOME/.claude/settings.json"
  run "$ACCT" link
  assert_success
  [[ "$(readlink "$ALT/skills")" == "$HOME/.claude/skills" ]]
  [[ "$(readlink "$ALT/settings.json")" == "$HOME/.claude/settings.json" ]]
  [[ "$(readlink "$ALT/projects")" == "$HOME/.claude/projects" ]]
  [[ -d "$ALT/.pre-share-$(date +%F)/projects/old" ]]
  # entries missing from main are not linked, and a second run is a no-op
  [[ ! -e "$ALT/agents" ]]
  run "$ACCT" link
  assert_output ''
}

@test "link points at the real file, one hop, so a settings write cannot replace the stow link" {
  # Claude Code follows one symlink before it renames a temp file over the target,
  # so a two-hop chain turns the middle (stow) link into a plain copy.
  mkdir -p "$HOME/.dotfiles/.claude"
  echo '{}' > "$HOME/.dotfiles/.claude/settings.json"
  ln -s ../.dotfiles/.claude/settings.json "$HOME/.claude/settings.json"
  ln -s "$HOME/.claude/settings.json" "$ALT/settings.json"   # the old two-hop link
  run "$ACCT" link
  assert_success
  [[ "$(readlink "$ALT/settings.json")" == "$(readlink -f "$HOME/.dotfiles/.claude/settings.json")" ]]
  # an old link is replaced in place, never parked
  [[ ! -e "$ALT/.pre-share-$(date +%F)" ]]
  run "$ACCT" link
  assert_output ''
}

@test "link parks an account's link to somewhere else, never overwrites it" {
  mkdir -p "$HOME/.claude/sessions" "$SANDBOX/elsewhere"
  echo alt > "$SANDBOX/elsewhere/200.json"
  ln -s "$SANDBOX/elsewhere" "$ALT/sessions"
  run "$ACCT" link
  assert_success
  [[ "$(readlink "$ALT/sessions")" == "$(readlink -f "$HOME/.claude/sessions")" ]]
  [[ "$(readlink "$ALT/.pre-share-$(date +%F)/sessions")" == "$SANDBOX/elsewhere" ]]
}

@test "link merges an account's live sessions into the shared registry" {
  mkdir -p "$HOME/.claude/sessions" "$ALT/sessions"
  echo main > "$HOME/.claude/sessions/100.json"
  echo alt > "$ALT/sessions/200.json"
  echo key > "$ALT/sessions/200.abc.key"
  echo clash > "$ALT/sessions/100.json"
  run "$ACCT" link
  assert_success
  [[ "$(readlink "$ALT/sessions")" == "$HOME/.claude/sessions" ]]
  [[ "$(cat "$HOME/.claude/sessions/200.json")" == alt ]]
  [[ -f "$HOME/.claude/sessions/200.abc.key" ]]
  # a clash keeps main's file and parks the account's copy, never overwrites
  [[ "$(cat "$HOME/.claude/sessions/100.json")" == main ]]
  [[ "$(cat "$ALT/.pre-share-$(date +%F)/sessions/100.json")" == clash ]]
}

@test "link marks first-run done in every account and touches no other key" {
  # A worker's account dirs start empty; without the flag Claude opens on its theme picker
  # and a session nobody watches sits there (27 on razer-laptop, 2026-11-18).
  printf '{"oauthAccount":{"emailAddress":"a@b"},"projects":{"/x":{"hasTrustDialogAccepted":true}},"numStartups":3}\n' > "$HOME/.claude.json"
  printf '{"oauthAccount":{"emailAddress":"c@d"},"hasCompletedOnboarding":false}\n' > "$ALT/.claude.json"
  local before_main before_alt
  before_main=$(jq -S . "$HOME/.claude.json")
  before_alt=$(jq -S 'del(.hasCompletedOnboarding)' "$ALT/.claude.json")
  run "$ACCT" link
  assert_success
  [[ "$(jq '.hasCompletedOnboarding' "$HOME/.claude.json")" == true ]]
  [[ "$(jq '.hasCompletedOnboarding' "$ALT/.claude.json")" == true ]]
  [[ "$(jq -S 'del(.hasCompletedOnboarding)' "$HOME/.claude.json")" == "$before_main" ]]
  [[ "$(jq -S 'del(.hasCompletedOnboarding)' "$ALT/.claude.json")" == "$before_alt" ]]
  # a rerun writes nothing
  local stamp; stamp=$(stat -c %Y.%i "$ALT/.claude.json")
  run "$ACCT" link
  assert_output ''
  [[ "$(stat -c %Y.%i "$ALT/.claude.json")" == "$stamp" ]]
}

@test "link gives an account with no config yet one that has first-run done, and leaves a broken one alone" {
  printf 'not json' > "$HOME/.claude.json"
  run "$ACCT" link
  assert_success
  [[ "$(jq -c . "$ALT/.claude.json")" == '{"hasCompletedOnboarding":true}' ]]
  [[ "$(cat "$HOME/.claude.json")" == 'not json' ]]
  assert_output --partial 'first-run left as is'
}

@test "link marks first-run done through a symlinked config and in an empty one" {
  printf '{"numStartups":1}\n' > "$SANDBOX/real.json"
  ln -s "$SANDBOX/real.json" "$HOME/.claude.json"
  : > "$ALT/.claude.json"
  run "$ACCT" link
  assert_success
  [[ -L "$HOME/.claude.json" ]]
  [[ "$(jq -c . "$SANDBOX/real.json")" == '{"numStartups":1,"hasCompletedOnboarding":true}' ]]
  [[ "$(jq -c . "$ALT/.claude.json")" == '{"hasCompletedOnboarding":true}' ]]
}

@test "pick warns when its account is over pace, and still picks it" {
  export CLAUDE_ACCT_NOW=$NOW
  week main 70 84
  week alt 80 84
  run --separate-stderr "$ACCT" pick
  assert_success
  assert_output ''
  [[ "$stderr" == *'main would be refused an automatic start, 15 points over its weekly pace'* ]] || fail "$stderr"
}

@test "pick <name> prints that account's dir whatever the usage, and refuses an unknown one" {
  usage main 10 10
  usage alt 90 90
  run --separate-stderr "$ACCT" pick alt
  assert_success
  assert_output "$ALT"
  run --separate-stderr "$ACCT" pick main
  assert_success
  assert_output ''
  run --separate-stderr "$ACCT" pick nope
  assert_failure
  [[ "$stderr" == *"no account 'nope'"*"have: main alt"* ]]
}

# run: the one launcher for a human start (cl, sessions resume, the fzf picker, the hub).
seen_claude() {
  printf '#!/usr/bin/env bash\nprintf "%%s|%%s\\n" "${CLAUDE_CONFIG_DIR:-<main>}" "$*"\n' > "$SANDBOX/bin/claude"
}

@test "run execs claude on the picked account with its arguments" {
  seen_claude
  usage main 10 80
  usage alt 50 50
  CLAUDE_CONFIG_DIR="$HOME/.claude-spent" run --separate-stderr "$ACCT" run -r sid-1
  assert_success
  assert_output "$ALT|-r sid-1"
}

@test "run on main drops an inherited alt account; --acct forces one" {
  seen_claude
  usage main 20 10
  usage alt 60 30
  CLAUDE_CONFIG_DIR="$ALT" run --separate-stderr "$ACCT" run --dangerously-skip-permissions
  assert_output "<main>|--dangerously-skip-permissions"
  run --separate-stderr "$ACCT" run --acct alt -c
  assert_output "$ALT|-c"
  run --separate-stderr "$ACCT" run --acct nope
  assert_failure
}

# scope: claude in its own systemd user scope, named for its project and queue item. busctl is
# stubbed to log its arguments to $BUS_LOG (exit $SCOPE_BUS_RC), so no real scope starts; claude prints
# its pid, which is the pid the scope was asked to take. bus_out appends the log to the run's output.
scope_env() {
  [[ "$(uname -s)" == Linux ]] || skip "systemd scopes are Linux only"
  mkdir -p "$XDG_RUNTIME_DIR/systemd" "$SANDBOX/repo/unity-core-playground"
  rm -f "$XDG_RUNTIME_DIR/systemd/private"
  export BUS_LOG="$SANDBOX/bus.log"; : > "$BUS_LOG"
  unix_sock "$XDG_RUNTIME_DIR/systemd/private"
  cat > "$SANDBOX/bin/busctl" <<'STUB'
#!/bin/sh
for a; do echo "bus: $a"; done >> "$BUS_LOG"
exit "${SCOPE_BUS_RC:-0}"
STUB
  cat > "$SANDBOX/bin/systemd-escape" <<'STUB'
#!/bin/sh
printf '%s\n' "$2" | sed 's/-/\\x2d/g'
STUB
  cat > "$SANDBOX/bin/claude" <<'STUB'
#!/bin/sh
echo "claude $*"
echo "pid $$"
echo "core $(ulimit -S -c)"
STUB
  chmod +x "$SANDBOX/bin/busctl" "$SANDBOX/bin/systemd-escape" "$SANDBOX/bin/claude"
}

bus_out() { output+=$'\n'"$(cat "$BUS_LOG")"; mapfile -t lines <<<"$output"; }

# scoped_pid -> the pid the stubbed busctl was asked to move, after "PIDs au 1".
scoped_pid() { awk '/^bus: PIDs$/ { n = NR + 3 } NR == n { print $2 }' <<<"$output"; }

@test "scope: a session moves into agent-<project>-<item>-<pid>.scope, each part escaped, then runs claude as that pid" {
  scope_env
  cd "$SANDBOX/repo/unity-core-playground"
  AGENT_QUEUE_ITEM=ar-4859 TMUX='' run --separate-stderr "$ACCT" scope claude -c
  assert_success
  bus_out
  assert_line --regexp '^bus: agent-unity\\x2dcore\\x2dplayground-ar\\x2d4859-[0-9]+\.scope$'
  assert_line 'bus: agent session for unity-core-playground item ar-4859'
  assert_line 'bus: StartTransientUnit'
  assert_line 'bus: inactive-or-failed'
  assert_line 'claude -c'
  local pid
  pid=$(scoped_pid)
  [ -n "$pid" ]
  assert_line "pid $pid"
  assert_line --regexp "^bus: agent-.*-$pid\.scope\$"
}

# ar-9978: an agent session's crash repro (13 bash aborts on hp-victus) paged NodeCoreDumpStorm,
# which counts core files; the human's own terminal keeps the limit it had.
@test "scope: an agent session runs with a soft core limit of 0, a hand start outside tmux keeps its own" {
  scope_env
  [ "$(ulimit -H -c)" = unlimited ] || skip "a capped hard core limit leaves no unlimited soft one to keep"
  cd "$SANDBOX/repo/unity-core-playground"
  AGENT_QUEUE_ITEM=ar-9978 TMUX='' run --separate-stderr bash -c 'ulimit -S -c unlimited; exec "$1" scope claude' _ "$ACCT"
  assert_success
  assert_line 'core 0'
  rm "$XDG_RUNTIME_DIR/systemd/private"
  AGENT_QUEUE_ITEM=ar-9978 TMUX='' run --separate-stderr bash -c 'ulimit -S -c unlimited; exec "$1" scope claude' _ "$ACCT"
  assert_success
  assert_line 'core 0'
  run --separate-stderr env -u AGENT_QUEUE_ITEM TMUX= bash -c 'ulimit -S -c unlimited; exec "$1" scope claude' _ "$ACCT"
  assert_success
  assert_line 'core unlimited'
}

@test "scope: a hand start in a tmux pane has an empty item and reads as the pane's own scope" {
  scope_env
  cd "$SANDBOX/repo/unity-core-playground"
  # The pane's pid is the ancestor the server started: bash -c execs claude-acct, so it is its own.
  run --separate-stderr env -u AGENT_QUEUE_ITEM bash -c 'TMUX="/tmp/s,$PPID,0" exec "$1" scope claude' _ "$ACCT"
  assert_success
  bus_out
  assert_line --regexp '^bus: agent-unity\\x2dcore\\x2dplayground--[0-9]+\.scope$'
  assert_line --regexp '^bus: tmux child pane [0-9]+ runs agent session for unity-core-playground launched by process [0-9]+$'
  local pane
  pane=$(sed -n 's/^bus: tmux child pane \([0-9]*\) .*/\1/p' <<<"$output")
  [ -n "$pane" ] && [ "$pane" = "$(scoped_pid)" ]
}

@test "scope: a hand start outside tmux stays in its terminal's scope, the human's" {
  scope_env
  run --separate-stderr env -u AGENT_QUEUE_ITEM TMUX= "$ACCT" scope claude -c
  assert_success
  [ ! -s "$BUS_LOG" ]
  assert_line 'claude -c'
  [ -z "$stderr" ]
}

@test "scope: with no user manager, or one that refuses the scope, claude still runs, unscoped, and says why" {
  scope_env
  rm "$XDG_RUNTIME_DIR/systemd/private"
  AGENT_QUEUE_ITEM=x run --separate-stderr "$ACCT" scope claude -c
  assert_success
  [ ! -s "$BUS_LOG" ]
  assert_line 'claude -c'
  [[ "$stderr" == *'no systemd user manager here, so this session runs in no agent scope'* ]]
  scope_env
  AGENT_QUEUE_ITEM=x SCOPE_BUS_RC=1 run --separate-stderr "$ACCT" scope claude -c
  assert_success
  assert_line 'claude -c'
  [[ "$stderr" == *'did not start agent-'*', so this session runs in no agent scope'* ]]
}

@test "run starts claude through scope" {
  scope_env
  usage main 10 80
  usage alt 50 50
  AGENT_QUEUE_ITEM=x run --separate-stderr "$ACCT" run -r sid-1
  assert_success
  bus_out
  assert_line --regexp '^bus: agent-'
  assert_line 'claude -r sid-1'
}

@test "there is no /login sign-in: auth, wake, check auth and check expiry are gone, and no code reads a credentials file" {
  run "$ACCT" auth
  assert_failure
  assert_output --partial "unknown verb 'auth'"
  run "$ACCT" wake
  assert_output --partial "unknown verb 'wake'"
  run "$ACCT" check auth
  assert_failure 2
  run "$ACCT" check expiry
  assert_failure 2
  f=$(acct_rust); [ -s "$f" ]
  grep -vE '^[[:space:]]*//' "$f" > "$f.code"
  run grep -nF credentials.json "$f.code"
  assert_failure
}

@test "token: prints the account's token, by name or by dir, and main for an empty arg" {
  rbw_stub
  vault_put claude-oauth-main "$TOK_MAIN"
  vault_put claude-oauth-alt "$TOK_ALT"
  run "$ACCT" token alt
  assert_output "$TOK_ALT"
  run "$ACCT" token "$ALT"
  assert_output "$TOK_ALT"
  run "$ACCT" token ''
  assert_output "$TOK_MAIN"
}

@test "token: an account with no entry gets nothing and exit 1, silently" {
  rbw_stub
  vault_put claude-oauth-main "$TOK_MAIN"
  run --separate-stderr "$ACCT" token alt
  assert_failure 1
  assert_output ''
  [[ -z "$stderr" ]]
}

@test "token: a locked vault says so on stderr and prints no token" {
  rbw_stub
  vault_put claude-oauth-alt "$TOK_ALT"
  touch "$SANDBOX/vault/locked"
  run --separate-stderr "$ACCT" token alt
  assert_failure 1
  assert_output ''
  [[ "$stderr" == *'rbw is locked and this machine has no pushed copy, so alt starts with no setup token: rbw unlock, or claude-acct token push here'* ]]
  [[ "$stderr" != *login* ]]
}

@test "token: a machine whose rbw is locked or absent reads the pushed copy" {
  rbw_stub
  mkdir -p "$SANDBOX/vault" "$XDG_CONFIG_HOME/claude-acct/tokens"
  touch "$SANDBOX/vault/locked"
  printf '%s' "$TOK_ALT" > "$XDG_CONFIG_HOME/claude-acct/tokens/alt"
  run --separate-stderr "$ACCT" token alt
  assert_success
  assert_output "$TOK_ALT"
  run --separate-stderr "$ACCT" token main
  assert_failure 1
  [[ "$stderr" == *"rbw is locked"* ]]   # no copy for main: it says why, as before
}

@test "token push: each token goes to the host on ssh stdin, never in an argument, and is read back" {
  rbw_stub
  vault_put claude-oauth-main "$TOK_MAIN"
  vault_put claude-oauth-alt "$TOK_ALT"
  # the stub runs the remote command locally, with HOME as the host's home
  mkdir -p "$SANDBOX/far/.local/bin" "$SANDBOX/farbin"
  printf "#!/bin/sh\nexit 1\n" > "$SANDBOX/farbin/rbw"; chmod +x "$SANDBOX/farbin/rbw"   # the host has no unlocked rbw
  ln -s "$ACCT" "$SANDBOX/far/.local/bin/claude-acct"
  cat > "$SANDBOX/bin/ssh" <<STUB
#!/usr/bin/env bash
echo "\$*" >> "$SANDBOX/ssh.argv"
while [[ "\$1" == -* ]]; do [[ "\$1" == -o ]] && shift; shift; done
shift
HOME="$SANDBOX/far" XDG_CONFIG_HOME= CLAUDE_ACCT_CONFIG="$CLAUDE_ACCT_CONFIG" PATH="$SANDBOX/farbin:/usr/bin:/bin" bash -c "\$*" 2>>"$SANDBOX/ssh.err"
STUB
  chmod +x "$SANDBOX/bin/ssh"
  run "$ACCT" token push far
  assert_success
  assert_output 'far: main alt read back'
  [[ "$(cat "$SANDBOX/far/.config/claude-acct/tokens/alt")" == "$TOK_ALT" ]]
  [[ "$(stat -c %a "$SANDBOX/far/.config/claude-acct/tokens/alt")" == 600 ]]
  run grep -c -e "$TOK_MAIN" -e "$TOK_ALT" "$SANDBOX/ssh.argv"
  assert_output 0
}

@test "token push: localhost writes the copy here with no ssh, so no host key is needed" {
  rbw_stub
  vault_put claude-oauth-main "$TOK_MAIN"
  vault_put claude-oauth-alt "$TOK_ALT"
  mkdir -p "$HOME/.local/bin"
  ln -s "$ACCT" "$HOME/.local/bin/claude-acct"
  printf '#!/usr/bin/env bash\necho "$*" >> "%s/ssh.argv"; exit 255\n' "$SANDBOX" > "$SANDBOX/bin/ssh"; chmod +x "$SANDBOX/bin/ssh"
  run "$ACCT" token push localhost
  assert_success
  assert_output 'localhost: main alt read back'
  local d="${XDG_CONFIG_HOME:-$HOME/.config}/claude-acct/tokens"
  [[ "$(cat "$d/alt")" == "$TOK_ALT" ]]
  [[ "$(stat -c %a "$d/alt")" == 600 ]]
  [[ ! -e "$SANDBOX/ssh.argv" ]]   # negative control: the failing ssh stub was never called
}

@test "token push: refuses with rbw locked here, and names an account the host cannot read" {
  rbw_stub
  vault_put claude-oauth-alt "$TOK_ALT"
  touch "$SANDBOX/vault/locked"
  run "$ACCT" token push far
  assert_failure 2
  rm "$SANDBOX/vault/locked"
  printf '#!/usr/bin/env bash\ncat >/dev/null; exit 255\n' > "$SANDBOX/bin/ssh"; chmod +x "$SANDBOX/bin/ssh"
  run --separate-stderr "$ACCT" token push far
  assert_failure 1
  [[ "$stderr" == *'far: alt failed'* ]]
  [[ "$stderr" == *'main has no token in rbw'* ]]   # an account left out fails the push too
  run --separate-stderr "$ACCT" token push -oProxyCommand=x
  assert_failure 1
  [[ "$stderr" == *'is not a host'* ]]
}

@test "token-prefix: a command substitution for an account that has a token, never the token" {
  rbw_stub
  vault_put claude-oauth-alt "$TOK_ALT"
  run "$ACCT" token-prefix "$ALT"
  assert_success
  assert_output --partial 'CLAUDE_CODE_OAUTH_TOKEN="$(claude-acct token '
  refute_output --partial "$TOK_ALT"
  run "$ACCT" token-prefix ''
  assert_output ''
}

@test "run: the chosen account's token is exported, and a token inherited from a parent is dropped" {
  rbw_stub
  vault_put claude-oauth-alt "$TOK_ALT"
  usage main 90 90
  usage alt 10 10
  printf '#!/usr/bin/env bash\necho "tok=${CLAUDE_CODE_OAUTH_TOKEN:-none} dir=${CLAUDE_CONFIG_DIR:-main}"\n' > "$SANDBOX/bin/claude"
  CLAUDE_CODE_OAUTH_TOKEN=sk-ant-oat01-parent run "$ACCT" run
  assert_output --partial "tok=$TOK_ALT dir=$ALT"
  # main has no token: the parent's must not carry over
  CLAUDE_CODE_OAUTH_TOKEN=sk-ant-oat01-parent run "$ACCT" run --acct main
  assert_output --partial 'tok=none dir=main'
}

@test "check tokens: good, no token (its only sign-in), inside the warn window, expired, and unread when rbw is locked" {
  rbw_stub
  export TOKEN_EXPIRY_NOW=$(date -d 2026-11-17 +%s)
  vault_put claude-oauth-main "$TOK_MAIN" 'expires: 2027-11-17'
  vault_put claude-oauth-alt "$TOK_ALT" 'expires: 2027-11-17'
  run "$ACCT" check tokens
  assert_success
  assert_output '2 tokens good'
  rm "$SANDBOX/vault/claude-oauth-alt"
  run "$ACCT" check tokens
  assert_failure 1
  assert_output 'no token: claude-oauth-alt (claude-acct setup-token --renew alt)'
  vault_put claude-oauth-alt "$TOK_ALT" 'expires: 2026-12-01'
  run "$ACCT" check tokens
  assert_failure 1
  assert_output 'token: claude-oauth-alt expires 2026-12-01, in 14d: claude-acct setup-token --renew alt'
  vault_put claude-oauth-alt "$TOK_ALT" 'expires: 2026-11-01'
  run "$ACCT" check tokens
  assert_failure 1
  assert_output 'token: claude-oauth-alt expired 2026-11-01: claude-acct setup-token --renew alt'
  # negative control: an account whose entry lost its expires note still trips, it is not read as good
  vault_put claude-oauth-alt "$TOK_ALT" 'minted: 2026-11-01'
  run "$ACCT" check tokens
  assert_failure 1
  assert_output --partial 'claude-oauth-alt carries no expires date'
  touch "$SANDBOX/vault/locked"
  run "$ACCT" check tokens
  assert_failure 2
  assert_output --regexp '^unreadable: rbw is missing or locked'
}

# A claude stub for setup-token: `setup-token` prints a token, `-p` answers ok. TOKEN_OUT empty
# prints none, so the paste path runs.
setup_stubs() {
  rbw_stub
  cat > "$SANDBOX/bin/claude" <<'STUB'
#!/usr/bin/env bash
case "$1" in
  setup-token) [[ -n "${TOKEN_OUT:-}" ]] && printf 'Your token:\n\033[1m%s\033[0m\nStore it safely\n' "$TOKEN_OUT" ;;
  -p) echo "ok"; echo "$CLAUDE_CODE_OAUTH_TOKEN" > "$SANDBOX/probe.token" ;;
  *) echo "2.1.0 (Claude Code)" ;;
esac
STUB
  chmod +x "$SANDBOX/bin/claude"
  printf '#!/usr/bin/env bash\nprintf 403\n' > "$SANDBOX/bin/curl"; chmod +x "$SANDBOX/bin/curl"
  printf '{"oauthAccount":{"emailAddress":"alt@example.com"}}\n' > "$ALT/.claude.json"
  unset ANTHROPIC_API_KEY ANTHROPIC_AUTH_TOKEN
}

@test "setup-token: names the email, verifies the token, stores it with its expiry, argv never carries it" {
  command -v script >/dev/null || skip "no script(1)"
  setup_stubs
  TOKEN_OUT=$TOK_ALT run "$ACCT" setup-token alt < /dev/null
  assert_success
  assert_output --partial 'sign in as alt@example.com'
  assert_output --partial 'verified'
  assert_output --partial 'usage endpoint: rejected (HTTP 403)'
  assert_output --partial 'stored: rbw claude-oauth-alt'
  [[ "$(head -1 "$SANDBOX/vault/claude-oauth-alt")" == "$TOK_ALT" ]]
  grep -q '^email: alt@example.com' "$SANDBOX/vault/claude-oauth-alt"
  grep -q "^expires: $(date -d '+365 days' +%F)" "$SANDBOX/vault/claude-oauth-alt"
  [[ "$(cat "$SANDBOX/probe.token")" == "$TOK_ALT" ]]
  ! grep -q "$TOK_ALT" "$SANDBOX/vault/argv.log"
  # nothing of the token is left in the scratch dir
  ! grep -rq "$TOK_ALT" "$TMPDIR" 2>/dev/null
}

@test "setup-token: a screen with no token falls back to a hidden paste" {
  setup_stubs
  run "$ACCT" setup-token alt <<< "$TOK_ALT"
  assert_success
  assert_output --partial 'stored: rbw claude-oauth-alt'
  [[ "$(head -1 "$SANDBOX/vault/claude-oauth-alt")" == "$TOK_ALT" ]]
}

@test "setup-token: an account that has a token is skipped, --renew replaces it" {
  setup_stubs
  vault_put claude-oauth-alt "$TOK_ALT" 'expires: 2027-01-01'
  run "$ACCT" setup-token alt < /dev/null
  assert_success
  assert_output --partial 'already has a token'
  run "$ACCT" setup-token --renew alt <<< "sk-ant-oat01-newnewnewnewnewnewnewnewnewnewnewnewnewnewnewnewnewnewnewnewnewnewnewnewnewnewnewnewnewnewnewne"
  assert_success
  [[ "$(head -1 "$SANDBOX/vault/claude-oauth-alt")" == sk-ant-oat01-newnewnewnewnewnewnewnewnewnewnewnewnewnewnewnewnewnewnewnewnewnewnewnewnewnewnewnewnewnewnewne ]]
}

@test "setup-token: an API key in the environment stops it before any call" {
  setup_stubs
  ANTHROPIC_API_KEY=sk-ant-api03-x run "$ACCT" setup-token alt <<< "$TOK_ALT"
  assert_failure
  assert_output --partial 'would not bill the subscription'
  [[ ! -e "$SANDBOX/vault/claude-oauth-alt" ]]
  [[ ! -e "$SANDBOX/probe.token" ]]
}

@test "setup-token: a token that runs no call is not stored" {
  setup_stubs
  printf '#!/usr/bin/env bash\ncase "$1" in -p) exit 1 ;; *) exit 0 ;; esac\n' > "$SANDBOX/bin/claude"
  run "$ACCT" setup-token alt <<< "$TOK_ALT"
  assert_failure
  assert_output --partial 'nothing stored'
  [[ ! -e "$SANDBOX/vault/claude-oauth-alt" ]]
}

@test "setup-token: a locked vault stops it up front" {
  setup_stubs
  touch "$SANDBOX/vault/locked"
  run "$ACCT" setup-token
  assert_failure
  assert_output --partial 'rbw is locked'
}

@test "usage read: no token (none in a locked vault, no pushed copy) reads unread with no call made" {
  rbw_stub
  vault_put claude-oauth-main "$TOK_MAIN"
  touch "$SANDBOX/vault/locked"
  ratelimit_curl 'anthropic-ratelimit-unified-7d-utilization: 0.65'
  run --separate-stderr "$ACCT" status --json
  assert_success
  [[ "$(jq -r '.[] | select(.name == "main") | .state' <<< "$output")" == unread ]]
  ! grep -qF 'v1/messages' "$SANDBOX/curl.argv"
}

@test "setup-token: a call that exits 0 without answering is not a verified token" {
  setup_stubs
  printf '#!/usr/bin/env bash\ncase "$1" in -p) echo "login required" ;; esac\n' > "$SANDBOX/bin/claude"
  run "$ACCT" setup-token alt <<< "$TOK_ALT"
  assert_failure
  assert_output --partial 'nothing stored'
  [[ ! -e "$SANDBOX/vault/claude-oauth-alt" ]]
}

@test "plans-store waits for _live, so a peer git has not reached links nothing" {
  mkdir -p "$HOME/.claude/plans" && echo mine > "$HOME/.claude/plans/a.md"
  run "$ACCT" plans-store
  assert_success
  [[ -d "$HOME/.claude/plans" && ! -L "$HOME/.claude/plans" ]]
  [[ ! -e "$HOME/.agent/plans/_live" ]]
  run "$ACCT" link
  assert_success
  [[ ! -L "$HOME/.claude/plans" ]]
}

@test "with no settings registry plans-store and link still run, and room exits 1 naming it" {
  export SETTINGS_REGISTRY="$SANDBOX/none/settings.json"
  run "$ACCT" plans-store
  assert_success
  run "$ACCT" link
  assert_success
  run "$ACCT" room
  assert_failure
  assert_output --partial "cannot read the settings registry $SETTINGS_REGISTRY"
}

@test "plans-store --init moves the plans into _live and links to it, once" {
  mkdir -p "$HOME/.claude/plans/sub" && echo mine > "$HOME/.claude/plans/a.md"
  run "$ACCT" plans-store --init
  assert_success
  live="$HOME/.agent/plans/_live"
  [[ "$(readlink "$HOME/.claude/plans")" == "$live" ]]
  [[ "$(cat "$live/a.md")" == mine && -d "$live/sub" ]]
  run "$ACCT" plans-store --init
  assert_success
  assert_output ''
  [[ "$(readlink "$HOME/.claude/plans")" == "$live" ]]
}

@test "plans-store on a peer merges its own plans into _live, newer wins, and parks the old dir" {
  live="$HOME/.agent/plans/_live"
  mkdir -p "$live" "$HOME/.claude/plans"
  echo store > "$live/old.md"; echo store > "$live/new.md"; echo store > "$live/same.md"
  echo local > "$HOME/.claude/plans/old.md"; touch -d '2020-01-01' "$HOME/.claude/plans/old.md"
  echo local > "$HOME/.claude/plans/new.md"; touch -d '2030-01-01' "$HOME/.claude/plans/new.md"
  echo local > "$HOME/.claude/plans/only.md"
  run "$ACCT" plans-store
  assert_success
  [[ "$(readlink "$HOME/.claude/plans")" == "$live" ]]
  [[ "$(cat "$live/old.md")" == store ]]
  [[ "$(cat "$live/new.md")" == local ]]
  [[ "$(cat "$live/only.md")" == local ]]
  [[ "$(cat "$HOME/.claude/plans.pre-live-$(date +%F)/old.md")" == local ]]
}

@test "plans-store --init over the old link to ~/.agent/plans moves its top-level plans into _live" {
  root="$HOME/.agent/plans"
  mkdir -p "$root/proj" "$HOME/.claude"
  echo flat > "$root/flat.md"; echo own > "$root/proj/own.md"
  ln -s "$root" "$HOME/.claude/plans"
  run "$ACCT" plans-store --init
  assert_success
  [[ "$(readlink "$HOME/.claude/plans")" == "$root/_live" ]]
  [[ "$(cat "$root/_live/flat.md")" == flat ]]
  [[ ! -e "$root/_live/proj" && ! -e "$root/_live/own.md" ]]
}

@test "plans-store turns a project's copy into a relative link and keeps a newer copy's text" {
  root="$HOME/.agent/plans" live="$HOME/.agent/plans/_live"
  mkdir -p "$live" "$root/proj" "$root/other" "$root/_archive" "$root/_unscoped" "$root/_runner"
  echo source > "$live/a.md"; echo source > "$live/b.md"; echo source > "$live/c.md"; echo source > "$live/d.md"
  echo copy > "$root/proj/a.md"; touch -d '2020-01-01' "$root/proj/a.md"
  echo edited > "$root/other/b.md"; touch -d '2030-01-01' "$root/other/b.md"
  echo copy > "$root/_unscoped/c.md"; touch -d '2020-01-01' "$root/_unscoped/c.md"
  echo copy > "$root/_runner/d.md"; touch -d '2020-01-01' "$root/_runner/d.md"
  echo own > "$root/proj/own.md"
  echo archived > "$root/_archive/a.md"
  run "$ACCT" plans-store
  assert_success
  [[ "$(readlink "$root/proj/a.md")" == ../_live/a.md && "$(cat "$root/proj/a.md")" == source ]]
  [[ "$(readlink "$root/other/b.md")" == ../_live/b.md && "$(cat "$live/b.md")" == edited ]]
  # the reserved project keys are projects: their twins become the link too (ar-3294)
  [[ "$(readlink "$root/_unscoped/c.md")" == ../_live/c.md && "$(cat "$live/c.md")" == source ]]
  [[ "$(readlink "$root/_runner/d.md")" == ../_live/d.md && "$(cat "$live/d.md")" == source ]]
  # the store itself is never turned into a link
  [[ -z "$(find "$live" -maxdepth 1 -type l)" ]]
  # a plan only a project holds, and an archived copy, stay files
  [[ -f "$root/proj/own.md" && ! -L "$root/proj/own.md" ]]
  [[ -f "$root/_archive/a.md" && ! -L "$root/_archive/a.md" ]]
}

@test "link shares the linked store with every account, one hop to _live" {
  mkdir -p "$HOME/.claude/plans" "$HOME/.agent/plans/_live"
  ln -s "$HOME/.claude/plans" "$ALT/plans"   # the account link made before the store moved
  run "$ACCT" link
  assert_success
  [[ "$(readlink "$ALT/plans")" == "$HOME/.agent/plans/_live" ]]
}

#!/usr/bin/env bats
# lib/live-sessions.sh: the one reader of ~/.claude*/sessions/<pid>.json. A session runs when its file's pid
# is alive, not a zombie, and its procStart (when recorded) matches. Each case builds the registry under a
# fake HOME; a fake /proc (LIVE_SESSIONS_PROC) stands in where a case needs a zombie or a reused pid.

bats_require_minimum_version 1.5.0

setup() {
  load '../vendor/bats-support/load'
  load '../vendor/bats-assert/load'
  REPO_ROOT="$(cd "${BATS_TEST_DIRNAME}/../.." && pwd)"
  export HOME="$BATS_TEST_TMPDIR/home"
  mkdir -p "$HOME/.claude/sessions" "$HOME/.claude-personal/sessions"
  # shellcheck source=/dev/null
  . "$REPO_ROOT/.local/lib/live-sessions.sh"
  sleep 30 & LIVE=$!
  sleep 30 & LIVE2=$!
  DEAD=999999999
}

teardown() { kill "$LIVE" "$LIVE2" 2>/dev/null || true; }

# reg <account dir> <file name> <json>: a registry file with no trailing newline, as Claude writes it.
reg() { printf '%s' "$3" >"$HOME/$1/sessions/$2.json"; }

@test "live_session_ids lists each running session once: a dead pid, a non-numeric file name and a file with no trailing newline are read right, across two accounts" {
  reg .claude "$LIVE" "{\"pid\":$LIVE,\"sessionId\":\"aaaa-1111\",\"cwd\":\"/x\"}"
  reg .claude-personal "$LIVE2" "{\"pid\": $LIVE2, \"sessionId\": \"bbbb-2222\"}"
  reg .claude "$DEAD" "{\"pid\":$DEAD,\"sessionId\":\"dead-3333\"}"
  reg .claude notes "{\"pid\":$LIVE,\"sessionId\":\"named-4444\"}"
  reg .claude 0 '{"pid": 1'
  run live_session_ids
  assert_success
  assert_output $'aaaa-1111\nbbbb-2222'
}

@test "live_session_ids: two account dirs that link to one sessions/ list its sessions once, and live_session_files names the real file" {
  rm -r "$HOME/.claude-personal/sessions"
  ln -s "$HOME/.claude/sessions" "$HOME/.claude-personal/sessions"
  reg .claude "$LIVE" "{\"pid\":$LIVE,\"sessionId\":\"aaaa-1111\"}"
  run live_session_ids
  assert_output "aaaa-1111"
  run live_session_files
  assert_output "$(readlink -f "$HOME/.claude/sessions")/$LIVE.json"
}

@test "live_session_alive and live_pid_alive: a zombie, a reused pid and a half-written file are not a session" {
  local p="$BATS_TEST_TMPDIR/proc"
  mkdir -p "$p/4001" "$p/4002" "$p/4003"
  # stat after "comm) ": state, then 18 more fields, then starttime (field 22 of the line)
  printf '4001 (claude) S 1 1 1 0 -1 0 0 0 0 0 0 0 0 0 20 0 1 0 777 0 0\n' >"$p/4001/stat"
  printf '4002 (claude) Z 1 1 1 0 -1 0 0 0 0 0 0 0 0 0 20 0 1 0 777 0 0\n' >"$p/4002/stat"
  printf '4003 (claude code) S 1 1 1 0 -1 0 0 0 0 0 0 0 0 0 20 0 1 0 888 0 0\n' >"$p/4003/stat"
  export LIVE_SESSIONS_PROC="$p"
  reg .claude 4001 '{"pid":4001,"sessionId":"s-ok","procStart":"777"}'
  reg .claude 4002 '{"pid":4002,"sessionId":"s-zombie"}'
  reg .claude 4003 '{"pid":4003,"sessionId":"s-reused","procStart":"777"}'
  reg .claude 4004 '{"pid":4004,"sessionId":"s-nodir"}'
  reg .claude 4005 '{"pid": 4005'
  run live_session_alive s-ok
  assert_success
  run live_session_alive s-zombie
  assert_failure
  run live_session_alive s-reused
  assert_failure
  run live_session_alive s-nodir other s-gone
  assert_failure
  run live_session_alive other s-ok
  assert_success
  run live_session_alive
  assert_failure
  run live_pid_alive 4003 888
  assert_success
  run live_pid_alive 4003 777
  assert_failure
  run live_pid_alive notanumber
  assert_failure
}

@test "the lib reads the registry under a caller's set -e: a file with no trailing newline is no failure" {
  reg .claude "$LIVE" "{\"pid\":$LIVE,\"sessionId\":\"aaaa-1111\"}"
  run bash -ec ". '$REPO_ROOT/.local/lib/live-sessions.sh'; live_session_rows >/dev/null; live_session_alive aaaa-1111; live_session_ids"
  assert_success
  assert_output "aaaa-1111"
}

@test "live_session_rows stops quietly when its reader has closed the pipe: no write error reaches stderr under SIGPIPE ignored, as some launchers leave it (ar-6991)" {
  reg .claude "$LIVE" "{\"pid\":$LIVE,\"sessionId\":\"aaaa-1111\"}"
  reg .claude-personal "$LIVE2" "{\"pid\":$LIVE2,\"sessionId\":\"bbbb-2222\"}"
  mkfifo "$BATS_TEST_TMPDIR/ff"
  { read -r _; } <"$BATS_TEST_TMPDIR/ff" & local reader=$!
  exec 7>"$BATS_TEST_TMPDIR/ff"   # opens once the reader has the other end; kept after it exits, so every write to it is EPIPE
  printf '\n' >&7                 # the reader exits on its first line
  wait "$reader"
  trap '' PIPE
  live_session_rows >&7 2>"$BATS_TEST_TMPDIR/err"
  local rc=$?
  trap - PIPE
  exec 7>&-
  assert_equal "$rc" 0
  assert_equal "$(cat "$BATS_TEST_TMPDIR/err")" ""
}

@test "live_session_alive reads the pid the file records, not its name" {
  reg .claude 1 "{\"pid\":$LIVE,\"sessionId\":\"s-pid-in-file\"}"
  run live_session_alive s-pid-in-file
  assert_success
}

@test "NEGATIVE CONTROL: a second loop over the registry in fleet-dispatch fails the owner check" {
  local t="$BATS_TEST_TMPDIR"
  printf '%s\n' '  for f in "$HOME"/.claude*/sessions/*.json; do' >"$t/loop"
  printf '%s\n' '  grep -lF "$id" "$HOME"/.claude*/sessions/*.json' >"$t/grep"
  run "$REPO_ROOT/.local/bin/fact-owners" check --doc "$REPO_ROOT/.local/src/docs/fleet-states.md" --copies "$t/loop" "$t/grep" "$REPO_ROOT/.local/lib/live-sessions.sh"
  assert_failure
  assert_output --partial "$t/loop:1:"
  assert_output --partial "$t/grep:1:"
  refute_output --partial "live-sessions.sh:"
}

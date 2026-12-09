#!/usr/bin/env bats
# .local/src/inbox-triage/lib/self-reload.sh and agentctl-inbox-triage watch_fresh: a watcher whose sourced library
# changed on disk since it started execs itself again before its next sweep, so a merged fix to
# route.sh is live without a restart (2026-12-08: #5243 and #5261 waited hours behind a 19:05
# watcher). An unchanged library leaves it running (the negative control).

setup() {
  load '../vendor/bats-support/load'
  load '../vendor/bats-assert/load'
  load '../helpers/sandbox'
  sandbox_init basic
  agent_conf_seed
  # shellcheck source=/dev/null
  . "$REPO_ROOT/.local/bin/agentctl-inbox-triage"
  LOG="$BATS_TEST_TMPDIR"
  say() { printf '%s\n' "$*" >>"$LOG/said"; }
  # A library the watcher sourced, as route.sh is: it defines a function.
  printf 'extra_fn() { :; }\n' >"$LOG/extra.sh"
  # shellcheck source=/dev/null
  . "$LOG/extra.sh"
  NOW=$(date +%s)
  # Every real file is older than this load time; extra.sh is set on either side of it.
  SELF_LOADED_AT=$((NOW + 30))
  ARGV=(--watch)
  # exec is stubbed: the redirect form closes nothing here, the command form is recorded.
  exec() { [ $# = 0 ] || printf '%s\n' "$*" >>"$LOG/exec"; }
  sleep 300 & PID=$!
}

teardown() { kill "$PID" 2>/dev/null || true; }

@test "self_files names the library that defined a function" {
  run self_files
  assert_line "$LOG/extra.sh"
}

@test "a sourced library changed after the load: the watcher stops inotifywait and execs itself with its argv" {
  touch -d "@$((NOW + 60))" "$LOG/extra.sh"
  run self_stale "$0"
  assert_output "$LOG/extra.sh"
  watch_fresh 9 "$PID"
  run cat "$LOG/exec"
  assert_output "$0 --watch"
  run cat "$LOG/said"
  assert_output --partial 'extra.sh changed since this watcher started'
  ! kill -0 "$PID" 2>/dev/null || fail "inotifywait (pid $PID) still runs"
}

@test "no library changed after the load: the watcher keeps running (negative control)" {
  touch -d "@$NOW" "$LOG/extra.sh"
  run self_stale "$0"
  assert_failure
  watch_fresh 9 "$PID"
  [ ! -e "$LOG/exec" ] || fail "re-exec with nothing changed: $(cat "$LOG/exec")"
  kill -0 "$PID" || fail "inotifywait stopped with nothing changed"
}

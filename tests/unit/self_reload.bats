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
  # exec is stubbed: the redirect form closes nothing here; the command form is recorded and, like a
  # real exec, never returns (each case runs watch_sweep in a subshell).
  exec() { [ $# = 0 ] || { printf '%s\n' "$*" >>"$LOG/exec"; exit 0; }; }
  sweep() { : >"$LOG/swept"; }
  # watch()'s reader and inotifywait, as watch_sweep sees them.
  fd=""; sleep 300 & pid=$!
}

teardown() { kill "$pid" 2>/dev/null || true; }

@test "a sourced library changed after the load: the next watched sweep stops inotifywait and execs the watcher with its argv" {
  touch -d "@$((NOW + 60))" "$LOG/extra.sh"
  (watch_sweep)
  [ -s "$LOG/exec" ] || fail "the watcher swept on the code it started with: no re-exec"
  assert_equal "$(<"$LOG/exec")" "$0 --watch"
  [ ! -e "$LOG/swept" ] || fail "the old code swept before the re-exec"
  run cat "$LOG/said"
  assert_output --partial 'extra.sh changed since this watcher started'
  ! kill -0 "$pid" 2>/dev/null || fail "inotifywait (pid $pid) still runs"
}

@test "no library changed after the load: the watched sweep runs on, no re-exec (negative control)" {
  touch -d "@$NOW" "$LOG/extra.sh"
  (watch_sweep)
  [ ! -e "$LOG/exec" ] || fail "re-exec with nothing changed: $(cat "$LOG/exec")"
  [ -e "$LOG/swept" ] || fail "the sweep did not run"
  kill -0 "$pid" || fail "inotifywait stopped with nothing changed"
}

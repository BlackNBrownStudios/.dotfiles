#!/usr/bin/env bats
# scratch-rm-guard.py: an rm -r may not remove another live session's ~/.cache/<tool>/<id>/.
# The cache is a fixture under the test dir; the other session is a real process holding the
# fixture id in CLAUDE_CODE_SESSION_ID, started here and killed in teardown.

ME=0b7e5a00-0000-4000-8000-00000000bbbb
DEAD=0b7e5a00-0000-4000-8000-00000000dddd

setup() {
  load '../vendor/bats-support/load'
  load '../vendor/bats-assert/load'
  GUARD="$BATS_TEST_DIRNAME/../../.claude/hooks/scratch-rm-guard.py"
  T="$BATS_TEST_TMPDIR"
  # One id per test: the gate runs this file's tests in parallel, each with its own live process.
  OTHER=0b7e5a00-0000-4000-8000-$(printf '%012x' "$BASHPID")
  export XDG_CACHE_HOME="$T/cache"
  C="$XDG_CACHE_HOME"
  mkdir -p "$C/hub-spend-history/$OTHER/snap" "$C/mine/$ME" "$C/stale/$DEAD" "$C/plain/sub"
  touch "$C/hub-spend-history/top.json"
  # bash starts with the id already in its environ, and so does the sleep it execs into, so the
  # fifo read returning means the guard can see it: no wait is needed.
  mkfifo "$T/ready"
  CLAUDE_CODE_SESSION_ID=$OTHER bash -c 'echo up > "$1"; exec sleep 100000' _ "$T/ready" 3>&- &
  LIVE=$!
  read -r _ < "$T/ready"
}

# KILL: a job of the parallel runner can inherit TERM as ignored.
teardown() { { kill -KILL "$LIVE"; wait "$LIVE"; } 2>/dev/null || true; }

at() { jq -nc --arg c "$2" --arg d "$1" --arg s "$ME" '{tool_name:"Bash", session_id:$s, cwd:$d, tool_input:{command:$c}}' | python3 "$GUARD"; }

denied() { assert_success; assert_output --partial '"deny"'; assert_output --partial 'scratch-rm-guard:'; }
allowed() { assert_success; assert_output ''; }

@test "the 2026-11-10 command is denied, naming the live session and its pid" {
  run at /tmp "rm -rf $C/hub-spend-history"
  denied
  assert_output --partial "$OTHER"
  assert_output --partial "pid $LIVE"
}

@test "every way to reach the live session's dir is denied" {
  local c
  for c in "rm -rf $C/hub-spend-history/" "rm -r -f $C/hub-spend-history/$OTHER" "rm -fR $C/hub-spend-history/*" \
    "rm --recursive --force $C/hub-spend-history/$OTHER/snap" "rm -rf $C" "rm -rf $C/../cache" \
    "cd $C && rm -rf hub-spend-history" "bash -c 'rm -rf $C/hub-spend-history'" "eval rm -rf $C/hub-spend-history" \
    "true; sudo rm -rf -- $C/hub-*" "rm -rf $C/{plain,hub-spend-history}" "rm -rf $C/hub-spend-{x,history}/" \
    "rm --rec -f $C/hub-spend-history" "rm --r $C/hub-spend-history"; do
    run at /tmp "$c"
    denied
  done
}

@test "a path through a symlinked parent is the dir it reaches" {
  ln -s "$C/hub-spend-history" "$T/link"
  run at /tmp "rm -rf $T/link/$OTHER"
  denied
  run at /tmp "rm -rf $T/link"
  allowed
  run at /tmp "rm -rf $T/link/"
  denied
  mkdir -p "$T/a/b"
  ln -s "$C/hub-spend-history" "$T/a/b/up"
  run at /tmp "rm -rf $T/a/b/up/../hub-spend-history"
  denied
}

@test "~/.cache is guarded when XDG_CACHE_HOME points elsewhere" {
  export HOME="$T/home"
  mkdir -p "$HOME/.cache/tool/$OTHER"
  run at /tmp "rm -rf ~/.cache/tool"
  denied
  run at /tmp "rm -rf $HOME/.cache"
  denied
}

@test "a HOME or XDG_CACHE_HOME the command sets first moves ~ and the variable off the cache (ar-11899)" {
  export HOME="$T/home"
  mkdir -p "$HOME/.cache/tool/$OTHER"
  local c
  for c in "export HOME=\$(mktemp -d); rm -rf ~/.cache" "HOME=$T/fake; rm -rf \"\$HOME/.cache/tool\"" \
    "declare -x HOME=$T/fake && rm -rf \${HOME}/.cache" "export XDG_CACHE_HOME=$T/fake; rm -rf \"\$XDG_CACHE_HOME\"/hub-spend-history"; do
    run at /tmp "$c"
    allowed
  done
  # A prefix does not move them, since bash expands ~ before it; nor does a move after the rm or in a subshell; a literal path is still the dir it names.
  for c in "HOME=$T/fake rm -rf ~/.cache/tool" "rm -rf \$XDG_CACHE_HOME/hub-spend-history" \
    "export HOME=$T/fake; rm -rf $C/hub-spend-history" "rm -rf ~/.cache/tool; export HOME=$T/fake" \
    "(export HOME=$T/fake); rm -rf ~/.cache/tool" "bash -c 'export HOME=$T/fake'; rm -rf ~/.cache/tool"; do
    run at /tmp "$c"
    denied
  done
}

@test "the caller's own scratch, a dead session's dir and plain cache dirs pass" {
  local c
  for c in "rm -rf $C/mine" "rm -rf $C/mine/$ME" "rm -rf $C/stale" "rm -rf $C/stale/$DEAD" "rm -rf $C/plain" \
    "rm -rf $C/absent" "rm -rf $T/elsewhere" "rm -rf $C/{plain,stale}" "rm --dir $C/plain/sub"; do
    run at /tmp "$c"
    allowed
  done
}

@test "an rm -r of / or a top-level dir is denied, what rm -rf /* expands to (ucp-734)" {
  local c
  for c in "rm -rf /*" "rm -rf /" "rm -r -f /usr" "rm -rf /home/" "cd / && rm -rf usr" "rm -rf /{usr,nonexistent-x}"; do
    run at /tmp "$c"
    denied
    assert_output --partial 'a root dir'
  done
  run at /tmp "rm -rf /tmp/x.ABC123 $C/mine/$ME"
  allowed
  run at /tmp "rm -f /usr"
  allowed
  run at /tmp "rm -rf /nonexistent-ucp734"
  allowed
  # On merged-usr /lib is a symlink to usr/lib, and lib/ with a slash removes that tree.
  if [ -L /lib ]; then
    run at /tmp "rm -rf /lib/"
    denied
    run at /tmp "rm -rf /usr/lib"
    denied
  fi
}

@test "a non-recursive rm, quoted text and a heredoc body pass" {
  local c
  for c in "rm -f $C/hub-spend-history/top.json" "echo 'rm -rf $C/hub-spend-history'" "rmdir $C/plain/sub" \
    "$(printf 'cat <<EOF\nrm -rf %s\nEOF' "$C/hub-spend-history")"; do
    run at /tmp "$c"
    allowed
  done
}

@test "the session dies, the dir is free" {
  kill -KILL "$LIVE"
  wait "$LIVE" 2>/dev/null || true
  run at /tmp "rm -rf $C/hub-spend-history"
  allowed
}

@test "fail-open: bad input allows" {
  run bash -c "echo 'not json' | python3 '$GUARD'"
  allowed
  run bash -c "echo '{\"tool_name\":\"Read\"}' | python3 '$GUARD'"
  allowed
}

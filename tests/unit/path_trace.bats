#!/usr/bin/env bats
# path-trace: one line per traced call with its depth, the direct child that ended last, the command's
# own output and exit code untouched, and no runaway or orphan from a wrapper, a self-call or a kill.

bats_require_minimum_version 1.5.0

setup() {
  load '../vendor/bats-support/load'
  load '../vendor/bats-assert/load'
  PT="$BATS_TEST_DIRNAME/../../.local/bin/path-trace"
  B="$BATS_TEST_TMPDIR/bin" R="$BATS_TEST_TMPDIR/real"
  mkdir -p "$B" "$R"
  PATH="$B:$R:$PATH"
}

stub() { printf '#!/usr/bin/env bash\n%s\n' "$2" >"$B/$1"; chmod +x "$B/$1"; }

@test "traces nested calls by depth, names the last direct child, passes output and exit code through" {
  stub inner 'echo inner-out'
  stub first 'inner'
  stub second 'exit 3'
  stub top 'first; second; echo top-out; exit 7'
  run --separate-stderr "$PT" --bin "$B" -- top
  assert_equal "$status" 7
  assert_equal "$output" $'inner-out\ntop-out'
  [[ $stderr == *'path-trace: top'* ]]
  [[ $stderr =~ [0-9]+\ +0\ \ first ]]
  [[ $stderr =~ [0-9]+\ +0\ \ \ \ inner ]]
  [[ $stderr =~ [0-9]+\ +3\ \ second ]]
  [[ $stderr == *'3 traced calls; last to end: second at '* ]]
}

@test "--cmd traces a name outside the bin dirs, and a run with no traced call says so" {
  printf '#!/usr/bin/env bash\necho real-tool\n' >"$R/tool"; chmod +x "$R/tool"
  stub top 'tool'
  run --separate-stderr "$PT" --bin "$BATS_TEST_TMPDIR/none" --cmd tool -- top
  assert_success
  [[ $stderr == *'last to end: tool at '* ]]
  run --separate-stderr "$PT" --bin "$BATS_TEST_TMPDIR/none" -- true
  assert_success
  [[ $stderr == *'no traced call'* ]]
}

@test "a wrapper that finds the real command by walking PATH reaches it, not the shim again" {
  # The shape of ~/.local/bin/gh: skip itself on PATH, run the next gh. Before the fix it took the
  # shim for the real gh and forked without end.
  stub gh 'self=$(readlink -f "$0"); IFS=: read -ra ds <<<"$PATH"
for d in "${ds[@]}"; do [ -x "$d/gh" ] && [ "$(readlink -f "$d/gh")" != "$self" ] && { "$d/gh" "$@"; exit; }; done; exit 9'
  printf '#!/usr/bin/env bash\necho "real gh $*"\n' >"$R/gh"; chmod +x "$R/gh"
  stub top 'gh pr list'
  run --separate-stderr timeout 20 "$PT" --bin "$B" -- top
  assert_success
  assert_output 'real gh pr list'
  [[ $stderr == *"gh ($R/gh) pr list"* ]]
  [[ $stderr == *'2 traced calls'* ]]
}

@test "a command that calls itself stops at the depth cap" {
  stub loop 'loop'
  run --separate-stderr timeout 20 "$PT" --bin "$B" -- loop
  assert_failure
  [[ $stderr == *'loop nested 64 deep, stopped'* ]]
}

@test "stdin reaches the traced command" {
  stub cat2 'cat'
  stub top 'cat2'
  run --separate-stderr bash -c 'echo piped | "$1" --bin "$2" -- top' _ "$PT" "$B"
  assert_success
  assert_output piped
}

@test "a caller's kill of a traced call reaches the command behind the shim" {
  mkfifo "$BATS_TEST_TMPDIR/ready"
  export READY="$BATS_TEST_TMPDIR/ready"
  # hold reports its pid and blocks; top kills the pid it started (the shim) and waits for it.
  stub hold 'echo $$ >"$READY"; exec sleep 300'
  stub top 'hold & h=$!; read -r p <"$READY"; echo "$p"; kill -TERM "$h"; wait "$h"; echo "rc=$?"'
  run --separate-stderr timeout 20 "$PT" --bin "$B" -- top
  assert_success
  assert_line --index 1 rc=143
  run kill -0 "${lines[0]}"
  assert_failure
}

@test "a TERM to path-trace reaches COMMAND, and it returns once COMMAND is gone" {
  mkfifo "$BATS_TEST_TMPDIR/ready"
  export READY="$BATS_TEST_TMPDIR/ready"
  stub top 'echo $$ >"$READY"; exec sleep 300'
  "$PT" --bin "$B" -- top 2>/dev/null &
  pt=$!
  read -r held <"$READY"
  kill -TERM "$pt"
  st=0; wait "$pt" || st=$?
  assert_equal "$st" 143
  run kill -0 "$held"
  assert_failure
}

@test "a Ctrl-C (INT to the process group) stops path-trace, COMMAND and the traced call under it" {
  mkfifo "$BATS_TEST_TMPDIR/ready"
  export READY="$BATS_TEST_TMPDIR/ready"
  stub hold 'echo $$ >"$READY"; exec sleep 300'
  stub top 'hold; echo after-hold'
  # Its own process group, as a terminal's foreground job is; `trap - INT` undoes the ignore `&` sets.
  (trap - INT; exec setsid "$PT" --bin "$B" -- top >"$BATS_TEST_TMPDIR/out" 2>/dev/null) &
  pt=$!
  read -r held <"$READY"
  kill -INT -- -"$pt"
  st=0; wait "$pt" || st=$?
  assert_equal "$st" 130
  run kill -0 "$held"
  assert_failure
  run cat "$BATS_TEST_TMPDIR/out"
  refute_output --partial after-hold
}

@test "a traced call that exits with a stop or ignore signal's code returns that code, never stops the shim" {
  # rc 145 to 151 and 156 are CHLD, CONT, STOP, TSTP, TTIN, TTOU, URG and WINCH plus 128 on x86;
  # re-raising STOP or TSTP suspended the shim and hung the run.
  stub code 'exit "$1"'
  stub top 'for c in 145 146 147 148 149 150 151 156; do code "$c"; printf "%s " "$?"; done'
  run --separate-stderr timeout 20 "$PT" --bin "$B" -- top
  assert_success
  assert_output '145 146 147 148 149 150 151 156 '
}

@test "the header prints COMMAND's backslashes as typed, and one call reads singular" {
  stub one 'true'
  stub top 'one'
  run --separate-stderr "$PT" --bin "$B" -- top 'a\tb'
  assert_success
  [[ $stderr == *'path-trace: top a\tb'* ]]
  [[ $stderr == *'1 traced call; last to end: one at '* ]]
}

@test "--cmd refuses a path" {
  run --separate-stderr "$PT" --cmd /usr/bin/true -- true
  assert_equal "$status" 2
  [[ $stderr == *'--cmd takes a command name'* ]]
}

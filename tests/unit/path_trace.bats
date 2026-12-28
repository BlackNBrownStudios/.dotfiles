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

@test "a wrapper run as COMMAND, by name or by path, runs once and reaches the real command" {
  # COMMAND runs unshimmed; without its copy index the wrapper's walk found the shim, which ran copy 0
  # (the wrapper) a second time.
  stub gh 'echo wrapper ran; self=$(readlink -f "$0"); IFS=: read -ra ds <<<"$PATH"
for d in "${ds[@]}"; do [ -x "$d/gh" ] && [ "$(readlink -f "$d/gh")" != "$self" ] && { "$d/gh" "$@"; exit; }; done; exit 9'
  printf '#!/usr/bin/env bash\necho "real gh $*"\n' >"$R/gh"; chmod +x "$R/gh"
  for c in gh "$B/gh"; do
    run --separate-stderr timeout 20 "$PT" --bin "$B" -- "$c" pr list
    assert_success
    assert_output $'wrapper ran\nreal gh pr list'
    [[ $stderr == *"gh ($R/gh) pr list"* ]]
    [[ $stderr == *'1 traced call;'* ]]
  done
}

@test "a wrapper that reaches the shim through timeout, \$( ) or a pipe still runs the real command once" {
  # ~/.local/bin/gh probes the rate limit with out=$(timeout 5 "$real" ...): the shim's caller is then
  # timeout, not the wrapper, and a check on the parent pid recursed to the depth cap.
  stub gh 'self=$(readlink -f "$0"); IFS=: read -ra ds <<<"$PATH"
for d in "${ds[@]}"; do [ -x "$d/gh" ] && [ "$(readlink -f "$d/gh")" != "$self" ] && { out=$(timeout 5 "$d/gh" "$@" | cat); echo "got: $out"; exit; }; done; exit 9'
  printf '#!/usr/bin/env bash\necho "real gh $*"\n' >"$R/gh"; chmod +x "$R/gh"
  stub top 'gh api rate_limit'
  run --separate-stderr timeout 20 "$PT" --bin "$B" -- top
  assert_success
  assert_output 'got: real gh api rate_limit'
  [[ $stderr == *'2 traced calls'* ]]
  [[ $stderr != *'nested'* ]]
}

@test "two wrappers in a row each reach the next copy, and the last copy runs once" {
  # Each copy has the gh wrapper's shape: run the first gh on PATH that is not itself (the shim).
  w='self=$(readlink -f "$0"); IFS=: read -ra ds <<<"$PATH"
for d in "${ds[@]}"; do [ -x "$d/gh" ] && [ "$(readlink -f "$d/gh")" != "$self" ] && { "$d/gh" "$@"; exit; }; done; exit 9'
  W2="$BATS_TEST_TMPDIR/w2"; mkdir -p "$W2"
  stub gh "echo w1; $w"
  printf '#!/usr/bin/env bash\necho w2; %s\n' "$w" >"$W2/gh"; chmod +x "$W2/gh"
  printf '#!/usr/bin/env bash\necho "real gh $*"\n' >"$R/gh"; chmod +x "$R/gh"
  PATH="$B:$W2:$R:${PATH#"$B:$R:"}"
  stub top 'gh x'
  run --separate-stderr timeout 20 "$PT" --bin "$B" -- top
  assert_success
  assert_output $'w1\nw2\nreal gh x'
  [[ $stderr == *'3 traced calls'* ]]
}

@test "names that differ only by - and _ keep separate wrapper state; a --bin dir off PATH warns" {
  # Both wrap a real copy; a_b called inside the a-b wrapper's tree is a fresh call and runs its wrapper.
  stub a_b 'echo a_b-wrapper'
  printf '#!/usr/bin/env bash\necho a_b-real\n' >"$R/a_b"; chmod +x "$R/a_b"
  stub a-b 'a_b; IFS=: read -ra ds <<<"$PATH"; self=$(readlink -f "$0")
for d in "${ds[@]}"; do [ -x "$d/a-b" ] && [ "$(readlink -f "$d/a-b")" != "$self" ] && { "$d/a-b"; exit; }; done; exit 9'
  printf '#!/usr/bin/env bash\necho real-a-b\n' >"$R/a-b"; chmod +x "$R/a-b"
  stub top 'a-b'
  run --separate-stderr timeout 20 "$PT" --bin "$B" -- top
  assert_success
  assert_output $'a_b-wrapper\nreal-a-b'
  run --separate-stderr "$PT" --bin "$BATS_TEST_TMPDIR/off" -- true
  assert_success
  [[ $stderr == *"$BATS_TEST_TMPDIR/off is not on PATH"* ]]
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

@test "the kill-forwarding traps go in before the fork, in each shim and in path-trace itself" {
  # Set after it, a kill landing in between ended the shim and orphaned the command (1 run in 40 on
  # one busy core, ar-10108); no hook can hold that window open, so the order is the check.
  stub hold 'true'
  stub top 'cat "$(type -P hold)"'
  run --separate-stderr "$PT" --bin "$B" -- top
  assert_success
  for src in "$output" "$(<"$PT")"; do
    t=${src%'for g in TERM INT HUP; do trap'*} f=${src%') <&0 &'*}
    (( ${#t} < ${#f} ))
  done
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
  # Its own process group, as a terminal's foreground job is, with INT at its default as a terminal gives
  # it. env restores it, not `trap - INT`: a CI job starts the suite with INT ignored, and bash 5.3 keeps
  # a signal ignored at entry ignored through `trap -`, as POSIX says (5.2 lifted it; ar-11808).
  (exec env --default-signal=INT setsid "$PT" --bin "$B" -- top >"$BATS_TEST_TMPDIR/out" 2>/dev/null) &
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

@test "--cmd bash traces bash calls without the shims looping on their own interpreter" {
  stub top 'bash -c "echo via-bash"'
  # bash twice on PATH by two dirs (/bin and /usr/bin on CI) is one copy, never "bash (/bin/bash)".
  ln -s "$(type -P bash)" "$R/bash"
  run --separate-stderr timeout 20 "$PT" --bin "$B" --cmd bash -- top
  assert_success
  [[ $stderr != *'bash ('* ]]
  assert_output via-bash
  # top's own `env bash` shebang is a traced call too, with the -c call one level under it.
  [[ $stderr =~ [0-9]+\ +0\ \ \ \ bash\ -c\ echo\ via-bash ]]
}

@test "--cmd refuses a path" {
  run --separate-stderr "$PT" --cmd /usr/bin/true -- true
  assert_equal "$status" 2
  [[ $stderr == *'--cmd takes a command name'* ]]
}

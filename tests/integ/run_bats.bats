#!/usr/bin/env bats
# tests/run-bats.sh owns the bats run dir: however a run ends, killed mid-test included, it leaves
# no bats-run-* dir and no process of its session behind (ar-1819), its tests dump no core (ar-9326),
# and each run caps file size so runaway output cannot fill /tmp (ar-11286, ar-11393).

setup() {
  load '../vendor/bats-support/load'
  load '../vendor/bats-assert/load'
  RUN="$BATS_TEST_DIRNAME/../run-bats.sh"
  export TMPDIR="$BATS_TEST_TMPDIR/tmp"
  mkdir -p "$TMPDIR"
  SIDF="$BATS_TEST_TMPDIR/sid"
  JOBS=()
  # With GNU parallel each job sets its own process group, the case that leaked: cover it.
  if command -v parallel >/dev/null; then JOBS=(--jobs 2); fi
}

own_sid() { ps -o sid= -p $$ | tr -d ' '; }

# A red run must not leave its fixture running: the inner run is a session of its own, out of reach
# of the outer run's reap. Never this test's own session: when the wrapper did not start a new
# one, that is the caller's, the shell that ran make.
teardown() {
  local sid
  sid=$(cat "$SIDF" 2>/dev/null)
  [ -n "$sid" ] && [ "$sid" != "$(own_sid)" ] && pkill -KILL -s "$sid"
  return 0
}

# inner <bats args...>: run-bats.sh in a clean environment, since the outer run's exported BATS_*
# variables break a nested bats. It execs, so a backgrounded inner is the wrapper itself, and it
# restores SIGINT, which a background job starts with ignored, as a Ctrl-C from a terminal finds it.
# Its run records are this test's own, so it never writes the real ledger.
inner() {
  exec env -i --default-signal=INT PATH="$PATH" HOME="$HOME" TMPDIR="$TMPDIR" XDG_RUNTIME_DIR="$BATS_TEST_TMPDIR" XDG_STATE_HOME="$BATS_TEST_TMPDIR/state" "$RUN" "${JOBS[@]}" "$@"
}

# fixture <name> <last line of the test>: a test file whose test records its session id, leaves a
# straggler running in the background, then runs that line.
# The @test line is printed, not written out: bats rewrites every such line of this file, a
# heredoc's included.
fixture() {
  {
    printf '@%s "%s" {\n' test "$1"
    cat <<EOT
  ps -o sid= -p \$\$ | tr -d ' ' > $(printf %q "$SIDF")
  sleep 600 3>&- &
  $2
}
EOT
  } > "$BATS_TEST_TMPDIR/$1.bats"
}

# no_leftovers: no run dir under TMPDIR, and no live process left in the run's session (a killed
# orphan can stay a zombie until init reaps it, holding no file).
no_leftovers() {
  run ls -A "$TMPDIR"
  assert_output ""
  sid=$(cat "$SIDF")
  [ -n "$sid" ]
  [ "$sid" != "$(own_sid)" ]
  run pgrep -r D,R,S,T,t -s "$sid"
  assert_failure 1
}

@test "a run killed mid-test leaves no run dir and no process behind" {
  mkfifo "$BATS_TEST_TMPDIR/up"
  fixture slow "echo up > $(printf %q "$BATS_TEST_TMPDIR/up"); sleep 600"
  inner "$BATS_TEST_TMPDIR/slow.bats" > "$BATS_TEST_TMPDIR/out" 2>&1 &
  wrapper=$!
  # The test is running once it writes the fifo; the timeout only bounds a run that never starts.
  timeout 60 bash -c 'read -r _ < "$1"' _ "$BATS_TEST_TMPDIR/up"
  ls -d "$TMPDIR"/bats-run-*/bats-run-*
  kill -TERM "$wrapper"
  rc=0
  wait "$wrapper" || rc=$?
  [ "$rc" -eq 143 ]
  no_leftovers
}

@test "a Ctrl-C reaches bats, which reports the interrupted run, and leaves nothing behind" {
  mkfifo "$BATS_TEST_TMPDIR/up"
  fixture slow "echo up > $(printf %q "$BATS_TEST_TMPDIR/up"); sleep 600"
  inner "$BATS_TEST_TMPDIR/slow.bats" > "$BATS_TEST_TMPDIR/out" 2>&1 &
  wrapper=$!
  timeout 60 bash -c 'read -r _ < "$1"' _ "$BATS_TEST_TMPDIR/up"
  kill -INT "$wrapper"
  # A Ctrl-C that never reaches bats leaves the run going: the guard TERMs it, so the test fails
  # on the status instead of hanging.
  { sleep 60 && kill -TERM "$wrapper"; } 3>&- &
  guard=$!
  rc=0
  wait "$wrapper" || rc=$?
  kill "$guard"
  [ "$rc" -eq 130 ]
  run cat "$BATS_TEST_TMPDIR/out"
  assert_output --partial "Received SIGINT, aborting"
  no_leftovers
}

# The case that ran for hours (ar-3253): a KILL skips every trap of the wrapper, so its reap never
# runs and only the session leader's parent-death TERM ends the run. The leader exits last, after
# its reap, so the wait is on its pid alone (the session id, in SIDF): a pidwait over the whole
# session failed at once on ubuntu-24.04 (procps 4.0.4) while the leader was still reaping. The
# timeout only bounds a leader that never exits.
@test "a wrapper killed with KILL still leaves no run dir and no process behind" {
  mkfifo "$BATS_TEST_TMPDIR/up"
  fixture slow "echo up > $(printf %q "$BATS_TEST_TMPDIR/up"); sleep 600"
  inner "$BATS_TEST_TMPDIR/slow.bats" > "$BATS_TEST_TMPDIR/out" 2>&1 &
  wrapper=$!
  timeout 60 bash -c 'read -r _ < "$1"' _ "$BATS_TEST_TMPDIR/up"
  kill -KILL "$wrapper"
  wait "$wrapper" || true
  timeout 60 pidwait -F "$SIDF" || true
  no_leftovers
}

@test "a finished run keeps bats' status and leaves no run dir and no process behind" {
  fixture failing "false"
  run inner "$BATS_TEST_TMPDIR/failing.bats"
  assert_failure 1
  assert_output --partial "not ok 1 failing"
  no_leftovers
}

# The 2h orphans (ar-3376): one pkill then pidwait waited forever on a process forked between the
# scan and the kill. The stub's first scan kills nothing, as one whose every match forked before
# its kill; the reap must scan again and kill the straggler. The timeout bounds a reap that waits
# on it forever, the failure this guards.
@test "the reap scans again until nothing of the session is alive, then waits" {
  mkdir "$BATS_TEST_TMPDIR/stub"
  real=$(command -v pkill)
  cat >"$BATS_TEST_TMPDIR/stub/pkill" <<EOT
#!/bin/sh
echo "\$*" >>"$BATS_TEST_TMPDIR/pkill.log"
[ "\$(wc -l <"$BATS_TEST_TMPDIR/pkill.log")" -gt 1 ] || exit 0
exec $real "\$@"
EOT
  chmod +x "$BATS_TEST_TMPDIR/stub/pkill"
  fixture done "true"
  PATH="$BATS_TEST_TMPDIR/stub:$PATH" inner "$BATS_TEST_TMPDIR/done.bats" >"$BATS_TEST_TMPDIR/out" 2>&1 &
  wrapper=$!
  echo "$wrapper" >"$BATS_TEST_TMPDIR/wrapper.pid"
  rc=0
  timeout 60 pidwait -F "$BATS_TEST_TMPDIR/wrapper.pid" || rc=$?
  [ "$rc" -ne 124 ] || fail "the reap still waits on the session: $(cat "$BATS_TEST_TMPDIR/pkill.log")"
  wait "$wrapper"
  no_leftovers
  # the no-op scan, the one that killed, and one that found nothing alive
  run grep -c -- '-s ' "$BATS_TEST_TMPDIR/pkill.log"
  assert_output 3
}

@test "a run is seen while it runs and leaves one ledger row (ar-3291)" {
  live="$BATS_TEST_TMPDIR/local-tests" ledger="$BATS_TEST_TMPDIR/state/local-tests/runs.tsv"
  mkfifo "$BATS_TEST_TMPDIR/up" "$BATS_TEST_TMPDIR/go"
  fixture rec "echo up > $(printf %q "$BATS_TEST_TMPDIR/up"); read -r _ < $(printf %q "$BATS_TEST_TMPDIR/go")"
  inner "$BATS_TEST_TMPDIR/rec.bats" > /dev/null 2>&1 &
  wrapper=$!
  # The test is running once it writes the fifo; the timeouts only bound a run that never starts
  # or never reads its go.
  timeout 60 bash -c 'read -r _ < "$1"' _ "$BATS_TEST_TMPDIR/up"
  # The live line is written before bats starts, so it is there once the test runs.
  run cut -f2,3,7 "$live/$wrapper"
  assert_output "$(printf 'running\tbats\trec.bats')"
  timeout 60 bash -c 'echo go > "$1"' _ "$BATS_TEST_TMPDIR/go"
  wait "$wrapper"
  [ ! -e "$live/$wrapper" ]
  run cut -f3,4,8,9 "$ledger"
  assert_output "$(printf 'pass\tbats\t0\trec.bats')"
  # cut, not read: IFS collapses a run of tabs, and a detached HEAD (CI) leaves branch empty.
  read -r end start < <(cut -f1,2 --output-delimiter=' ' "$ledger")
  [ "$end" -ge "$start" ]
}

@test "a run's tests dump no core, whatever limit the caller had (ar-9326)" {
  # A hard limit of 0 means no process here can dump a core at all, so there is nothing to guard.
  [ "$(ulimit -H -c)" != 0 ] || skip "the hard core limit is 0 here, so the caller cannot raise it"
  ulimit -S -c "$(ulimit -H -c)"
  [ "$(ulimit -c)" != 0 ]
  fixture cores '[ "$(ulimit -c)" = 0 ]'
  run inner "$BATS_TEST_TMPDIR/cores.bats"
  assert_success
  no_leftovers
}

@test "a run caps file size so a test that prints without end fails on the cap while an ordinary test passes (ar-11286, ar-11393)" {
  local h
  h=$(ulimit -H -f)
  # A hard limit already at or below the 64 MiB cap leaves nothing for run-bats.sh to lower.
  [ "$h" = unlimited ] || [ "$h" -gt 65536 ] || skip "the hard file-size limit is already <= 64 MiB"
  ulimit -S -f "$h"
  # An ordinary test file still passes and sees the 64 MiB soft cap.
  fixture ordinary '[ "$(ulimit -S -f)" = 65536 ] && echo "ordinary output"'
  run inner "$BATS_TEST_TMPDIR/ordinary.bats"
  assert_success
  no_leftovers
  # A test that prints without end (a debugging `set -x` feeding bats' 1.out, ar-11286) fails on
  # the cap instead of filling TMPDIR, even when the caller ignored SIGXFSZ.
  fixture runaway 'p=$(printf "%065536d" 0); set -x; while true; do : "$p"; done'
  inner_xfsz_ign() { trap '' XFSZ; inner "$@"; }
  run inner_xfsz_ign "$BATS_TEST_TMPDIR/runaway.bats"
  assert_failure
  assert_output --partial "File size limit exceeded"
  no_leftovers
  # So does a child process that prints without end. Its status is not checked: bash 5.2 (the CI
  # image) cannot write its own notice to the full output file, so bats reads 1 there, not 153.
  fixture runaway_child 'dd if=/dev/zero bs=65536 2>/dev/null'
  run inner "$BATS_TEST_TMPDIR/runaway_child.bats"
  assert_failure
  assert_output --partial "not ok 1 runaway_child"
  assert_output --partial "File size limit exceeded"
  no_leftovers
  # A caller's tighter soft cap is kept rather than raised, and a tighter hard cap causes no error.
  tighter_soft() { ulimit -S -f 2048; inner "$@"; }
  fixture tighter_soft '[ "$(ulimit -S -f)" = 2048 ]'
  run tighter_soft "$BATS_TEST_TMPDIR/tighter_soft.bats"
  assert_success
  no_leftovers
  tighter_hard() { ulimit -f 1024; inner "$@"; }
  fixture tighter_hard '[ "$(ulimit -S -f)" = 1024 ]'
  run tighter_hard "$BATS_TEST_TMPDIR/tighter_hard.bats"
  assert_success
  refute_output --partial "Operation not permitted"
  no_leftovers
}

@test "a failing run is a fail row, and a CI run writes no row (ar-3291)" {
  fixture red "false"
  ledger="$BATS_TEST_TMPDIR/state/local-tests/runs.tsv"
  run inner "$BATS_TEST_TMPDIR/red.bats"
  assert_failure
  run cut -f3 "$ledger"
  assert_output "fail"
  rm -f "$ledger"
  run env -i PATH="$PATH" HOME="$HOME" TMPDIR="$TMPDIR" XDG_RUNTIME_DIR="$BATS_TEST_TMPDIR" \
    XDG_STATE_HOME="$BATS_TEST_TMPDIR/state" CI=true "$RUN" "$BATS_TEST_TMPDIR/red.bats"
  assert_failure
  [ ! -e "$ledger" ]
}

# The /tmp is filled for real: du and df read the nested run's own dirs, and TMP_ROOM_MAX_PCT=0 puts
# the limit under whatever the shard's /tmp holds, since a test cannot fill a tmpfs its siblings share.
@test "a CI run past the /tmp limit is red and names the file that holds the most, a run under it is not (ar-10940)" {
  [ -n "${CI:-}" ] || [ "$(df -PT "$BATS_TEST_TMPDIR" | awk 'NR == 2 { print $2 }')" = tmpfs ] ||
    skip "the limit applies only to a tmpfs /tmp"
  # a shared master hard linked into small's dir, as sandbox.bash links the fronts, and a bare mktemp in big
  fixture small 'head -c 5000000 /dev/zero > "$BATS_RUN_TMPDIR/front-x"; ln "$BATS_RUN_TMPDIR/front-x" "$BATS_TEST_TMPDIR/x"'
  fixture big 'head -c 3000000 /dev/zero > "$BATS_TEST_TMPDIR/fill"; head -c 2000000 /dev/zero > "$(mktemp)"'
  ci() {
    env -i PATH="$PATH" HOME="$HOME" TMPDIR="$TMPDIR" XDG_RUNTIME_DIR="$BATS_TEST_TMPDIR" CI=true "$@" \
      "$RUN" "${JOBS[@]}" "$BATS_TEST_TMPDIR/small.bats" "$BATS_TEST_TMPDIR/big.bats"
  }
  run ci TMP_ROOM_MAX_PCT=0
  assert_failure 1
  assert_output --partial "ok 2 big"
  assert_output --partial "FAIL: that is at or past the 0% limit"
  # largest first: the master under its own name, not under small.bats that links it, then big.bats
  assert_output --regexp "hold the most:"$'\n'"  [0-9]+ MB  front-x"$'\n'"  [0-9]+ MB  [^"$'\n'"]*/big\.bats"
  assert_output --regexp "  [0-9]+ MB  [^"$'\n'"]*/bats-run-[^/"$'\n'"]*/tmp\."
  no_leftovers
  run ci TMP_ROOM_MAX_PCT=101
  assert_success
  assert_output --regexp "run-bats\.sh: .* holds [0-9]+ of [0-9]+ MB \([0-9]+%\) at the end of the run"
  refute_output --partial "FAIL:"
  no_leftovers
}

@test "a run given a dir of tests (make test-unit) records the dir's name (ar-3291)" {
  fixture dirred "true"
  mkdir "$BATS_TEST_TMPDIR/suite" && mv "$BATS_TEST_TMPDIR/dirred.bats" "$BATS_TEST_TMPDIR/suite/"
  run inner "$BATS_TEST_TMPDIR/suite/"
  assert_success
  run cut -f3,9 "$BATS_TEST_TMPDIR/state/local-tests/runs.tsv"
  assert_output "$(printf 'pass\tsuite')"
}

# tests/Makefile test-files with SHARD_DEADLINE (tests.yml on main): one INT at the deadline stops
# the run as a Ctrl-C would, bats still writes the JUnit of the file that finished, and
# shard.sh --unfinished reports the other as cut, so the gate's table times it (ar-7879). bats
# --jobs writes a file's suite only once it finishes, the case the cut report covers; with no GNU
# parallel the run is serial and keeps a partial suite instead. The timeout bounds a stop that
# never comes.
@test "test-files stops at SHARD_DEADLINE, keeps the finished file's JUnit and reports the other as cut" {
  command -v parallel >/dev/null || { [ -z "${CI:-}" ] || fail "no GNU parallel on CI"; skip "no GNU parallel"; }
  fixture quick "true"
  fixture slow "sleep 600"
  art="$BATS_TEST_TMPDIR/art"
  rc=0
  timeout 60 env -i PATH="$PATH" HOME="$HOME" TMPDIR="$TMPDIR" XDG_RUNTIME_DIR="$BATS_TEST_TMPDIR" XDG_STATE_HOME="$BATS_TEST_TMPDIR/state" \
    make -s --no-print-directory -C "$BATS_TEST_DIRNAME/.." test-files JUNIT=1 ARTIFACTS="$art" UNIT_JOBS=2 \
    SHARD_DEADLINE=$(($(date +%s) + 5)) FILES="$BATS_TEST_TMPDIR/quick.bats $BATS_TEST_TMPDIR/slow.bats" \
    >"$BATS_TEST_TMPDIR/out" 2>&1 || rc=$?
  [ "$rc" -ne 0 ] && [ "$rc" -ne 124 ] || fail "make exited $rc: $(cat "$BATS_TEST_TMPDIR/out")"
  run cat "$BATS_TEST_TMPDIR/out"
  assert_output --partial "stopped at the shard deadline"
  run grep '^<testsuite ' "$art/junit/files/report.xml"
  assert_output --partial 'quick.bats"'
  refute_output --partial 'slow.bats"'
  run grep '^<testsuite ' "$art/junit/cut/report.xml"
  assert_output --regexp 'slow\.bats" .* cut="true"'
  refute_output --partial 'quick.bats"'
  run "$BATS_TEST_DIRNAME/../shard.sh" --junit integ "$art/junit"
  assert_line --regexp $'^[0-9.]+\tinteg/quick\\.bats$'
  assert_line --regexp $'^[0-9.]+\tinteg/slow\\.bats\tcut$'
  no_leftovers
}

# A PR shard that hung was cut at its step's guard with nothing in its log past the first unfinished file, so no
# cut named what hung (ar-11461). Nothing here waits on the clock: the run's nap is a stub that ends once the
# fixture's test has started, and the test stays blocked until the tree has been printed.
@test "a run still going at SHARD_TREE_AT prints its process tree, with the hung test in it, and goes on to its end (ar-11461)" {
  local go="$BATS_TEST_TMPDIR/go" hold="$BATS_TEST_TMPDIR/hold" bin="$BATS_TEST_TMPDIR/bin" real
  mkfifo "$go" "$hold" && mkdir "$bin"
  real=$(command -v sleep)
  # 600 is the fixture's straggler; the one other sleep is the nap
  printf '#!/bin/sh\n[ "$1" != 600 ] || exec %q 600\nread -r _ <%q\n' "$real" "$go" >"$bin/sleep"
  chmod +x "$bin/sleep"
  fixture hang "echo started >$(printf %q "$go"); read -r _ <$(printf %q "$hold")"
  tree_run() {
    timeout 60 env -i PATH="$bin:$PATH" HOME="$HOME" TMPDIR="$TMPDIR" XDG_RUNTIME_DIR="$BATS_TEST_TMPDIR" XDG_STATE_HOME="$BATS_TEST_TMPDIR/state" \
      SHARD_TREE_AT=$(($(date +%s) + 3600)) "$RUN" "${JOBS[@]}" "$BATS_TEST_TMPDIR/hang.bats" 2>&1 |
      while IFS= read -r line; do
        printf '%s\n' "$line"
        case $line in *"the pipes each process holds"*) echo printed >"$hold" ;; esac
      done
    return "${PIPESTATUS[0]}"
  }
  run tree_run
  assert_output --partial "still running at SHARD_TREE_AT, the shard's process tree:"
  assert_line --regexp '^ *[0-9]+ .*bats-exec-test .*hang\.bats'
  assert_line --regexp '^  [0-9]+: [0-9]+=pipe:\[[0-9]+\]'
  assert_line --partial "ok 1 hang"
  assert_success
  no_leftovers
  # Negative control: a run that ends before its tree time prints none.
  fixture quick "true"
  run env -i PATH="$PATH" HOME="$HOME" TMPDIR="$TMPDIR" XDG_RUNTIME_DIR="$BATS_TEST_TMPDIR" XDG_STATE_HOME="$BATS_TEST_TMPDIR/state" \
    SHARD_TREE_AT=$(($(date +%s) + 3600)) "$RUN" "${JOBS[@]}" "$BATS_TEST_TMPDIR/quick.bats"
  assert_success
  refute_output --partial "process tree"
  no_leftovers
}

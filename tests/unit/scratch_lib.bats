#!/usr/bin/env bats
# scratch.sh: a fleet tool's one scratch dir per process, removed however it ends (tests/lint.sh rule 10).

setup() {
  load '../vendor/bats-support/load'
  load '../vendor/bats-assert/load'
  REPO_ROOT="$(cd "${BATS_TEST_DIRNAME}/../.." && pwd)"
  LIB="$REPO_ROOT/.local/lib/scratch.sh"
  export TMPDIR="$BATS_TEST_TMPDIR"
}

@test "a TERM removes the scratch dir and its temps, and the EXIT trap set before it still runs" {
  run bash -c '. "$1"; trap "echo first" EXIT; scratch_open t || exit 9; f=$(scratch_mktemp); d=$(scratch_mktemp -d)
    case "$f $d" in "$SCRATCH"/*" $SCRATCH"/*) ;; *) exit 8 ;; esac
    echo "$SCRATCH"; kill -TERM $$' _ "$LIB"
  assert_equal "$status" 143
  assert_line first
  assert_equal "${#lines[@]}" 2
  [ ! -e "${lines[0]}" ]
}

# bats --jobs starts each test with `&`, so INT arrives ignored, and bash 5.3 keeps an ignore it started
# with through `trap` (POSIX); env --default-signal=INT gives these shells the default a tool sees.
@test "scratch_open traps HUP, INT and TERM to an exit and keeps a trap the tool set first" {
  run env --default-signal=INT bash -c '. "$1"; trap "echo mine" INT; scratch_open t || exit 9; trap -p HUP INT TERM' _ "$LIB"
  assert_success
  assert_line "trap -- 'exit 129' SIGHUP"
  assert_line "trap -- 'echo mine' SIGINT"
  assert_line "trap -- 'exit 143' SIGTERM"
}

# Left to their default, a second TERM or a HUP often ended bash with no EXIT trap run (ar-10335).
@test "a TERM or HUP that lands during the cleanup does not cut it short" {
  run bash -c '. "$1"; scratch_open t || exit 9; echo "$SCRATCH"
    exit_trap_add "kill -TERM \$\$; kill -HUP \$\$; echo cleaned"; kill -TERM $$' _ "$LIB"
  assert_equal "$status" 143
  assert_line cleaned
  [ ! -e "${lines[0]}" ]
}

# An ignored signal stays ignored across exec: a cleanup child that inherited one could not be stopped but by SIGKILL.
@test "a command the cleanup starts keeps TERM, INT and HUP at their default" {
  run env --default-signal=INT bash -c '. "$1"; scratch_open t || exit 9; exit_trap_add "bash -c \"trap -p TERM INT HUP; echo child\""; kill -TERM $$' _ "$LIB"
  assert_equal "$status" 143
  assert_output child
}

@test "signal_exit puts back the exit a tool's own TERM trap replaced" {
  run bash -c '. "$1"; scratch_open t || exit 9; trap "echo tmp" TERM; signal_exit TERM; echo "$SCRATCH"; kill -TERM $$' _ "$LIB"
  assert_equal "$status" 143
  refute_line tmp
  [ ! -e "${lines[0]}" ]
}

@test "exit_trap_add in a subshell keeps no parent trap, so the parent's scratch dir outlives the subshell" {
  run bash -c '. "$1"; scratch_open t || exit 9; x=$(exit_trap_add "echo sub"; echo in); echo "$x"
    [ -d "$SCRATCH" ] && echo kept; echo "$SCRATCH"' _ "$LIB"
  assert_success
  assert_line kept
  [ ! -e "${lines[-1]}" ]
}

@test "with no SCRATCH scratch_mktemp fails and leaves no bare temp in TMPDIR (ar-10220)" {
  . "$LIB"
  unset SCRATCH
  export TMPDIR="$BATS_TEST_TMPDIR/tmp"
  mkdir -p "$TMPDIR"
  run scratch_mktemp
  assert_failure
  assert_output --partial "no SCRATCH"
  run scratch_mktemp -d
  assert_failure
  run find "$TMPDIR" -mindepth 1
  assert_output ''
}

# SIGKILL skips every trap, so the scratch dir stays behind; the next run of the same tool sweeps it.
@test "the next run sweeps the stale dir a SIGKILL left (ar-10210)" {
  run bash -c '. "$1"; scratch_open sweep || exit 9; kill -KILL $$' _ "$LIB"
  run bash -c 'for d in "$1"/sweep.??????; do [ -d "$d" ] && printf "%s\n" "$d"; done' _ "$TMPDIR"
  stale="${lines[0]}"
  [ -n "$stale" ] && [ -d "$stale" ]
  run bash -c '. "$1"; scratch_open sweep || exit 9; [ -e "$2" ] && echo still-there || echo swept' _ "$LIB" "$stale"
  assert_line swept
  [ ! -e "$stale" ]
}

# A concurrent run keeps its dir: a live pid, or no pid file (a run inside scratch_open, or one from before the pid file).
@test "the sweep keeps a live run's dir and a dir with no pid file (ar-10210)" {
  mkdir "$TMPDIR/sweep.live01" "$TMPDIR/sweep.nopid1"
  echo "$$" > "$TMPDIR/sweep.live01/pid"
  touch -d '-5 minutes' "$TMPDIR/sweep.nopid1"
  run bash -c '. "$1"; scratch_open sweep || exit 9; ls "$TMPDIR"' _ "$LIB"
  assert_success
  assert_line sweep.live01
  assert_line sweep.nopid1
}

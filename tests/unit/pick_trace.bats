#!/usr/bin/env bats
# The function trace (plan ci-queue-run-pick P5): the hook a traced run sources, the map
# tests/fn-trace.sh builds from what it wrote, and the pick pick.sh makes from that map (PICK_FN_MAP),
# in a fixture repo with a fleet-dispatch whose `run` verb calls land_brief only with --land; the
# top-level statements a map is stale for (P7).

bats_require_minimum_version 1.5.0
load 'pick'

fix_commit() { git -C "$FIX" -c user.name=t -c user.email=t@t commit -qam "$1"; }

# The fixture: five tests, two that run `fleet-dispatch run` (only run_land.bats reaches land_brief),
# one that runs `status`, one that reads the libs as text (doc.bats, as dispatch_doc.bats greps them for
# verbs), one that runs nothing and names start.sh only in a comment; and its traced run, as
# tests/run-bats.sh FN_TRACE sets it up. With FIX_BIG set, a helper beside the fleet_dispatch tests names
# start.sh on its first line of 120 KB.
fix_init() {
  local t
  FIX="$(cd "$BATS_TEST_TMPDIR" && pwd -P)/repo" TRACE="$BATS_TEST_TMPDIR/trace"
  mkdir -p "$FIX/tests/unit/fleet_dispatch" "$FIX/tests/helpers/fn-trace" "$FIX/.local/lib" "$FIX/.local/src/fleet-dispatch/lib" "$TRACE"
  cp "$SUBJECT" "$BATS_TEST_DIRNAME/../fn-trace.sh" "$BATS_TEST_DIRNAME/../pick-trace.sh" "$FIX/tests/"
  cp "$BATS_TEST_DIRNAME/../helpers/fn-trace/hook.bash" "$FIX/tests/helpers/fn-trace/"
  picker_libs "$FIX"
  : >"$FIX/tests/broad.txt"
  cat >"$FIX/.local/src/fleet-dispatch/fleet-dispatch" <<'EOF'
#!/usr/bin/env bash
. "$(dirname "$(readlink -f "${BASH_SOURCE[0]}")")/lib/start.sh"
cmd_run() {
  if [ "${1:-}" = --land ]; then land_brief; else echo plain; fi
}
cmd_status() {
  status_line
}
case "${1:-}" in
  run) shift; cmd_run "$@" ;;
  status) cmd_status ;;
esac
EOF
  chmod +x "$FIX/.local/src/fleet-dispatch/fleet-dispatch"
  printf 'land_brief() {\n  echo land\n}\nstatus_line() {\n  echo status\n}\n' >"$FIX/.local/src/fleet-dispatch/lib/start.sh"
  printf '@test "l" {\n  run fleet-dispatch run --land\n}\n' >"$FIX/tests/unit/fleet_dispatch/run_land.bats"
  printf '@test "p" {\n  run fleet-dispatch run\n}\n' >"$FIX/tests/unit/fleet_dispatch/run_plain.bats"
  printf '@test "s" {\n  run fleet-dispatch status\n}\n' >"$FIX/tests/unit/fleet_dispatch/status.bats"
  printf '@test "d" {\n  grep -h "^  run)" "$BATS_TEST_DIRNAME"/../../../.local/src/fleet-dispatch/lib/*.sh\n}\n' >"$FIX/tests/unit/fleet_dispatch/doc.bats"
  printf '# start.sh is not read here\n@test "o" {\n  run true\n}\n' >"$FIX/tests/unit/other.bats"
  [ -z "${FIX_BIG-}" ] || { echo 'lib=start.sh'; printf ': pad\n%.0s' {1..20000}; } >"$FIX/tests/unit/fleet_dispatch/big.bash"
  git -C "$FIX" init -q -b main
  git -C "$FIX" add -A
  git -C "$FIX" -c user.name=t -c user.email=t@t commit -qm base
  for t in fleet_dispatch/run_land:"run --land" fleet_dispatch/run_plain:run fleet_dispatch/status:status fleet_dispatch/doc: other:; do
    # shellcheck disable=SC2086 # the verb and its flag are two words
    BATS_TEST_FILENAME="$FIX/tests/unit/${t%%:*}.bats" PICK_TRACE_ROOT=$FIX PICK_TRACE_DIR=$TRACE \
      BASH_ENV="$FIX/tests/helpers/fn-trace/hook.bash" bash -c '[ -z "$1" ] || "$0" $1' "$FIX/.local/src/fleet-dispatch/fleet-dispatch" "${t#*:}"
  done
}

# fix_map: the map fn-trace.sh builds from $TRACE, with a JUnit report in which each traced file passed,
# its suite named by the absolute path, as bats names it in CI.
fix_map() {
  local f
  mkdir -p "$BATS_TEST_TMPDIR/junit"
  for f in "$TRACE"/*.trace; do
    f=$(basename "$f" .trace | tr % /)
    printf '<testsuite name="%s" tests="1" failures="0" errors="0" skipped="0" time="1">\n</testsuite>\n' "$FIX/tests/$f"
  done >"$BATS_TEST_TMPDIR/junit/report.xml"
  "$FIX/tests/fn-trace.sh" --junit "$BATS_TEST_TMPDIR/junit" "$TRACE"
}

@test "the hook records each repo function a test's run called, and a file for a test that called none" {
  fix_init
  run cat "$TRACE/unit%fleet_dispatch%run_land.bats.trace"
  assert_line -p ".local/src/fleet-dispatch/lib/start.sh"$'\t'"land_brief"
  assert_line -p ".local/src/fleet-dispatch/fleet-dispatch"$'\t'"cmd_run"
  run cat "$TRACE/unit%fleet_dispatch%run_plain.bats.trace"
  assert_line -p ".local/src/fleet-dispatch/fleet-dispatch"$'\t'"cmd_run"
  refute_output -p land_brief
  [ -f "$TRACE/unit%other.bats.trace" ] && [ ! -s "$TRACE/unit%other.bats.trace" ]
  # A test outside the repo's tests/ is never written.
  BATS_TEST_FILENAME=/elsewhere/x.bats PICK_TRACE_ROOT=$FIX PICK_TRACE_DIR=$TRACE BASH_ENV="$FIX/tests/helpers/fn-trace/hook.bash" \
    bash "$FIX/.local/src/fleet-dispatch/fleet-dispatch" status
  run ls "$TRACE"
  assert_equal "${#lines[@]}" 5
}

@test "the hook records a function a test calls straight from bash -c, where the stack has no main frame" {
  fix_init
  BATS_TEST_FILENAME="$FIX/tests/unit/direct.bats" PICK_TRACE_ROOT=$FIX PICK_TRACE_DIR=$TRACE \
    BASH_ENV="$FIX/tests/helpers/fn-trace/hook.bash" bash -c '. "$0"; land_brief' "$FIX/.local/src/fleet-dispatch/lib/start.sh"
  run cat "$TRACE/unit%direct.bats.trace"
  assert_line ".local/src/fleet-dispatch/lib/start.sh"$'\t'"land_brief"
}

@test "the hook records a function a process exits inside under the script's own EXIT trap, which still runs and reads the status" {
  fix_init
  mkdir -p "$FIX/.local/src/agent-queue"
  printf '#!/usr/bin/env bash\nset -e\ntrap '"'"'echo "saw $?" >"$OUT"'"'"' EXIT\nrefuse() {\n  exit 3\n}\nrefuse\n' >"$FIX/.local/src/agent-queue/aq"
  OUT="$BATS_TEST_TMPDIR/out" BATS_TEST_FILENAME="$FIX/tests/unit/aq.bats" PICK_TRACE_ROOT=$FIX PICK_TRACE_DIR=$TRACE \
    BASH_ENV="$FIX/tests/helpers/fn-trace/hook.bash" run bash "$FIX/.local/src/agent-queue/aq"
  assert_failure 3
  assert_equal "$(cat "$BATS_TEST_TMPDIR/out")" "saw 3"
  run cat "$TRACE/unit%aq.bats.trace"
  assert_line ".local/src/agent-queue/aq"$'\t'"refuse"
}

@test "the hook records a function that exits inside a subshell, which has no EXIT trap, and keeps its status" {
  fix_init
  mkdir -p "$FIX/.local/src/agent-queue"
  printf '#!/usr/bin/env bash\ndie() {\n  exit 4\n}\nquit() {\n  false\n  exit\n}\nv=$(die)\necho "$?" >"$OUT"\n( quit )\necho "$?" >>"$OUT"\n' >"$FIX/.local/src/agent-queue/aq"
  OUT="$BATS_TEST_TMPDIR/out" BATS_TEST_FILENAME="$FIX/tests/unit/aq.bats" PICK_TRACE_ROOT=$FIX PICK_TRACE_DIR=$TRACE \
    BASH_ENV="$FIX/tests/helpers/fn-trace/hook.bash" run bash "$FIX/.local/src/agent-queue/aq"
  assert_success
  assert_equal "$(paste -sd' ' "$BATS_TEST_TMPDIR/out")" "4 1"
  run cat "$TRACE/unit%aq.bats.trace"
  assert_line ".local/src/agent-queue/aq"$'\t'"die"
  assert_line ".local/src/agent-queue/aq"$'\t'"quit"
}

@test "the hook records a function the main process exits inside with no EXIT trap of its own" {
  fix_init
  mkdir -p "$FIX/.local/src/agent-queue"
  printf '#!/usr/bin/env bash\nstop() {\n  exit 5\n}\nstop\n' >"$FIX/.local/src/agent-queue/aq"
  BATS_TEST_FILENAME="$FIX/tests/unit/aq.bats" PICK_TRACE_ROOT=$FIX PICK_TRACE_DIR=$TRACE \
    BASH_ENV="$FIX/tests/helpers/fn-trace/hook.bash" run bash "$FIX/.local/src/agent-queue/aq"
  assert_failure 5
  run cat "$TRACE/unit%aq.bats.trace"
  assert_line ".local/src/agent-queue/aq"$'\t'"stop"
}

# An EXIT trap makes a non-interactive bash catch TERM, and a TERM that lands just before `exec` is then
# lost: path_trace.bats' kill of a traced `exec sleep` hung at its timeout. TERM, signal 15, is SigCgt
# bit 14 from 0. It is read before any `trap` call: `trap -p` alone makes bash catch TERM, traced or not.
@test "a traced bash sets no EXIT trap and leaves TERM uncaught, as untraced; trap - EXIT clears a script's own" {
  fix_init
  BATS_TEST_FILENAME="$FIX/tests/unit/aq.bats" PICK_TRACE_ROOT=$FIX PICK_TRACE_DIR=$TRACE \
    BASH_ENV="$FIX/tests/helpers/fn-trace/hook.bash" run bash -c '
      echo "term=$(( 0x$(sed -n "s/^SigCgt:[[:space:]]*//p" /proc/$$/status) >> 14 & 1 ))"; trap -p EXIT
      trap "echo own" EXIT; trap - EXIT; trap -p EXIT'
  assert_success
  assert_output term=0
}

# An ERR trap that set -E carries into a subshell stops bash exec'ing the subshell's last command, so a
# kill of `$!` ended a bash and left the command running: coord_watch.bats' --until test left its tail
# behind under trace. The read waits for tail's first line, so the process is tail by then if bash exec'd
# it; --pid ends a tail left behind when the shell goes.
@test "a traced bash's subshell execs its last command as untraced, so a kill of \$! reaches it" {
  fix_init
  printf 'x\n' >"$BATS_TEST_TMPDIR/f"
  BATS_TEST_FILENAME="$FIX/tests/unit/aq.bats" PICK_TRACE_ROOT=$FIX PICK_TRACE_DIR=$TRACE \
    BASH_ENV="$FIX/tests/helpers/fn-trace/hook.bash" run bash -c '
      exec 5< <(tail -n +1 -f --pid=$$ "$1" 2>/dev/null); read -r -u 5 _; cat "/proc/$!/comm"; kill "$!"' _ "$BATS_TEST_TMPDIR/f"
  assert_success
  assert_output tail
}

@test "the hook lets a set -e process go on when a function's file is gone by the time it returns" {
  fix_init
  local sb="$BATS_TEST_TMPDIR/sb"
  mkdir -p "$sb" "$FIX/.local/src/agent-queue"
  printf 'f() {\n  rm -rf "$SB"\n}\n' >"$sb/lib.sh"
  printf '#!/usr/bin/env bash\nset -e\n. "$SB/lib.sh"\nf\necho after\n' >"$FIX/.local/src/agent-queue/aq"
  SB=$sb BATS_TEST_FILENAME="$FIX/tests/unit/aq.bats" PICK_TRACE_ROOT=$FIX PICK_TRACE_DIR=$TRACE \
    BASH_ENV="$FIX/tests/helpers/fn-trace/hook.bash" run bash "$FIX/.local/src/agent-queue/aq"
  assert_success
  assert_output after
}

@test "the hook records a frame of a sandbox_split_tool copy as the repo file it copies; an unmapped copy records nothing" {
  fix_init
  mkdir -p "$FIX/.local/src/agent-queue"
  printf 'aq() {\n  :\n}\n' >"$FIX/.local/src/agent-queue/core.sh"
  printf '#!/usr/bin/env bash\n' >"$FIX/.local/src/agent-queue/agent-queue"   # a bash entry: only a folder with one is copied
  # As a traced test's setup runs it, in a subshell so this file's own run, when traced, keeps its environment.
  # Two tools, so the hook walks past a line that is not its copy.
  (
    . "$BATS_TEST_DIRNAME/../helpers/sandbox.bash"
    REPO_ROOT=$FIX SANDBOX="$BATS_TEST_TMPDIR/sb space"
    export PICK_TRACE_ROOT=$FIX PICK_TRACE_DIR=$TRACE PICK_TRACE_COPIES= BASH_ENV="$FIX/tests/helpers/fn-trace/hook.bash"
    sandbox_split_tool agent-queue
    sandbox_split_tool fleet-dispatch
    sandbox_split_tool fleet-dispatch
    [ "$(printf '%s' "$PICK_TRACE_COPIES" | wc -l)" -eq 2 ]
    BATS_TEST_FILENAME="$FIX/tests/unit/copy.bats" "$SANDBOX/bin/fleet-dispatch" run --land
    PICK_TRACE_COPIES= BATS_TEST_FILENAME="$FIX/tests/unit/nocopy.bats" "$SANDBOX/bin/fleet-dispatch" run --land
  )
  run cat "$TRACE/unit%copy.bats.trace"
  assert_line ".local/src/fleet-dispatch/lib/start.sh"$'\t'"land_brief"
  assert_line ".local/src/fleet-dispatch/fleet-dispatch"$'\t'"cmd_run"
  [ -f "$TRACE/unit%nocopy.bats.trace" ] && [ ! -s "$TRACE/unit%nocopy.bats.trace" ]
}

@test "the map has each traced test's calls, each scope function's sum, and marks a test it cannot see into" {
  fix_init
  printf '@test "e" {\n  env -i fleet-dispatch status\n}\n' >"$FIX/tests/unit/fleet_dispatch/blind.bats"
  # An empty scope file sorted before start.sh must not shift start.sh's functions onto its name.
  : >"$FIX/.local/src/fleet-dispatch/lib/a.sh"
  git -C "$FIX" add -A && fix_commit blind
  : >"$TRACE/unit%fleet_dispatch%blind.bats.trace"
  run --separate-stderr fix_map
  assert_success
  assert_line "# fn-trace $(git -C "$FIX" rev-parse HEAD)"
  assert_line "C"$'\t'"unit/fleet_dispatch/run_land.bats"$'\t'".local/src/fleet-dispatch/lib/start.sh"$'\t'"land_brief"
  refute_line "C"$'\t'"unit/fleet_dispatch/run_plain.bats"$'\t'".local/src/fleet-dispatch/lib/start.sh"$'\t'"land_brief"
  assert_line -p "F"$'\t'".local/src/fleet-dispatch/lib/start.sh"$'\t'"land_brief"$'\t'
  assert_line -p "F"$'\t'".local/src/fleet-dispatch/fleet-dispatch"$'\t'"(top)"$'\t'
  assert_line "T"$'\t'"unit/fleet_dispatch/blind.bats"$'\t'"-"
  refute_line "T"$'\t'"unit/other.bats"$'\t'"-"
}

@test "a red sweep still builds a map, which leaves each failed, cut or unreported file to the read" {
  fix_init
  # run_land.bats failed, status.bats was cut at the shard deadline (shard.sh --unfinished), other.bats
  # has no suite (its shard lost); run_plain.bats is named relative to tests/, as a local run names it.
  mkdir -p "$BATS_TEST_TMPDIR/junit/a" "$BATS_TEST_TMPDIR/junit/b"
  printf '<testsuite name="%s" tests="1" failures="%s" errors="0" skipped="0" time="1"%s>\n</testsuite>\n' \
    "$FIX/tests/unit/fleet_dispatch/run_land.bats" 1 "" "$FIX/tests/unit/fleet_dispatch/doc.bats" 0 "" \
    "$FIX/tests/unit/fleet_dispatch/status.bats" 1 ' cut="true"' >"$BATS_TEST_TMPDIR/junit/a/report.xml"
  printf '<testsuite name="unit/fleet_dispatch/run_plain.bats" tests="1" failures="0" errors="0" skipped="0" time="1">\n</testsuite>\n' \
    >"$BATS_TEST_TMPDIR/junit/b/report.xml"
  run --separate-stderr "$FIX/tests/fn-trace.sh" --junit "$BATS_TEST_TMPDIR/junit" "$TRACE"
  assert_success
  printf '%s\n' "$output" >"$BATS_TEST_TMPDIR/map"
  assert_line "T"$'\t'"unit/fleet_dispatch/run_land.bats"$'\t'"-"
  assert_line "T"$'\t'"unit/fleet_dispatch/status.bats"$'\t'"-"
  assert_line "T"$'\t'"unit/other.bats"$'\t'"-"
  refute_line "T"$'\t'"unit/fleet_dispatch/run_plain.bats"$'\t'"-"
  refute_line -p "C"$'\t'"unit/fleet_dispatch/run_land.bats"$'\t'
  refute_line -p "C"$'\t'"unit/fleet_dispatch/status.bats"$'\t'
  assert_line "C"$'\t'"unit/fleet_dispatch/run_plain.bats"$'\t'".local/src/fleet-dispatch/fleet-dispatch"$'\t'"cmd_run"
  # land_brief only run_land.bats ran: the map holds no test for it, and the read still picks that file,
  # and status.bats, which runs fleet-dispatch too; run_plain.bats, traced green, stays out.
  sed -i 's/echo land/echo landed/' "$FIX/.local/src/fleet-dispatch/lib/start.sh"
  fix_commit land
  PICK_FN_MAP="$BATS_TEST_TMPDIR/map" run --separate-stderr "$FIX/tests/pick.sh" unit HEAD~1
  assert_success
  assert_output "$(printf '%s\n' unit/fleet_dispatch/doc.bats unit/fleet_dispatch/run_land.bats unit/fleet_dispatch/status.bats)"
  [[ "$stderr" == *"speaks for the change to 1 traced files: 0 of the tier's files ran a function it reaches; 3 of the tier's files changed since the trace or were not traced"* ]]
  # bats strips the directory of a report's first file from the names in it, so a shard names a file bare
  # (its first is in the same folder) or by its part under tests/unit (its first is there): each is the
  # tracked test it ends, in the tier its artifact names (ar-11226). A name two tests end is no test's, and
  # neither is the ui tier's, which is not traced.
  rm -rf "$BATS_TEST_TMPDIR/junit" && mkdir -p "$BATS_TEST_TMPDIR/junit/junit-unit-0/r" "$BATS_TEST_TMPDIR/junit/junit-unit-1/r" "$BATS_TEST_TMPDIR/junit/junit-ui-0/r"
  mkdir -p "$FIX/tests/unit/two" "$FIX/tests/integ" && cp "$FIX/tests/unit/fleet_dispatch/status.bats" "$FIX/tests/unit/two/" && cp "$FIX/tests/unit/other.bats" "$FIX/tests/integ/"
  git -C "$FIX" add -A && fix_commit two
  printf '<testsuite name="%s" tests="1" failures="0" errors="0" skipped="0" time="1">\n</testsuite>\n' \
    run_land.bats status.bats >"$BATS_TEST_TMPDIR/junit/junit-unit-0/r/report.xml"
  printf '<testsuite name="%s" tests="1" failures="0" errors="0" skipped="0" time="1">\n</testsuite>\n' \
    other.bats fleet_dispatch/run_plain.bats >"$BATS_TEST_TMPDIR/junit/junit-unit-1/r/report.xml"
  printf '<testsuite name="doc.bats" tests="1" failures="0" errors="0" skipped="0" time="1">\n</testsuite>\n' >"$BATS_TEST_TMPDIR/junit/junit-ui-0/r/report.xml"
  run --separate-stderr "$FIX/tests/fn-trace.sh" --junit "$BATS_TEST_TMPDIR/junit" "$TRACE"
  assert_success
  refute_line "T"$'\t'"unit/fleet_dispatch/run_land.bats"$'\t'"-"
  refute_line "T"$'\t'"unit/fleet_dispatch/run_plain.bats"$'\t'"-"
  refute_line "T"$'\t'"unit/other.bats"$'\t'"-"
  assert_line "T"$'\t'"unit/fleet_dispatch/status.bats"$'\t'"-"
  assert_line "T"$'\t'"unit/fleet_dispatch/doc.bats"$'\t'"-"
  assert_line "T"$'\t'"integ/other.bats"$'\t'"-"
  [[ "$stderr" == *"1 JUnit suites name no one file under tests/unit or tests/integ"* ]]
  # No trace at all is a lost upload too, and builds no map.
  mkdir "$BATS_TEST_TMPDIR/notrace"
  run --separate-stderr "$FIX/tests/fn-trace.sh" --junit "$BATS_TEST_TMPDIR/junit" "$BATS_TEST_TMPDIR/notrace"
  assert_failure 1
  assert_output ''
  [[ "$stderr" == *"no trace file in "* ]]
  # A JUnit with no passed file is a lost upload: no map, so the newest stays the last good one.
  mkdir "$BATS_TEST_TMPDIR/nojunit"
  run --separate-stderr "$FIX/tests/fn-trace.sh" --junit "$BATS_TEST_TMPDIR/nojunit" "$TRACE"
  assert_failure 1
  [[ "$stderr" == *"no test file passed"* ]]
}

@test "with the map a change to a traced function picks the tests that ran it; without, the read picks by verb" {
  fix_init
  fix_map >"$BATS_TEST_TMPDIR/map"
  sed -i 's/echo land/echo landed/' "$FIX/.local/src/fleet-dispatch/lib/start.sh"
  fix_commit land
  PICK_FN_MAP="$BATS_TEST_TMPDIR/map" run --separate-stderr "$FIX/tests/pick.sh" unit HEAD~1
  assert_success
  # run_land.bats ran land_brief; doc.bats reads lib/*.sh as text, which no trace shows.
  assert_output "$(printf '%s\n' unit/fleet_dispatch/doc.bats unit/fleet_dispatch/run_land.bats)"
  [[ "$stderr" == *"the function trace map"*"speaks for the change to 1 traced files"* ]]
  # The negative control: the read alone takes both tests that run the verb.
  run --separate-stderr "$FIX/tests/pick.sh" unit HEAD~1
  assert_success
  assert_line unit/fleet_dispatch/run_land.bats
  assert_line unit/fleet_dispatch/run_plain.bats
}

@test "a function changed since the map that calls a changed one joins it; a test changed since the map is judged by the read" {
  fix_init
  fix_map >"$BATS_TEST_TMPDIR/map"
  # On the base, after the trace: cmd_status calls land_brief too, and run_plain.bats changed.
  sed -i 's/^  status_line$/  status_line; land_brief/' "$FIX/.local/src/fleet-dispatch/fleet-dispatch"
  printf '# changed\n' >>"$FIX/tests/unit/fleet_dispatch/run_plain.bats"
  fix_commit after-trace
  sed -i 's/echo land/echo landed/' "$FIX/.local/src/fleet-dispatch/lib/start.sh"
  fix_commit land
  PICK_FN_MAP="$BATS_TEST_TMPDIR/map" run --separate-stderr "$FIX/tests/pick.sh" unit HEAD~1
  assert_success
  assert_line unit/fleet_dispatch/run_land.bats
  assert_line unit/fleet_dispatch/status.bats
  assert_line unit/fleet_dispatch/run_plain.bats
  refute_line unit/other.bats
  [[ "$stderr" == *"1 of the tier's files changed since the trace or were not traced"* ]]
}

@test "a function the map lacks leaves the whole change to the read" {
  fix_init
  fix_map >"$BATS_TEST_TMPDIR/map"
  printf 'land_more() {\n  land_brief\n}\n' >>"$FIX/.local/src/fleet-dispatch/lib/start.sh"
  sed -i 's/echo land/echo landed/' "$FIX/.local/src/fleet-dispatch/lib/start.sh"
  fix_commit new-function
  PICK_FN_MAP="$BATS_TEST_TMPDIR/map" run --separate-stderr "$FIX/tests/pick.sh" unit HEAD~1
  assert_success
  assert_line unit/fleet_dispatch/run_plain.bats
  [[ "$stderr" == *"cannot speak for this change (land_more in .local/src/fleet-dispatch/lib/start.sh is not in the map)"* ]]
}

@test "a script outside the scope that changed since the map to call into it has its tests judged by the read" {
  fix_init
  mkdir -p "$FIX/.local/bin"
  printf '#!/usr/bin/env bash\necho wrap\n' >"$FIX/.local/bin/wrap"
  chmod +x "$FIX/.local/bin/wrap"
  printf '@test "w" {\n  run "$BATS_TEST_DIRNAME/../../.local/bin/wrap"\n}\n' >"$FIX/tests/unit/wrap.bats"
  git -C "$FIX" add -A && fix_commit wrap
  BATS_TEST_FILENAME="$FIX/tests/unit/wrap.bats" PICK_TRACE_ROOT=$FIX PICK_TRACE_DIR=$TRACE \
    BASH_ENV="$FIX/tests/helpers/fn-trace/hook.bash" "$FIX/.local/bin/wrap" >/dev/null
  fix_map >"$BATS_TEST_TMPDIR/map"
  # The negative control: wrap changed since the map, but names nothing the change reaches.
  sed -i 's/echo wrap/echo wrapped/' "$FIX/.local/bin/wrap"
  fix_commit after-trace
  sed -i 's/echo land/echo landed/' "$FIX/.local/src/fleet-dispatch/lib/start.sh"
  fix_commit land
  PICK_FN_MAP="$BATS_TEST_TMPDIR/map" run --separate-stderr "$FIX/tests/pick.sh" unit HEAD~1
  assert_success
  refute_line unit/wrap.bats
  # On the base, after the trace: wrap now sources start.sh and calls land_brief, which the trace never
  # saw it do; the read picks a test that runs a sourcer calling a touched function.
  git -C "$FIX" reset -q --hard HEAD~1
  printf '. "$(dirname "$0")/../src/fleet-dispatch/lib/start.sh"\nland_brief\n' >>"$FIX/.local/bin/wrap"
  fix_commit wrap-lands
  sed -i 's/echo land/echo landed/' "$FIX/.local/src/fleet-dispatch/lib/start.sh"
  fix_commit land
  PICK_FN_MAP="$BATS_TEST_TMPDIR/map" run --separate-stderr "$FIX/tests/pick.sh" unit HEAD~1
  assert_success
  assert_line unit/wrap.bats
  assert_line unit/fleet_dispatch/run_land.bats
  refute_line unit/fleet_dispatch/run_plain.bats
  [[ "$stderr" == *"changed since the function trace map and naming what the change reaches: .local/bin/wrap;"* ]]
  [[ "$stderr" == *"1 run a file changed since it, judged by the read too"* ]]
  # A test the trace saw run the changed function keeps that hit when it also runs such a file, even
  # where the read does not tie the file to the change (wrap runs the tool by name, which the read
  # does not follow): the map, given a call line for wrap.bats, picks it with wrap so changed.
  git -C "$FIX" reset -q --hard HEAD~2
  printf 'fleet-dispatch run --land\n' >>"$FIX/.local/bin/wrap"
  fix_commit wrap-runs
  sed -i 's/echo land/echo landed/' "$FIX/.local/src/fleet-dispatch/lib/start.sh"
  fix_commit land
  PICK_FN_MAP="$BATS_TEST_TMPDIR/map" run --separate-stderr "$FIX/tests/pick.sh" unit HEAD~1
  assert_success
  refute_line unit/wrap.bats
  printf 'C\tunit/wrap.bats\t.local/src/fleet-dispatch/lib/start.sh\tland_brief\n' >>"$BATS_TEST_TMPDIR/map"
  PICK_FN_MAP="$BATS_TEST_TMPDIR/map" run --separate-stderr "$FIX/tests/pick.sh" unit HEAD~1
  assert_success
  assert_line unit/wrap.bats
}

@test "a comment or a path into the tool's config, added since the map outside the scope, is no call into it" {
  fix_init
  mkdir -p "$FIX/.local/bin"
  printf '#!/usr/bin/env bash\necho wrap\n' >"$FIX/.local/bin/wrap"
  chmod +x "$FIX/.local/bin/wrap"
  printf '@test "w" {\n  run "$BATS_TEST_DIRNAME/../../.local/bin/wrap"\n}\n' >"$FIX/tests/unit/wrap.bats"
  git -C "$FIX" add -A && fix_commit wrap
  BATS_TEST_FILENAME="$FIX/tests/unit/wrap.bats" PICK_TRACE_ROOT=$FIX PICK_TRACE_DIR=$TRACE \
    BASH_ENV="$FIX/tests/helpers/fn-trace/hook.bash" "$FIX/.local/bin/wrap"
  fix_map >"$BATS_TEST_TMPDIR/map"
  printf '  # fleet-dispatch reads it\ntrue  # as fleet-dispatch does\ncat "$HOME/.config/fleet-dispatch/classes.json"\n' >>"$FIX/.local/bin/wrap"
  fix_commit after-trace
  sed -i 's/echo land/echo landed/' "$FIX/.local/src/fleet-dispatch/lib/start.sh"
  fix_commit land
  PICK_FN_MAP="$BATS_TEST_TMPDIR/map" run --separate-stderr "$FIX/tests/pick.sh" unit HEAD~1
  assert_success
  assert_output "$(printf '%s\n' unit/fleet_dispatch/doc.bats unit/fleet_dispatch/run_land.bats)"
  [[ "$stderr" != *"naming what the change reaches"* ]]
  # The negative control: the tool's own path on a line of code. The read then judges wrap.bats, and it does
  # not follow a script that runs the tool (the test above), so the line on stderr is what shows it counted.
  git -C "$FIX" reset -q --hard HEAD~1
  printf '"$HOME/.local/src/fleet-dispatch/fleet-dispatch" status\n' >>"$FIX/.local/bin/wrap"
  fix_commit wrap-runs
  sed -i 's/echo land/echo landed/' "$FIX/.local/src/fleet-dispatch/lib/start.sh"
  fix_commit land
  PICK_FN_MAP="$BATS_TEST_TMPDIR/map" run --separate-stderr "$FIX/tests/pick.sh" unit HEAD~1
  assert_success
  [[ "$stderr" == *"naming what the change reaches: .local/bin/wrap;"* ]]
}

@test "a .bash file changed since the map marks the tests that load it, straight or through another, and not its whole folder" {
  local d
  fix_init
  d=$FIX/tests/unit/fleet_dispatch
  printf ': one\n' >"$d/leaf.bash"
  printf "load 'leaf'\n" >"$d/mid.bash"
  sed -i "1i load 'mid'" "$d/run_plain.bats"
  sed -i "1i load \"\$BATS_TEST_DIRNAME/leaf\"" "$d/run_land.bats"
  sed -i '1i load "$WHICH"' "$d/doc.bats"
  git -C "$FIX" add -A && fix_commit libs
  . "$BATS_TEST_DIRNAME/../../.local/lib/test-pick.sh"
  . "$BATS_TEST_DIRNAME/../pick-trace.sh"
  _TEST_PICK_REPO=$FIX
  _test_pick_trace_tests >"$BATS_TEST_TMPDIR/before"
  printf ': two\n' >"$d/leaf.bash"
  fix_commit leaf
  # run_land loads leaf, run_plain through mid, doc a name it builds; status names none.
  run bash -c 'comm -13 "$1" - | cut -f1' _ "$BATS_TEST_TMPDIR/before" < <(_test_pick_trace_tests)
  assert_output "$(printf '%s\n' unit/fleet_dispatch/doc.bats unit/fleet_dispatch/run_land.bats unit/fleet_dispatch/run_plain.bats)"
}

@test "a function or a script changed since the map to call an unchanged function that calls a changed one has its tests picked" {
  fix_init
  # outer calls land_brief and is in the map; wrap sources start.sh, and its test is traced, calling nothing.
  printf 'outer() {\n  land_brief\n}\n' >>"$FIX/.local/src/fleet-dispatch/lib/start.sh"
  mkdir -p "$FIX/.local/bin"
  printf '#!/usr/bin/env bash\n. "$(dirname "$0")/../src/fleet-dispatch/lib/start.sh"\n' >"$FIX/.local/bin/wrap"
  chmod +x "$FIX/.local/bin/wrap"
  printf '@test "w" {\n  run "$BATS_TEST_DIRNAME/../../.local/bin/wrap"\n}\n' >"$FIX/tests/unit/wrap.bats"
  git -C "$FIX" add -A && fix_commit outer
  BATS_TEST_FILENAME="$FIX/tests/unit/wrap.bats" PICK_TRACE_ROOT=$FIX PICK_TRACE_DIR=$TRACE \
    BASH_ENV="$FIX/tests/helpers/fn-trace/hook.bash" "$FIX/.local/bin/wrap"
  fix_map >"$BATS_TEST_TMPDIR/map"
  # On the base, after the trace: wrap and cmd_status each call outer, which did not change.
  printf 'outer\n' >>"$FIX/.local/bin/wrap"
  sed -i 's/^  status_line$/  status_line; outer/' "$FIX/.local/src/fleet-dispatch/fleet-dispatch"
  fix_commit after-trace
  sed -i 's/echo land/echo landed/' "$FIX/.local/src/fleet-dispatch/lib/start.sh"
  fix_commit land
  PICK_FN_MAP="$BATS_TEST_TMPDIR/map" run --separate-stderr "$FIX/tests/pick.sh" unit HEAD~1
  assert_success
  assert_line unit/wrap.bats
  assert_line unit/fleet_dispatch/status.bats
  assert_line unit/fleet_dispatch/run_land.bats
  refute_line unit/fleet_dispatch/run_plain.bats
  [[ "$stderr" == *"naming what the change reaches: .local/bin/wrap;"* ]]
}

@test "a map more than three days older than the base, or whose commit the checkout lacks, leaves the change to the read" {
  fix_init
  fix_map >"$BATS_TEST_TMPDIR/map"
  GIT_COMMITTER_DATE="$(date -d '+4 days' -R)" git -C "$FIX" -c user.name=t -c user.email=t@t commit -q --allow-empty -m later
  sed -i 's/echo land/echo landed/' "$FIX/.local/src/fleet-dispatch/lib/start.sh"
  fix_commit land
  PICK_FN_MAP="$BATS_TEST_TMPDIR/map" run --separate-stderr "$FIX/tests/pick.sh" unit HEAD~1
  assert_success
  assert_line unit/fleet_dispatch/run_plain.bats
  [[ "$stderr" == *"cannot speak for this change (the map is 4 days older than the base, over the 3-day limit)"* ]]
  sed -i "1s/.*/# fn-trace $(printf '0%.0s' {1..40})/" "$BATS_TEST_TMPDIR/map"
  PICK_FN_MAP="$BATS_TEST_TMPDIR/map" PICK_FN_MAP_DAYS=9 run --separate-stderr "$FIX/tests/pick.sh" unit HEAD~1
  assert_success
  assert_line unit/fleet_dispatch/run_plain.bats
  [[ "$stderr" == *"cannot speak for this change (the map's commit 0000000000000000000000000000000000000000 is not in this checkout)"* ]]
}

@test "a helper bigger than a pipe buffer that names the changed file early still picks its directory's tests" {
  # grep -q on a pipe stops reading at line 1, and under pipefail the writer's SIGPIPE read as no match
  # (code-review on ar-9956).
  FIX_BIG=1 fix_init
  fix_map >"$BATS_TEST_TMPDIR/map"
  sed -i 's/echo land/echo landed/' "$FIX/.local/src/fleet-dispatch/lib/start.sh"
  fix_commit land
  PICK_FN_MAP="$BATS_TEST_TMPDIR/map" run --separate-stderr "$FIX/tests/pick.sh" unit HEAD~1
  assert_success
  assert_line unit/fleet_dispatch/run_plain.bats
  assert_line unit/fleet_dispatch/status.bats
  refute_line unit/other.bats
}

@test "a top-level statement changed since the map is read only when it names a function the change reaches" {
  fix_init
  fix_map >"$BATS_TEST_TMPDIR/map"
  # After the trace: a new default and a changed status arm, which name no function the change reaches.
  sed -i 's/^case /: "${FD_MODE:=plain}"   # mode, land_brief reads none\ncase /; s/^  status) cmd_status ;;$/  status) shift; cmd_status "$@" ;;/' "$FIX/.local/src/fleet-dispatch/fleet-dispatch"
  fix_commit after-trace
  sed -i 's/echo land/echo landed/' "$FIX/.local/src/fleet-dispatch/lib/start.sh"
  fix_commit land
  PICK_FN_MAP="$BATS_TEST_TMPDIR/map" run --separate-stderr "$FIX/tests/pick.sh" unit HEAD~1
  assert_success
  assert_output "$(printf '%s\n' unit/fleet_dispatch/doc.bats unit/fleet_dispatch/run_land.bats)"
  [[ "$stderr" == *"speaks for the change to 1 traced files"* ]]
  # The negative control: a new arm that calls land_brief.
  sed -i 's/^esac$/  land) land_brief ;;\nesac/' "$FIX/.local/src/fleet-dispatch/fleet-dispatch"
  fix_commit land-arm
  sed -i 's/echo landed/echo landed again/' "$FIX/.local/src/fleet-dispatch/lib/start.sh"
  fix_commit land-again
  PICK_FN_MAP="$BATS_TEST_TMPDIR/map" run --separate-stderr "$FIX/tests/pick.sh" unit HEAD~1
  assert_success
  assert_line unit/fleet_dispatch/run_plain.bats
  [[ "$stderr" == *"cannot speak for this change (a top-level statement of .local/src/fleet-dispatch/fleet-dispatch changed since the map and names land_brief)"* ]]
}

@test "a changed top-level statement that can stop the script, or a moved one, has every statement read" {
  local change
  # After the map: a guard that ends the script before the arms through exit, one through a function
  # of the scope that exits, and the land arm moved ahead of the run arm. None names a reached function.
  for change in 's/^case /[ -z "${FD_OFF:-}" ] || exit 0\ncase /' 's/^case /[ -z "${FD_OFF:-}" ] || die off\ncase /' \
    '/^  land) land_brief ;;$/d; s/^  run) /  land) land_brief ;;\n  run) /'; do
    rm -rf "$BATS_TEST_TMPDIR/repo" "$BATS_TEST_TMPDIR/trace"
    fix_init
    sed -i 's/^esac$/  land) land_brief ;;\nesac/' "$FIX/.local/src/fleet-dispatch/fleet-dispatch"
    printf 'die() {\n  echo "$*" >&2\n  exit 1\n}\n' >>"$FIX/.local/src/fleet-dispatch/lib/start.sh"
    fix_commit land-arm
    fix_map >"$BATS_TEST_TMPDIR/map"
    sed -i "$change" "$FIX/.local/src/fleet-dispatch/fleet-dispatch"
    fix_commit change
    sed -i 's/echo land/echo landed/' "$FIX/.local/src/fleet-dispatch/lib/start.sh"
    fix_commit land
    PICK_FN_MAP="$BATS_TEST_TMPDIR/map" run --separate-stderr "$FIX/tests/pick.sh" unit HEAD~1
    assert_success
    assert_line unit/fleet_dispatch/run_plain.bats
    [[ "$stderr" == *"(a top-level statement of .local/src/fleet-dispatch/fleet-dispatch changed since the map and names land_brief)"* ]]
  done
}

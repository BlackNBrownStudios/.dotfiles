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
# tests/run-bats.sh FN_TRACE sets it up.
fix_init() {
  local t
  FIX="$(cd "$BATS_TEST_TMPDIR" && pwd -P)/repo" TRACE="$BATS_TEST_TMPDIR/trace"
  mkdir -p "$FIX/tests/unit/fleet_dispatch" "$FIX/tests/helpers/fn-trace" "$FIX/.local/lib" "$FIX/.local/src/fleet-dispatch/lib" "$TRACE"
  cp "$SUBJECT" "$BATS_TEST_DIRNAME/../fn-trace.sh" "$FIX/tests/"
  cp "$BATS_TEST_DIRNAME/../helpers/fn-trace/hook.bash" "$FIX/tests/helpers/fn-trace/"
  cp "$BATS_TEST_DIRNAME/../../.local/lib/test-pick.sh" "$BATS_TEST_DIRNAME/../../.local/lib/uncomment.sh" "$FIX/.local/lib/"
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
  git -C "$FIX" init -q -b main
  git -C "$FIX" add -A
  git -C "$FIX" -c user.name=t -c user.email=t@t commit -qm base
  for t in fleet_dispatch/run_land:"run --land" fleet_dispatch/run_plain:run fleet_dispatch/status:status fleet_dispatch/doc: other:; do
    # shellcheck disable=SC2086 # the verb and its flag are two words
    BATS_TEST_FILENAME="$FIX/tests/unit/${t%%:*}.bats" PICK_TRACE_ROOT=$FIX PICK_TRACE_DIR=$TRACE \
      BASH_ENV="$FIX/tests/helpers/fn-trace/hook.bash" bash -c '[ -z "$1" ] || "$0" $1' "$FIX/.local/src/fleet-dispatch/fleet-dispatch" "${t#*:}"
  done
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

@test "the map has each traced test's calls, each scope function's sum, and marks a test it cannot see into" {
  fix_init
  printf '@test "e" {\n  env -i fleet-dispatch status\n}\n' >"$FIX/tests/unit/fleet_dispatch/blind.bats"
  git -C "$FIX" add -A && fix_commit blind
  : >"$TRACE/unit%fleet_dispatch%blind.bats.trace"
  run --separate-stderr "$FIX/tests/fn-trace.sh" "$TRACE"
  assert_success
  assert_line "# fn-trace $(git -C "$FIX" rev-parse HEAD)"
  assert_line "C"$'\t'"unit/fleet_dispatch/run_land.bats"$'\t'".local/src/fleet-dispatch/lib/start.sh"$'\t'"land_brief"
  refute_line "C"$'\t'"unit/fleet_dispatch/run_plain.bats"$'\t'".local/src/fleet-dispatch/lib/start.sh"$'\t'"land_brief"
  assert_line -p "F"$'\t'".local/src/fleet-dispatch/lib/start.sh"$'\t'"land_brief"$'\t'
  assert_line -p "F"$'\t'".local/src/fleet-dispatch/fleet-dispatch"$'\t'"(top)"$'\t'
  assert_line "T"$'\t'"unit/fleet_dispatch/blind.bats"$'\t'"-"
  refute_line "T"$'\t'"unit/other.bats"$'\t'"-"
}

@test "with the map a change to a traced function picks the tests that ran it; without, the read picks by verb" {
  fix_init
  "$FIX/tests/fn-trace.sh" "$TRACE" >"$BATS_TEST_TMPDIR/map"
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
  "$FIX/tests/fn-trace.sh" "$TRACE" >"$BATS_TEST_TMPDIR/map"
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
  "$FIX/tests/fn-trace.sh" "$TRACE" >"$BATS_TEST_TMPDIR/map"
  printf 'land_more() {\n  land_brief\n}\n' >>"$FIX/.local/src/fleet-dispatch/lib/start.sh"
  sed -i 's/echo land/echo landed/' "$FIX/.local/src/fleet-dispatch/lib/start.sh"
  fix_commit new-function
  PICK_FN_MAP="$BATS_TEST_TMPDIR/map" run --separate-stderr "$FIX/tests/pick.sh" unit HEAD~1
  assert_success
  assert_line unit/fleet_dispatch/run_plain.bats
  [[ "$stderr" == *"cannot speak for this change (land_more in .local/src/fleet-dispatch/lib/start.sh is not in the map)"* ]]
}

@test "a top-level statement changed since the map is read only when it names a function the change reaches" {
  fix_init
  "$FIX/tests/fn-trace.sh" "$TRACE" >"$BATS_TEST_TMPDIR/map"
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

@test "a changed top-level statement that can stop the script has every statement read" {
  fix_init
  sed -i 's/^esac$/  land) land_brief ;;\nesac/' "$FIX/.local/src/fleet-dispatch/fleet-dispatch"
  fix_commit land-arm
  "$FIX/tests/fn-trace.sh" "$TRACE" >"$BATS_TEST_TMPDIR/map"
  # After the map: a guard that ends the script before the arms, which names no function.
  sed -i 's/^case /[ -z "${FD_OFF:-}" ] || exit 0\ncase /' "$FIX/.local/src/fleet-dispatch/fleet-dispatch"
  fix_commit guard
  sed -i 's/echo land/echo landed/' "$FIX/.local/src/fleet-dispatch/lib/start.sh"
  fix_commit land
  PICK_FN_MAP="$BATS_TEST_TMPDIR/map" run --separate-stderr "$FIX/tests/pick.sh" unit HEAD~1
  assert_success
  assert_line unit/fleet_dispatch/run_plain.bats
  [[ "$stderr" == *"(a top-level statement of .local/src/fleet-dispatch/fleet-dispatch changed since the map and names land_brief)"* ]]
}

# shellcheck shell=bash
# test-pick.sh - which fast-tier test files a change can affect: tests/pick.sh (the PR gate)
# picks by it, and fleet-bench's hold check (src/fleet/src/bench/native/reds/hold.rs) reads a merge's
# "area tests" by the same judge with these settings (the fleet crate's build.rs reads them here).

# The judge is agent-core's `pick files` (fleet::test_pick, plan plesa-wlak-me-through-expressive-hamster
# P214): which test a change picks, and why each reading drops what it drops, is that module's doc. It
# builds the per-change state (agent_core::pick::state) once a call and reads every test against it.

_TEST_PICK_REPO="$(git -C "$(dirname "$(readlink -f "${BASH_SOURCE[0]}")")" rev-parse --show-toplevel 2>/dev/null || echo .)"
# shellcheck source=uncomment.sh
. "$(dirname "$(readlink -f "${BASH_SOURCE[0]}")")/uncomment.sh"

# The shared harness, what every test loads: sandbox.bash, suite_home.bash (each tier's setup_suite sources
# it), the trace hook run-bats.sh hands every bash, vendor, the basic fixture sandbox_init seeds, the
# Makefile and run-bats.sh. A change to it picks every file, and pick.sh runs the whole tier for it. Any
# other file under tests/helpers picks what it reaches (tests/pick.sh's _test_pick_helpers). Why: all of tests/helpers
# counted, so a stub or a helper four files load ran the whole unit tier, 13 of 119 wide PR runs on
# 2026-12-17 (ar-10251).
TEST_PICK_HARNESS_RE='^tests/(helpers/(sandbox|suite_home)\.bash$|helpers/fn-trace/|vendor/|fixtures/basic/|Makefile$|run-bats\.sh$)'

# A tool's entry point, `.local/src/<tool>/<tool>`, which pick-trace.sh reads too.
_TEST_PICK_ENTRY_RE='^\.local/src/([^/]+)/\1$'
_TEST_PICK_HOT=${_TEST_PICK_HOT:-40} # mechanism: the fan-out past which a full call closure picks most of the tier, set by measuring it
# The largest script the one-level hop reads: session_send.bats names a git-ignored 28 MB binary,
# and pick.sh ui spun on it for hours (ar-6686).
_TEST_PICK_HOP_MAX=${_TEST_PICK_HOP_MAX:-1048576}

# _test_pick_files <changed> [<test>]: `agent-core pick files` for this repo, read from TEST_PICK_BASE.
_test_pick_files() {
  pick_core files "$_TEST_PICK_REPO" "${TEST_PICK_BASE-}" "$_TEST_PICK_HOT" "$_TEST_PICK_HOP_MAX" \
    "$TEST_PICK_HARNESS_RE" "$_TEST_PICK_ENTRY_RE" "$@"
}
# Rust or bash: Bash: glue, a sourced helper over outside programs, paths or conf text, with no store logic | carried by: stays | system: dispatch

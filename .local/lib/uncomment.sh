#!/usr/bin/env bash
# uncomment.sh - uncomment: stdin to stdout without shell or YAML comments: whole comment lines,
# and the tail of a line from a `#` that starts a word outside quotes (`"issue #12" | agentctl add`
# keeps its name). A line whose quotes do not close keeps its tail. Sourced by test-pick.sh (a code
# line ending "so no pass asks fleet-bench for canaries" picked ten fleet_dispatch*.bats files for a
# fleet-bench change, #3104, ar-3036) and release-state (a `runs-on:` line's trailing note naming
# home-config flagged gungan's tests.yml as a deploy, ar-5591).
# The read is agent-core's `pick uncomment` (agent_core::pick, plan plesa-wlak-me-through-expressive-hamster
# P199), the agent-core beside this lib (its checkout's .local/bin link), never one on PATH; pick_core runs
# any `agent-core pick` verb so (test-pick.sh's span readers and pick-trace.sh's sums too, P211, the source graph and the trace map's read, P212, and test-pick.sh's per-change state, P213). One that
# is not built exits 127 with the build command, and an older one 64 on a verb it lacks. So a missing or
# older build never reads every file as empty, every caller takes a failed read as an over-read:
# tests/pick.sh and _test_pick_helpers run the whole tier, test_picked and _test_pick_calls take it as a
# hit, `pick touched` as the whole file, and release-state's workflow_code keeps
# the raw file.
_UNCOMMENT_CORE="$(dirname "$(readlink -f "${BASH_SOURCE[0]}")")/../bin/agent-core"
pick_core() {
  [ -x "$_UNCOMMENT_CORE" ] || { echo "pick_core: $_UNCOMMENT_CORE is not built; build it: cargo build --release --manifest-path ${_UNCOMMENT_CORE%/*/*}/src/fleet/Cargo.toml --bin agent-core" >&2; return 127; }
  "$_UNCOMMENT_CORE" pick "$@"
}
uncomment() { pick_core uncomment; }

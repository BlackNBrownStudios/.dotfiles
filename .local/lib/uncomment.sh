#!/usr/bin/env bash
# uncomment.sh - uncomment: stdin to stdout without shell or YAML comments: whole comment lines,
# and the tail of a line from a `#` that starts a word outside quotes (`"issue #12" | agentctl add`
# keeps its name). A line whose quotes do not close keeps its tail. Sourced by test-pick.sh (a code
# line ending "so no pass asks fleet-bench for canaries" picked ten fleet_dispatch*.bats files for a
# fleet-bench change, #3104, ar-3036) and release-state (a `runs-on:` line's trailing note naming
# home-config flagged gungan's tests.yml as a deploy, ar-5591).
# The read is agent-core's `pick uncomment` (agent_core::pick, plan plesa-wlak-me-through-expressive-hamster
# P199), the agent-core beside this lib (its checkout's .local/bin link), never one on PATH. One that is
# not built exits 127 with the build command. So a missing or older build never reads every file as
# empty, tests/pick.sh checks that it runs first (else it runs the whole tier) and test_picked takes
# a failed read as a hit. release-state runs from the main checkout, whose bash and build
# dotfiles-autopull moves together, and each failed read says so on stderr.
_UNCOMMENT_CORE="$(dirname "$(readlink -f "${BASH_SOURCE[0]}")")/../bin/agent-core"
uncomment() {
  [ -x "$_UNCOMMENT_CORE" ] || { echo "uncomment: $_UNCOMMENT_CORE is not built; build it: cargo build --release --manifest-path ${_UNCOMMENT_CORE%/*/*}/src/fleet/Cargo.toml --bin agent-core" >&2; return 127; }
  "$_UNCOMMENT_CORE" pick uncomment
}

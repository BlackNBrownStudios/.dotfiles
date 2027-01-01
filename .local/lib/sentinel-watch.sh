# shellcheck shell=bash
# This file is SOURCED, never executed, so it carries a shell directive rather
# than a shebang (SC2148).
#
# sentinel-watch.sh -- how a READER judges a sentinel watch's freshness.
#
# The writer is watch-companion-loop (private overlay): it stores the verdict in
# ~/.local/state/watch-companion/<name>.state and the poll time in <name>.lastrun.
# Only the fleet lease holder polls; it pushes the whole dir to every peer after
# each pass (a `.holder` file names it there), so a reader on any machine reads
# this same path and gets the holder's verdicts.
# A dead sentinel leaves every .state frozen at its last value, so a reader that
# trusts .state alone shows an unpolled OK as green. Every reader that shows a
# watch (fleet-view, fleet-triage triage and health) asks this file instead of keeping
# its own copy of the rule; agent-mqtt-publish (Rust) calls src/bench/watch.rs in process.

# The dir every reader reads the verdicts from (above); a test points it at a sandbox.
WATCH_STATE_DIR="${WATCH_STATE_DIR:-$HOME/.local/state/watch-companion}"

# The rules (interval grammar, staleness, trip level, red lines, quarantine cover) are fleet-bench's
# (src/bench/watch.rs); watch_uncovered is one call, by the binary beside this lib, so a reader
# on any machine runs the one build dotfiles-autopull keeps. A call that failed (no build, or one that
# predates the op) is status 2, said on stderr, so a reader can tell "all covered" from "could not read" (ar-8863).
_WATCH_BIN="$(dirname "$(readlink -f "${BASH_SOURCE[0]}")")/../bin/fleet-bench"
_watch_store() {
  local rc=0
  "$_WATCH_BIN" store "$@" || rc=$?
  [ "$rc" -le 1 ] && return "$rc"
  printf 'sentinel-watch: fleet-bench store %s failed (status %s)\n' "$1" "$rc" >&2
  return 2
}

# A quarantine is one record for the whole fleet, in the store every machine clones (`~/.agent`,
# store-sync), never beside a machine's watch state: Sentinel runs on whichever machine holds the
# fleet lease, and a copy kept on the old holder was lost at each handover (ar-7628).
# <name>.quarantine is one line `UNTIL OWNER AT WHY...` (UNTIL and AT epochs), <name>.quarantine.covers
# the evidence it was taken on and <name>.quarantine.taken the epoch it was last taken; an empty file is no quarantine (an end truncates it, since a delete on
# one machine against a renewal on another stops the store's merge). watch-companion-loop writes them
# and reads SENTINEL_QUARANTINE the same way.
# watch_quarantine_dir -> that directory.
# shellcheck source=agent-store.sh
. "$(dirname "$(readlink -f "${BASH_SOURCE[0]}")")/agent-store.sh"
watch_quarantine_dir() { local d; d="${SENTINEL_QUARANTINE:-$(store_dir quarantine)}" || return 2; printf '%s' "$d"; }

# watch_uncovered <state dir> <name> -> each red line of the watch's evidence (<state dir>/<name>.out,
# this machine's probe output: each RED line, else a vendor-check's worst rows, else its last line)
# whose key (a leading timestamp dropped, each number N) no red line of <name>.quarantine.covers has,
# so a reordered line or a new timestamp is still covered. Nothing for a quarantine with no covers, or
# covers that name no red (one taken before them, or on no evidence): it covers whatever is red.
# Exit 2 when it could not compare (no quarantine dir, or the store call failed): its empty output is
# then no proof every red is covered, and watch-companion-loop's quarantine does not hold (ar-9547).
watch_uncovered() {
  local q
  q="$(watch_quarantine_dir)" || return 2
  _watch_store watch-uncovered "$1" "$2" --quarantine "$q"
}

# Rust or bash: Bash: glue, a sourced helper over outside programs, paths or conf text, with no store logic | carried by: stays | system: telemetry

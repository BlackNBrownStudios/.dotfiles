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
# watch (fleet.sh, fleet-triage triage and health, agent-mqtt-publish ->
# Prometheus) asks this file instead of keeping its own copy of the rule.

# The dir every reader reads the verdicts from (above); a test points it at a sandbox.
WATCH_STATE_DIR="${WATCH_STATE_DIR:-$HOME/.local/state/watch-companion}"

# The rules (interval grammar, staleness, trip level, red lines, quarantine cover) are fleet-bench's
# (src/bench/watch.rs); each function here is one call, by the binary beside this lib, so a reader
# on any machine runs the one build dotfiles-autopull keeps. A test's false is status 1; a call that
# failed (no build, or one that predates the op) is status 2, said on stderr, so a reader can tell
# "not stale" from "could not read". A reader keeps the three apart (ar-8863): 2 is UNKNOWN, never fresh,
# unquarantined or normal (fleet.sh shows UNKNOWN, agent-mqtt-publish sends null, fleet-bench health reads
# UNKNOWN as ERROR), so `watch_x && flag=...` alone is wrong for a reader.
_WATCH_BIN="$(dirname "$(readlink -f "${BASH_SOURCE[0]}")")/../bin/fleet-bench"
_watch_store() {
  local rc=0
  "$_WATCH_BIN" store "$@" || rc=$?
  [ "$rc" -le 1 ] && return "$rc"
  printf 'sentinel-watch: fleet-bench store %s failed (status %s)\n' "$1" "$rc" >&2
  return 2
}

# watch_trip_level <manifest> <state dir> -> low|normal|high|urgent: the level of the trip now on, from
# the `<name>.level` file watch-companion-loop writes off a probe's `page:` line (alertmanager-fleet:
# the highest level its firing alerts map to), else the manifest's `severity:` (normal when missing or
# a word `sentinel-manifest validate` refuses). Read only while the state is TRIP (the loop drops the
# file at any other state), so a reader's priority for a warning-only trip is not the fixed fallback.
watch_trip_level() { _watch_store watch-level "$1" "$2"; }

# watch_is_stale <manifest> <lastrun-epoch> [now] -> exit 0 when the last poll is older than three
# poll intervals (`interval:`, watch-companion-loop's grammar and 300s default). A missing or
# non-numeric lastrun is NOT stale: the watch was never polled, and its state says so.
watch_is_stale() { _watch_store watch-stale "$1" "${2:-}" "${3:-}"; }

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
# watch_dir -> the watch manifests' directory, <name>.yaml (.yaml.paused while paused): $WATCH_DIR, else the watches store.
watch_dir() { local d; d="${WATCH_DIR:-$(store_dir watches)}" || return 2; printf '%s' "$d"; }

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

# watch_quarantined <state dir> <name> [now] -> exit 0 while a quarantine holds: <name>.quarantine's
# UNTIL is ahead of now and every red line the watch names now (<state dir>/<name>.out) is one it
# covers (ar-3916). A quarantined red counts as a warning, not red; past UNTIL, or once it names a red
# the quarantine was not taken on, it reads red again. A reading with a `source held: ` line (its probe's
# source is stale only because a hold stops the runner that writes it, ar-11648) holds the same way.
watch_quarantined() {
  local q
  q="$(watch_quarantine_dir)" || return 2   # not "not quarantined": the dir could not be read
  _watch_store watch-quarantined "$1" "$2" "${3:-}" --quarantine "$q"
}
# Rust or bash: Bash: glue, a sourced helper over outside programs, paths or conf text, with no store logic | carried by: stays | system: telemetry

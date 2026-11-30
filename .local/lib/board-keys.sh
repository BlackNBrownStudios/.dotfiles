# shellcheck shell=bash
# This file is SOURCED, never executed.
#
# board-keys.sh - the title prefixes fleet-bench keys its board rows by, one ERE.
#
#   BOARD_KEY_ERE   matches the start of a row's text (no checkbox) when fleet-bench filed it by a
#                   key. Group 1 is the key (a runner's carries the space after `is`). board_upsert
#                   finds a row by its key to refresh or reopen it; triage_retire closes the watch,
#                   alert, hold, logs and unit rows by theirs once their red is gone, and leaves the
#                   red, runner and lesson ones to board_upsert.
#   WATCH_ROW_ERE   a manifest's `row: <type>(<area>)` value (fleet-bench watch_row; sentinel-manifest
#                   ROW_SHAPE is its Python twin). WATCH_ROW_RESERVED_ERE: the prefixes other row kinds
#                   own (triage_retire closes each on its own signal), which a `row:` may not take.
#   WATCH_KEY_ERE   a watch red's title, in either shape: `check(watch): <name> ...` (triage files
#                   `tripped since`; items and fixtures carry shorter ones), or, for a manifest with a
#                   `row:`, `<type>(<area>): <name> flipped red <day>`, whose day makes each trip its own
#                   row (ar-6249). Group 2 or 3 is the name.
#   key_watch <text>  the watch a row key or title names, by WATCH_KEY_ERE; status 1 for any other.
#                   The one parser: fleet-bench, lib/watch-item.sh, fleet-dispatch and fleet-shepherd
#                   read a red's watch through it.
#
# Readers: fleet-bench; agentctl-inbox-triage, whose plain --backlog pass leaves these rows
# alone, since a rewritten prefix is a row fleet-bench can neither refresh nor close (ar-2482: 54
# rows lost theirs on 2026-11-15); and fleet-dispatch, whose skip exits leave a keyed row's lane to
# fleet-bench triage's route (ar-6265). A new key shape in fleet-bench is added here;
# tests/unit/fleet_bench.bats checks each shape's key. The ERE is POSIX for bash =~ and also valid
# for jq's test().
#
#   board_key_rows <board>   the board's open agent rows on every version (path, line, key, text; the
#                   version column cut), so a keyed row aimed at a later release is still its key's
#                   row. Read without --all it was missing, board_upsert's add of the key was refused
#                   as its twin, and every triage pass read FAILED (2026-11-29, ar-5747). Fails as the
#                   read does; ${BENCH_NOTES_CMD:-notes} is the notes command.

WATCH_ROW_ERE='[a-z]+\([a-z0-9-]+\)'
# shellcheck disable=SC2034 # read by the scripts that source this file
WATCH_ROW_RESERVED_ERE='^(check\([a-z0-9-]+\)|fix\((hold|logs|unit|runner)\))$'
# shellcheck disable=SC2034 # read by the scripts that source this file
BOARD_KEY_ERE='^(check\(watch\): [^ ]+ tripped since|'"$WATCH_ROW_ERE"': [^ ]+ flipped red [0-9]{4}-[0-9]{2}-[0-9]{2}|check\(alert\): [^ ]+ [^ ]+ firing|check\(red\): [^ ]+( [^ ]+)? is red|check\(lesson\): guard [0-9a-f]{8}:|fix\(hold\): [^ ]+ went red|fix\(logs\): [^ ]+ error [0-9a-f]{8}:|fix\(unit\): [^ ]+\.[a-z]+ failed|fix\(runner\): [^ ]+ is )'
WATCH_KEY_ERE='^(check\(watch\): ([A-Za-z0-9._-]+)|'"$WATCH_ROW_ERE"': ([A-Za-z0-9._-]+) flipped red [0-9]{4}-[0-9]{2}-[0-9]{2})'

key_watch() {
  [[ "$1" =~ $WATCH_KEY_ERE ]] || return 1
  printf '%s\n' "${BASH_REMATCH[2]:-${BASH_REMATCH[3]}}"
}

board_key_rows() {
  local rows
  rows=$(${BENCH_NOTES_CMD:-notes} ptask "$1" --agent list --all) || return
  cut -f1-4 <<<"$rows"
}

# shellcheck shell=bash
# This file is SOURCED, never executed.
#
# board-keys.sh - the title prefixes fleet-bench keys its board rows by, one ERE.
#
#   BOARD_KEY_ERE   matches the start of a row's text (no checkbox) when fleet-bench filed it by a
#                   key. Group 1 is the key (a runner's carries the space after `is`). board_upsert
#                   finds a row by its key to refresh or reopen it; fleet-triage's retire (src/triage/retire.rs) closes the watch,
#                   alert, hold, logs, unit, red and runner rows by theirs once their red is gone, and
#                   retro's retire (src/triage/retro_run.rs) the lesson ones.
#   WATCH_ROW_ERE   where a key holds a manifest's `row:`: one `x(y)` word. Whether that word is a row
#                   type and area is `notes row parse`'s to say (agent-core md, the grammar's one home,
#                   tests/unit/row_grammar_pin.bats), once, when watch_row_ok admits the value.
#                   WATCH_ROW_RESERVED_ERE: the prefixes other row kinds own (fleet-triage's retire (src/triage/retire.rs) closes each
#                   on its own signal), which a `row:` may not take.
#   WATCH_KEY_ERE   a watch red's title, in either shape: `check(watch): <name> ...` (triage files
#                   `tripped since`, and `errored since` for a probe held in ERROR; items and fixtures carry shorter ones), or, for a manifest with a
#                   `row:`, `<type>(<area>): <name> flipped red <day>`, whose day makes each trip its own
#                   row (ar-6249). Group 2 or 3 is the name.
#   watch_row_ok <row>  true when <row> may be a manifest's `row:`: no reserved prefix, and `notes row
#                   parse` reads `<row>: x` back as that type and area. Status 1 when it may not, 2 when
#                   notes could not answer. sentinel-manifest --strict asks it; fleet-bench's watch-row
#                   (.local/src/fleet/src/bench/routes.rs) runs the same check.
#   key_watch <text>  the watch a row key or title names, by WATCH_KEY_ERE; status 1 for any other.
#                   The one parser: fleet-bench, agent-land, fleet-dispatch and fleet-shepherd
#                   read a red's watch through it;
#                   fleet-bench's routes.rs reads WATCH_KEY_ERE from here, group 2 else 3, as it does.
#
# Readers: fleet-bench; fleet-dispatch, whose skip exits leave a keyed row's lane to
# fleet-triage triage's route (ar-6265); and notes inbox-triage, which files a keyed line as
# written so the model never retitles its key (ar-8344). A new key shape in fleet-bench is added here;
# tests/unit/fleet_bench/fleet_bench_triage_rows.bats checks each shape's key. The ERE is POSIX for bash =~ and also valid
# for jq's test().
#
#   KPI_BOARD       the agent board fleet-bench files its keyed rows on and triage_promote queues them
#                   from. fleet-dispatch's fill leaves a red row there to triage (suggest.rs triage_queued),
#                   so it reads the name from here; exported for jq's $ENV.
#
#   board_key_rows <board> [--sheet]   the board's open agent rows (with --sheet, its human sheet's open
#                   rows, the same columns) on every version and in `## Waiting` (path, line, text, raw,
#                   cause, origin; the version column cut, the text's leading #tags, as a writer's
#                   `#from/<writer>`, cut, and the cause and origin read off the row's marker, both empty on a
#                   row without both), so a keyed row aimed at a later release or held by a gate is still its
#                   key's row. A row this read misses is refused as a twin when board_upsert adds its key,
#                   and every triage pass reads FAILED (ar-5747, ar-11433). Fails as the read does;
#                   ${BENCH_NOTES_CMD:-notes} is the notes command.
#   key_cause <key> / cause_key <cause>   a key's row identity: the cause fleet-bench files its row
#                   with (`notes ptask add --cause`), and back. The row is found by that marker, never by
#                   its title, so a row a person or the inbox triager retitled is still its key's row
#                   (ar-9808). The cause is the lowercased key, readable and invertible, since
#                   fleet-triage's retire (src/triage/retire.rs) needs the key of a retitled row: `type(area): rest` is `type.area:rest`,
#                   a space in rest is `+`, and any byte notes' cause alphabet lacks (and `=`, `+`, a
#                   second `-` in a row) is `=XX`. key_cause fails on a cause longer than notes takes
#                   (CAUSE_MAX); cause_key fails on a cause of no key. cause_esc <text> <bytes kept> is
#                   the escape.

: "${KPI_BOARD:=agent-runtime}"
export KPI_BOARD
# SHAPE_TAG_ERE: an Inbox line too big for one row (size L or XL, or #plan): dispatch queues its shaping
# session, so no refusal drops it. Lowercase; shaped() lowercases, a jq reader passes "i".
SHAPE_TAG_ERE='(^|[[:space:]])#(size/x?l|plan)([[:space:]]|$)'
shaped() { [[ "${1,,}" =~ $SHAPE_TAG_ERE ]]; }

WATCH_ROW_ERE='[^ :()]+\([^ :()]+\)'
# shellcheck disable=SC2034 # read by the scripts that source this file
WATCH_ROW_RESERVED_ERE='^(check\([a-z0-9-]+\)|fix\((hold|logs|unit|runner)\))$'
# shellcheck disable=SC2034 # read by the scripts that source this file
BOARD_KEY_ERE='^(check\(watch\): [^ ]+ tripped since|check\(watch\): [^ ]+ errored since|'"$WATCH_ROW_ERE"': [^ ]+ flipped red [0-9]{4}-[0-9]{2}-[0-9]{2}|check\(alert\): [^ ]+ [^ ]+ firing|check\(red\): [^ ]+( [^ ]+)? is red|check\(lesson\): guard [0-9a-f]{8}:|fix\(hold\): [^ ]+ went red|fix\(logs\): [^ ]+ error [0-9a-f]{8}:|fix\(unit\): [^ ]+\.[a-z]+ failed|fix\(runner\): [^ ]+ is )'
# BOARD_TAGS_ERE: the leading #tags of a row's text (no checkbox), as a writer's `#from/fleet-bench` on a keyed row
# filed as written (ar-8344). Every reader of a row's key cuts them first, so board_upsert, the fill and triage agree on
# which row is a key's (ar-8618, ar-8987). Any leading tag counts, a person's `#high` as much as a writer's. POSIX
# classes, so bash =~, awk and jq's test() and sub() all read it.
BOARD_TAGS_ERE='^(#[^[:space:]]+[[:space:]]+)+'
WATCH_KEY_ERE='^(check\(watch\): ([A-Za-z0-9._-]+)|'"$WATCH_ROW_ERE"': ([A-Za-z0-9._-]+) flipped red [0-9]{4}-[0-9]{2}-[0-9]{2})'

watch_row_ok() {
  [[ ! "$1" =~ $WATCH_ROW_RESERVED_ERE ]] || return 1
  local p t a title ok
  p=$(printf '%s: x\n' "$1" | "${BENCH_NOTES_CMD:-notes}" row parse) || return 2
  IFS=$'\t' read -r t a title ok <<<"$p" || return 2
  [ "$ok" = 1 ] && [ "$title" = x ] && [ "$t($a)" = "$1" ]
}

key_watch() {
  [[ "$1" =~ $WATCH_KEY_ERE ]] || return 1
  printf '%s\n' "${BASH_REMATCH[2]:-${BASH_REMATCH[3]}}"
}

board_key_rows() {
  local rows lane=(--owner agent)
  [ "${2:-}" != --sheet ] || lane=()
  rows=$(${BENCH_NOTES_CMD:-notes} ptask "$1" "${lane[@]}" list --all) || return
  # A writer's keyed row is filed as written, so its text opens with `#from/fleet-bench` (ar-8344):
  # the leading #tags are cut from the text column, so a reader of its title sees its words (ar-8618: 11 twins).
  cut -f1-4 <<<"$rows" | awk -F'\t' -v OFS='\t' -v tags="$BOARD_TAGS_ERE" '
    function token(m, k) { return match(m, "(<!--| )" k ":[^ ]+") ? substr(m, RSTART + length(k) + 2, RLENGTH - length(k) - 2) : "" }
    { sub(tags, "", $3); m = match($4, /<!--.*-->/) ? substr($4, RSTART, RLENGTH) : ""; c = token(m, "cause"); o = token(m, "origin")
      if (c == "" || o == "") c = o = ""   # a cause is the pair (notes Cause::of), and a lone origin would shift a tab read
      print $1, $2, $3, $4, c, o }'
}

# The longest cause notes takes (notes-cli project_tasks/cause.rs MAX_LEN).
CAUSE_MAX=128

# cause_esc <text> <bytes kept>: each byte outside the kept class, a `-` after a `-`, and a space when
# the class keeps none, as =XX; a space as + when it does.
cause_esc() {
  local LC_ALL=C s=$1 ok=$2 out='' c i
  for ((i = 0; i < ${#s}; i++)); do
    c=${s:i:1}
    if [ "$c" = ' ' ] && [[ $ok == *' '* ]]; then out+=+
    elif [[ $c != [[:space:]] && $ok == *"$c"* ]] && ! [[ $c == - && $out == *- ]]; then out+=$c
    else printf -v c '=%02X' "'$c"; out+=$c; fi
  done
  printf '%s' "$out"
}

key_cause() {
  local LC_ALL=C k
  k=${1,,}   # in the C locale, as cause_esc reads it, so every process gives one key one cause
  local ok='abcdefghijklmnopqrstuvwxyz0123456789-' c
  [[ $k =~ ^([^\(]+)\(([^\)]+)\):\ (.*)$ ]] || return 1
  c="$(cause_esc "${BASH_REMATCH[1]}" "$ok").$(cause_esc "${BASH_REMATCH[2]}" "$ok"):$(cause_esc "${BASH_REMATCH[3]}" "$ok._:/@ ")"
  [ ${#c} -le "$CAUSE_MAX" ] || return 1
  printf '%s\n' "$c"
}

cause_key() {
  local t a r
  [[ $1 =~ ^([a-z0-9A-F=-]+)\.([a-z0-9A-F=-]+):(.*)$ ]] || return 1
  t=${BASH_REMATCH[1]//=/\\x} a=${BASH_REMATCH[2]//=/\\x} r=${BASH_REMATCH[3]//+/ }
  printf '%b(%b): %b\n' "$t" "$a" "${r//=/\\x}"
}
# Rust or bash: Rust: a Rust twin already holds the rule, so the lib goes with its last bash reader | carried by: outbox: delete each shared rule lib with a Rust twin | system: telemetry

# shellcheck shell=bash
# This file is SOURCED, never executed.
#
# priority.sh - the one shell reader of .config/priority/priorities.json: the priority words, their
# order and the default of an untagged row (docs priority.md). A rank is the index of the word, so 0
# is the most urgent, in every caller; a caller that wants the other polarity compares the other way.
#
#   prio_rank <word>           the rank of urgent|high|normal|low, rc 1 and nothing for any other word
#   prio_sort_rank <word>      the same, but an unknown word or none ranks after the last word
#   prio_text_rank_set <text>  the rank of the `#<word>` tag in a row's text, set in PRIO (no subshell);
#                              untagged is row_default's
#   prio_text_word <text>      the word of the tag in the text, nothing when it has none; a row tagged twice
#                              takes the most urgent word, as prio_text_rank_set does
#   prio_valid <word>          rc 0 for a priority word
#
# Variables: PRIO_WORDS (the array, in rank order), PRIO_ALT (urgent|high|normal|low, for a regex),
# PRIO_LIST (urgent, high, normal or low, for a message), PRIO_RANK_JSON (the {word: rank} object, for
# `jq --argjson`). PRIORITIES_FILE names another table; the default is the copy beside this checkout.
# A table that is missing or unreadable stops the caller, never a silent default.

PRIO_LIB_DIR=$(readlink -f "${BASH_SOURCE[0]}")   # one fork: this file may be a stow link
PRIO_LIB_DIR=${PRIO_LIB_DIR%/*}
: "${PRIORITIES_FILE:=$PRIO_LIB_DIR/../../.config/priority/priorities.json}"

. "$PRIO_LIB_DIR/exit-codes.sh"

# One jq call: the default word, the {word: rank} object, then the words in rank order.
prio_load() {
  local default w i out
  mapfile -t out < <(jq -r '.row_default, ([.words | to_entries[] | {(.value): .key}] | add | tojson), .words[]' "$PRIORITIES_FILE" 2>/dev/null)
  [ "${#out[@]}" -gt 2 ] || { echo "priority.sh: no words in $PRIORITIES_FILE" >&2; exit "$EX_CONFIG"; }
  default=${out[0]} PRIO_RANK_JSON=${out[1]} PRIO_WORDS=("${out[@]:2}")
  PRIO_DEFAULT_RANK=
  PRIO_ALT='' PRIO_LIST=''
  for i in "${!PRIO_WORDS[@]}"; do
    w=${PRIO_WORDS[i]}
    [ "$w" != "$default" ] || PRIO_DEFAULT_RANK=$i
    PRIO_ALT+="${PRIO_ALT:+|}$w"
    PRIO_LIST+="${PRIO_LIST:+, }$w"
  done
  [ -n "$PRIO_DEFAULT_RANK" ] || { echo "priority.sh: row_default is not one of the words in $PRIORITIES_FILE" >&2; exit "$EX_CONFIG"; }
  PRIO_LIST="${PRIO_LIST%, *} or ${PRIO_WORDS[${#PRIO_WORDS[@]} - 1]}"
}
prio_load

prio_rank() {
  local i
  for i in "${!PRIO_WORDS[@]}"; do
    [ "${PRIO_WORDS[i]}" != "$1" ] || { echo "$i"; return 0; }
  done
  return 1
}

prio_valid() { prio_rank "$1" >/dev/null; }

prio_sort_rank() { prio_rank "$1" || echo "${#PRIO_WORDS[@]}"; }

# The words are tried in rank order, the default's own word skipped, so a row tagged #low and #normal
# is low, as the first tag found by rank, and no tag is the default.
prio_text_rank_set() {
  local i
  PRIO=$PRIO_DEFAULT_RANK
  for i in "${!PRIO_WORDS[@]}"; do
    [ "$i" != "$PRIO_DEFAULT_RANK" ] || continue
    case "$1" in *"#${PRIO_WORDS[i]}"*) PRIO=$i; return 0 ;; esac
  done
}

prio_text_word() {
  local i w
  for i in "${!PRIO_WORDS[@]}"; do   # the default word last, as prio_text_rank_set ranks it
    [ "$i" != "$PRIO_DEFAULT_RANK" ] || continue
    w=${PRIO_WORDS[i]}
    [[ " $1 " =~ [[:space:]]"#$w"[[:space:]] ]] && { echo "$w"; return 0; }
  done
  w=${PRIO_WORDS[PRIO_DEFAULT_RANK]}
  [[ " $1 " =~ [[:space:]]"#$w"[[:space:]] ]] && echo "$w"
  return 0
}
# Rust or bash: Bash: glue, a sourced helper over outside programs, paths or conf text, with no store logic | carried by: stays | system: notes

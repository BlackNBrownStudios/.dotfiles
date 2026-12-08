# shellcheck shell=bash
# This file is SOURCED, never executed.
#
# row-tags.sh - the one shell reader of a board row's `#<namespace>/<value>` tags, sourced by
# fleet-dispatch, fleet-triage and fleet-shepherd. tag_of, row_size_set and row_owner_set set a global (TAG, SIZE, OWNER) and
# row_size_default the caller's variable, with no fork: the board walks read several tags a row (ar-3988).
#
#   tag_of <text> <namespace>  sets TAG to the value of the row's first `#<namespace>/<value>` tag, or empty
#   row_size_set <text>        sets SIZE to S, M, L or XL from the row's `#size/` tag (any case), '' when it has none
#   row_owner_set <text> [<lane>]  sets OWNER to human or agent from the row's `#owner/` tag (any case), else to <lane>, the sheet's (human or agent), the owner of a row with no tag
#   row_size_default <var>     adds ` #size/s` to the row text in the caller's <var> when it has no `#size/` tag (a filed row's default)

# Only the text before a `<!--` marker counts: a tag inside a proof stamp is record, not routing.
# A value never ends in a period, so a tag that closes a sentence (`#size/s.`) reads as `s`.
tag_of() {
  local body=" ${1%%<!--*}" re="[[:space:]]#$2/([A-Za-z0-9_.-]*[A-Za-z0-9_-])"
  TAG=''
  [[ "$body" =~ $re ]] && TAG=${BASH_REMATCH[1]}
  return 0
}

# The one size a sized row has. The dispatch judge sizes only the rest (size_back writes its answer onto the row).
row_size_set() { tag_of "$1" size; SIZE=''; case "${TAG,,}" in s | m | l | xl) SIZE=${TAG^^} ;; esac; }

# Any `#size/` tag, a word row_size_set does not take included, keeps the row's own: a second tag would split the judge and the budget.
row_size_default() { local -n _row_text=$1; local TAG; tag_of "$_row_text" size; [ -n "$TAG" ] || _row_text+=" #size/s"; }

# Who does the row, as notes-cli reads it (agent_sheet::owner_of, the `owner` of `notes board --json`): the first `#owner/` tag, a word
# that is no owner read as none, else the lane of the sheet the row sits on. Tag and word in any case, as notes-cli lowercases both.
row_owner_set() { tag_of "${1,,}" owner; OWNER=$TAG; case "$OWNER" in human | agent) ;; *) OWNER=${2:-} ;; esac; }

# row_human_owned <text> -- 0 when the row is tagged #owner/human: the human's on any sheet (ar-7683). Sets OWNER.
row_human_owned() { row_owner_set "$1"; [ "$OWNER" = human ]; }

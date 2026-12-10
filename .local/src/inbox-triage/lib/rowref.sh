# shellcheck shell=bash
# rowref.sh - an Inbox line that names a row already on a board is never filed again as a new row.
# Sourced by agentctl-inbox-triage, whose left, say and proof_why it uses.
#
# `(row <id>)` is a row a session returned to the Inbox for the human to look at (2026-12-05: 342 of
# them were filed as human rows, plan optimized-finding-falcon): it is left, and
# `notes ptask <p> reopen <id>` takes the row back. `(was <id>)` is a row `notes ptask unfile` sent
# back for the planner: never typed-and-filed (that path files on the human lane), it goes to the
# model, which picks its lane. An [outbox] line names no project to reopen in, so it takes its
# usual path.
ROW_REF_RE='[(]row (?<id>[a-z][a-z0-9]*-[0-9]+)[,)]'
WAS_RE='[(]was [a-z][a-z0-9]*-[0-9]+[,)]'

# leave_row_refs <sweep json>: leave each `(row <id>)` line with the reopen that takes it back, and
# mark each `(was <id>)` line untyped, so the model and not the typed path takes it; the rest of the
# sweep goes to ROWREF_REST.
leave_row_refs() {
  local from text r feed
  feed="$(jq_feed -j --arg re "$ROW_REF_RE" '.[] | select(.from != "outbox" and (.text | test($re))) | .from, "\u001f", .text, "\u001f", (.text | capture($re).id), "\u0000"' <<<"$1")" \
    || { feed_failed "the lines naming a row"; return 1; }
  while IFS=$'\x1f' read -r -d '' from text r; do
    left "$from" "$text" "names its row $r, returned for you to look at: notes ptask $from reopen --why <why> $r takes it back"
  done <"$feed"
  rm -f -- "$feed"
  ROWREF_REST="$(jq -c --arg re "$ROW_REF_RE" --arg was "$WAS_RE" '[.[] | select(.from == "outbox" or (.text | test($re) | not)) | if (.text | test($was)) then .typed = false else . end]' <<<"$1")" ||
    { say "cannot leave the returned rows"; proof_why "cannot leave the returned rows"; return 1; }
}

# shellcheck shell=bash
# rowref.sh - an Inbox line that names a row already on a board is never filed again as a new row.
# Sourced by agentctl-inbox-triage, whose left, say and proof_why it uses.
#
# `(row <id>)` is a row a session returned to the Inbox for the human to look at (2026-12-05: 342 of
# them were filed as human rows, plan optimized-finding-falcon): it is left, and
# `notes ptask <p> reopen <id>` takes the row back. `(was <id>)` is a row `notes ptask unfile` sent
# back for the planner: never typed-and-filed (that path files on the human lane), it goes to the
# model, which picks its lane. A `(was <id>)` line of a project whose dispatch switch reads core or off
# (HELD, seen.sh's dispatch_core_off) is left instead: filed again it would only wait on that board under a
# new id, and unfile would loop (110 rows on 2026-12-16, plan show-me-all-347-keen-karp). An [outbox]
# line names no project to reopen in, so it takes its usual path.
ROW_REF_RE='[(]row (?<id>[a-z][a-z0-9]*-[0-9]+)[,)]'
WAS_RE='[(]was (?<id>[a-z][a-z0-9]*-[0-9]+)[,)]'
# shellcheck disable=SC2016 # jq source, not shell
HELD_JQ='($held | split("\n") | map(select(. != "") | split("\t") | {key: .[0], value: .[1]}) | from_entries) as $held'

# leave_row_refs <sweep json>: leave each `(row <id>)` line with the reopen that takes it back, and each
# `(was <id>)` line of a HELD project with the same reopen, its why `unfiled: <project>:` so record_seen
# asks it again once the switch is on; mark every other `(was <id>)` line untyped, so the model and
# not the typed path takes it. The rest of the sweep goes to ROWREF_REST.
leave_row_refs() {
  local from mode text r feed
  # bounded: HELD is a few project names and their switch words
  feed="$(jq_feed -j --arg re "$ROW_REF_RE" --arg was "$WAS_RE" --arg held "${HELD:-}" "$HELD_JQ"' | .[] | select(.from != "outbox")
    | if (.text | test($re)) then [.from, "row", .text, (.text | capture($re).id)]
      elif $held[.from] != null and (.text | test($was)) then [.from, $held[.from], .text, (.text | capture($was).id)]
      else empty end
    | join("\u001f"), "\u0000"' <<<"$1")" \
    || { feed_failed "the lines naming a row"; return 1; }
  while IFS=$'\x1f' read -r -d '' from mode text r; do
    if [ "$mode" = row ]; then
      left "$from" "$text" "names its row $r, returned for you to look at: notes ptask $from reopen --why <why> $r takes it back"
    else
      left "$from" "$text" "unfiled: $from: unfiled as $r while $from's dispatch switch reads $mode, so it waits here, not filed again: notes ptask $from reopen --why <why> $r takes it back"
    fi
  done <"$feed"
  rm -f -- "$feed"
  ROWREF_REST="$(jq -c --arg re "$ROW_REF_RE" --arg was "$WAS_RE" --arg held "${HELD:-}" "$HELD_JQ"' | [.[]
    | select(.from == "outbox" or (((.text | test($re)) or ($held[.from] != null and (.text | test($was)))) | not))
    | if (.text | test($was)) then .typed = false else . end]' <<<"$1")" ||
    { say "cannot leave the returned rows"; proof_why "cannot leave the returned rows"; return 1; }
}

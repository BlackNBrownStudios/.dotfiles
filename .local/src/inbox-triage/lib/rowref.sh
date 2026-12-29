# shellcheck shell=bash
# rowref.sh - lines that name work already on a board or in agent-queue are never filed again as a new row.
# Sourced by agentctl-inbox-triage, whose left, drop_session, say, proof_why, jq_feed and feed_failed it uses.
#
# `(row <id>)` is a row a session returned to the Inbox for the human to look at (2026-12-05: 342 of
# them were filed as human rows, plan optimized-finding-falcon): it is left, and
# `notes ptask <p> reopen <id>` takes the row back. `(was <id>)` is a row `notes ptask unfile` sent
# back for the planner: never typed-and-filed (that path files on the human lane), it goes to the
# model, which picks its lane. A `(was <id>)` line of a project whose dispatch switch reads off
# (HELD, seen.sh's dispatch_off) is left instead: filed again it would only wait on that board under a
# new id, and unfile would loop (110 rows on 2026-12-16, plan show-me-all-347-keen-karp). An [outbox]
# line names no project to reopen in, so it takes its usual path.
#
# A `check(validate): ...` line (leading #tags aside) is a validate item's story row: fleet-dispatch
# validate already queued the validate item directly (`agent-queue add --tags validate --pr ...`, which
# records `review_pr:`). Deciding in code from the validate item's `review_pr` (never the model) drops
# any line whose validate item is already live or done in agent-queue so it never becomes a second
# board row or queue item (ar-11176: ar-10984 opened 16h after .dotfiles#6593 merged; ar-11098 queued
# for old head 6e387821). A line a person typed (no `#from/`, no validate item under it) is theirs and stays.
ROW_REF_RE='[(]row (?<id>[a-z][a-z0-9]*-[0-9]+)[,)]'
WAS_RE='[(]was (?<id>[a-z][a-z0-9]*-[0-9]+)[,)]'
VALIDATE_LINE_RE='^check\(validate\):([[:space:]]|$)'
# shellcheck disable=SC2016 # jq source, not shell
HELD_JQ='($held | split("\n") | map(select(. != "") | split("\t") | {key: .[0], value: .[1]}) | from_entries) as $held'
# shellcheck disable=SC2016 # jq source, not shell
VALIDATE_LINE_JQ='
def validate_line:
  ((.text // "") | sub($tags; "") | test($re))
  and (((.text // "") | test($from_re))
       or any(.details[]?; strings | test("^item:\\s+validate-|This is agent-queue item validate-")));'
# shellcheck disable=SC2016 # jq source, not shell
VALIDATE_MATCH_JQ='
def pr_ok($pr):
  ((.review_pr // "") | ascii_downcase) as $rp
  | ($rp != "") and ((.state // "") | IN("queued", "running", "review", "done"))
  and (if $pr == "" then true
       elif ($pr | contains("/")) then $rp == $pr
       else ($rp == $pr or ($rp | endswith("/" + $pr))) end);
def why_line:
  "already in agent-queue: validate item \(.slug // "") is "
  + (if .state == "done" then "done" + (if (.status // "") != "" then " (\(.status))" else "" end)
     else .state end)
  + " for \(.review_pr)";'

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

# validate_refs <text> <details json> -> "<slug>\x1f<owner/repo#N or repo#N>", each empty when the line names none:
# the item from the details' `item:` line, their brief's first sentence or a validate-* word, and its PR. The text's
# PR wins: the details add only the owner of that same PR, or name one when the text does not.
# Each `(a // b) as $x` keeps its parentheses: jq before 1.8 (CI's) binds only the last term without them.
validate_refs() {
  # shellcheck disable=SC2016 # jq source, not shell
  jq -r --arg text "$1" '
    (([.[]? | strings | select(test("^item:\\s+[a-z0-9](?:[a-z0-9._-]*[a-z0-9])?\\s*$"))
      | capture("^item:\\s+(?<s>[a-z0-9](?:[a-z0-9._-]*[a-z0-9])?)\\s*$").s] | last)
    // ([.[]? | strings | select(test("This is agent-queue item [a-z0-9](?:[a-z0-9._-]*[a-z0-9])?:"))
      | capture("This is agent-queue item (?<s>[a-z0-9](?:[a-z0-9._-]*[a-z0-9])?):").s] | first)
    // ([$text | scan("(?:^|[\\s,(])(validate-[a-z0-9](?:[a-z0-9._-]*[a-z0-9])?)") | .[0]] | first)
    // "") as $slug
    | "(?:^|[^A-Za-z0-9._/#-])([A-Za-z0-9._-]+/[A-Za-z0-9._-]+#[0-9]+)(?![0-9])" as $full
    | [.[]? | strings | scan($full) | .[0]] as $named
    | ([$text | scan("(?:^|[^A-Za-z0-9._/#-])([A-Za-z0-9._-]+#[0-9]+)(?![0-9])") | .[0]] | first) as $short
    | (([$text | scan($full) | .[0]] | first)
    // (if $short then ([$named[] | select(ascii_downcase | endswith("/" + ($short | ascii_downcase)))] | first) // $short
        else $named[0] end)
    // "") as $pr
    | [$slug, ($pr | ascii_downcase)] | join("\u001f")' <<<"${2:-[]}"
}

# validate_item_why <text> <details json>: prints the drop reason (rc 0) when a `check(validate):`
# line names a validate item that is already live or done in agent-queue, decided from the item's
# `review_pr`: the item the line names, else any item reviewing its PR. Rc 1 when there is none, 2
# (printing what failed; the caller says it, since proof_why is lost in a `$( )`) when agent-queue
# could not be read, so the caller holds the line instead of filing a second row.
validate_item_why() {
  local refs slug pr out why rc=0
  refs="$(validate_refs "$1" "${2:-[]}")" || { echo "could not read the validate line's refs"; return 2; }
  IFS=$'\x1f' read -r slug pr <<<"$refs"
  if [ -n "$slug" ]; then
    out="$(agent-queue show "$slug" --json 2>/dev/null </dev/null)" || rc=$?
    # Exit 1 is no such item; any other failure, or nothing printed, is a queue that did not read.
    [ "$rc" -le 1 ] || { echo "agent-queue show $slug failed (exit $rc)"; return 2; }
    if [ "$rc" = 0 ]; then
      # shellcheck disable=SC2016 # jq source, not shell
      why="$(jq -er --arg pr "$pr" "$VALIDATE_MATCH_JQ"' if type == "object" and pr_ok($pr) then why_line else "" end' <<<"$out")" \
        || { echo "agent-queue show $slug did not parse"; return 2; }
      [ -z "$why" ] || { printf '%s\n' "$why"; return 0; }
    fi
  fi
  [ -n "$pr" ] || return 1
  rc=0; out="$(agent-queue list --json --state all --since 2000-01-01 --keys slug,status,review_pr 2>/dev/null </dev/null)" || rc=$?
  [ "$rc" = 0 ] || { echo "agent-queue list failed (exit $rc)"; return 2; }
  # shellcheck disable=SC2016 # jq source, not shell
  why="$(jq -rs --arg pr "$pr" "$VALIDATE_MATCH_JQ"'
    [.[] | if type == "array" then .[] else . end | select(type == "object" and pr_ok($pr))]
    | sort_by(if .state == "done" then 1 else 0 end)
    | first // empty | why_line' <<<"$out")" || { echo "agent-queue list did not parse"; return 2; }
  [ -n "$why" ] && printf '%s\n' "$why"
}

# drop_validate_lines <lines json> [outbox <seen json>]: drop each `check(validate): ...` line
# whose validate item is already live or done in agent-queue (validate_item_why), so it never moves
# to a sheet or becomes a board row of its own; the remaining lines go to VALIDATE_REST. With
# `outbox`, lines are `notes outbox list --json` objects (no .from; filtered by ONLY and <seen>).
# Returns 0 when every check ran, 1 when a drop failed or agent-queue could not be read (the line is
# still held out of VALIDATE_REST so it is neither moved nor filed in this pass), 2 when jq failed
# (the pass stops).
drop_validate_lines() {
  local lines="$1" mode="${2:-}" seen_map="${3:-}" feed idx from raw text details why vrc rc=0 drop_json
  local -a drop_idxs=()
  [ -n "$seen_map" ] || seen_map='{}'
  VALIDATE_REST="$lines"
  if [ "$mode" = outbox ]; then
    # shellcheck disable=SC2016 # jq source, not shell
    feed="$(jq_feed -j --slurpfile seen <(printf '%s' "$seen_map") --arg only "$ONLY" --arg tags "$BOARD_TAGS_ERE" --arg re "$VALIDATE_LINE_RE" --arg from_re "$SESSION_RE" "$VALIDATE_LINE_JQ"'
      $seen[0] as $seen
      | to_entries[]
      | select(($only == "" or .value.project == $only)
               and ($seen["outbox\t" + (.value.text // "")] | not)
               and (.value | validate_line))
      | (.key | tostring), "\u001f", "outbox", "\u001f", .value.raw, "\u001f", .value.text, "\u001f", ((.value.details // []) | tojson), "\u0000"' <<<"$lines")" \
      || { feed_failed "the outbox validate lines"; return 2; }
  else
    # shellcheck disable=SC2016 # jq source, not shell
    feed="$(jq_feed -j --arg tags "$BOARD_TAGS_ERE" --arg re "$VALIDATE_LINE_RE" --arg from_re "$SESSION_RE" "$VALIDATE_LINE_JQ"'
      to_entries[]
      | select(.value | validate_line)
      | (.key | tostring), "\u001f", .value.from, "\u001f", .value.raw, "\u001f", .value.text, "\u001f", ((.value.details // []) | tojson), "\u0000"' <<<"$lines")" \
      || { feed_failed "the validate lines"; return 2; }
  fi
  while IFS=$'\x1f' read -r -d '' idx from raw text details; do
    vrc=0; why="$(validate_item_why "$text" "$details")" || vrc=$?
    case "$vrc" in
      0)
        drop_session "$from" "$raw" "$text" "$why" || rc=1
        drop_idxs+=("$idx") ;;
      2)
        say "validate: $why; leaving the line for the next sweep"; proof_why "validate: $why"
        KEPT=$((KEPT + 1))
        rc=1
        drop_idxs+=("$idx") ;;
    esac
  done <"$feed"
  rm -f -- "$feed"
  if [ "${#drop_idxs[@]}" -gt 0 ]; then
    # shellcheck disable=SC2016 # jq source, not shell
    drop_json="$(printf '%s\n' "${drop_idxs[@]}" | jq -cs '.')" \
      && VALIDATE_REST="$(jq -c --slurpfile d <(printf '%s' "$drop_json") \
        '$d[0] as $d | [to_entries[] | select(.key as $k | $d | index($k) | not) | .value]' <<<"$lines")" \
      || { feed_failed "the lines left after validate drops"; return 2; }
  fi
  return "$rc"
}

# known_lines <sweep json>: the sweep without the lines naming work already on a board (leave_row_refs) or in
# agent-queue (drop_validate_lines), in ROWREF_REST. Rc 1 when a validate line failed (the pass goes on), 2 to stop.
known_lines() {
  local rc=0
  leave_row_refs "$1" || return 2
  drop_validate_lines "$ROWREF_REST" || rc=$?
  ROWREF_REST="$VALIDATE_REST"
  return "$rc"
}
# Rust or bash: Rust, notes-cli | carried by: outbox: inbox-triage routing in Rust | system: notes

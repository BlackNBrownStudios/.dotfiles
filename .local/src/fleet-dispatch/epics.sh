# shellcheck shell=bash
# epics.sh - reconcile_epics, the verify item for each landed epic. Sourced by fleet-dispatch, whose
# epic_verify_task, logline and DISPATCH_* settings it uses; split out because fleet-dispatch is at
# its file cap (shape-grow).
EPIC_LANDED_JQ="$(dirname "$(readlink -f "${BASH_SOURCE[0]}")")/../../lib/epic-landed.jq"

# reconcile_epics -- queue one verify item for each open epic whose every leaf has landed (epic-landed.jq,
# the reading fleet-bench's landed_unverified counts): its session gathers proof of the outcome and closes the epic
# on it (epic_verify_task), asking the human only when the proof is their word. Nothing else closes a
# landed epic (lifecycle.md, "Merged is not done"). Its slug carries the epic's done count, so a slug
# the queue ever held is never queued again: a verify that failed or found gaps waits for a human or
# for the gap rows to land, which raises the count and queues the next check. A profile with board
# automation off gets none. Admission never holds its add (`from: auto:epics`, agent-queue admit),
# however deep the queue: one item per landed epic. Its story row carries `#of/<epic>` (--epic), so
# the item links the epic it checks; notes reads a `check(epics)` row as no leaf (epics::is_epic_check),
# so it neither holds the epic open nor raises the done count that would key a second verify.
reconcile_epics() {
  [ "$DISPATCH_EPIC_VERIFY" = 1 ] || return 0
  local board lib landed prof project id done_ title slug out rc it
  # the open board: an open row in another project can hold an epic open (epic_landed)
  board=$(notes board --json 2>/dev/null | jq -ce '.rows | arrays') || return 0
  lib=$(grep -v '^#' "$EPIC_LANDED_JQ") || return 1
  landed=$(notes projects --stats --json 2>/dev/null | jq -r --slurpfile b <(printf '%s' "$board") "$lib"'
    ($b[0] | kidsof) as $kidsof
    | .[] | select(.automation != false) | . as $p
    | (.epics // [])[] | select(epic_landed($kidsof; $p.name))
    | [($p.profile // ""), $p.name, .id, .done, (.title | gsub("[\t\n]"; " "))] | join("\u001f")') || return 0
  [ -n "$landed" ] || return 0
  while IFS=$'\x1f' read -r prof project id done_ title; do
    slug="verify-$id-$done_"
    # One lookup per landed epic, active or done: the whole queue is seconds to read every pass. An item
    # the cap bumped unrun (make_room: returned, "made room for ...") is queued again, linking its open
    # row; a hand return, or a show that answers but does not parse, keeps the slug spent. make_room
    # bumps only for an urgent, red or after-pull add, and this high add bumps nothing, so no ping-pong.
    if it=$(agent-queue show "$slug" --json 2>/dev/null); then
      jq -e '.end_reason == "returned" and ((.cancel_why // "") | startswith("made room for "))' <<<"$it" >/dev/null 2>&1 || continue
    fi
    out=$(epic_verify_task "$prof" "$project" "$id" "$title" | AGENT_QUEUE_PULL=dispatch AGENT_QUEUE_START=0 agent-queue add --project "$project" --slug "$slug" --epic "$id" \
      --title "check(epics): verify $id $title" --priority high --tags verify --from auto:epics 2>&1); rc=$?
    if [ "$rc" -eq 0 ]; then
      logline "queued $slug: every leaf of epic $id on $project has landed"
    elif [ "$rc" -ne "$AQ_EX_FINISHED" ]; then
      say "could not queue the verify of epic $id on $project: ${out##*$'\n'}"
    fi
  done <<<"$landed"
}

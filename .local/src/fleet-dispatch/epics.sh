# shellcheck shell=bash
# epics.sh - reconcile_epics, the verify item for each landed epic. Sourced by fleet-dispatch, whose
# epic_verify_task, logline and DISPATCH_* settings it uses; split out because fleet-dispatch is at
# its file cap (shape-grow).
EPIC_LANDED_JQ="$(dirname "$(readlink -f "${BASH_SOURCE[0]}")")/../../lib/epic-landed.jq"

# reconcile_epics -- queue one verify item for each open epic whose every leaf has landed (epic-landed.jq,
# the reading fleet-bench's landed_unverified counts): its session gathers proof of the outcome and closes the epic
# on it (epic_verify_task), asking the human only when the proof is their word. Nothing else closes a
# landed epic (lifecycle.md, "Merged is not done"). Its slug carries the epic's done count, so a slug
# the queue ever held is never queued again: a verify that found gaps or was returned by hand waits for a
# human or for the gap rows to land, which raises the count and queues the next check. One the cap bumped
# unrun, or whose session died, is queued again (see the loop). A profile with board
# automation off gets none. Admission never holds its add (`from: auto:epics`, agent-queue admit),
# however deep the queue: one item per landed epic. Its story row carries `#of/<epic>` (--epic), so
# the item links the epic it checks; notes reads a `check(epics)` row as no leaf (epics::is_epic_check),
# so it neither holds the epic open nor raises the done count that would key a second verify.
# The board's daily intake cap does hold that story row (agent-queue story_owed, #3975), and then nothing
# is queued: the pass logs the held epics by reason once, and the next pass tries again. A gated board's
# evidence gate admits the row from this runner alone (notes-gate-verify-check, ar-7586).
reconcile_epics() {
  [ "$DISPATCH_EPIC_VERIFY" = 1 ] || return 0
  local board lib landed prof project id done_ title slug try out rc it why r
  local -A held=() nheld=()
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
    slug="verify-$id-$done_"; try=1
    # One lookup per try of a landed epic, active or done: the whole queue is seconds to read every pass.
    # An item the cap bumped unrun (make_room: returned, "made room for ...") is queued again under its
    # slug, linking its open row; make_room bumps only for an urgent, red or after-pull add, and this high
    # add bumps nothing, so no ping-pong. One whose session ended with no PR (reap_gone's note) found
    # nothing, so it gets DISPATCH_FIX_TRIES runs as a board row does, each under its own slug
    # (verify-<epic>-<done>-t<N>), so the count needs no history read (ar-7592: two such epics sat in
    # landed_unverified). A hand return, any other close, an active item, or a show that answers but
    # does not parse keeps the slug spent.
    while it=$(agent-queue show "$slug" --json 2>/dev/null); do
      case "$(jq -r 'if .end_reason == "returned" and ((.cancel_why // "") | startswith("made room for ")) then "bumped"
        elif .status == "failed" and ((.note // "") | split("; was: ")[0] | test("^session \\S+ ended before it closed the item")) then "died"
        else "spent" end' <<<"$it" 2>/dev/null)" in
        bumped) break ;;
        died) try=$((try + 1)); [ "$try" -le "$DISPATCH_FIX_TRIES" ] || continue 2; slug="verify-$id-$done_-t$try" ;;
        *) continue 2 ;;
      esac
    done
    out=$(epic_verify_task "$prof" "$project" "$id" "$title" | AGENT_QUEUE_START=0 agent-queue add --project "$project" --slug "$slug" --epic "$id" \
      --title "check(epics): verify $id $title" --priority high --tags verify --from auto:epics 2>&1); rc=$?
    if [ "$rc" -eq 0 ]; then
      logline "queued $slug: every leaf of epic $id on $project has landed"
    elif [ "$rc" -eq "$AQ_EX_GATED" ]; then
      # agent-queue's last line only points "above"; the reason is its `no story row filed` line
      why=$(sed -n 's/^agent-queue: no story row filed on [^:]*: //p' <<<"$out" | head -n 1)
      why=${why:-agent-queue printed no reason}
      held[$why]+="${held[$why]:+ }$id"; nheld[$why]=$(( ${nheld[$why]:-0} + 1 ))
    elif [ "$rc" -ne "$AQ_EX_FINISHED" ]; then
      say "could not queue the verify of epic $id on $project: ${out##*$'\n'}"
    fi
  done <<<"$landed"
  # One line a reason a pass: the cap holds the same epics on every pass until its day resets (#3975, ar-6520).
  for r in "${!held[@]}"; do
    say "the board's gate or daily cap held the verify of ${nheld[$r]} landed epic(s) (${held[$r]}): $r"
  done
}

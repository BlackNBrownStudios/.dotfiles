# shellcheck shell=bash
# epics.sh - reconcile_epics, the verify item for each landed epic. Sourced by fleet-dispatch, whose
# epic_verify_task, logline and DISPATCH_* settings it uses; split out because fleet-dispatch is at
# its file cap (shape-grow).
EPIC_LANDED_JQ="$(dirname "$(readlink -f "${BASH_SOURCE[0]}")")/../../lib/epic-landed.jq"

# reconcile_epics -- queue one verify item for each open epic whose every leaf has landed (epic-landed.jq,
# the reading fleet-bench's landed_unverified counts): its session gathers proof of the outcome and closes the epic
# on it (epic_verify_task), asking the human only when the proof is their word. Nothing else closes a
# landed epic (lifecycle.md, "Merged is not done"). Its slug carries the epic's done count, so a check
# that found gaps waits for the gap rows to land, which raises the count and queues the next one; which
# held slugs stay spent is the loop's comment. A profile with board
# automation off gets none. Admission never holds its add (`from: auto:epics`, agent-queue admit),
# however deep the queue: one item per landed epic. Its story row carries `#of/<epic>` (--epic), so
# the item links the epic it checks; notes reads a `check(epics)` row as no leaf (epics::is_epic_check),
# so it neither holds the epic open nor raises the done count that would key a second verify.
# The board's daily intake cap passes that story row and the verify's gap rows (`#from/verify-<epic>-N`)
# and leaves them out of the day's count (notes-cap-verify, ask KTWlyo), since a verify checks merged work;
# only a paused board holds it, and then nothing is queued: the pass logs the held epics by reason once,
# and the next pass tries again. A gated board's evidence gate admits the row from this runner alone
# (notes-gate-verify-check, ar-7586).
reconcile_epics() {
  [ "$DISPATCH_EPIC_VERIFY" = 1 ] || return 0
  local board lib landed prof project id done_ title slug try out rc it why r
  local -A held=() nheld=()
  # the open board: an open row in another project can hold an epic open (epic_landed)
  board=$(notes board --json 2>/dev/null | jq -ce '.rows | arrays') || return 0
  lib=$(grep -v '^#' "$EPIC_LANDED_JQ") || return 1
  # one line per epic, on its home project, however many rollups list it (landed_epics, ar-8037)
  landed=$(notes projects --stats --json 2>/dev/null | jq -r --slurpfile b <(printf '%s' "$board") \
    --slurpfile map <(jq -c . "$DISPATCH_PROJECT_MAP" 2>/dev/null || echo '{}') "$lib"'
    ($b[0] | kidsof) as $kidsof
    | landed_epics($kidsof; $map[0] | epic_homes) | select(.automation != false)
    | [.profile, .project, .id, .done, (.title | gsub("[\t\n]"; " "))] | join("\u001f")') || return 0
  [ -n "$landed" ] || return 0
  while IFS=$'\x1f' read -r prof project id done_ title; do
    slug="verify-$id-$done_"; try=1
    # A slug the queue ever held is spent, with one exception. One lookup per try of a landed epic, active
    # or done: the whole queue is seconds to read every pass. One whose session ended with no PR (the head of its note is
    # settle_item's REAP_DIED_NOTE; an older run's, under `was:`, is not this one's) found
    # nothing, so it gets DISPATCH_FIX_TRIES runs as a board row does, each under its own slug
    # (verify-<epic>-<done>-t<N>), so the count needs no history read (ar-7592: two such epics sat in
    # landed_unverified). A hand return, any other close, an active item, or a show that answers but
    # does not parse keeps the slug spent.
    while it=$(agent-queue show "$slug" --json 2>/dev/null </dev/null); do
      { [ "$(jq -r '.status // ""' <<<"$it" 2>/dev/null)" = failed ] && [[ "$(note_head "$it")" == "session "*"$REAP_DIED_NOTE"* ]]; } || continue 2
      try=$((try + 1)); [ "$try" -le "$DISPATCH_FIX_TRIES" ] || continue 2
      slug="verify-$id-$done_-t$try"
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
    elif [ "$rc" -eq "$AQ_EX_OWNED" ]; then
      # a live item already works the epic's verify row (an earlier verify, its slug renamed by a leaf landed
      # since, or any item that took the row): that item's landing closes it, so this pass adds none (story_owner)
      :
    elif [ "$rc" -ne "$AQ_EX_FINISHED" ]; then
      say "could not queue the verify of epic $id on $project: ${out##*$'\n'}"
    fi
  done <<<"$landed"
  # One line a reason a pass: a pause or the gate holds the same epics on every pass until it lifts (#3975, ar-6520).
  for r in "${!held[@]}"; do
    say "the board's gate or daily cap held the verify of ${nheld[$r]} landed epic(s) (${held[$r]}): $r"
  done
}

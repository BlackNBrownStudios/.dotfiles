# shellcheck shell=bash
# epics.sh - reconcile_epics, the verify item for each landed epic. Sourced by fleet-dispatch, whose
# epic_verify_task, logline and DISPATCH_* settings it uses; split out because fleet-dispatch is at
# its file cap (shape-grow).

# reconcile_epics -- queue one verify item for each open epic whose every leaf has landed (fleet src/links_rules.rs,
# the reading fleet-bench's landed_unverified counts): its session gathers proof of the outcome and closes the epic
# on it (epic_verify_task), asking the human only when the proof is their word. Nothing else closes a landed epic (lifecycle.md, "Merged is not done"); once its checks are spent and no gap is live, the human gets one ask (epic-spent-ask, dispatch/epicask.rs, ar-11579).
# Its slug carries the epic's done count, so a check that found gaps waits for the gap rows to land, which raises the count and queues the next one; which
# held slugs stay spent, and when a gap that closed unlanded re-runs it, is epic_verify_slug's comment. A profile with board
# automation off gets none. Admission never holds its add (`from: auto:epics`, agent-queue admit),
# however deep the queue: one item per landed epic. Its story row carries `#of/<epic>` (--epic), so
# the item links the epic it checks; notes reads a `check(epics)` row as no leaf (epics::is_epic_check),
# so it neither holds the epic open nor raises the done count that would key a second verify.
# The board's daily intake cap does hold that story row (agent-queue story_owed, #3975), and then nothing
# is queued: the pass logs the held epics by reason once, and the next pass tries again. A gated board's
# evidence gate admits the row from this runner alone (notes-gate-verify-check, ar-7586).
# Its item carries needs:lease: the brief counts rows with `fleet-dispatch row-state --dry-run --json`, which
# reads the fleet lease holder's live state, so placement (lease.rs) starts it only there (verify-ar-8419-4 on a worker, ar-9407).
reconcile_epics() {
  local board landed prof project id done_ title slug again out rc why r ev
  local -A held=() nheld=() seen=()
  # the open board: an open row in another project can hold an epic open (epic_landed); its projects
  # count each Inbox (epic_gaps_live)
  board=$(notes board --json 2>/dev/null) && jq -e '.rows | arrays' <<<"$board" >/dev/null 2>&1 || return 0
  # The shared rule picks one record per epic, with its home project's metadata.
  landed=$(notes projects --stats --json 2>/dev/null | dispatch_store landed-epics \
    --board <(printf '%s' "$board") --map "$DISPATCH_PROJECT_MAP" | jq -r '.[] | select(.automation != false)
    | [.profile, .project, .id, .done, (.title | gsub("[\t\n]"; " "))] | join("\u001f")') || return 0
  [ -n "$landed" ] || return 0
  # the evidence store each brief names, made here so a session can save into it (epic_verify_task, ar-9787)
  ev=$(store_dir evidence --write) && mkdir -p "$ev" || { say "the evidence store did not resolve: no verify item is queued"; return 1; }
  while IFS=$'\x1f' read -r prof project id done_ title; do
    epic_verify_slug "$prof" "$id" "$done_" || { epic_gaps_live "$prof" "$id" || agent-queue show "$slug" --json 2>/dev/null </dev/null | dispatch_store epic-spent-ask --project "$project" --profile "$prof" --id "$id" --done "$done_" --title "$title"; continue; }
    out=$({ epic_verify_task "$prof" "$project" "$id" "$title" "$ev"; epic_again_note "$again" "$prof" "$project" "$id"; } \
| AGENT_QUEUE_START=0 agent-queue add --project "$project" --slug "$slug" --epic "$id" \
      --title "check(epics): verify $id $title" --priority high --tags "verify needs:lease" --from auto:epics 2>&1); rc=$?
    if [ "$rc" -eq 0 ]; then
      logline "queued $slug: every leaf of epic $id on $project has landed"
    elif [ "$rc" -eq "$AQ_EX_GATED" ]; then
      # agent-queue's last line only points "above"; the reason is its `no story row filed` line
      why=$(sed -n '/^agent-queue: no story row filed on [^:]*: /{s///p;q;}' <<<"$out")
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
  # One line a reason a pass: the cap holds the same epics on every pass until its day resets (#3975, ar-6520).
  for r in "${!held[@]}"; do
    say "the board's gate or daily cap held the verify of ${nheld[$r]} landed epic(s) (${held[$r]}): $r"
  done
}

# verify_floor_start -- the verify floor: one queued check(epics) verify item starts past the pace
# target while no other runs, through every other gate (gate: holds, account room and weekly pace, this machine's
# load and memory), so a landed epic is not held behind live sessions: verify-ar-10956-9 sat queued 8h at 11 live
# against a target of 8 (ar-11573). A pass runs only on the fleet lease holder (lease_guard), where its needs:lease
# placement starts it. The selector is reconcile_epics' item: from auto:epics with the verify tag (take_epic.rs queues
# plan chains from auto:epics too). Rc FLOOR_SHUT when none starts; a failed running-items read starts none.
verify_floor_start() {
  local sel='select(.from == "auto:epics" and ((" " + (.tags // "") + " ") | contains(" verify ")))' items why
  pass_queue && items=$(jq -c "$sel" <<<"$NEXT_QUEUED") && [ -n "$items" ] || return "$FLOOR_SHUT"
  why=$(agent-queue list --json --state running 2>/dev/null </dev/null | jq -rn "first(inputs | $sel) | .slug + \" runs\"") || why="the running items could not be read"
  [ -n "$why" ] || why=$(gate)
  [ -z "$why" ] || { say "verify floor: $(grep -c . <<<"$items") epic verify item(s) wait: $why"; return "$FLOOR_SHUT"; }
  VERIFY_PASS=1 FLOOR_QUIET=1 UNITS_FREE=2 start_items "$(head -n 1 <<<"$items")" 1
}

# epic_gaps_live <profile> <epic id> -- succeeds when the epic's gaps may still be live where its open count
# cannot see them: a line naming `#of/<id>` in the profile's outbox or any project's `## Inbox` (the sweep
# routes a gap's line by its `#p:`, not its epic's project), or an open or not yet resumed ask naming the epic; and when one of
# those reads failed, which the pass says once. Fails when none names it. Each read runs once a pass, into
# reconcile_epics' `seen`; the Inboxes read are those its `board` (`notes board --json`) counts lines in.
epic_gaps_live() {
  local k="outbox $1" pf=() p q
  [ -n "${seen[inboxes]+x}" ] || seen[inboxes]=$(jq -r '.projects[]? | select((.inbox // 0) > 0)
    | [.profile // "", .project] | join("\u001f")' <<<"$board" 2>/dev/null)
  [ -z "$1" ] || pf=(--profile "$1")
  [ -n "${seen[$k]+x}" ] || seen[$k]=$(notes "${pf[@]}" outbox list </dev/null 2>/dev/null) || seen[unread]+="$k "
  [ -n "${seen[inbox]+x}" ] || seen[inbox]=$(while IFS=$'\x1f' read -r p q; do
      [ -n "$q" ] || continue
      if [ -n "$p" ]; then notes --profile "$p" ptask "$q" inbox --json; else notes ptask "$q" inbox --json; fi </dev/null 2>/dev/null || exit 1
    done <<<"${seen[inboxes]}") || seen[unread]+="inbox "
  # an answered ask whose resume has not run yet still carries the epic: its resume queues the chosen action
  # (epic_answer_resume), and a check queued before it would own the epic's row and refuse that add (ar-11605)
  [ -n "${seen[asks]+x}" ] || seen[asks]=$(open_asks </dev/null && ask_read resumable --all </dev/null) || seen[unread]+="asks "
  if [ -n "${seen[unread]:-}" ]; then
    [ -n "${seen[said]+x}" ] || { seen[said]=1; say "could not read ${seen[unread]% }: a landed epic whose verify closed ok waits for a pass that can"; }
    return 0
  fi
  # A here-string, never a pipe into grep -q: grep leaves on its first match; with SIGPIPE ignored printf's
  # next write logs "Broken pipe" and pipefail reads the live gap as none (ar-9637).
  grep -qiE "#of/$2([^a-z0-9-]|\$)" <<<"${seen[$k]}"$'\n'"${seen[inbox]}" && return 0
  # the id as a whole token: `gm-5` names gm-5, not verify-gm-5-3 or gm-50
  grep -qiE "(^|[^a-z0-9-])$2([^a-z0-9-]|\$)" <<<"${seen[asks]}"
}

# epic_verify_slug <profile> <epic id> <done> -- sets reconcile_epics' `slug` to the epic's next verify slug,
# and `again` to the one before it when that one closed ok (epic_again_note); fails when the slug is spent.
# A slug the queue ever held is spent, with two exceptions, which share DISPATCH_FIX_TRIES runs as a board
# row does, each under its own slug (verify-<epic>-<done>-t<N>), so the count needs no history read. One
# lookup per try of a landed epic, active or done: the whole queue is seconds to read every pass.
# 1. Its session ended with no PR (the head of its note is settle_item's REAP_DIED_NOTE; an older run's,
#    under `was:`, is not this one's): it found nothing (ar-7592: two such epics sat in landed_unverified).
# 2. It closed ok with the epic open, and nothing live carries its gaps (epic_gaps_live): they closed
#    unlanded (dropped at intake, refused, returned to an Inbox and gone), so no landing raises the count
#    and nothing else would check the epic again (ar-6520: 16 epics sat in landed_unverified so).
# A hand return or cancel, any other close, an active item, or a show that answers but does not parse
# keeps the slug spent. It fails 1 with `slug` the last try's, which epic-spent-ask reads.
epic_verify_slug() {
  local try=1 it st
  slug="verify-$2-$3"; again=
  while it=$(agent-queue show "$slug" --json 2>/dev/null </dev/null); do
    try=$((try + 1)); [ "$try" -le "$DISPATCH_FIX_TRIES" ] || return 1
    st=$(jq -r '"\(.state // "") \(.status // "")"' <<<"$it" 2>/dev/null)
    if [ "${st#* }" = failed ] && [[ "$(note_head "$it")" == "session "*"$REAP_DIED_NOTE"* ]]; then again=
    elif [ "$st" = "done ok" ] && ! epic_gaps_live "$1" "$2"; then again=$slug
    else return 1; fi
    slug="verify-$2-$3-t$try"
  done
}

# epic_again_note <last slug> <profile> <project> <epic id> -- the brief's last line for a check after one that
# closed ok (epic_verify_slug's exception 2): it must not refile the closed gaps. Its close/refile/drop ask carries
# epic_answer_resume, so the answer queues the chosen action. Prints nothing with no last slug.
epic_again_note() { [ -z "$1" ] || echo "This is a second check. The last one ($1) closed with the epic open, and none of the gaps it named is live: no open row, outbox or Inbox line carries #of/$4 and no open ask names it, so they closed unlanded and no landing will queue another check. Read its note (agent-queue show $1 --json) and each gap row's close (notes board --json --id <id>). Do not file a closed gap again: when the outcome works now, close the epic on evidence as above; else post one agent-ask naming each gap and why it closed, with the options close=close the epic as it is, refile=refile the gaps, drop=drop the epic, and with this resume, which queues the chosen action once it is answered (so do not act on the answer yourself): --resume '$(epic_answer_resume "$2" "$3" "$4")'"; }

# epic_answer_resume <profile> <project> <epic id> -- the `run:` resume of a second check's close/refile/drop ask:
# on the answer it queues one item that carries out the chosen action. ask-resume runs it as `<command> "$1"`
# with the ask id as $1 (hence the closing `:`), after marking the ask resumed, so an add that queued nothing exits 1
# into its log; 4 (finished ok: this answer ran before) and 5 (the board took it) are filed.
# AGENT_QUEUE_START=0: dispatch starts the item under its gates, as reconcile_epics' own adds. An answer naming
# several options names them all. No single quote or backtick: the brief puts it in '...'.
# Why: asks c97dYi (apo-57) and HPsNAy (ar-6529) were answered refile with an empty resume and both epics sat
# in landed_unverified (ar-11605). Its title is a check(epics) row, so its story row holds no leaf.
epic_answer_resume() {
  local pf=${1:+ --profile $1}; printf '%s' "run: a=\$(agent-ask answer-names \"\$1\" | paste -sd- -); a=\${a:-other}; echo \"Epic $3 on $2: its second verify check asked whether to close it as it is, refile its gaps, or drop it, and ask \$1 was answered \$a; agent-ask show \$1 has the gaps and the answer in full. close: close the epic, notes$pf ptask $2 done $3 --proof naming ask \$1 and who answered it. refile: file each gap the ask names again under the epic, one row each with a goal: and a check: detail and #of/$3 (notes$pf ptask $2 --owner agent add, as a verify brief says), and leave the epic open. drop: notes$pf ptask $2 --owner agent drop $3 --why naming ask \$1. Any other answer: do what it says.\" | AGENT_QUEUE_START=0 agent-queue add --project $2 --epic $3 --slug \"$3-\$a-\${1,,}\" --title \"check(epics): \$a epic $3, the answer to ask \$1\" --priority high --from auto:epics || case \$? in 4|5) ;; *) exit 1 ;; esac; :"; }
# Rust or bash: Rust, `src/dispatch/`: the entry goes once every verb is native | carried by: hamster P239 | system: dispatch

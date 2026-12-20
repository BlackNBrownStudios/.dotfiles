# shellcheck shell=bash
# agent-queue lib/move.sh: reopen and start, and the outcome stamp of a close (outcome_store, also for backfill-outcome). move, claim, requeue and handoff are native: fleet src/queue/moveverbs.rs and handverbs.rs.
# Function definitions only; the entry point sources it (docs/architecture.md "Fleet code").

# reopen <slug> [--why <text>] -- put back an item a false close finished,
# such as a reap that read a live session as gone (ar-900, 2026-11-07: the shepherd had to move the
# file under the lock by hand). The latest done item with the slug goes to running with
# its session: and sessions: as they were, so the next reap reads it live again; status: and
# finished: go, note: says why and keeps the close's own note. Its board row, which the close
# un-started, is started again, after the queue lock is let go. Only a failed close is reopened: an ok
# one may have started the items after: it (pull_after, fleet src/queue/moveverbs.rs) and a cancel closed its session, so either is
# new work under the slug. A close returned behind an ask (end_reason: returned, reap's
# ask_home for a session that ended on one) is reopened too once the ask is answered: its resume lands under
# the item (agent-land --item, ar-8222). It is refused unless its row is open with every gate clear
# (returned_open) and no other live item works it, the caller's own aside (an ask-resume run's item shares
# the row, returned_free); its cancel stamps come off. --queue puts a failed close back in queued/ instead, as a
# new run of the same item (settle-after's retry answer, ar-10081): its session, window, host and the other launch
# stamps go as a move to queued drops them, so the next start launches it fresh, and the items after: it wait on
# it again; its row is started as a queued item's is.
cmd_reopen() {
  local usage="usage: agent-queue reopen <slug> [--why text] [--unland <owner>/<repo>#<N>] [--queue]"
  local slug="${1:?$usage}" to=running why="" unland="" f dest status note row prof st mark=run flag=()
  shift
  while [ $# -gt 0 ]; do
    case "$1" in
      --why) why="${2:?--why needs a reason}"; shift 2 ;;
      --unland) unland="${2:?--unland needs <owner>/<repo>#<N>}"; shift 2 ;;
      --queue) to=queued mark=start; shift ;;
      *) die "$usage" ;;
    esac
  done
  case "$why" in *$'\n'*) die "--why is one line" ;; esac
  [ -z "$unland" ] || [[ "$unland" =~ ^[^/[:space:]]+/[^/#[:space:]]+#[0-9]+$ ]] || die "--unland takes <owner>/<repo>#<N>, not $unland"
  [ "$to" = running ] || [ -z "$unland" ] || die "--queue runs a failed close again; --unland puts back an ok one: not both"
  # The row is read before the lock: notes may call agent-queue (a native move lets the lock go for it too, fleet src/queue/moveverbs.rs).
  local returned=''
  f="$(latest_done "$slug")"
  if [ -z "$unland" ] && [ "$to" = running ] && [ -n "$f" ] && is_returned "$f" && [ -z "$(find_item "$slug")" ]; then returned_open "$f"; returned=1; fi
  lock
  [ -z "$(find_item "$slug")" ] || die "$slug is still active: nothing to reopen"
  f="$(latest_done "$slug")"; [ -n "$f" ] || die "no finished item: $slug"
  [ -z "$returned" ] || returned_free "$slug" "$f"
  owner_check --self "$slug" --tags "$(fm_get "$f" tags)" --plan "$(fm_get "$f" plan)" --phases "$(fm_get "$f" phases)"
  status="$(fm_get "$f" status)" note="$(fm_get "$f" note)"
  if [ -n "$unland" ]; then
    unland_pr "$slug" "$f" "$unland" "$status"
  else
    [ "$status" = failed ] || [ -n "$returned" ] || die "$slug closed $status, not failed: that is new work under the slug (agent-queue add${status:+ --repeat})${status:+, or --unland <owner>/<repo>#<N> when it closed on a PR that was not its work}"
  fi
  header_del "$f" status finished outcome close_why
  [ -z "$returned" ] || { header_del "$f" end_reason cancelled_by cancel_why cancel_as cancel_cause; status=returned; }
  if [ "$to" = queued ]; then
    st="$(fm_get "$f" started)"
    [ -z "$st" ] || { fm_set "$f" requeued "$(now_utc)"; [ -n "$(fm_get "$f" first_started)" ] || fm_set "$f" first_started "$st"; }
    header_del "$f" end_reason session window started review origin lane_run host desk_start compact_window pos
  fi
  fm_set "$f" note "reopened from done ($status${unland:+, unlanded $unland}${note:+: $note})${why:+: $why}"
  dest="$(move_to "$f" "$to")" || die "could not move $f"
  item_event item-moved "$dest" --to "$to" --why "done ($status) -> $to: reopened${why:+: $why}"
  echo "$slug: done -> $to (reopened, was $status)"
  # The row, through notes, the rows' one writer (it leaves a row already started as it is), read as
  # fleet-dispatch's settle_row un-started it: no profile is notes' default, no owner is the agent.
  row="$(item_row "$dest")" prof="$(fm_get "$dest" profile)"
  [ -n "$row" ] || return 0
  case "$(fm_get "$dest" owner)" in '' | agent) flag=(--owner agent) ;; esac
  unlock
  # An ok close closed the row too: it opens again, its proof off, before it is started. A row
  # that is not closed (the close never reached it) has nothing to reopen, so start still runs.
  if [ -n "$unland" ]; then
    notes ${prof:+--profile "$prof"} ptask "${row%%:*}" "${flag[@]}" reopen "${row#*:}" --why "closed on $unland, not its work${why:+: $why}" >/dev/null 2>&1 ||
      echo "agent-queue: $slug: board row ${row#*:} on ${row%%:*} was not reopened; if it is closed: notes ${prof:+--profile $prof }ptask ${row%%:*} ${flag[*]} reopen ${row#*:} --why <why>" >&2
  fi
  notes ${prof:+--profile "$prof"} ptask "${row%%:*}" "${flag[@]}" start "${row#*:}" >/dev/null 2>&1 ||
    die "$slug is $to, but its board row ${row#*:} on ${row%%:*} could not be started again: notes ${prof:+--profile $prof }ptask ${row%%:*} ${flag[*]} start ${row#*:}"
  mark_row "$dest" "$mark"
  echo "$slug: board row ${row#*:} started again"
}

# unland_pr <slug> <done file> <owner>/<repo>#<N> <status> -- a false ok close (agent-land took a side PR
# from another repo, 2026-11-07): that PR comes off the item, its merge commit with it, so the item's own
# PR lands on it as its first.
unland_pr() {
  local slug="$1" f="$2" unland="$3" status="$4" refs=() oids=() kr=() ko=() i cp
  [ "$status" = ok ] || die "--unland undoes an ok close, and $slug closed ${status:-with no status}"
  read -ra refs <<<"$(fm_get "$f" pr)"
  read -ra oids <<<"$(fm_get "$f" merged)"
  # The lists are kept in step (set clears merged: with pr:); one out of step names no commit by index.
  [ "${#oids[@]}" -eq 0 ] || [ "${#oids[@]}" -eq "${#refs[@]}" ] ||
    die "$slug records ${#refs[@]} pr: and ${#oids[@]} merged: entries, not in step: agent-queue set $slug pr=<refs> merged=<shas> first"
  for i in "${!refs[@]}"; do
    # A bare ref is the PR by its number, as once_done reads it.
    [ "${refs[i],,}" = "${unland,,}" ] || [ "${refs[i]}" = "${unland##*#}" ] || kr+=("${refs[i]}") ko+=("${oids[i]:-}")
  done
  [ "${#kr[@]}" -lt "${#refs[@]}" ] || die "$slug records pr:${refs[*]:-nothing}, not $unland"
  fm_set "$f" pr "${kr[*]}"
  fm_set "$f" merged "${ko[*]}"
  cp="$(fm_get "$f" closing_pr)"
  [ "${cp,,}" != "${unland,,}" ] || header_del "$f" closing_pr
}

# returned_free <slug> <done file> -- under the lock: dies unless the item is still closed returned and no
# other live item works its row, the caller's own $AGENT_QUEUE_ITEM aside (an ask-resume run's item shares it).
returned_free() {
  local row own
  is_returned "$2" || die "$1 closed again while its row was read: run the reopen again"
  row="$(item_row "$2")"
  [ -n "$row" ] || return 0
  own="$(live_owner row "$row" "${AGENT_QUEUE_ITEM:-}")" || die "could not check the queue for an item on row ${row#*:}"
  own="${own%%$'\t'*}"
  [ -z "$own" ] || die "$1 was returned to its row ${row#*:}, and $own works that row now: land under it (agent-land <N> --item $own)"
}

# is_returned <done file> -> rc 0 when the item closed returned to its board row (cmd_return), not cancelled for good.
is_returned() { [ "$(fm_get "$1" status)" = cancelled ] && [ "$(fm_get "$1" end_reason)" = returned ]; }

# returned_open <done file> -- dies unless the item went back to its row behind an ask (reap's ask_home: the row
# carries #ask/<id>) and that row is still open with every gate on it clear: the ask answered, nothing else it
# waits on (an after/ a settle-after return keeps) pending. A row closed or dropped since is no work to reopen.
returned_open() {
  local row prof feed tags slug rc=0
  slug="$(fm_get "$1" slug)" row="$(item_row "$1")" prof="$(fm_get "$1" profile)"
  [ -n "$row" ] || die "$slug was returned with no board row, so no ask holds it: nothing to reopen"
  feed="$(notes ${prof:+--profile "$prof"} board --json --id "${row#*:}" 2>/dev/null)" ||
    die "could not read board row ${row#*:} on ${row%%:*}: try again once notes answers"
  tags="$(jq -r --arg p "${row%%:*}" --arg k "${row#*:}" '[.rows[]? | select(.project == $p and .id == $k and (.state == "open" or .state == "doing"))][0]
    | if . == null then "" else "open " + ((.tags_cased // .tags // []) | join(" ")) end' <<<"$feed" 2>/dev/null)"
  [ -n "$tags" ] || die "$slug was returned to its row ${row#*:} on ${row%%:*}, which is no longer open (closed or dropped): nothing to reopen"
  tags="${tags#open}"
  [[ " $tags " == *" ask/"* ]] ||
    die "$slug was returned to its row ${row#*:} behind no ask (gates:${tags:- none}): that row starts again when its gates clear, not by a reopen"
  # shellcheck disable=SC2086 # tags is the row's space-separated tag list
  (cmd_gate $tags) >/dev/null 2>&1 || rc=$?
  [ "$rc" -ne 3 ] || die "$slug was returned to its row ${row#*:} behind gates that still wait: agent-queue gate$tags (one that can never clear, a cancelled ask, needs that ask settled or its tag taken off the row)"
  [ "$rc" -eq 0 ] || die "could not read the gates on row ${row#*:} (agent-queue gate$tags): try again once notes answers"
}

# outcome_store <op> <args>... -- a store op of the outcome stamp (fleet src/queue/outcome.rs, which holds the rule), with
# what it reads past the item's header: kinds.json (fleet-dispatch's DISPATCH_KINDS), each kind's exit, and UNRATED_ENDS.
outcome_store() {
  local op="$1"
  shift
  aq_store "$op" --kinds "${DISPATCH_KINDS:-$HOME/.config/fleet-dispatch/kinds.json}" --unrated "$UNRATED_ENDS" "$@"
}

# stamp_outcome <file> -- write the done item's outcome: from its own header, with the lock held. Every close calls
# it (cancel_close; a native move done stamps it in process), and so does a set on a done item, since status, pr, type or from can change.
stamp_outcome() {
  item_write_ok "$1"
  outcome_store outcome-stamp "$1" --held || store_rc $?
}

# start_at_add <file> <slug> <priority> -- start a just-queued item now, unless it waits its turn, a desk resource
# goes to a better-ranked waiter first, or dispatch is held (the store op start-at-add, fleet src/queue/writers.rs).
# The starter writes this item back through this script: the lock is let go first.
start_at_add() { unlock; gate_store start-at-add "$1" "$2" "$3"; }

# start <slug> -- start a queued item now through start_at_add, with its guards (a low one, a desk
# wait and the dispatch hold keep it queued). fleet-dispatch reap calls it for a requeued item of the human's.
cmd_start() {
  local slug="${1:?usage: agent-queue start <slug>}" f
  f="$(find_item "$slug")" && [ "$(state_of "$f")" = queued ] || die "$slug is not queued"
  [ "$(fm_get "$f" from)" = human ] || die "$slug is not the human's: only a pass starts it"
  start_at_add "$f" "$slug" "$(fm_get "$f" priority)"
}

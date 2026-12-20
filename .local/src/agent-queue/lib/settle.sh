# shellcheck shell=bash
# agent-queue lib/settle.sh: settle-after: settling the after: chain behind an item that closed failed, with the ask and answer settle steps. cancel, drop and drop-evidence (fleet src/queue/cancelverbs.rs) and return and reclose (returnverbs.rs) are native, and settle-after calls their store ops.
# Function definitions only; the entry point sources it (docs/architecture.md "Fleet code").

# cancel_guard <file> [<ask>] -> die when a session or script cancels work the human asked for, or an
# item whose open PR no other live item owns, without the ask or quote that allows it.
cancel_guard() { hold_run cancel-guard "$1" --ask "${2-}" || store_rc $? || exit 1; }
# dead_root <file> -> "<slug> <status>": the first slug in the item's after: that closed other than ok, the
# one its dead hold names (hold_for). Fails when none did.
dead_root() { hold_call dead-root "$1" || store_rc $?; }

# return_chain <slug> <why> <ask> <drop> [<failed slug> <cause>] -- the return of the items the caller named in its
# files array, the item first, under the lock it holds (fd 8), which the op lets go (fleet src/queue/returnchain.rs).
# With a failed slug (settle-after) the chain is only the items after that failed item, each recording <cause>.
return_chain() {
  hold_call return-chain --slug "$1" --why "$2" --ask "$3" --drop "$4" --failed "${5-}" --cause "${6-}" \
    --files "$(printf '%s\n' "${files[@]}")" --aq-by "${AQ_BY:-}" --unlock-fd 8 || store_rc $?
}

# settle-after <slug> [<ask id>] | --all -- the queued items after: an item that closed failed (chain_of, the
# failed item left out), which hold_for reads as dead for good (ar-6144). They go back to their board rows,
# each still waiting on the failed item's row (#after/<its id>, return_chain), when that row runs again on
# its own: the failed item has a row, every item after it has one, none is the human's work (human_work), and
# the row has tries left (settle_tries). Each closes returned, its cancel_cause naming the failed item, and
# the record says "returned: <slug> failed". Otherwise one ask is filed for the chain (settle_ask): its id
# goes on each item as dead_ask:, so a later call files none while it is pending and acts on its answer
# once answered (return, retry, drop); the ask's resume runs this again with its id. Before any of that, a live
# item that took over the failed one's PR takes the items waiting on it, with no return and no ask (settle_regate),
# and a chain of validate items closes cancelled with no ask (settle_validates). A slug live again, closed
# other than failed, or with nothing after it, is left alone. --all runs it for each failed slug a queued
# item's dead hold names: the tick's guard (fleet-dispatch reap) for a failed close that settled nothing.
cmd_settle_after() {
  local usage="usage: agent-queue settle-after <slug> [<ask id>] | --all"
  [ "${1:-}" != --all ] || { settle_after_all; return; }
  local slug="${1:?$usage}" aid="${2:-}" g i have="" row end left="" why="" rowless="" human="" SF
  local -a chain=() files=()
  # A slug still queued is no failed close: its own ask may be dead (settle_dead_ask), which leaves any other alone.
  [ -z "$(find_item "$slug")" ] || { settle_dead_ask "$slug" "$aid"; return; }
  # One settle at a time, from the check for an ask to its stamp: the move's own settle and a reap tick's
  # --all in the seconds an ask takes to post would each file one. A settle that waits past LOCK_WAIT
  # leaves the chain to the one running, and the next tick reads what it did.
  mkdir -p "$AQ_DIR" && exec 9>>"$AQ_DIR/.settle.lock" && flock -w "$LOCK_WAIT" 9 ||
    { echo "agent-queue: another settle-after holds $AQ_DIR/.settle.lock, so $slug is left to it" >&2; return 0; }
  lock
  settle_chain "$slug" || { unlock; return 0; }
  # No return and no ask: another live item took over the failed one's PR, so the items waiting on it wait on that item
  # now (settle_regate), or the chain is validate items, which have nothing left to review (settle_validates_drop).
  if settle_regate "$slug"; then unlock; return 0; fi
  ! settle_validates || { settle_validates_drop "$slug"; return; }
  have="$(settle_have)"
  row="$(item_row "$SF")" end="$(fm_get "$SF" end_reason)"
  for i in "${!files[@]}"; do
    [ -n "$(item_row "${files[i]}")" ] || rowless+=" ${chain[i]}"
    ! human_work "$(fm_get "${files[i]}" from)" "$(fm_get "${files[i]}" tags)" || human+=" ${chain[i]}"
  done
  unlock
  # An ask filed before this close was about an earlier failure of <slug> (a repeat that failed again): it decides nothing now.
  [ -z "$have" ] || [ "$(ask_created "$have")" -ge "$(date -d "$(fm_get "$SF" finished)" +%s 2>/dev/null || echo 0)" ] || have=""
  # A resume names its ask: one the chain no longer waits on is spent.
  [ -z "$aid" ] || [ "$aid" = "$have" ] || return 0
  if [ -n "$have" ]; then
    case "$(ask_pending "$have")" in
      "") SETTLE_RESUME=$aid settle_answer "$slug" "$have"; return ;;
      # Cancelled or gone, it decides nothing: ask again.
      cancelled* | "no such ask") ;;
      *) settle_stamp "$slug" "$have"; return 0 ;;
    esac
  fi
  [ -n "$row" ] || why="$slug has no board row to run again"
  [ -z "$rowless" ] || why="${rowless# } has no board row to go back to"
  [ -z "$human" ] || why="${human# } is work the human asked for"
  if [ -z "$why" ]; then
    left="$(settle_tries "$SF")"
    [ "$left" != 0 ] || why="its row ${row#*:} has no tries left"
  fi
  [ -z "$why" ] || { settle_ask "$slug" "$why" "$row" "$rowless" "$end"; return; }
  [ -n "$left" ] || echo "agent-queue: the tries left on $slug's row ${row#*:} could not be read (fleet-dispatch row-tries), so the items after it go back to the board, where that row's own retry gate still holds it" >&2
  local err rc=0
  # A return files no ask, and settle_chain re-reads the chain under the queue lock: the settle lock goes.
  exec 9>&-
  err="$(scratch_mktemp)" || { echo "agent-queue: no scratch dir for the return of $slug's chain, so it is left queued" >&2; return 1; }
  ( lock; settle_chain "$slug" || { unlock; exit 0; }
    return_chain "$slug" "$slug failed" "" "" "$slug" "$(settle_cause "$slug" "$end")" ) 2>"$err" || rc=$?
  why="$(grep -m1 . "$err")"; cat "$err" >&2; rm -f "$err"
  [ "$rc" != 0 ] || return 0
  # A return that refused before closing anything (an after: with no board form) leaves the items queued: ask, or every tick refuses again.
  exec 9>>"$AQ_DIR/.settle.lock" && flock -w "$LOCK_WAIT" 9 && [ -z "$(settle_have "$slug")" ] &&
    settle_ask "$slug" "returning them failed: ${why#agent-queue: }" "$row" "$rowless" "$end" || true
  return "$rc"
}

# settle_taker <slug> -> the live item that took over the failed <slug>'s work, if any: another active item of
# the same project, outside the caller's chain, that lists a PR the failed item listed (pr: or open_pr:), else
# one that names #of/<slug> in its brief and lists a PR. A PR either side marks partial: yes is shared by design
# (a multi-phase PR), so it is no takeover. The caller holds the lock and has SF and chain from settle_chain. An
# item that already closed ok is not searched (done/ is large and the tick is frequent); a miss falls to the
# return or the ask. Every active item is read in one awk pass (TAKER_AWK): this runs under the exclusive lock on
# each reap tick, and forks per item held it past LOCK_WAIT with ~290 items under load (ar-10204).
settle_taker() {
  local slug=$1 proj prs t s st p tp part of via="" fl=()
  proj="$(fm_get "$SF" project)"
  prs=" $(fm_get "$SF" pr) $(fm_get "$SF" open_pr) "
  [ -z "$(fm_get "$SF" partial)" ] || prs=" "
  for st in queued running review; do mapfile -t -O "${#fl[@]}" fl < <(items_in "$AQ_DIR/$st"); done
  while IFS=$'\x1f' read -r s p tp part of; do
    [ "$s" != "$slug" ] && [ "$p" = "$proj" ] || continue
    case " ${chain[*]} " in *" $s "*) continue ;; esac
    [[ "$tp" == *[![:space:]]* ]] && [ -z "$part" ] || continue
    for t in $tp; do [[ "${prs,,}" != *" ${t,,} "* ]] || { printf '%s' "$s"; return 0; }; done
    [ -n "$via" ] || [ "$of" != 1 ] || via=$s
  done < <(LC_ALL=C awk -v of="#of/$slug" "$COMMENTS_AWK$TAKER_AWK" "${fl[@]}" /dev/null 2>/dev/null)
  [ -n "$via" ] && printf '%s' "$via"
}

# TAKER_AWK: for each item file operand, in order, one line of \037-joined fields: slug, project, "<pr> <open_pr>",
# partial (each the header's first value, as fm_get reads it), and 1 when the body (fm_body: the comment block cut)
# or tags hold the word `of` (words split on anything but A-Za-z0-9#/_.-), else 0. An empty file prints nothing.
TAKER_AWK='function emit(  t) { if (!started) return; cm_split(b); t = " " CM_TASK " " h["tags"] " "; gsub("[^A-Za-z0-9#/_.-]", " ", t)
  printf "%s\037%s\037%s %s\037%s\037%d\n", h["slug"], h["project"], h["pr"], h["open_pr"], h["partial"], index(t, " " of " ") ? 1 : 0 }
FNR == 1 { emit(); started = 1; split("", h); b = ""; n = 0; body = 0 }
body { b = b (n++ ? "\n" : "") $0; next } $0 == "---" { body = 1; next }
{ if (match($0, /^[^:]+:/)) { k = substr($0, 1, RLENGTH - 1); if (!(k in h)) { v = substr($0, RLENGTH + 1); sub(/^ +/, "", v); h[k] = v } } }
END { emit() }'

# settle_regate <slug> -- re-gate each queued item that waits directly on the failed <slug> onto its taker
# (settle_taker): the <slug> in its after: becomes the taker, and the record gets an item-set line. Every item
# in the chain loses its dead_ask:. A plan phase's after: is marked by hand (after_by_hand, as set does), so
# the next phases-resolve does not write the failed phase back. Returns 0 when a taker was found and every write
# took, 1 otherwise (the caller then goes on to the return or the ask). The caller holds the lock and has settled
# the chain (settle_chain). A pending ask the dead hold filed earlier is left to its resume, which finds nothing
# waiting.
settle_regate() {
  local slug=$1 taker i w new rc=0
  taker="$(settle_taker "$slug")" || return 1
  for i in "${!files[@]}"; do
    waits_on "${files[i]}" "$slug" || continue
    new=""
    for w in $(fm_get "${files[i]}" after); do
      [ "$w" != "$slug" ] || w=$taker
      new+="${new:+ }$w"
    done
    new="$(word_list "$new")"
    fm_set "${files[i]}" after "$new" || { rc=1; continue; }
    [ -z "$(fm_get "${files[i]}" phase_keys)" ] || fm_set "${files[i]}" after_by_hand yes || rc=1
    item_event item-set "${files[i]}" --why "after=$new: $slug failed, $taker took over its PR" || true
    echo "re-gated ${chain[i]} onto $taker, which took over the PR of failed $slug"
  done
  settle_unstamp || rc=1
  return "$rc"
}

# settle_unstamp -- every item in the caller's chain loses its dead_ask:, so the next settle-after asks afresh. The
# caller holds the lock and has settled the chain (settle_chain); returns 1 when a write did not take.
settle_unstamp() {
  local g rc=0
  for g in "${files[@]}"; do [ -z "$(fm_get "$g" dead_ask)" ] || header_del "$g" dead_ask || rc=1; done
  return "$rc"
}

# settle_validates -- every item in the caller's chain is a validate item (tag validate) that is not the human's work,
# so a drop needs no ask: a validate item reviews one head of the PR of the item it waits on, which failed, and a later
# landing of that PR files its own (fleet-dispatch validate files one again once the last closed with no verdict);
# cancel_guard refuses to drop the human's work with no ask. The caller holds the lock and has settled the chain.
settle_validates() {
  local g
  for g in "${files[@]}"; do
    [[ " $(fm_get "$g" tags) " == *" validate "* ]] && ! human_work "$(fm_get "$g" from)" "$(fm_get "$g" tags)" || return 1
  done
}

# settle_validates_drop <slug> -- drop the validate chain after the failed <slug> with no ask, each item's own row
# with it (the row its add filed, not the failed item's): un-started instead, it would be judged and filed again
# behind the same failed item. A keep answer held four of them for good from 12-07 (ar-10081). The caller holds
# both locks (settle_validates); both go.
settle_validates_drop() {
  unlock; exec 9>&-
  ( lock; settle_chain "$1" || { unlock; exit 0; }
    return_chain "$1" "$1 failed, so there is nothing left to validate" "" 1 "$1" "$(settle_cause "$1" "$(fm_get "$SF" end_reason)")" )
}

# ask_created <id> -> when the ask was filed, as epoch seconds; 0 when that cannot be read.
ask_created() {
  local f c
  f="$(compgen -G "$AQ_ASKS/*/$1.md" | awk 'NR == 1')"
  [ -n "$f" ] && c="$(sed -n '/^created: /{s///p;q;}' "$f")" && date -d "$c" +%s 2>/dev/null || echo 0
}

# settle_have [<slug>] -> the dead_ask: one of the items after the failed <slug> names, if any; with no slug, of
# the caller's files array, under the lock it holds.
settle_have() {
  local g SF
  if [ -n "${1-}" ]; then
    local -a chain=() files=()
    lock_read; settle_chain "$1" || { unlock_read; return 0; }; unlock_read
  fi
  for g in "${files[@]}"; do fm_get "$g" dead_ask | grep . && return 0; done
  return 0
}

# settle_cause <slug> <end> -> the cancel_cause of an item returned after the failed <slug>.
settle_cause() { printf 'returned with %s, which closed failed%s' "$1" "${2:+ (end $2)}"; }

# settle_chain <slug> -> fills the caller's chain and files arrays with the queued items after: the done-failed
# item <slug> (chain_of, <slug> left out) and sets SF to its file; fails when <slug> is live again, did not
# close failed, or nothing waits on it. The caller holds the lock.
settle_chain() {
  local s g
  chain=() files=()
  [ -z "$(find_item "$1")" ] || return 1
  SF="$(latest_done "$1")"
  [ -n "$SF" ] && [ "$(fm_get "$SF" status)" = failed ] || return 1
  while IFS=$'\t' read -r s g; do [ "$s" = "$1" ] || { chain+=("$s"); files+=("$g"); }; done < <(aq_store chain-of --slug "$1" --file "$SF")
  [ "${#chain[@]}" -gt 0 ]
}

# settle_tries <failed file> -> the tries its row has left after this failure, as fleet-dispatch's retry gate
# counts them (row-tries: DISPATCH_FIX_TRIES less the failures since the row's last `cleared`, 0 once one holds
# it), or nothing when that cannot be read. This failure counts unless its end says nothing about the model
# (unrated_end) or it was a return, as settle_row records it.
settle_tries() {
  local row lane end n
  row="$(item_row "$1")" lane="$(fm_get "$1" owner)" end="$(fm_get "$1" end_reason)"
  n="$(fleet-dispatch row-tries "${row%%:*}" "${lane:-agent}" "${row#*:}" "$(fm_get "$1" slug)" </dev/null 2>/dev/null 9>&-)"
  [[ "$n" =~ ^[0-9]+$ ]] || return 0
  unrated_end "$end" || [ "$end" = returned ] || [ "$n" -eq 0 ] || n=$((n - 1))
  printf '%s' "$n"
}

# settle_ask <slug> <why> <row> <rowless> <end> -- file the chain's one ask: return (every item after it has a
# row) or retry, and drop. Its resume runs settle-after with the ask id; settle_stamp marks the items. There is no
# keep: an item kept behind a failed one waited until someone queued that one again, which nobody did, and the judge
# answered keep because it was recommended (ar-10081). Retry queues the failed item again (reopen --queue), so the
# items start once it lands; it is recommended once, while its row has tries left, and never after a retry that
# failed again (settle_retry:), so a chain is not held on an item that keeps failing.
settle_ask() {
  local slug=$1 why=$2 row=$3 rowless=$4 end=$5 SF title note list n opts rec ctx q aid again
  local -a chain=() files=()
  lock_read
  settle_chain "$slug" || { unlock_read; return 0; }
  unlock_read
  title="$(fm_get "$SF" title)"; [ -n "$title" ] || title="$(fm_body "$SF" | awk 'NR==1')"
  note="$(fm_get "$SF" note)"
  list="${chain[*]}" n=${#chain[@]}
  if [ -z "$rowless" ]; then
    local wait="no longer waiting on $slug, which has no row"
    [ -z "$row" ] || wait="each waiting on the row ${row#*:} of $slug to land"
    [[ "$why" != *"no tries left"* ]] || wait+=", which its failures hold until the ask about that row is answered retry"
    opts="return=send $list back to their board rows, $wait, to be judged and started again"
    rec=return
  else
    again="$(fm_get "$SF" settle_retry)"
    opts="retry=queue $slug again as it is, so $list start once it lands${again:+ (it failed again after the retry ask $again answered)}"
    rec=drop
    [ -n "$again" ] || { [ -n "$row" ] && [ "$(settle_tries "$SF")" = 0 ]; } || rec=retry
  fi
  opts+="|drop=drop $list from the queue and close their board rows undelivered"
  ctx="A queue item is one task an agent session works; a board row is that task's line on the board, which dispatch turns into an item. $slug (${title:0:120}) closed failed${end:+ (end $end)}${note:+: ${note:0:200}}. The $n queued items after it ($list) start only once it lands, so as they are they never start. They were not sent back on their own because $why."
  q="$slug failed: what happens to the $n queued items waiting on it?"
  aid="$(settle_post "$slug" "$SF" "$opts" "$rec" "the items wait on $slug for good" "$ctx" "$q")" ||
    { echo "agent-queue: the ask for the $n items after failed $slug did not post ($aid), so they stay as they are for the next settle-after" >&2; return 1; }
  settle_stamp "$slug" "$aid"
  echo "asked $aid: $slug failed, $n items after it ($list)"
}

# settle_post <slug> <file> <options> <recommend> <why> <context> <question> -> the id of the gate ask a settle files
# about the chain of <slug>, in <file>'s project and profile, its resume running settle-after <slug> with that id;
# fails printing why it did not post.
settle_post() {
  local prof err aid
  prof="$(fm_get "$2" profile)"
  err="$(scratch_mktemp)" || { echo "no scratch dir for agent-ask's stderr"; return 1; }
  aid="$(env -u CLAUDE_CODE_SESSION_ID -u AGENT_QUEUE_ITEM -u TMUX -u TMUX_PANE -u AGENTCTL_NAME \
    AGENT_ASK_ROOT="$AQ_ASKS" PROJECT_MAP_FILE="$AQ_MAP" "$AQ_ASK" post --kind gate --project "$(fm_get "$2" project)" \
    ${prof:+--profile "$prof"} \
    --options "$3" --recommend "$4" --why "nothing else decides it: $5" \
    --context "$6" --resume "run: agent-queue settle-after $1" -- "$7" </dev/null 2>"$err" 8>&- 9>&- | tail -n 1)"
  if ! [[ "$aid" =~ ^[A-Za-z0-9_-]+$ ]]; then grep -m1 . "$err"; rm -f "$err"; return 1; fi
  rm -f "$err"
  printf '%s' "$aid"
}

# settle_stamp <slug> <ask id> -- each queued item after the failed <slug> that does not name the ask yet gets
# dead_ask: <id>, and the record an item-set line for it (the queue stage takes only item-* actions, flow.json).
settle_stamp() {
  local slug=$1 aid=$2 i SF
  local -a chain=() files=()
  lock
  settle_chain "$slug" || { unlock; return 0; }
  for i in "${!files[@]}"; do
    [ "$(fm_get "${files[i]}" dead_ask)" != "$aid" ] || continue
    fm_set "${files[i]}" dead_ask "$aid"
    item_event item-set "${files[i]}" --why "dead_ask=$aid: $slug failed"
  done
  unlock
}

# settle_answer <slug> <ask id> -- act on the answered ask of the chain after the failed <slug>: return sends
# the items back to their rows, drop closes them and their rows (cancel_guard reads the ask), retry queues the failed
# item again (reopen --queue), the items keeping their after: on it, then stamps it settle_retry: <ask id>
# once it is queued, so a reopen that refused leaves no stamp for a retry that never ran. Each item loses its dead_ask:
# first, so a retry that does not take, or fails again, is asked afresh. keep, the option asks
# offered before ar-10081, which left them waiting for good, only takes their dead_ask: off, so the next settle-after
# asks again with these options. An answer that picks no option is said, and leaves them.
settle_answer() {
  local slug=$1 aid=$2 pick ans SF
  local -a chain=() files=()
  exec 9>&-
  settle_pick "$aid" return drop retry keep
  case "$pick" in
    keep)
      ( lock; settle_chain "$slug" || { unlock; exit 0; }; settle_unstamp; rc=$?; unlock; exit "$rc" ) ;;
    retry)
      ( lock; settle_chain "$slug" || { unlock; exit 0; }
        settle_unstamp || { unlock; exit 1; }
        unlock
        "$AQ_BIN/agent-queue" reopen "$slug" --queue --why "retry: ask $aid on the ${#chain[@]} items after it"; rc=$?
        lock; f="$(find_item "$slug")"; [ -z "$f" ] || fm_set "$f" settle_retry "$aid" || rc=1; unlock; exit "$rc" ) ;;
    return | drop)
      ( lock; settle_chain "$slug" || { unlock; exit 0; }
        return_chain "$slug" "$slug failed" "$aid" "$([ "$pick" = return ] || echo 1)" "$slug" "$(settle_cause "$slug" "$(fm_get "$SF" end_reason)")" ) ;;
    # Said on the ask's resume, the call that names it, not on every tick after: it is kept until settled by hand.
    *) [ -z "${SETTLE_RESUME-}" ] || echo "agent-queue: ask $aid on the items after failed $slug is answered '${ans:-nothing}', which picks none of its options, so they stay queued: settle them by hand (agent-queue return <slug> --why <why>)" >&2 ;;
  esac
}

# settle_pick <ask id> <option>... -- sets the caller's pick to the option the answered ask picks: its answer's first
# word when that is one of <option>, else the one option agent-ask answer-names finds in it, else nothing; and ans
# to that first word.
settle_pick() {
  local aid=$1 f names o
  shift
  f="$(compgen -G "$AQ_ASKS/*/$aid.md" | awk 'NR == 1')"
  ans="$(sed -n '/^answer: /{s///p;q;}' "$f")"; ans="${ans%% *}"; ans="${ans%[.,;:!]}"
  for o in "$@"; do [ "${ans,,}" != "$o" ] || { pick=$o; return 0; }; done
  names="$(AGENT_ASK_ROOT="$AQ_ASKS" "$AQ_ASK" answer-names "$aid" 2>/dev/null)" pick=""
  [ "$(grep -c . <<<"$names")" != 1 ] || pick="${names,,}"
}

# settle_after_all -- settle-after for each failed slug the dead hold of a queued item names (dead_root), then
# settle_dead_ask for each queued item whose own ask: hold is dead (dead_ask_tag).
settle_after_all() {
  local g root rc=0
  local -A roots=() asks=()
  lock_read
  while IFS= read -r g; do
    if root="$(dead_root "$g")"; then [ "${root#* }" != failed ] || roots[${root% *}]=1
    elif [ -n "$(dead_ask_tag "$g")" ]; then asks[$(fm_get "$g" slug)]=1; fi
  done < <(items_in "$AQ_DIR/queued")
  unlock_read
  for root in "${!roots[@]}"; do ( cmd_settle_after "$root" ) || rc=1; done
  for root in "${!asks[@]}"; do ( settle_dead_ask "$root" ) || rc=1; done
  return "$rc"
}

# settle_dead_ask <slug> [<ask id>] -- a queued item whose ask: hold can never release (ask_dead: cancelled, gone,
# or answered with another option) goes back to its board row with the queued items after it, as a return sends
# them: its row carries that #ask/ gate (writers.rs pending_gates), so the board settles it as any dead ask gate (fleet-dispatch
# settle_answered_gates: posed again, followed to a joined ask, dropped or held). The board row owns a wait on the
# human, not the queue. An item in that chain with no row cannot carry it, so one ask is filed instead (release
# the item off the closed ask, or drop the chain), its id stamped as hold_ask: on the item (not dead_ask:, which
# settle_have reads for a failed after:); its resume runs this again with the id. A slug not queued, or with no
# dead ask, is left alone.
settle_dead_ask() {
  local slug=$1 aid=${2-} have rowless="" stale="" i da err rc=0 why
  local -a chain=() files=()
  mkdir -p "$AQ_DIR" && exec 9>>"$AQ_DIR/.settle.lock" && flock -w "$LOCK_WAIT" 9 ||
    { echo "agent-queue: another settle-after holds $AQ_DIR/.settle.lock, so $slug is left to it" >&2; return 0; }
  lock_read
  dead_ask_chain "$slug" || { unlock_read; return 0; }
  have="$(fm_get "${files[0]}" hold_ask)"
  for i in "${!files[@]}"; do [ -n "$(item_row "${files[i]}")" ] || rowless+=" ${chain[i]}"; done
  unlock_read
  [ -z "$aid" ] || [ "$aid" = "$have" ] || return 0
  if [ -n "$have" ]; then
    case "$(ask_pending "$have")" in
      "") SETTLE_RESUME=$aid dead_ask_answer "$slug" "$have"; return ;;
      cancelled* | "no such ask") stale=$have ;;
      *) return 0 ;;
    esac
  fi
  [ -z "$rowless" ] || { dead_ask_post "$slug" "${rowless# } has no board row to carry the gate"; return; }
  exec 9>&-
  err="$(scratch_mktemp)" || { echo "agent-queue: no scratch dir for the return of $slug's chain, so it is left queued" >&2; return 1; }
  ( lock; dead_ask_chain "$slug" || { unlock; exit 0; }
    return_chain "$slug" "its $da hold never releases" "" "" ) 2>"$err" || rc=$?
  why="$(grep -m1 . "$err")"; cat "$err" >&2; rm -f "$err"
  [ "$rc" != 0 ] || return 0
  # A return that refused before closing anything leaves the items queued: ask, or every tick refuses again.
  exec 9>>"$AQ_DIR/.settle.lock" && flock -w "$LOCK_WAIT" 9 || return "$rc"
  lock_read
  dead_ask_chain "$slug" && have="$(fm_get "${files[0]}" hold_ask)" || have=gone
  unlock_read
  # A stamp naming the closed ask this call found is no live ask either.
  [ "$have" = gone ] || [ "${have:-$stale}" != "$stale" ] || dead_ask_post "$slug" "returning them failed: ${why#agent-queue: }" || true
  return "$rc"
}

# dead_ask_chain <slug> -> fills the caller's chain and files arrays with the queued <slug> first and the queued
# items after it (chain_of), and sets da to its ask: tag that can never release (dead_ask_tag); fails when <slug>
# is not queued or has none. The caller holds the lock.
dead_ask_chain() {
  local f s g
  chain=() files=() da=""
  f="$(find_item "$1")"
  [ -n "$f" ] && [ "$(state_of "$f")" = queued ] || return 1
  da="$(dead_ask_tag "$f")"
  [ -n "$da" ] || return 1
  while IFS=$'\t' read -r s g; do chain+=("$s") files+=("$g"); done < <(aq_store chain-of --slug "$1" --file "$f")
}

# dead_ask_post <slug> <why> -- file the one ask for a queued item whose ask: hold is dead and that could not go
# back to its row (<why>): release (take that tag off, so it starts) or drop the chain; recommend release for a
# cancelled or missing ask, drop for one answered with another option.
dead_ask_post() {
  local slug=$1 why=$2 title list n st opts rec ctx q aid da
  local -a chain=() files=()
  lock_read
  dead_ask_chain "$slug" || { unlock_read; return 0; }
  unlock_read
  title="$(fm_get "${files[0]}" title)"; [ -n "$title" ] || title="$(fm_body "${files[0]}" | awk 'NR==1')"
  list="${chain[*]}" n=${#chain[@]}
  st="$(ask_pending "${da#ask:}")"
  opts="release=take $da off $slug, so it starts on the next pass with room"
  [ "$n" = 1 ] || opts+=" and the items after it once it lands"
  opts+="|drop=drop $list from the queue and close their board rows undelivered"
  case "$st" in answered*) rec=drop ;; *) rec=release ;; esac
  ctx="A queue item is one task an agent session works; a board row is that task's line on the board. $slug (${title:0:120}) waits on $da, and that ask is $st, so it never starts$([ "$n" = 1 ] || echo ", nor do the $((n - 1)) queued items after it"). It was not sent back to its board row, where the board would settle the closed ask, because $why."
  q="$slug waits on a closed ask: release it or drop $list?"
  aid="$(settle_post "$slug" "${files[0]}" "$opts" "$rec" "$slug waits on a closed ask for good" "$ctx" "$q")" ||
    { echo "agent-queue: the ask for $slug, held on dead $da, did not post ($aid), so it stays as it is for the next settle-after" >&2; return 1; }
  lock
  if dead_ask_chain "$slug"; then
    fm_set "${files[0]}" hold_ask "$aid"
    item_event item-set "${files[0]}" --why "hold_ask=$aid: $da never releases"
  fi
  unlock
  echo "asked $aid: $slug waits on dead $da ($list)"
}

# dead_ask_answer <slug> <ask id> -- act on the answered ask about a queued item held on a dead ask: release takes
# that ask: tag off the item, drop closes the chain and its rows (cancel_guard reads the ask). An answer that picks
# neither is said on the ask's resume and leaves them.
dead_ask_answer() {
  local slug=$1 aid=$2 pick ans t tags="" da
  local -a chain=() files=()
  exec 9>&-
  settle_pick "$aid" release drop
  case "$pick" in
    release)
      lock
      dead_ask_chain "$slug" || { unlock; return 0; }
      for t in $(fm_get "${files[0]}" tags); do [ "$t" = "$da" ] || tags+="${tags:+ }$t"; done
      # The stamp goes with the tag: left, it would read as answered release for the next dead ask: tag too.
      fm_set "${files[0]}" tags "$tags" hold_ask ""
      item_event item-set "${files[0]}" --why "tags without $da, hold_ask cleared: ask $aid answered release"
      unlock
      echo "released $slug off dead $da (ask $aid)" ;;
    drop)
      ( lock; dead_ask_chain "$slug" || { unlock; exit 0; }
        return_chain "$slug" "its $da hold never releases" "$aid" 1 ) ;;
    *) [ -z "${SETTLE_RESUME-}" ] || echo "agent-queue: ask $aid on $slug, held on dead $da, is answered '${ans:-nothing}', which picks neither release nor drop, so it stays queued: settle it by hand (agent-queue return $slug --why <why>)" >&2 ;;
  esac
}

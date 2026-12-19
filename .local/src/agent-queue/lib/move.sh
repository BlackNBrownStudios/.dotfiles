# shellcheck shell=bash
# agent-queue lib/move.sh: claim, move, requeue, handoff and reopen: moving an item between queue states and done/, closing its board row, and stamping its outcome (outcome_store, also for backfill-outcome).
# Function definitions only; the entry point sources it (docs/architecture.md "Fleet code").

# claim <slug> [--sid id] -- add a Claude session to the sessions that worked this item, done or not. Run by
# fleet-dispatch start for the id it launches with, and by agent-land; adding one already there is a no-op.
# The caller's own claim of a queued item also starts it: running, with its tmux session and window.
cmd_claim() {
  local slug="${1:?usage: agent-queue claim <slug> [--sid id]}" sid f cur own=''
  shift
  case "${1:-}" in --sid) sid="${2:?--sid needs a value}" ;; '') sid="$(claude_sid)" || die "no Claude session: pass --sid"; own=1 ;; *) die "usage: agent-queue claim <slug> [--sid id]" ;; esac
  case "$sid" in *[!A-Za-z0-9_-]*) die "not a session id: $sid" ;; esac
  lock
  # `any`: a task split across repos lands its second PR on a done item, from another session.
  f="$(find_item "$slug" any)"; [ -n "$f" ] || die "no item: $slug"
  # The caller's own session names its account and model (read off its transcript) when the item has none
  # (`store own-stamps`, which skips an item another harness worked); a --sid caller (fleet-dispatch start)
  # records the account and model it launched on itself. fleet-bench sources and models read both (ar-10437).
  local stamps=''; [ -z "$own" ] || stamps=$(own_stamps "$f" "$sid")
  # shellcheck disable=SC2086 # key value words, none with a space
  [ -z "$stamps" ] || fm_set "$f" $stamps
  if names_sid "$f" "$sid"; then
    echo "$slug: $sid already claimed"
  else
    cur="$(fm_get "$f" sessions)"
    fm_set "$f" sessions "${cur:+$cur }$sid"
    item_event item-claimed "$f" --why "$sid"
    echo "$slug: claimed by $sid"
  fi
  # A session that claims a queued item for itself works it, so it runs, recorded as add --running
  # records a hand start: a queued item is dispatch's to start, and it started a second session on one
  # (diversity-p4, trader #132 and #133, 2026-11-11, ar-1693). A --sid claim is a starter's record.
  [ -n "$own" ] && claim_starts "$f" || return 0
  area_held "$(fm_get "$f" project)" "$(fm_get "$f" area)" "$slug"
  local AQ_LOCKED=1
  cmd_move "$slug" running || return
  unset AQ_LOCKED
  local session='' window=''
  IFS=$'\t' read -r session window < <(hand_start)
  f="$(find_item "$slug")"
  [ -z "$session" ] || fm_set "$f" session "$session"
  [ -z "$window" ] || fm_set "$f" window "$window"
  set_hand_host "$f"
  unlock
  [ -z "${AQ_MARK-}" ] || mark_row "$f" "$AQ_MARK"
}

# claim_starts <file> -- exit 0 when the caller's own claim starts this queued item. An own claim of a running item
# with no tmux session (a resume in a hub window or main checkout, maybe on another machine) re-points host: to this
# machine instead, as the newest session is the one working it: reap judges such an item by its host's Claude
# (host_item_gone), so a host: left on the first machine would settle the item once that machine's Claude ended
# (ar-4935 P3 review). A running item with a tmux session keeps its host:, which names where that session lives.
claim_starts() {
  case "$(state_of "$1")" in
    queued) return 0 ;;
    running) [ -n "$(fm_get "$1" session)" ] || set_hand_host "$1" ;;
  esac
  return 1
}

# set_hand_host <file> -- host: is rewritten with each own claim, so a stale one from an earlier run never pairs with this machine's run.
set_hand_host() {
  local host; host="$(hand_host)"
  if [ -n "$host" ]; then fm_set "$1" host "$host"; else header_del "$1" host; fi
}

watch_close_check() {
  local f w t out r rc=0
  f="$(find_item "$1")"; [ -n "$f" ] || return 0
  t="$(fm_get "$f" title)"; [ -n "$t" ] || t="$(fm_body "$f" | awk 'NR==1')"
  w="$(item_watch "$(fm_get "$f" tags)" "$t")"
  [ -n "$w" ] || return 0
  if r="$(watch_route_owned "$w")"; then echo "agent-queue: watch $w routes to $r, so its close is not probed" >&2; return 0; fi
  out="$(watch_probe recheck "$w")" || rc=$?
  [ "$rc" != "$EX_TEMPFAIL" ] || { echo "agent-queue: $out" >&2; exit "$LOCK_BUSY"; }
  [[ "$rc" != 0 || "$out" == *" OK" ]] || echo "agent-queue: $out" >&2
  [ "$rc" != 0 ] || return 0
  echo "agent-queue: $1 is a red item for watch $w, and done ok would say that red is gone: $out. Land its fix with agent-land <N>, which resolves the watch with the PR and closes the item once it reads OK; a PR that fixed one KPI of a many-KPI watch leaves the item in review (agent-queue move $1 review) until the watch reads OK" >&2
  # gate: aq-watch-close
  exit "$AQ_EX_WATCH_OPEN"
}

# red_close_check <slug>: a red item with a cause: and no watch (a runner, unit, alert, log or hold red; watch_close_check
# probes a watch's) closes ok while triage still lists that cause (`fleet-triage triage --causes`) only once it holds its
# proof: merged:, which triage reads as the cause's owner past the close (cause_tries), or proves_at:, its fixer's time the
# probe can first read the fix. Else triage reads the close as a try that did not hold, reopens the row and escalates
# (ar-9703, plan pasted-content-id-4d39-abstract-llama P7). A landed_by_other close names no merge of its own, so triage
# reads it as a try too and it needs proves_at the same way. Run before the queue lock, as the list (red_causes,
# lib/watch-item.sh) takes seconds; a list that cannot be read is said on stderr and lets the close through, as a
# watch not known here does. The refusal exits AQ_EX_WATCH_OPEN, so reap and the shepherd park the item in review and
# close it on the first pass after its cause clears.
red_close_check() {
  local f t cs c out
  f="$(find_item "$1")"; [ -n "$f" ] || return 0
  t="$(fm_get "$f" title)"; [ -n "$t" ] || t="$(fm_body "$f" | awk 'NR==1')"
  cs="$(red_cause_needs "$(fm_get "$f" tags)" "$t" "$(fm_get "$f" merged)" "$(fm_get "$f" proves_at)")"
  [ -n "$cs" ] || return 0
  out="$(red_causes)" || { echo "agent-queue: $1's cause ${cs//$'\n'/ } not checked (fleet-triage triage --causes could not be read)" >&2; return 0; }
  c="$(awk -F'\t' 'NR == FNR { want["cause:" $0] = 1; next } { n = split($1, w, " "); for (i = 1; i <= n; i++) if (w[i] in want) { print substr(w[i], 7); exit } }' \
    <(printf '%s\n' "$cs") <(printf '%s\n' "$out"))"
  [ -n "$c" ] || return 0
  echo "agent-queue: $1 is a red item whose cause $c triage still lists, and done ok with no merge would say that red is gone. Set when its probe can first read the fix (agent-queue set $1 proves_at=<UTC, e.g. 2026-11-22T12:00:00Z>) and close it again, or leave it in review (agent-queue move $1 review) until the red clears" >&2
  # gate: aq-red-close
  exit "$AQ_EX_WATCH_OPEN"
}

# red_item_close_check <slug>: both checks of a red item's done ok, the watch's then the cause's; each exits AQ_EX_WATCH_OPEN.
red_item_close_check() { watch_close_check "$1"; red_close_check "$1"; }

# landed_pr <slug> <why> -- a session that found its work already merged closes ok as landed_by_other and names that
# PR in --why ("landed by <owner>/<repo>#N" or its pull URL), which must read MERGED, as drop --done-by checks (ar-8838:
# ar-7443, ar-8418 and ucp-3913 closed ok with "already done by #N" in a note and were counted as no-pr misses). The
# other PR is not this item's landing, so it stays out of pr: (only a proven ref goes there, check_pr_claim) and the
# close reads unrated (UNRATED_ENDS). The ref read is the one right after "landed by", so a why that names another PR
# first checks the right one. Asks the forge, so it runs before the lock, after the --if compare.
landed_pr() {
  local ref st
  [[ "$2" =~ ^landed\ by\ ([A-Za-z0-9_.-]+/[A-Za-z0-9_.-]+#[0-9]+|https?://[^/\ ]+/[^/\ ]+/[^/\ ]+/pull/[0-9]+) ]] && ref="${BASH_REMATCH[1]}" || die "$1: --end landed_by_other --why names the PR that landed the work: --why \"landed by <owner>/<repo>#N\""
  ref="$(drop_pr "$ref")" || exit 1
  st="$(pr_state "$ref" now || true)"
  [ "$st" = MERGED ] || die "$1: --why names $ref, which is ${st:-not readable} here, not MERGED: close it landed_by_other once that PR merged"
}

# close_flags <slug> <to:status:end> <why> <ask> <as> -- --why, --as and --ask record a cancel (the store's cancel-check); --why
# alone, one line, also says why a close failed or why a close ok opened no PR (close-stamp, close-check), and names
# the merged PR of a close ok as landed_by_other, which landed_pr asks the forge about outside the lock. On a move back
# to queued it is the reason in the item-moved event (fleet-dispatch queue_on_ask's "on ask <id>", which flow.json's ask loop reads).
close_flags() {
  case "$2" in
    queued:*) [ -n "$4$5" ] || { case "$3" in *$'\n'*) die "--why is one line" ;; esac; return 0; } ;;&
    done:cancelled:*) aq_store cancel-check --why "$3" --as "$5" || store_rc $? || exit 1 ;;
    done:failed:* | done:ok:*) [ -n "$4$5" ] || { case "$3" in *$'\n'*) die "--why is one line" ;; esac
      [ "$2" != done:ok:landed_by_other ] || [ -z "$3" ] || [ -z "${AQ_LOCKED-}" ] || die "$1: a landed_by_other --why asks the forge, so run that move outside the queue lock"; return 0; } ;&
    *) [ -z "$3$4$5" ] || die "--why, --as and --ask record a cancel: use them with move <slug> done --status cancelled (--why also says why a done --status failed failed, why a done --status ok opened no PR, and names the PR of a done --status ok --end landed_by_other)" ;;
  esac
}

# phase_close_check <item file> -- a phase item add --plan filed is judged by its phase_keys: once phases_resolve finds
# them again, never by a phases: number kept from before its line moved or was reworded. Runs only when close-check
# judges its phase (no pr:, no report:, a plan:); the judging is close-check's (fleet src/queue/close.rs).
phase_close_check() {
  [ -z "$(fm_get "$1" pr)$(fm_get "$1" report)" ] && [ -n "$(fm_get "$1" plan)" ] || return 0
  AQ_RESOLVE_QUIET=1 phases_resolve "$1" keep-after
}

# ok_close_check <file> <slug> <end> <why> -- the store's close-check (fleet src/queue/close.rs) refuses a close ok that
# would strand an open PR (#1145, #1146) or one its validate item's verdict lands (ar-8576, exit AQ_EX_VALIDATE_OPEN),
# a phase item whose box is still open (ar-8827, ar-9064, exit AQ_EX_PHASE_OPEN), a landed_by_other close with no
# proof, and a session's close that stamps no-pr with no --why (ar-9097). Its phases are found again first.
ok_close_check() {
  local rc=0
  phase_close_check "$1"
  outcome_store close-check "$1" --end "$3" --why "$4" --glue "$SPLIT_DIR/agent-queue" 8>&- || rc=$?
  case $rc in
    0) ;;
    "$AQ_EX_VALIDATE_OPEN") # gate: aq-validate-close
      exit "$AQ_EX_VALIDATE_OPEN" ;;
    "$AQ_EX_PHASE_OPEN") # gate: aq-phase-close
      exit "$AQ_EX_PHASE_OPEN" ;;
    *) store_rc "$rc" || exit 1 ;;
  esac
}

# review_pr_from_open <file>: in review the item waits on its PR, and reap reads that PR from pr: alone (reap_prs,
# settle_item, own_parked_pr), so an item with no pr: takes what its landing set in open_pr: (agent-land, before the
# checks; a list whole), as handoff --await sets pr: and reap's item_with_branch_pr records it once the session is gone,
# now at the move, so a headless run's review replay (read live without a pr:, reap_once) settles too. A validate item
# owns no PR. Why: agent-land's exit 5 parked p2, ar-10175 and ar-8095 in review with open_pr: alone, and each needed
# pr= set by hand (2026-12-17, ar-10218).
review_pr_from_open() {
  local op; op="$(fm_get "$1" open_pr)"
  [ -z "$(fm_get "$1" pr)" ] && [ -z "$(fm_get "$1" review_pr)" ] && [[ " $op" =~ ^( [^/[:space:]]+/[^/#[:space:]]+#[0-9]+)+$ ]] || return 0
  fm_set "$1" pr "$op"
}

# move <slug> <state> [--status s] [--end reason] [--if <state>] -- --end records why the run ended
# (end_reason:); --if is the compare in a compare-and-set: the
# move happens only while the item is still in the state the caller read, so a pass that read it a
# moment ago never undoes a move made since (a requeue, the session's own close).
cmd_move() {
  local slug="${1:?usage: agent-queue move <slug> <state> [--status s] [--end reason] [--cause c] [--if state]}" to="${2:?usage: agent-queue move <slug> <state>}"
  local status="" end="" cause="" expect="" why="" ask="" as="" f from dest run tags
  shift 2
  while [ $# -gt 0 ]; do
    case "$1" in
      --status) status="${2:?--status needs a value}"; shift 2 ;;
      --end) end="${2:?--end needs a reason}"; check_end "$end"; shift 2 ;;
      --if) expect="${2:?--if needs a state}"; shift 2 ;;
      --cause) cause="${2:?--cause needs a cause}"; shift 2
        case " $MOVE_CAUSES " in *" $cause "*) ;; *) die "--cause is one of $MOVE_CAUSES (lib/end-reasons.sh), not $cause" ;; esac ;;
      --why | --ask | --as) cancel_opt "$1" "${2-}"; shift 2 ;;
      *) die "usage: agent-queue move <slug> <state> [--status s] [--end reason] [--cause c] [--why text] [--as done|duplicate|moot] [--ask id] [--if state]" ;;
    esac
  done
  case "$to" in queued | running | review | done) ;; *) die "state is queued, running, review or done, not $to" ;; esac
  [ -z "$cause" ] || [ "$to" = queued ] || die "--cause says why a started item goes back to the queue: use it with move <slug> queued"
  if [ "$to" = "done" ]; then
    case "$status" in ok | failed | cancelled) ;; *) die "move to done needs --status ok, failed or cancelled" ;; esac
  fi
  close_flags "$slug" "$to:$status:$end" "$why" "$ask" "$as"
  # The watch probe runs outside the lock, after the --if compare (made again under the lock below), so a
  # caller whose item moved on meanwhile reads 3, not the watch's 6 (ar-5414).
  if [ "$to" = done ] && [ "$status" = ok ] && [ -z "${AQ_LOCKED-}" ]; then
    lock_read; f="$(find_item "$slug")"; unlock_read
    [ -z "$expect" ] || [ -z "$f" ] || [ "$(state_of "$f")" = "$expect" ] || { echo "agent-queue: $slug is $(state_of "$f"), not $expect: left as it is" >&2; return 3; }
    [ "$end" != landed_by_other ] || [ -z "$why" ] || landed_pr "$slug" "$why"
    red_item_close_check "$slug"
  fi
  [ -n "${AQ_LOCKED-}" ] || lock
  f="$(find_item "$slug")"; [ -n "$f" ] || die "nothing active with slug $slug"
  from="$(state_of "$f")"
  [ -z "$expect" ] || [ "$from" = "$expect" ] || { echo "agent-queue: $slug is $from, not $expect: left as it is" >&2; return 3; }
  [ "$from" != "$to" ] || { echo "$slug already $to"; return 0; }
  # A start waits on what holds it, as the queue does: a queued item whose after: is live or dead, or
  # whose tag gate is not clear, is not started by hand ahead of it (ar-3260). A review item
  # already started, so its move back to running is a resume and reads no gate. Nor does a queued item
  # that records a session: fleet-dispatch start set it after the launch, and judged the hold before it,
  # so a gh or rbw blip read here would leave that live session on an item still queued.
  if [ "$to" = running ] && [ "$from" = queued ] && [ -z "$(fm_get "$f" session)" ]; then
    start_gate "$slug" "$(fm_get "$f" after)" "$(fm_get "$f" tags)" start "dispatch starts it once that clears, or clear it first (agent-queue set $slug after= or tags= without it)" "$f"
  fi
  if [ "$status" = cancelled ]; then cancel_guard "$f" "$ask"; why="$(aq_store cancel-why "$f" --why "$why" --ask "$ask" --as "$as")" || store_rc $? || exit 1; fi
  if [ "$to" = done ] && [ "$status" = ok ] && [ "$(fm_get "$f" partial)" = yes ]; then
    die "$slug has a partial landing; finish with agent-land <N> without --partial before closing it ok"
  fi
  [ "$to:$status" != done:ok ] || ok_close_check "$f" "$slug" "$end" "$why"
  run="$(fm_get "$f" lane_run)"
  case "$to" in
    # Back in the queue, the item runs nowhere: the next start launches a fresh session and
    # records it, and until then a stale `session:` points shepherd and fleet-sessions at a window
    # that no longer works it. `sessions:` stays: it is the history of who worked the item.
    # lane_run goes too: the next start logs a run of its own, and host: too, since the next start
    # may run it here, and compact_window, its A/B arm (compact_arm).
    # `requeued` is when it went back: the items engine (src/queue/items.rs) reads its ready time from there, since `started` is gone
    # and a restart a week later would otherwise read as a week of waiting since the predecessor finished.
    # `first_started` keeps the first start, set once: stats measures a chain handoff to it (ar-4436).
    queued) local st; st="$(fm_get "$f" started)"
      if [ -n "$st" ]; then
        fm_set "$f" requeued "$(now_utc)"
        [ -n "$(fm_get "$f" first_started)" ] || fm_set "$f" first_started "$st"
      fi
      header_del "$f" session window started review origin lane_run host desk_start compact_window pos ;;
    running) [ -n "$(fm_get "$f" started)" ] || fm_set "$f" started "$(now_utc)"
      phases_resolve "$f" keep-after
      # A new run has not ended yet: the last run's reason goes, and a place (ar-8246) ends with the start.
      header_del "$f" end_reason pos
      # A hold: tag gates one start: once running, the item's own session may claim that resource,
      # and a tag left on would hold the item behind its own claim if it is ever requeued.
      tags="$(fm_get "$f" tags)"
      # Its desk_start keeps the next waiter off the resource until this session claims it; its
      # desk: class stays, so a later requeue keeps its rank.
      case " $tags " in *" hold:"*)
        fm_set "$f" desk_start "$(tr ' ' '\n' <<<"$tags" | sed -n 's/^hold://p' | awk 'NR==1')"
        tags="$(tr ' ' '\n' <<<"$tags" | grep -v '^hold:' | paste -sd' ')"
        if [ -n "$tags" ]; then fm_set "$f" tags "$tags"; else header_del "$f" tags; fi ;;
      esac ;;
    review) fm_set "$f" review "$(now_utc)"; review_pr_from_open "$f" ;;
    # close-stamp (fleet src/queue/close.rs) writes the close, end_reason and why in one header write; lane_outcome reads the caller's --end.
    done) aq_store close-stamp "$f" --status "$status" --why "$why" --as "$as" --end "$end" --glue "$SPLIT_DIR/agent-queue" --held 8>&- || store_rc $? || exit 1
      case "$status:$end" in ok:landed_by_other) ;; ok:* | cancelled:*) end="" ;; esac ;;
  esac
  [ "$to" = done ] || [ -z "$end" ] || fm_set "$f" end_reason "$end"
  [ "$to" != done ] || stamp_outcome "$f"
  dest="$(move_to "$f" "$to")" || die "could not move $f"
  item_event item-moved "$dest" --to "$to" --why "$from -> $to${status:+ ($status)}${why:+: $why}"
  # The item is written. What follows is model-lane's and notes' (the board mark, the row close, the pull),
  # and notes waits on its own ptask.lock with no bound, so a move that held the queue lock through them held
  # every writer behind a board write: 195 lock misses on 2026-11-25 05:25Z, .lock held by a `notes ptask start` child (ar-3025). A caller under AQ_LOCKED (claim, handoff) holds the lock for writes of its own:
  # it gets the board mark in AQ_MARK and makes it once it lets the lock go. Unlocked, the item may move on,
  # so the rest reads it where it is now.
  local mark='' cur
  if [ -z "${AQ_LOCKED-}" ]; then unlock; cur="$(find_item "$slug" any)" && dest="$cur"; fi
  echo "$slug: $from -> $to"
  lane_outcome "$run" "$from" "$to" "$status" "$end" "$cause" "$(aq_store lane-note "$dest")" "$(fm_get "$dest" from)"
  # The row's section follows the item: Now while it runs, Next up once back in the queue. review
  # keeps the mark: the item started.
  case "$to" in running) mark=run ;; queued) mark=start ;; esac
  if [ -n "${AQ_LOCKED-}" ]; then AQ_MARK=$mark; elif [ -n "$mark" ]; then mark_row "$dest" "$mark"; fi
  # A failed close settles the items after it (settle-after), with the lock already gone: it may post an
  # ask. A settle that does not finish never fails the move; dispatch's reap runs settle-after --all again.
  if [ "$to" = done ] && [ "$status" = failed ] && [ -z "${AQ_LOCKED-}" ]; then
    ( cmd_settle_after "$slug" ) || echo "agent-queue: the items after $slug were not settled; fleet-dispatch reap runs agent-queue settle-after --all again" >&2
    return 0
  fi
  [ "$to" = done ] && [ "$status" = ok ] || return 0
  close_done_rows "$slug" "$dest"
  pull_after "$slug" "$dest"
}

# close_done_rows <slug> <file> -- the rows an item closed ok closes: its own (close_row_on_item) and, on a plan with
# nothing left to run, the plan's (close_plan_rows_on_item).
close_done_rows() { close_row_on_item "$@"; close_plan_rows_on_item "$@"; }

# close_plan_rows_on_item <slug> <file> -- an item closed ok on a plan with nothing left to run closes the plan's
# `rows:` line (plan_rows_due), its PR or the item as proof. agent-land closes them after it ticks the last phase,
# which is after its move, so this closes the rows of a last phase it never landed: other work landed it, and its
# session or settle_landed closed the item (ar-6517: db-613 stayed started over a finished plan). A row another
# active item works (its row or takes) closes with that item. Prints "<slug>: board row <id> closed" a row, as
# close_row_on_item does, which reclose reads.
close_plan_rows_on_item() {
  local slug=$1 plan pr proof ids feed active id hit prof proj owner rc flag=()
  IFS=$'\x1f' read -r plan pr < <(item_json "$2" | jq -r '[.plan // "", (.pr // "" | tostring | split(" ")[0])] | join("\u001f")')
  [ -z "$plan" ] || plan=$(plan_canon "$plan")
  [ -n "$plan" ] && ids=$(plan_rows_due "$plan") || return 0
  proof="item:$slug"; [ -z "$pr" ] || proof="pr:$pr"
  if ! feed=$(notes board --json 2>/dev/null) || ! active=$(collect_rows $ACTIVE); then
    echo "agent-queue: $slug closed the last phase of $plan, but the board or the queue could not be read, so its rows are left open: $(paste -sd' ' <<<"$ids")" >&2
    return 0
  fi
  while IFS= read -r id; do
    hit=$(jq -r --arg id "$id" '[.rows[]? | select(.id == $id)] | if length == 1 then .[0] | [.profile // "", .project, .owner] | join("\u001f") else empty end' <<<"$feed" 2>/dev/null)
    [ -n "$hit" ] || continue
    IFS=$'\x1f' read -r prof proj owner <<<"$hit"
    # Left open when another active item works it, or the queue reads wrong (rc 1 is the only "nobody").
    rc=0; jq -e --arg r "$proj:$id" --arg k "$id" 'any(.[]; ((.row // "") | ascii_downcase) == $r
      or any(.takes // "" | if type == "array" then .[] else tostring | split(" ")[] end; . == $k))' <<<"$active" >/dev/null || rc=$?
    [ "$rc" = 1 ] || continue
    # A row reopened since the plan's last tick (the plan file's mtime) is new work, not this plan's (row_reopened).
    rc=0; row_reopened "$proj:$id" "$(date -Iseconds -r "$plan")" "$prof" || rc=$?
    [ "$rc" = 1 ] || continue
    flag=(); [ "$owner" = agent ] && flag=(--owner agent)
    if notes ${prof:+--profile "$prof"} ptask "$proj" "${flag[@]}" done "$id" --proof "$proof" >/dev/null 2>&1; then
      echo "$slug: board row $id closed"
    else
      echo "agent-queue: $slug closed the last phase of $plan, but its row $id on $proj did not close: notes ${prof:+--profile $prof }ptask $proj ${flag[*]} done $id --proof $proof" >&2
    fi
  done <<<"$ids"
}

# row_live_owner <board> <id> [<profile>] -> the owner ("agent" or "human") of the open or started row <id> on <board> in the
# board feed now; nothing when the feed holds no such row (the caller then acts as before), "unread" when notes failed.
row_live_owner() {
  local feed hit
  feed="$(notes ${3:+--profile "$3"} board --json --id "$2" 2>/dev/null)" || { echo unread; return 0; }
  hit="$(printf '%s' "$feed" | aq_store takes-feed --board "$1" --id "$2")" || store_rc $?
  printf '%s\n' "${hit#*$'\x1f'}"
}

# close_row_on_item <slug> <file> -- an item closed ok with no PR closes its row, the item as proof: its
# session's close is the claim, as the merge is for an item with a PR (agent-land, or fleet-dispatch close_row
# when its session died first), and a row left started reads as an orphan. A row already closed (a doc kind
# closes its own with doc: proof) is left as it is; a parent with open children is un-started (`store row-parent-unstart`);
# any other failed close warns unless the board shows the row closed. A row another active item names closes with the
# last of them, as agent-land's row_worker and fleet-dispatch's close_row leave it (ar-1793; ar-6417: two after-merge
# applies shared hc-1258, the first closed it under the second). Before pull_after; cmd_move let the lock go first.
# With `linked` (cmd_link gave the done item this row after it closed), an item with a PR closes it too: done ok
# with a PR means merged (cmd_move), and its landing found no row to close.
close_row_on_item() {
  local slug=$1 row prof owner pr flag=() out key board other
  IFS=$'\x1f' read -r row prof owner pr < <(item_json "$2" |
    jq -r '[.row // "", .profile // "", .owner // "", .pr // ""] | join("\u001f")')
  [ "${3-}" != linked ] || pr=""
  [ -n "$row" ] && [ -z "$pr" ] || return 0
  case "$owner" in '' | agent) flag=(--owner agent) ;; esac
  key="${row#*:}"
  # The item is in done/ by now, so every active item naming the row is another one, a --repeat rerun under
  # the same slug included (fleet-dispatch close_row tells that by file).
  other="$(collect_rows $ACTIVE | jq -r --arg r "${row,,}" \
    'first(.[] | select((.row // "" | ascii_downcase) == $r) | .slug) // empty')" ||
    { echo "agent-queue: $slug is done, but the queue could not be read, so its board row $key on ${row%%:*} is left open: notes ${prof:+--profile $prof }ptask ${row%%:*} ${flag[*]} done $key --proof item:$slug" >&2; return 0; }
  if [ -n "$other" ]; then
    echo "$slug: board row $key left open, $other still works it"
    return 0
  fi
  # A row handed back to the human since the item started (ptask owner <id> human) is the human's now: `done` by id
  # finds it whoever owns it, so closing it would tick the human's row on an agent item's say-so (ar-8755). A feed
  # that does not read leaves the row open too: the owner is unknown, and the hint below closes it by hand.
  if [ "${flag[*]-}" = "--owner agent" ]; then
    case "$(row_live_owner "${row%%:*}" "$key" "$prof")" in
      human) echo "$slug: board row $key left open, the human owns it now"; return 0 ;;
      unread) echo "agent-queue: $slug is done, but notes board --json did not read, so board row $key on ${row%%:*} is left open: notes ${prof:+--profile $prof }ptask ${row%%:*} --owner agent done $key --proof item:$slug" >&2; return 0 ;;
    esac
  fi
  if out="$(notes ${prof:+--profile "$prof"} ptask "${row%%:*}" "${flag[@]}" done "$key" --proof "item:$slug" 2>&1)"; then
    echo "$slug: board row $key closed"
    return 0
  fi
  aq_story row-parent-unstart --slug "$slug" --key "$key" --error "$out" -- ${prof:+--profile "$prof"} ptask "${row%%:*}" "${flag[@]}" && return 0
  # Quiet only when the board reads and its open rows no longer hold this one (by id: lv-9 is not lv-90).
  # Every release: a row aimed past the open one is still open, and promote queues one (ar-7282).
  [[ "$key" =~ ^[a-z]{2,4}-[0-9]+$ ]] && key="id:$key"
  if board="$(notes ${prof:+--profile "$prof"} ptask "${row%%:*}" "${flag[@]}" list --all 2>/dev/null)" && ! grep -qwF -- "$key" <<<"$board"; then
    return 0
  fi
  echo "agent-queue: $slug is done, but its board row ${row#*:} on ${row%%:*} may still be open (${out##*$'\n'}): notes ${prof:+--profile $prof }ptask ${row%%:*} ${flag[*]} done ${row#*:} --proof item:$slug" >&2
}

# requeue <slug> --hold <resource> -- put an active item back in the queue, held on an agent-hold resource: the
# item gains `hold:<resource>` and waits in queued/ (hold_for), and dispatch starts it once the resource frees. For a
# session that finds a resource it needs held by another (`agent-hold claim` said busy). A wait on the human is no
# requeue (ar-7309): a run posts its ask (`agent-ask post --task <slug>`) and stops, and fleet-dispatch reap puts
# the item on its board row behind the ask, or holds it in queued/ on the ask (ask_home, an `ask:<id>` tag).
# Not a redo: the model did nothing wrong, so its lane run is dropped, not reported to model-lane, as a cancel is.
cmd_requeue() {
  local usage="usage: agent-queue requeue <slug> --hold <resource> [--class <class>]"
  local slug="${1:?$usage}" res="" cls="" tag f tags mark='' run
  shift
  while [ $# -gt 0 ]; do
    case "$1" in
      --hold) res="${2:?--hold needs a resource}"; shift 2 ;;
      --class) cls="${2:?--class needs a class (agent-hold classes)}"; shift 2 ;;
      *) die "$usage" ;;
    esac
  done
  [ -n "$res" ] || die "$usage"
  [ -z "$cls" ] || check_tags "desk:$cls"
  hold_resource "$res" || die "not an agent-hold resource: $res (letters, digits, . _ -)"
  # A free resource would restart the item at once: the caller claims it instead.
  [ -n "$(hold_pending "$res")" ] || die "$res is not held: claim it (agent-hold claim $res) instead of requeueing"
  tag="hold:$res"
  lock
  f="$(find_item "$slug")"; [ -n "$f" ] || die "nothing active with slug $slug"
  tags="$(fm_get "$f" tags)"
  local want="$tags"
  case " $want " in *" $tag "*) ;; *) want="${want:+$want }$tag" ;; esac
  # One class per item: a new --class replaces the last.
  [ -z "$cls" ] || want="$(tr ' ' '\n' <<<"$want" | grep -v '^desk:' | paste -sd' ') desk:$cls"
  want="${want# }"
  [ "$want" = "$tags" ] || { fm_set "$f" tags "$want"; item_event item-set "$f" --why "tags=$want"; }
  run="$(fm_get "$f" lane_run)"
  header_del "$f" lane_run
  # The session that asked is not closed: it is the caller, and stops.
  if [ "$(state_of "$f")" != queued ]; then
    local AQ_LOCKED=1 rc=0
    # A subshell, so a die inside the move returns here too, and the tag and lane run are put back. The move's
    # board mark (AQ_MARK) comes back on the substitution and its own output goes out on fd 6, or the
    # subshell would drop the mark and leave a requeued item's row in Now.
    { mark="$(cmd_move "$slug" queued >&6 && printf '%s' "${AQ_MARK-}")" || rc=$?; } 6>&1
    if [ "$rc" -ne 0 ]; then
      f="$(find_item "$slug")"
      if [ -n "$tags" ]; then fm_set "$f" tags "$tags"; else header_del "$f" tags; fi
      [ -z "$run" ] || fm_set "$f" lane_run "$run"
      item_event item-set "$f" --why "tags=$tags"
      unlock
      return 1
    fi
    unset AQ_LOCKED
    f="$(find_item "$slug")"
  fi
  unlock
  [ -z "$mark" ] || [ -z "$f" ] || mark_row "$f" "$mark"
  echo "$slug: requeued behind $tag: it waits in the queue, and dispatch starts it once that clears"
}

# handoff <slug> --note <file> [--dir <checkout>] -- a running item's session passes the item to a fresh
# session, so the work goes on without the context the long run carries (lever 2 of plan
# lets-do-a-thoruoghou-abundant-teapot, P4). The work must be on
# origin first: a checkout with uncommitted changes, or a head with work the trunk lacks that origin does not
# have, is refused, so nothing is lost with the old window. That head becomes `salvage:` (salvage_line in the
# next brief), unless the item has a PR, which the next brief continues (pr_line). The note becomes `handoff:`,
# which the next brief names first (handoff_line). The item goes back to queued with end_reason: handoff, an
# unrated end (lib/end-reasons.sh), and `handoffs:` counts them: AGENT_HANDOFF_MAX (2) per item, so a run that
# keeps handing off finishes where it is instead.
# await_pr <item file> <owner>/<repo>#<N> -- handoff --await's record: `awaiting:` names the PR, and it is the item's PR
# for the owner pass, so an item already recording PRs keeps them, the awaited one added once. An open PR has no merge
# to list, so merged: goes, as set drops it on a new pr: and agent-land's partial record leaves it empty beside an open
# ref: a partial's merge kept beside the open PR put the lists out of step and the final landing died in settle_prior
# (ar-9229). Dropped on every --await, so an item already out of step is repaired; the final landing reads each merge
# from the forge instead.
await_pr() {
  local f="$1" await="$2" cur
  fm_set "$f" awaiting "$await"
  cur="$(fm_get "$f" pr)"
  case " $cur " in *" $await "*) ;; *) fm_set "$f" pr "${cur:+$cur }$await" ;; esac
  header_del "$f" merged
}

# --await <owner>/<repo>#<N> (lever 1 of the same plan, ar-6496): the session is waiting on that open PR's checks and
# ends before the wait passes the prompt-cache TTL, since a wake after it rewrites the whole context. The item goes to
# review with `pr:` set instead of queued, so no fresh session starts at once only to wait again: fleet-dispatch
# own_parked_pr starts a lander on a green PR or a fix-ci session on a red one once its session is gone, and the next
# brief reads the note (handoff_line). `awaiting:` records the PR for that brief. A partial item (one PR merged with
# --partial) hands off the same way: reap's settle_partial parks it on that PR (awaits_checks) instead of requeueing it.
cmd_handoff() {
  local usage="usage: agent-queue handoff <slug> --note <file> [--dir <checkout>] [--await <owner>/<repo>#<N>]"
  local slug="${1:?$usage}" note="" dir="$PWD" f n max="${AGENT_HANDOFF_MAX:-2}" br sha trunk remote sv="" await="" to=queued MERGE_PROOF_REMOTE=origin
  shift
  while [ $# -gt 0 ]; do
    case "$1" in
      --note) note="${2:?--note needs a file}"; shift 2 ;;
      --dir) dir="${2:?--dir needs a checkout}"; shift 2 ;;
      --await) await="${2:?--await needs <owner>/<repo>#<N>}"; shift 2 ;;
      *) die "$usage" ;;
    esac
  done
  [ -z "$await" ] || [[ "$await" =~ ^[^/[:space:]]+/[^/#[:space:]]+#[0-9]+$ ]] || die "--await takes <owner>/<repo>#<N>, not $await"
  [ -n "$note" ] || die "$usage"
  [ -s "$note" ] || die "--note $note is missing or empty: write what is done, what is next and what you learned there first"
  note="$(realpath "$note")"
  # Under HOME, which outlives a reboot: /tmp is tmpfs, and the next run may start after one.
  case "$note" in "$(realpath "$HOME")"/*) ;; *) die "--note $note is outside \$HOME, where it can be gone before the next run reads it: put it in your plan file (~/.claude/plans/)" ;; esac
  git -C "$dir" rev-parse --git-dir >/dev/null 2>&1 || die "$dir is not a git checkout: pass --dir <the item's worktree>"
  [ -z "$(git -C "$dir" status --porcelain 2>/dev/null)" ] ||
    die "$dir has uncommitted changes: commit and push them first, so the next session starts from them"
  sha="$(git -C "$dir" rev-parse HEAD)"
  proof_remote "$dir" || [ $? = 1 ] || die "$dir: so_forge_remote cannot name the remote it lands on (2: Forgejo-canonical with no remote on a listed host)"
  trunk="$(merge_proof_ref "$dir")" || die "$dir has no $MERGE_PROOF_REMOTE default branch (merge_proof_ref) to tell its work from the trunk's"
  # A head the trunk already holds has no work to carry: the next session starts from the trunk.
  if ! git -C "$dir" merge-base --is-ancestor "$sha" "$trunk" 2>/dev/null; then
    br="$(git -C "$dir" symbolic-ref --short -q HEAD)" || die "$dir is on a detached head: put the work on a branch and push it first"
    remote="$(host_creds git -C "$dir" ls-remote "$MERGE_PROOF_REMOTE" "refs/heads/$br" | cut -f1)" || die "$dir cannot read $MERGE_PROOF_REMOTE: its error is above"
    [ "$remote" = "$sha" ] || die "$br at ${sha:0:12} is not on $MERGE_PROOF_REMOTE${remote:+ ($MERGE_PROOF_REMOTE has ${remote:0:12})}: push it first (git push $MERGE_PROOF_REMOTE $br), so the next session starts from it"
    sv="$br@$sha"
  fi
  lock
  f="$(find_item "$slug")"; [ -n "$f" ] || die "nothing active with slug $slug"
  [ "$(state_of "$f")" = running ] || die "$slug is $(state_of "$f"), not running: only a running item hands off"
  n="$(fm_get "$f" handoffs)"; [[ "$n" =~ ^[0-9]+$ ]] || n=0
  [ "$n" -lt "$max" ] || die "$slug has handed off $n times (AGENT_HANDOFF_MAX $max): finish it in this session"
  [ -z "$(fm_get "$f" pr)" ] || sv=""
  [ -z "$await" ] || { to=review; sv=""; }
  # The move first: one that is refused leaves the item as it was, its handoffs unspent.
  local AQ_LOCKED=1
  cmd_move "$slug" "$to" --end handoff --if running || return
  unset AQ_LOCKED
  f="$(find_item "$slug")"; [ -n "$f" ] || die "$slug left the queue on its move to $to: nothing to hand off to"
  # An older salvage: (a lost run's) is not this head: the next start begins from the trunk or the PR instead.
  if [ -n "$sv" ]; then fm_set "$f" salvage "$sv"; else header_del "$f" salvage; fi
  if [ -n "$await" ]; then await_pr "$f" "$await"; else header_del "$f" awaiting; fi
  fm_set "$f" handoff "$note"
  fm_set "$f" handoffs "$((n + 1))"
  item_event item-set "$f" --why "handoff $((n + 1)) of $max: $note${sv:+, from $sv}"
  unlock
  [ -z "${AQ_MARK-}" ] || mark_row "$f" "$AQ_MARK"
  if [ -n "$await" ]; then
    echo "$slug: handed off ($((n + 1)) of $max) to wait on $await in review; end this session now with /wind-down, not auto (the PR is open): dispatch starts a lander or a fix-ci session when its checks finish, and it reads $note"
  else
    echo "$slug: handed off ($((n + 1)) of $max); end this session now (/wind-down auto): the next start reads $note"
  fi
}

# reopen <slug> [--why <text>] -- put back an item a false close finished,
# such as a reap that read a live session as gone (ar-900, 2026-11-07: the shepherd had to move the
# file under the lock by hand). The latest done item with the slug goes to running with
# its session: and sessions: as they were, so the next reap reads it live again; status: and
# finished: go, note: says why and keeps the close's own note. Its board row, which the close
# un-started, is started again, after the queue lock is let go. Only a failed close is reopened: an ok
# one may have started the items after: it (pull_after) and a cancel closed its session, so either is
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
  # The row is read before the lock: notes may call agent-queue (cmd_move lets the lock go for it too).
  local returned=''
  f="$(latest_done "$slug")"
  if [ -z "$unland" ] && [ "$to" = running ] && [ -n "$f" ] && is_returned "$f" && [ -z "$(find_item "$slug")" ]; then returned_open "$f"; returned=1; fi
  lock
  [ -z "$(find_item "$slug")" ] || die "$slug is still active: nothing to reopen"
  f="$(latest_done "$slug")"; [ -n "$f" ] || die "no finished item: $slug"
  [ -z "$returned" ] || returned_free "$slug" "$f"
  set_owners "$slug" "$f" "tags=$(fm_get "$f" tags)" "plan=$(fm_get "$f" plan)" "phases=$(fm_get "$f" phases)"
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
# it (move done, cancel_close), and so does a set on a done item, since status, pr, type or from can change.
stamp_outcome() {
  item_write_ok "$1"
  outcome_store outcome-stamp "$1" --held || store_rc $?
}

lane_outcome() {
  local o='' c=${6:-} why=''
  local -a w=()
  [ -n "$1" ] || return 0
  case "$3:$4" in
    done:ok) o=ok c=close ;;
    done:failed) o=failed c=close ;;
    done:cancelled) o=unrated c=cancel ;;
    queued:) case "$2" in running | review) o=redo c=${c:-requeue} ;; *) return 0 ;; esac ;;
    *) return 0 ;;
  esac
  if unrated_end "${5:-}"; then o=unrated c=$5; elif unrated_cause "$c"; then o=unrated; fi
  [ "$o:${5:-}:${8:-}" != failed::canary ] || o=unrated   # no end: canary-close's verdict, not a reaped run
  if [ "$o" = failed ]; then
    if [ -n "${5:-}" ]; then why="the run ended before it closed the item (end $5)"; else why="${7:0:200}"; fi
    [ -z "$why" ] || w=(--why "$why")
  fi
  model-lane outcome "$1" "$o" "${w[@]}" --cause "$c" >/dev/null 2>&1 || echo "agent-queue: model-lane outcome $1 $o --cause $c failed" >&2
}

# pull_after <slug> <file> -- an item that closed ok pulls the board rows gated #after/<its row> now
# (fleet-dispatch pull-after: promoted behind the same gates and room a pass checks, the urgent and high
# ones started), so a row that waits on this one (an add --after its row id, a phase kept on its row) takes the
# slot the closing session frees and waits for no dispatch pass; a phase queued as an item is released by its
# own after: instead. An item with no row has nothing waiting on it there. A failed pull leaves the rows for
# the next pass, which reads the row closed. AGENT_QUEUE_START=0 (the shepherd's idle close) still pulls:
# fleet-dispatch pull-after --queue-only queues the rows and starts none (2026-11-21: ar-4357 sat 10h behind
# ar-4356, which the shepherd closed with the pull skipped and a fleet cap kept a pass from filling it).
pull_after() {
  local row rc=0
  row="$(item_row "$2")"
  [ -n "$row" ] || return 0
  # fleet-dispatch adds through this script, so it runs with the lock gone and fd 8 out of tmux: cmd_move let it go.
  if [ "${AGENT_QUEUE_START:-1}" = 1 ]; then fleet-dispatch pull-after "${row#*:}" || rc=$?
  else fleet-dispatch pull-after --queue-only "${row#*:}" || rc=$?; fi
  [ "$rc" = 0 ] ||
    echo "agent-queue: the rows after ${row#*:} were not pulled now, so the next dispatch pass promotes them" >&2
  return 0
}


# area_held <project> <area> [<slug>] -- warn when another active item of the project already holds the area.
# Dispatch never picks a row on a held area (fleet-dispatch queue_areas); a start by hand (add --running, a
# session's own claim) is the human's call, so it is told who holds it and goes ahead.
area_held() { [ -n "$2" ] || return 0; owner_check --project "$1" --area "$2" --self "${3:-}"; }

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

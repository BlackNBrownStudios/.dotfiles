# shellcheck shell=bash
# fleet-dispatch lib/queue.sh: Picks which queue items a pass starts, in order, including preemption of runner sessions and the per-item start.
# Function definitions only; the entry point sources it (docs/architecture.md "Fleet code").

# runs_now <item json> -- the item is urgent or a fresh ask (ASK_JQ).
runs_now() {
  # bounded: an epoch second or a count; a numeric setting
  jq -e --argjson now "$(date +%s)" --argjson h "$DISPATCH_ASK_FRESH_H" "$ASK_JQ runs_now(\$now; \$h)" <<<"$1" >/dev/null 2>&1
}

# pass_order <item json lines> -> the order a pass tries them in: every red (a tripped watch's first), then the
# items the human placed (`agent-queue place`, a `pos:` number, in pos order, as agent-queue's own order puts them,
# so a drag or a move up or down is what a pass's starts follow, ar-8544), then the human's urgent items and fresh asks that
# are not red (runs_now; an open sprint's urgent rows among them), then each item that holds a red's cause (a
# `cause:` tag a red session handed it, fix-red section 6), then the ready urgent or high chain successors
# (chain_high: a plan's next phase, a validate item), then the short items
# (short_item), then the rest in agent-queue's order. Each start still reads the full gate (load, memory, weekly
# pace, reserve, budget, holds): the red, chain, plan-load and sprint floors that started these past it are gone,
# so the order is all they keep (plan floors-obey-load P1, the human 2026-12-08). A short item ahead of the rest
# matters because reds and cleanup took a pass's start cap before a class under its min_live (ar-4890: 1 unity of
# its 6 live). A red's owner goes ahead of the tail because triage queues nothing for a cause it holds: in the
# tail it waited while its red stayed (ar-9961: after-merge-928dc4d-2441, the home-config apply ar-9903 handed
# ConvergenceDrift to, sat queued from 2026-12-15 while three more merges drifted the hosts). It goes behind
# the human's own work, since its tag stays after its red clears. Order only: the share cap and every gate hold it.
# Input jq cannot read is named and passed on in queue order, so the pass says why it is unsorted.
pass_order() {
  [ -n "$1" ] || return 0
  # bounded: now and h are one number each
  jq -sc --argjson now "$(date +%s)" --argjson h "$DISPATCH_ASK_FRESH_H" "$ASK_JQ$CHAIN_JQ"'
    def has($t): (" " + (.tags // "") + " ") | contains(" \($t) ");
    def first_of(f): [.[] | select(f)];
    def placed: ((.pos // "") | tostring | test("^[0-9]+$"));
    def owns_red: (.tags // "") | tostring | test("(^|\\s)cause:\\S");
    ([.[] | select(has("red"))] | sort_by(has("watch") | not)) as $reds
    | [.[] | select(has("red") | not)] as $unred
    | ([$unred[] | select(placed)] | sort_by(.pos | tonumber)) as $placed
    | [$unred[] | select(placed | not)] as $rest
    | ($rest | first_of(runs_now($now; $h))) as $human
    | [$rest[] | select(runs_now($now; $h) | not)] as $rest
    | ($rest | first_of(owns_red)) as $owners
    | [$rest[] | select(owns_red | not)] as $rest
    | ($rest | first_of(chain_high)) as $chain
    | [$rest[] | select(chain_high | not)] as $rest
    | ($reds + $placed + $human + $owners + $chain + [$rest[] | select(.short == true)] + [$rest[] | select(.short != true)])[]' <<<"$1" \
    || { say "pass_order: jq could not read the queue items, so they start in queue order"; printf '%s\n' "$1"; }
}

# runs_now_label <item json> -> "urgent" or "ask", the word the run log names it by.
runs_now_label() { if [ "$(jq -r .priority <<<"$1")" = urgent ]; then echo urgent; else echo ask; fi; }

lane_cached() {
  awk -F'\t' -v d="$(date +%F)" -v s="$1" '$1 == d && $2 == s { print $3; exit }' "$LANE_CACHE" 2>/dev/null |
    # bounded: a numeric setting
    jq -c --argjson ttl "$LANE_FALLBACK_TTL" 'select(.by != "fallback" or now - (.cached_at // 0) < $ttl)' 2>/dev/null
}

# lane_cache <slug> <verdict json> [claude only 0|1] -- cache the verdict of an item no source could take for the rest of
# the day; claude_only marks one whose route had claude alone to try (route rc 2), which claude_only_skip drops
# unrouted while no account has room. A verdict cached before keeps its cached_at, so a fallback's TTL is not reset.
lane_cache() {
  local d; d=$(date +%F); mkdir -p "$DIR"
  # bounded: a 0 or 1 flag
  { awk -F'\t' -v d="$d" -v s="$1" '$1 == d && $2 != s' "$LANE_CACHE" 2>/dev/null; printf '%s\t%s\t%s\n' "$d" "$1" "$(jq -c --argjson c "${3:-0}" '.cached_at //= (now | floor) | if $c == 1 then .claude_only = true else del(.claude_only) end' <<<"$2")"; } > "$LANE_CACHE.tmp" &&
    mv -f "$LANE_CACHE.tmp" "$LANE_CACHE"
}

# run_queue <item json lines> <room> -- start up to <room> queued items nothing holds. The machine-wide
# gates are asked once: presence is none of them, and a board-filled item starts under them as the
# human's own items do.
# A runnable item left waiting is BLOCKED, not NOOP: on 11-03 a gate held every pass for 7.5h and
# each one published NOOP, which every dashboard showed green. A dispatch hold is BLOCKED the same way.
run_queue() {
  local items="$1" head why
  head=$(head -n 1 <<<"$items")
  why=$(gate)
  if [ -n "$why" ]; then
    RUN_GATED=1
    # The human's urgent items go past the weekly pace alone. Then, with the room left, a class under its
    # min_live fills its gap past the weekly pace alone; the rest of the queue stays held. A red waits here
    # like any item: no floor starts one past load, memory or the weekly pace (plan floors-obey-load P1).
    local frc before=${STARTED:-0} sf=${START_FAILED:-}
    human_floor_start "$items" "$2" "$why"; frc=$?
    [ "$frc" = "$FLOOR_SHUT" ] || { [ "$frc" = 0 ] && launch_failed_only "$before" "$sf"; } || return "$frc"
    short_floor_start "$items" $(( $2 - ${STARTED:-0} + before )) "$why"; frc=$?
    [ "$frc" = "$FLOOR_SHUT" ] || return "$frc"
    [ "${STARTED:-0}" -eq "$before" ] || return 0
    settle BLOCKED "$why, queue item $(jq -r .slug <<<"$head") waits"
    item_skip "$head" "$(gate_id "$why")"
    [ "$DRY" = 1 ] || return 0
  fi
  start_items "$(pass_order "$items")" "$2"
}

# start_items <item json lines> <room> -- past the pass's gate: start up to <room> items in
# queue order, each the first nothing holds. A round picks and prepares items one at a time up to the room (pick_item,
# start_item_prep: quick reads), then launches them in waves (start_item_launch, start_round_run) and
# finishes them in pick order (start_item_done). A launch takes 15 to 60 s (wt new, ssh, account link):
# launched one after another, the fleet started one session a minute and a kick was capped at one start a
# round so it would not hold the lock (KICK_STARTS, ar-5068, deleted 2026-12-07). Each pick after the first
# reads the gate again, counting the picks not yet launched as fresh starts (START_PENDING, pending_load), so
# one round cannot stack starts past the load pace; the units, a worker's units and the project share are
# taken at the pick and given back for a launch that did not start. A pass's main start loop (wake_loop) that
# has used its room reads it again when a wake landed since it last did (pass_wake_room). Only a stop before
# anything started is settled; a later one is said, so a pass that started a session still publishes WORKED.
# A failed launch (any rc but 0, 3, 4, 5; cmd_start's rc 6, still live in a run of its own, rc 7, a hold of its own pending, and rc 8, no free worktree slot where it starts, read as 4) is that item's own: its slug joins START_FAILED, it is dropped for the
# rest of the process and the pass goes on as if it were not queued, however many fail, rc 0; start_failed_end
# makes FAILED the outcome again when nothing started; DISPATCH_LAUNCH_FAIL_RUN (3) failures in a row with
# none started between end the pass after their wave (start_round_run), rc 1, so a fault every start hits stops at
# one wave, not the queue. rc 3 (usage unreadable) alone ends the pass: no item behind it could be routed either. Why: from
# 00:46 to 03:28 on 2026-11-29 every pass and kick ended on one red item tmux would not take ("command too
# long") and started nothing, with 21 of 26 runnable, which held the queued age p90 at 667m (watch queue-age,
# ar-4554); a second failed start still ended the pass (ar-6687).
start_items() {
  local items="$1" room="$2" n=0 taken=0 late_held=0 slot_held=0 why fails=0 gated usage yielded fail_run=${DISPATCH_LAUNCH_FAIL_RUN:-3} rd_t rd_pick=0
  local -a r_it r_host r_note r_slug r_harness r_floor r_verdict r_acct r_model r_door
  # The core-only verdicts start_item_prep reads (core_gate), read once a pass, not once an item (ar-8752).
  local CORE_ROW=$CORE_ROW core_feed
  if [ -n "${DISPATCH_CORE_PROJECTS:-}" ] && [ -z "$CORE_ROW" ] && core_feed=$(promote_feed); then CORE_ROW=$(core_row_ids "$core_feed"); fi
  [ -z "${START_FAILED:-}" ] || items=$(jq -c --arg s "$START_FAILED" 'select(.slug as $x | ($s | split(" ") | index($x)) == null)' <<<"$items")
  claude_only_skip
  while [ -n "$items" ] && { [ "$n" -lt "$room" ] || pass_wake_room "$n"; }; do
    gated='' usage=0 yielded=''
    rd_t=$SECONDS
    start_round_pick || return 0
    rd_pick=$(( SECONDS - rd_t ))   # start_round_run's line says it
    [ "${#r_it[@]}" -eq 0 ] || start_round_run || { room_flush 1; return 1; }   # a fault held the room read's starts (room_flush)
    [ "$usage" = 0 ] || return 0
    [ -z "$gated" ] || { say "$gated, the pass stops after $n started"; return 0; }
    [ -z "$yielded" ] || { kick_yield_end; return 0; }
    # A serve (kick_serve) runs one round: the round it serves beside finishes its own starts only once the serve
    # returns, and cmd_kick's next round reads the wake again for what it left. A second round held that finish:
    # the p90 round of 2026-12-12 (797 s) waited 643 s on its serve's two rounds; and a pick that failed with
    # only that round's launches pending looped here with no pick, silent, until a pass waited on the lock
    # (1396 s, ar-9011).
    [ -z "${KICK_SERVING:-}" ] || return 0
  done
  # No item it tried had a source with room it may run on: held, so BLOCKED, naming what it tried.
  if [ "$n" -eq 0 ] && [ "$taken" -eq 0 ] && [ "${#NO_ROUTE[@]}" -gt 0 ] && [ "${TRAINEE_PASS:-0}${BATCH_PASS:-0}${OTHER_PASS:-0}" = 000 ]; then
    why=$(printf '%s, ' "${NO_ROUTE[@]:0:3}")
    [ "${#NO_ROUTE[@]}" -le 3 ] || why="$why$(( ${#NO_ROUTE[@]} - 3 )) more, "
    settle BLOCKED "${NO_ROOM:+$NO_ROOM, and }no queue item has a source with room it may run on: ${why%, }"
    return 0
  fi
  # Every item this pass picked was started by someone else, or held after the pick (late_held, slot_held, start_item_done):
  # the work moved or waits, nothing failed.
  if [ "$n" -eq 0 ] && [ "$taken" -gt 0 ] && [ "${TRAINEE_PASS:-0}${BATCH_PASS:-0}${OTHER_PASS:-0}" = 000 ]; then
    local other=$(( taken - late_held - slot_held ))
    why=''
    [ "$late_held" -eq 0 ] || why="$late_held queue item(s) this pass picked wait on a hold set after the pick"
    [ "$slot_held" -eq 0 ] || why+="${why:+, and }$slot_held queue item(s) this pass picked wait for a free worktree slot"
    if [ -z "$why" ]; then why="another start took the $taken queue item(s) this pass picked"
    elif [ "$other" -gt 0 ]; then why+=", and another start took $other"; fi
    # A full slot pool is a fault for wt gc to clear, so it is BLOCKED (amber) as pick_stop settles a pick it holds, never a green NOOP.
    if [ "$slot_held" -eq 0 ]; then settle NOOP "$why"; else held_settle "$why"; fi
  fi
  [ "$n" -gt 0 ] && [ -n "$items" ] || return 0
  # A limit, not the machine, stopped the pass: say which, so the human can raise it (headroom).
  # Not on a floor past a full fleet: the pace target already holds the rest, by design. Not in a kick's serve
  # (kick_serve), whose room counted its round's launches whole: the round's own read says what is left.
  [ "${FLOOR_QUIET:-0}" = 0 ] && [ -z "${KICK_SERVING:-}" ] || return 0
  why=$(gate)
  [ -z "$why" ] || return 0
  local limit="the pace target $TARGET"
  settle WORKED "under-used: started $n, $limit is the limit while $(grep -c . <<<"$items") runnable wait and the gates are open (fleet-dispatch headroom)"; item_skip "$(head -n 1 <<<"$items")" pace
  [ "$DRY" = 1 ] || logline "under-used: started $n, $limit is the limit, $(grep -c . <<<"$items") runnable left"
  return 0
}

# claude_only_skip -- start_items' items less those claude alone may run (lane_cache's claude_only, read as lane_cached
# reads a verdict) while no Claude account has room (acct_room rc 1), each held as "room" (item_skip) with one say line
# and one NO_ROUTE entry for them all. Routed, each was refused the same way, one at a time: about 3 s an item through
# pick_item and start_item_prep, so a kick round over about 100 of them ran 47 min (ar-8640). An item pinned to a
# harness routes as before, and a short item (short_item) too unless the class floor is already open (SHORT_PASS),
# as its own start may lift an account refused for its pace alone. Read once a call: an account a close frees mid-call
# takes them at the next pass or kick round. Not in a dry run, which routes nothing, nor on the trainee floor. The cache
# is the day's, so the first round of a day routes each item once more, as it asks model-lane again.
claude_only_skip() {
  [ "$DRY" = 0 ] && [ "${TRAINEE_PASS:-0}" = 0 ] && [ -n "$items" ] || return 0   # mechanism: a dry run's and the trainee floor's own marks
  local only drop sel sp k it pl e rc=0 ACCT_ROWS='' ACCT_DIR='' ACCT_WHY='' ACCT_PAST_PACE=0
  local -a keep=()
  only=$(awk -F'\t' -v d="$(date +%F)" '$1 == d { print $2 "\t" $3 }' "$LANE_CACHE" 2>/dev/null |
    # bounded: a numeric setting
    jq -Rsc --argjson ttl "$LANE_FALLBACK_TTL" '[split("\n")[] | select(length > 0) | index("\t") as $i
      | {s: .[:$i], v: (.[$i + 1:] | fromjson? // {})}
      | select(.v.claude_only == true and (.v.by != "fallback" or now - (.v.cached_at // 0) < $ttl)) | .s]' 2>/dev/null)
  [ -n "$only" ] && [ "$only" != '[]' ] || return 0
  acct_room || rc=$?
  [ "$rc" = 1 ] || return 0
  sel='(.agent // "claude") as $a | ($a == "claude" or $a == "claude-cloud" or $a == (.routed // ""))
    and (.slug as $s | any($o[0][]; . == $s)) and (.short != true or $sp == "1")'
  sp=${SHORT_PASS:-0}   # mechanism: the class floor's own mark
  drop=$(jq -c --slurpfile o <(printf '%s\n' "$only") --arg sp "$sp" "select($sel)" <<<"$items" 2>/dev/null)
  [ -n "$drop" ] || return 0
  items=$(jq -c --slurpfile o <(printf '%s\n' "$only") --arg sp "$sp" "select($sel | not)" <<<"$items")
  k=$(grep -c . <<<"$drop")
  # Only the items not stamped "room" yet: item_skip's own read is a process an item.
  while IFS= read -r it; do item_skip "$it" room; done < <(
    jq -c --slurpfile st <(awk -F'\t' '$2 == "room" { print $1 }' "$ITEM_SKIPS" 2>/dev/null | jq -Rsc 'split("\n") | map(select(length > 0))') \
      'select(.slug as $s | any($st[0][]; . == $s) | not)' <<<"$drop")
  pl=$([ "$k" = 1 ] || echo s)
  say "not routed: $k queue item$pl claude alone may run, as no account has room ($ACCT_WHY)"
  # One entry a pass: a pass's later start_items (the fill's) replaces an earlier one's.
  for e in "${NO_ROUTE[@]}"; do [[ "$e" == *" claude alone may run (claude: no account has room)" ]] || keep+=("$e"); done
  NO_ROUTE=("${keep[@]}" "$k item$pl claude alone may run (claude: no account has room)"); NO_ROOM=$ACCT_WHY
}

# start_units <item json> <host> <sign> -- take (-1) or give back (1) the run units an item's start holds:
# its worker's (HOST_TAKEN, host_free) when placed on one, else this runner's (UNITS_FREE) and this machine's memory's (HOLDER_FREE,
# which a floor's own UNITS_FREE does not reset). start_items takes them at the
# pick, so the next pick of its round sees them gone, and gives them back for a launch that did not start.
start_units() {
  local u; u=$(weight_units "$(jq -r '.weight // "light"' <<<"$1")")
  if [ -n "$2" ]; then HOST_TAKEN[$2]=$(( ${HOST_TAKEN[$2]:-0} - $3 * u ))
  else
    UNITS_FREE=$(( UNITS_FREE + $3 * u ))
    [ -z "${HOLDER_FREE:-}" ] || HOLDER_FREE=$(( HOLDER_FREE + $3 * u ))
  fi
}

# start_round_pick -- one round of start_items: pick and prepare items in turn into its r_* arrays until the room
# with those it started, reading the gate before each pick after the first. Each pick takes its units and share
# at once, and until the round launches it counts as a start where every later pick of the round looks: a
# fresh start to the load gate (START_PENDING, pending_load) and live on its account or source in claude-acct's
# room (CLAUDE_ACCT_PENDING), so a round starts no more on an account or a source's max_live than one start
# after another did. Sets the caller's gated or usage when the gate or the account read ends the round, yielded when a kick stops for a waiting pass (kick_yields); rc 1 when a pick ended the pass
# (pick_stop said or settled why). Each pick reads `claude-acct room --json` once (PICK_ACCT_ROWS, acct_rows) for its
# gate, pick_item and start_item_prep: each read was its own, about 0.5 s on razer, and 34 of them filled 13 s of a
# 9-pick round's 31 s (2026-12-14, ar-9668). The read is taken with the round's earlier picks pending, as theirs were.
# The round's picks share one read each of what no pick of it changes (PICK_SHARE, shared_read): the github budget,
# the queue's ladder rows and each route's own room; the started events are the command's one record read (record_read).
# claude-acct's room inputs (usage reads, live sessions, running items) are one of those: the round names claude-acct a
# file for them (CLAUDE_ACCT_BASE), which its first room read writes and each later one reads, while every pick's
# verdict still counts the round's earlier picks (CLAUDE_ACCT_PENDING), so the read stays fresh where a pick changes it.
start_round_pick() {
  local PICK_SHARE rc read_before=${acct_reads:-}
  PICK_SHARE=$(scratch_mktemp -d) || PICK_SHARE=''   # none made, each read runs live
  local -x CLAUDE_ACCT_BASE=${PICK_SHARE:+$PICK_SHARE/acct-base}
  round_picks; rc=$?
  acct_base_take
  [ "${acct_reads:-}" = "$read_before" ] || acct_reads+=' r'   # a round that read the inputs (pass_mark)
  [ -z "$PICK_SHARE" ] || rm -rf "$PICK_SHARE"
  return "$rc"
}

# acct_base_take -- count the room inputs claude-acct read into the round's base (CLAUDE_ACCT_BASE), its "read" line the
# seconds they took, into acct_reads (main declares it per verb; pass_mark says it), and remove the base, so the
# next room read of the round reads them afresh: a park frees an account (round_picks), and a round's end drops it.
acct_base_take() {
  local s
  [ -n "${CLAUDE_ACCT_BASE:-}" ] && [ -s "$CLAUDE_ACCT_BASE" ] || return 0
  s=$(awk -F'\037' '$1 == "read" { print $2 }' "$CLAUDE_ACCT_BASE")
  acct_reads+=" ${s:-0}"
  rm -f "$CLAUDE_ACCT_BASE"
}

# round_picks -- start_round_pick's picks, in the round it opened.
round_picks() {
  local START_PENDING=0 rc i
  local PICK_ACCT_ROWS=''
  # A kick's serve beside its round's launches (kick_serve): each launch still running is a pick of this round on
  # its account (LAUNCHING_ACCT) and to the load gate (LAUNCHING_N, pending_load); pass_room took it off the room.
  local -x CLAUDE_ACCT_PENDING=${LAUNCHING_ACCT:-}
  r_it=() r_host=() r_note=() r_slug=() r_harness=() r_floor=() r_verdict=() r_acct=() r_model=() r_door=()
  while [ -n "$items" ] && [ $(( n + START_PENDING )) -lt "$room" ]; do
    ! kick_yields || { yielded=1; room_flush 1; return 0; }   # the pass it yields to starts what fit (room_flush)
    PICK_ACCT_ROWS=$(ACCT_ROWS='' PICK_ACCT_ROWS='' acct_rows)   # a fresh read: neither an earlier pick's nor the caller's
    if [ $(( n + START_PENDING + ${LAUNCHING_N:-0} )) -gt 0 ]; then   # mechanism: no serve is none launching
      why=$(gate)
      [ -z "$why" ] || { gated=$why; return 0; }
    fi
    if ! pick_item "$items"; then
      # A pick that fails with launches pending launches them first: the next round picks against what they
      # freed or took (a serve's, beside its round's launches: cmd_kick's next round, as start_items ends a serve). A park (preempt_pick) reads the live units, which a pending launch is not in yet, nor a
      # round's launch still running beside a kick's serve (LAUNCHING_N).
      if [ $(( START_PENDING + ${LAUNCHING_N:-0} )) -gt 0 ]; then   # mechanism: no serve is none launching
        [ "$START_PENDING" -gt 0 ] || say "kick: $PICK_WHY beside the $LAUNCHING_N launching, the next round reads it with them done"
        return 0
      fi
      PICK_ACCT_ROWS=''; acct_base_take   # a park frees an account: its pick reads the room afresh, its inputs too
      preempt_pick || { pick_stop; return 1; }
    fi
    items=$(jq -c --arg s "$(jq -r .slug <<<"$PICKED")" 'select(.slug != $s)' <<<"$items")
    i=${#r_it[@]}
    start_item_prep "$PICKED" "$i"; rc=$?
    [ "$rc" -ne 3 ] || { usage=1; room_flush 1; return 0; }   # a fault, not a hold: what fit stays owed (room_flush)
    [ "$rc" -eq 0 ] || continue
    r_it[i]=$PICKED r_host[i]=$PLACE_HOST r_note[i]=${PICK_NOTE:-}
    start_units "$PICKED" "$PLACE_HOST" -1; share_count "$PICKED"
    room_picks=$(( ${room_picks:-0} + 1 ))   # the room read's starts: what it owed (room_flush) # mechanism: a count, from none
    START_PENDING=$(( START_PENDING + 1 )) CLAUDE_ACCT_PENDING+="${r_harness[i]}"$'\t'"${r_acct[i]}"$'\n'
  done
}

# pick_stop -- say or settle why pick_item started nothing more (PICK_WHY), once a round has no launch pending.
pick_stop() {
  # Every item too heavy for the units left is a full fleet, not a block: NOOP, as cmd_run says.
  if [ "$n" -gt 0 ] || [ "${FLOOR_QUIET:-0}" = 1 ]; then say "$PICK_WHY"
  elif [ "$PICK_FULL" = 1 ]; then settle NOOP "$PICK_WHY"
  # A full project share, a sprint's slots or no checkout here (the queue-age watch and hosts' unplaceable line report one no worker ever takes) hold by design: cmd_run goes on to the board for another project's
  # row, and a pass that starts none is NOOP, the hold named, never the BLOCKED fleet-liveness reads as a stall.
  elif [[ "$PICK_WHY" == "project share full"* || "$PICK_WHY" == "sprint slots full"* || "$PICK_WHY" == "no checkout here"* ]]; then
    if [ "${HELD_FALLS_THROUGH:-0}" = 1 ]; then SHARE_HELD=$PICK_WHY; say "$PICK_WHY"; else settle NOOP "$PICK_WHY"; fi
  else held_settle "$PICK_WHY"; fi
}

# held_settle <why> -- a pass held a queue item it could start: under HELD_FALLS_THROUGH cmd_run goes on to the board
# and settles the pass there, BLOCKED by this unless a row starts; otherwise it is BLOCKED now.
held_settle() {
  if [ "${HELD_FALLS_THROUGH:-0}" = 1 ]; then QUEUE_HELD=$1; say "$1"; else settle BLOCKED "$1"; fi
}

# start_round_run -- launch the items start_round_pick picked in waves, each launch in its own subshell
# (start_item_launch), then replay each one's output and finish it in pick order (start_round_one). Until a launch
# has worked this pass, or while launches fail, a wave is no more than the failures DISPATCH_LAUNCH_FAIL_RUN has
# left: a launch fault every item would hit (tmux down, no disk) fails that many, as the serial loop did, not the
# whole room at once (ar-4554); once one works the next wave is every pick left. Between waves the gate and
# kick_yields are read again, as a pick after the first reads them, and a stop gives the picks not launched back
# (their units and share) and drops them from the round. rc 1 when DISPATCH_LAUNCH_FAIL_RUN launches failed in a
# row with none started between: the pass stops. The store syncs of its worker starts are the round's, one push
# each side of the launches (round_push): a full sync holds store-sync's one lock, so one a start ran them one
# after another, about 7 s each (11 worker starts of one round recorded 22:56:24 to 22:57:46 on 2026-12-08,
# ar-8363). Before: origin holds every picked item when its pane opens (ar-8035). After: each worker a launch
# started on pulls its store once for all of them (worker_pull), the workers at once, after the round's start
# lines: a session there that closes its item before then conflicts, as before ar-3439, so the window is the
# round's slowest launch past its own (a launch is 15 to 60 s; a session takes minutes to close). Why waves in one
# round, not a round a wave: a 9-start pass ran two rounds, and the second's push and pull cost 62 s of its 398 s
# (razer 2026-12-14, ar-9668).
start_round_run() {
  local d i a rc stop=0 h post='' rs_t=$SECONDS wave why served serve=1   # served, serve: round_wait's, kept across waves
  local -a pids rcs pre=() todo
  local -A pull=() left=() rs=()
  if ! d=$(scratch_mktemp -d); then
    say "start: no temp dir for the round's launches"
    for i in "${!r_it[@]}"; do start_units "${r_it[i]}" "${r_host[i]}" 1; share_count "${r_it[i]}" -1; done
    return 1
  fi
  for i in "${!r_it[@]}"; do [ -z "${r_host[i]}" ] || pre+=("${r_slug[i]}"); done
  [ "$DRY" = 1 ] || [ "${#pre[@]}" -eq 0 ] || round_push "before their panes" "${pre[*]}" "each session reads its item once a sync carries it"
  round_mark push_before
  todo=("${!r_it[@]}")
  while [ "${#todo[@]}" -gt 0 ]; do
    wave=${#todo[@]}
    if [ "${STARTED:-0}" -eq 0 ] || [ "$fails" -gt 0 ]; then   # mechanism: no start counted yet is none
      [ "$wave" -le $(( fail_run - fails )) ] || wave=$(( fail_run - fails ))
      [ "$wave" -ge 1 ] || wave=1
    fi
    for i in "${todo[@]:0:wave}"; do
      start_item_launch "$i" "$d" &
      left[$!]=$i
    done
    round_wait
    round_mark launches
    for i in "${todo[@]:0:wave}"; do
      rc=${rcs[i]}
      cat "$d/$i.out" 2>/dev/null; cat "$d/$i.err" >&2 2>/dev/null
      start_round_one "$i" "$rc" "$(cat "$d/$i.cause" 2>/dev/null)" || stop=1
      [ "$rc" -ne 0 ] || [ "$DRY" = 1 ] || [ -z "${r_host[i]}" ] || { pull[${r_host[i]}]+=" ${r_slug[i]}"; post+=" ${r_slug[i]}"; }
    done
    round_mark finish
    todo=("${todo[@]:wave}")
    ! slot_full || round_slot_hold
    [ "$stop" = 0 ] && [ "${#todo[@]}" -gt 0 ] || break
    ! kick_yields || { yielded=1; break; }
    why=$(gate)   # its seconds count in the next wave's launches
    [ -z "$why" ] || { gated=$why; break; }
  done
  for i in "${todo[@]}"; do
    start_units "${r_it[i]}" "${r_host[i]}" 1; share_count "${r_it[i]}" -1
    for a in r_it r_host r_note r_slug r_harness r_floor r_verdict r_acct r_model r_door; do unset "${a}[$i]"; done
  done
  pids=()
  [ "${#pull[@]}" -eq 0 ] || round_push "after their starts" "${post# }" "its worker's pull below reads each one"
  round_mark push_after
  for h in "${!pull[@]}"; do round_pull "$h" "${pull[$h]}" "$d/pull.$h" & pids+=("$!"); done
  [ "${#pids[@]}" -eq 0 ] || wait "${pids[@]}"
  round_mark pull
  [ "$DRY" = 1 ] || round_steps_say
  rm -rf "$d"
  [ "$stop" = 0 ]
}

# round_slot_hold -- start_round_run's picks not yet launched (todo) whose repo a wave found with no free worktree slot
# where they start (slot_full) are held, not launched: their units and share go back, they leave the round, and each
# counts in taken and slot_held as start_item_done's rc 8 does. Why: a round picks all its items before its first
# wave, so pick_holds reads a slot_full mark only at the next round's picks, and a later wave launched the held repo
# again (ar-9531).
round_slot_hold() {
  local i a; local -a keep=()
  for i in "${todo[@]}"; do
    if slot_full "${r_host[i]}" "$(project_repo_path "$(jq -r .project <<<"${r_it[i]}")")"; then
      start_units "${r_it[i]}" "${r_host[i]}" 1; share_count "${r_it[i]}" -1; item_skip "${r_it[i]}" slot
      taken=$((taken + 1)) slot_held=$((slot_held + 1))
      say "queue item ${r_slug[i]} waits for a free worktree slot${r_host[i]:+ on ${r_host[i]}}; it stays queued, as a launch this round found none"
      for a in r_it r_host r_note r_slug r_harness r_floor r_verdict r_acct r_model r_door; do unset "${a}[$i]"; done
    else keep+=("$i"); fi
  done
  todo=("${keep[@]}")
}

# round_mark <phase> -- add to start_round_run's rs[<phase>] the seconds since its last mark (rs_t): each wave adds
# to its launches and finish. The marks follow one another from the round's start, so the phases and start_items'
# pick add up to the round's seconds.
round_mark() { rs[$1]=$(( ${rs[$1]:-0} + SECONDS - rs_t )); rs_t=$SECONDS; }

# round_steps_say -- one `round steps:` line for the round start_round_run just ran, as `kick steps:` is a kick's, and
# the same numbers as a record in ROUND_STEPS_LOG for `stats --kick`: the round's starts, each phase's seconds (pick is
# start_round_pick's, the rest start_round_run's), the slowest launch with its item and host, the slowest worker pull,
# and after `by host:` each host's slowest launch and its pull (a start with no host is `local`). Why: a round's logged
# lines covered 3 of its 10 minutes, so the step holding rounds of 2+ starts (p50 240 s, p90 871 s) had no name or
# host (ar-9010). A launch's seconds are start_item_launch's own (<dir>/<i>.secs), a pull's round_pull's (<dir>/pull.<host>).
# The launches phase includes a kick's serve beside them (round_wait), which says a round steps line of its own.
round_steps_say() {
  local i h s slow_i='' slow_s=-1 pslow='' pslow_s=-1 byhost='' total hostj pullj ph line
  local -A hl=() hp=()
  for i in "${!r_it[@]}"; do
    s=$(cat "$d/$i.secs" 2>/dev/null); [[ "$s" =~ ^[0-9]+$ ]] || continue
    h=${r_host[i]:-local}
    if [ "$s" -gt "$slow_s" ]; then slow_s=$s slow_i=$i; fi
    if [ "$s" -gt "${hl[$h]:--1}" ]; then hl[$h]=$s; fi
  done
  for h in "${!pull[@]}"; do
    s=$(cat "$d/pull.$h" 2>/dev/null); [[ "$s" =~ ^[0-9]+$ ]] || continue
    hp[$h]=$s
    if [ "$s" -gt "$pslow_s" ]; then pslow_s=$s pslow=$h; fi
  done
  total=$rd_pick
  for ph in push_before launches finish push_after pull; do total=$(( total + ${rs[$ph]:-0} )); done
  line="${#r_it[@]} starts, pick ${rd_pick}s, push before ${rs[push_before]}s, launches ${rs[launches]}s"
  [ -z "$slow_i" ] || line+=" (slowest ${r_slug[slow_i]} on ${r_host[slow_i]:-local})"
  line+=", finish ${rs[finish]}s, push after ${rs[push_after]}s, pull ${rs[pull]}s"
  [ -z "$pslow" ] || line+=" (slowest $pslow)"
  line+="; ${total}s in all"
  for h in "${!hl[@]}"; do byhost+="${byhost:+, }launch $h ${hl[$h]}s"; done
  for h in "${!hp[@]}"; do byhost+="${byhost:+, }pull $h ${hp[$h]}s"; done
  hostj=$(for h in "${!hl[@]}"; do printf '%s %s\n' "$h" "${hl[$h]}"; done | jq -Rnc '[inputs | split(" ") | {(.[0]): (.[1] | tonumber)}] | add // {}')
  pullj=$(for h in "${!hp[@]}"; do printf '%s %s\n' "$h" "${hp[$h]}"; done | jq -Rnc '[inputs | split(" ") | {(.[0]): (.[1] | tonumber)}] | add // {}')
  [ -z "$byhost" ] || line+="; by host: $byhost"
  say "round steps: $line"
  # Only rounds of 2 or more starts are kept (stats --kick's), and a serve's is flagged: its seconds are also inside the outer round's launches.
  [ "${#r_it[@]}" -lt 2 ] || round_steps_record "$total" "$hostj" "$pullj" "${slow_i:+${r_slug[slow_i]}}" "${slow_i:+${r_host[slow_i]:-local}}" "${slow_s#-1}"
}

# round_steps_record <total s> <launch json> <pull json> <slowest item> <its host> <its s> -- the round's line in
# ROUND_STEPS_LOG for round_steps_say (start_round_run's rd_pick, rs and r_it): {ts, starts, secs, phases, launch (host
# -> its slowest launch's seconds), pull (host -> seconds), slowest, nested (a kick's serve, inside the outer round's launches)}. Appended, and cut to ROUND_STEPS_KEEP lines once
# it is 100 over; a failed write is no failure of the round.
round_steps_record() {
  local line nested=false
  [ -z "${KICK_SERVING:-}" ] || nested=true
  # bounded: second counts and a start count
  line=$(jq -cn --arg ts "$(date -Is)" --argjson n "${#r_it[@]}" --argjson t "$1" --argjson l "$2" --argjson p "$3" \
    --arg si "$4" --arg sh "$5" --argjson ss "${6:-0}" --argjson pick "$rd_pick" --argjson nested "$nested" \
    --argjson pb "${rs[push_before]}" --argjson la "${rs[launches]}" --argjson fin "${rs[finish]}" --argjson pa "${rs[push_after]}" --argjson pu "${rs[pull]}" \
    '{ts: $ts, starts: $n, secs: $t, phases: {pick: $pick, push_before: $pb, launches: $la, finish: $fin, push_after: $pa, pull: $pu},
      nested: $nested, launch: $l, pull: $p, slowest: {item: $si, host: $sh, secs: $ss}}') || return 0
  { mkdir -p "${ROUND_STEPS_LOG%/*}" && printf '%s\n' "$line" >> "$ROUND_STEPS_LOG"; } 2>/dev/null || { say "round steps: cannot append to $ROUND_STEPS_LOG, so stats --kick will not see this round"; return 0; }
  [ "$(wc -l < "$ROUND_STEPS_LOG")" -le $(( ROUND_STEPS_KEEP + 100 )) ] ||
    { tail -n "$ROUND_STEPS_KEEP" "$ROUND_STEPS_LOG" > "$ROUND_STEPS_LOG.$$" && mv -f "$ROUND_STEPS_LOG.$$" "$ROUND_STEPS_LOG"; } 2>/dev/null || rm -f "$ROUND_STEPS_LOG.$$"
}

# round_wait -- wait for each launch of start_round_run (its left: pid -> round index) into its rcs, in the order they
# end. In a kick (kick_serves), .wake is watched beside them (inotifywait), and a wake that lands before the last
# launch ends is read at once (kick_serve) with the launches still running counted as its own picks: waiting on each
# in turn, a close during the launches (15 to 60 s, a failed one about 120 s on the queue lock) waited for the slowest
# and then the next round's reads, p50 91 s, 86 of 441 closes on 2026-12-06 (ar-8458). A wake that lands while the
# watch arms is caught when the next launch ends, else by cmd_kick's next round. A serve leaves the wake unread
# (kick_serve), so cmd_kick's next round reads it again once the launches are done; round_wait serves each wake
# once (served: the .wake mtime it served, start_round_run's, so a later wave does not serve it again). A watch that
# cannot arm (no inotifywait, no inotify room) ends the watching for the round (serve, start_round_run's too), said once.
round_wait() {
  local p w='' rc fin started now serve_started=''
  if ! kick_serves; then
    for p in "${!left[@]}"; do wait "$p"; rcs[${left[$p]}]=$?; done
    return 0
  fi
  # The wake file as the round's queue read found it (kick_start's queue_seen): a wake before that read is in it.
  [ -n "${served+x}" ] || served=${queue_seen-$KICK_SEEN}   # a kick's (cmd_kick), as kick_serves says this is
  while [ "${#left[@]}" -gt 0 ]; do
    [ "$serve" = 0 ] || [ -n "$w" ] || round_watch "$d/wake.fifo" || {
      serve=0; say "kick: cannot watch $DIR/.wake (inotifywait did not start): a wake during this round's launches waits for the round"
    }
    # Checked once the watch listens, so a wake before it is read here, not lost.
    now=$(dispatch_wake_mtime "$DIR")
    if [ "$serve" = 1 ] && [ "$now" != "$served" ]; then
      served=$now
      # start_items' room (this round's caller) was read before the serve's starts, so they come off it.
      started=${STARTED:-0}   # mechanism: no start counted yet is none
      kick_serve; rc=$?
      [ "$rc" = 0 ] || { serve=0; round_unwatch; }
      [ "$rc" != 2 ] || stop=1   # start_round_run's: the serve's launches failed a run, so the round ends the pass too
      # The serve's starts and failures leave the queue the round picks from next (start_items' items).
      [ -z "$serve_started${START_FAILED:-}" ] || items=$(jq -c --arg s "$serve_started ${START_FAILED:-}" 'select(.slug as $x | ($s | split(" ") | index($x)) == null)' <<<"$items")
      room=$(( room - ${STARTED:-0} + started ))   # mechanism: no start counted yet is none
    fi
    fin=''
    wait -n -p fin "${!left[@]}" ${w:+"$w"}; rc=$?
    if [ -z "$fin" ]; then   # wait -n named none: wait on each launch left by its pid, which keeps its own rc
      for p in "${!left[@]}"; do wait "$p"; rcs[${left[$p]}]=$?; done
      break
    elif [ "$fin" = "$w" ]; then
      w=''
      [ "$rc" = 0 ] || { serve=0; say "kick: the watch on $DIR/.wake ended (inotifywait exit $rc): a wake during this round's launches waits for the round"; }
    else
      rcs[${left[$fin]}]=$rc; unset "left[$fin]"
    fi
  done
  round_unwatch
}

# round_watch <fifo> -- start inotifywait on $DIR/.wake for round_wait and return once it listens (it says "Watches
# established." on stderr, read here through <fifo>), 10 s at most; sets round_wait's w to its pid. It exits 0 on the
# first write. This shell's end of the fifo is closed once it listens, so the launches a serve starts inherit no fd
# of it. rc 1 when it did not start, died, or did not listen in time. The ticks run in a reader this shell waits on:
# a TERM in this shell's own `read -t` ran main's kick trap inside the read, whose timeout bash checks while the trap
# runs, so past the tick it jumped back into the read and dropped the trap, and bash 5.2 aborted (134, ar-9931).
# A TERM ends a wait, and the trap runs once the wait returns.
round_watch() {
  local fd rd rc ticks=10   # 1 s ticks: the 10 s an arming watch gets
  [ -p "$1" ] || mkfifo "$1" 2>/dev/null || return 1
  # Not the kick's lock fds (9, beside_fd): a watch or reader a killed kick orphans would hold the lock until it ends.
  # No create event: a new .wake's write is a close_write, and the create before it would serve an empty file.
  ( [ -z "${beside_fd:-}" ] || exec {beside_fd}>&-
    exec inotifywait -e close_write -e moved_to --include '/\.wake$' "$DIR" ) >/dev/null 2>"$1" 9>&- &
  w=$!
  exec {fd}<>"$1"   # read-write: never blocks on the open, whether or not the watch got as far as its own
  # Sampled: a fifo held read-write never reads EOF, so a watch that died (no inotify room) says nothing, and its
  # pid is the only sign; each tick is a 1 s read of its stderr.
  ( [ -z "${beside_fd:-}" ] || exec {beside_fd}>&-
    for ((tick = 0; tick < ticks; tick++)); do
      if IFS= read -r -t 1 -u "$fd" line; then [ "$line" != "Watches established." ] || exit 0; fi
      kill -0 "$w" 2>/dev/null || exit 1
    done
    exit 1 ) >/dev/null 2>&1 9>&- &
  rd=$!
  exec {fd}<&-
  # A trap that returns ends the wait too (rc above 128) and leaves the reader running; it exits only 0 or 1, so wait on.
  while wait "$rd"; rc=$?; [ "$rc" -gt 128 ]; do :; done
  [ "$rc" != 0 ] || return 0
  round_unwatch
  return 1
}

# round_unwatch -- stop round_wait's watch, if one runs.
round_unwatch() {
  [ -n "$w" ] || return 0
  kill "$w" 2>/dev/null; wait "$w" 2>/dev/null; w=''
}

# round_push <when> <slugs> <then> -- the one store_push of a round's worker starts on its side <when> of their
# launches, saying its seconds, and when it did not confirm, that origin may not hold them and <then>. Each sync
# waits up to WORKER_PULL_SECS on the lock, so a round with worker starts waits two at most, where one a start
# waited one a start.
round_push() {
  local t=$SECONDS
  if store_push; then say "start: store push for $2 $1: $(( SECONDS - t ))s"
  else say "start: store push for $2 $1 did not confirm (exit or timeout) in $(( SECONDS - t ))s, so origin may not hold them yet; $3"; fi
}

# round_pull <host> <slugs> <secs file> -- worker_pull for a round's starts on <host>, saying its seconds (the start step
# line of a round's start leaves its pull out) and leaving them in <secs file> for round_steps_say: a pull runs in a
# background subshell, which sets no variable of the round's.
round_pull() {
  local t=$SECONDS
  # shellcheck disable=SC2086 # the slugs split into words
  worker_pull "$1" $2
  say "start: store pull on $1 for${2}: $(( SECONDS - t ))s"
  printf '%s' "$(( SECONDS - t ))" > "$3"
}

# start_round_one <i> <rc> <cause> -- finish round item <i> of start_items, whose launch exited <rc> saying <cause>
# on stderr: publish it (start_item_done) and count it, or give its units and share back. rc 1 once
# DISPATCH_LAUNCH_FAIL_RUN launches have failed in a row.
start_round_one() {
  local i=$1 rc START_CAUSE=$3 PICKED=${r_it[$1]} PLACE_HOST=${r_host[$1]} PICK_NOTE=${r_note[$1]}
  start_item_done "$i" "$2"; rc=$?
  if [ "$rc" -ne 0 ]; then
    start_units "$PICKED" "$PLACE_HOST" 1; share_count "$PICKED" -1
    [ "$rc" -ne 4 ] || { taken=$((taken + 1)); return 0; }
    START_FAILED="${START_FAILED:+$START_FAILED }${r_slug[i]}"; fails=$((fails + 1))
    # Something started earlier in this process: the pass is WORKED, the failure said.
    [ "${STARTED:-0}" -eq 0 ] || settle WORKED "started ${STARTED} queue item(s), then one launch failed: $START_FAILED_WHY"
    [ "$fails" -lt "$fail_run" ]; return
  fi
  fails=0 STARTED=$(( ${STARTED:-0} + 1 )) n=$((n + 1))
  [ -z "${KICK_SERVING:-}" ] || serve_started+=" ${r_slug[i]}"   # round_wait's: the round it serves beside skips these
  if [ "${HUMAN_PASS:-0}" = 1 ]; then
    local plan; plan=$(jq -r '.plan // ""' <<<"$PICKED")
    [ -z "$plan" ] || PLANS_STARTED="${PLANS_STARTED:+$PLANS_STARTED$'\n'}$plan"
  fi
}

# launch_failed_only <STARTED before> <START_FAILED before> -- a start_items call that returned 0 did nothing
# but fail one or more launches: its caller goes on as if it had found nothing to start.
launch_failed_only() { [ "${STARTED:-0}" -eq "$1" ] && [ "${START_FAILED:-}" != "$2" ]; }

# start_failed_end <rc> -- the rc a pass or kick ends with: one that went on past failed launches
# (start_items) and started nothing publishes that FAILED again, unless it is still the outcome, and ends 1.
start_failed_end() {
  [ "$1" = 0 ] && [ -n "${START_FAILED:-}" ] && [ "${STARTED:-0}" = 0 ] || return "$1"
  [ "${SETTLED:-}" = FAILED ] || settle FAILED "$START_FAILED_WHY"
  return 1
}

# held_pass_why <units alone 0|1> <cluster> <load> <share> <slots> <causes> <list> -> pick_item's
# PICK_WHY for a pass that held every item: the counts are the items each kind held, <causes> one line
# per held item naming its cause. The lead names whichever of cluster and load held the most
# items (units, the share or a sprint's slots lead only alone), a tally of every cause follows when more
# than one cause held any, and <list> (the first items with their whys) closes it. On 2026-12-01 two
# NotReady k3s nodes held every home-config item (cluster work) from 15:00 to 16:46 while starved pools
# held the Unity ones, and the line named only the Unity items (ar-7272). Units alone are a full fleet
# (NOOP), and the share names the pass only when neither cluster nor load held the rest: a pass read
# "project share full" and settled NOOP while load held 22 other items (2026-11-21, ar-4450). A tie keeps
# the cluster. Items held only for the tools lease (pick_holds: the cluster login or a bot-read repo), for no checkout here (here_clone_why), for a harness login
# elsewhere (here_harness_why), for a full worktree slot pool here (slot_full) or for an OOM kill here (oom_here) lead with it, never with machine pace.
held_pass_why() {
  local lead='machine pace' tally lk='' projs
  # <causes> lines are "<kind>\t<cause>\t<project>": the tally groups by cause and names the projects
  # of a project-scoped one; the lead names the projects of its own kind, so no reader takes a
  # cluster for a full stop (ar-7280).
  tally=$(awk -F'\t' 'NF { if (!($2 in n)) o[++k] = $2; n[$2]++
      if ($3 != "" && $1 != "units" && $1 != "machine" && !(($2, $3) in seen)) { seen[$2, $3] = 1; if (++pc[$2] <= 3) pj[$2] = pj[$2] (pj[$2] == "" ? "" : "/") $3 } }
    END { if (k > 1) for (i = 1; i <= k; i++) print n[o[i]] "\t" o[i] (pc[o[i]] == 0 ? "" : " in " pj[o[i]] (pc[o[i]] > 3 ? "/" pc[o[i]] - 3 " more" : "")) }' <<<"$6" \
    | sort -s -t$'\t' -k1,1nr | awk -F'\t' '{ printf "%s%s on %s", (NR > 1 ? ", " : ""), $1, $2 }')
  if [ "$1" = 1 ]; then lead='run units'
  elif [ $(( $2 + $3 )) = 0 ]; then [[ $'\n'"$6" != *$'\n'checkout$'\t'* ]] || { lead='no checkout here' lk=checkout; }; [[ $'\n'"$6" != *$'\n'harness$'\t'* ]] || { lead='harness login elsewhere' lk=harness; }; [[ $'\n'"$6" != *$'\n'slot$'\t'* ]] || { lead='no free worktree slot' lk=slot; }; [[ $'\n'"$6" != *$'\n'overlap$'\t'* ]] || lead='live work overlaps'; [[ $'\n'"$6" != *$'\n'login$'\t'* ]] || lead='tools lease elsewhere'; [[ $'\n'"$6" != *$'\n'scope$'\t'* ]] || lead='workflow scope'; [[ $'\n'"$6" != *$'\n'oom$'\t'* ]] || lead='oom-killed here'; [ "$5" = 0 ] || { lead='sprint slots full' lk=sprint; }; [ "$4" = 0 ] || { lead='project share full' lk=share; }
  elif [ "$2" -ge "$3" ]; then lead=cluster lk=cluster
  fi
  if [ -n "$lk" ]; then
    projs=$(awk -F'\t' -v k="$lk" '$1 == k && $3 != "" && !($3 in s) { s[$3] = 1; if (++c <= 3) printf "%s%s", (c > 1 ? ", " : ""), $3 } END { if (c > 3) printf ", %d more", c - 3 }' <<<"$6")
    [ -z "$projs" ] || lead="$lead for $projs"
  fi
  echo "$lead: ${tally:+$tally; }$7"
}

# held_waits <waits> <causes> -> the tail of a held pass's reason. "every queue item waits" reads as a full
# stop when a project-scoped hold (cluster, share, sprint, checkout, harness, slot) or an item's OOM-kill hold (oom) is in the mix, so it says what waits on units or pace instead
# (ar-7280). Any other <waits> (a floor pass's own) stands.
held_waits() {
  local n
  if [ "$1" != "every queue item waits" ] || ! awk -F'\t' '$1 ~ /^(cluster|share|sprint|checkout|harness|slot|oom)$/ { f = 1 } END { exit !f }' <<<"$2"; then
    echo "$1"; return
  fi
  n=$(awk -F'\t' '$1 == "units" || $1 == "machine" { c++ } END { print c + 0 }' <<<"$2")
  if [ "$n" = 0 ]; then echo "no item waits on run units or machine pace"
  elif [ "$n" = 1 ]; then echo "1 other item waits on run units or machine pace"
  else echo "$n other items wait on run units or machine pace"; fi
}

# overlap_why <item json> -> why the item waits on live work its row overlaps (`overlaps: <slug>`, agent-queue
# add_overlap, ar-7421): that item is running or in review. Nothing for none, for an urgent, red or interrupt
# item, or once that item is queued again or closed in any way. Read each pass and never stored as a hold, so
# a cancelled or failed item frees this one on the next pass instead of taking it down, as an after: would (dead_root).
overlap_why() {
  local o st
  [[ "$1" == *'"overlaps":"'?* ]] || return 0
  o=$(jq -r 'select(.priority != "urgent" and ((" \(.tags // "") ") | test(" #?(red|interrupt) ") | not)) | .overlaps // empty' <<<"$1")
  [ -n "$o" ] || return 0
  st=$(agent-queue show "$o" --json 2>/dev/null | jq -r '.state // empty')
  case "$st" in running | review) echo "its row overlaps $o's, which is $st (agent-queue set $(jq -r .slug <<<"$1") overlaps= clears it)" ;; esac
}

# pick_holds <item json> -- pick_item's holds on an item with a place, read in turn until one holds: the tools
# lease for a needs:cluster item, or one in a repo the forge bot only reads, or the fleet lease for a needs:lease one, placed where it is not (lease_why, its place in pick_item's host), the cluster
# for cluster work, then live work its row overlaps (overlap_why), then, for a start here, a checkout of its repo here (here_clone_why)
# and its harness's login here (here_harness_why), and a free worktree slot of its repo here (slot_full). It sets pick_item's why, cause
# and kind and counts the hold in chit (bash scope is dynamic), and reads the cluster once a pick (cread).
pick_holds() {
  why=$(lease_why "$1" "$host")
  [ -z "$why" ] || { kind=login; if dispatch_lease_item "$1"; then cause='fleet lease'; elif cluster_login_item "$1"; then cause='cluster login'; else cause='bot grant'; fi; return; }
  why=$(workflow_scope_why "$1" "$host")
  [ -z "$why" ] || { cause='workflow scope' kind=scope; return; }
  # Cluster work waits while the cluster (`fleet-shepherd infra`) is red or unreadable; nothing else does.
  if cluster_item "$1"; then
    [ "$cread" = 1 ] || { cwords=$(cluster_words); cread=1; }
    [ -z "$cwords" ] || { why="$cwords, and this is cluster work (DISPATCH_CLUSTER_PROJECTS)"; chit=$(( chit + 1 )) cause=$cwords kind=cluster; return; }
  fi
  why=$(overlap_why "$1")
  [ -z "$why" ] || { cause='live work overlaps' kind=overlap; return; }
  [ -z "$host" ] || return 0
  why=$(here_clone_why "$1")
  # A stacked item is never placed (host_agent), so no worker could take it.
  [ -z "$why" ] || { jq -e '(.stacked_on // "") != ""' <<<"$1" >/dev/null || why+=", and no fleet worker with one takes it now"; cause='no checkout here' kind=checkout; return; }
  why=$(here_harness_why "$1")
  [ -z "$why" ] || { why+=", and no fleet worker that runs it takes it now"; cause='harness login elsewhere' kind=harness; return; }
  slot_full || return 0
  local dir repo; dir=$(project_repo_path "$(jq -r .project <<<"$1")")
  slot_full '' "$dir" || return 0
  repo=${dir##*/}; repo=${repo#.}
  why="no free $repo worktree slot here: a start this pass found every one taken" cause='no free worktree slot' kind=slot
}

# units_why <item json> <units> <free> -> why run units hold the item, when they do: it needs more than <free>,
# or more than this machine's memory holds (holder_takes). Fails when they do not hold it.
units_why() {
  if [ "$2" -gt "$3" ]; then
    printf '%s needs %s run units, %s free' "$([ "$2" -gt 1 ] && echo heavy || echo light)" "$2" "$3"
    ! lease_item "$1" || printf ', and %s' "$(lease_why "$1" -)"
  elif ! holder_takes "$1" "$2"; then
    printf "this machine's memory has room for %s more session(s), and no fleet worker takes it (fleet-dispatch headroom says why)" \
      "$(( HOLDER_FREE > 0 ? HOLDER_FREE : 0 ))"
  else return 1; fi
}

# pick_item <item json lines> -- PICKED is the first item that has a place and nothing
# holds, except that the first urgent item or fresh ask (runs_now) waiting only on run units (PICK_RESERVED, which
# preempt_pick may make room for) keeps the free ones: a later item that would use them waits too. Rc 1 with the reason in PICK_WHY when every one is held.
# PICK_NOTE names the items ahead of PICKED that the project share cap held (share_why), so the start's
# activity.log line shows the hold firing, or that the cap let PICKED go (its share_door reads let-go). The cap never lets go onto
# this machine's units while an item it does not hold waits on them (uheld).
# The place is the roomiest worker other than the workstation that takes the item (place_ahead), whatever
# this machine's own room. The workstation runs the human's sessions and the work only it can do, so it goes last:
# - Holding the lease, it starts an item here only when no worker can (every one full, held or unplaced) or the
#   item stays here (a red, a stacked item, a codex resume, needs:cluster while it holds the tools lease; host_agent:
#   a red needs:cluster item goes to another tools lease holder).
#   Without the item's checkout here it holds the item instead (pick_holds, here_clone_why).
# - With another peer holding the lease, it is that peer's worker, named only by `place_host last`: after the other
#   workers and the holder's own room, or ahead of the holder for an item the holder cannot run (here_runs: no
#   checkout or cluster login there). ar-7609.
# A start here needs the item to fit in UNITS_FREE and this machine's memory room, HOLDER_FREE (holder_takes, which a
# floor's own UNITS_FREE does not lift) and, when there are fleet workers to go to, this machine's own
# pace open (machine_why). The worker's place is in PLACE_HOST. A canary item goes to a worker whose fleet_first
# names its class ahead of any other worker (place_host first).
# An item whose run was OOM-killed on a host (`oom:`) is never placed there: not on that worker (place_host), and not
# here when this machine is it (oom_here); with no other worker taking it, it waits on gate oom (ar-9741).
# PICK_FULL is 1 when units alone held them all. On the trainee floor the items are only the floor's, so
# PICK_WHY says the floor's item waits, not every queue item.
pick_item() {
  local items="$1" it why need free host mwhy='' mread=0 uwait=0 held=() waits="every queue item waits" reserved='' kept=''
  local HOST_AGENT_IT='' HOST_AGENT_IS='' ACCT_ROWS='' ACCT_DIR='' ACCT_WHY='' ACCT_PAST_PACE=0 ACCT_RC=0 shold=0 sfirst='' shost='' swhy='' cwhy mhit=0 uheld='' uneed=0 chit=0 cread=0 cwords='' sfull slhit=0 cause kind causes=''
  share_state; sprint_rows_ready; sfull=$(sprint_slots_full); [ ${#HOST_PROBE[@]} -eq 0 ] || acct_room || ACCT_RC=$?   # in this shell: one share count and the sprints a process, their live slots and, with fleet workers, the account room each item's route reads (host_agent) a pick
  if [ "${TRAINEE_PASS:-0}${BATCH_PASS:-0}" != 00 ]; then waits="the trainee floor's item waits"; fi
  PICKED='' PICK_WHY='' PICK_FULL=1 PLACE_HOST='' PICK_RESERVED='' PICK_NOTE=''
  free=${UNITS_FREE:-$TARGET}
  while IFS= read -r it; do
    [ -n "$it" ] || continue
    need=$(weight_units "$(jq -r '.weight // "light"' <<<"$it")")
    host='' why='' uwait=0 cause='run units' kind=units HOST_AGENT_IT=''
    [ ${#HOST_PROBE[@]} -eq 0 ] || { HOST_AGENT_IS=$(host_agent "$it"); HOST_AGENT_IT=$it; }   # read once: with fleet workers place_ahead, place_host last and pick_holds each ask it
    # With no fleet worker the gate read this machine's pace, except the trainee floor's (TRAINEE_GATE), so a trainee start reads it here either way.
    if host=$(place_ahead "$it"); then :
    elif ! oom_here "$it" && [ "$need" -le "$free" ] && holder_takes "$it" "$need" && { { [ ${#HOST_PROBE[@]} -eq 0 ] && [ "${TRAINEE_PASS:-0}" = 0 ]; } || { [ "$mread" = 1 ] || { mwhy=$(machine_why); mread=1; }; [ -z "$mwhy" ]; }; }; then
      host=''   # no worker but the workstation takes it, or each is full or held: it starts here
    elif host=$(place_host "$it" last) || oom_here "$it"; then [ -n "$host" ] || why="its run was OOM-killed on $FLEET_HOST, and no other fleet worker takes it (agent-queue set $(jq -r .slug <<<"$it") oom= clears it)" cause='oom-killed here' kind=oom   # the workstation, a worker while another peer holds the lease, goes last; with none, an item OOM-killed here waits
    elif why=$(units_why "$it" "$need" "$free"); then uwait=$(( need > free ? 1 : 2 ))   # 2: this machine's memory, which no unit kept or reserved for it frees
    elif cwhy=$(lease_why "$it" -) && [ -n "$cwhy" ]; then why="$mwhy, and $cwhy"; mhit=$(( mhit + 1 )) cause='machine pace' kind=machine
    else why="$mwhy, and no fleet worker takes it"; mhit=$(( mhit + 1 )) cause='machine pace' kind=machine
    fi
    [ -n "$why" ] || pick_holds "$it"
    if [ -z "$why" ]; then why=$(sprint_slots_why "$it" "$sfull"); [ -z "$why" ] || slhit=$(( slhit + 1 )) cause='sprint slots' kind=sprint; fi
    if [ -z "$why" ]; then
      why=$(share_why "$it")
      [ -z "$why" ] || { shold=$(( shold + 1 )) cause='project share' kind=share; [ -n "$sfirst" ] || { sfirst=$it shost=$host swhy=$why; }; }
    fi
    # The first urgent item or fresh ask (runs_now) that waits only on units, and could fit them all,
    # keeps the free ones: a later item that would use them waits too, or a stream of light items starves a heavy one.
    if [ -n "$reserved" ] && [ -z "$why" ] && [ -z "$host" ] && ! runs_now "$it"; then
      why="the $free free run units wait for $(runs_now_label "$PICK_RESERVED") $reserved"
    elif [ -n "$kept" ] && [ -z "$why" ] && [ -z "$host" ] && ! runs_now "$it" && ! short_item "$it"; then
      why="the $free free run units wait for $kept, its class under min_live"
    elif [ -z "$reserved" ] && [ "$uwait" = 1 ] && [ "$need" -le "$TARGET" ] && runs_now "$it"; then
      reserved=$(jq -r .slug <<<"$it") PICK_RESERVED=$it
    elif [ -z "$kept" ] && [ "$uwait" = 1 ] && [ "$need" -le "$TARGET" ] && short_item "$it" && [ -z "$(share_why "$it")" ]; then
      kept=$(jq -r .slug <<<"$it")
    fi
    # The first item the share does not hold that waits only on run units it could fit: the share's
    # let-go leaves those units to it. Without this a light capped item took the one free unit each pass
    # while heavy Unity items waited for two: 86 of 124 fleet Claude starts in 24h to 2026-11-23 went
    # out on the let-go, all 77 local ones with other projects' heavy items queued (ar-4499).
    if [ "${SHARE_LET_GO:-0}" = 1 ] && [ -z "$uheld" ] && [ "$uwait" = 1 ] && [ "$need" -le "$TARGET" ] && [ -z "$(share_why "$it")" ]; then
      uheld=$(jq -r .slug <<<"$it") uneed=$need
    fi
    if [ -z "$why" ]; then
      PICKED=$it PLACE_HOST=$host
      [ "$shold" = 0 ] || PICK_NOTE="; passed $shold item$([ "$shold" = 1 ] || echo s) held by $swhy"
      return 0
    fi
    [ "$DRY" = 0 ] || say "queue item $(jq -r .slug <<<"$it") waits: $why"
    held+=("$(jq -r .slug <<<"$it") ($why)"); item_skip "$it" "$kind" '' "$([ "$uwait" = 2 ] && echo "memory on ${FLEET_HOST:-this machine}" || echo "$cause")"   # the held record's cause (pass_held): units held by this machine's memory name the machine
    causes+="$kind"$'\t'"${cause//[$'\t\n']/ }"$'\t'"$(jq -r '.project // ""' <<<"$it")"$'\n'; [ "$cause" = 'run units' ] || PICK_FULL=0   # units alone held them all, or not
  done <<<"$items"
  # The project share cap lets go when nothing else can start: the first item it held takes the place
  # it had, unless the free units wait for a reserved item or one the share does not hold (uheld); a
  # fleet worker's place it takes either way. Only the start after the fill (SHARE_LET_GO) lets go:
  # the queue pass first tops the board up with other projects' rows, and a floor's list is filtered, so a hold there is no proof.
  if [ -n "$sfirst" ] && [ "${SHARE_LET_GO:-0}" = 1 ]; then
    if [ -z "$reserved$uheld" ] || [ -n "$shost" ]; then
      PICKED=$sfirst PLACE_HOST=$shost PICK_NOTE="; the project share cap let it go, as nothing else could start ($swhy)"
      return 0
    fi
    # A wait for units is a full fleet (NOOP), as when units alone hold every item; with the cluster or
    # load holding another item held_pass_why names that instead (ar-4450, ar-7272).
    if [ -n "$uheld" ] && [ $(( chit + mhit )) = 0 ]; then
      PICK_FULL=1 PICK_WHY="run units: $uheld needs $uneed, $free free, so the project share cap does not let $(jq -r .slug <<<"$sfirst") go to them; $(printf '%s, ' "${held[@]:0:3}")${held[3]:+$(( ${#held[@]} - 3 )) more, }$waits"
      return 1
    fi
  fi
  PICK_WHY=$(held_pass_why "$PICK_FULL" "$chit" "$mhit" "$shold" "$slhit" "$causes" \
    "$(printf '%s, ' "${held[@]:0:3}")${held[3]:+$(( ${#held[@]} - 3 )) more, }$(held_waits "$waits" "$causes")")
  return 1
}

# preempt_victims <units> -> "<slug> <server> <session>" for each runner session (`by` dispatch, a
# Claude on this machine, neither urgent nor a fresh ask): those whose weight alone covers <units> run units first, then
# the rest (a heavy urgent item among light sessions takes one a pass, the reserve keeping what each
# frees); within each, lowest priority first, then the newest start. A hand or restored session is
# never one, nor another fleet worker's (park is local; one here under its own name is local), nor another harness's (park exits a Claude), nor
# one preempted in the last DISPATCH_PREEMPT_REST minutes (preempted_lately, in preempt_for).
preempt_victims() {
  # bounded: an epoch second or a count; a numeric setting
  agent-queue list --json --state active 2>/dev/null | jq -sr --slurpfile u <(printf '%s\n' "$1") --arg me "${FLEET_HOST:-}" \
    --argjson now "$(date +%s)" --argjson h "$DISPATCH_ASK_FRESH_H" "$ASK_JQ"'
    map(select(.state != "queued" and .by == "dispatch" and ((.host // "") | . == "" or . == $me)
        and (.agent // "claude") == "claude" and (runs_now($now; $h) | not)
        and ((.session // "") | index(":")) != null))
    | sort_by([(if (.weight // "light") == "heavy" then 2 else 1 end) >= $u[0],
               ({"high": 1, "normal": 2, "low": 3}[.priority // "high"] // 1), (.started // "")]) | reverse
    | .[] | (.session | index(":")) as $i | "\(.slug) \(.session[:$i]) \(.session[$i + 1:]) \(.sessions // "")"' 2>/dev/null
  return 0
}

# preempted_lately <slug> -- preempt_for parked <slug> in the last DISPATCH_PREEMPT_REST minutes: the
# mtime of its $DIR/preempted/<slug> marker, written at the park. The run log's wording or a rotate of
# it cannot reset the rest window (ar-3470); reap prunes a marker past the window.
preempted_lately() {
  [ "${DISPATCH_PREEMPT_REST:-0}" -gt 0 ] 2>/dev/null && [ -f "$DIR/preempted/$1" ] || return 1
  [ -n "$(find "$DIR/preempted/$1" -mmin -"$DISPATCH_PREEMPT_REST" 2>/dev/null)" ]
}

# preempt_for <item json> -- park one runner session (preempt_victims) so the urgent item or fresh ask fits
# this machine's run units (UNITS_FREE). claude-acct park refuses a session mid-turn, so a busy one
# waits for the next pass and the next one in line is tried now; it never kills a turn. One park a
# pass (PREEMPTED). A dry run names the victim it would park and parks nothing. Rc 0 once one is parked.
preempt_for() {
  [ "$DISPATCH_PREEMPT" = 1 ] && [ "${PREEMPTED:-0}" = 0 ] || return 1
  local slug need free v server sess out tried=0 kind
  slug=$(jq -r .slug <<<"$1") kind=$(runs_now_label "$1")
  need=$(weight_units "$(jq -r '.weight // "light"' <<<"$1")")
  free=${UNITS_FREE:-0}; [ "$free" -ge 0 ] || free=0
  [ "$need" -gt "$free" ] || return 1
  while read -r v server sess sids; do
    [ -n "$sess" ] || continue
    ! parked "$sess" "$sids" && session_live "$sess" "$server" || continue
    if preempted_lately "$v"; then say "preempt spares $v: preempted under ${DISPATCH_PREEMPT_REST}m ago"; continue; fi
    tried=1
    if [ "$DRY" = 1 ]; then say "would preempt $v ($server/$sess) for $kind $slug"; return 1; fi
    if out=$(claude-acct park "$server/$sess" --why preempt --for "$slug" 2>&1); then
      PREEMPTED=1
      { mkdir -p "$DIR/preempted" && : > "$DIR/preempted/$v"; } 2>/dev/null \
        || logline "preempt marker for $v not written: $v gets no ${DISPATCH_PREEMPT_REST}m rest"
      say "preempted $v ($server/$sess) for $kind $slug"
      logline "preempted $v ($server/$sess) for $kind $slug"
      return 0
    fi
    out=$(tail -n 1 <<<"$out" | sed 's/^claude-acct: park [^ ]*: //')
    say "preempt waits: $v: $out"
    logline "preempt waits: $v: $out"
  done < <(preempt_victims $(( need - free )))
  [ "$DRY" = 1 ] || [ "$tried" = 1 ] || say "preempt: no runner session to park for $kind $slug"
  return 1
}

# preempt_pick -- pick_item left the first urgent item or fresh ask waiting only on run units (PICK_RESERVED):
# park a victim for it (preempt_for), re-read the units, and pick that item alone, so the units the
# park freed go to it and to no item ahead of it. Rc 1, with pick_item's PICK_WHY kept, when nothing parks.
preempt_pick() {
  # Past a full Claude target (OTHER_PASS) claude is refused, so a park would free units no start can use.
  # A park frees units here, so while this machine's own pace holds (the gate let the pass on for an
  # open worker) it would interrupt a session for a start that cannot run here.
  [ "${OTHER_PASS:-0}" = 0 ] && [ -n "${PICK_RESERVED:-}" ] && [ -z "$(machine_why)" ] && preempt_for "$PICK_RESERVED" || return 1
  PREEMPT_PARKED=1
  own_room "$(live_units)"
  pick_item "$PICK_RESERVED"
}

# preempt_items -> with preempt on, the runnable urgent items and fresh asks (runs_now) the pace target's run units
# can fit, in queue order: what a pass at full run units goes on to pick (preempt_pick) instead of
# stopping there.
preempt_items() {
  [ "$DISPATCH_PREEMPT" = 1 ] || return 0
  # bounded: max, now and h are each one integer
  next_items --points | jq -c --argjson max "$TARGET" \
    --argjson now "$(date +%s)" --argjson h "$DISPATCH_ASK_FRESH_H" "$ASK_JQ"'
    select(runs_now($now; $h) and (if (.weight // "light") == "heavy" then 2 else 1 end) <= $max)' 2>/dev/null
  return 0
}

# parked_by <why> -> "<parked epoch>\t<ledger path>" for each park ledger of that owner, oldest park first.
parked_by() {
  local f
  for f in "$PARKED_DIR"/*; do
    [ -f "$f" ] && [ "$(sed -n '/^why=/{s///p;q;}' "$f")" = "$1" ] || continue
    printf '%s\t%s\n' "$(sed -n '/^parked=/{s///p;q;}' "$f")" "$f"
  done | sort -n
}

# unpark_preempted -- resume the sessions preempt_for parked (ledger why=preempt), oldest park first,
# while their run units fit beside the ones the first urgent item or fresh ask that waits to preempt
# (preempt_items) needs. An ask the gate (account room, github) or this machine's own
# pace (machine_why) holds keeps none, since the pass would not start it or preempt for it (cmd_run,
# preempt_pick): any runnable ask used to hold every victim, up to DISPATCH_ASK_FRESH_H (ar-3467). A
# budget (why=budget), agent (why=park) or human (why=human) park is never this pass's to resume, and a PR
# wait (why=pr) is unpark_pr_waits'. It runs before a pass picks, so a victim gets
# its units back ahead of any new start; a dispatch hold holds it too.
unpark_preempted() {
  [ "$DISPATCH_PREEMPT" = 1 ] || return 0
  local ledgers f free key sess server w units out items urgent keep=0 held first UNITS_FREE HOLDER_FREE
  ledgers=$(parked_by preempt)
  [ -n "$ledgers" ] || return 0
  ! stage_held dispatch >/dev/null || return 0
  urgent=$(preempt_items) || return 0
  if [ -n "$urgent" ]; then
    first=$(head -n 1 <<<"$urgent")
    # Hosts are probed later (pass_room), so gate cannot drop this machine's pace for an open worker;
    # machine_why is read as preempt_pick reads it. An unreadable source is no hold here: a failed read
    # keeps the units, as a gate keeps a start.
    held=$(gate); [ -n "$held" ] || held=$(machine_why)
    case $held in *unreadable*) held='' ;; esac
    if [ -z "$held" ]; then keep=$(weight_units "$(jq -r '.weight // "light"' <<<"$first")")
    else
      held="unpark keeps no run units for $(runs_now_label "$first") $(jq -r .slug <<<"$first"): $held"
      say "$held"
    fi
  fi
  own_room "$(live_units)"; free=$(( UNITS_FREE - keep ))
  items=$(item_sessions)
  while IFS=$'\t' read -r _ f; do
    key=${f##*/}
    sess=$(sed -n '/^session=/{s///p;q;}' "$f"); server=$(sed -n '/^server=/{s///p;q;}' "$f")
    w=$(awk -F'\x1f' -v v="$server" -v s="$sess" '$2 == v && $3 == s { print $8; exit }' <<<"$items")
    units=$(weight_units "${w:-light}")
    [ "$units" -le "$free" ] || break
    if [ "$DRY" = 1 ]; then say "would unpark $key"; free=$(( free - units )); continue; fi
    # A bulk wake: each takes one from the shared budget (wake-pace.sh), the rest wait for a later pass.
    wake_take preempt "$key" || { say "unpark $key waits for the wake budget"; break; }
    if out=$(claude-acct unpark "$key" 2>&1); then
      say "unparked $key"
    else
      out=$(tail -n 1 <<<"$out"); say "unpark $key failed: $out"; continue
    fi
    free=$(( free - units ))
  done <<<"$ledgers"
  return 0
}

# start_run <cmd_start args> -- cmd_start with its stderr kept: replayed when it returns (not live: a start is seconds), and its last three lines (the wrapper's and what a child printed before it) in START_CAUSE, so a pass that could not start an item names the cause in its FAILED reason (activity.log, the outcome) and not only in a journal line a silent return never wrote (ar-3995). Empty when it said nothing.
start_run() {
  local errf rc
  START_CAUSE=''
  errf=$(scratch_mktemp) || { START_CAUSE="no temp file for cmd_start's stderr"; say "start: $START_CAUSE"; return 1; }
  cmd_start "$@" 2>"$errf"; rc=$?
  cat "$errf" >&2
  START_CAUSE=$(grep -v '^[[:space:]]*$' "$errf" | tail -n 3 | sed 's/^fleet-dispatch: //' | paste -sd'|' | sed 's/|/ | /g' | cut -c1-400)
  rm -f "$errf"
  return "$rc"
}

# start_item_prep <item json> <i> -- past the gates: route it (route) and say where it starts, into slot <i> of
# start_items' round arrays (r_slug, r_harness, r_floor, r_verdict, r_acct, r_model, r_door) for start_item_launch
# and start_item_done. The quick part of a start, run one item at a time; the launch runs beside the round's others.
# rc 0 when it is ready to launch (a dry run says what it would start and is ready too). rc 3 when usage cannot
# be read, which ends the pass: the next item could not be routed either. rc 5 when no candidate it may run on
# has room (an Opus item while only lazer-reserve has room, a pinned harness whose source is spent), its
# project is hidden here, or its core project parks its row (core-only): the pass goes on to the next item, which may.
start_item_prep() {
  local it="$1" i="$2" slug verdict='' cached floor='' harness=claude rrc=0
  local ACCT_ROWS='' ACCT_DIR='' ACCT_WHY ACCT_PAST_PACE ACCT_RC=0 SHORT_PASS=${SHORT_PASS:-0}
  slug=$(jq -r .slug <<<"$it")
  r_slug[i]=$slug r_harness[i]='' r_floor[i]='' r_verdict[i]='' r_acct[i]='' r_model[i]='' r_door[i]=''
  # A client's work project is hidden here (project_visible); agent-queue add refuses one, and this
  # catches an item queued before that guard or written by hand (ar-6083).
  local project; project=$(jq -r '.project // ""' <<<"$it")
  [ -z "$project" ] || project=$(project_lookup "$project") || project=$(jq -r '.project' <<<"$it")
  if [ -n "$project" ] && ! project_visible "$project"; then
    say "queue item $slug is in $project, a client's work project hidden on this machine: never started here"; item_skip "$it" hidden "$slug"; return 5   # the slug, not the headline: a client's words stay off this chain log
  fi
  # A core project (#dispatch/core) starts its core rows alone, and an item queued before its row was parked, or a land
  # item sharing a parked row, waits here as promote would refuse the row (core_gate; dodginballs feat items started
  # 2026-12-09, ar-8752). The row's own project is the one read, as BOARD_ROW_JQ reads it. An item with no board row was
  # queued by hand or by a session, and no row verdict reads it.
  local row core; row=$(jq -r '.row // ""' <<<"$it")
  if [ -n "$row" ]; then
    core=$(core_gate "${row%%:*}" "${row#*:}" "$(jq -r '.task // "" | split("\n")[0]' <<<"$it")") || core='core-only: notes board --json failed, so the core-only check has no board'
    [ -z "$core" ] || { say "queue item $slug waits: $core"; item_skip "$it" core-only; return 5; }
  fi
  if [ "$DRY" = 1 ]; then say "would start queue item $slug: $(jq -r '"\(.project) \(.mode) \(.priority)"' <<<"$it")"; return 0; fi
  ! short_item "$it" || SHORT_PASS=1
  # Read again here, as launch does: in a round it is the pick's own read (PICK_ACCT_ROWS, start_round_pick), seconds
  # old, never an earlier pick's. ACCT_WHY names the closest account and why its verdict refuses, as in gate. ACCT_ROWS
  # is local, so a later gate reads afresh after this start.
  acct_room || ACCT_RC=$?
  # A trainee floor start spends no account: an account it cannot read holds it only when claude-acct
  # gave no answer at all, as then no source's room can be read either.
  if [ "$ACCT_RC" = 2 ] && { [ "${TRAINEE_PASS:-0}" = 0 ] || [ -z "$ACCT_ROWS" ]; }; then
    settle BLOCKED "queue item $slug waits: account usage unreadable ($ACCT_WHY)"; item_skip "$it" usage; return 3
  fi
  # Today's verdict for an item no source could take skips it without asking model-lane again; a
  # start always classifies afresh, and cmd_start logs that verdict, so model-lane is asked once.
  # route's rc 2, claude its one candidate, is kept on the cached verdict as claude_only (claude_only_skip).
  cached=$(lane_cached "$slug")
  [ -z "$cached" ] || route "$it" "$cached" || rrc=$?
  if [ "$rrc" != 0 ]; then
    # The trainee floor's route reads only the floor's harness (claude_only_cands), so it leaves the flag as it is.
    [ "${TRAINEE_PASS:-0}" = 1 ] || [ "$(jq -r '.claude_only // false' <<<"$cached")" = "$([ "$rrc" = 2 ] && echo true || echo false)" ] || lane_cache "$slug" "$cached" "$(( rrc == 2 ))"   # mechanism: the trainee floor's own mark
  else
    item_pinned "$it" || cloud_routed "$slug" || verdict=$(lane_pick "$slug" claude)
    # A broken router is not a fact about the item: the next pass asks again.
    route "$it" "$verdict" || rrc=$?
    [ "$rrc" = 0 ] || [ -z "$verdict" ] || lane_cache "$slug" "$verdict" "$(( rrc == 2 ))"
  fi
  if [ -z "$ROUTE_HARNESS" ]; then
    say "queue item $slug has no source with room it may run on: $ROUTE_WHY"
    NO_ROUTE+=("$slug ($ROUTE_WHY)"); [ "$ACCT_RC" = 0 ] || NO_ROOM=$ACCT_WHY
    item_skip "$it" "$([ "$ACCT_RC" = 0 ] && echo no-route || echo room)"; return 5
  fi
  harness=$ROUTE_HARNESS
  share_state; r_door[i]=$(share_door_of "$it")
  prep_floor "$it"
  r_harness[i]=$harness r_floor[i]=$floor r_verdict[i]=$verdict r_acct[i]=$ACCT_DIR r_model[i]=${ROUTE_MODEL:-}
}

# prep_floor <item json> -- start_item_prep's words for the floor or route its start goes through, into its floor
# (it reads that function's harness, verdict and ACCT_* locals).
prep_floor() {
  local it="$1"
  if [ "$harness" = claude ]; then
    if [ "${BATCH_PASS:-0}" = 1 ]; then
      floor=" on the trainee floor: a batch review of the waiting trainee diffs"
      [ -z "$(jq -r '.pr_owner // ""' <<<"$it")" ] || floor=" on the trainee floor: the $(jq -r .pr_owner <<<"$it") session of a trainee's PR"
    elif human_floor_open; then
      floor=" on the human floor, past the weekly pace: $([ "$(runs_now_label "$it")" = urgent ] && echo "urgent from the human" || echo "the human's ask")"
      [ -z "$(jq -r '.plan // ""' <<<"$it")" ] || floor=" on the human floor, past the weekly pace: a ready phase of a plan the human approved"
    elif short_floor_open && [ "$ACCT_PAST_PACE" = 1 ]; then
      floor=" on the class floor, past the weekly pace: its class is under its classes.json min_live"
    fi
  else
    if item_pinned "$it"; then floor=" on $harness ($ROUTE_MODEL), the harness it is pinned to"
    elif [ -n "$(harness_sandbox "$harness")" ] && direct_why "$it" "$harness" "$ROUTE_MODEL" "$verdict" >/dev/null; then floor=" on $harness ($ROUTE_MODEL), a direct run (model-lane promoted it for the class) it lands on CI with no review"
    elif [ -n "$(harness_sandbox "$harness")" ]; then floor=" on $harness ($ROUTE_MODEL), a trainee run (lanes.yaml trainee:) a batch review lands or sends back"
    else floor=" on $harness ($ROUTE_MODEL), routed by model-lane"; fi
    [ "$ACCT_RC" = 0 ] || floor="$floor while $ACCT_WHY"
    if [ "${TRAINEE_PASS:-0}" = 1 ]; then floor="$floor, on the trainee floor (lanes.yaml trainee:, a free slot)"; fi
    if [ "${BATCH_PASS:-0}" = 1 ]; then floor="$floor, on the trainee floor: a batch review of the waiting trainee diffs"; fi
  fi
}

# start_item_launch <i> <dir> -- launch round item <i> (start_items' r_* arrays) through start_run, run in a
# background subshell beside the round's other launches: its stdout, stderr and START_CAUSE go to <dir>/<i>.out,
# .err and .cause for start_items to replay in pick order; its exit is start_run's. A dry run launches nothing.
# START_PULL leaves the worker's store pull to start_round_run, once a worker for the round.
start_item_launch() {
  # shellcheck disable=SC2034 # start_fresh reads it
  local i=$1 d=$2 rc=0 START_PULL=round t=$SECONDS
  {
    if [ "$DRY" = 1 ]; then :
    elif [ "${r_harness[i]}" = claude ]; then
      START_ORIGIN=run START_SHARE_DOOR=${r_door[i]} START_VERDICT=${r_verdict[i]} RUN_ACCOUNT=${r_acct[i]} start_run --item "${r_slug[i]}" ${r_host[i]:+--host "${r_host[i]}"}
    else
      START_ORIGIN=run START_SHARE_DOOR=${r_door[i]} START_VERDICT=${r_verdict[i]} start_run --item "${r_slug[i]}" --harness "${r_harness[i]}" --model "${r_model[i]}" ${r_host[i]:+--host "${r_host[i]}"}
    fi
    rc=$?
    printf '%s' "${START_CAUSE:-}" >"$d/$i.cause"
  } >"$d/$i.out" 2>"$d/$i.err"
  printf '%s' "$(( SECONDS - t ))" >"$d/$i.secs"   # round_steps_say's slowest launch
  return "$rc"
}

# start_item_done <i> <rc> -- publish what round item <i>'s launch did (start_round_one sets PICKED, PLACE_HOST
# and PICK_NOTE to its own, and START_CAUSE to its launch's). rc 0 when it started (a dry run's would-start too). rc 4 when another start
# (a hand start, say) took the item first, a run of its own went live after the pick (cmd_start's rc 6), or a hold of
# its own went pending after the pick (rc 7), or wt new found no free worktree slot of its repo where it starts (rc 8): that
# is not a failed launch, and the pass goes on. rc 1 when the launch failed.
start_item_done() {
  local i=$1 rc=$2 slug=${r_slug[$1]} harness=${r_harness[$1]} floor=${r_floor[$1]}
  [ "$DRY" = 0 ] || return 0
  if [ "$rc" -eq 0 ]; then
    # The route is recorded beside the `agent:` cmd_start set, so a requeued item routes again.
    [ "$harness" = claude ] || item_pinned "$PICKED" || agent-queue set "$slug" "routed=$harness" >/dev/null ||
      say "could not record routed=$harness on queue item $slug"
    # A floor start: the claude chain above reached a floor branch (floor is set only there), or a trainee floor pass.
    PASS_STARTED=1 PASS_FLOOR=0
    { [ "$harness" = claude ] && [ -n "$floor" ]; } || [ "${TRAINEE_PASS:-0}" = 1 ] || [ "${BATCH_PASS:-0}" = 1 ] && PASS_FLOOR=1
    settle WORKED "started queue item $slug${PLACE_HOST:+ on $PLACE_HOST}$floor${PICK_NOTE:-}"
  elif [ "$(item_state "$slug")" != queued ]; then
    say "queue item $slug was started by another start"; return 4
  elif [ "$rc" -eq 6 ]; then
    # cmd_start refused it: a run of its own went live after the pick (item_live_why; runnable leaves out one live
    # before it). Another session holds it, as another start would: no launch failed.
    item_skip "$PICKED" live "$slug"; return 4
  elif [ "$rc" -eq 7 ]; then
    # cmd_start refused it: its hold:<resource> went pending after the pick (runnable leaves out one held before it).
    # A planned wait, not a failed launch: FAILED here paged fleet-liveness on hold:ar-8003-landings (ar-8741).
    late_held=$((late_held + 1)); say "queue item $slug waits on its hold, set after the pick; it stays queued until that clears"; return 4
  elif [ "$rc" -eq 8 ]; then
    # cmd_start found every worktree slot of its repo taken where it starts (start_fresh, wt new's EX_TEMPFAIL): a wait for a
    # slot to free, not a failed launch. Counted as failures, 331 such starts 2026-12-11..13 ended rounds at fail_run (ar-9531).
    # The rest of the pass starts no more of that repo there (slot_full: place_host, pick_holds, round_slot_hold).
    slot_full_mark "$PLACE_HOST" "$(project_repo_path "$(jq -r .project <<<"$PICKED")")"
    slot_held=$((slot_held + 1)); say "queue item $slug waits for a free worktree slot${PLACE_HOST:+ on $PLACE_HOST}; it stays queued, and this pass starts no more of its repo there"; return 4
  else
    PASS_GATE="a start failed"
    START_FAILED_WHY="could not start queue item $slug (exit $rc): ${START_CAUSE:-cmd_start said nothing on stderr}"
    settle FAILED "$START_FAILED_WHY"; return 1
  fi
}

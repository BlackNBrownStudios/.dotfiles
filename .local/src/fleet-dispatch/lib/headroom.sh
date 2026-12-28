# shellcheck shell=bash
# fleet-dispatch lib/headroom.sh: The headroom verb, the window over the limits a start could take now, and the snapshot each pass keeps of it (headroom_now, headroom_text, headroom_write, headroom_push).
# Function definitions only; the entry point sources it (docs/architecture.md "Fleet code").

# headroom [--json] [--live] -- the window over the limits: how many more queue items a start could take now
# (free run units, this machine's plus the workers' as pass_room counts them, while every gate is
# open, else 0 and the gate that holds), and the margin under
# the load cap. The human reads it before raising a pace target; nothing
# here raises a limit. The last pass's (HEADROOM) while it is younger than DISPATCH_KEPT_MIN: a read now asks
# every session's tmux and every worker, 80 s on the lease holder at load 30 (2026-12-08, ar-7988); --live reads now.
cmd_headroom() {
  local a json='' now='' hr
  for a in "$@"; do case $a in --json) json=1 ;; --live) now=1 ;; esac; done
  if [ -n "$now" ] || ! hr=$(kept_read "$HEADROOM" "$DISPATCH_KEPT_MIN"); then hr=$(headroom_now) || return; now=1; fi
  if [ -n "$json" ]; then printf '%s\n' "$hr"; return 0; fi
  headroom_text <<<"$hr"
  [ -n "$now" ] || kept_said "$HEADROOM"
}

# headroom_now [held file] -> the headroom read now, one JSON line. The pass writes it to HEADROOM after its starts, in its own process, so
# its probe stands (probe_hosts runs only when none has), and gives its PASS_HELD as the items held; a read with none asks room_held (ar-11150).
headroom_now() {
  local runs live hand units_max slots remote load load1 busy load15 cores runnable why could=0 starts pend UNITS_FREE room
  # One room read for the pace target and the gate, and one queue read for the live runs, the hand starts and
  # the held areas: headroom starts nothing, so neither can go stale.
  local ACCT_ROWS ACTIVE_SNAP; ACCT_ROWS=$(claude-acct room --json 2>/dev/null)
  ACTIVE_SNAP=$(active_items) || unset ACTIVE_SNAP
  pace_target
  # One read of the live runs (each asks every session's tmux, about 6s, ar-7459) for the units and
  # the workers: the gate's machine pace lifts while a worker is open, so read them as a pass does (after a pass, its own reading stands).
  runs=$(live_runs); live=$(units_on '' <<<"$runs")
  [ ${#HOST_PROBE[@]} -gt 0 ] || probe_hosts
  hand=$(live_hand | grep -c . || true)
  remote=$(workers_free); room=$(holder_room); own_room "$live" "" "$room"; units_max=$(( live + (UNITS_FREE > 0 ? UNITS_FREE : 0) )); slots=$(( (UNITS_FREE > 0 ? UNITS_FREE : 0) + remote ))
  # The fleet's room under the target bounds the units a pass may fill; unknown, it is none.
  [ "$slots" -le $(( TARGET - ${TOTAL_LIVE:-$TARGET} )) ] || slots=$(( TARGET - ${TOTAL_LIVE:-$TARGET} ))
  cores=$(pace_cores)
  read -r load load1 busy load15 < <(pace_load "$cores")
  [ "$load1" != - ] || load=''
  # Starts it cannot count are null, never 0 (pending_load); the gate's load hold says why.
  read -r starts pend < <(pending_load "$cores" 2>/dev/null) || starts=null pend=null
  pass_queue || { echo "headroom: the queue's runnable items could not be read" >&2; return 1; }; local items=$NEXT_QUEUED
  runnable=$(grep -c . <<<"$items" || true)
  why=$(gate)
  local held_rec; held_rec=$(if [ -n "${1:-}" ]; then dispatch_store pass-held --file "$1" <<<"$items"; else room_held "$items"; fi)
  [ -n "$why" ] || could=$(dispatch_store could-start --slots "$slots" --runnable "$runnable" <<<"$held_rec")
  local focus_runnable=0; load_focus
  [ -z "$FOCUS_PROJECTS" ] || focus_runnable=$(jq -s <<<"$items" --arg f " $FOCUS_PROJECTS " '[.[] | select(.project as $p | $f | contains(" \($p) "))] | length')
  # bounded: every --argjson here is one count, flag or number
  jq -cn --argjson runnable "$runnable" --argjson live "$live" --argjson hand "$hand" --argjson max_live "$TARGET" --argjson units_max "$units_max" --argjson workers_free "$remote" --argjson own_free "$UNITS_FREE" --arg room_why "${room#* * * * }" --argjson hosts "$(host_sizes)" \
    --arg total_live "${TOTAL_LIVE:-}" --arg needs "${NEEDS_LIVE:-}" --arg working "${WORKING_LIVE:-}" \
    --arg level "$LEVEL" --argjson could "$could" --argjson cores "$cores" \
    --arg load "${load:-}" --arg load1 "${load1#-}" --arg load15 "${load15#-}" --arg busy "${busy#-}" --argjson starts "$starts" --argjson pend "$pend" --arg max_load "$MAX_LOAD" --arg held "$why" --arg gid "$([ -z "$why" ] || dispatch_store gate-id -- "$why")" \
    --arg focus "$FOCUS_PROJECTS" --argjson focus_runnable "${focus_runnable:-0}" \
    --argjson starved_min "$DISPATCH_STARVED_MIN" '
    def num: if . == "" then null else tonumber end;
    {could_start: $could, level: $level,
     runnable: $runnable, live_runs: $live, live_hand: $hand, max_live: $max_live, units_max: $units_max, slots_free: $own_free, room_why: $room_why, workers_free: $workers_free, hosts: $hosts,
     target: $max_live, total_live: ($total_live | num), needs: ($needs | num), working: ($working | num),
     load: ($load | num), load1: ($load1 | num), load15: ($load15 | num), cpu_busy: ($busy | num), starting: $starts, load_pending: $pend, load_cap: (($max_load | tonumber) * $cores * 100 | round / 100),
     load_room: (if $load == "" or $pend == null then null else ((($max_load | tonumber) * $cores) - ($load | tonumber) - $pend) * 100 | round / 100 end),
     focus: ($focus | split(" ") | map(select(. != ""))), focus_runnable: $focus_runnable,
     # The minutes after which `stopped` calls a standing hold stopped: the dispatch step'"'"'s bound in
     # the pipeline snapshot. The hold'"'"'s start is not here: this is written before the pass'"'"'s outcome clears it.
     starved_min: $starved_min,
     held: (if $held != "" then $held
            elif $total_live == "" then "live sessions unreadable: the fleet state document is missing or stale"
            elif ($total_live | tonumber) >= $max_live then "pace target: \($total_live) live sessions, the pace target is \($max_live)"
            elif $live >= $units_max and $workers_free <= 0 then "run units: every one of the \($units_max) is used\(if $room_why != "" and $units_max < $max_live then " (this machine'"'"'s memory: \($room_why))" else "" end), and no worker has one free"
            elif $runnable == 0 then "nothing runnable" else null end)}
    # The pass-wide hold as its gates.tsv id (`store gate-id`), so the feed (numbers only) can carry it as a 0/1 per id.
    | .held_kind = (if $gid != "" then $gid else .held // "" | if . == "" or . == "nothing runnable" then null
        elif startswith("live sessions unreadable") then "state" elif startswith("pace target") then "pace"
        elif startswith("run units") then "units" else null end end)
    # The load the gate judged when it held on load (pace.rs over_pace: the pace reading plus what the
    # recent starts will add), so the pause line never prints a lower live reading beside it.
    | .load_at_hold = (if .held_kind == "machine" and (.held | startswith("load ")) and .load != null and .load_pending != null then (.load + .load_pending) * 100 | round / 100 else null end)' | held_by_join "$held_rec"
}

# room_held <items> -> as pass-held answers, those claude alone may run while no account has room now (a short one: nor on the class floor, which lifts a pace alone); another source's room leaves the gate open.
room_held() {
  local rc=0 ACCT_DIR ACCT_WHY ACCT_PAST_PACE SHORT_PASS=0
  acct_room || rc=$?
  { [ "$rc" != 1 ] || { SHORT_PASS=1; ! acct_room || SHORT_PASS=0; claude_only_of "$1"; }; } | jq -sc 'if . == [] then . else [{kind: "room", cause: "room", n: length}] end'
}

# held_by_join <held> -- the headroom JSON on stdin with held_by: the runnable items held, by gate id and cause, most
# first: what the pass held each for (the pass-held op) or room_held's, and those it never reached counted under the pass-wide hold
# (held_kind). The could-start op's count plus these is every runnable item.
held_by_join() {
  # bounded: one {kind, cause, n} per gate id and cause, never one per item
  jq -c --argjson rec "$1" '.held_kind as $k | (.runnable - ([$rec[].n] | add // 0) - .could_start) as $rest
    | .held_by = ($rec + (if $k != null and $rest > 0 then [{kind: $k, cause: $k, n: $rest}] else [] end)
        | group_by([.kind, .cause]) | map(.[0] + {n: (map(.n) | add)}) | sort_by(-.n, .kind, .cause))'
}

# headroom_text -> the headroom JSON on stdin as the lines a human reads
headroom_text() {
  jq -r '"could start now: \(.could_start) of \(.runnable) runnable (a pass starts what the gates allow, level \(.level))" +
        (if .held then ", held: \(.held)" else "" end),
        "  pace:      \(.total_live // "?") of \(.target) live Claude sessions (\(.needs // "?") more wait on the human, not counted), the pace target (the live ones plus the Opus sessions the Claude spend has spare at pace); hand starts count toward it and are never refused",
        "  run units: \(.live_runs)/\(.units_max) used\(if .units_max < .max_live then " (this machine'"'"'s memory: \(if .room_why == "" then "unread" else .room_why end))" else "" end), \(.slots_free) free (heavy 2, light 1), \(.workers_free) more free on the workers, \(.live_hand) more started by hand",
        "  load:      \(.load // "?")\(if .cpu_busy != null then " (1-min load \(.load1), 15-min \(.load15), \(.cpu_busy) cores busy; the pace reads the lower while the 15-min load is within it)" else "" end)\(if .starting > 0 then " plus \(.load_pending) for \(.starting) started in the last '"$WAKE_SETTLE_MIN"' min" else "" end) of a \(.load_cap) cap, \(.load_room // "?") room",
        (if (.focus | length) > 0 then "  focus:     \(.focus | join(" ")), whose release windows run as sprints; \(.focus_runnable) runnable item(s) of it" else empty end)'
}

# last_run_start -> the epoch of the last queue item a run pass started: the newest dispatch `started` event of the
# last two days whose why opens `origin=run`, from the chain record.
last_run_start() { record_read | dispatch_store last-run-start; }

# headroom_last -> the last pass's headroom (HEADROOM), while it is younger than
# PASS_STALE_MIN: an old one is no answer (null then).
headroom_last() {
  local hr
  hr=$(kept_read "$HEADROOM" "$PASS_STALE_MIN") || hr=null
  printf '%s\n' "$hr"
}

# headroom_write -- the pass's end (holder only, never --dry-run): HEADROOM read now into SCRATCH, as a pass killed in the
# read left an empty temp in the synced store (ar-10960), renamed into place, then pushed to every peer (headroom_push) by
# the pass that holds the lock alone, so two passes never write one peer's copy at once. An unreadable headroom leaves the
# last file, pushes nothing and returns 1, so the pass steps line carries no held of an older pass (main).
headroom_write() {
  if headroom_now "$PASS_HELD" > "$SCRATCH/headroom" 2>/dev/null && cat "$SCRATCH/headroom" > "$HEADROOM.$$" && mv -f "$HEADROOM.$$" "$HEADROOM"; then
    ! flock -n 9 2>/dev/null || headroom_push || true
  else rm -f "$HEADROOM.$$"; return 1; fi
}

# headroom_push -- every peer on the roster gets the HEADROOM this pass wrote, as HEADROOM_PUSH under its state root
# (fleet_put, the one write path a push uses), all at once. Off the holder stats --room reads that copy (stats.rs): the hop
# back to the holder it took before needs a login there, which hp-victus has not (ar-8965). A peer that does not
# answer keeps its last copy, which ages past PASS_STALE_MIN into {}; the pass goes on either way.
headroom_push() {
  local h pids=()
  fleet_hosts >/dev/null
  while IFS= read -r h; do
    [ -n "$h" ] || continue
    fleet_put "$h" "$HEADROOM_PUSH" <"$HEADROOM" >/dev/null 2>&1 &
    pids+=("$!")
  done < <(fleet_peers 2>/dev/null)
  [ ${#pids[@]} -eq 0 ] || wait "${pids[@]}" || :
  return 0
}

# stopped_line, unowned_last, the stalled and row-state reads, starved_run and the kept-snapshot reads (the row-state and starved records are Rust: rowstate.rs, starved.rs).

# stopped_line [--json] -> rc 1 and the Stopped line (or its JSON) when a hold has stood DISPATCH_STARVED_MIN or longer (the stopped-line store op, reads.rs).
# Any other rc (a stale binary exits 2 with no output) is unreadable: it warns, so a standing hold is never read as none.
stopped_line() { local rc=0; dispatch_store stopped-line --min "$DISPATCH_STARVED_MIN" ${1:+json} || rc=$?; [ "$rc" -le 1 ] || warn "stopped: store stopped-line failed (rc $rc), so a standing hold is unknown"; return "$rc"; }

# unowned_last -> one line: the newest usable record of UNOWNED_LOG (of its last 20 lines, so a torn last append still
# leaves one), its count, time and age ("stale" past DISPATCH_STARVED_MIN, "age unknown" on an unparsed ts), or that there is
# none. row-state off the lease holder prints it when the hop cannot reach the holder (holder_hop): the passes that write the
# log run on the holder and it syncs to every machine, so a worker with no ssh to the holder still has a count
# (verify-ar-4364 on hp-victus, ar-9268).
unowned_last() { dispatch_store unowned-last --file "$UNOWNED_LOG" --stale "$DISPATCH_STARVED_MIN"; }

# sprint-stalled and requested-stalled -- rc 1 naming each open sprint row, or each old #requested row, that nothing
# holds and no queue item has started (stalled.rs, `store sprint-stalled`, `store requested-stalled`; the Sentinel watches
# of the same names sample them). stalled_read <op> [args] sends the walk's env and stdin, the pass's gates and idle pools.
stalled_read() { load_gates; (walk_env; walk_frame '' | dispatch_store "$@"); }
cmd_sprint_stalled() { stalled_read sprint-stalled; }
cmd_requested_stalled() { stalled_read requested-stalled --ingest "$NOTES_INGEST"; }

# row_state_read <op> [words] -- stalled_read with what the row-state ops read besides (rowstate.rs, their one home: the
# Board contract, its records and the exits). The gates load in this shell first, so a pass reads them once.
row_state_read() {
  load_gates
  (export DISPATCH_PLAN_RULES DISPATCH_HUMAN_RULES DISPATCH_GATES DISPATCH_UNOWNED_KEEP \
    BOARD_GATED_RE TRIAGE_ROUTES ROW_STATE ROW_STATE_PREV ROW_STATE_FAIL UNOWNED_LOG
  stalled_read "$@")
}

# row-state --dry-run [--json] -- each open agent row with its Board contract state and the owner that moves it. rc 1
# above 0, 2 with an `unreadable:` line when a read fails.
cmd_row_state() { row_state_read row-state -- "$@"; }

# row_state_write [--no-record] -- the pass's row-state record in $ROW_STATE, the skipped events of its changes and,
# without --no-record, its KPI line. rc 1 when it is unreadable or not written, said and counted in $ROW_STATE_FAIL.
row_state_write() { row_state_read row-state-write -- "$@"; }

# routed_record -- the KPI line of a pass that routed (exits_pass), read after its route-rows.
routed_record() { row_state_read routed-record; }

# exits_pass -- the run pass's moves: the pass records each row's owner (row_state_write), which starved reads, and
# route's moves (routerows.rs, the route-rows op) take each row's from that record unless promote is held, then each size L
# or #plan Inbox line gets its shaping item (inboxplan.rs; route-rows' rc is the pass's). main runs it after the starts, under the pass's lock: no start reads what it moves, and run before them, 38 asks held every start of the 13:31 pass for 17
# minutes (2026-12-06). stage_held is rc 0 while held: `|| return` read it inverted, so route ran only under a promote
# hold and board_unowned_rows climbed from 0 to 171 in a day (2026-12-07, ar-8441).
# The pass's KPI record is read after route-rows (routed_record), so a row the pass moved counts as moved (ar-8999).
exits_pass() {
  pass_mark exits
  if stage_held promote >/dev/null; then row_state_write; return 0; fi
  row_state_write --no-record || return 0
  local rc=0
  (walk_env; dispatch_store route-rows --file "$ROW_STATE") || rc=$?
  dispatch_store inbox-plan-items --shape "$SHAPE_TAG_ERE" --off "$DISPATCH_OFF_PROJECTS" </dev/null || :
  routed_record
  return "$rc"
}

# starved -- `fleet-dispatch starved`: rc 1 and the lines naming what is starved, led on a trip by a `reason:` line the Sentinel
# watch queue-starved puts in its page; every run rewrites STARVED_REC (the hub's starve line). The whole probe is Rust (starved.rs,
# `store starved`): it reads the row-state records, the unowned log, the fill and trainee records, the item holds (ITEM_SKIPS), the pass record and the
# board itself. This function gathers only what is still bash: the runnable queue and its rc, the hold, the gate text, the
# account room and the pace target, the live counts, the last run start, and the pass's gates on stdin.
starved_run() {
  load_gates
  local queue qrc=0 room=0 why ACCT_ROWS='' ACCT_DIR ACCT_WHY ACCT_PAST_PACE TARGET TOTAL_LIVE NEEDS_LIVE WORKING_LIVE TARGET_BY NEEDS_NOTE
  queue=$(runnable) || qrc=$?
  ACCT_ROWS=$(claude-acct room --json 2>/dev/null)
  pace_target
  acct_room || room=$?
  why=$(gate)
  local held=0 promote=0 pace
  ! stage_held dispatch >/dev/null || held=1
  ! stage_held promote >/dev/null || promote=1
  printf -v pace '%s\x1f%s\x1f%s\x1f%s\x1f%s\x1f%s' "$TARGET" "$TOTAL_LIVE" "$NEEDS_LIVE" "$WORKING_LIVE" "$TARGET_BY" "$NEEDS_NOTE"
  (walk_env; export ROW_STATE ROW_STATE_PREV ROW_STATE_FAIL UNOWNED_LOG FILL_HELD_REC TRAINEE_DRY STARVED_REC ITEM_SKIPS
    walk_frame '' | dispatch_store starved --min "$DISPATCH_STARVED_MIN" --fresh-h "$DISPATCH_ASK_FRESH_H" \
      --queue-file <(printf '%s' "$queue") --queue-rc "$qrc" --gate "$why" --room "$room" --pace "$pace" \
      --live-counts "$(live_counts)" --started "$(last_run_start)" --promote-held "$promote" --held "$held" \
      --store-root "$(store_root)" --queue-dir "${AGENT_QUEUE_DIR:-$(store_dir queue 2>/dev/null)}")
}

# kept_read <snapshot> <minutes> [jq filter] -> a snapshot the last pass wrote, through the filter, while it is
# younger than <minutes>: headroom and hosts with no --live (DISPATCH_KEPT_MIN) ; the row-state
# records and the failure count starved reads are read in Rust (starved.rs). Status 1
# when it is older, missing, empty or unreadable, or <minutes> is 0: the caller reads now or has no answer.
kept_read() {
  [ "$2" -gt 0 ] && [ -s "$1" ] && [ -n "$(find "$1" -mmin -"$2" 2>/dev/null)" ] || return 1
  jq -c "${3:-.}" "$1" 2>/dev/null
}

# kept_said <snapshot> [what a read now adds] -> the line a kept read's text form ends on: which pass it is from
kept_said() {
  local m
  m=$(stat -c %Y -- "$1" 2>/dev/null) || return 0
  echo "  kept:      from the pass at $(date -d "@$m" +%H:%M), $(( ($(date +%s) - m) / 60 )) min ago; --live reads now${2:-}"
}

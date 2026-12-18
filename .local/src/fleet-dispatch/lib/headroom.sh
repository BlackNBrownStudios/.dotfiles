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

# headroom_now -> the headroom read now, one JSON line: the pass writes it to HEADROOM after its starts, in its own
# process, so the probe it made stands (probe_hosts runs only when none has).
headroom_now() {
  local runs live hand units_max slots remote load load1 busy cores runnable why could=0 starts pend UNITS_FREE HOLDER_FREE room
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
  read -r load load1 busy < <(pace_load "$cores")
  [ "$load1" != - ] || load=''
  # Starts it cannot count are null, never 0 (pending_load); the gate's load hold says why.
  read -r starts pend < <(pending_load "$cores" 2>/dev/null) || starts=null pend=null
  local items; items=$(next_items)
  runnable=$(grep -c . <<<"$items" || true)
  why=$(gate)
  local held_rec; held_rec=$(pass_held_now "$items")
  [ -n "$why" ] || could=$(could_start "$slots" "$runnable" "$held_rec")
  local focus_runnable=0; load_focus; share_state
  [ -z "$FOCUS_PROJECTS" ] || focus_runnable=$(jq -s <<<"$items" --arg f " $FOCUS_PROJECTS " '[.[] | select(.project as $p | $f | contains(" \($p) "))] | length')
  # bounded: every --argjson here is one count, flag or number
  jq -cn --argjson runnable "$runnable" --argjson live "$live" --argjson hand "$hand" --argjson max_live "$TARGET" --argjson units_max "$units_max" --argjson workers_free "$remote" --argjson own_free "$UNITS_FREE" --arg room_why "${room#* }" --argjson hosts "$(host_sizes)" \
    --arg total_live "${TOTAL_LIVE:-}" --arg needs "${NEEDS_LIVE:-}" --arg working "${WORKING_LIVE:-}" \
    --arg level "$LEVEL" --argjson could "$could" --argjson cores "$cores" \
    --arg load "${load:-}" --arg load1 "${load1#-}" --arg busy "${busy#-}" --argjson starts "$starts" --argjson pend "$pend" --arg max_load "$MAX_LOAD" --arg held "$why" --arg gid "$([ -z "$why" ] || gate_id "$why")" \
    --arg focus "$FOCUS_PROJECTS" --argjson focus_runnable "${focus_runnable:-0}" --argjson share "$SHARE_STATE" --argjson share_h "$DISPATCH_PROJECT_SHARE_H" \
    --argjson starved_min "$DISPATCH_STARVED_MIN" '
    def num: if . == "" then null else tonumber end;
    {could_start: $could, level: $level,
     runnable: $runnable, live_runs: $live, live_hand: $hand, max_live: $max_live, units_max: $units_max, slots_free: $own_free, room_why: $room_why, workers_free: $workers_free, hosts: $hosts,
     target: $max_live, total_live: ($total_live | num), needs: ($needs | num), working: ($working | num),
     load: ($load | num), load1: ($load1 | num), cpu_busy: ($busy | num), starting: $starts, load_pending: $pend, load_cap: (($max_load | tonumber) * $cores * 100 | round / 100),
     load_room: (if $load == "" or $pend == null then null else ((($max_load | tonumber) * $cores) - ($load | tonumber) - $pend) * 100 | round / 100 end),
     focus: ($focus | split(" ") | map(select(. != ""))), focus_runnable: $focus_runnable,
     project_share: ($share | .hours = $share_h | .total as $t
       | .projects |= map_values(.pct = (if $t > 0 then .n * 100 / $t | round else null end))),
     # The minutes after which `stopped` calls a standing hold stopped: the dispatch step'"'"'s bound in
     # the pipeline snapshot. The hold'"'"'s start is not here: this is written before the pass'"'"'s outcome clears it.
     starved_min: $starved_min,
     held: (if $held != "" then $held
            elif $total_live == "" then "live sessions unreadable: the fleet state document is missing or stale"
            elif ($total_live | tonumber) >= $max_live then "pace target: \($total_live) live sessions, the pace target is \($max_live)"
            elif $live >= $units_max and $workers_free <= 0 then "run units: every one of the \($units_max) is used\(if $room_why != "" and $units_max < $max_live then " (this machine'"'"'s memory: \($room_why))" else "" end), and no worker has one free"
            elif $runnable == 0 then "nothing runnable" else null end)}
    # The pass-wide hold as its gates.tsv id (gate_id), so the feed (numbers only) can carry it as a 0/1 per id.
    | .held_kind = (if $gid != "" then $gid else .held // "" | if . == "" or . == "nothing runnable" then null
        elif startswith("live sessions unreadable") then "state" elif startswith("pace target") then "pace"
        elif startswith("run units") then "units" else null end end)
    # The load the gate judged when it held on load (over_pace: the pace reading plus what the
    # recent starts will add), so the pause line never prints a lower live reading beside it.
    | .load_at_hold = (if .held_kind == "machine" and (.held | startswith("load ")) and .load != null and .load_pending != null then (.load + .load_pending) * 100 | round / 100 else null end)' | held_by_join "$held_rec"
}

# could_start <slots> <runnable> <pass held> -> the count pick_item would start: the room, over the runnable items the
# last pass did not hold (pass_held_now).
could_start() {
  local n; n=$(jq '[.[].n] | add // 0' <<<"$3") || n=0
  n=$(( $2 - n )); [ "$1" -ge "$n" ] || n=$1; echo $(( n > 0 ? n : 0 ))
}

# held_by_join <pass held> -- the headroom JSON on stdin with held_by: the runnable items held, by gate id and cause, most
# first: what the pass held each for (pass_held_now), and those it never reached counted under the pass-wide hold
# (held_kind). could_start plus these is every runnable item.
held_by_join() {
  # bounded: one {kind, cause, n} per gate id and cause, never one per item
  jq -c --argjson rec "$1" '.held_kind as $k | (.runnable - ([$rec[].n] | add // 0) - .could_start) as $rest
    | .held_by = ($rec + (if $k != null and $rest > 0 then [{kind: $k, cause: $k, n: $rest}] else [] end)
        | group_by([.kind, .cause]) | map(.[0] + {n: (map(.n) | add)}) | sort_by(-.n, .kind, .cause))'
}

# pass_held_now <runnable items> -> [{kind, cause, n}]: the last record of each runnable item in PASS_HELD, counted by gate
# id and cause. An item since started or gone is not runnable, so its record is not counted.
pass_held_now() {
  jq -cn --rawfile rec <(cat "$PASS_HELD" 2>/dev/null) --slurpfile q <(jq -c '.slug' <<<"$1" 2>/dev/null) '
    ($q | map({(.): true}) | add // {}) as $in
    | [$rec | split("\n")[] | split("\t") | select(length >= 2 and $in[.[0]])
       | {slug: .[0], kind: .[1], cause: (.[2] // .[1] | if . == "" then null else . end)}]
    | reduce .[] as $r ({}; .[$r.slug] = $r) | [.[]]
    | map(.cause //= .kind) | group_by([.kind, .cause]) | map({kind: .[0].kind, cause: .[0].cause, n: length})'
}

# headroom_text -> the headroom JSON on stdin as the lines a human reads
headroom_text() {
  jq -r '"could start now: \(.could_start) of \(.runnable) runnable (a pass starts what the gates allow, level \(.level))" +
        (if .held then ", held: \(.held)" else "" end),
        "  pace:      \(.total_live // "?") of \(.target) live Claude sessions (\(.needs // "?") more wait on the human, not counted), the pace target (the live ones plus the Opus sessions the Claude spend has spare at pace); hand starts count toward it and are never refused",
        "  run units: \(.live_runs)/\(.units_max) used\(if .units_max < .max_live then " (this machine'"'"'s memory: \(if .room_why == "" then "unread" else .room_why end))" else "" end), \(.slots_free) free (heavy 2, light 1), \(.workers_free) more free on the workers, \(.live_hand) more started by hand",
        "  load:      \(.load // "?")\(if .cpu_busy != null then " (1-min load \(.load1), \(.cpu_busy) cores busy; the pace reads the lower)" else "" end)\(if .starting > 0 then " plus \(.load_pending) for \(.starting) started in the last '"$WAKE_SETTLE_MIN"' min" else "" end) of a \(.load_cap) cap, \(.load_room // "?") room",
        (def line: to_entries | map("\(.key) \(.value)") | join(", ") | if . == "" then "none" else . end;
          .project_share as $s | $s.projects | to_entries[] | (.value.doors // {}) as $d
          | "  project share: \(.key) \(.value.n) of \($s.total) items started in \($s.hours)h, \(.value.pct // 0)% against a \(.value.cap)% cap\(if .value.full then ": full, so only the doors that pass it start its items until nothing else can" else "" end)",
          "    through the cap: \($d.through // {} | line); passed it: \($d.passed // {} | line)\(if $d.unstamped then "; unstamped \($d.unstamped | add) (started before share_door was recorded)" else "" end)",
          "    outside a pass: \($d.outside // {} | line)"),
        (if (.focus | length) > 0 then "  focus:     \(.focus | join(" ")), whose release windows run as sprints; \(.focus_runnable) runnable item(s) of it" else empty end)'
}

# queue_depth -> the queued items no hold stops: what the low water mark measures. An item the fleet
# share cap holds (share_held) is not counted, so the board tops up other projects' work first.
queue_depth() {
  share_state
  # bounded: one row per project, the share table
  runnable 2>/dev/null | jq -c --argjson s "$SHARE_STATE" "$SHARE_JQ"'select(share_held($s) | not)' | grep -c . || true
}

# last_run_start -> the epoch of the last queue item a run pass started: the newest dispatch `started` event of the
# last two days whose why opens `origin=run`, from the chain record.
last_run_start() {
  record_read | jq -rs "$JQ_EPOCH"'
    [.[] | select(.stage == "dispatch" and .action == "started" and ((.why // "") | startswith("origin=run "))) | .ts | epoch] | max // empty'
}

# headroom_last [snapshot] -> the last pass's headroom (HEADROOM, else the snapshot given), while it is younger than
# PASS_STALE_MIN: an old one is no answer (null then).
headroom_last() {
  local hr
  hr=$(kept_read "${1:-$HEADROOM}" "$PASS_STALE_MIN") || hr=null
  printf '%s\n' "$hr"
}

# headroom_write -- the pass's end (holder only, never --dry-run): HEADROOM read now, renamed into place, then
# pushed to every peer (headroom_push) by the pass that holds the lock alone, so two passes never write one peer's
# copy at once. An unreadable headroom leaves the last file, pushes nothing and returns 1, so the pass steps line carries no
# held of an older pass (main).
headroom_write() {
  if headroom_now > "$HEADROOM.$$" 2>/dev/null && mv -f "$HEADROOM.$$" "$HEADROOM"; then
    ! flock -n 9 2>/dev/null || headroom_push || true
  else rm -f "$HEADROOM.$$"; return 1; fi
}

# room_snapshot -> the headroom file stats --room reads: HEADROOM on the holder (reads_here), else the copy the
# holder's pass pushed here, never this machine's own HEADROOM, its last tenure's.
room_snapshot() {
  if reads_here; then echo "$HEADROOM"; else echo "${XDG_STATE_HOME:-$HOME/.local/state}/$HEADROOM_PUSH"; fi
}

# headroom_push -- every peer on the roster gets the HEADROOM this pass wrote, as HEADROOM_PUSH under its state root
# (fleet_put, the one write path a push uses), all at once. Off the holder stats --room reads that copy (room_snapshot): the hop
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

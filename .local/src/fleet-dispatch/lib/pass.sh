# shellcheck shell=bash
# fleet-dispatch lib/pass.sh: The pass loop itself: the run and kick verbs, their lock, wake, timing marks and settle record (run, kick).
# Function definitions only; the entry point sources it (docs/architecture.md "Fleet code").

# held_short <why> -> the pass's reason without what the Stopped line says elsewhere: the pass's
# notes ahead of its gate (tier-3 and plan counts, a judge that could not judge), the item that
# waits, the run-out forecast and the parentheses. pass_gate is its one other caller: the pass record
# (passes.jsonl) holds the result, so fleet-bench never strips these notes itself (ar-5022).
held_short() {
  # A judge's reason can hold its own parentheses ("left-out row(s)") but never "; ". A "budget:"
  # lead is the stop itself (a pass with nothing else to do) and stays, the notes after it go.
  sed -E 's/^(budget: could not judge the new rows[^;]*; )?((tagged [0-9]+ for a plan|could not judge the new rows[^;]*); )+/\1/
    s/,? (queue item [^ ]+|every queue item) waits$//
    s/, (no item waits on run units or machine pace|[0-9]+ other items? waits? on run units or machine pace)$//
    s/, runs out [^,]* at this rate//
    s/ \([^)]*\)//g' <<<"$1"
}

# pass_gate <why> -> the pass's gate in a few words, the form fleet-bench tallies: held_short, then the
# first clause with its numbers as N. The record's gate (pass_record); the three named gates match on the whole reason, as held_short would cut their parentheses.
pass_gate() {
  local g
  case "$1" in
    *"pace target is"*) echo "at the pace target"; return ;;
    *"held (agent-hold"*) echo "held by agent-hold"; return ;;
  esac
  g=$(held_short "$1")
  sed -E 's/^queue item [^ ]+ waits: //; s/^(cluster|project share full) for [^:]*:/\1:/; s/;.*//; s/:.*//; s/[0-9]+/N/g' <<<"$g" | cut -c1-60
}

# settle <outcome> <why>: say what this pass did and publish it for fleet-liveness. agentctl turns
# a run that publishes nothing into STALLED. A dry run is not a run. A FAILED or BLOCKED pass's
# words are its reason (proof_outcome).
settle() {
  case "${TRIAGE_FAILED:+x}:$1" in
    x:NOOP | x:BLOCKED) set -- FAILED "triage failed ($TRIAGE_FAILED); $2" ;;
    x:*) set -- "$1" "triage failed ($TRIAGE_FAILED); $2" ;;
  esac
  case "${JUDGE_RC:-0}:$1:$2" in
    0:* | *:"could not judge"*) ;;
    "$EX_BUDGET":NOOP:*) set -- BLOCKED "budget: $(judge_failed); $2" ;;
    # A gate held the pass, so the gate is its reason and the judge's stop a note before it: as a
    # "budget:" lead it named the judge's daily cap as the stop on every surface (ar-1675).
    "$EX_BUDGET":BLOCKED:*) set -- BLOCKED "$(judge_failed); $2" ;;
    *:NOOP:* | *:BLOCKED:*) set -- FAILED "$(judge_failed); $2" ;;
    *) set -- "$1" "$(judge_failed); $2" ;;
  esac
  # Every line a kick settles is a kick's, and names the wake it read (kick_wake), so the activity log joins
  # each close to the kick that read it (ar-6548).
  if [ "${KICK:-0}" = 1 ]; then
    case "$2" in kick:*) ;; *) set -- "$1" "kick: $2" ;; esac
    [ -z "${KICK_WAKE:-}" ] || set -- "$1" "$2 [wake $KICK_WAKE]"
  fi
  say "$2"; SETTLED=$1
  [ "$DRY" = 0 ] || { PASS_GATE='' PASS_STARTED=0 PASS_FLOOR=0; return 0; }
  # A kick is no pass: its outcome is its own unit's (fleet-dispatch-kick), never fleet-dispatch's, which
  # would set the hold and the liveness proof of the pass that reads the whole fleet (KICK, cmd_kick).
  # Run by hand it has no unit and publishes nothing (proof_runner_outcome). The unit's own outcome keeps
  # agentctl from reading a run that said nothing as STALLED. Its start (WORKED), by hand too, still ends the
  # pass's standing hold, as a pass's start does (agent-proof.sh), so the Stopped line never counts through it.
  # shellcheck source=/dev/null
  . "$HOME/.local/lib/agent-proof.sh" 2>/dev/null || { PASS_GATE='' PASS_STARTED=0 PASS_FLOOR=0; return 0; }
  if [ "${KICK:-0}" = 0 ]; then
    proof_outcome fleet-dispatch "$1" "$2" 2>/dev/null || true
    pass_record "$1" "$2"
  else
    proof_runner_outcome "$1" "$2" 2>/dev/null || true
    [ "$1" != WORKED ] || proof_hold_end fleet-dispatch
    PASS_GATE='' PASS_STARTED=0 PASS_FLOOR=0
  fi
}

# pass_record <outcome> <why> -- the outcome a pass publishes, one JSON line in passes.jsonl beside activity.log
# (one for each activity.log outcome line: a pass that starts N items publishes N WORKED, and an under-used
# line after them with started 0): {ts, outcome, gate, started, floor}. gate is the reason a pass that started nothing gives (pass_gate; empty
# for a start, "a start failed" for a failed one: PASS_GATE names it), started the starts that outcome made (0 or 1)
# and floor whether a start went past a pace floor (PASS_STARTED, PASS_FLOOR, set where the start settles).
# fleet-bench pipeline_json reads this, never the log's words (ar-5022). Cleared for the next pass.
pass_record() {
  local dir gate
  dir="$(proof_state_dir)/fleet-dispatch"
  case "$1" in
    WORKED) gate='' ;;
    *) gate=${PASS_GATE:-$(pass_gate "$2")} ;;
  esac
  mkdir -p "$dir" 2>/dev/null &&
    # bounded: a number or flag with a null or zero default
    jq -cn --arg ts "$(date -Is)" --arg o "$1" --arg g "$gate" --argjson n "${PASS_STARTED:-0}" --argjson f "${PASS_FLOOR:-0}" \
      '{ts: $ts, outcome: $o, gate: $g, started: $n, floor: ($f == 1)}' >> "$dir/passes.jsonl" 2>/dev/null || true
  PASS_GATE='' PASS_STARTED=0 PASS_FLOOR=0
}

# room_record <active items json> <room> -- one line in room.jsonl beside passes.jsonl a real room read (pass_room):
# {ts, runnable, room, live, target, wake}. runnable counts the queued items nothing holds (RUNNABLE_JQ), room the
# starts that fit (free units and workers, up to the target, before PER_PASS), live and target are the pace's
# (TOTAL_LIVE, TARGET), wake the epoch of the wake a kick round serves (KICK_WAKE), else
# null. fleet-bench close_to_start_p90_s reads it: was a start owed after a close (ar-8065). Past twice
# DISPATCH_ROOM_KEEP lines a timed pass keeps the newest DISPATCH_ROOM_KEEP. A dry run or an unread queue writes nothing.
room_record() {
  [ "$DRY" != 1 ] && [ -n "$1" ] && [[ "${2:-}" =~ ^[0-9]+$ ]] && [ -n "${TOTAL_LIVE:-}" ] && [ -n "${TARGET:-}" ] || return 0
  declare -F proof_state_dir >/dev/null || . "$HOME/.local/lib/agent-proof.sh" 2>/dev/null || return 0   # loaded lazily, as settle does
  local f ts wake=null
  f="$(proof_state_dir)/fleet-dispatch/room.jsonl"
  printf -v ts '%(%Y-%m-%dT%H:%M:%S%z)T' -1
  [ "${KICK:-}" = 1 ] && [[ "${KICK_WAKE%% *}" =~ ^[0-9]+$ ]] && wake=${KICK_WAKE%% *}
  [ -d "${f%/*}" ] || mkdir -p "${f%/*}" 2>/dev/null &&
    # bounded: room, live, target and wake are numbers; the items come on stdin
    jq -sc --arg ts "$ts" --argjson m "$2" --argjson l "$TOTAL_LIVE" --argjson g "$TARGET" --argjson w "$wake" \
      "$RUNNABLE_JQ"'{ts: $ts, runnable: (map(select(.state == "queued" and runnable)) | length),
        room: $m, live: $l, target: $g, wake: $w}' <<<"$1" >> "$f" 2>/dev/null || return 0
  [ "${KICK:-}" = 1 ] && return 0   # the trim runs on timed passes, off the kick path
  [ "$(wc -l < "$f")" -le $(( DISPATCH_ROOM_KEEP * 2 )) ] ||
    { tail -n "$DISPATCH_ROOM_KEEP" "$f" > "$f.$$" && mv -f "$f.$$" "$f"; } || rm -f "$f.$$"
}

# settle_board <outcome> <why> -- settle a pass on its board step. A pass that came here past held
# queue items and starts nothing is BLOCKED by the hold, never a NOOP that dashboards read as green.
settle_board() {
  if [ "${STARTED:-0}" -gt 0 ] && [ "$1" = NOOP ]; then say "$2"   # the pass already published WORKED
  elif [ -n "${QUEUE_HELD:-}" ] && [ "$1" = NOOP ]; then settle BLOCKED "$QUEUE_HELD; $2"
  elif [ -n "${SHARE_HELD:-}" ] && [ "$1" = NOOP ]; then settle NOOP "$SHARE_HELD; $2"; else settle "$@"; fi
}

# triage_pass: reds become rows and red items before the pass counts its room, so a fix queued here
# starts this pass. The guards live in fleet-triage. A failure is named in the outcome, never stops the pass.
# It reports under fleet-bench's own name: under this unit's AGENTCTL_NAME its NOOP or WORKED became
# this pass's, and ended a standing hold (held_since) at the top of every pass.
triage_pass() {
  local out
  out=$(AGENTCTL_NAME=fleet-bench fleet-triage triage 2>&1) || TRIAGE_FAILED=$(tail -n 1 <<<"$out" | cut -c1-100)
}

# pass_mark <step> -- add "<step> <s>s", the seconds since the last mark, to PASS_TIMES; main says the
# whole line when the pass ends, so a slow pass names its slow step (ar-4911: 6 to 16 min a pass).
pass_mark() { PASS_TIMES+="${PASS_TIMES:+, }$1 $(( SECONDS - ${PASS_MARK:-0} ))s"; PASS_MARK=$SECONDS; }

# pass_reset -- the per-pass state a `run` pass and a `kick` start from.
pass_reset() {
  HUMAN_PASS=0 SPRINT_PASS=0 PLAN_PASS=0 PLAN_STARTED=0 PLANS_STARTED=''
  QUEUE_HELD='' SHARE_HELD='' SHARE_STATE='' PREEMPTED=0 STARTED=0 RED_STARTED=0 RED_PASS=0 CHAIN_STARTED=0 CHAIN_PASS=0 RUN_GATED=0 FLOOR_GATE='' GATEWAY_READ=0 JUDGE_RC= JUDGE_WHY= TRIAGE_FAILED= NO_ROOM=
  NO_ROUTE=(); unset NEXT_QUEUED   # set once a pass has read the queue (trainee or sprint floor), even to nothing
}

# pass_room -- how many sessions a pass may start now. Sets the caller's locals live (this machine's
# run units), gap (the pace target less every live session) and room (the starts that fit, per-pass cap
# included); also UNITS_FREE, HOLDER_FREE (own_room). Read after pace_target. Every count in it shares one queue read
# (ACTIVE_SNAP, active_items) and one answer per worker session (SESSION_SNAP, room_sessions): each count read its
# own, 6 or 7 queue reads of about 0.85 s and an ssh per worker session per count, 10 to 19 s of every kick round
# (ar-7539). Both are its locals, so no start reads them; a failed queue read leaves each count to read its own.
pass_room() {
  local ACTIVE_SNAP runs q key rc remote; local -A SESSION_SNAP=()
  if q=$(agent-queue list --json --state active 2>/dev/null); then
    ACTIVE_SNAP=$q
    while read -r key rc; do SESSION_SNAP[$key]=$rc; done < <(room_sessions "$q")
  fi
  runs=$(live_runs)
  live=$(units_on '' <<<"$runs")
  probe_hosts
  RED_LIVE=$(live_reds | grep -c . || true) RED_WATCH=$(watch_reds) PLAN_LIVE=$(live_plans | grep -c . || true)
  CHAIN_LIVE=0; [ "${DISPATCH_CHAIN_FLOOR:-0}" -gt 0 ] 2>/dev/null && CHAIN_LIVE=$(live_chains | grep -c . || true)
  # The target counts every live session, hand starts too. At it no unit is free, so only an urgent item or
  # fresh ask that parks a runner session for itself starts (preempt_pick): the total stays where it is.
  gap=$(( TARGET - TOTAL_LIVE )); [ "$gap" -gt 0 ] || gap=0
  own_room "$live" "$gap"
  # Room is this machine's units plus every placed worker's that takes a session now (workers_free).
  remote=$(workers_free)
  room=$UNITS_FREE; [ "$room" -ge 0 ] || room=0
  room=$(( room + remote ))
  [ "$room" -le "$gap" ] || room=$gap
  # A kick's serve beside its round's launches (kick_serve): a launch still running is in no read yet, or in some of
  # them, so it comes off the room whole; one already counted live is taken twice, which only starts fewer.
  room=$(( room - ${LAUNCHING_N:-0} )); [ "$room" -ge 0 ] || room=0   # mechanism: no serve is none launching
  room_record "${ACTIVE_SNAP:-}" "$room"
  # Read once, here: floors and the queue take starts off room before a later start_items, so its own room says nothing about the cap.
  PASS_AT_CAP=0; [ "$PER_PASS" -gt 0 ] && [ "$room" -ge "$PER_PASS" ] && PASS_AT_CAP=1
  [ "$PER_PASS" -gt 0 ] && [ "$room" -gt "$PER_PASS" ] && room=$PER_PASS
  return 0
}

# cmd_kick -- the fast path an event runs: start what is already queued against the room, all of it at once (start_items).
# The same gates, pace target and start as a pass (load_gates, pass_room, run_queue), over the queue as it
# stands: no reap, triage, judge, board fill or floor, which the timed `run` keeps. A pass holding the lock
# covers the event only in its start phase (its starts, held return and PR adoption, which move queue
# items), so the kick stands down then and the pass serves its wake (pass_wake_room, beside_reopen); before and after
# it (beside_open) the kick starts alongside it. It publishes no outcome (settle, KICK).
cmd_kick() {
  KICK=1 DRY=0
  mkdir -p "$DIR"
  kick_wake   # before the lock, so a stand-down names the wake it leaves to the pass
  exec 9>"$DIR/.lock"
  local locked=1
  if ! flock -n 9; then
    # A kick beside a pass holds .beside while it starts, taken before the mark is read: one kick at a time,
    # and the next pass waits on it (cmd_run), so no two starters read the same room (ar-5773 /code-review high).
    # Its own fd: the start's record_world opens and closes fd 8.
    local beside_fd
    exec {beside_fd}>"$DIR/.beside"
    flock -n "$beside_fd" || { settle NOOP "kick: another kick is starting beside the pass"; return 0; }
    beside_open || { settle NOOP "kick: a pass is in its start phase, it covers this"; return 0; }
    locked=0
  fi
  # The mark tells a timed pass that the lock is a kick's, held for seconds: it waits (cmd_run), where a
  # pass holding the lock is waited on by nobody. Burst kicks would otherwise leave every timed pass a NOOP.
  [ "$locked" = 0 ] || : > "$DIR/.kick"
  # A wake that lands while this runs is lost to systemd: fleet-dispatch-kick.path stops watching while its
  # unit is active and does not look again when it stops (PathChanged=, unlike PathExists=, is an edge). So a
  # wake that moved during a round gets one more round, KICK_ROUNDS at most: on 2026-11-28, 20 closes landed
  # during one capped kick and no kick read them for minutes (ar-6548). A pass waiting on the lock ends the rounds, so it waits one
  # round at most. A wake the rounds leave unread (that pass, the last round, a write after the last check) is
  # the unit's ExecStopPost's: dispatch_rewake starts the next kick once this one stops (ar-7894).
  local rc=0 round rounds=$(( KICK_ROUNDS > 0 ? KICK_ROUNDS : 1 )) kick_yielded=''
  PASS_TIMES='' PASS_MARK=$SECONDS GATES_LOADED=''
  for ((round = 0; round < rounds; round++)); do
    KICK_ROUND=""; [ "$round" = 0 ] || { KICK_ROUND="round $((round + 1)): "; kick_wake; }
    dispatch_wake_note "$DIR" "$KICK_SEEN"   # this round's queue read serves it; the unit's stop rewakes for a later one
    kick_start; start_failed_end $?; rc=$?
    [ -z "$kick_yielded" ] || break
    kick_wake_moved || break
    if pass_waiting; then
      kick_wake; settle "${SETTLED:-NOOP}" "kick: a wake landed during the round and a pass waits on the lock: the pass or the next kick reads it"
      break
    fi
  done
  if [ "$round" -ge "$rounds" ]; then
    kick_wake; settle "${SETTLED:-NOOP}" "kick: rounds used up, a wake landed during its last round (KICK_ROUNDS=$rounds); the next kick reads it"
  fi
  # The workers' reasons from this kick's newest probe, under the lock as a pass writes them: written only at a
  # pass's end, a cleared store conflict stayed on the bar for a whole 23-minute pass (2026-12-06, ar-7915). Beside
  # a pass, or with no round that probed, the pass's own write covers it. The 7-day failure rates are the last
  # snapshot's (--kick): a fresh one is a queue read of a week of done items on every kick.
  if [ "$locked" = 1 ] && [ ${#HOST_PROBE[@]} -gt 0 ]; then hosts_write --kick || true; pass_mark hosts; fi
  [ "$locked" = 0 ] || rm -f "$DIR/.kick"
  # Each step's seconds, as a pass says its own (main): a slow kick names its slow step.
  [ -z "$PASS_TIMES" ] || say "kick steps: $PASS_TIMES; ${SECONDS}s in all"
  return "$rc"
}

# kick_wake -- the wake this kick's next queue read serves: KICK_SEEN is the wake file's mtime (kick_wake_moved:
# a later write moves it) and KICK_WAKE its words, `<epoch> <why>` (dispatch_wake), which settle puts on every
# kick outcome line. A close no kick line names a wake at or after is one no kick read; one a line names and
# that started nothing says why there (ar-6548). Only a round notes it read (dispatch_wake_note): a stand-down
# or an exit line names the wake it leaves, and the unit's stop starts the next kick for it (dispatch_rewake).
kick_wake() {
  KICK_SEEN=$(dispatch_wake_mtime "$DIR")
  KICK_WAKE=$(head -n 1 "$DIR/.wake" 2>/dev/null | cut -c1-160)
}

kick_wake_moved() { [ "$(dispatch_wake_mtime "$DIR")" != "$KICK_SEEN" ]; }

# pass_wait <fd> -- a timed pass waits out a kick's hold of <fd>, KICK_WAIT_S at most, under $DIR/.pass-wait
# naming its pid, so the kick runs no further round (pass_waiting). rc of the flock.
pass_wait() {
  local rc
  printf '%s\n' "$$" > "$DIR/.pass-wait"
  flock -w "$KICK_WAIT_S" "$1"; rc=$?
  rm -f "$DIR/.pass-wait"
  return "$rc"
}

# pass_waiting -- rc 0 when $DIR/.pass-wait names a live fleet-dispatch that started before the mark was
# written. A pass killed mid-wait leaves its mark, and fleet-dispatch forks many subshells, any of which may
# take that pid later: one started after the mark is not the pass that wrote it, and would end every kick's
# rounds after one (/code-review high). Start time: /proc/<pid>/stat field 22, ticks since boot (btime).
pass_waiting() {
  local pid start
  pid=$(cat "$DIR/.pass-wait" 2>/dev/null) && [[ "$pid" =~ ^[0-9]+$ ]] || return 1
  grep -qa fleet-dispatch "/proc/$pid/cmdline" 2>/dev/null || return 1
  start=$(awk -v t="$(getconf CLK_TCK)" -v b="$(awk '/^btime/ {print $2}' /proc/stat)" \
    '{ sub(/.*\) /, ""); print int(b + $20 / t) }' "/proc/$pid/stat" 2>/dev/null) || return 1
  [ -n "$start" ] && [ "$(stat -c %Y "$DIR/.pass-wait" 2>/dev/null || echo 0)" -ge "$start" ]
}

# kick_yields -- rc 0 in a kick (KICK) while a timed pass waits on its lock or .beside (pass_waiting): the kick
# picks no more, launches what its round picked and ends its starts, so the pass gets the lock within one
# round's launches. Why: start_items runs rounds until the room is used, and a kick's starts ran 798 s; the
# pass gave up after KICK_WAIT_S, and 17 timed passes on 2026-12-07 and 12-08 NOOPed on a kick (ar-8430).
# The file test first: a kick reads this before every pick, and pass_waiting forks six times.
kick_yields() { [ "${KICK:-0}" = 1 ] && [ -e "$DIR/.pass-wait" ] && pass_waiting; }   # mechanism: KICK is cmd_kick's own mark, never a setting

# kick_yield_end -- start_items' end for a kick that yielded: settle it when the kick started nothing and settled
# nothing, else say it, so a kick that started one keeps that start as its outcome. It leaves the wake unread, so
# its stop starts the next kick (dispatch_rewake), which starts the rest beside the pass's reap once that pass
# holds the lock (beside_open), not after it. It sets cmd_kick's kick_yielded, which ends the rounds with no second outcome line.
kick_yield_end() {
  # A serve's yield (kick_serve) only ends its own starts: the round it serves beside picks next, yields too and
  # says the kick's count with the round's launches in it, so the serve's line would be a second, short one.
  [ -z "${KICK_SERVING:-}" ] || return 0
  local started=${STARTED:-0}   # mechanism: no start counted yet is none
  if [ "$started" -eq 0 ] && [ -z "${SETTLED:-}" ]; then settle NOOP "kick: a pass waits on the lock, it starts the queue"
  else say "kick: a pass waits on the lock, the kick stops after $started started and the pass starts the rest"; fi
  dispatch_wake_note "$DIR" yielded
  kick_yielded=1
}

# beside_open -- rc 0 when the pass holding the lock is outside its start phase: $DIR/.beside-open names its
# pid (beside_mark) and that pid is a live fleet-dispatch. A pass opens it once it holds the lock, shuts it
# before its starts (beside_shut) and opens it again after them, held return and adoption, until it ends (main, run).
# Outside its starts a pass starts nothing for minutes (reap 280 to 990 s, triage 35 to 45 s, then judge,
# headroom and snapshots), and passes run back to back, so a kick that stood down there was served by no
# pass: with the window open only past the starts, 369 of 438 closes on 2026-11-28 got "a pass is
# running" and no start within 60 s (ar-5069, ar-6547). A wake while it is shut the pass serves (pass_wake_room, beside_reopen).
# A killed pass's mark names a dead pid.
beside_open() {
  local pid
  pid=$(cat "$DIR/.beside-open" 2>/dev/null) && [[ "$pid" =~ ^[0-9]+$ ]] || return 1
  grep -qa fleet-dispatch "/proc/$pid/cmdline" 2>/dev/null
}

# beside_mark -- open the window (beside_open) for this pass. Writing it needs no .beside: it only lets a kick in.
beside_mark() { [ "$DRY" = 1 ] || printf '%s\n' "$$" > "$DIR/.beside-open"; }

# beside_reopen -- open the window again past the pass's starts (beside_mark), and start a kick when .wake moved
# while it was shut: a kick woken then stood down ("a pass is in its start phase") and the pass's room was read
# before the write, so nothing read that wake until the next writer or pass (ar-7894).
beside_reopen() {
  beside_mark || return 1
  dispatch_wake_unread "$DIR" "${INVOCATION_ID:--}" || return 0   # this pass's own note only
  dispatch_kick_start "$DIR" "a wake landed while this pass was starting"
}

# beside_shut -- close the window before the pass's own starts, under .beside: a kick that read the mark
# finishes its start first, KICK_WAIT_S at most, and none reads it after, so no two starters read the same
# room. Fails when a kick holds .beside past the wait; the mark stays shut either way. The wait is marked
# (pass_wait), so a kick beside the pass runs no further round (ar-6548). The pass's starts read the room
# next, so a shut that holds .beside notes that read in .wake-read (dispatch_wake_note), which beside_reopen
# compares. A shut that gave up on a kick still starting notes nothing: the pass starts nothing, and that
# kick's own note makes its stop rewake for a wake after its last read (code review of ar-7894).
beside_shut() {
  local fd rc=0
  [ "$DRY" != 1 ] && [ -e "$DIR/.beside-open" ] || return 0
  exec {fd}>"$DIR/.beside"
  flock -n "$fd" || pass_wait "$fd" || rc=1
  rm -f "$DIR/.beside-open"
  [ "$rc" = 1 ] || dispatch_wake_note "$DIR" "$(dispatch_wake_mtime "$DIR")"
  exec {fd}>&-
  return "$rc"
}

# pass_wake_room <started> -- a pass's main start loop (start_items under its wake_loop, a local of cmd_run) that
# has used its room reads it again when .wake moved past the read this pass noted (dispatch_wake_note, at
# beside_shut), as the kick that stood down would have: the pace target, the sessions started since the fleet
# state document (its own included) and the run units, at most DISPATCH_PER_PASS a pass. A re-read that starts one notes it; one that fits nothing leaves the wake to beside_reopen's kick. Not
# under a gate (RUN_GATED: its floors start past it) and not in a kick, which reads its own wakes. Sets the
# caller's room to <started> plus what fits now; rc 0 when that is more than <started>. With the room read once
# at the shut, a close during the starts and fill (33 to 324 s of a pass) waited for the next pass: from
# 2026-12-02 to 12-07 "a pass is in its start phase" was the most common kick outcome, 498 of 908 kick lines on
# 12-06 (ar-7893).
pass_wake_room() {
  [ "${wake_loop:-}" = 1 ] && [ "${KICK:-}" != 1 ] && [ "$DRY" != 1 ] && [ "${RUN_GATED:-}" != 1 ] && dispatch_wake_unread "$DIR" "${INVOCATION_ID:--}" || return 1
  (( PER_PASS <= 0 || STARTED < PER_PASS )) || return 1
  local words live gap seen
  seen=$(dispatch_wake_mtime "$DIR"); words=$(head -n 1 "$DIR/.wake" 2>/dev/null | cut -c1-160)
  pace_target
  [ -n "$TOTAL_LIVE" ] || return 1
  fresh_starts
  pass_room
  if (( PER_PASS > 0 && room > PER_PASS - STARTED )); then room=$(( PER_PASS - STARTED )); fi
  [ "$room" -gt 0 ] || { room=$1; return 1; }
  dispatch_wake_note "$DIR" "$seen"
  say "a wake landed during the pass's starts ($words): $room more fit ($TOTAL_LIVE of $TARGET live)"
  room=$(( $1 + room ))
}

# fresh_starts -- add to TOTAL_LIVE the sessions started since the fleet state document was written: it is a
# snapshot, so a burst of kicks would each see the same gap, and a pass would count a slot a kick took
# beside it as free. Read once after pace_target, before any start of the caller's own.
fresh_starts() {
  local since fresh
  since=$(jq -r '.generated_epoch // 0' "$FLEET_STATE_FILE" 2>/dev/null)
  # bounded: a number or flag with a null or zero default
  fresh=$(agent-queue list --json --state running 2>/dev/null | jq -s --argjson s "${since:-0}" \
    '[.[] | select(.mode != "job" and ((.started // "") | sub("\\.[0-9]+"; "") | try fromdateiso8601 catch 0) >= $s)] | length' 2>/dev/null)
  TOTAL_LIVE=$(( TOTAL_LIVE + ${fresh:-0} ))
}

# kick_start -- cmd_kick past its lock: the gates, the room, the starts.
kick_start() {
  local live room gap
  fleet_hosts >/dev/null
  # The dispatch stage's hold (stage_held, stage-hold.sh) starts nothing, as cmd_run reads it.
  ! stage_held dispatch >/dev/null || { settle NOOP "kick: held (agent-hold dispatch), starting nothing"; return 0; }
  # A PR's merge, close or red head is a wake of its own (schedules-sync): its parked session resumes here,
  # within a kick, not at the next timed pass.
  unpark_pr_waits; pass_mark "${KICK_ROUND:-}pr waits"
  # The gates (agent-queue gate --all, a board read) once a kick, in its first round (cmd_kick): a later round
  # starts queue items, which no gate read holds, and a read a round cost 1 to 8 s of each (ar-7539). A failed
  # read (GATES_FAILED) stays failed for the kick; only board-row paths read it, and a kick starts none.
  [ -n "${GATES_LOADED:-}" ] || { load_gates; pass_mark gates; }
  pass_reset
  pace_target
  [ -n "$TOTAL_LIVE" ] || { settle NOOP "kick: live sessions unreadable (the fleet state document is missing or stale), the pass reads it"; return 0; }
  fresh_starts
  pass_mark pace
  pass_room; pass_mark room
  if [ "$room" -le 0 ]; then
    # Sessions under the target with every run unit held (a heavy session holds 2) read as the pace target (ar-6560).
    if [ "$gap" -gt 0 ] && [ "${UNITS_FREE:-1}" -le 0 ]; then
      settle NOOP "kick: run units full ($live of $TARGET held by this runner's sessions, this machine's memory room ${HOLDER_FREE:-unread}; $TOTAL_LIVE of $TARGET sessions live), starting nothing"
    else settle NOOP "kick: at the pace target ($TOTAL_LIVE of $TARGET live), starting nothing"; fi
    return 0
  fi
  local items; items=$(next_items --points); pass_mark queue
  [ -n "$items" ] || { settle NOOP "kick: nothing queued to start"; return 0; }
  SETTLED=''; run_queue "$items" "$room"; local rc=$?
  pass_mark "starts (${STARTED:-0})"
  # The round's outcome lines are run_queue's: a start settles one naming its item, a stop its reason. Only a
  # clean end with neither is settled here, so the unit declares an outcome and agentctl does not read the
  # silent run as STALLED; a summary line after a start or a stop was a second outcome for one round (ar-6548).
  [ "$rc" -ne 0 ] || [ -n "$SETTLED" ] || settle NOOP "kick: started nothing"
  return "$rc"
}

# kick_serves -- rc 0 when round_wait reads a wake beside a round's launches (kick_serve): in a kick that is no dry
# run, not inside a serve (whose own launches are waited plainly; a wake during them is the round's next serve),
# not in a floor's round (FLOOR_QUIET: it starts past the gates on units of its own), with inotifywait on PATH
# (inotify-tools, as inbox-triage's watch on the lease holder).
kick_serves() {
  [ "${KICK:-0}" = 1 ] || return 1   # mechanism: KICK is cmd_kick's own mark, never a setting
  [ "$DRY" != 1 ] && [ -z "${KICK_SERVING:-}" ] || return 1
  [ "${FLOOR_QUIET:-0}" != 1 ] || return 1   # mechanism: a floor's own mark (start_items), never a setting
  (( BASH_VERSINFO[0] * 100 + BASH_VERSINFO[1] >= 501 )) || return 1   # round_wait's wait -n -p is bash 5.1
  command -v inotifywait >/dev/null 2>&1 && return 0
  # inotify-tools is provisioned (installation_scripts/packages.conf), so a host without it is said each round.
  say "kick: no inotifywait (inotify-tools): a wake during a round's launches waits for the round"
  return 1
}

# kick_serve -- round_wait's read of a wake that landed while its round's launches run: the same reads as a kick
# round (kick_start: the dispatch hold, PR waits, pace target, room) and the starts that fit, beside the launches
# rather than after the slowest of them (ar-8458). Each launch still running (round_wait's left, the round's r_*)
# is counted as a pick of this serve's own round: off the room (LAUNCHING_N, pass_room), its units taken again
# from the fresh read, on its account (LAUNCHING_ACCT), the floors and the load gate (start_round_pick,
# pending_load). The round's own items are left out of the queue it picks from, as a failed launch is still queued.
# It names the wake on its first line but leaves it unread (no kick_wake, no dispatch_wake_note): its count is
# conservative (a launch already live is counted twice, which starts fewer) and it may stop on a read it could not
# make, so cmd_kick's next round reads the wake again with the launches done and fills what the serve left, and a
# wake the rounds never reach is the unit's rewake. At most DISPATCH_PER_PASS less the round's starts and launches.
# A serve's launches are waited plainly (KICK_SERVING). rc 1 when this round serves no more: a pass waits on the lock (it ends the
# kick's rounds, which leave the wake unread for the pass or the unit's rewake) or the dispatch hold stands.
kick_serve() {
  local live room gap items i words   # live, gap: pass_room's, kept out of the round's own
  # A launch of the round that already ended is counted (start_round_one) only once round_wait returns: one that
  # worked is live in the fresh read but not in STARTED (ended_ok, the cap), one that failed gives its units back
  # then, so the serve takes them again from the fresh read (round_wait's rcs).
  local slugs='' KICK_SERVING=1 LAUNCHING='' LAUNCHING_ACCT='' LAUNCHING_N=${#left[@]} ended_ok=0 p
  local -A going=()
  local KICK_ROUND="beside the round's launches: " PASS_AT_CAP=${PASS_AT_CAP:-0}   # mechanism: pass_room's own flag, the round keeps its own
  # The round's own per-pass state (pass_reset) is its, not the serve's: a floor the serve reaches sets it.
  local HUMAN_PASS=0 SPRINT_PASS=0 PLAN_PASS=0 RED_PASS=0 CHAIN_PASS=0 RUN_GATED=0 FLOOR_GATE='' QUEUE_HELD='' SHARE_HELD='' NO_ROOM=''
  local -a NO_ROUTE=()
  ! pass_waiting || return 1
  ! stage_held dispatch >/dev/null || return 1
  words=$(head -n 1 "$DIR/.wake" 2>/dev/null | cut -c1-160)
  say "kick: a wake landed during the round's launches, $LAUNCHING_N still launching: reading it beside them${words:+ [wake $words]}"
  # The serve's own outcome lines name the wake it served (settle), so stats --kick times its starts from it.
  local KICK_WAKE=$words
  for p in "${!left[@]}"; do going[${left[$p]}]=1; done
  for i in "${!r_it[@]}"; do
    if [ -n "${going[$i]:-}" ]; then LAUNCHING+="${r_it[i]}"$'\n' LAUNCHING_ACCT+="${r_harness[i]}"$'\t'"${r_acct[i]}"$'\n'
    elif [ "${rcs[i]}" = 0 ]; then ended_ok=$(( ended_ok + 1 )); fi
  done
  for i in "${!r_slug[@]}"; do slugs+=" ${r_slug[i]}"; done
  unpark_pr_waits; pass_mark "${KICK_ROUND}pr waits"
  pace_target
  [ -n "$TOTAL_LIVE" ] || { say "kick: live sessions unreadable, the next round reads them"; return 0; }
  fresh_starts
  pass_room
  local most=$(( PER_PASS - STARTED - LAUNCHING_N - ended_ok ))
  if (( PER_PASS > 0 && room > most )); then room=$most; fi
  for i in "${!r_it[@]}"; do [ -z "${going[$i]:-}" ] && [ "${rcs[i]}" = 0 ] || start_units "${r_it[i]}" "${r_host[i]}" -1; done
  pass_mark "${KICK_ROUND}room"
  [ "$room" -gt 0 ] || { say "kick: no room beside the $LAUNCHING_N launching ($TOTAL_LIVE of $TARGET live)"; return 0; }
  items=$(next_items --points | jq -c --arg s "$slugs" 'select(.slug as $x | ($s | split(" ") | index($x)) == null)')
  [ -n "$items" ] || { say "kick: nothing more queued to start beside the round's launches"; return 0; }
  run_queue "$items" "$room"
  pass_mark "${KICK_ROUND}starts"
  return 0
}

# run_args [flag...] -- the pass's flags, read before the lease, the lock or any start: sets DRY. rc 0 runs the pass,
# 1 answered --help (usage on stdout, nothing started), 2 is an unknown flag (usage on stderr). A flag the pass
# ignored once started a real pass on `run --help` (ar-7189).
run_args() {
  DRY=0
  local a
  for a in "$@"; do
    case "$a" in
      --dry-run) DRY=1 ;;
      -h | --help) usage; return 1 ;;
      *) echo "fleet-dispatch run: unknown flag: $a" >&2; usage 19 >&2; return 2 ;;
    esac
  done
}

cmd_run() {
  local why live room gap
  run_args "$@"; why=$?
  [ "$why" = 0 ] || return $((why == 2 ? 2 : 0))
  fleet_hosts >/dev/null   # once, so each subshell of the pass inherits the roster
  mkdir -p "$DIR"
  exec 9>"$DIR/.lock"
  # A NOOP that never read the gates leaves a standing hold as it is (PROOF_HELD_KEEP, agent-proof.sh).
  # A kick holds it for seconds: the pass waits out KICK_WAIT_S for it, never for another pass.
  flock -n 9 || { [ -e "$DIR/.kick" ] && pass_wait 9; } || { PROOF_HELD_KEEP=1 settle NOOP "another pass is running"; return 0; }
  # A kick that started beside the last pass (cmd_kick) may still be starting: wait for it, as for a kick holding the lock.
  local beside_fd
  exec {beside_fd}>"$DIR/.beside"
  flock -n "$beside_fd" || pass_wait "$beside_fd" || { exec {beside_fd}>&-; flock -u 9; PROOF_HELD_KEEP=1 settle NOOP "a kick is still starting beside the last pass"; return 0; }
  exec {beside_fd}>&-
  # Until its starts a pass starts nothing, so a kick may start beside its reap and triage (beside_open).
  beside_mark

  [ "$DRY" = 1 ] || { cmd_reap; provider_hold_scan; pass_mark scan; }   # the scan reads the runs the reap just closed
  # Once a pass, so each subshell of the pass reads the same gates; after the reap, whose returns
  # write gates onto the rows they un-start (agent-queue return_gates).
  GATES_LOADED=''; load_gates; pass_mark gates
  [ "$DRY" = 1 ] || { pull_closed_after; take_approved_rows; pass_mark pulled; }
  start_jobs; pass_mark jobs
  pass_reset
  [ "$DRY" = 1 ] || { triage_pass; pass_mark triage; }
  beside_shut || { PROOF_HELD_KEEP=1 settle NOOP "a kick is still starting beside this pass"; return 0; }
  # Again: a kick's start beside the reap moved the load and the holds the gates read (ar-6547 /code-review high).
  GATES_LOADED=''; load_gates; pass_mark beside
  pace_target
  [ -z "$TOTAL_LIVE" ] || fresh_starts; pass_mark pace
  [ -n "$TOTAL_LIVE" ] || { settle BLOCKED "live sessions unreadable: the fleet state document ($FLEET_STATE_FILE) is missing or older than $(state_stale_secs) s, or $DISPATCH_RUN_TYPES fails its check, so the pace target cannot be read"; head_skip state; return 0; }
  say "pace target: $TOTAL_LIVE of $TARGET live sessions (the live ones plus the Opus sessions the Claude spend has spare at pace)$NEEDS_NOTE"
  unpark_preempted; unpark_pr_waits
  pass_room; pass_mark room
  # Fresh asks still on the board are queued first, so the preempt and the floors below see them (ar-3471).
  ask_top_up || JUDGE_RC=$ASK_JUDGE_RC JUDGE_WHY=$ASK_JUDGE_WHY; pass_mark asks
  # A full fleet is working, not blocked: NOOP, unless an urgent item or fresh ask may preempt a runner session
  # (preempt_pick); then the pass, past the gate, picks among those (preempt_items) and starts at most one.
  local urgent=''; [ "$room" -gt 0 ] || urgent=$(preempt_items)
  # An urgent item or fresh ask that waits on run units alone, with no runner session to park for it, goes on to
  # the red floor: returning there held every red for a day behind three heavy urgent items (11-13).
  # A start, a park, a hold or an error ends the pass here as before.
  if [ -n "$urgent" ] && [ -z "$(gate)" ]; then
    local before=${STARTED:-0} sf=${START_FAILED:-} urc; PREEMPT_PARKED=0; start_items "$urgent" 1; urc=$?
    [ "$urc" = 0 ] && [ "${STARTED:-0}" -eq "$before" ] && { [ "${PICK_FULL:-0}" = 1 ] && [ "$PREEMPT_PARKED" = 0 ] || launch_failed_only "$before" "$sf"; } || return "$urc"
  fi; pass_mark preempt
  sprint_top_up "$room" || JUDGE_RC=$SPRINT_JUDGE_RC JUDGE_WHY=$SPRINT_JUDGE_WHY
  # Canaries are queued here (canary_top_up) and start in queue order like any item.
  canary_top_up; pass_mark top-ups
  # The side floors start past the target, in this order, before the queue order buries what they hold: each
  # trainee's row and a due batch review (trainee_floor_start, queued or promoted from the board in the same
  # step) and the urgent rows of an open sprint (sprint_floor_start). With room, each start takes one of it,
  # so the pass starts no more than before; a park, a hold or an error ends the pass here.
  local floor_fn frc fbefore
  for floor_fn in trainee_floor_start sprint_floor_start; do
    fbefore=${STARTED:-0}; "$floor_fn"; frc=$?
    case "$frc" in 0 | "$FLOOR_SHUT") ;; *) return "$frc" ;; esac
    if [ "${STARTED:-0}" -gt "$fbefore" ]; then
      unset NEXT_QUEUED; room=$(( room - STARTED + fbefore )); [ "$room" -ge 0 ] || room=0
    fi
  done; pass_mark floors
  if [ "$room" -le 0 ]; then
    local full="$live of $TARGET run units (this machine's memory room ${HOLDER_FREE:-unread})${HOST_ROOM[*]:+, every fleet worker full}"
    [ "$gap" -gt 0 ] || full="$TOTAL_LIVE live sessions, the pace target is $TARGET$NEEDS_NOTE"
    # The red floor goes past a full fleet as it goes past load and the weekly pace: from 11-12 11:40
    # a fleet over its target started no red for 21h while 20 watch reds waited (ar-1531 wants an
    # owner on each the hour it trips). Its own bound, DISPATCH_RED_FLOOR plus one per tripped watch
    # (red_floor_open, read again each start), caps what starts; the run units it lifts here.
    local reds queued='' slots; slots=$(red_floor_slots)
    [ "$PER_PASS" -gt 0 ] && [ "$slots" -gt "$PER_PASS" ] && slots=$PER_PASS
    if [ "$slots" -gt 0 ]; then queued=${NEXT_QUEUED-$(next_items --points)}; reds=$(red_items "$queued"); fi
    if [ "$slots" -gt 0 ] && red_floor_due "$reds"; then
      local rbefore=${STARTED:-0} rsf=${START_FAILED:-} rrc
      UNITS_FREE=$(( slots * 2 )) red_floor_start "$reds" "$slots" "pace target: $full"; rrc=$?
      [ "$rrc" = 0 ] && launch_failed_only "$rbefore" "$rsf" || return "$rrc"
    fi
    # The chain floor is the one other interrupt of a full target (ask wkvV3B): a ready urgent or high plan phase
    # or validate item is the next step of work already started, and chain-lag times its handoff. Canaries, a
    # plan's first phase and idle projects wait their turn in the class mix (plan vast-soaring-prism P3).
    local cslots; cslots=$(chain_floor_slots)
    if [ "$cslots" -gt 0 ]; then
      local cbefore=${STARTED:-0} crc
      [ -n "$queued" ] || queued=${NEXT_QUEUED-$(next_items --points)}
      chain_floor_start "$queued" "$cslots" "pace target: $full"; crc=$?
      case "$crc" in 0 | "$FLOOR_SHUT") ;; *) return "$crc" ;; esac
      [ "${STARTED:-0}" -eq "$cbefore" ] || return 0
    fi
    local before=${STARTED:-0} prc
    # The pace target is Claude's: an item that routes to another source with room starts past it.
    if [ "$gap" -le 0 ]; then
      [ -n "$queued" ] || queued=${NEXT_QUEUED-$(next_items --points)}
      other_source_start "$queued" "pace target: $full"; prc=$?
      case "$prc" in 0 | "$FLOOR_SHUT") ;; *) return "$prc" ;; esac
      [ "${STARTED:-0}" -eq "$before" ] || return 0
    fi
    full_skip "$queued" "$gap"; PROOF_HELD_KEEP=1 settle_board NOOP "at $full, starting nothing"; return 0
  fi
  # The queue comes first; the board tops it up while fewer than DISPATCH_LOW_WATER items are
  # runnable, so the next pass has work before this one runs dry. An item a hold keeps is
  # not runnable, so the pass goes on to the board and promotes rows, the ones the same hold would keep
  # included: a hold stops starts, never the queue. On 2026-11-05 held
  # unity items kept every pass off the board for 7h: the rows filed to fix the hold never started,
  # and 220 rows sat unjudged. Above the low water, a floor still reads the board for its own rows
  # only (low_water_floors).
  local items rc depth want cgap rgap pgaps lw=$DISPATCH_LOW_WATER only='' wake_loop=''; items=${NEXT_QUEUED-$(next_items --points)}
  if [ -n "$items" ]; then
    HELD_FALLS_THROUGH=1 wake_loop=1; run_queue "$items" "$room"; rc=$?; HELD_FALLS_THROUGH=0 wake_loop=''; pass_mark "queue (${STARTED:-0} started)"
    if [ -z "$QUEUE_HELD$SHARE_HELD" ]; then
      [ "$rc" -eq 0 ] && [ "$RUN_GATED" = 0 ] || return "$rc"
      depth=$(queue_depth)
      if [ "$depth" -lt "$lw" ]; then
        say "runnable $depth is under the low water $lw, topping the queue up from the board"
      else
        rgap=$(class_gap requested requested); cgap=$(class_gap cleanup cleanup); pgaps=$(project_gaps)
        only=$(low_water_floors "$rgap" "$cgap" "$pgaps"); [ -n "$only" ] || return 0
      fi
    fi
  fi
  # Every gate: presence is none of them, here or away.
  why=$(gate)
  if [ -n "$why" ]; then
    PROOF_HELD_KEEP=1 settle_board NOOP "$why, starting nothing"
    [ "$DRY" = 1 ] || return 0
  fi
  room=$(( room > STARTED ? room - STARTED : 0 ))
  # Promote to the low water, or to the units this pass can start if that is more.
  want=$(( lw - ${depth:-0} )); [ "$want" -gt "$room" ] || want=$room
  if [ -n "$only" ]; then
    want=0
    [[ " $only " != *" requested "* ]] || want=$rgap
    [[ " $only " != *" cleanup "* ]] || want=$(( want + cgap ))
    want=$(( want + $(awk '{ n += $1 } END { print n + 0 }' <<<"$pgaps") ))
  fi
  # Committed rows go too, ahead of the floors' and the low water's picks (fill_day).
  { fill_day "$want" "$only" committed && backfill_fill "$want" "$only" "$why"; } || { settle FAILED "$(judge_failed)"; return 1; }; pass_mark fill
  if [ "$DRY" = 1 ]; then [ "$FILLED" -gt 0 ] || settle_board NOOP "no row qualifies this pass${FLOOR_SHORT:+; $FLOOR_SHORT}"; return 0; fi
  [ "$room" -gt 0 ] || return 0
  local let_go; let_go=$(share_let_go "$only" "$FILLED") || return 0
  # Past the gates already: what fill promoted starts now, through the same start as any item.
  items=$(next_items --points)
  [ -n "$items" ] || { settle_board NOOP "no row qualifies this pass${FILL_HELD:+; the fill held: $FILL_HELD}${FLOOR_SHORT:+; $FLOOR_SHORT}"; return 0; }
  wake_loop=1; SHARE_LET_GO=$let_go start_items "$(pass_order "$items")" "$room"   # the one unfiltered start the project share cap may let go in
}

# share_let_go <floors> <promoted> -> 1 when the project share cap may let go for the pass's start, 0 when
# it may not, and fails when the pass has nothing new to start. Committed rows alone brought a pass over
# the low water here: run_queue already ran the queue, so with nothing promoted there is nothing new to
# start, and the share cap does not let go for them. A project floor (`project:<name>`) counts as
# gated here: its rows are product rows like any committed one, so it lets go of nothing either.
share_let_go() {
  local f rest=''
  for f in $1; do [[ "$f" == project:* ]] || rest="${rest:+$rest }$f"; done
  [ "$rest" = gated ] || { echo 1; return 0; }
  [ "$2" -gt 0 ] || return 1
  echo 0
}

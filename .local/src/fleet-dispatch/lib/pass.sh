# shellcheck shell=bash
# fleet-dispatch lib/pass.sh: The pass loop itself: the run and kick verbs, their lock, wake, timing marks and settle record (run, kick), and two of its steps, the provider-hold scan and the canary top-up.
# Function definitions only; the entry point sources it (docs/architecture.md "Fleet code").

# held_short <why> -> the pass's reason without what the Stopped line says elsewhere: the pass's
# notes ahead of its gate (tier-3 and plan counts, a judge that could not judge), the item that
# waits, the run-out forecast and the parentheses. pass_gate is its one other caller: the pass record
# (passes.jsonl) holds the result, so fleet-bench never strips these notes itself (ar-5022).
# A reason that is all notes, or one the store cannot read (warned), stays whole: never an empty gate, which passes.jsonl reads as a start.
held_short() {
  [ -n "$1" ] || return 0
  local s; s=$(dispatch_store held-short "$1") || { warn "held_short: fleet-dispatch store held-short failed (a stale fleet binary?)"; s=''; }
  echo "${s:-$1}"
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
  sed -E 's/^queue item [^ ]+ waits: //; s/^(cluster) for [^:]*:/\1:/; s/;.*//; s/:.*//; s/[0-9]+/N/g' <<<"$g" | cut -c1-60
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
  # each close to the kick that read it (ar-6548), and the epoch the kick began (cmd_kick), so stats --kick
  # splits a start's lag into the wait before the kick and the kick itself (ar-9151).
  if [ "${KICK:-0}" = 1 ]; then
    case "$2" in kick:*) ;; *) set -- "$1" "kick: $2" ;; esac
    [ -z "${KICK_WAKE:-}" ] || set -- "$1" "$2${KICK_BEGIN:+ [kick $KICK_BEGIN]} [wake $KICK_WAKE]"
  fi
  say "$2"; SETTLED=$1
  [ "$DRY" = 0 ] || { pass_clear; return 0; }
  # A kick is no pass: its outcome is its own unit's (fleet-dispatch-kick), never fleet-dispatch's, which
  # would set the hold and the liveness proof of the pass that reads the whole fleet (KICK, cmd_kick).
  # Run by hand it has no unit and publishes nothing (proof_runner_outcome). The unit's own outcome keeps
  # agentctl from reading a run that said nothing as STALLED. Its start (WORKED), by hand too, still ends the
  # pass's standing hold, as a pass's start does (agent-proof.sh), so the Stopped line never counts through it.
  # shellcheck source=/dev/null
  . "$HOME/.local/lib/agent-proof.sh" 2>/dev/null || { pass_clear; return 0; }
  if [ "${KICK:-0}" = 0 ]; then
    proof_outcome fleet-dispatch "$1" "$2" 2>/dev/null || true
    pass_record "$1" "$2"
  else
    proof_runner_outcome "$1" "$2" 2>/dev/null || true
    [ "$1" != WORKED ] || proof_hold_end fleet-dispatch
    pass_clear
  fi
}

# pass_record <outcome> <why> -- the outcome a pass publishes, one JSON line in passes.jsonl beside activity.log
# (one for each activity.log outcome line: a pass that starts N items publishes N WORKED, and an under-used
# line after them with started 0): {ts, outcome, gate, started, floor, paced}. gate is the reason a pass that started nothing gives (pass_gate; empty
# for a start, "a start failed" for a failed one: PASS_GATE names it), started the starts that outcome made (0 or 1),
# floor whether a start went past a pace floor and paced whether Claude had no room beside a start (a start routed off
# Claude while no account had room, or one past an account's pace: PASS_STARTED, PASS_FLOOR, PASS_PACED, set where the start settles).
# fleet-bench pipeline_json reads this, never the log's words (ar-5022). Cleared for the next pass.
pass_record() {
  local dir gate
  dir="$(proof_state_dir)/fleet-dispatch"
  gate=''; [ "$1" = WORKED ] || gate=${PASS_GATE:-$(pass_gate "$2")}
  mkdir -p "$dir" 2>/dev/null &&
    # bounded: a number or flag with a null or zero default
    jq -cn --arg ts "$(date -Is)" --arg o "$1" --arg g "$gate" --argjson n "${PASS_STARTED:-0}" --argjson f "${PASS_FLOOR:-0}" --arg p "${PASS_PACED-}" \
      '{ts: $ts, outcome: $o, gate: $g, started: $n, floor: ($f == 1), paced: ($p == "1")}' >> "$dir/passes.jsonl" 2>/dev/null || true
  pass_clear
}

# pass_clear -- clear what a start set for its pass record (pass_record), once an outcome settles.
pass_clear() { PASS_GATE='' PASS_STARTED=0 PASS_FLOOR=0 PASS_PACED=0; }

# room_record <active items json> <room> [<room before the launches>] -- one line in room.jsonl beside passes.jsonl a real room read (pass_room):
# {ts, runnable, room, live, target, wake}. runnable counts the queued items nothing holds (RUNNABLE_JQ), room the
# starts that fit a runnable item (room_fits: free units and workers, up to the target) and that the read's own picks
# did not hold (room_flush), live and target are the pace's (TOTAL_LIVE, TARGET), wake the epoch of the wake a kick
# round serves (KICK_WAKE), else null. Room is null when it is 0 only because the launches of the round a kick serves
# beside took a room that fit items (the third argument, set only with launches): such a read is no read of the room,
# and its launching items still count as runnable. fleet-bench close_to_start_p90_s reads it: was a start owed after a close
# (ar-8065). The line is built at the read, its ts the read's, and written once the read's picks are known
# (room_line, room_flush). A dry run or an unread queue writes nothing. Sets the caller's locals room_line and
# room_picks (main declares them per verb).
room_record() {
  room_flush
  [ "$DRY" != 1 ] && [ -n "$1" ] && [[ "${2:-}" =~ ^[0-9]+$ ]] && [ -n "${TOTAL_LIVE:-}" ] && [ -n "${TARGET:-}" ] || return 0
  [ "$2" = 0 ] && [ "${3:-0}" -gt 0 ] && [ "$(room_fits "$1" "$3")" -gt 0 ] && set -- "$1" null
  local ts wake=null
  printf -v ts '%(%Y-%m-%dT%H:%M:%S%z)T' -1
  [ "${KICK:-}" = 1 ] && [[ "${KICK_WAKE%% *}" =~ ^[0-9]+$ ]] && wake=${KICK_WAKE%% *}
  # bounded: room, live, target and wake are numbers; the items come on stdin
  room_line=$(jq -sc --arg ts "$ts" --argjson m "$2" --argjson l "$TOTAL_LIVE" --argjson g "$TARGET" --argjson w "$wake" \
    "$RUNNABLE_JQ"'{ts: $ts, runnable: (map(select(.state == "queued" and runnable)) | length),
      room: $m, live: $l, target: $g, wake: $w}' <<<"$1" 2>/dev/null) || room_line=''
  room_picks=0
}

# room_flush [rc] -- write the pending room line (room_record), its room capped at the items the read's picks readied
# (room_picks, round_picks: start_item_prep's rc 0, a launch that then failed included). room_fits counts the units
# free, not pick_item's and start_item_prep's holds (a red cluster, no checkout here, the run-units
# reserve, the gate, no account room), so a read whose every runnable item was held owed no start: from
# 2026-12-11 to 12-15 the kick log named such a hold on 470 reads, and their room lines read room 2 to 79 while
# nothing could start, about half of close_to_start_p90_s's 1556 s (ar-9861). A read stopped by a fault or a yield
# (a nonzero rc: usage unreadable, a run of failed launches, a kick yielding to a pass, a stopped pass) owed what fit.
# Called by the next room read, the end of a run or kick (main) and a stopped pass (pass_stopped). Past twice
# DISPATCH_ROOM_KEEP lines a timed pass keeps the newest DISPATCH_ROOM_KEEP.
room_flush() {
  [ -n "${room_line:-}" ] || return 0
  local line=$room_line p=${room_picks:-0} f; room_line=''
  [ "${1:-0}" = 0 ] || p=null   # a fault: no cap
  declare -F proof_state_dir >/dev/null || . "$HOME/.local/lib/agent-proof.sh" 2>/dev/null || return 0   # loaded lazily, as settle does
  f="$(proof_state_dir)/fleet-dispatch/room.jsonl"
  [ -d "${f%/*}" ] || mkdir -p "${f%/*}" 2>/dev/null &&
    jq -c --argjson p "$p" 'if $p == null then . else .room = ([.room, $p] | min) end' <<<"$line" >> "$f" 2>/dev/null || return 0   # bounded: p is a number or null
  [ "${KICK:-}" = 1 ] && return 0   # the trim runs on timed passes, off the kick path
  [ "$(wc -l < "$f")" -le $(( DISPATCH_ROOM_KEEP * 2 )) ] ||
    { tail -n "$DISPATCH_ROOM_KEEP" "$f" > "$f.$$" && mv -f "$f.$$" "$f"; } || rm -f "$f.$$"
}

# room_fits <active items json> <room> -> room, capped at the starts the runnable items (RUNNABLE_JQ) make now: each
# item takes its run units (weight_units) from the first place that takes it and has them left, a worker host_takers
# names whose host_why is clear (its host_free), else this machine's UNITS_FREE for an item it runs (here_runs).
# A worker's free unit is no start for an item that stays here by design (host_agent: stacked, red, cloud-ok) or on
# a harness it does not run. On 2026-12-08 room.jsonl read room 22 to 33 while razer-laptop's units were full and
# every runnable item was stacked, so close_to_start_p90_s counted starts no pass could make (ar-4935). The places
# are asked once per project, run units, cluster login and harness (host_agent, which says what stays here); it stops
# at room or when no place has a unit left. A queue jq cannot read leaves room as it was.
room_fits() {
  local rows slug w p key it need place n=0 left; local -A places=() budget=()
  local ACCT_ROWS='' ACCT_DIR='' ACCT_WHY='' ACCT_PAST_PACE=0 ACCT_RC=0 HOST_AGENT_IT='' HOST_AGENT_IS=''
  # A kick reads claude-acct's room once for its room_fits, kept in a file (this runs in a subshell): a later round's fits are telemetry (room.jsonl), not a start.
  local kept; kept=$(kick_cache acct-room)
  [ -z "$kept" ] || [ ! -s "$kept" ] || ACCT_ROWS=$(<"$kept")
  [ "$2" -gt 0 ] || { echo 0; return 0; }
  rows=$(jq -r "$RUNNABLE_JQ"'select(.state == "queued" and runnable) | "\(.slug) \(.weight // "light") \(.project)"' <<<"$1" 2>/dev/null) ||
    { echo "$2"; return 0; }
  [ -z "$rows" ] || acct_room || ACCT_RC=$?   # once for every item's route (host_agent), as unplaced reads it: unread, each item read it, 1 s each
  [ -z "$kept" ] || [ -z "$ACCT_ROWS" ] || [ -s "$kept" ] || printf '%s' "$ACCT_ROWS" >"$kept"
  budget[.]=$(( UNITS_FREE > 0 ? UNITS_FREE : 0 )); left=${budget[.]}
  for place in "${!HOST_ROOM[@]}"; do budget[$place]=$(host_free "$place"); left=$(( left + ${budget[$place]} )); done
  while read -r slug w p; do
    [ -n "$slug" ] && [ "$n" -lt "$2" ] && [ "$left" -gt 0 ] || break
    it=$(jq -cn --arg s "$slug" 'first(inputs | select(.slug == $s))' <<<"$1")
    need=$(weight_units "$w")
    HOST_AGENT_IT='' HOST_AGENT_IS=$(host_agent "$it"); HOST_AGENT_IT=$it   # read once: host_takers asks it again
    key="$p $need $(cluster_login_item "$it" && echo cluster) $(fleet_ssh_item "$it" && echo fleetssh) $(dispatch_store item-tag needs:workflow-scope <<<"$it" && echo workflow) $(dispatch_store item-tag needs:lease <<<"$it" && echo lease) $HOST_AGENT_IS"
    [ -n "${places[$key]+set}" ] || places[$key]=$(for place in $(host_takers "$it"); do
        [ -n "${HOST_PROBE[$place]:-}" ] && [ -z "$(host_why "$place" "$need")" ] && echo "$place"; done; here_runs "$it" && echo .; true)
    for place in ${places[$key]}; do
      [ "${budget[$place]:-0}" -ge "$need" ] || continue
      budget[$place]=$(( ${budget[$place]} - need )); left=$(( left - need )); n=$(( n + 1 )); break
    done
  done <<<"$rows"
  echo "$n"
}

# settle_board <outcome> <why> -- settle a pass on its board step. A pass that came here past held
# queue items and starts nothing is BLOCKED by the hold, never a NOOP that dashboards read as green.
settle_board() {
  if [ "${STARTED:-0}" -gt 0 ] && [ "$1" = NOOP ]; then say "$2"   # the pass already published WORKED
  elif [ -n "${QUEUE_HELD:-}" ] && [ "$1" = NOOP ]; then settle BLOCKED "$QUEUE_HELD; $2"
  elif [ -n "${CHECKOUT_HELD:-}" ] && [ "$1" = NOOP ]; then settle NOOP "$CHECKOUT_HELD; $2"; else settle "$@"; fi
}

# triage_pass: reds become rows and red items before the pass counts its room, so a fix queued here
# starts this pass. The guards live in fleet-triage. A failure is named in the outcome, never stops the pass.
# It reports under fleet-bench's own name: under this unit's AGENTCTL_NAME its NOOP or WORKED became
# this pass's, and ended a standing hold (held_since) at the top of every pass.
triage_pass() {
  local out line
  out=$(AGENTCTL_NAME=fleet-bench fleet-triage triage 2>&1) || TRIAGE_FAILED=$(tail -n 1 <<<"$out" | cut -c1-100)
  # The lines that name a row's key (a hold, an outbox send, a failed add, a row-less watch or alert) go to this log, so a
  # red that got no row or item shows by its key here (ar-8684: playground-nightly named in no log). fleet-bench says every
  # line of its own under its SAY_PREFIX, which comes off first, and a failed write is kept with the notes error above it
  # (ar-10755: 17 "board write failed" passes named their keys but never why, since no line ever matched the anchor).
  while IFS= read -r line; do say "triage: ${line#triage: }"; done < <(sed -E 's/^fleet-bench: //' <<<"$out" | grep -E '^(check\(|triage: |add failed for |edit failed for |board write failed for |could not (drop|reopen)|Error: )' | cut -c1-200 | awk 'NR<=40')
}

# pass_mark <step> -- add "<step> <s>s", the seconds since the last mark, to PASS_TIMES; main says the
# whole line when the pass ends, so a slow pass names its slow step (ar-4911: 6 to 16 min a pass). room_reads_said: a starts step's label names the room input reads of claude-acct its rounds made (room_reads, start_round_pick; its caller clears it), so it says whether a round's picks shared one (ar-10060).
pass_mark() { PASS_TIMES+="${PASS_TIMES:+, }$1 $(( SECONDS - ${PASS_MARK:-0} ))s"; PASS_MARK=$SECONDS; }
# room_part <part> -- add "<part> <s>s", the seconds since the last room mark, to the parts of pass_room's read (its locals
# parts and t0, which this reads by dynamic scope), to one decimal: the kick steps line says them in its room step
# (room_said), since the step was 14 s at p50 and nothing said which of its reads took them (ar-10364).
room_part() {
  local t=${EPOCHREALTIME//[^0-9]/} d   # the digits only: a locale's decimal comma reads as the point
  d=$(( t > t0 ? t - t0 : 0 ))   # a clock step back reads as no time
  parts+="${parts:+; }$1 $(( d / 1000000 )).$(( d / 100000 % 10 ))s"; t0=$t
}
room_said() { [ -z "${room_parts:-}" ] || printf ' (%s)' "$room_parts"; }
room_reads_said() { awk 'NF { n++; s += $1 } END { if (n) printf ", %d room input read%s %.2fs", n, (n > 1 ? "s" : ""), s }' <<<"${room_reads:-}"; }

# pass_steps_record <stopped 0|1> [held] -- one {ts, host, secs, stopped, steps, open, outcome, gate, started, held} line for a real
# pass in PASS_STEPS_LOG, the last PASS_STEPS_KEEP kept: its pass_mark steps, and `open` the seconds since the last mark,
# the step still running when systemd stopped it. outcome and gate are those of the pass's last passes.jsonl line
# (pass_record), null for a stopped pass or one that settled nothing (a run is one pass a process, so SETTLED set says this
# pass wrote that line), started its starts, held <held>, its headroom's held_by (what it held among the runnable items, by
# gate id and cause; null for a stopped pass or one whose headroom did not write). The journal holds the same words, but only on the lease holder; this file
# syncs with the store, so any machine reads why a pass ran long (ar-8757: passes hit the unit's 30 min, and no worker
# could read which step) and how the holder's last pass ended (the dispatch node, hub-core pass_health, ar-10155).
pass_steps_record() {
  local line last='' n=${STARTED:-0}   # mechanism: no start counted yet is none
  [ "$1" = 1 ] || [ -z "${SETTLED:-}" ] || last=$(tail -n 1 "$(proof_state_dir)/fleet-dispatch/passes.jsonl" 2>/dev/null)
  # bounded: a 0 or 1 flag, three counts and one passes.jsonl line
  line=$(jq -cn --arg ts "$(date -Is)" --arg h "${FLEET_HOST:-}" --argjson s "$SECONDS" --argjson k "$1" --arg st "$PASS_TIMES" --argjson o "$(( SECONDS - PASS_MARK ))" --arg last "$last" --argjson n "$n" --arg held "${2:-}" \
    '(($last | fromjson? | objects) // {}) as $p | {ts: $ts, host: $h, secs: $s, stopped: ($k == 1), steps: $st, open: $o, outcome: $p.outcome, gate: $p.gate, started: $n, held: (($held | fromjson? | arrays) // null)}') || return 0
  { tail -n "$(( PASS_STEPS_KEEP - 1 ))" "$PASS_STEPS_LOG" 2>/dev/null; printf '%s\n' "$line"; } > "$PASS_STEPS_LOG.$$" && mv -f "$PASS_STEPS_LOG.$$" "$PASS_STEPS_LOG" || rm -f "$PASS_STEPS_LOG.$$"
}

# pass_steps_cut -> how many of the newest PASS_STEPS_LOG passes in a row were stopped having started nothing (0 with
# none or no log; a line from before `started` was recorded ends the run): stats publishes it as passes_cut.
pass_steps_cut() { dispatch_store steps-cut --file "$PASS_STEPS_LOG" 2>/dev/null || echo 0; }

# pass_steps_end <ran> [held] -- the end of a pass: the TERM trap off, so a stop now records no finished pass as stopped, and for a
# pass that ran (<ran> non-empty) the pass steps line said and, unless dry, recorded.
pass_steps_end() {
  signal_exit TERM
  [ -n "$1" ] || return 0
  say "pass steps: $PASS_TIMES; ${SECONDS}s in all"
  [ "$DRY" = 1 ] || pass_steps_record 0 "${2:-}"
}

# pass_stopped -- a real pass's TERM trap (main; cmd_run arms it once it holds the lock): the unit's RuntimeMaxSec stops a
# pass that runs past it, and the pass steps line is said only at the end, so a stopped pass named no step. It says how far
# it got, records it, exits 143.
pass_stopped() {
  signal_exit TERM
  room_flush 143   # stopped mid-read: what its picks would have done is unknown, so what fit stays owed
  [ -z "${PICK_SHARE:-}" ] || rm -rf "$PICK_SHARE"   # stopped in a round's picks: its share (start_round_pick)
  say "pass stopped after ${SECONDS}s, $(( SECONDS - PASS_MARK ))s into the step after: ${PASS_TIMES:-no step done}"
  pass_steps_record 1
  pass_cut_page
  exit 143
}

# pass_cut_page -- the second pass in a row stopped having started nothing (pass_steps_cut, the hub's passes_cut) pages the
# human high, once a streak (the third and later do not): two such passes are about an hour in which the queue did not
# move, and the hub's red line alone reached nobody (ctl-hel1, 2026-12-17: 205 items queued, 0 started for hours, ar-10187).
# The page names the holder, its slowest step and the pin back to another lease home, the one move only the human makes.
pass_cut_page() {
  [ "$(pass_steps_cut)" = 2 ] || return 0
  local h=${FLEET_HOST:-$(hostname -s)} home since
  home=$(fleet-lease homes 2>/dev/null | grep -m 1 -vxF -- "$h")   # the usual pin first, this holder left out
  since=$(jq -rs '.[-2].ts // empty' "$PASS_STEPS_LOG" 2>/dev/null)   # the first pass of the streak
  [ -z "$since" ] || since=$(date -d "$since" +%H:%M 2>/dev/null)
  # unbounded here: the record is already written, and the unit's stop timeout ends a hung send
  agent-notify -p high -d dispatch-passes-cut -t "Dispatch is stuck on $h: 2 passes in a row stopped" \
    "Nothing has started${since:+ since $since}: each pass hit its deadline. This one ran ${SECONDS}s, slowest step $(dispatch_store slowest --times "$PASS_TIMES" --open "$(( SECONDS - PASS_MARK ))").${home:+ Move the lease: fleet-lease pin $home}" || :
}

# pass_reset -- the per-pass state a `run` pass and a `kick` start from.
pass_reset() {
  HUMAN_PASS=0 PLANS_STARTED=''
  QUEUE_HELD='' CHECKOUT_HELD='' PREEMPTED=0 STARTED=0 RUN_GATED=0 GATEWAY_READ=0 JUDGE_RC= JUDGE_WHY= TRIAGE_FAILED= NO_ROOM=
  NO_ROUTE=(); unset NEXT_QUEUED   # the pass's one read of the queue (pass_queue), even to nothing
}

# pass_room -- how many sessions a pass may start now. Sets the caller's locals live (this machine's
# run units), gap (the pace target less every live session) and room (the starts that fit);
# also UNITS_FREE, HOLDER_FREE (own_room). Read after pace_target. Every count in it shares one queue read
# (ACTIVE_SNAP, active_items) and one answer per worker session (SESSION_SNAP, room_sessions): each count read its
# own, 6 or 7 queue reads of about 0.85 s and an ssh per worker session per count, 10 to 19 s of every kick round
# (ar-7539). Both are its locals, so no start reads them; a failed queue read leaves each count to read its own.
pass_room() {
  local ACTIVE_SNAP runs key rc remote took fits parts='' t0=${EPOCHREALTIME//[^0-9]/}; local -A SESSION_SNAP=()
  if ACTIVE_SNAP=$(active_items); then
    room_part active_items
    while read -r key rc; do SESSION_SNAP[$key]=$rc; done < <(room_sessions "$ACTIVE_SNAP")
    room_part room_sessions
  else unset ACTIVE_SNAP; room_part active_items; fi
  runs=$(live_runs); room_part live_runs
  live=$(units_on '' <<<"$runs")
  probe_hosts; room_part probe_hosts
  # The target counts every live session, hand starts too. At it no unit is free, so only an urgent item or
  # fresh ask that parks a runner session for itself starts (preempt_pick): the total stays where it is.
  gap=$(( TARGET - TOTAL_LIVE )); [ "$gap" -gt 0 ] || gap=0
  own_room "$live" "$gap"; room_part own_room
  # Room is this machine's units plus every placed worker's that takes a session now (workers_free).
  remote=$(workers_free); room_part workers_free
  room=$(( (UNITS_FREE > 0 ? UNITS_FREE : 0) + remote ))
  [ "$room" -le "$gap" ] || room=$gap
  # A kick's serve beside its round's launches (kick_serve): a launch still running is in no read yet, or in some of
  # them, so it comes off the room whole (fresh_starts leaves a started one out of the live count). A read whose room
  # they took whole is no read of the room: room_record writes it room null, so close_to_start_p90_s skips it where a
  # room 0 would end the closes the earlier read owed, their starts still to land (ar-9918: 63 of 270 closes).
  took=$room; room=$(( room - ${LAUNCHING_N:-0} )); [ "$room" -ge 0 ] || room=0   # mechanism: no serve is none launching
  if [ "$DRY" != 1 ] && [ -n "${ACTIVE_SNAP:-}" ] && [ -n "${TOTAL_LIVE:-}" ] && [ -n "${TARGET:-}" ]; then
    fits=$(room_fits "$ACTIVE_SNAP" "$room"); room_part room_fits
    room_record "$ACTIVE_SNAP" "$fits" "$(( ${LAUNCHING_N:-0} > 0 ? took : 0 ))"; room_part room_record   # mechanism: the null check runs only beside launches
  fi
  room_parts=$parts
  return 0
}

# serve_events -- what the queue asked for since the last read (agent-queue events --take, each once): a start of a
# queued item (an add the human waits on, agent-queue start) or a pull of the rows behind a row whose item closed ok
# (cmd_pull_after). Each runs as its own fleet-dispatch, as a hand start does: past the pace target, beside a pass
# in its start phase, and in no global of this one. A failed start leaves its item queued, and a failed pull its rows
# on the board, for a pass. Under the dispatch hold a start is dropped, as the add itself would have (dispatch_held); a pull still
# queues its rows.
serve_events() {
  local evs kind id only
  evs=$(agent-queue events --take) || { say "agent-queue events failed, so a start or pull it was asked for waits for a pass"; return 0; }
  [ -n "$evs" ] || return 0
  while IFS=$'\t' read -r -u 3 kind id only; do
    case "$kind" in
      start)
        ! stage_held dispatch >/dev/null || { logline "start of $id asked under the dispatch hold: it stays queued"; continue; }
        "$SPLIT_BIN/fleet-dispatch" start --item "$id" </dev/null 3<&- 9>&- || logline "start of $id asked by agent-queue exited $?: a pass starts it if it is still queued" ;;
      pull) "$SPLIT_BIN/fleet-dispatch" pull-after ${only:+"--$only"} "$id" </dev/null 3<&- 9>&- || logline "pull-after $id asked by agent-queue exited $?: a pass promotes the rows after it" ;;
      *) say "agent-queue events: no such event: $kind $id" ;;
    esac
  done 3<<<"$evs"
}

# cmd_kick -- the fast path an event runs: start what is already queued against the room, all of it at once (start_items).
# The same gates, pace target and start as a pass (load_gates, pass_room, run_queue), over the queue as it
# stands: no reap, triage, judge, board fill or floor, which the timed `run` keeps. A pass holding the lock
# covers the event only in its start phase (its starts, held return and PR adoption, which move queue
# items), so the kick stands down then and the pass serves its wake (pass_wake_room, beside_reopen); before and after
# it (beside_open) the kick starts alongside it. It publishes no outcome (settle, KICK).
cmd_kick() {
  KICK=1 DRY=0
  local KICK_BEGIN=$EPOCHSECONDS   # every line this kick settles names it (settle, ar-9151)
  mkdir -p "$DIR"
  kick_wake   # before the lock, so a stand-down names the wake it leaves to the pass
  serve_events   # before the lock too: what the queue asked for waits on no pass
  exec 9>"$DIR/.lock"
  local locked=1
  if ! flock -n 9; then
    # A kick beside a pass holds .beside while it starts, taken before the mark is read: one kick at a time,
    # and the next pass waits on it before its starts (beside_shut), so no two starters read the same room (ar-5773 /code-review high).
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
  rm -f "$(kick_cache live)" "$(kick_cache acct-room)"   # what this kick's reads keep for its later rounds (kick_cache)
  for ((round = 0; round < rounds; round++)); do
    KICK_ROUND=""; [ "$round" = 0 ] || { KICK_ROUND="round $((round + 1)): "; kick_wake; serve_events; }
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
  # The workers' reasons from this kick's newest probe: written only at a pass's end, a cleared store conflict stayed
  # on the bar for a whole 23-minute pass (2026-12-06, ar-7915). Beside a pass too, whose own write may be half an hour
  # off (ar-8793): each write is its own temp file moved over the last, so two writers never tear it. With no round
  # that probed, the pass's write covers it. The 7-day failure rates are the last snapshot's (--kick): a fresh one is
  # a queue read of a week of done items on every kick. Beside a pass the starts are done, so .beside is let go
  # first: the next pass and kick wait on it, never on this write.
  if [ ${#HOST_PROBE[@]} -gt 0 ]; then
    [ "$locked" = 1 ] || exec {beside_fd}>&-
    hosts_write --kick || true; pass_mark hosts
  fi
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

# early_promote -- the one promote: every row the board offers is judged and queued, requested rows first (RANK_JQ), so the
# preempt and the queue pass see an ask or a sprint row this pass whatever the pace target or a gate holds (ar-3471, ar-3816).
# A failing judge keeps its JUDGE_RC and JUDGE_WHY for the settle after the queue pass: the starts go on, and the judge is
# called once. EARLY_RC is fill_day's, EARLY_FILLED its count.
early_promote() {
  [ "$DRY" = 1 ] || sync_sprint_tags
  fill_day; EARLY_RC=$? EARLY_FILLED=$FILLED
  [ "$FILLED" = 0 ] || [ "$DRY" = 1 ] || say "promoted $FILLED row(s) ahead of the queue pass"
  # The promote's own item-added wakes landed after beside_shut noted .wake: the queue pass reads those items, so
  # note them read, or beside_reopen starts a kick for wakes this pass already served.
  [ "$DRY" = 1 ] || dispatch_wake_note "$DIR" "$(dispatch_wake_mtime "$DIR")"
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
# state document (its own included) and the run units. A re-read that starts one notes it; one that fits nothing leaves the wake to beside_reopen's kick. Not
# under a gate (RUN_GATED: its floors start past it) and not in a kick, which reads its own wakes. Sets the
# caller's room to <started> plus what fits now; rc 0 when that is more than <started>. With the room read once
# at the shut, a close during the starts and fill (33 to 324 s of a pass) waited for the next pass: from
# 2026-12-02 to 12-07 "a pass is in its start phase" was the most common kick outcome, 498 of 908 kick lines on
# 12-06 (ar-7893).
pass_wake_room() {
  [ "${wake_loop:-}" = 1 ] && [ "${KICK:-}" != 1 ] && [ "$DRY" != 1 ] && [ "${RUN_GATED:-}" != 1 ] && dispatch_wake_unread "$DIR" "${INVOCATION_ID:--}" || return 1
  local words live gap seen
  seen=$(dispatch_wake_mtime "$DIR"); words=$(head -n 1 "$DIR/.wake" 2>/dev/null | cut -c1-160)
  pace_target
  [ -n "$TOTAL_LIVE" ] || return 1
  fresh_starts
  pass_room
  [ "$room" -gt 0 ] || { room=$1; return 1; }
  dispatch_wake_note "$DIR" "$seen"
  say "a wake landed during the pass's starts ($words): $room more fit ($TOTAL_LIVE of $TARGET live)"
  room=$(( $1 + room ))
}

# fresh_starts -- add to TOTAL_LIVE the sessions started since the fleet state document was written: it is a
# snapshot, so a burst of kicks would each see the same gap, and a pass would count a slot a kick took
# beside it as free. Read once after pace_target, before any start of the caller's own. <slug>... are left out:
# kick_serve's launches still running, which LAUNCHING_N counts whole, so one already moved to running is not both.
fresh_starts() {
  local since fresh
  since=$(jq -r '.generated_epoch // 0' "$FLEET_STATE_FILE" 2>/dev/null)
  # bounded: a number or flag with a null or zero default
  fresh=$(agent-queue list --json --state running 2>/dev/null | jq -s --argjson s "${since:-0}" --arg skip "$(printf ' %s' "$@") " \
    '[.[] | select(.mode != "job" and ((.started // "") | sub("\\.[0-9]+"; "") | try fromdateiso8601 catch 0) >= $s
      and ((" \(.slug) " as $k | $skip | index($k)) == null))] | length' 2>/dev/null)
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
  pass_room; pass_mark "room$(room_said)"
  if [ "$room" -le 0 ]; then
    # Sessions under the target with every run unit held (a heavy session holds 2) read as the pace target (ar-6560).
    if [ "$gap" -gt 0 ] && [ "${UNITS_FREE:-1}" -le 0 ]; then
      settle NOOP "kick: run units full ($live of $TARGET held by this runner's sessions, this machine's memory room ${HOLDER_FREE:-unread}; $TOTAL_LIVE of $TARGET sessions live), starting nothing"
    else settle NOOP "kick: at the pace target ($TOTAL_LIVE of $TARGET live), starting nothing"; fi
    return 0
  fi
  # The wake file as this queue read finds it: round_wait serves only a wake after it (ar-8458).
  local queue_seen; queue_seen=$(dispatch_wake_mtime "$DIR")
  local items; items=$(next_items --points) || { settle FAILED "kick: the queue's runnable items could not be read"; return 1; }; pass_mark queue
  [ -n "$items" ] || { settle NOOP "kick: nothing queued to start"; return 0; }
  SETTLED=''; run_queue "$items" "$room"; local rc=$?
  pass_mark "starts (${STARTED:-0}$(room_reads_said))"; room_reads=''   # cleared here: the label reads it in a subshell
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
  # inotify-tools is provisioned (.local/src/installation_scripts/packages.conf), so a host without it is said each round.
  say "kick: no inotifywait (inotify-tools): a wake during a round's launches waits for the round"
  return 1
}

# kick_serve -- round_wait's read of a wake that landed while its round's launches run: the same reads as a kick
# round (kick_start: the dispatch hold, PR waits, pace target, room) and one round of the starts that fit (start_items ends a serve after one, ar-9011), beside the launches
# rather than after the slowest of them (ar-8458). Each pick of the round not finished yet (no rcs: a launch still
# running, or a later wave's, start_round_run) is counted as a pick of this serve's own round: off the room (LAUNCHING_N, pass_room), its units taken again
# from the fresh read, on its account (LAUNCHING_ACCT) and to the load gate (start_round_pick, pending_load).
# The round's own items are left out of the queue it picks from, as a failed launch is still queued.
# It names the wake on its first line but leaves it unread (no kick_wake, no dispatch_wake_note): its count is
# conservative (a launch started before the state document is live and launching, which starts fewer) and it may stop on a read it could not
# make, so cmd_kick's next round reads the wake again with the launches done and fills what the serve left, and a
# wake the rounds never reach is the unit's rewake. A gate held beside the launches (their pending load) is said and
# left to that round, which settles it and runs the floors with the launches done (no run_queue here, whose held
# gate settles BLOCKED and stamps the head's skip). A serve's launches are waited plainly (KICK_SERVING). rc 1 when
# this round serves no more: a pass waits on the lock (it ends the kick's rounds, which leave the wake unread for the
# pass or the unit's rewake) or the dispatch hold stands; rc 2 when its launches failed DISPATCH_LAUNCH_FAIL_RUN in a
# row, which stops the round it serves beside as its own would (start_items).
kick_serve() {
  local live room gap items i words why   # live, gap: pass_room's, kept out of the round's own
  # A launch of the round that failed before the serve gives its units back only once round_wait returns
  # (start_round_one), so the serve takes them again from the fresh read (round_wait's rcs).
  local slugs='' KICK_SERVING=1 LAUNCHING_ACCT='' LAUNCHING_N=0
  local -a launching=()   # the slugs of the launches still running
  local round_of=${KICK_ROUND:-} KICK_ROUND="beside the round's launches: " room_reads=''   # round_of: the round it serves beside; room_reads: its own label's
  # The round's own per-pass state (pass_reset) is its, not the serve's.
  local HUMAN_PASS=0 RUN_GATED=0 QUEUE_HELD='' CHECKOUT_HELD='' NO_ROOM=''
  local -a NO_ROUTE=()
  serve_events
  ! pass_waiting || return 1
  ! stage_held dispatch >/dev/null || return 1
  # The round's launches until this wake, so the serve's own marks time only its reads and starts.
  pass_mark "${round_of}launches until a wake"
  # The round's picks not yet finished (start_round_run's todo): its wave's and the waves after it. One with no rc
  # still launches or waits for its wave.
  for i in "${todo[@]}"; do
    [ -z "${rcs[i]+x}" ] || continue
    LAUNCHING_N=$(( LAUNCHING_N + 1 )); LAUNCHING_ACCT+="${r_harness[i]}"$'\t'"${r_acct[i]}"$'\n'; launching+=("${r_slug[i]}")
  done
  words=$(head -n 1 "$DIR/.wake" 2>/dev/null | cut -c1-160)
  say "kick: a wake landed during the round's launches, $LAUNCHING_N still launching or waiting for their wave: reading it beside them${words:+ [wake $words]}"
  # The serve's own outcome lines name the wake it served (settle), so stats --kick times its starts from it.
  local KICK_WAKE=$words
  for i in "${!r_slug[@]}"; do slugs+=" ${r_slug[i]}"; done
  unpark_pr_waits; pass_mark "${KICK_ROUND}pr waits"
  pace_target
  [ -n "$TOTAL_LIVE" ] || { say "kick: live sessions unreadable, the next round reads them"; return 0; }
  fresh_starts ${launching[@]+"${launching[@]}"}
  pass_room
  # A pick an earlier wave finished is out of todo: it gave its units back or is live in the fresh read, as is one
  # of this wave that started (rc 0).
  for i in "${todo[@]}"; do [ "${rcs[i]-x}" = 0 ] || start_units "${r_it[i]}" "${r_host[i]}" -1; done
  pass_mark "${KICK_ROUND}room$(room_said)"
  [ "$room" -gt 0 ] || { say "kick: no room beside the $LAUNCHING_N launching ($TOTAL_LIVE of $TARGET live)"; return 0; }
  items=$(next_items --points) || { say "kick: the queue's runnable items could not be read beside the round's launches, the next round reads them"; return 0; }
  items=$(jq -c --arg s "$slugs" 'select(.slug as $x | ($s | split(" ") | index($x)) == null)' <<<"$items")
  [ -n "$items" ] || { say "kick: nothing more queued to start beside the round's launches"; return 0; }
  why=$(gate)
  [ -z "$why" ] || { say "kick: $why beside the $LAUNCHING_N launching, the next round reads it with them done"; return 0; }
  start_items "$(pass_order "$items")" "$room" || return 2
  pass_mark "${KICK_ROUND}starts$(room_reads_said)"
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

# pass_lock_busy -- settle a pass that found the pass lock taken. A holder older than DISPATCH_LOCK_STALE_S is
# wedged: the pass fails naming it, and the first pass to find that oldest holder emits dispatch-blind ($DIR/.blind
# keeps it; its children come and go), which wakes every coordinator (coord-watch FLEET_WIDE). A green NOOP here hid
# a wedged holder for hours (ar-10011). Otherwise a NOOP that never read the gates leaves a standing hold as it is
# (PROOF_HELD_KEEP, agent-proof.sh).
pass_lock_busy() {
  local stale oldest held
  exec 9>&-   # file_holders must not name this pass
  if stale=$(lock_stale "$DIR/.lock"); then
    oldest=${stale%%$'\t'*} held=${stale#*$'\t'}
    settle FAILED "pass lock held $held"
    if [ "$DRY" != 1 ] && [ "$(cat "$DIR/.blind" 2>/dev/null)" != "$oldest" ]; then
      printf '%s\n' "$oldest" > "$DIR/.blind"
      dispatch_event dispatch-blind - "pass lock held $held"
    fi
    return 1
  fi
  PROOF_HELD_KEEP=1 settle NOOP "another pass is running"
}

# lock_stale <path> -> "<pid> <comm>" of the oldest process holding <path> open, a tab, "<age>s by <holders>", and rc 0
# when that process has run past DISPATCH_LOCK_STALE_S, rc 1 otherwise. A process's age bounds its hold from above:
# a pass takes the lock as it starts.
lock_stale() {
  local holders h a age=0 oldest=
  holders=$(file_holders "$1")
  [ -n "$holders" ] || return 1
  while IFS= read -r h; do
    a=$(ps -o etimes= -p "${h%% *}" 2>/dev/null) || continue
    a=${a//[[:space:]]/}
    [ "${a:-0}" -ge "$age" ] || continue
    age=$a oldest=${h%% (parent *}
  done <<< "${holders//; /$'\n'}"
  [ "$age" -gt "$DISPATCH_LOCK_STALE_S" ] || return 1
  printf '%s\t%ss by %s' "$oldest" "$age" "$holders"
}

cmd_run() {
  local why live room gap
  run_args "$@"; why=$?
  [ "$why" = 0 ] || return $((why == 2 ? 2 : 0))
  fleet_hosts >/dev/null   # once, so each subshell of the pass inherits the roster
  mkdir -p "$DIR"
  exec 9>"$DIR/.lock"
  # The pass waits out KICK_WAIT_S for a kick, never for another pass; a holder it does not wait on settles it (pass_lock_busy).
  flock -n 9 || { [ -e "$DIR/.kick" ] && pass_wait 9; } || { pass_lock_busy; return; }
  # Until its starts a pass starts nothing, so a kick may start beside its reap and triage (beside_open), one that
  # started beside the last pass included: only its starts wait on that kick (beside_shut). A pass that stood down
  # on it here reaped nothing while its exits still wrote the row state, so the rows of items cancelled meanwhile
  # read unowned with no move for 50 min of back-to-back kicks and tripped queue-starved (2026-12-12, ar-5747).
  beside_mark; [ "$DRY" = 1 ] || trap pass_stopped TERM   # past its lock, a stopped pass says and records how far it got

  [ "$DRY" = 1 ] || { cmd_reap; provider_hold_scan; pass_mark scan; }   # the scan reads the runs the reap just closed
  # Once a pass, so each subshell of the pass reads the same gates; after the reap, whose returns
  # write gates onto the rows they un-start (agent-queue return, writers.rs pending_gates).
  GATES_LOADED=''; load_gates; pass_mark gates
  [ "$DRY" = 1 ] || { serve_events; pull_closed_after; [ -n "$GATES_FAILED" ] || agent-queue release-waiting </dev/null || say "agent-queue release-waiting exited $?, so a Waiting row whose gates cleared waits a pass"; take_approved_rows; pass_mark pulled; }   # release-waiting: a Waiting row whose gates all clear goes to the top of Tasks, so this pass ranks it
  start_jobs; pass_mark jobs
  pass_reset
  [ "$DRY" = 1 ] || { : 2>/dev/null > "$PASS_HELD"; triage_pass; pass_mark triage; }   # this pass counts its own holds (pass_held); kick shares pass_reset, so not there
  beside_shut || { PROOF_HELD_KEEP=1 settle NOOP "a kick is still starting beside this pass"; return 0; }
  # Again: a kick's start beside the reap moved the load and the holds the gates read (ar-6547 /code-review high).
  GATES_LOADED=''; load_gates; pass_mark beside
  pace_target
  [ -z "$TOTAL_LIVE" ] || fresh_starts; pass_mark pace
  [ -n "$TOTAL_LIVE" ] || { settle BLOCKED "live sessions unreadable: the fleet state document ($FLEET_STATE_FILE) is missing or older than $("$HERE/agent-core" state stale-secs) s, or $DISPATCH_RUN_TYPES fails its check, so the pace target cannot be read"; head_skip state; return 0; }
  say "pace target: $TOTAL_LIVE of $TARGET live sessions (the live ones plus the Opus sessions the Claude spend has spare at pace)$NEEDS_NOTE"
  unpark_preempted; unpark_pr_waits
  pass_room; pass_mark "room$(room_said)"; [ "$DRY" = 1 ] || { hosts_probe_write; pass_mark hosts; candidates_write || true; pass_mark candidates; }
  early_promote; pass_mark promote   # the one promote, before the preempt and the queue pass read the queue
  # A full fleet is working, not blocked: NOOP, unless an urgent item or fresh ask may preempt a runner session
  # (preempt_pick); then the pass, past the gate, picks among those (preempt_items) and starts at most one.
  local urgent=''; [ "$room" -gt 0 ] || { pass_queue && urgent=$(preempt_items); } || { settle FAILED "the queue's runnable items could not be read, so no urgent item may preempt"; return 1; }
  # An urgent item or fresh ask that waits on run units alone, with no runner session to park for it, goes on
  # through the pass: returning there held every red for a day behind three heavy urgent items (11-13).
  # A start, a park, a hold or an error ends the pass here as before.
  if [ -n "$urgent" ] && [ -z "$(gate)" ]; then
    local before=${STARTED:-0} sf=${START_FAILED:-} urc; PREEMPT_PARKED=0; start_items "$urgent" 1; urc=$?
    [ "$urc" = 0 ] && [ "${STARTED:-0}" -eq "$before" ] && { [ "${PICK_FULL:-0}" = 1 ] && [ "$PREEMPT_PARKED" = 0 ] || launch_failed_only "$before" "$sf"; } || return "$urc"
  fi; pass_mark preempt
  # Canaries are queued here (canary_top_up) and start in queue order like any item.
  canary_top_up; pass_mark top-ups
  # The trainee floor starts past the target before the queue order buries what it holds: each trainee's row
  # and a due batch review (trainee_floor_start, queued or promoted from the board in the same step). With room,
  # each start takes one of it, so the pass starts no more than before; a park, a hold or an error ends the pass
  # here. An open sprint's urgent rows, reds and chain successors start first in pass_order, through the full gate.
  local frc fbefore=${STARTED:-0}
  trainee_floor_start; frc=$?
  case "$frc" in 0 | "$FLOOR_SHUT") ;; *) return "$frc" ;; esac
  if [ "${STARTED:-0}" -gt "$fbefore" ]; then
    room=$(( room - STARTED + fbefore )); [ "$room" -ge 0 ] || room=0
  fi
  pass_mark floors
  if [ "$room" -le 0 ]; then
    local full="$live of $TARGET run units (this machine's memory room ${HOLDER_FREE:-unread})${HOST_ROOM[*]:+, every fleet worker full}"
    [ "$gap" -gt 0 ] || full="$TOTAL_LIVE live sessions, the pace target is $TARGET$NEEDS_NOTE"
    # No red, chain or sprint floor goes past a full fleet: their items start first once room frees (pass_order),
    # through the same load, memory and weekly pace gates as any start (plan floors-obey-load P1).
    local queued='' before=${STARTED:-0} prc
    # The pace target is Claude's: an item that routes to another source with room starts past it.
    if [ "$gap" -le 0 ]; then
      pass_queue && queued=$NEXT_QUEUED || { settle FAILED "at $full, and the queue's runnable items could not be read"; return 1; }
      other_source_start "$queued" "pace target: $full"; prc=$?
      case "$prc" in 0 | "$FLOOR_SHUT") ;; *) return "$prc" ;; esac
      [ "${STARTED:-0}" -eq "$before" ] || return 0
    fi
    full_skip "$queued" "$gap" || { settle FAILED "at $full, and the queue's runnable items could not be read"; return 1; }; PROOF_HELD_KEEP=1 settle_board NOOP "at $full, starting nothing"; return 0
  fi
  # The board was promoted above (fill_day), however deep the queue is, so dispatch starts sessions and never decides
  # how much of the board to queue. An item a hold keeps is not runnable, so the pass goes on and the promote has
  # queued rows, the ones the same hold would keep included: a hold stops starts, never the queue. On 2026-11-05 held unity items kept every pass off the
  # board for 7h: the rows filed to fix the hold never started, and 220 rows sat unjudged.
  local items rc wake_loop=''; pass_queue && items=$NEXT_QUEUED || { settle FAILED "the queue's runnable items could not be read"; return 1; }
  if [ -n "$items" ]; then
    wake_loop=1; HELD_FALLS_THROUGH=1 run_queue "$items" "$room"; rc=$?; wake_loop=''; pass_mark "queue (${STARTED:-0} started$(room_reads_said))"; room_reads=''
    if [ -z "$QUEUE_HELD$CHECKOUT_HELD" ]; then
      [ "$rc" -eq 0 ] && [ "$RUN_GATED" = 0 ] || return "$rc"
    fi
  fi
  # Every gate: presence is none of them, here or away.
  why=$(gate)
  if [ -n "$why" ]; then
    PROOF_HELD_KEEP=1 settle_board NOOP "$why, starting nothing"
    [ "$DRY" = 1 ] || return 0
  fi
  room=$(( room > STARTED ? room - STARTED : 0 ))
  [ "$EARLY_RC" = 0 ] || { settle FAILED "$(judge_failed)"; return 1; }; pass_mark fill
  if [ "$DRY" = 1 ]; then [ "$FILLED" -gt 0 ] || settle_board NOOP "no row qualifies this pass${FLOOR_SHORT:+; $FLOOR_SHORT}"; return 0; fi
  [ "$room" -gt 0 ] || return 0
  # Rows the early promote queued were in the queue pass above; a pass whose early promote queued none, or a held queue pass, goes on to settle or start what is left.
  [ "$EARLY_FILLED" = 0 ] || [ -n "$QUEUE_HELD$CHECKOUT_HELD" ] || return 0
  # Past the gates already: what fill promoted starts now, through the same start as any item.
  pass_queue && items=$NEXT_QUEUED || { settle FAILED "the queue's runnable items could not be read"; return 1; }
  [ -n "$items" ] || { settle_board NOOP "no row qualifies this pass${FILL_HELD:+; the fill held: $FILL_HELD}${FLOOR_SHORT:+; $FLOOR_SHORT}"; return 0; }
  wake_loop=1; start_items "$(pass_order "$items")" "$room"
}

live_canaries() { live_where "$CANARY_JQ"' canary_item'; }

# provider_hold_scan -- once a pass: the runs of the last hold window that ended (done, in review, or requeued on a
# provider end, whose end is its requeued: stamp, ar-3463) on
# an opencode harness with a source, each classified once by item_end into PROVIDER_ENDS. A run that
# ended `provider` holds its source until its end plus the harness's provider_hold_min
# (DISPATCH_PROVIDER_HOLD_MIN when it names none). One ledger row a run, dropped once the run is older
# than the window; a queued item a trainee or direct run was sent back from (ladder_back, agent claude) is read as a run on its
# `trainee:`/`direct:` harness, its hold counted from the requeue that follows the end within minutes; a run item_end cannot read (a worker that does not answer) is asked again next pass.
# The scan is the dispatcher's, so a hold covers runs on every fleet worker, which a worker's own tail could not.
provider_hold_scan() {
  local win now it slug src agent end ended hold file sessions reason key
  local -A seen=() keep=()
  # bounded: a numeric setting
  win=$(jq -r --argjson d "$DISPATCH_PROVIDER_HOLD_MIN" '[.harnesses[] | select(.source != null) | .provider_hold_min // $d] | max // empty' "$HARNESSES" 2>/dev/null) || return 0
  [[ "$win" =~ ^[0-9]+$ ]] || return 0
  now=$(date +%s)
  # A hold still standing is kept whatever the queue read says, so an unreadable queue never lifts one.
  [ ! -r "$PROVIDER_ENDS" ] || while IFS=$'\t' read -r key src hold; do
    seen[$key]="$src	$hold"; [ "${hold:-0}" -le "$now" ] || keep[$key]="$src	$hold"
  done <"$PROVIDER_ENDS"
  while IFS= read -r it; do
    [ -n "$it" ] || continue
    IFS=$'\t' read -r slug agent file ended sessions reason < <(jq -r '[.slug, .agent, .file // "-", (if .state == "queued" then .requeued else .finished end) // "-", .sessions // "-", .end_reason // "-"] | @tsv' <<<"$it")
    if [ "$ended" != - ]; then ended=$(date -d "$ended" +%s 2>/dev/null) || continue
    else ended=$(stat -c %Y "$file" 2>/dev/null) || continue; fi
    [ "$ended" -gt $(( now - win * 60 )) ] || continue
    key="$slug@${sessions##* }"   # a requeued slug runs under a new session id, so each run is read once
    keep[$key]="${seen[$key]:-}"
    [ -z "${seen[$key]:-}" ] || continue
    src=$(harness_source "$agent")
    if [ "$reason" != - ]; then end=$reason; else end=$(item_end "$it"); fi
    [ -n "$end" ] || continue   # unread: asked again next pass
    hold=0
    # bounded: a numeric setting
    [ "$end" != provider ] || hold=$(( ended + $(jq -r --arg h "$agent" --argjson d "$DISPATCH_PROVIDER_HOLD_MIN" '.harnesses[$h].provider_hold_min // $d' "$HARNESSES") * 60 ))
    keep[$key]="$src	$hold"
    [ "$hold" = 0 ] || logline "provider hold: $slug ended on a provider refusal, so $src takes no start until $(date -d "@$hold" "+%F %H:%M")"
  done < <({ agent-queue list --json --state done --since "$(date -d "-$win minutes" +%F)" 2>/dev/null; agent-queue list --json --state review 2>/dev/null
    agent-queue list --json --state queued 2>/dev/null | jq -c 'select(.end_reason == "provider")'; } |
    jq -c --slurpfile H "$HARNESSES" '
      # A ladder run sent back (ladder_back) is on claude, its harness the `trainee:` or `direct:` stamp: with that stamp, one
      # session (only the ladder run has run, its id no claude uuid) and the end recorded provider, the run on the stamp'"'"'s harness is what ended. A
      # second session is a claude run, whose own end is no refusal of the ladder'"'"'s source (ar-4264: 9 ocfree trainee runs
      # ended on a refusal with no hold, since the scan read the claude item).
      (if .state == "queued" and .end_reason == "provider" and (([.trainee, .direct] | map(select(. != null and . != "")) | first // "") != "") and ((.sessions // "" | tostring | split(" ") | map(select(. != "")) | (length <= 1 and (last // "" | test("^[0-9a-f]{8}-[0-9a-f]{4}-") | not))))
        then .agent = ([.trainee, .direct] | map(select(. != null and . != "")) | first | split(":")[0]) else . end)
      | select(.agent != null and ($H[0].harnesses[.agent].source // null) != null and (($H[0].harnesses[.agent].launcher // "") | IN("opencode", "agy")))' 2>/dev/null)
  mkdir -p "${PROVIDER_ENDS%/*}" && for key in "${!keep[@]}"; do [ -z "${keep[$key]}" ] || printf '%s\t%s\n' "$key" "${keep[$key]}"; done >"$PROVIDER_ENDS.tmp" &&
    mv "$PROVIDER_ENDS.tmp" "$PROVIDER_ENDS"
}

# canary_top_up -- hold DISPATCH_CANARY_KEEP canary items queued or running: the ones missing are
# queued by `fleet-triage canary queue --max N` as dispatch's own pull (kind dispatch: it runs under fleet-dispatch, so
# agent-queue takes them), one task a lane a round, so a week's set trickles in as each one finishes
# instead of sitting in the queue whole (the queue age counts every queued item). They start
# in queue order like any item, the class mix (classes.json `cleanup`, tag `canary`) keeping their class
# from falling behind. Skipped in a dry run, at 0, and
# while floor_gate is shut (a red cluster with the gateway down), dispatch's hold included; a failure is said once, never the end of the pass. A top-up that queued nothing is not asked again in
# its ISO week for DISPATCH_CANARY_IDLE_MIN (the canary-idle store op).
canary_top_up() {
  local live have want out rc=0 note='' FLOOR_WHY
  [ "$DRY" = 0 ] && [ "${DISPATCH_CANARY_KEEP:-0}" -gt 0 ] 2>/dev/null || return 0
  have=$(agent-queue list --json --state queued 2>/dev/null | jq -s "$CANARY_JQ"'[.[] | select(canary_item)] | length') || have=
  [[ "$have" =~ ^[0-9]+$ ]] || { say "canary top-up: the queue is unreadable, so none is queued"; return 0; }
  live=$(live_canaries | grep -c . || true)
  want=$(( DISPATCH_CANARY_KEEP - have - live ))
  [ "$want" -gt 0 ] || return 0
  dispatch_store canary-idle --stamp "$DIR/canary-idle" --min "$DISPATCH_CANARY_IDLE_MIN" && return 0
  floor_gate; [ -z "$FLOOR_WHY" ] || return 0   # only when canaries are missing: it reads gate and the gateway
  out=$(fleet-triage canary queue --max "$want" 2>&1) || rc=$?
  [ "$rc" = 0 ] || note="$note, not every lane queued"
  [ -n "$out" ] || [ "$rc" = 0 ] || out="fleet-triage exited $rc"
  [ -z "$out" ] || say "canary top-up (keep $DISPATCH_CANARY_KEEP, $have queued, $want wanted$note): ${out//$'\n'/; }"
  # A top-up that failed (rc not 0: an unreadable queue or scores, a lane that could not queue) is not
  # stamped, so the next pass asks again; one that ran and queued nothing waits (canary-idle).
  if grep -qE ': [1-9][0-9]* queued for ' <<<"$out"; then rm -f "$DIR/canary-idle"; unset NEXT_QUEUED
  elif [ "$rc" = 0 ]; then printf '%s %s\n' "$(date +%Gw%V)" "$(date +%s)" >"$DIR/canary-idle"; fi
}

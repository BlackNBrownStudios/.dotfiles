# shellcheck shell=bash
# fleet-dispatch lib/status.sh: The read-only watch and report verbs on pace and starvation (starved, sprint-stalled, requested-stalled, row-state, stopped; headroom is lib/headroom.sh).
# Function definitions only; the entry point sources it (docs/architecture.md "Fleet code").

# stopped_line [--json] -> rc 1 and the Stopped line (or its JSON) when a hold has stood DISPATCH_STARVED_MIN or longer (the stopped-line store op, reads.rs).
# Any other rc (a stale binary exits 2 with no output) is unreadable: it warns, so a standing hold is never read as none.
stopped_line() { local rc=0; dispatch_store stopped-line --min "$DISPATCH_STARVED_MIN" ${1:+json} || rc=$?; [ "$rc" -le 1 ] || warn "stopped: store stopped-line failed (rc $rc), so a standing hold is unknown"; return "$rc"; }

# starved -- rc 1 when urgent or high queue items have been runnable (no hold) for over
# DISPATCH_STARVED_MIN minutes and no run pass has started a queue item in that time: it names them
# and the last pass's outcome. A standing hold past that long trips it too, led by the Stopped line,
# and the log's run start does not clear it then: a start ends the hold where it is written (agent-proof.sh,
# settle), so a hold that stands has seen no start since its first BLOCKED pass. A deep queue the passes are moving is not starved, and neither is one
# held on purpose (agent-hold),
# high items behind a fleet at its pace target, or the load gates, whose alarm is
# fleet-thermal: a busy machine is not a broken queue, and any other gate still trips. Neither a hold nor load
# clears an urgent item from the human, which no limit may cut off. Only a run start counts: a hand start or a redispatch proves nothing
# about the pass, and on 11-04 a hand start would have hidden a gate that stopped every pass for
# 7.5h. A NOOP pass reads healthy to fleet-liveness, so this is what pages a queue nothing starts:
# the Sentinel watch queue-starved runs it. The board starves too: rows nobody judges never reach the
# queue, so it trips when rows wait unjudged and no pass has judged any that long, the human here or
# away (the fill judges either way; a fleet at its pace target holds them).
# (2026-11-05, while the human was away: 220 rows, no judge since 11-02, every pass stopped at held queue items.) A fill held on a board behind
# origin on every pass for over DISPATCH_STARVED_MIN with rows to pick trips on every return, starts or not
# (fill_held_streak): 2026-12-08, 33 held passes drained the queue while its last items still started.
cmd_starved() {
  local items board last cut started why stopped dead kpi dry queue qrc human mine fill failing unread=0
  load_gates   # once, for the picks and unjudged rows it counts
  cut=$(( $(date +%s) - DISPATCH_STARVED_MIN * 60 ))
  queue=$(runnable); qrc=$?
  # The human's urgent items, fresh asks and approved plan phases over the window: their standing rule keeps them
  # clear of every limit, so neither a hold nor load makes their wait on purpose, and it pages
  # (queue-starved) for the human to decide. 2026-11-10: four sat 4h, 2h of it under a dispatch hold
  # that read as nothing starved (ar-1432).
  # bounded: a number, flag or timestamp
  mine=$(human_urgent "$queue" | jq -c --argjson cut "$cut" 'select(.t != null and .t < $cut)')
  local fmt='"\(.slug) (\(if (.plan // "") != "" then "a ready phase of a plan the human approved" else (if .priority == "urgent" then "urgent from the human" else "an ask the human made" end) end), queued \(.queued))"'
  human=$(jq -r "$fmt" <<<"$mine")
  if stage_held dispatch >/dev/null; then
    [ -n "$human" ] || { echo "dispatch is held (agent-hold), so nothing is starved"; return 0; }
    # gate stops at the hold and names it in the words the Stopped line uses.
    starve_mark hold item; echo "dispatch is $(gate); the human's urgent items wait on it (agent-hold release dispatch clears it):"
    sed 's/^/  /' <<<"$human"
    return 1
  fi
  stopped=$(stopped_line)
  started=$(last_run_start)
  # A dry trainee pool is named but does not trip: only the board's supply clears it, and an idle free
  # key costs nothing (ask 0BQraJ, 2026-11-27: it re-tripped six times from 11-24 with nothing to fix, ar-5747).
  # It prints first, and the stuck rows last on each return they alone trip (starved_side): triage
  # files a red under the evidence's last line (fleet-bench's watch red lines, src/bench/watch.rs). A return that trips for more names
  # them before its own lines. 2026-11-29: a dead #after/ask- gate tripped this, and its row read
  # "trainee pool dry" (ar-5747).
  dry=$(trainee_dry "$cut")
  [ -z "$dry" ] || echo "$dry"
  # The target's spare and the gate share one room read (ACCT_ROWS), before any return: starved_side reads stalled_full on each.
  local ACCT_ROWS='' ACCT_DIR ACCT_WHY ACCT_PAST_PACE room=0
  ACCT_ROWS=$(claude-acct room --json 2>/dev/null)
  local TARGET TOTAL_LIVE NEEDS_LIVE NEEDS_NOTE
  pace_target
  dead=$(stuck_rows) kpi=$(unowned_streak) failing=$(starts_failing "$cut"); fill=$(fill_held_streak "$cut") || unread=2
  # A run start in the window proves the passes move the queue, which clears the high items they work
  # through in order. It does not clear an urgent item they passed over: that one sits first in the
  # order, so a pass that started others and not it is held by something specific to it (2026-11-10:
  # four human urgent items sat 2h behind a weekly pace while other starts kept this healthy; a fresh ask too, ar-3468).
  if [ -z "$stopped" ] && [ -n "$started" ] && [ "$started" -ge "$cut" ] &&
    # bounded: a number, flag or timestamp; an epoch second or a count; a numeric setting
    ! jq -e --argjson cut "$cut" --argjson now "$(date +%s)" --argjson h "$DISPATCH_ASK_FRESH_H" "$ASK_JQ"'select(runs_now($now; $h) and .t != null and .t < $cut)' <<<"$queue" >/dev/null 2>&1; then
    starved_side "$dead" "$kpi" "$fill" "$failing"; return
  fi
  [ "$qrc" = 0 ] || { unread=0 starved_side "$dead" "$kpi" "$fill" "$failing" || :; echo "agent-queue unreadable"; return 1; }
  starved_items "$cut" "$queue" || { unread=0 starved_side "$dead" "$kpi" "$fill" "$failing" || :; echo "agent-queue unreadable"; return 1; }
  # A fleet at its pace target never reaches the fill, so its unjudged rows wait (below): no scan.
  board=''; [ -n "$TOTAL_LIVE" ] && [ "$TOTAL_LIVE" -ge "$TARGET" ] || board=$(board_starved "$cut") || unread=2
  [ -n "$stopped$items$board" ] || { starved_side "$dead" "$kpi" "$fill" "$failing"; return; }
  # A full fleet is working, not blocked (cmd_run): at its pace target no pass starts a high item,
  # so one waits on sessions finishing, and no pass reaches the fill there, so unjudged board rows
  # wait too (board_starved is not read). Only that case holds: an urgent item, a red (urgent at add) or a fresh
  # ask may preempt a runner session there, so one of those or a standing hold still trips. On 11-11 this tripped 4h at 42 of 25 live sessions. Once the
  # fleet is under its target, a waiting item trips it at once.
  if [ -n "$TOTAL_LIVE" ] && [ "$TOTAL_LIVE" -ge "$TARGET" ] && [ "$TARGET_BY" != unread ] && [ -z "$stopped" ] &&
    ! grep -qE '\(urgent, |, (red|ask), ' <<<"$items"; then
    echo "held by a full fleet ($TOTAL_LIVE live sessions, the pace target is $TARGET$NEEDS_NOTE), so no queued item is starved"
    starved_side "$dead" "$kpi" "$fill" "$failing"; return
  fi
  # Held by load only when every closed gate is a load gate; an account with no room still starves,
  # and gate leaves that one out while another source has room, so room is read here from the verdict
  # gate reads too (ACCT_ROWS, asked once for both).
  acct_room || room=$?
  why=$(gate)
  if [ -n "$why" ] && ! grep -qvE '^(fleet-assess says HOLD|load )' <<<"${why//; /$'\n'}" &&
    [ "$room" = 0 ]; then
    # Load holds every start, approved plan phases too (no plan load floor, plan floors-obey-load P1), so the
    # human's urgent items waiting on it are named: the human sees load is what holds their work.
    [ -n "$human" ] || { echo "held by load ($why), so nothing is starved"; starved_side "$dead" "$kpi" "$fill" "$failing"; return; }
    starve_mark item; echo "held by load ($why), and the human's urgent items wait on it:"
    sed 's/^/  /' <<<"$human"
  fi
  # shellcheck source=/dev/null
  . "$HOME/.local/lib/agent-proof.sh" 2>/dev/null &&
    last=$(tail -n 1 "$(proof_state_dir)/fleet-dispatch/activity.log" 2>/dev/null)
  unread=0 starved_side "$dead" "$kpi" "$fill" "$failing" || :
  [ -z "$stopped" ] || { starve_mark hold; echo "$stopped"; }
  if [ -n "$items" ]; then
    starve_mark item; echo "runnable over ${DISPATCH_STARVED_MIN} min and not started:"
    sed 's/^/  /' <<<"$items"
  fi
  [ -z "$board" ] || { starve_mark unjudged; echo "$board"; }
  echo "last run start: $(if [ -n "$started" ]; then date -d "@$started" '+%Y-%m-%d %H:%M'; else echo none in the record; fi); last pass: ${last:-none recorded}"
  return 1
}

# starved_run -- `fleet-dispatch starved`: cmd_starved's output and rc, led on a trip by a `reason:` line naming the
# branches it tripped on (starve_reason), which Sentinel puts in the page; every run rewrites STARVED_REC from those
# branches (store op starve-record), which stats publishes for the hub's starve line.
starved_run() {
  local rc=0 out starve_marks
  out=$(scratch_mktemp) || { echo "unreadable: no temp file for the probe's output"; return 2; }
  starve_marks=$(scratch_mktemp) || { rm -f "$out"; echo "unreadable: no temp file for the probe's marks"; return 2; }
  cmd_starved >"$out" || rc=$?
  # A pass clears every branch; a probe that failed (rc 2 and up) leaves the last record as it was.
  [ "$rc" = 1 ] || : >"$starve_marks"
  # A twin trips whatever else holds or moves the queue: no hold, load or run start clears it, since no
  # pass can start that item until one copy goes. So does a row-state record that fails to write every pass
  # (row_state_failing): no hold or start writes it. On a trip they go before the probe's own lines, whose last
  # one triage files the red under; on a clean or a failed probe they replace the body, which named no trip.
  local lead rsf
  lead=$(q=${AGENT_QUEUE_DIR:-$(store_dir queue 2>/dev/null)} && dispatch_store queue-twins --dir "$q")   # twins: fleet src/dispatch/starve.rs
  [ -z "$lead" ] || starve_mark twin
  rsf=$(row_state_failing)
  [ -z "$rsf" ] || { starve_mark rowstate; lead+="${lead:+$'\n'}$rsf"; }
  if [ -n "$lead" ]; then
    if [ "$rc" != 1 ]; then
      rc=1; printf '%s\n' "$lead" >"$out"
    else
      printf '%s\n' "$lead" | cat - "$out" >"$out.t" && mv "$out.t" "$out"
    fi
  fi
  [ "$rc" -gt 1 ] || dispatch_store starve-record --file "$STARVED_REC" <"$starve_marks"
  [ "$rc" != 1 ] || starve_reason "$starve_marks"
  cat "$out"; rm -f "$out" "$starve_marks"
  return "$rc"
}

# starve_mark <branch>... -- notes each branch cmd_starved prints a trip for (hold, item, unjudged, fill, failing, stalled, held, twin, rowstate, or row:<key>
# for each stuck or unowned row) in the marks file of the starved_run that called it; nothing outside one.
starve_mark() {
  [ -z "${starve_marks:-}" ] || printf '%s\n' "$@" >>"$starve_marks"
}

# starve_reason <marks file> -> the `reason:` line of a trip, its branches in the probe's words, or nothing when none
# is marked (an unreadable queue).
starve_reason() {
  local why=() rows
  rows=$(grep '^row:' "$1" | sort -u | grep -c .)
  ! grep -qx hold "$1" || why+=("dispatch stopped over $DISPATCH_STARVED_MIN min")
  ! grep -qx item "$1" || why+=("urgent or high items sat ready over $DISPATCH_STARVED_MIN min with no start")
  [ "$rows" = 0 ] || why+=("$rows board row(s) stuck: unowned with no route move, or on a gate that never clears")
  ! grep -qx unjudged "$1" || why+=("board rows unjudged, none judged in $DISPATCH_STARVED_MIN min")
  ! grep -qx fill "$1" || why+=("the fill held on every pass over $DISPATCH_STARVED_MIN min on a board behind origin, with rows to pick")
  ! grep -qx failing "$1" || why+=("run passes failed more starts than they made over $DISPATCH_STARVED_MIN min")
  ! grep -qx stalled "$1" || why+=("dispatch at its pace target with most of its live sessions STALLED")
  ! grep -qx held "$1" || why+=("queue items held over $DISPATCH_STARVED_MIN min on a gate their board row could carry")
  ! grep -qx twin "$1" || why+=("a queue item in two active files, which no pass can start")
  ! grep -qx rowstate "$1" || why+=("the row-state record failed to write on every pass, so no stuck row can be named")
  [ "${#why[@]}" = 0 ] || printf 'reason: %s\n' "$(printf '%s; ' "${why[@]}" | sed 's/; $//')"
}

# starved_items <cut epoch> <runnable queue> -- sets the caller's `items` to the lines of the
# urgent, high and run-now items queued before <cut> (cmd_starved), oldest first; fails when the queue does not parse.
starved_items() {
  items=$(dispatch_store starved-items --cut "$1" --now "$(date +%s)" --fresh-h "$DISPATCH_ASK_FRESH_H" <<<"$2") || return 1
}

# held_queued <cut epoch> -> the queued items reap_held_rows returns that were already held at <cut> (heldrows.rs).
held_queued() { dispatch_store held-queued --cut "$1"; }

# starved_side <stuck_rows lines> [<unowned_streak lines>] [<fill_held_streak line>] [<starts_failing line>] -> the
# stalled_full and failing lines, the held fill's line, the held queue items (held_queued over DISPATCH_STARVED_MIN),
# those rows under their header, then the KPI lines, and rc 1 when there is any: what trips cmd_starved on a return
# nothing else trips. With none and a failed walk (cmd_starved's `unread`), rc 2 `unreadable:`, never healthy. A return that trips anyway passes unread=0: Sentinel reads an `unreadable:` line before the trip, and would page nobody. Marks each of those branches (stalled, failing, fill, held) and each of those rows `row:<key>`
# in the starved_run's marks file (starve_mark). A held item trips on any return: the queue holds only work that can
# start now, so one a row could carry that a pass left queued is a fault whatever else moves (plan
# pasted-content-id-65a2-ng-the-misty-pancake P4, ar-10197).
starved_side() {
  local stalled held
  stalled=$(stalled_full)
  held=$(held_queued "$(( $(date +%s) - DISPATCH_STARVED_MIN * 60 ))")
  [ -n "$1${2:-}${3:-}${4:-}$stalled$held" ] || { [ "${unread:-0}" = 0 ] || echo "unreadable: the walk of the open rows failed"; return "${unread:-0}"; }
  [ -z "$stalled" ] || { starve_mark stalled; echo "$stalled"; }
  [ -z "$held" ] || { starve_mark held; echo "queue items held over $DISPATCH_STARVED_MIN min on what their board row could carry (reap returns them; agentctl logs fleet-dispatch, grep \"held item\", says why one stayed):"; sed 's/^/  /' <<<"$held"; }
  [ -z "${4:-}" ] || { starve_mark failing; echo "$4"; }
  [ -z "${3:-}" ] || { starve_mark fill; echo "$3"; }
  [ -z "${starve_marks:-}" ] || { [ -z "$1" ] || awk '{print $1}' <<<"$1"; [ -z "${2:-}" ] || unowned_both; } | sed 's/^/row:/' >>"$starve_marks"
  if [ -n "$1" ]; then
    echo "board rows gated on what can never clear, or that route did not move on two passes in a row: (fleet-dispatch row-state --dry-run says why; a dead gate: notes ptask <project> --owner agent tag --remove <gate> <id>, plus --add the gate that replaced it, or drop the row)"
    sed 's/^/  /' <<<"$1"
  fi
  [ -z "${2:-}" ] || echo "$2"
  return 1
}

# The streak unowned_streak reads, as `$both`, the keys unowned with no move on both of the last two records.
UNOWNED_BOTH_JQ='
    select(length == 2 and all(.[]; .over == true) and .[0].routed == true and ((.[1].ts | fromdateiso8601?) // 0) >= $cut)
    | (.[0].nomove // []) as $a | [(.[1].nomove // [])[] | select(. as $k | $a | index($k))] as $both
    | select($both | length > 0)'

# unowned_both -> the keys of the rows unowned_streak names, every one of them, one a line.
unowned_both() {
  [ -f "$UNOWNED_LOG" ] || return 0
  # bounded: an epoch
  tail -n 2 "$UNOWNED_LOG" | jq -rs --argjson cut "$(( $(date +%s) - DISPATCH_STARVED_MIN * 60 ))" "$UNOWNED_BOTH_JQ"' | $both[]' 2>/dev/null
  return 0
}

# unowned_last -> one line: the newest usable record of UNOWNED_LOG (of its last 20 lines, so a torn last append still
# leaves one), its count, time and age ("stale" past DISPATCH_STARVED_MIN, "age unknown" on an unparsed ts), or that there is
# none. row-state off the lease holder prints it when the hop cannot reach the holder (holder_hop): the passes that write the
# log run on the holder and it syncs to every machine, so a worker with no ssh to the holder still has a count
# (verify-ar-4364 on hp-victus, ar-9268).
unowned_last() { dispatch_store unowned-last --file "$UNOWNED_LOG" --stale "$DISPATCH_STARVED_MIN"; }

# unowned_streak -> two lines when the last two pass records of UNOWNED_LOG (rowstate.rs unowned_record) both read
# board_unowned_rows above its bar, route ran after the first (promote not held), the latest is under
# DISPATCH_STARVED_MIN old, and some row is unowned with no move on both: those rows, then the KPI line. Else nothing.
# The Board contract's KPI must read 0 (QUEUE.md). A row with a move is route's, and stuck_rows trips on one route had
# room to move and did not; a row no move takes and still unowned a pass later is the miss nothing else names (plan
# mighty-dawn Telemetry, P16). A routed pass's record is read after route (routed_record), so a row route moved, and a
# row gated #after/ on one, reads its owner there and is no streak. A settle row has a move, so it is neither this
# line's nor stuck_rows': reap's orphan timer owns it (DISPATCH_ORPHAN_ROW_HOURS), since row-state gives settle only to a
# row row_owned counts unowned (ar-9104).
# On a return only these trip, the KPI
# line is the evidence's last, so the red triage files from it (fleet-bench's watch red lines) signs the same whichever
# rows they are.
unowned_streak() {
  [ -f "$UNOWNED_LOG" ] || return 0
  # bounded: an epoch
  tail -n 2 "$UNOWNED_LOG" | jq -rs --argjson cut "$(( $(date +%s) - DISPATCH_STARVED_MIN * 60 ))" "$UNOWNED_BOTH_JQ"'
    | "rows unowned with no move on two passes in a row: \($both | .[:20] | join(", "))\(if ($both | length) > 20 then ", ..." else "" end)",
      "board_unowned_rows read \(.[0].board_unowned_rows) then \(.[1].board_unowned_rows), above its kpi-thresholds bar board_unowned_rows_max, with rows no route moves unowned on both passes (fleet-dispatch row-state --dry-run says why)"' 2>/dev/null
  return 0
}

# stuck_rows -> one `<id> (<project>, <state>): <why>` line per open agent row the last pass's row-state record
# ($ROW_STATE, row_state_write) reads as unowned and that nothing will move: a row behind a gate `agent-queue gate`
# calls dead (load_gates: an #ask/ cancelled, gone or answered with another option, an #after/ whose why names the gate
# it should be), which nothing promotes, and a row carrying a move (an #after/ on a row dropped or never filed is
# route's ungate) that was unowned in the record before ($ROW_STATE_PREV) too, when no promote hold kept
# route from it, so it tried and did not move it. A settle row is no trip: reap's sweeps hold a row for DISPATCH_REAP_GRACE, or until
# its orphan timer, on purpose, and that timer bounds it (ar-8999). Nor is a row no route moves a trip (no worker, a project dispatch does not list): that is the row-state report's. Nothing with no
# record younger than DISPATCH_STARVED_MIN, and no record before unless it is younger than twice that: a host that
# retakes the fleet lease keeps its last tenure's record until its first pass, and on 2026-12-11 razer's three-day-old
# one named four rows dropped or re-asked since (ar-5747); a dispatch that stopped is stopped_line's. On 2026-11-07 trader's Kalshi phases sat behind cancelled ask ybXZIM and nothing named them; reap now settles
# every cancel (settle_answered_gates, ar-8874), so a cancelled ask trips here only while its settle keeps failing.
stuck_rows() {
  local room=1
  kept_read "$ROW_STATE" "$DISPATCH_STARVED_MIN" '.rows | length' >/dev/null || return 0
  ! stage_held promote >/dev/null || room=''   # route_rows does not run while promote is held (exits_pass)
  jq -r --slurpfile prev <(kept_read "$ROW_STATE_PREV" "$(( DISPATCH_STARVED_MIN * 2 ))" || echo '{}') --arg room "$room" '
    ($prev[0].rows // [] | map(select((.live | not) and .move != null) | {key: "\(.project)\t\(.key)", value: true}) | from_entries) as $was
    | .rows[]? | select((.live | not) and ((.why | contains(" never clears: "))
        or (.move != null and .move != "settle" and $room != "" and $was["\(.project)\t\(.key)"])))
    | "\(.key) (\(.project), \(.state)): \(.why)"' "$ROW_STATE" 2>/dev/null
  return 0
}

# starts_failing <cut epoch> -> one line when the run passes since <cut> failed at least two starts and more than
# they made, else nothing. In passes.jsonl (pass_record) a FAILED line whose gate is "a start failed" is one failed
# start, and `started` counts the rest; a kick writes no line there, failed or not, so it counts on neither side.
# One failure is a blip the next pass retries; two that outnumber the starts are a pattern. Each ts (`date -Is`)
# is read to an epoch with its own offset (JQ_EPOCH), so a DST change does not move the window, and a torn line is skipped.
# Why: on 2026-12-12 and 13 a guessed 90 s deadline failed 264 starts while some still went, so no other branch tripped and nothing paged
# (plan plsea-look-at-all-composed-chipmunk P5).
starts_failing() {
  local f
  # shellcheck source=/dev/null
  . "$HOME/.local/lib/agent-proof.sh" 2>/dev/null || return 0
  f="$(proof_state_dir)/fleet-dispatch/passes.jsonl"
  [ -r "$f" ] || return 0
  # bounded: a timestamp
  jq -Rrn --argjson cut "$1" --argjson min "$DISPATCH_STARVED_MIN" "$JQ_EPOCH"'
    [inputs | fromjson? | select(((.ts // "") | try epoch catch 0) >= $cut)]
    | ([.[] | select(.outcome == "FAILED" and .gate == "a start failed")] | length) as $failed
    | ([.[] | .started // 0] | add // 0) as $made
    | select($failed >= 2 and $failed > $made)
    | "run passes failed \($failed) start(s) and made \($made) in the last \($min) min (the failures: agentctl logs fleet-dispatch, grep \"could not start\")"' "$f" 2>/dev/null
}

# stalled_full -> one line when the fleet is at its pace target (pace_target, already run: TOTAL_LIVE, TARGET,
# TARGET_BY) and more than half its live dispatch sessions read STALLED, live, dispatch and stalled all from one
# live_counts read (live_sessions.rs over the fleet-sessions state); else nothing, and nothing outside a pace_target. A count of the state, no time constant: the jam lasts as long as the slots stay
# held, and any pass at the target starts nothing, so the run-start and full-fleet returns would read it as healthy.
# Why: on 2026-12-15 idle landers left by the forgejo outage held about 30 of 39 slots, dispatch sat at its target
# starting nothing, and no red fired (plan plsea-look-at-all-composed-chipmunk P5).
stalled_full() {
  [ "${TARGET_BY:-unread}" != unread ] && [ "$TOTAL_LIVE" -ge "$TARGET" ] || return 0
  live_counts | dispatch_store stalled-full --target "$TARGET" 2>/dev/null
}

# fill_held_streak <cut epoch> -> one line when every real pass since before <cut> held its fill on a board behind
# origin (FILL_HELD_REC, fill_held_record: the run's first held pass before <cut>, its last at or after it), and the
# board has rows a pass would pick (picks); else nothing, status 1 when those rows could not be read. A run start does not clear it:
# the queue's own items still start while no row reaches it (the 2026-12-08 drain).
fill_held_streak() {
  local n first last rows
  read -r n first last 2>/dev/null <"$FILL_HELD_REC" || return 0
  [[ "${n:-}" =~ ^[1-9][0-9]*$ && "${first:-}" =~ ^[0-9]+$ && "${last:-}" =~ ^[0-9]+$ ]] || return 0
  [ "$first" -lt "$1" ] && [ "$last" -ge "$1" ] || return 0
  rows=$(all_open) && rows=$(picks "$rows" 999) || return 1
  [ -n "$rows" ] || return 0
  echo "the fill held on $n passes in a row since $(date -d "@$first" +%H:%M): this store could not be brought up to origin, so $(wc -l <<<"$rows") board row(s) a pass would pick wait unpromoted (the fill held lines: agentctl logs fleet-dispatch; the sync's: $(store_root)/.sync/sync.log)"
}

# board_starved <cut epoch> -> a line naming the unjudged rows when the board has some and no verdict
# was written since <cut>, the human here or away (a pass judges either way); else nothing, status 1 when the rows could not be read. An `error`
# verdict counts as written, and so does a budget stop's touch: a pass whose judge fails or stops
# already publishes FAILED or BLOCKED (settle), which fleet-liveness reads.
board_starved() {
  local judged rows
  judged=$(stat -c %Y "$VERDICTS" 2>/dev/null || echo 0)
  [ "$judged" -lt "$1" ] || return 0
  rows=$(unjudged_rows) || return 1
  [ -n "$rows" ] || return 0
  if [ "$judged" = 0 ]; then judged=never; else judged=$(date -d "@$judged" -Iminutes); fi
  echo "$(wc -l <<<"$rows") board rows unjudged, none judged since $judged"
}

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
  (export DISPATCH_PLAN_RULES DISPATCH_HUMAN_RULES DISPATCH_GATES DISPATCH_UNOWNED_KEEP DISPATCH_STARVED_MIN KPI_THRESHOLDS \
    BOARD_GATED_RE TRIAGE_ROUTES ROW_STATE ROW_STATE_PREV ROW_STATE_FAIL UNOWNED_LOG
  stalled_read "$@")
}

# row-state --dry-run [--json] -- each open agent row with its Board contract state and the owner that moves it. rc 1
# above the kpi-thresholds bar board_unowned_rows_max, 2 with an `unreadable:` line when a read fails.
cmd_row_state() { row_state_read row-state -- "$@"; }

# row_state_write [--no-record] -- the pass's row-state record in $ROW_STATE, the skipped events of its changes and,
# without --no-record, its KPI line. rc 1 when it is unreadable or not written, said and counted in $ROW_STATE_FAIL.
row_state_write() { row_state_read row-state-write -- "$@"; }

# routed_record -- the KPI line of a pass that routed (exits_pass), read after route_rows.
routed_record() { row_state_read routed-record; }

# row_state_failing -> two lines when row_state_write failed on the last two passes or more and the latest is under
# DISPATCH_STARVED_MIN old: the count and why, then a line that reads the same for the whole run, the last of the
# evidence on a trip only it makes, so triage files one red for it. Else nothing. A write that fails every pass leaves
# stuck_rows and unowned_streak no fresh record, so without this the page went quiet past DISPATCH_STARVED_MIN (ar-9357).
# One failed pass is no page: the next one writes, as a fleet-liveness fault waits a second pass (ar-8865). (status.rs)
row_state_failing() {
  dispatch_store row-state-failing --file "$ROW_STATE_FAIL" --min "$DISPATCH_STARVED_MIN" 2>/dev/null
  return 0
}

# kept_read <snapshot> <minutes> [jq filter] -> a snapshot the last pass wrote, through the filter, while it is
# younger than <minutes>: headroom and hosts with no --live (DISPATCH_KEPT_MIN) and the row-state
# records starved reads (stuck_rows: DISPATCH_STARVED_MIN); the failure count's ops (status.rs) keep their own copy. Status 1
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

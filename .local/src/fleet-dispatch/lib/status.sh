# shellcheck shell=bash
# fleet-dispatch lib/status.sh: The read-only watch and report verbs on pace and starvation (headroom, starved, sprint-stalled, requested-stalled, row-state, stopped, stats).
# Function definitions only; the entry point sources it (docs/architecture.md "Fleet code").

# held_state -> "<held_since epoch> <held_why>" from the runner state agent-proof.sh keeps (the first
# BLOCKED pass of an unbroken run, and the latest one's reason); nothing while no hold stands.
held_state() {
  local dir since
  # shellcheck source=/dev/null
  . "$HOME/.local/lib/agent-proof.sh" 2>/dev/null || return 0
  dir="$(proof_state_dir)/fleet-dispatch"
  since=$(cat "$dir/held_since" 2>/dev/null)
  [[ "$since" =~ ^[0-9]+$ ]] || return 0
  printf '%s %s\n' "$since" "$(cat "$dir/held_why" 2>/dev/null)"
}

# held_clears <why> -> what ends the hold, in the words of the gate that holds.
held_clears() {
  case "$1" in
    "held"*) echo "Clears with agent-hold release dispatch" ;;
    "no account has room"*) echo "Clears when an account is back under its pace" ;;
    "account usage unreadable"*) echo "Clears when claude-acct reads usage again" ;;
    "cluster"*) echo "Clears when fleet-shepherd infra reads the k3s cluster green" ;;
    "fleet-assess says HOLD"* | "load "* | "machine pace"*) echo "Clears when the machine's load falls" ;;
    "github budget"*) echo "Clears when the GitHub API budget refills" ;;
    "budget: could not judge"*) echo "Clears when dispatch-judge's daily budget resets" ;;
    *) echo "fleet-dispatch run --dry-run names the gate" ;;
  esac
}

# stopped [--json] -- the pass's Stopped line (stopped_line, its rc), then, for a person, one line for each held
# stage of the registry (stage_stopped): what the dispatcher stops, in one place. --json is the pass alone, since
# Home shows each hold already.
cmd_stopped() {
  local rc=0
  stopped_line "$@" || rc=$?
  [ "${1:-}" = --json ] || stage_stopped
  return "$rc"
}

# stage_stopped -- one line per held stage (stage_held, stage-hold.sh): "Promote held since <time> by <who>:
# <reason>. Clears with agent-hold release promote." A registry that names no stage reads as one held line, and a
# switch that cannot be read (no `since`) clears once it can, since there is no hold to release. While human.in_loop
# is on every stage says "<Stage> held: human in loop. Clears when the human sets human.in_loop off.", the setting's
# words, not a hold's.
stage_stopped() {
  local ids s out res since why clears
  ids=$(stage_ids); [ -n "$ids" ] || ids=registry
  while IFS= read -r s; do
    out=$(stage_held "$s") || continue
    read -r _ res _ since why <<<"$out"
    if [ "$why" = "by human.in_loop: human in loop" ]; then
      echo "${s^} held: human in loop. Clears when the human sets human.in_loop off."; continue
    fi
    clears="Clears with agent-hold release $res."; [ "$since" != - ] || clears="Clears once its switch can be read."
    echo "${s^} held since $since ${why:-by nobody named}. $clears"
  done <<<"$ids"
}

# stopped_line [--json] -- rc 1 and the Stopped line when a hold has stood DISPATCH_STARVED_MIN or longer:
# "Dispatch stopped 13h05m: <why>. <what clears it>." It is the one line every surface shows (hub Home's
# Stopped row through fleet-sessions, the briefing, queue-starved's probe), at most 160 characters;
# --json is {runner, since, line, why, clears}: why is the whole held_short reason and clears what ends
# it, uncut, for the pipeline snapshot (fleet-bench pipeline_json). Any start, a floor or kick start too,
# ends the hold, so the line counts only passes that started nothing (agent-proof.sh, settle). A hold under the threshold, or none, prints
# nothing and is rc 0.
stopped_line() {
  local since why full held clears head max line
  read -r since why < <(held_state) || return 0
  [ -n "$since" ] || return 0
  held=$(( $(date +%s) - since ))
  [ "$held" -ge $(( DISPATCH_STARVED_MIN * 60 )) ] || return 0
  why=$(held_short "$why"); full=$why; clears=$(held_clears "$why")
  . "$HERE/../lib/prom.sh"
  head="Dispatch stopped $(prom_dur "$held"): "
  max=$(( 160 - ${#head} - ${#clears} - 3 ))
  # Too long for the one line: cut at the last clause that fits. --json carries the whole reason too.
  while [ "${#why}" -gt "$max" ] && [[ "$why" == *[,\;]" "* ]]; do why=${why%[,;] *}; done
  [ "${#why}" -le "$max" ] || why="${why:0:$max}"
  line="$head$why. $clears."
  if [ "${1:-}" = --json ]; then
    # bounded: a number, flag or timestamp
    jq -nc --arg line "$line" --argjson since "$since" --arg why "$full" --arg clears "$clears" \
      '{runner: "fleet-dispatch", since: $since, line: $line, why: $why, clears: $clears}'
  else
    echo "$line"
  fi
  return 1
}

# starved -- rc 1 when urgent or high queue items have been runnable (no hold) for over
# DISPATCH_STARVED_MIN minutes and no run pass has started a queue item in that time: it names them
# and the last pass's outcome. A standing hold past that long trips it too, led by the Stopped line,
# and the log's run start does not clear it then: a start ends the hold where it is written (agent-proof.sh,
# settle), so a hold that stands has seen no start since its first BLOCKED pass. A deep queue the passes are moving is not starved, and neither is one
# held on purpose (agent-hold), items the project share cap holds while passes start others (starved_items),
# high items behind a fleet at its pace target, or the load gates, whose alarm is
# fleet-thermal: a busy machine is not a broken queue, and any other gate still trips. Neither a hold nor load
# clears an urgent item from the human, which no limit may cut off. Only a run start counts: a hand start or a redispatch proves nothing
# about the pass, and on 11-04 a hand start would have hidden a gate that stopped every pass for
# 7.5h. A NOOP pass reads healthy to fleet-liveness, so this is what pages a queue nothing starts:
# the Sentinel watch queue-starved runs it. The board starves too: rows nobody judges never reach the
# queue, so it trips when rows wait unjudged and no pass has judged any that long, the human here or
# away (the fill judges either way; a fleet at its pace target holds them).
# (2026-11-05, while the human was away: 220 rows, no judge since 11-02, every pass stopped at held queue items.) And the
# low water starves: runnable under the low water (DISPATCH_LOW_WATER), rows a pass would pick, and no run start in
# twice DISPATCH_STARVED_MIN (low_starved), which is a fill that has stopped filling. A fill held on a board behind
# origin on every pass for over DISPATCH_STARVED_MIN with rows to pick trips on every return, starts or not
# (fill_held_streak): 2026-12-08, 33 held passes drained the queue while its last items still started.
cmd_starved() {
  local items board low last cut started why stopped dead kpi dry queue qrc human mine fill failing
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
  dead=$(stuck_rows) kpi=$(unowned_streak) fill=$(fill_held_streak "$cut") failing=$(starts_failing "$cut")
  # A run start in the window proves the passes move the queue, which clears the high items they work
  # through in order. It does not clear an urgent item they passed over: that one sits first in the
  # order, so a pass that started others and not it is held by something specific to it (2026-11-10:
  # four human urgent items sat 2h behind a weekly pace while other starts kept this healthy; a fresh ask too, ar-3468).
  if [ -z "$stopped" ] && [ -n "$started" ] && [ "$started" -ge "$cut" ] &&
    # bounded: a number, flag or timestamp; an epoch second or a count; a numeric setting
    ! jq -e --argjson cut "$cut" --argjson now "$(date +%s)" --argjson h "$DISPATCH_ASK_FRESH_H" "$ASK_JQ"'select(runs_now($now; $h) and .t != null and .t < $cut)' <<<"$queue" >/dev/null 2>&1; then
    starved_side "$dead" "$kpi" "$fill" "$failing"; return
  fi
  [ "$qrc" = 0 ] || { starved_side "$dead" "$kpi" "$fill" "$failing" || :; echo "agent-queue unreadable"; return 1; }
  starved_items "$cut" "$queue" "$started" || { starved_side "$dead" "$kpi" "$fill" "$failing" || :; echo "agent-queue unreadable"; return 1; }
  # A fleet at its pace target never reaches the fill, so its unjudged rows wait (below): no scan.
  board=''; [ -n "$TOTAL_LIVE" ] && [ "$TOTAL_LIVE" -ge "$TARGET" ] || board=$(board_starved "$cut")
  low=$(low_starved "$(( cut - DISPATCH_STARVED_MIN * 60 ))")
  [ -n "$stopped$items$board$low" ] || { starved_side "$dead" "$kpi" "$fill" "$failing"; return; }
  # A full fleet is working, not blocked (cmd_run): at its pace target no pass starts a high item,
  # so one waits on sessions finishing, and no pass reaches the fill there, so unjudged board rows
  # wait too (board_starved is not read). Only that case holds: an urgent item, a red (urgent at add) or a fresh
  # ask may preempt a runner session there, so one of those, a standing hold or low water still trips. On 11-11 this tripped 4h at 42 of 25 live sessions. Once the
  # fleet is under its target, a waiting item trips it at once.
  if [ -n "$TOTAL_LIVE" ] && [ "$TOTAL_LIVE" -ge "$TARGET" ] && [ "$TARGET_BY" != unread ] && [ -z "$stopped$low" ] &&
    ! grep -qE '\(urgent, |, (red|ask), ' <<<"$items"; then
    echo "held by a full fleet ($TOTAL_LIVE live sessions, the pace target is $TARGET$NEEDS_NOTE), so no queued item is starved"
    starved_side "$dead" "$kpi" "$fill" "$failing"; return
  fi
  # Held by load only when every closed gate is a load gate; an account with no room still starves,
  # and gate leaves that one out while another source has room, so room is read here from the verdict
  # gate reads too (ACCT_ROWS, asked once for both).
  acct_room || room=$?
  why=$(gate)
  if [ -n "$why" ] && ! sed 's/; /\n/g' <<<"$why" | grep -qvE '^(fleet-assess says HOLD|load )' &&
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
  starved_side "$dead" "$kpi" "$fill" "$failing" || :
  [ -z "$stopped" ] || { starve_mark hold; echo "$stopped"; }
  if [ -n "$items" ]; then
    starve_mark item; echo "runnable over ${DISPATCH_STARVED_MIN} min and not started:"
    sed 's/^/  /' <<<"$items"
  fi
  [ -z "$board" ] || { starve_mark unjudged; echo "$board"; }
  [ -z "$low" ] || { starve_mark low; echo "$low"; }
  echo "last run start: $(if [ -n "$started" ]; then date -d "@$started" '+%Y-%m-%d %H:%M'; else echo none in the record; fi); last pass: ${last:-none recorded}"
  return 1
}

# starved_run -- `fleet-dispatch starved`: cmd_starved's output and rc, led on a trip by a `reason:` line naming the
# branches it tripped on (starve_reason), which Sentinel puts in the page; every run rewrites STARVED_REC from those
# branches (starve_record), which stats publishes for the hub's starve line.
starved_run() {
  local rc=0 out starve_marks
  out=$(mktemp) || { echo "unreadable: no temp file for the probe's output"; return 2; }
  starve_marks=$(mktemp) || { rm -f "$out"; echo "unreadable: no temp file for the probe's marks"; return 2; }
  cmd_starved >"$out" || rc=$?
  # A pass clears every branch; a probe that failed (rc 2 and up) leaves the last record as it was.
  [ "$rc" = 1 ] || : >"$starve_marks"
  # A twin trips whatever else holds or moves the queue: no hold, load or run start clears it, since no
  # pass can start that item until one copy goes. So does a row-state record that fails to write every pass
  # (row_state_failing): no hold or start writes it. On a trip they go before the probe's own lines, whose last
  # one triage files the red under; on a clean probe they replace the body, which said nothing starved.
  local lead rsf
  lead=$(queue_twins)
  [ -z "$lead" ] || starve_mark twin
  rsf=$(row_state_failing)
  [ -z "$rsf" ] || { starve_mark rowstate; lead+="${lead:+$'\n'}$rsf"; }
  if [ -n "$lead" ]; then
    if [ "$rc" = 0 ]; then
      rc=1; printf '%s\n' "$lead" >"$out"
    else
      printf '%s\n' "$lead" | cat - "$out" >"$out.t" && mv "$out.t" "$out"
    fi
  fi
  [ "$rc" -gt 1 ] || starve_record "$starve_marks"
  [ "$rc" != 1 ] || starve_reason "$starve_marks"
  cat "$out"; rm -f "$out" "$starve_marks"
  return "$rc"
}

# queue_twins -> one line for each slug held in two or more active queue files, which agent-queue refuses every op
# on ('one item in 2 active files'), so dispatch can never start it; nothing when there is none. Read from the
# files' headers, as agent-queue's own lookup reads them. Two hosts adding one slug inside one sync gap made one
# (store-sync slug_twins settles that kind at the merge), and nothing paged for 4h: validate-ar-8107-225b6ad6, 2026-12-08.
queue_twins() {
  local q f files=()
  q=${AGENT_QUEUE_DIR:-$(store_dir queue 2>/dev/null)} || return 0
  for f in "$q"/{queued,running,waiting,review}/*.md; do [ ! -e "$f" ] || files+=("$f"); done
  [ "${#files[@]}" -gt 1 ] || return 0
  awk 'FNR == 1 { fm = 1 } fm && /^---$/ { fm = 0 }
    fm && sub(/^slug: */, "") { sub(/[ \t\r]+$/, ""); if ($0 != "") { n[$0]++; at[$0] = at[$0] " " FILENAME }; fm = 0 }
    END { for (s in n) if (n[s] > 1) printf "%s is one item in %d active files:%s; agent-queue refuses every op on it, so no pass starts it: keep the right copy and delete the other\n", s, n[s], at[s] }' \
    "${files[@]}" | sort
}

# starve_mark <branch>... -- notes each branch cmd_starved prints a trip for (hold, item, unjudged, low, fill, failing, stalled, twin, rowstate, or row:<key>
# for each stuck or unowned row) in the marks file of the starved_run that called it; nothing outside one.
starve_mark() {
  [ -z "${starve_marks:-}" ] || printf '%s\n' "$@" >>"$starve_marks"
}

# starve_record <marks file> -- STARVED_REC rewritten from those marks: starve_<branch> 0 or 1, starve_rows how many
# rows, each counted once, and ts; through a temp file of its own, so two runs at once never mix their lines.
starve_record() {
  local tmp
  mkdir -p "${STARVED_REC%/*}" && tmp=$(mktemp "$STARVED_REC.XXXXXX") || return 0
  jq -cRn '[inputs] as $m | {ts: (now | floor)}
    + ([("hold", "item", "unjudged", "low", "fill", "failing", "stalled", "twin", "rowstate") as $b | {("starve_" + $b): (if any($m[]; . == $b) then 1 else 0 end)}] | add)
    + {starve_rows: ($m | map(select(startswith("row:"))) | unique | length)}' <"$1" >"$tmp" &&
    mv "$tmp" "$STARVED_REC" || rm -f "$tmp"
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
  ! grep -qx low "$1" || why+=("up next under the low water with rows to pick and no start")
  ! grep -qx fill "$1" || why+=("the fill held on every pass over $DISPATCH_STARVED_MIN min on a board behind origin, with rows to pick")
  ! grep -qx failing "$1" || why+=("run passes failed more starts than they made over $DISPATCH_STARVED_MIN min")
  ! grep -qx stalled "$1" || why+=("dispatch at its pace target with most of its live sessions STALLED")
  ! grep -qx twin "$1" || why+=("a queue item in two active files, which no pass can start")
  ! grep -qx rowstate "$1" || why+=("the row-state record failed to write on every pass, so no stuck row can be named")
  [ "${#why[@]}" = 0 ] || printf 'reason: %s\n' "$(printf '%s; ' "${why[@]}" | sed 's/; $//')"
}

# starved_items <cut epoch> <runnable queue> <last run start> -- sets the caller's `items` to the lines of the
# urgent, high and run-now items queued before <cut> (cmd_starved), oldest first; fails when the queue does not parse.
starved_items() {
  # An item the project share cap holds (share_held) waits on a cap the human set, a deliberate hold like
  # agent-hold, so it is named and does not trip; the cap never holds the human's own urgent items or asks
  # (share_exempt). 2026-11-26: queue-starved tripped every pass on ar-5935, held by agent-runtime's share (ar-7870).
  # Only while a run started in the window: the cap lets a held item go when nothing else can start
  # (pick_item), so one still waiting with no start is starved. The sprint slots load first, or a
  # sprint item of a full project, which its slots pass (share_slotted), would read as held.
  local shared st='{"projects":{}}'
  if [ "${3:-0}" -ge "$1" ]; then sprint_rows_ready; share_state; st=$SHARE_STATE; fi
  # bounded: a number, flag or timestamp; an epoch second or a count; a numeric setting
  items=$(jq -cs --argjson cut "$1" --argjson now "$(date +%s)" --argjson h "$DISPATCH_ASK_FRESH_H" --slurpfile s <(printf '%s\n' "$st") "$ASK_JQ$SHARE_JQ"'
    [.[] | select((.priority == "urgent" or .priority == "high" or runs_now($now; $h)) and .t != null and .t < $cut)]
    | sort_by(.t) | .[] | . + {held: share_held($s[0]), line: "\(.slug) (\(.priority)\(if ((" " + (.tags // "") + " ") | contains(" red ")) then ", red" else "" end)\(if .priority != "urgent" and fresh_ask($now; $h) then ", ask" else "" end), queued \(.queued)"}' <<<"$2") || return 1
  shared=$(jq -r 'select(.held) | "\(.slug) (\(.project))"' <<<"$items" | paste -sd, | sed 's/,/, /g')
  [ -z "$shared" ] || echo "held by the project share cap, a deliberate hold, not starved: $shared"
  [ -z "$items" ] || items=$(jq -r 'select(.held | not) | .line + ")"' <<<"$items")
}

# starved_side <stuck_rows lines> [<unowned_streak lines>] [<fill_held_streak line>] [<starts_failing line>] -> the
# stalled_full and failing lines, the held fill's line, those rows under their header, then the
# KPI lines, and rc 1 when there is any: what trips cmd_starved on a return nothing else trips. Marks each of those
# branches (stalled, failing, fill) and each of those rows `row:<key>` in the starved_run's marks file (starve_mark).
starved_side() {
  local stalled
  stalled=$(stalled_full)
  [ -n "$1${2:-}${3:-}${4:-}$stalled" ] || return 0
  [ -z "$stalled" ] || { starve_mark stalled; echo "$stalled"; }
  [ -z "${4:-}" ] || { starve_mark failing; echo "$4"; }
  [ -z "${3:-}" ] || { starve_mark fill; echo "$3"; }
  [ -z "${starve_marks:-}" ] || { [ -z "$1" ] || awk '{print $1}' <<<"$1"; [ -z "${2:-}" ] || unowned_both; } | sed 's/^/row:/' >>"$starve_marks"
  if [ -n "$1" ]; then
    echo "board rows gated on what can never clear, or that route did not move on two passes in a row: (fleet-dispatch row-state --dry-run says why; a dead gate: notes ptask <project> --agent tag --remove <gate> <id>, plus --add the gate that replaced it, or drop the row)"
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
unowned_last() {
  local line
  line=$(tail -n 20 "$UNOWNED_LOG" 2>/dev/null | jq -Rr 'fromjson? // empty' 2>/dev/null |
    # bounded: an epoch and a minute count
    jq -rs --argjson now "$(date +%s)" --argjson stale "$DISPATCH_STARVED_MIN" --arg log "$UNOWNED_LOG" '
    map(select(type == "object" and (.board_unowned_rows | type) == "number")) | last // empty
    | ((.ts // "" | tostring | fromdateiso8601?) // null) as $t
    | (if $t == null then "age unknown" else ([($now - $t) / 60 | floor, 0] | max) as $m
       | "\($m) min ago\(if $m > $stale then ", stale" else "" end)" end) as $age
    | "last pass: board_unowned_rows=\(.board_unowned_rows) at \(.ts), \($age)\(if .over then ", above its bar" else "" end) (the synced KPI log \($log))"' 2>/dev/null)
  echo "${line:-no last-pass count either: $UNOWNED_LOG has no usable record}"
}

# unowned_streak -> two lines when the last two pass records of UNOWNED_LOG (unowned_record) both read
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
# route's ungate) that was unowned in the record before ($ROW_STATE_PREV) too, when route had room to take that move
# (no promote hold, and for any move but a link, which is never capped, no more capped moves than DISPATCH_EXIT_MAX),
# so it tried and did not move it. A settle row is no trip: reap's sweeps hold a row for DISPATCH_REAP_GRACE, or until
# its orphan timer, on purpose, and that timer bounds it (ar-8999). A backlog route drains over several passes is not a trip, nor is a row no route moves (no worker, a project dispatch does not list): that is the row-state report's. Nothing with no
# record younger than DISPATCH_STARVED_MIN, and no record before unless it is younger than twice that: a host that
# retakes the fleet lease keeps its last tenure's record until its first pass, and on 2026-12-11 razer's three-day-old
# one named four rows dropped or re-asked since (ar-5747); a dispatch that stopped is stopped_line's. On 2026-11-07 trader's Kalshi phases sat behind cancelled ask ybXZIM and nothing named them; reap now settles
# every cancel (settle_answered_gates, ar-8874), so a cancelled ask trips here only while its settle keeps failing.
stuck_rows() {
  local room=1
  kept_read "$ROW_STATE" "$DISPATCH_STARVED_MIN" '.rows | length' >/dev/null || return 0
  ! stage_held promote >/dev/null || room=''   # route_rows does not run while promote is held (exits_pass)
  # bounded: a number or flag with a null or zero default
  jq -r --slurpfile prev <(kept_read "$ROW_STATE_PREV" "$(( DISPATCH_STARVED_MIN * 2 ))" || echo '{}') --arg room "$room" --argjson max "${DISPATCH_EXIT_MAX:-0}" '
    ($prev[0].rows // [] | map(select((.live | not) and .move != null))) as $pm
    | ($room != "" and ($max == 0 or ($pm | map(select(.move | IN("link", "settle") | not)) | length) <= $max)) as $tried
    | ($pm | map({key: "\(.project)\t\(.key)", value: true}) | from_entries) as $was
    | .rows[]? | select((.live | not) and ((.why | contains(" never clears: "))
        or (.move != null and .move != "settle" and ($tried or (.move == "link" and $room != "")) and $was["\(.project)\t\(.key)"])))
    | "\(.key) (\(.project), \(.state)): \(.why)"' "$ROW_STATE" 2>/dev/null
  return 0
}

# low_starved <cut epoch> -> a line when runnable is under the low water (DISPATCH_LOW_WATER), no run pass has
# started a queue item since <cut> (twice DISPATCH_STARVED_MIN), and the board has rows a pass would
# pick: the top-up is not happening. Else nothing. Rows waiting on a judge are board_starved's.
low_starved() {
  local depth started n lw=$DISPATCH_LOW_WATER
  depth=$(queue_depth)
  [ "$depth" -lt "$lw" ] 2>/dev/null || return 0
  started=$(last_run_start)
  [ -z "$started" ] || [ "$started" -lt "$1" ] || return 0
  n=$(picks "$(all_open)" "$lw" | grep -c . || true)
  [ "$n" -gt 0 ] || return 0
  echo "runnable $depth under the low water $lw with no run start since $(date -d "@$1" +%H:%M), and $n board row(s) a pass would pick"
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
# live_counts read (LIVE_JQ over the fleet-sessions state); else nothing, and nothing outside a pace_target. A count of the state, no time constant: the jam lasts as long as the slots stay
# held, and any pass at the target starts nothing, so the run-start and full-fleet returns would read it as healthy.
# Why: on 2026-12-15 idle landers left by the forgejo outage held about 30 of 39 slots, dispatch sat at its target
# starting nothing, and no red fired (plan plsea-look-at-all-composed-chipmunk P5).
stalled_full() {
  [ "${TARGET_BY:-unread}" != unread ] && [ "$TOTAL_LIVE" -ge "$TARGET" ] || return 0
  # bounded: a count
  live_counts | jq -r --argjson target "$TARGET" 'select(.live >= $target and .stalled * 2 > .dispatch)
    | "dispatch is at its pace target (\(.live) live sessions, the target is \($target)) with \(.stalled) of its \(.dispatch) live dispatch sessions STALLED, holding the slots so nothing starts (fleet-sessions close gives the verdict on each)"' 2>/dev/null
}

# fill_held_streak <cut epoch> -> one line when every real pass since before <cut> held its fill on a board behind
# origin (FILL_HELD_REC, fill_held_record: the run's first held pass before <cut>, its last at or after it), and the
# board has rows a pass would pick (picks, as low_starved reads them); else nothing. A run start does not clear it:
# the queue's own items still start while no row reaches it, so low_starved never saw the 2026-12-08 drain.
fill_held_streak() {
  local n first last rows
  read -r n first last 2>/dev/null <"$FILL_HELD_REC" || return 0
  [[ "${n:-}" =~ ^[1-9][0-9]*$ && "${first:-}" =~ ^[0-9]+$ && "${last:-}" =~ ^[0-9]+$ ]] || return 0
  [ "$first" -lt "$1" ] && [ "$last" -ge "$1" ] || return 0
  rows=$(picks "$(all_open)" 999 | grep -c . || true)
  [ "$rows" -gt 0 ] || return 0
  echo "the fill held on $n passes in a row since $(date -d "@$first" +%H:%M): this store could not be brought up to origin, so $rows board row(s) a pass would pick wait unpromoted (the fill held lines: agentctl logs fleet-dispatch; the sync's: $(store_root)/.sync/sync.log)"
}

# board_starved <cut epoch> -> a line naming the unjudged rows when the board has some and no verdict
# was written since <cut>, the human here or away (a pass judges either way); else nothing. An `error`
# verdict counts as written, and so does a budget stop's touch: a pass whose judge fails or stops
# already publishes FAILED or BLOCKED (settle), which fleet-liveness reads.
board_starved() {
  local judged n
  judged=$(stat -c %Y "$VERDICTS" 2>/dev/null || echo 0)
  [ "$judged" -lt "$1" ] || return 0
  n=$(unjudged_rows | grep -c . || true)
  [ "$n" -gt 0 ] || return 0
  if [ "$judged" = 0 ]; then judged=never; else judged=$(date -d "@$judged" -Iminutes); fi
  echo "$n board rows unjudged, none judged since $judged"
}

# sprint-stalled -- rc 1 naming each agent-lane row of an open sprint (SPRINT_ROW) left DISPATCH_STARVED_MIN
# minutes or longer unstarted (so no session holds it), with no active queue item on it and nothing it waits on:
# no gate pending or dead (a dead one is queue-starved's, stuck_rows) and nothing row_off_set names. A verdict
# holding the row, or no worker taking it, is the stall itself, so rows are read as suggest reads them, verdicts
# ignored, and each line names the row's last verdict. First sightings live in $DIR/sprint-stalled.tsv, as
# unstart_orphans keeps its own; a row that stops being one counts again from its next sighting. A promote or
# dispatch hold (agent-hold) is deliberate: nothing trips and the sightings restart. A failed read is rc 2 `unreadable:`
# (Sentinel's UNKNOWN). Event-free by necessity: an unowned row has no event, so the watch sprint-stalled
# samples it. Why: on 2026-11-21 v0.5.5 held 25 open rows, none queued, and nothing paged (ar-4333).
cmd_sprint_stalled() {
  local seen_f="$DIR/sprint-stalled.tsv" verdicts="$VERDICTS" cands linked board now first key project seen='' out='' keys='[]' last stopped n=0 pw
  mkdir -p "$DIR"
  if stage_held promote >/dev/null || stage_held dispatch >/dev/null; then
    rm -f "$seen_f"
    echo "promote or dispatch is held (agent-hold), so no sprint row is stalled"; return 0
  fi
  stall_reads linked board || return 2
  # cmd_candidates reads an empty board or worker table as no rows, which would wipe the sightings.
  jq -e 'has("sprints")' >/dev/null <<<"$board" || { echo "unreadable: notes board --json failed or has no sprints"; return 2; }
  cands=$(VERDICTS=/dev/null SUGGEST=1 SPRINT_ONLY=1 cmd_candidates | jq -c 'select((.owner // .lane) == "agent"
    and (.gate_wait // "") == "" and (.off // "") == "")')
  now=$(date +%s)
  while IFS=$'\t' read -r project key; do
    [ -n "$key" ] || continue
    grep -qxF "$project"$'\t'"$key" <<<"$linked" && continue
    first=$(K="$project"$'\t'"$key" awk -F'\t' '$1"\t"$2 == ENVIRON["K"] { print $3; exit }' "$seen_f" 2>/dev/null)
    first=${first:-$now}
    seen+="$project"$'\t'"$key"$'\t'"$first"$'\n'
    [ $(( now - first )) -ge $(( DISPATCH_STARVED_MIN * 60 )) ] || continue
    keys=$(jq -c --arg k "$project"$'\t'"$key" '. + [$k]' <<<"$keys")
  done < <(jq -r '"\(.project)\t\(.key)"' <<<"$cands")
  printf '%s' "$seen" > "$seen_f.new" && mv "$seen_f.new" "$seen_f"
  [ "$keys" != '[]' ] || { echo "no open sprint row has gone ${DISPATCH_STARVED_MIN} min with no queue item, session or gate ($(grep -c . <<<"$seen" || true) unowned for less)"; return 0; }
  # The last verdict of each stalled row: one read of the cache, the one judged_keys reads.
  last=$(jq -rn --slurpfile k <(printf '%s\n' "$keys") 'reduce (inputs | select(.lane == "agent")) as $v ({};
      "\($v.project)\t\($v.key)" as $x | if ($k[0] | index($x)) != null then .[$x] = "\($v.verdict)\(if ($v.reason // "") != "" then ": \($v.reason)" else "" end)" else . end)
    | to_entries[] | "\(.key)\t\(.value)"' "$verdicts" 2>/dev/null)
  pw=$(plan_wait)
  echo "open sprint rows with no queue item, no session and nothing they wait on for ${DISPATCH_STARVED_MIN}+ min:"
  while IFS=$'\t' read -r project key first; do
    jq -e --arg k "$project"$'\t'"$key" 'index($k) != null' <<<"$keys" >/dev/null || continue
    n=$(( n + 1 )) out+="${out:+, }$key"
    jq -r --arg pw "$pw" --arg min "$(( (now - first) / 60 ))" --arg v "$(K="$project"$'\t'"$key" awk -F'\t' '$1"\t"$2 == ENVIRON["K"] { print substr($0, length($1) + length($2) + 3); exit }' <<<"$last")" \
      --arg p "$project" --arg k "$key" 'select(.project == $p and .key == $k)
      | "  \(.key) (\(.project)\(if (.uncommitted // 0) == 1 then ", uncommitted" else "" end), \($min) min)"
        + (if (.nobody // "") != "" then "; no worker takes it: \(.nobody)" else "" end)
        + (if .plan == true then "; \($pw)" else "" end)
        + (if $v != "" then "; last verdict \($v)" else "; never judged" end)' <<<"$cands"
  done <<<"$seen"
  stopped=$(stopped_line)
  [ -z "$stopped" ] || echo "$stopped"
  echo "$n open sprint row(s) stalled: $out (fleet-dispatch suggest says why each waits)"
  return 1
}

# plan_wait -> why a #plan row waits, for the stalled probes: inbox-plan splits it, and when that runner is
# off or its override is malformed (`agentctl enabled` rc 1) the line adds agentctl's own words for it, since
# nothing splits the row until it is fixed (ar-6987: three bnb-studios rows read "waits on inbox-plan" while
# the human had it off since 2026-11-29). Any other failure (no agentctl) keeps the plain line.
plan_wait() {
  local s='#plan, waits on inbox-plan' why rc=0
  why=$(agentctl enabled inbox-plan 2>&1 >/dev/null) || rc=$?
  [ "$rc" != 1 ] || s+=", but ${why//;/,}"
  printf '%s' "$s"
}

# stall_reads <linked var> <board var> [story var] [items var] -- loads the gates, then sets the caller's named locals: <linked var> to one
# "<project>\t<key>" line per row a live queue item names in row: or takes:, <board var> to notes board --json,
# [story var] to the slug of each live item with no row, one a line (a story row names it, ROW_STATE_JQ), and [items var]
# to the `agent-queue list --json` lines those came from (owned_started reads them); the reads every
# probe of open rows starts from. rc 2 with an `unreadable:` line when one fails, or when no worker is configured (every row would read as no worker's).
stall_reads() {
  local -n sr_linked=$1 sr_board=$2
  load_gates
  [ -z "${GATES_FAILED:-}" ] || { echo "unreadable: $GATES_FAILED"; return 2; }
  sr_linked=$(agent-queue list --json 2>/dev/null) || { echo "unreadable: agent-queue list --json failed"; return 2; }
  if [ -n "${3:-}" ]; then
    local -n sr_story=$3
    sr_story=$(jq -r 'select(.state != "done" and ((.row // "") == "")) | .slug' <<<"$sr_linked")
  fi
  if [ -n "${4:-}" ]; then
    local -n sr_items=$4
    sr_items=$sr_linked
  fi
  sr_linked=$(jq -r 'select(.state != "done") | ([(.row // "") | select(. != "")] + [(.takes // "") | split(" ")[] | select(. != "")]) | .[] | sub(":"; "\t")' <<<"$sr_linked")
  sr_board=$(notes board --json 2>/dev/null) && jq -e 'has("rows")' >/dev/null <<<"$sr_board" || { echo "unreadable: notes board --json failed or has no rows"; return 2; }
  [ -n "$(workers)" ] || { echo "unreadable: no workers in $DISPATCH_WORKERS"; return 2; }
}

# requested-stalled -- rc 1 naming each open #requested agent row the human asked for (asker_map: an agent's
# own #requested is not a want) that has sat 72 hours or longer since its board date with no active
# queue item. A row dispatch holds on purpose is not a stall: a dispatch hold (agent-hold), an open gate or
# child (gate_wait, gated, off), nor is a row of a project the human turned off (off_project, ar-7109). Everything else is: a verdict that never became a start, a project or tier
# no worker takes (`nobody`), a row dispatch does not list, a row behind an item that holds its area. Each line names the reason and the row's last
# verdict, so the row is started or reported, never silent (ar-6888). A row candidates does not list has its gates read
# from its board tags as candidates reads them (load_extras), and its project's reason (unlisted_projects): al-12 and
# mkt-42 tripped on asks still pending, and five rows read only "dispatch does not list it" (ar-9843). A held area names
# its holder (held_areas, area_holders), not "runnable". The age is the row's own
# date, so nothing is stored between runs. A failed read is rc 2 `unreadable:` (Sentinel's UNKNOWN). Event-free
# by necessity: an unowned row has no event, so the watch requested-stalled samples it.
cmd_requested_stalled() {
  local linked board items facts stalled now n out='' max_h=72 project key h listed tags why w p r   # max_h: hours a human-asked row may sit unstarted before it is reported (priority.md: urgent means this week)
  local -a rows=()
  local -A unl=()
  if stage_held promote >/dev/null || stage_held dispatch >/dev/null; then
    echo "promote or dispatch is held (agent-hold), so no requested row is stalled"; return 0
  fi
  stall_reads linked board '' items || return 2
  asker_map
  now=$(date +%s)
  # Only the profiles the candidates walk (DISPATCH_PROFILES); a malformed date is skipped, not fatal to the read.
  # bounded: one entry per asking role; a number, flag or timestamp
  stalled=$(jq -c --argjson askers "$ASKER_MAP" --argjson now "$now" --argjson max "$max_h" --arg profs " $DISPATCH_PROFILES " '
      .rows[] | select((.profile as $pf | $profs | contains(" \($pf) ")) and .lane == "agent" and (.owner // "agent") == "agent" and .state == "open" and (.requested == true or ((.tags // []) | index("requested")) != null)
        and (($askers[.id // ""] // "") != "agent") and ((.since // "") | test("^[0-9]{4}-[0-9]{2}-[0-9]{2}$")))
      | {project, key: .id, since, tags: ((.tags_cased // .tags // []) | join(" ")), h: (($now - (.since + "T00:00:00Z" | try fromdate catch $now)) / 3600 | floor)} | select(.h >= $max)' <<<"$board") || { echo "unreadable: the board feed could not be read for requested rows"; return 2; }
  [ -n "$stalled" ] || { echo "no open requested row has sat ${max_h}h unstarted"; return 0; }
  # The candidate and verdict maps are too big for an argument (the verdict cache is tens of thousands of lines), so they go in files.
  facts=$(mktemp -d) || { echo "unreadable: no scratch dir"; return 2; }
  scratch_run "$facts" requested_stalled_rows
}

# requested_stalled_rows -- cmd_requested_stalled's read past its scratch dir $facts, in cmd_requested_stalled's locals.
requested_stalled_rows() {
  REQUESTED_ONLY=1 SUGGEST=1 VERDICTS=/dev/null cmd_candidates > "$facts/cands.jsonl" || { echo "unreadable: fleet-dispatch candidates failed"; return 2; }
  jq -sc 'map({key: "\(.project)\t\(.key)", value: {gate_wait, off, gated, gates, nobody, plan}}) | from_entries' "$facts/cands.jsonl" > "$facts/cands.json" ||
    { echo "unreadable: fleet-dispatch candidates did not parse"; return 2; }
  # Each held area as "<project>/<area>" to its holders, "<slug> (<state>)", the holder's state from the queue read.
  held_areas "$facts/cands.jsonl" > "$facts/held.json" && area_holder_map "$items" > "$facts/holders.json" ||
    { echo "unreadable: the queue items holding an area could not be read"; return 2; }
  jq -c 'select(.lane == "agent") | {key: "\(.project)\t\(.key)", value: "\(.verdict)\(if (.reason // "") != "" then ": \(.reason)" else "" end)"}' \
    "$VERDICTS" 2>/dev/null | jq -sc 'from_entries' > "$facts/last.json" || echo '{}' > "$facts/last.json"
  readarray -t rows < <(jq -r --arg pw "$(plan_wait)" --slurpfile c "$facts/cands.json" --slurpfile l "$facts/last.json" \
      --slurpfile hd "$facts/held.json" --slurpfile ho "$facts/holders.json" '
      "\(.project)\t\(.key)" as $k | ($c[0][$k] // null) as $r | ($hd[0][$k] // null) as $a
      | select($r == null or ((($r.gate_wait // "") == "") and ($r.off // "") == "" and (($r.gated // false) != true or (($r.gates // "") | test("hold/") | not))))
      # A unit separator, not a tab: a tab is IFS whitespace, and read folds an empty field into the next.
      | "\(.project)\u001f\(.key)\u001f\(.h)\u001f\(if $r == null then 0 else 1 end)\u001f\(.tags)\u001f"
        + (if $r == null then "" elif ($r.nobody // "") != "" then "no worker takes it: \($r.nobody)"
           elif $r.plan == true then $pw
           elif $a != null then ("\(.project | ascii_downcase)/\($a)" as $pa | "waits on area \($pa), which \($ho[0][$pa] // "a queue item") holds")
           else "listed and runnable, no pass started it" end)
        + (if $l[0][$k] != null then "; last verdict \($l[0][$k])" else "; never judged" end)' <<<"$stalled")
  r=$(unlisted_reasons "${rows[@]}") || { echo "unreadable: notes projects failed, so which projects dispatch lists is unknown"; return 2; }
  while IFS=$'\t' read -r p why; do [ -z "$p" ] || unl[$p]=$why; done <<<"$r"
  for r in "${rows[@]}"; do
    IFS=$'\x1f' read -r project key h listed tags why <<<"$r"
    grep -qxF "$project"$'\t'"$key" <<<"$linked" && continue
    [ -z "$(off_project "$project")" ] || continue
    if [ "$listed" = 0 ]; then w=$(unlisted_row_why "$tags" "$key" "$project" "${unl[$project]:-}") || continue; why=$w$why; fi
    n=$(( ${n:-0} + 1 )) out+="${out:+, }$key"
    echo "  $key ($project, ${h}h): $why"
  done
  [ "${n:-0}" -gt 0 ] || { echo "every requested row past ${max_h}h is started, queued, held on purpose or on an off project"; return 0; }
  echo "$n requested row(s) unstarted past ${max_h}h: $out (fleet-dispatch suggest says why each waits)"
  return 1
}

# area_holder_map <queue items, one JSON a line> -> {"<project>/<area>": "<slug> (<state>), ..."}, the area lower-cased
# as held_areas names it, each holder's state from the queue read.
area_holder_map() {
  local h; h=$(area_holders) || return 1
  jq -Rn --slurpfile st <(jq -sc 'map({key: .slug, value: .state}) | from_entries' <<<"$1") '
    [inputs | select(. != "") | split("\t") | {a: (.[1] | ascii_downcase), h: "\(.[0]) (\($st[0][.[0]] // "active"))"}]
    | group_by(.a) | map({key: .[0].a, value: (map(.h) | join(", "))}) | from_entries' <<<"$h"
}

# unlisted_reasons <row lines> -> "<project>\t<why dispatch does not list it>" for each project with a row candidates
# left out (field 4 is 0), read once for them all; nothing when there is none.
unlisted_reasons() {
  local r p listed; local -a ps=()
  for r in "$@"; do IFS=$'\x1f' read -r p _ _ listed _ <<<"$r"; [ "$listed" = 1 ] || ps+=("$p"); done
  [ "${#ps[@]}" -gt 0 ] || return 0
  readarray -t ps < <(printf '%s\n' "${ps[@]}" | sort -u)
  unlisted_projects "${ps[@]}"
}

# unlisted_row_why <tags> <key> <project> <its unlisted reason> -> why dispatch does not list the row, or rc 1 when a gate
# holds it on purpose: its gates as candidates reads them (load_extras: the row's tags that are gates), one not clear or a #hold/.
unlisted_row_why() {
  local g gates='' gw=''
  for g in $1; do [ -z "${GATE_ST[$g]+x}" ] || gates+="${gates:+ }$g"; done
  [ -z "$gates" ] || gw=$(gate_wait "$gates" "$2")
  [ -z "$gw" ] && [[ " $gates" != *" hold/"* ]] || return 1
  if [ -n "$4" ]; then echo "dispatch does not list project $3: $4"; else echo "dispatch does not list it, though it lists its project"; fi
}

# ROW_STATE_JQ: the Board contract (QUEUE.md "Board contract"; plan mighty-dawn P1, ar-7751) over `notes board --json`,
# run after $ROW_JQ, with $linked, $asks, $story, $c, $jv, $g and $offp from row_state_facts, $unl (unlisted_projects) and $sheets
# (the decision sheets the human answered among those rows' #ask/<id> gates), $profs the profiles read,
# $pw plan_wait's words, $prules and $hrules (DISPATCH_PLAN_RULES, DISPATCH_HUMAN_RULES) and $capkeys (the capabilities.md
# keys, capability_keys). `row_state` gives one open
# agent row its state, the owner that moves it, whether that owner is live, and why: the first fit of started (a started row
# no live item names takes move settle: its item ended during the pass, and route runs reap's settle on it, ar-8999; one
# row_owned counts owned, $owned from owned_started, reads its owner instead, since the orphan pass never settles it, and
# one only gated phase rows own carries `after_any` on them, so chain reads it unowned with no move, the streak's, once
# no one of them is live (an id outside these rows counts as live, as row_owned would): ar-9104), parent,
# project off (a backfill project's row is live), a row its project's sheet line decides (on_line: an off project's, a core
# project's that is not core work, or one of a project dispatch does not list), waits with move ungate (an #after/ on a row dropped or never filed, as
# agent-queue gate reads it, with no fix its why names: route takes the gate off and the judge reads the row again;
# plan mighty-dawn P13, ar-7842; or a dead #outbox/, whose why says to take it off, route gating it on any open row filed
# #from/ that item instead, as agent-queue outbox-filed would: ar-8441; or a #pr/ on a PR closed unmerged, which agent-queue
# gate reads dead, route taking it off with nothing to follow: ar-8175 waited on .dotfiles#4872 for good, ar-8776), human (a row that needs shaping and already waits on an #ask/, since its answer decides the row), waits
# (an #after/ on a row that can still clear, ahead of shaping: bk-315 read shaping while promote waited on bk-308),
# human-merge (a gated one reads its gate), the judge's skip where it names the sheet or a gate, a kind off, shaping, waits (a gate or a scope
# hold), human (a failed-run hold), the judge's other skips, waits on its area (an active item holds it, by picks' own
# area_held: plan why-is-rest-of-floating-cascade P7, ar-7854), waits on the row ahead (`ahead`: picks takes another row
# of its free area first, picks_ranked, ar-8230) and ready. A row no worker or judge reads (a DISPATCH_T3_SKIP
# word, a kind off, no worker takes it) goes to the human by to_sheet; a row no state fits has state and owner none,
# and a tier-3 row (t3_rows) is dispatch's, never "no worker". The judge's skip is a raw fact here: its latest
# in-force verdict, mapped by its rule (skip_move), and nothing reads an exit stamp. A row route_rows moves carries
# `move` (shape, sheet, project, gate, ungate, link or settle) and reads not live until it has moved. An open row that is an
# open item's unlinked story row (its last `item: <slug>` line, $story), and that no live item names, is linked to it
# in place in any state, since until then that line is the only link and a rebrief or a drop loses it (ar-7563,
# ar-6518). It keeps its state and why and only carries the move, so a link that fails never takes a live row off
# dispatch or hides why a dead one is held; a shape or sheet row reads story instead, so it is neither shaped nor
# sheeted, and a gate, ungate or project move runs first, the link following on a later pass. A doing row keeps its
# state (route moves open rows only). A row
# fleet-triage triage filed by key, and check(epics), is its own writer's (bench_keyed, ar-6265): no move. A
# gate that never clears, or a human row no ask puts to the human, is not live, but #ask/<sheet>/left (the human's
# leave on a decision sheet, plan naur P4) is the human's and live; an #rbw/ gate is asked when an open
# ask names its entry as a whole word (an open sheet does: its line names it) or the human answered an ask on the row
# (its #ask/<id> cleared, as a sheet's start leaves it, or #ask/<id>/left), and a movable row whose only fault is an
# unasked #rbw/ gate joins the decision sheet (rule rbw, mighty-dawn P12), its line naming the secret. Shaping by size or brief skips an epic, and a shaping row behind a gate of its own reads that gate, since promote refuses it until the gate clears. `chain` is the least fixpoint over
# #after/ links between agent rows: a row waiting on one whose owner is not live is not live either, a cycle
# included. The output is {board_unowned_rows, counts, rows}: the rows with no live owner, the count per state and
# owner, and every row, those with no live owner first.
ROW_STATE_JQ='
($linked | split("\n") | map(select(. != "") | {key: ., value: true}) | from_entries) as $l
| ($owned | split("\n") | map(select(. != "") | split("\t") | {key: "\(.[0])\t\(.[1])", value: {by: .[2], after: (.[3] // "" | split(" ") | map(select(. != "")))}}) | from_entries) as $ow
| ($story | split("\n") | map(select(. != "") | {key: ., value: true}) | from_entries) as $sl
| ($sheets | split("\n") | map(select(. != "") | {key: ., value: true}) | from_entries) as $sh
| ($asks | [scan("[A-Za-z0-9_.-]+") | sub("[.]+$"; "") | {key: ., value: true}] | from_entries) as $aw | $c[0] as $c | $jv[0] as $jv | $g[0] as $g | $offp[0] as $offp | $unl[0] as $unl
| ($prules | split(" ") | map(select(. != ""))) as $plan_rules | ($hrules | split(" ") | map(select(. != ""))) as $human_rules
| ($capkeys | split("\n") | map(select(. != ""))) as $keys
| ([.rows[]? | .id // empty | {key: ., value: true}] | from_entries) as $ids
| .open_of as $oo
| def st($s; $o; $live; $why): {state: $s, owner: $o, live: $live, why: $why};
def human($live; $why): st("human"; "the human, by one ask"; $live; $why);
# sheet: the recommendation on its line is the human sheet only for an act the human must do: a capabilities.md key, or
# rule rbw, a secret only the human adds. Any other row (a kind off, a human-merge row) recommends leave: ar-5891 (kind
# design off) and hc-1028 (auth, human-merge) reached the human sheet with no key (ar-7830).
def sheet($why; $rule; $cap):
  st("human"; "the decision sheet, by route"; false; $why)
  + {move: "sheet", rule: $rule, cap: $cap,
     rec: (if $cap != "" then "sheet, capability: \($cap)" elif $rule == "rbw" then "sheet" else "leave" end)};
def shape($why): st("shaping"; "a shaping item, by route"; false; $why) + {move: "shape"};
# waits_gate($own; $texts): the gate a waits skip names: pr/<owner>/<repo>/<N> for the first <owner>/<repo>#<N>, else
# after/<id> for the first row id not $own, searching each text in turn with its #of/ and #after/ links cut; null with none.
def waits_gate($own; $texts):
  first($texts[] | gsub("(^|\\s)#(of|after)/\\S*"; "") as $t
    | ([$t | match("\\b[A-Za-z0-9_.-]+/[A-Za-z0-9_.-]+#[0-9]+\\b"; "g").string] | first) as $pr
    | if $pr != null then "pr/\($pr | split("#")[0])/\($pr | split("#")[1])"
      else first($t | match("\\b[a-z]{2,4}-[0-9]+\\b"; "g").string | select(. != $own) | "after/\(.)") end) // null;
# skip_move($s): the state the judge skip $s gives this row, by its rule (policy.md "Always skip"): waits on the gate it
# names when the judge read the rest as one it would start (S or M, clear, agent-only, one area) and an #after/ names a
# row on the board, else shaping; a plan rule is shaping; a human rule is the sheet only when its capability is a
# capabilities.md key ($keys); a non-key (a decision class) is a choice, an ask and never a sheet row: shaping with rec
# ask, whose brief posts it (shape_brief; 30 lines asked the sheet for `external`, show-me-all-347 P4); none is shaping.
# Any other rule is skipped, which no route moves.
def skip_move($s):
  (.raw // .text // "" | sub("^- \\[.\\] "; "") | sub("<!--.*$"; "")) as $body
  | if $s.rule == "waits" then
      waits_gate(.id; [$s.reason // "", $body]) as $gate
      | if $gate != null and $s.fits and (($gate | startswith("after/") | not) or $ids[$gate[6:]] == true) then
          st("waits"; "the clearer of its gate, by route"; false; "\($s.why), to be gated #\($gate)") + {move: "gate", gate: $gate}
        else shape("\($s.why), and it names no gate it can wait on") end
    elif ($plan_rules | index($s.rule)) != null then shape($s.why)
    elif ($human_rules | index($s.rule)) != null then
      (if any($keys[]; . == $s.cap) then sheet("\($s.why) (\($s.cap))"; $s.rule; $s.cap)
       elif $s.cap != "" then shape("\($s.why), and its human step is a \($s.cap) decision, which is an ask, not a sheet line") + {rec: "ask", cap: $s.cap}
       else shape("\($s.why), and it names no person") end)
    else st("skipped"; "none"; false; "\($s.why): a rule no route maps") end
  | . + {judge_rule: $s.rule, judge_call: $s.judge_call};
def row_state:
  . as $row | .id as $id | "\(.project)\t\(.id)" as $k | ($c[$k] // null) as $r | ($r.off // "") as $off
  | [(.tags_cased // .tags // [])[] | . as $t | ($g["\($t)@\($id)"] // $g[$t]) | select(. != null and .st != "clear") | . + {t: $t}] as $open
  | (first($jv[$k] // empty | select($r != null and (.line == "*" or .line == $r.line) and (.dsig == "*" or .dsig == $r.dsig))) // null) as $v
  | (if $v.skip == true and ($r.gated // false) != true then $v else null end) as $skip
  | ((.type // "") != "epic" and (bench_keyed | not) and "\(.type)(\(.area))" != "check(epics)") as $movable
  | (if $skip != null and $movable then skip_move($skip) else null end) as $sm
  | [if $r.plan == true or any((.tags_cased // .tags // [])[]; . == "plan") then "#plan" else empty end,
     if (.type // "") != "epic" and ((.size // "" | ascii_downcase) | IN("l", "xl")) then "size \(.size | ascii_upcase)" else empty end,
     if (.type // "") != "epic" and .unbriefed == true then "no brief" else empty end] as $shape
  | any((.tags_cased // .tags // [])[]; . as $t | test("^ask/[^/]+(/left)?$")
      and (endswith("/left") or ((($g["\($t)@\($id)"] // $g[$t]) // {}).st == "clear"))) as $asked
  | [$open[] | select((.t | startswith("rbw/")) and .st != "dead" and ($asked | not) and ($aw[.t | split("/") | last] | not)) | .t] as $unasked
  | [$open[] | if (.t | test("^ask/[^/]+/left$")) then empty
      elif .st == "dead" then "#\(.t) never clears: \(.why)"
      elif (.t | startswith("hold/row-")) then "#\(.t) holds this one row, and no ask puts it to the human"
      elif IN(.t; $unasked[]) then "#\(.t) has no open ask for the human to add it"
      else empty end] as $bad
  | [$open[] | select(.st == "dead" and (((.t | startswith("after/")) and (.why | test(": that row was dropped, |: no board row has that id$")))
      or (.t | startswith("outbox/")) or ((.t | startswith("pr/")) and (.why | test(" closed unmerged, "))))) | .t] as $ungate
  | def gated_state:
      (if ($unasked | length) > 0 and ($bad | length) == ($unasked | length) and $movable then
        sheet("no ask puts its secret to the human: \($unasked | map(sub("^rbw/+"; "")) | join(", ")) not in rbw yet"
          + ([if ($shape | length) > 0 then "it also needs shaping (\($shape | join(", ")))" else empty end,
              if ($off | startswith("kind ")) then $off else empty end] | map("; " + .) | join("")); "rbw"; "")
      else
        (if any($open[]; .t | test("^(ask|rbw|hold/(row|human)-)")) then human(true; "") else st("waits"; "the clearer of its gate"; true; "") end)
        + (if ($bad | length) > 0 then {live: false, why: ($bad | join("; "))} else {why: ([$open[] | "#\(.t)"] | join(", "))} end)
      end)
      + {after: [$open[] | .t | select(startswith("after/")) | .[6:]]};
  # on_line($s; $why; $then): a row the one line of its project on the decision sheet decides (move project): a project
  # dispatch lists none or only part of (unlisted_projects, state human), one on DISPATCH_OFF_PROJECTS (project off) or a
  # row of a core project that is not core work (core-only). The line asks the human to start the project or send its
  # rows to its Inbox, recommending leave for a row with a brief and inbox otherwise (rec; never start, which only the
  # human can carry out), so recs settles it. Gated on that line, or any other gate, it reads that gate; a leave
  # (#ask/<sheet>/left) or a start (#ask/<sheet>, cleared, on a sheet the human answered: $sh) is the answer of the human
  # and live, and $then says what follows a start. Any other cleared #ask/<id> is no start: the row goes on the line.
  def on_line($s; $why; $then):
    [(.tags_cased // .tags // [])[] | select(test("^ask/[^/]+(/left)?$"))] as $said
    | if any($said[]; endswith("/left")) then st($s; "the human, by one ask"; true; "\($why); the human left its rows on the agent board")
      elif ($open | length) > 0 then gated_state
      elif any($said[]; $sh[.[4:]]) then st($s; "the human, by one ask"; true; "\($why); the human answered start, so \($then)")
      else st($s; "its project line on the decision sheet, by route"; false; $why)
        + {move: "project", rec: (if .unbriefed == true then "inbox" else "leave" end)} end;
  # to_sheet($why; $rule): a row of a listed project no worker or judge reads (the human-merge list, a kind off, no
  # worker takes it, ar-7864) goes to the human: its gates first, an answer the human gave on its sheet line is theirs (a
  # start that cannot start does not sheet it again), else the decision sheet when route can move it; $why names a tag without its # (sheet_text drops #words).
  def to_sheet($why; $rule):
    if ($open | length) > 0 then gated_state
    elif $asked then human(true; "\($why); the human answered its decision sheet line")
    elif $movable then sheet($why; $rule; "")
    else human(false; "\($why), and no ask puts it to the human") end;
  if $l[$k] then st("started"; "its queue item"; true; "")
    elif ($oo[$id] // 0) > 0 then st("parent"; "its child rows"; true; "\($oo[$id]) open child row(s)")
    elif .state == "doing" and $ow[$k].by == "item" then st("started"; "the queue item that holds it or its plan"; true; "")
    elif .state == "doing" and $ow[$k].by == "gated" then st("started"; "the gated phase row of its plan"; true; "") + {after_any: $ow[$k].after}
    elif .state == "doing" then st("started"; "reap, by route"; false; "started with no live queue item") + {move: "settle"}
    elif ($offp[.project] // "" | startswith("backfill: ")) then st("project off"; "none while the project is off"; true; $offp[.project])
    elif $offp[.project] != null then on_line("project off"; $offp[.project]; "dispatch takes it once the project is back on")
    elif ($off | startswith("core-only")) then on_line("core-only"; $off; "dispatch takes it once the project leaves core-only")
    elif $r == null and $unl[.project] != null then on_line("human"; "dispatch does not list project \(.project): \($unl[.project])"; "dispatch lists it once the project starts")
    elif $r == null then st("none"; "none"; false; "dispatch does not list it, though it lists its project")
    elif ($ungate | length) > 0 then
      ([$ungate[] | select(startswith("after/")) | "#\(.)"] | if length > 0 then [join(", ") + " waits on a row dropped or never filed"] else [] end)
        + [$ungate[] | select(startswith("outbox/")) | "#\(.) waits on an outbox line no longer there (triage filed it and the rewrite missed, or it was dropped)"]
        + [$ungate[] | select(startswith("pr/")) | "#\(.) waits on a PR closed unmerged"]
      | join("; ") as $dead
      | st("waits"; "the judge, by route"; false; "\($dead): route takes the gate off, and the judge reads the row again (or gates it on the open rows that took over that work)") + {move: "ungate", gate: ($ungate | join(" "))}
    elif ($shape | length) > 0 and any($open[]; .t | startswith("ask/")) then
      human(($bad | length) == 0; if ($bad | length) > 0 then $bad | join("; ")
        else "needs shaping (\($shape | join(", "))), which its open ask decides: \([$open[] | "#\(.t)"] | join(", "))" end)
      + {after: [$open[] | .t | select(startswith("after/")) | .[6:]]}
    elif any($open[]; (.t | startswith("after/")) and .st != "dead") then gated_state
    elif ($r.nobody // "" | startswith("tier3 skip: ")) then
      to_sheet(($r.nobody | ltrimstr("tier3 skip: ")) as $m | "\(if ($m | startswith("#")) then "its row is tagged \($m[1:])" elif ($m | startswith("kind/")) then "its row is kind \($m[5:])" else "its text names \($m)" end), on the human-merge list (DISPATCH_T3_SKIP)"; "human-merge")
    elif $sm != null and ($sm.move | IN("sheet", "gate")) and ($open | length) == 0 then $sm
    elif ($off | startswith("kind ")) then to_sheet("\($off), so no worker or judge reads it on the lane"; "kind")
    elif $shape == ["#plan"] and ($pw | contains(", but") | not) then st("shaping"; "the planner"; true; $pw)
    elif ($shape | length) > 0 and ($open | length) > 0 then gated_state
    elif ($shape | length) > 0 and $movable then shape(if $shape == ["#plan"] then $pw else "needs shaping (\($shape | join(", ")))" end)
    elif ($shape | length) > 0 then st("shaping"; "the planner"; false; "needs shaping (\($shape | join(", "))), and no route moves this row")
    elif $off != "" and ($off | startswith("held by the ") | not) then st("none"; "none"; false; $off)
    elif ($r.nobody // "") != "" and ($r.nobody | startswith("tier3 only:") | not) then to_sheet("no worker takes it: \($r.nobody)"; "nobody")
    elif ($open | length) > 0 then gated_state
    elif $off != "" then st("waits"; "the clearer of its gate"; true; $off)
    elif $v.failed == true then human(false; "\($v.why), and no ask puts it to the human")
    elif $sm != null then $sm
    elif $skip != null and bench_keyed then st("skipped"; "fleet-triage triage, its route"; true; $skip.why) + {judge_rule: $skip.rule, judge_call: $skip.judge_call}
    elif $skip != null then st("skipped"; "none"; false; "\($skip.why), and no route moves an epic") + {judge_rule: $skip.rule, judge_call: $skip.judge_call}
    elif ($r.held_area // "") != "" then
      st("waits"; "the queue item on its area"; true; "a queue item at work holds area \(.project | ascii_downcase)/\($r.held_area), and fill starts one row an area")
    elif ($r.ahead // "") != "" then
      st("waits"; "the row ahead in its area"; true; "\($r.ahead) ranks ahead of it in area \(.project | ascii_downcase)/\($r.ahead_area), and fill starts one row an area")
      + {ahead: $r.ahead}
    else st("ready"; "dispatch"; true; "") end
  | (last($row.details[]? | select(startswith("item: ")) | ltrimstr("item: ")) // "") as $item
  | if $row.state != "open" or ($sl[$item] | not) or $l[$k] then .
    elif .move == null then . + {move: "link", item: $item}
    elif .move | IN("shape", "sheet") | not then .
    else st("story"; "its queue item, by a link"; false; "the story row of open item \($item), which has no row") + {move: "link", item: $item} end
  | {project: $row.project, key: $id, profile: ($row.profile // ""),
     text: ($row.text // $row.raw // "" | sub("^- \\[.\\] "; "") | sub("\\s*<!--.*$"; ""))} + .;
def chain:
  (reduce .[] as $x ({}; .[$x.key] = $x)) as $by
  | def deps: [.after[]? | select($by[.] != null)];
    def anydeps: [.after_any[]? | select($by[.] != null)];
    def held($ok): (.after_any == null) or ((anydeps | length) < (.after_any | length)) or any(anydeps[]; $ok[.] == true);
    def grow: . as $ok | [$by[] | select(.live and ($ok[.key] | not) and all(deps[]; $ok[.] == true) and held($ok)) | .key] as $new
      | if ($new | length) == 0 then $ok else (reduce $new[] as $n ($ok; .[$n] = true) | grow) end;
  ({} | grow) as $ok
  | map(if ($ok[.key] // false) or (.live | not) then . else .live = false | .why = ([deps[], anydeps[] | select($ok[.] | not) | "#after/\(.)"] | join(", ") + ", whose owner is not live") end);
[.rows[] | select(.lane == "agent" and (.owner // "agent") == "agent" and (.state == "open" or .state == "doing") and .id != null and (.profile as $pf | $profs | contains(" \($pf) "))) | row_state]
| chain | map(del(.after, .after_any))
| {board_unowned_rows: (map(select(.live | not)) | length),
   counts: (group_by([.state, .owner]) | map({state: .[0].state, owner: .[0].owner, rows: length, unowned: (map(select(.live | not)) | length)})),
   rows: sort_by(.live, .state, .project, .key)}'

# owned_started <items> <board json> -> "<project>\t<id>\t<by>\t<gated row ids>" per started agent row that row_owned
# (plan-phases.sh, the orphan pass's rule, ar-6517) counts owned: by `item` when an item of <items> (`agent-queue list
# --json` lines) owns it, else `gated` with the space-separated ids of the gated phase rows (plan_gated_rows) that do.
# A row the two rules disagreed on read settle in row-state, which unstart_orphans never acts on (ar-9104).
owned_started() {
  jq -r --slurpfile i <(printf '%s\n' "$1") --slurpfile g <(plan_gated_rows "$2") "$ROW_OWNED_JQ"'
    .rows[]? | select(.state == "doing" and .lane == "agent" and .id != null)
    | (if row_owned($i) then "item" elif row_owned($g) then "gated" else empty end) as $by
    | [if $by == "gated" then $g[] as $o | select(row_owned([$o])) | $o.slug else empty end] as $gids
    | "\(.project)\t\(.id)\t\($by)\t\($gids | join(" "))"' <<<"$2"
}

# tsv_object -- `<key>\t<value>` lines on stdin -> one JSON object {key: value}
tsv_object() { jq -Rsc 'split("\n") | map(select(. != "") | split("\t") | {key: .[0], value: .[1]}) | from_entries'; }

# unowned_bar -> the kpi-thresholds bar board_unowned_rows_max (KPI_THRESHOLDS, a settings store override on top), or
# rc 2 and an `unreadable:` line when it is missing, malformed or not a whole number.
unowned_bar() {
  local bar
  bar=$(settings_kpi_lines "$KPI_THRESHOLDS") || { echo "unreadable: a kpi override in the settings store is malformed"; return 2; }
  bar=$(sed -n 's/^board_unowned_rows_max=//p' <<<"$bar")
  [ -n "$bar" ] || { echo "unreadable: no board_unowned_rows_max in $KPI_THRESHOLDS or the settings store"; return 2; }
  [[ "$bar" =~ ^[0-9]+$ ]] || { echo "unreadable: board_unowned_rows_max in $KPI_THRESHOLDS is not a whole number ($bar)"; return 2; }
  echo "$bar"
}

# row-state --dry-run [--json] -- each open agent-lane row of DISPATCH_PROFILES with its Board contract state and the owner
# that moves it (ROW_STATE_JQ), one `  <key> (<project>): <state>, owner <owner>[: <why>]` line each, `[unowned]` on a row
# whose owner is not live (those first), then the count per state and owner and `board_unowned_rows=N`; --json prints
# {board_unowned_rows, counts, rows} alone, which the KPI reads and dispatch and the hub will. rc 1 above the
# kpi-thresholds bar board_unowned_rows_max, 0 at or under it, 2 with an `unreadable:` line when a read fails. A report:
# `route` moves the rows (cmd_route), so the verb takes --dry-run alone.
cmd_row_state() {
  local linked board story items facts out bar a p r capkeys dry='' json=''
  for a in "$@"; do
    case "$a" in --dry-run) dry=1 ;; --json) json=1 ;; *) dry=''; break ;; esac
  done
  [ -n "$dry" ] || { echo "usage: fleet-dispatch row-state --dry-run [--json] (a report: fleet-dispatch route moves the rows)"; return 2; }
  stall_reads linked board story items || return 2
  jq -e 'has("open_of")' >/dev/null <<<"$board" || { echo "unreadable: notes board --json has no open_of, so no parent row is known"; return 2; }
  bar=$(unowned_bar) || { echo "$bar"; return 2; }
  facts=$(mktemp -d) || { echo "unreadable: no scratch dir"; return 2; }
  scratch_run "$facts" row_state_report
}

# row_state_report -- cmd_row_state's read past its scratch dir $facts, in cmd_row_state's locals.
row_state_report() {
  printf '%s\n' "$linked" > "$facts/linked.txt"
  printf '%s\n' "$story" > "$facts/story.txt"
  owned_started "$items" "$board" > "$facts/owned.txt" || { echo "unreadable: the started rows' owners could not be read"; return 2; }
  # Each project with an agent row, and why dispatch is off it (offp) or does not list it (unl), as {project: why}.
  jq -r '[.rows[] | select(.lane == "agent" and (.owner // "agent") == "agent") | .project] | unique[]' <<<"$board" > "$facts/projects.txt"
  while read -r p; do
    r=$(off_project "$p"); [ -z "$r" ] || printf '%s\t%s\n' "$p" "$r"
  done < "$facts/projects.txt" | tsv_object > "$facts/offp.json"
  # shellcheck disable=SC2046 # one project a word: a project name has no space
  unlisted_projects $(cat "$facts/projects.txt") > "$facts/unl.tsv" ||
    { echo "unreadable: notes projects failed, so which projects dispatch lists is unknown"; return 2; }
  tsv_object < "$facts/unl.tsv" > "$facts/unl.json"
  # The decision sheets the human answered among the bare #ask/<id> gates of the rows a project line decides (an unlisted,
  # off or core project's; human_decision prints only the human's answer, its question first): a cleared one is the
  # human's start (ROW_STATE_JQ on_line).
  jq -r --slurpfile unl "$facts/unl.json" --slurpfile offp "$facts/offp.json" --arg core " ${DISPATCH_CORE_PROJECTS:-} " '[.rows[]
    | select(.lane == "agent" and (.owner // "agent") == "agent" and .state == "open")
    | .project as $p | select($unl[0][$p] != null or ($offp[0][$p] // "backfill: " | startswith("backfill: ") | not) or ($core | contains(" \($p) ")))
    | (.tags_cased // .tags // [])[] | select(test("^ask/[A-Za-z0-9_-]+$")) | .[4:]] | unique[]' <<<"$board" |
    while read -r a; do
      if human_decision "$a" | grep -q "^$SHEET_Q"; then printf '%s\n' "$a"; fi
    done > "$facts/sheets.txt"
  row_state_facts "$facts" || return 2
  # No key read is no fact: with none, every keyed skip would read as a decision and go to an ask (skip_move).
  capkeys=$(capability_keys "$DISPATCH_CAPABILITIES_DOC")
  [ -n "$capkeys" ] || { echo "unreadable: no key in the human-only table of $DISPATCH_CAPABILITIES_DOC"; return 2; }
  out=$(jq -c --arg profs " $DISPATCH_PROFILES " --arg pw "$(plan_wait)" --rawfile linked "$facts/linked.txt" --rawfile owned "$facts/owned.txt" --rawfile asks "$facts/asks.txt" \
    --rawfile story "$facts/story.txt" --arg prules "$DISPATCH_PLAN_RULES" --arg hrules "$DISPATCH_HUMAN_RULES" \
    --arg capkeys "$capkeys" --slurpfile c "$facts/cands.json" --slurpfile jv "$facts/judged.json" --slurpfile g "$facts/gates.json" --slurpfile offp "$facts/offp.json" \
    --slurpfile unl "$facts/unl.json" --rawfile sheets "$facts/sheets.txt" "$ROW_JQ$ROW_STATE_JQ" <<<"$board") ||
    { echo "unreadable: the board feed could not be read for the contract"; return 2; }
  if [ -n "$json" ]; then
    printf '%s\n' "$out"
  else
    jq -r '"\(.board_unowned_rows) of \(.rows | length) open agent row(s) have no live owner (QUEUE.md, Board contract); a report, nothing moved:",
      (.rows[] | "  \(.key) (\(.project)): \(.state), owner \(.owner)\(if .why != "" then ": \(.why)" else "" end)\(if .live then "" else " [unowned]" end)"),
      "by state and owner:", (.counts[] | "  \(.state), \(.owner): \(.rows)\(if .unowned > 0 then " (\(.unowned) unowned)" else "" end)"),
      "board_unowned_rows=\(.board_unowned_rows)"' <<<"$out"
  fi
  [ "$(jq -r .board_unowned_rows <<<"$out")" -le "$bar" ] || return 1
}

# row_state_write [--no-record] -- the pass's row-state record: `row-state --dry-run --json` to $ROW_STATE, the record before kept as
# $ROW_STATE_PREV, which starved reads (stuck_rows) and route moves rows from (route_rows), and a skipped event for each
# row whose gate the two records differ on (row_skips), then the KPI record (unowned_record), unless --no-record:
# exits_pass records after route instead (routed_record). rc 1 when the report is unreadable or the record cannot be
# written: the records stay as they were, and row_state_failed counts the pass, so starved pages a write that fails
# every pass (row_state_failing) where stuck_rows and unowned_streak, reading only fresh records, go quiet (ar-9357).
row_state_write() {
  local out rc=0
  out=$(cmd_row_state --dry-run --json) || rc=$?
  [ "$rc" != 2 ] || { row_state_failed "${out##*$'\n'}"; return 1; }
  mkdir -p "${ROW_STATE%/*}" && printf '%s\n' "$out" > "$ROW_STATE.$$" ||
    { rm -f "$ROW_STATE.$$"; row_state_failed "could not write $ROW_STATE"; return 1; }
  # A link, not a move: the record stays in place until the new one replaces it, so a failed rename keeps it.
  [ ! -f "$ROW_STATE" ] || ln -f "$ROW_STATE" "$ROW_STATE_PREV" ||
    { rm -f "$ROW_STATE.$$"; row_state_failed "could not keep $ROW_STATE as $ROW_STATE_PREV"; return 1; }
  mv -f "$ROW_STATE.$$" "$ROW_STATE" || { rm -f "$ROW_STATE.$$"; row_state_failed "could not write $ROW_STATE"; return 1; }
  rm -f "$ROW_STATE_FAIL"
  row_skips "$ROW_STATE_PREV" "$ROW_STATE"
  [ "${1:-}" = --no-record ] || unowned_record "$out" "$rc"
}

# routed_record -- the KPI record of a pass that routed (exits_pass), read after route_rows: a fresh row-state read when
# the record route moved from has an unowned row with a move, since each row it moved (and each row gated #after/ on
# one) now reads its owner; else that record as it stands. Read before route, every row a pass moved counted against
# it, and board_unowned_rows read 0 on none of 27 passes (2026-12-10 to 11, ar-8999). A fresh read that fails records
# the record route moved from, said, over the bar as unowned_bar reads it now.
routed_record() {
  local out='' rc=0 bar n
  if jq -e 'any(.rows[]?; (.live | not) and .move != null)' "$ROW_STATE" >/dev/null 2>&1; then
    out=$(cmd_row_state --dry-run --json) || rc=$?
    [ "$rc" != 2 ] || { say "row-state after route: ${out##*$'\n'}, so the pass records the row-state route moved from"; out=''; }
  fi
  if [ -z "$out" ]; then
    out=$(cat "$ROW_STATE" 2>/dev/null) && [ -n "$out" ] || { say "row-state: $ROW_STATE is unreadable, so this pass has no KPI record"; return 0; }
    bar=$(unowned_bar) || { say "row-state: $bar, so this pass has no KPI record"; return 0; }
    n=$(jq -er '.board_unowned_rows | numbers' <<<"$out" 2>/dev/null) || { say "row-state: $ROW_STATE has no board_unowned_rows, so this pass has no KPI record"; return 0; }
    rc=0; [ "$n" -le "$bar" ] || rc=1
  fi
  unowned_record "$out" "$rc"
}

# row_state_failed <why> -- say a pass's failed row_state_write and count it in ROW_STATE_FAIL, {since (epoch of the
# first failed pass of the run), n (the failed passes in a row), why (the latest's)}. A count older than
# DISPATCH_STARVED_MIN starts over: a pass between would have written a record or been stopped_line's.
row_state_failed() {
  say "row-state: $1"
  mkdir -p "${ROW_STATE_FAIL%/*}" &&
    # bounded: an epoch
    jq -cn --slurpfile was <(kept_read "$ROW_STATE_FAIL" "$DISPATCH_STARVED_MIN" || echo '{}') --arg why "$1" --argjson now "$(date +%s)" \
      '($was[0] // {}) as $w | {since: ($w.since // $now), n: (($w.n // 0) + 1), why: $why}' > "$ROW_STATE_FAIL.$$" &&
    mv -f "$ROW_STATE_FAIL.$$" "$ROW_STATE_FAIL" || rm -f "$ROW_STATE_FAIL.$$"
}

# row_state_failing -> two lines when row_state_write failed on the last two passes or more and the latest is under
# DISPATCH_STARVED_MIN old: the count and why, then a line that reads the same for the whole run, the last of the
# evidence on a trip only it makes, so triage files one red for it. Else nothing. A write that fails every pass leaves
# stuck_rows and unowned_streak no fresh record, so without this the page went quiet past DISPATCH_STARVED_MIN (ar-9357).
# One failed pass is no page: the next one writes, as a fleet-liveness fault waits a second pass (ar-8865).
row_state_failing() {
  # bounded: an epoch and a count
  kept_read "$ROW_STATE_FAIL" "$DISPATCH_STARVED_MIN" 2>/dev/null | jq -r 'select((.n // 0) >= 2)
    | "row-state: the record failed to write on \(.n) passes in a row since \(.since | strflocaltime("%Y-%m-%d %H:%M")), the latest: \(.why)",
      "the pass row-state record fails to write on every pass, so starved cannot name stuck or unowned board rows (fleet-dispatch row-state --dry-run says why)"' 2>/dev/null
  return 0
}

# ROW_GATE_JQ: skip_gate, the gate id (DISPATCH_GATES) a row-state row waits on, null for a row that waits on none
# (ready, started, a story row). A row the judge skipped is judge, whatever state its rule moved it to.
ROW_GATE_JQ='def skip_gate: if (.judge_rule // null) != null then "judge"
  else {"waits": "waits", "human": "human", "shaping": "shaping", "parent": "parent", "project off": "project-off", "core-only": "core-only",
        "none": "unlisted", "skipped": "judge"}[.state] end;'

# row_skips <record before> <record now> -- a skipped event for each row of the record now with a gate whose gate or
# judge rule differs from the record before's (or which that record lacks): the row_state record is the state, so a row
# held pass after pass writes one event. A judge skip links its verdict by judge_call, never its reason.
row_skips() {
  local p k t g c
  jq -r --slurpfile was <(cat "$1" 2>/dev/null || echo '{}') "$ROW_GATE_JQ"'
    ([$was[0].rows[]? | {key: "\(.project)\t\(.key)", value: [skip_gate, .judge_rule]}] | from_entries) as $w
    | .rows[]? | select(skip_gate != null and $w["\(.project)\t\(.key)"] != [skip_gate, .judge_rule])
    | [.project, .key, (.text // ""), skip_gate, (.judge_call // "")] | join("\u001f")' "$2" 2>/dev/null |
    while IFS=$'\x1f' read -r p k t g c; do skip_event "$p" "${t:-$k}" --id "$k" "$g" "$c" </dev/null; done
}

# unowned_record <row-state json> <its rc> -- append the pass's KPI line to UNOWNED_LOG: {ts (UTC), board_unowned_rows,
# over (rc 1: above the kpi-thresholds bar board_unowned_rows_max when the pass read it), routed (promote not held, so
# route_rows ran and the line was read after it: exits_pass, routed_record), unowned: the unowned rows' keys, nomove: those of them with no move}, so the
# count has a history and starved can page on rows it leaves unowned (unowned_streak; plan mighty-dawn P16: P7 found
# "0 on every pass" unprovable with only the last two snapshots). Past twice DISPATCH_UNOWNED_KEEP lines it keeps the
# newest DISPATCH_UNOWNED_KEEP; the pass lock (exits_pass) keeps a second writer out. A failed write is said, never
# fails the pass.
unowned_record() {
  local n routed=true
  ! stage_held promote >/dev/null || routed=false
  mkdir -p "${UNOWNED_LOG%/*}" &&
    # bounded: a number, flag or timestamp
    jq -c --arg ts "$(date -u +%Y-%m-%dT%H:%M:%SZ)" --argjson over "$([ "$2" = 1 ] && echo true || echo false)" --slurpfile routed <(printf '%s\n' "$routed") \
      '[.rows[]? | select(.live == false)] as $u
      | {ts: $ts, board_unowned_rows, over: $over, routed: $routed[0], unowned: [$u[].key], nomove: [$u[] | select(.move == null) | .key]}' <<<"$1" >> "$UNOWNED_LOG" ||
    { say "row-state: could not append the KPI record to $UNOWNED_LOG"; return 0; }
  n=$(wc -l < "$UNOWNED_LOG")
  [ "$n" -le $(( DISPATCH_UNOWNED_KEEP * 2 )) ] ||
    { tail -n "$DISPATCH_UNOWNED_KEEP" "$UNOWNED_LOG" > "$UNOWNED_LOG.$$" && mv -f "$UNOWNED_LOG.$$" "$UNOWNED_LOG"; } || rm -f "$UNOWNED_LOG.$$"
}

# row_state_facts <dir> -- what cmd_row_state reads besides the board, as files (the candidate and verdict maps are too
# big for an argument), beside the linked.txt, story.txt and offp.json its caller writes: cands.json ({"<project>\t<key>":
# {off, nobody, plan, gated, line, dsig, held_area, ahead, ahead_area}}, every row suggest lists, verdicts aside but for the area), judged.json (per row, its latest
# in-force verdict as latest_verdicts reads it, when that holds the row: failed runs held at DISPATCH_FIX_TRIES or by
# hold, `failed: true`; or a judge's skip under a rule the policy still has, `skip: true` with its rule, the capability
# it names when not agent-only (cap), whether the rest of it reads as one the judge would start (fits: S or M, clear,
# agent-only, one area) and its reason), gates.json (load_gates
# by tag, and <tag>@<row> for a grant) and asks.txt (the open asks, read only when an #rbw/ gate waits, since that
# gate's clearer is an ask the human answers). rc 2 with an `unreadable:` line when one fails.
row_state_facts() {
  local t rbw='' pin ranked
  SUGGEST=1 VERDICTS=/dev/null cmd_candidates > "$1/cands.jsonl" || { echo "unreadable: fleet-dispatch candidates failed"; return 2; }
  # held_area: the area an active item holds on a row a day worker takes, by picks' own test (ROW_JQ area_held, on the
  # area row_area gives it from its latest verdict), so row_state calls ready only what fill would promote (P7, ar-7854).
  # Only a row picks could take (gated, or judged): an unjudged row still reads as the judge's, whatever its area.
  # ahead: picks takes one row a free area, the first in rank (picks_ranked, over the rows all_open lists: none
  # off, planned, gate-waiting or that no worker takes), so each other row of it names that one (ar-8230: two rows
  # of one free area both read ready on 2026-12-06, and fill promoted only the first). A floor's fill reads only its
  # own rows (floor_row), so a row a floor takes that its head is not taken by can start first and stays ready: the
  # floors read here are gated, cleanup, sprint and requested (an ask floor row is a #requested one).
  pin=$(jq -c 'select(.plan != true and (.off // "") == "" and (.gate_wait // "") == "" and (.nobody // "") == "")' "$1/cands.jsonl") &&
    ranked=$(picks_ranked "$pin") ||
    { echo "unreadable: picks over the candidates failed"; return 2; }
  jq -c "$RANK_JQ"'def floors: [if .gated == true then "gated" else empty end, if .cleanup == 0 then "cleanup" else empty end,
        if .sprint == 0 then "sprint" else empty end, if .req == 0 then "requested" else empty end];
      group_by([.project, area_key])
      | map(.[0] as $h | ($h | floors) as $hf | .[1:][] | select(floors - $hf == [])
          | {key: "\(.project)\t\(.key)", value: {ahead: $h.key, ahead_area: .area}}) | from_entries' <<<"$ranked" > "$1/ahead.json" ||
    { echo "unreadable: picks over the candidates did not parse"; return 2; }
  held_areas "$1/cands.jsonl" > "$1/held.json" &&
  jq -sc --slurpfile held "$1/held.json" --slurpfile ahead "$1/ahead.json" '
    map("\(.project)\t\(.key)" as $k
      | {key: $k, value: ({off, nobody, plan, gated, line, dsig}
          + (if $held[0][$k] != null then {held_area: $held[0][$k]} else {} end)
          + ($ahead[0][$k] // {}))})
    | from_entries' "$1/cands.jsonl" > "$1/cands.json" ||
    { echo "unreadable: fleet-dispatch candidates did not parse"; return 2; }
  echo '{}' > "$1/judged.json"
  # bounded: one line per policy rule; a numeric setting
  [ ! -f "$VERDICTS" ] || jq -cRn --arg sig "$(policy_sig)" --argjson rules "$(policy_rules)" --argjson tries "$DISPATCH_FIX_TRIES" --arg cut "$(skip_cut)" "$ROW_JQ$IN_FORCE_JQ"'
      [inputs | fromjson? | objects | select(.lane == "agent")] | group_by([.project, .key])
      | [.[] | "\(.[0].project)\t\(.[0].key)" as $k | in_force($tries; $cut) | ((map(select(.verdict != "error")) | last) // empty)
          | if .verdict == "failed" then {key: $k, value: {line: "*", dsig: "*", failed: true, why: "held by its failed runs (DISPATCH_FIX_TRIES, or one marked hold)"}}
            elif .verdict == "skip" and (.policy == $sig or usable($rules)) then
              {key: $k, value: {line: (.line // ""), dsig: (.dsig // "*"), skip: true, rule: (.rule // "skip"),
                cap: (if .agent_only == true then "" else (.capability // "") end),
                fits: ((.size | IN("S", "M")) and .clear == true and .agent_only == true and ((.area // "") != "")),
                reason: (.reason // ""), why: "judge: \(.rule // "skip"): \(.reason // "no reason")", judge_call: (.judge_call // "")}}
            else empty end]
      | from_entries' "$VERDICTS" > "$1/judged.json" ||
    { echo "unreadable: the verdict cache $VERDICTS did not parse"; return 2; }
  for t in "${!GATE_ST[@]}"; do
    [[ "$t" != rbw/* || "${GATE_ST[$t]}" != pending ]] || rbw=1
    printf '%s\x1f%s\x1f%s\n' "$t" "${GATE_ST[$t]}" "${GATE_WHY[$t]}"
  done > "$1/gates.tsv"   # a redirect, not a pipe: the loop sets rbw in this shell
  jq -Rsc 'split("\n") | map(select(. != "") | split("\u001f") | {key: .[0], value: {st: .[1], why: .[2]}}) | from_entries' "$1/gates.tsv" > "$1/gates.json"
  : > "$1/asks.txt"
  [ -z "$rbw" ] || open_asks > "$1/asks.txt" || { echo "unreadable: agent-ask list --all --open failed"; return 2; }
}

# held_areas <candidate lines file> -> {"<project>\t<key>": "<area>"}: each candidate a day worker takes whose area an
# active item holds, by picks' own test (ROW_JQ area_held, on the area row_area gives it from its latest verdict). Only
# a row picks could take (gated, or judged): an unjudged row still reads as the judge's, whatever its area. row_state
# (held_area) and requested-stalled read it, so the two name the same hold.
held_areas() {
  # bounded: each project's game names and the active items' areas
  jq -sc --argjson games "$(game_areas < "$1")" --argjson busy "$(busy_areas)" --slurpfile v <(latest_verdicts) "$ROW_JQ"'
    ($v | map({key: ([.project, .lane, .key] | tostring), value: .}) | from_entries) as $by
    | map($by[[.project, .lane, .key] | tostring] as $d | . + {area: row_area($d; $games)}
      | select((.nobody // "") == "" and (.gated == true or $d != null) and area_held($busy))
      | {key: "\(.project)\t\(.key)", value: .area})
    | from_entries' "$1"
}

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
  read -r starts pend < <(pending_load "$cores")
  local items; items=$(next_items)
  runnable=$(grep -c . <<<"$items" || true)
  why=$(gate)
  if [ -z "$why" ]; then could=$(( slots < runnable ? slots : runnable )); [ "$could" -gt 0 ] || could=0; fi
  local focus_runnable=0; load_focus; share_state
  [ -z "$FOCUS_PROJECTS" ] || focus_runnable=$(jq -s <<<"$items" --arg f " $FOCUS_PROJECTS " '[.[] | select(.project as $p | $f | contains(" \($p) "))] | length')
  # bounded: every --argjson here is one count, flag or number
  jq -cn --argjson runnable "$runnable" --argjson live "$live" --argjson hand "$hand" --argjson max_live "$TARGET" --argjson units_max "$units_max" --argjson workers_free "$remote" --argjson own_free "$UNITS_FREE" --arg room_why "${room#* }" --argjson hosts "$(host_sizes)" \
    --arg total_live "${TOTAL_LIVE:-}" --arg needs "${NEEDS_LIVE:-}" --arg working "${WORKING_LIVE:-}" \
    --arg level "$LEVEL" --argjson could "$could" --argjson cores "$cores" \
    --arg load "${load:-}" --arg load1 "${load1#-}" --arg busy "${busy#-}" --argjson starts "$starts" --argjson pend "$pend" --arg max_load "$MAX_LOAD" --arg held "$why" \
    --arg focus "$FOCUS_PROJECTS" --argjson focus_runnable "${focus_runnable:-0}" --argjson share "$SHARE_STATE" --argjson share_h "$DISPATCH_PROJECT_SHARE_H" \
    --argjson starved_min "$DISPATCH_STARVED_MIN" '
    def num: if . == "" then null else tonumber end;
    {could_start: $could, level: $level,
     runnable: $runnable, live_runs: $live, live_hand: $hand, max_live: $max_live, units_max: $units_max, slots_free: $own_free, room_why: $room_why, workers_free: $workers_free, hosts: $hosts,
     target: $max_live, total_live: ($total_live | num), needs: ($needs | num), working: ($working | num),
     load: ($load | num), load1: ($load1 | num), cpu_busy: ($busy | num), starting: $starts, load_pending: $pend, load_cap: (($max_load | tonumber) * $cores * 100 | round / 100),
     load_room: (if $load == "" then null else ((($max_load | tonumber) * $cores) - ($load | tonumber) - $pend) * 100 | round / 100 end),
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
    # The held reason as one word, so the feed (numbers only) can carry it as a 0/1 per kind.
    | .held_kind = (.held // "" | if . == "" or . == "nothing runnable" then null
        elif startswith("pace target") or startswith("run units") then "slots" elif startswith("load ") then "load"
        elif test("account") then "account"
        elif startswith("fleet-assess") then "assess" else "other" end)
    # The load the gate judged when it held on load (over_pace: the pace reading plus what the
    # recent starts will add), so the pause line never prints a lower live reading beside it.
    | .load_at_hold = (if .held_kind == "load" and .load != null then (.load + .load_pending) * 100 | round / 100 else null end)'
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
  notes log --days 2 --json 2>/dev/null | jq -rs "$JQ_EPOCH"'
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
# copy at once. An unreadable headroom leaves the last file and pushes nothing.
headroom_write() {
  if headroom_now > "$HEADROOM.$$" 2>/dev/null && mv -f "$HEADROOM.$$" "$HEADROOM"; then
    ! flock -n 9 2>/dev/null || headroom_push
  else rm -f "$HEADROOM.$$"; fi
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

# kept_read <snapshot> <minutes> [jq filter] -> a snapshot the last pass wrote, through the filter, while it is
# younger than <minutes>: headroom and hosts with no --live (DISPATCH_KEPT_MIN), stats (PASS_STALE_MIN), the row-state
# records starved reads (stuck_rows: DISPATCH_STARVED_MIN) and its failure count (row_state_failed, row_state_failing). Status 1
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

# KICK_LOGS_SH [state dir] -- the kick unit's activity log on the host it runs on, logrotate's rotated generations
# (activity.log.N.gz, the private agentctl/logrotate.conf: size 2M, rotate 5) and the live one, as one gzip stream, so
# a peer's history crosses ssh compressed. The state dir is the host's own proof_state_dir unless named. A host
# with no kick dir (it never held the lease) prints nothing and exits 0; rc 3 when it cannot name its state dir.
# shellcheck disable=SC2016 # expanded by the bash -c that runs it, on that host
KICK_LOGS_SH='d=${1:-}; [ -n "$d" ] || d=$(. "$HOME/.local/lib/agent-proof.sh" && proof_state_dir) && [ -n "$d" ] || exit 3
shopt -s nullglob; cd "$d/fleet-dispatch-kick" 2>/dev/null || exit 0
set -- activity.log.*.gz; [ "$#" -eq 0 ] || cat "$@"; [ ! -e activity.log ] || gzip -c activity.log'

# JQ_NEAREST: the nearest-rank percentile of a sorted list, for kick_lag's two jq programs. JQ_KICK_SPLIT (the lag
# program only) takes the starts and splits the lag of each whose line names its kick's begin epoch (`[kick <epoch>]`, settle, ar-9151;
# split_starts counts them, older lines count in the totals only): before_kick is the kick's begin minus the wake (the
# store carry, the path unit, a stand-down, a rewake), in_kick the line's time minus the later of the two (each clamped at 0,
# so only a clock step back makes them sum past the lag), so a wake a later round served, which landed inside the kick, is all in_kick. Per start the two sum to its lag; their percentiles
# are each list's own and need not sum to p50_s or p90_s.
JQ_NEAREST='
def nearest($v; $p): if ($v | length) == 0 then null else $v[(($p * ($v | length) | ceil) - 1) | if . < 0 then 0 else . end] end;'
JQ_KICK_SPLIT='
def kick_split: [.[] | (.msg | capture(" \\[kick (?<k>[0-9]{10})\\]$") | .k | tonumber) as $k | . + {k: $k}] as $s
  | ($s | map([.k - .w, 0] | max) | sort) as $b | ($s | map([.t - ([.k, .w] | max), 0] | max) | sort) as $i
  | {split_starts: ($s | length), before_kick: {p50_s: nearest($b; 0.5), p90_s: nearest($b; 0.9)}, in_kick: {p50_s: nearest($i; 0.5), p90_s: nearest($i; 0.9)}};'

# kick_lag [days] -- stats --kick: how long a wake waited for the session it started (plan dispatch-event-wake,
# epic ar-4935: under 60 s at p95 over 7 days closes it). Joins each kick outcome line "started queue item"
# in the kick unit's activity log to the `[wake <epoch> <why>]` it names (settle, ar-6548): the line's own
# time minus the wake epoch, so a start's own seconds are inside it (an upper bound on kick-to-start).
# Wakes that started nothing (at the pace target, nothing queued) are not starts and are left out.
# The clock starts at the newest wake the kick read, not at the item's own queue time: an item that waited out a
# NOOP wake is timed from the later wake that started it, so this is wake-to-start, a floor on the item's wait.
# The kick runs on whichever host holds the lease, so its log is split across every host that held it: this reads
# this machine's and each fleet peer's (KICK_LOGS_SH, all at once, bounded by SSH_DEADLINE), rotated generations
# included, and counts their union. Reading the holder's alone counted 119 of a day's 460 starts the day the lease
# moved (2026-12-11, ar-9103). hosts is the starts each host logged; unread names a host whose logs did not read
# whole (a peer that did not answer, a read that failed, a gzip stream cut short).
# covered_days is the union's whole span of wake-named lines, because the join exists only since 2026-11-29;
# full_window says whether it reaches the days asked with no host unread (an unread one may hold the missing
# days), and a p95 over a short window closes nothing.
# round_steps beside it is each start round's phase seconds and each host's launch and pull at p50 and p90 (ar-9010), from the
# rounds this machine started (its ROUND_STEPS_LOG, named by `host`); the phases leave out a kick's serve rounds (nested), whose
# seconds are inside the outer round's launches, and the hosts' launches and pulls keep them.
# split_starts, before_kick and in_kick come from kick_split (JQ_KICK_SPLIT).
kick_lag() {
  local days=${1:-7} dir h logs=0 peers=() pids=() unread=()
  case "$days:$#" in *:[2-9]* | *[!0-9:]* | 0:*) echo "usage: fleet-dispatch stats --kick [days]" >&2; return 2 ;; esac
  # shellcheck source=/dev/null
  . "$HERE/../lib/agent-proof.sh" 2>/dev/null || { echo "fleet-dispatch: agent-proof.sh unreadable" >&2; return 1; }
  dir=$(mktemp -d) || return 1
  scratch_run "$dir" kick_lag_read
}

# kick_lag_read -- kick_lag's read past its scratch dir $dir, in kick_lag's locals.
kick_lag_read() {
  fleet_hosts >/dev/null
  mapfile -t peers < <(fleet_peers)
  bash -c "$KICK_LOGS_SH" kick-logs "$(proof_state_dir)" </dev/null >"$dir/$FLEET_HOST.gz" 2>/dev/null
  echo $? >"$dir/$FLEET_HOST.rc"
  for h in "${peers[@]}"; do
    { FLEET_SSH_DEADLINE=$SSH_DEADLINE fleet_host_run "$h" bash -c "$KICK_LOGS_SH" kick-logs </dev/null >"$dir/$h.gz" 2>/dev/null; echo $? >"$dir/$h.rc"; } &
    pids+=("$!")
  done
  [ "${#pids[@]}" -eq 0 ] || wait "${pids[@]}"
  # A host with no kick log sends nothing; an empty log still sends a gzip header, so it counts as a log of no starts.
  : >"$dir/all"
  for h in "$FLEET_HOST" "${peers[@]}"; do
    zcat -f "$dir/$h.gz" 2>/dev/null | sed "s/^/$h /" >>"$dir/all"
    if [ "${PIPESTATUS[0]}" = 0 ] && [ "$(cat "$dir/$h.rc")" = 0 ]; then [ -s "$dir/$h.gz" ] && logs=1; else unread+=("$h"); fi
  done
  if [ "$logs" = 0 ]; then
    echo "fleet-dispatch: no kick activity log on $FLEET_HOST${peers[*]:+ or its peers}${unread[*]:+ (${unread[*]} unread)}" >&2
    return 1
  fi
  local lag rounds='{"rounds": 0}'
  # bounded: an epoch second or a count; a number, flag or timestamp
  lag=$(jq -Rsc --argjson now "$(date +%s)" --argjson days "$days" --args "$JQ_EPOCH$JQ_NEAREST$JQ_KICK_SPLIT"'
    ($now - $days * 86400) as $from
    | [split("\n")[] | capture("^(?<h>\\S+) \\[(?<ts>[^\\]]+)\\] outcome=(?<o>[A-Z]+) (?<msg>.*) \\[wake (?<w>[0-9]{10}) ")
        | {h, t: (.ts | epoch), o, w: (.w | tonumber), start: (.msg | test("^kick: started queue item ")), msg}] as $all
    | [$all[] | select(.t >= $from)] as $ev
    | [$ev[] | select(.o == "WORKED" and .start)] as $st
    | [$st[] | .t - .w] | sort as $lag
    | {days: $days, starts: ($lag | length), p50_s: nearest($lag; 0.5), p90_s: nearest($lag; 0.9), p95_s: nearest($lag; 0.95),
       max_s: ($lag | max), over_60s: ($lag | map(select(. > 60)) | length),
       wakes: ($ev | map(.w) | unique | length), covered_days: (if ($all | length) == 0 then 0 else (($now - ($all | map(.w) | min)) / 86400 * 10 | floor) / 10 end),
       hosts: ($st | group_by(.h) | map({key: .[0].h, value: length}) | from_entries), unread: $ARGS.positional} + ($st | kick_split)
    | . + {full_window: (.covered_days >= $days and (.unread | length) == 0)}' "${unread[@]}" <"$dir/all") || return
  # The start rounds' phases (round_steps_say's record), over the rounds of 2 or more starts: a one-start round has no
  # slowest launch to name, and the rows the 2-start rounds' p50 240 s, p90 871 s were read from (ar-9010) are these.
  if [ -r "$ROUND_STEPS_LOG" ]; then
    # bounded: an epoch second or a count
    rounds=$(jq -Rnc --argjson now "$(date +%s)" --argjson days "$days" "$JQ_EPOCH$JQ_NEAREST"'
      def pct($v): ($v | sort) as $s | {n: ($s | length), p50_s: nearest($s; 0.5), p90_s: nearest($s; 0.9)};
      [inputs | fromjson? | select(type == "object" and (.ts | epoch) != null and (.ts | epoch) >= $now - $days * 86400 and .starts >= 2)] as $r
      | [$r[] | select(.nested | not)] as $o
      | {rounds: ($o | length), total: pct([$o[].secs]),
         phases: (["pick", "push_before", "launches", "finish", "push_after", "pull"] | map({key: ., value: pct([$o[].phases[.]])}) | from_entries),
         hosts: ([$r[] | (.launch | keys[]), (.pull | keys[])] | unique
                 | map(. as $h | {key: $h, value: {launch: pct([$r[].launch[$h] | select(. != null)]), pull: pct([$r[].pull[$h] | select(. != null)])}}) | from_entries)}' "$ROUND_STEPS_LOG") || rounds='{"rounds": 0}'
  fi
  # bounded: the rounds summary, a few lines of percentiles
  jq -c --argjson r "$rounds" --arg h "$(hostname -s 2>/dev/null)" '. + {round_steps: ($r + {host: $h})}' <<<"$lag"
}

# hour_events <now> -> the hour's reap moves (fleet-dispatch's item-moved events out of any state but queued) and
# starts from the chain record, one "move|start <slug> <from> <to>" line each; a record it cannot read is none.
hour_events() {
  notes log --days 2 --json 2>/dev/null |
    # bounded: one epoch second
    jq -r --argjson since "$(( $1 - 3600 ))" "$JQ_EPOCH"'select(((try (.ts | epoch) catch null) // 0) >= $since)
      | if .stage == "queue" and .action == "item-moved" and ((.by // "") | startswith("fleet-dispatch"))
          and ((.why // "") | test("^[a-z]+ -> [a-z]+")) and ((.why | split(" ")[0]) != "queued")
        then "move \(.item // .id) \(.why | split(" ")[0]) \(.why | split(" ")[2])"
        elif .stage == "dispatch" and .action == "started" and .item != null then "start \(.item) - running"
        else empty end' 2>/dev/null || :
}

# starve_fresh -- the starved.json record as one JSON object without its ts, nothing when it is missing, unreadable or
# older than twice DISPATCH_STARVED_MIN (a record from another host or an old trip must not name the branch).
starve_fresh() {
  jq -c --arg min "$DISPATCH_STARVED_MIN" 'select(.ts >= now - ($min | tonumber) * 120) | del(.ts)' "$STARVED_REC" 2>/dev/null
}

# stats -- one JSON object for the feed (agent-mqtt-publish summary/dispatch), numbers only where a
# number will do, because mqtt2prom keeps nothing else: runnable items and the oldest one's age, by
# all and by urgent (runnable_urgent, oldest_urgent_s: urgent items and fresh asks, runs_now, and only what a start would
# take, as next_items does) with the high ones counted apart (runnable_high, oldest_high_s); the low water and whether runnable is under it;
# the last pass and last run start; added_, started_ and done_ over 1h, 6h and 24h and failed_24h from the chain record
# (`notes log --steps`, left out when it is unreadable); reap moves in the last hour, and the items moved
# DISPATCH_FLAP_MOVES or more times where reap made the same move twice in a row with no start
# logged between: something else undid the first heal (11-04: running -> waiting twice). Moves that
# alternate follow a session asking and being answered, which is reap working (11-10: two questions
# in an hour), so a reap misreading the panel the same way is not caught here; a start (hand,
# run, redispatch) sets running, and a session moving itself (to review, say) is not an undo;
# the agent board's open rows (`notes board --json` totals: board_agent, the agent board (Today)), left out when the board
# is unreadable, so the chip reads - and never 0; sprints, from the same read, one object per open
# (not queued) sprint: project, version, size (committed), rows_in (the unstarted agent rows it does
# not hold, which dispatch ranks as its own), rows_out (done), opened, due, slots (`--slots`, null without) and days_left (due minus
# the board's today, negative once overdue, null with no due day), left out with the totals; board_projects, the agent board per project (lib/board-projects.jq, ar-3461); held_s, how long a
# hold has stopped the passes (0 with none, so the series never goes stale; its words are `stopped`'s).
# The starved verdict is not here: the queue-starved watch publishes it (watch/queue_starved), and
# recomputing it here made stats take 18s of the publisher's lock (ar-2310). What it tripped on is the record the
# last `starved` run wrote (STARVED_REC, starve_record): starve_hold, starve_item, starve_twin, starve_rowstate, starve_unjudged, starve_low, starve_fill, starve_failing and starve_stalled as 0/1
# and starve_rows a count, so the hub's starve line names its branch (queue_verdict.rs); left out when the record is
# missing, unreadable or older than twice DISPATCH_STARVED_MIN (another host's, or a watch that stopped running).
# stats --room prints only room_max_live, the pace target the last pass published ({} when stale), read from
# the headroom file alone: fleet-bench epics wants the slot count, not the queue, board and log reads behind
# the rest, which took 2.4s of its read (ar-1737). Off the holder it reads the copy the holder's pass pushed
# (room_snapshot, headroom_push), so --room makes no hop. Any other argument is a usage error.
dispatch_stats() {
  local now q aq flow started pass=null hr=null board held_since ev
  case "${1:-}" in
    "") ;;
    --room) headroom_last "$(room_snapshot)" | jq -c 'if . == null then {} else {room_max_live: .max_live} end'; return ;;
    --kick) shift; kick_lag "$@"; return ;;
    *) echo "usage: fleet-dispatch stats [--room | --kick [days]]" >&2; return 2 ;;
  esac
  now=$(date +%s); hr=$(headroom_last)
  q=$(runnable) || { echo '{"error":"agent-queue unreadable"}'; return 1; }
  aq=$(agent-queue stats --json --since "$(date -d yesterday +%F)" 2>/dev/null) && jq -e .active <<<"$aq" >/dev/null 2>&1 || aq=null
  flow=$(notes log --steps --json 2>/dev/null | jq -c -L "$HERE/../src/fleet-dispatch" 'include "flow"; flow_hours' 2>/dev/null) && [ -n "$flow" ] || flow='{}'
  board=$(notes board --json --done-days 7 2>/dev/null | jq -c -L "$HERE/../lib" 'include "board-projects"; select(.totals.open != null)
    | def day: strptime("%Y-%m-%d") | mktime;
      (try (.today | day) catch null) as $today
      | {board_agent: .totals.agent}
      + (if (.sprints | type) == "array" then
          {sprints: [.sprints[] | select(.queued != true) | . as $s
            | {project: $s.project, version: $s.version, size: $s.committed, rows_in: ($s.uncommitted | length),
               rows_out: $s.done, opened: $s.opened, due: $s.due, slots: $s.slots,
               days_left: (try (if $s.due == null then null else (($s.due | day) - $today) / 86400 end) catch null)}]}
         else {} end) + board_projects' 2>/dev/null)
  load_focus
  read -r held_since _ < <(held_state)
  started=$(last_run_start)
  # shellcheck source=/dev/null
  . "$HOME/.local/lib/agent-proof.sh" 2>/dev/null &&
    pass=$(stat -c %Y "$(proof_state_dir)/fleet-dispatch/last-outcome" 2>/dev/null || echo null)
  ev=$(hour_events "$now")
  printf '%s\n' "$ev" |
    # bounded: a number, flag or timestamp; a number or flag with a null or zero default; a numeric setting; one headroom record; one starved-board verdict, a small record; an epoch second or a count
    jq -Rsc --argjson now "$now" --slurpfile q <(printf '%s\n' "$q") \
      --argjson pass "${pass:-null}" --argjson start "${started:-null}" --argjson flap "$DISPATCH_FLAP_MOVES" --argjson hr "${hr:-null}" --argjson aq "$aq" --slurpfile flow <(printf '%s\n' "$flow") --argjson board "${board:-null}" \
      --argjson low "$DISPATCH_LOW_WATER" \
      --slurpfile starve <(starve_fresh) \
      --argjson held "${held_since:-null}" --argjson focus_n "$(wc -w <<<"$FOCUS_PROJECTS")" --argjson h "$DISPATCH_ASK_FRESH_H" "$ASK_JQ"'
      [split("\n")[] | select(length > 0) | split(" ")] as $ev
      | ($q | map(select(runs_now($now; $h)))) as $u
      | ($q | map(select(.priority == "high" and (runs_now($now; $h) | not)))) as $hi
      | def age(x): if (x | map(.t // empty) | length) == 0 then null else $now - (x | map(.t // empty) | min) end;
        def undone: . as $m | any(range(1; $m | length); $m[.].kind == "move" and $m[.].from == $m[. - 1].from and $m[.].to == $m[. - 1].to);
        ($ev | map(select(.[0] == "move" or .[0] == "start") | {kind: .[0], slug: .[1], from: .[2], to: .[3]}) | group_by(.slug)
          | map(select((map(select(.kind == "move")) | length) >= $flap and undone) | .[0].slug)) as $flapping
      | {state: ($q | length), runnable: ($q | length), runnable_urgent: ($u | length), runnable_high: ($hi | length),
         oldest_runnable_s: age($q), oldest_urgent_s: age($u), oldest_high_s: age($hi),
         last_pass_epoch: $pass, last_run_start_epoch: $start,
         reaped_1h: ($ev | map(select(.[0] == "move")) | length),
         flapping_items: ($flapping | length), flapping: $flapping,
         could_start: ($hr.could_start // null),
         low_water: $low, under_low_water: (if ($q | length) < $low then 1 else 0 end),
         held_s: (if $held == null then 0 else $now - $held end), focus_projects: $focus_n}
      + ($board // {}) + ($starve[0] // {})
      # The whole queue, as agent-queue counts it, and its flow by the hour from the chain record.
      + (if $aq == null then {} else
          {queued: ($aq.active.queued // 0), running: ($aq.active.running // 0), waiting: ($aq.active.waiting // 0), review: ($aq.active.review // 0)} end) + $flow[0]
      # The room the last pass had, with why it was held as a 0/1 per kind.
      + (if $hr == null then {} else
          {room_live_runs: $hr.live_runs, room_max_live: $hr.max_live, room_live_hand: ($hr.live_hand // null),
           room_load: $hr.load, room_load_cap: $hr.load_cap, room_load_at_hold: ($hr.load_at_hold // null), room_load1: ($hr.load1 // null), room_cpu_busy: ($hr.cpu_busy // null),
           room_total_live: ($hr.total_live // null)}
          + (["slots", "load", "account", "assess", "other"]
             | map({key: "room_held_\(.)", value: (if $hr.held_kind == . then 1 else 0 end)}) | from_entries) end)'
}

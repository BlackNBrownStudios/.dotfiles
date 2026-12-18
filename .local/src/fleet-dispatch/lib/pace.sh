# shellcheck shell=bash
# fleet-dispatch lib/pace.sh: How many may start and whose: the pace target, live run units, load and machine gates, the project share cap and the reserved floors (trainee, ask, human, short).
# Function definitions only; the entry point sources it (docs/architecture.md "Fleet code").

# freed_item <slug> -- exit 0 when the fleet state document shows the queue item's session as freed (WAITS_JQ frees).
# fleet-sessions writes `.item` as {slug, is, row, also}: the slugs are slug and also while the item runs or waits
# there (is own or here), never one that moved on to another session; a bare string is read too. A document older
# than state_stale_secs, missing or unreadable names none, as pace_target reads it. One read a process.
# Why: read as a string, it matched nobody, and 11 heavy landing waiters plus a NEEDS one held 24 of 25 units
# while 49 items waited (queue-age red, ar-4554).
freed_item() {
  # bounded: an epoch second or a count
  [ -n "${FREED_ITEMS+set}" ] || FREED_ITEMS=$(jq -r --argjson now "$(date +%s)" --argjson fresh "$(state_stale_secs)" "$WAITS_JQ"'
    select($now - (.generated_epoch // 0) <= $fresh) | .sessions[] | select(frees) | .item
    | if type == "object" then select((.is // "own") | IN("own", "here")) | (.slug, (.also // [])[]) else . end
    | strings' "$FLEET_STATE_FILE" 2>/dev/null)
  [ -n "$1" ] && grep -qxF -- "$1" <<<"$FREED_ITEMS"
}

# live_runs -> "<project>/<area> <weight>[ <host>]" for every running Claude session (panel_lists) this runner started
# itself, with the fleet worker it runs on. A hand launch or a restore is tagged and tracked like any
# other, but holds none of the runner's units: a dozen restored sessions must not stop dispatch for the day.
# A parked session holds none either: its claude has exited and costs nothing until it is unparked.
live_runs() {
  local slug server sess by project area weight _agent _started _sids host
  while IFS=$'\x1f' read -r slug server sess by project area _ weight _agent _started _sids host; do
    [ -n "$sess" ] || continue
    [ "$by" = dispatch ] || continue
    panel_lists "$_agent" || continue   # the target is Claude's (pace_target): a codex or gateway run holds its own source's room, not a unit of it
    [ -n "$host" ] || ! parked "$sess" "$_sids" || continue
    # A session here waiting on the human or its landing turn holds no unit, as pace_target counts it no live session (a worker's row is a pass behind: it keeps its unit).
    [ -n "$host" ] || ! freed_item "$slug" || continue
    session_live "$sess" "$server" "$host" && printf '%s/%s %s%s\n' "$project" "$area" "$weight" "${host:+ $host}"
  done < <(item_sessions)
  return 0
}

# weight_units <weight> -> the run units an item of that weight holds.
weight_units() { [ "$1" = heavy ] && echo 2 || echo 1; }

# units_on <host> < live_runs -> the run units those sessions hold on that fleet worker, or on this
# machine when <host> is empty.
units_on() {
  local u=0 w h
  while read -r _ w h; do [ -n "$w" ] && [ "$h" = "$1" ] && u=$(( u + $(weight_units "$w") )); done
  echo "$u"
}

# live_units -> the run units the runner's live sessions hold on this machine, out of the pace target.
live_units() { live_runs | units_on ''; }

# holder_room -> "<slots> <why>": the light sessions this machine's own memory holds now (mem_room over its cmd_mem,
# less what its own k3s pods book but do not use). While it holds the fleet lease, cmd_mem keeps room for agent-web and the
# fleet singletons to double: razer-laptop held the lease with 15 session units on 30 GB and no swap, and agent-web was
# OOM-killed 20 times in a day (2026-12-07, ar-7433). Measured, so a session waiting on the human, a hand start and a
# freed one hold what they hold, which a count of units (DISPATCH_HOLDER_MAX_LIVE, ar-7433 P6) had to guess.
holder_room() {
  local bk; read -r _ bk <<<"$(host_booking "$FLEET_HOST")"
  mem_room "$(cmd_mem)" "$bk" | cut -d' ' -f1,4-
}

# own_room <live units> [<gap>] [<holder room>] -- UNITS_FREE, the run units this machine's own starts may take: the pace target less
# <live units>, at most HOLDER_FREE, what its measured memory holds (holder_room, or <holder room> when the caller read it for its why), and none when
# <gap>, the pace target's room for any session, is 0; with no <gap> (preempt_pick, unpark_preempted, headroom) the pace
# target does not clamp it. A floor passes the pace target with its own UNITS_FREE, never HOLDER_FREE, which each start
# here takes from (start_units, pick_item).
own_room() {
  local free=$(( TARGET - $1 ))
  read -r HOLDER_FREE _ <<<"${3:-$(holder_room)}"
  [ "$free" -le "$HOLDER_FREE" ] || free=$HOLDER_FREE
  [ "${2:-1}" -gt 0 ] || free=0
  UNITS_FREE=$free
}

# holder_takes <item json> <units> -- this machine's memory holds a start of <units> here (HOLDER_FREE, read now when no
# own_room did), whatever the item: a red or a stack that no worker may run waits for room as any other. Why: the floors
# passed the old holder cap, and razer-laptop held 7 to 10 units against its 6 for 245 of 1283 minutes on 2026-12-07
# and 08 (ar-7433 P6).
holder_takes() {
  local free=${HOLDER_FREE:-}
  [ -n "$free" ] || read -r free _ <<<"$(holder_room)"
  [ "$2" -le "$free" ]
}

# live_counts -> LIVE_JQ's counts over the fleet state document ({live, needs, working, dispatch, stalled}), or nothing
# when it is missing, unreadable or older than state_stale_secs: pace_target's read, and stalled_full's.
live_counts() {
  # bounded: an epoch second or a count
  jq -c --argjson now "$(date +%s)" --argjson fresh "$(state_stale_secs)" \
    'select($now - (.generated_epoch // 0) <= $fresh) | '"$LIVE_JQ" "$FLEET_STATE_FILE" 2>/dev/null
}

# pace_target -- TARGET is the live Claude sessions the fleet fills to now: the live count plus what the
# Claude accounts' spend has spare at their weekly pace (claude-acct's fleet.spare, from ACCT_ROWS when
# the caller already read it: the working Opus sessions more that keeps holds on top of the measured
# burn). There is no fixed cap and no floor: load, run units, account room, the reserve and 5h window,
# project share and the GitHub budget bound a start (the human, 2026-12-08: "shouldn't we just be
# dispatching till we hit our burn rate", "other caps should be there"). It reads spend, not a session
# count: the session carry (fleet.carries, 19) held against every live session, idle and waiting ones
# too, read full while the accounts spent 0.7/h of 1.6/h, and a Sonnet or Haiku session burns less, so
# it leaves more spare (2026-11-18, ar-3230). Each start is counted as one more Opus session, so the
# cheap guess never overspends. A fixed 30 ran 34 Claude sessions while the accounts carried 19 and
# codex, go and ocfree sat idle (2026-11-18). A pass reads its own (each start reads room again, so it
# shares none). An unread spare holds the live count: starts wait, as room refuses every account it
# cannot read. The target is Claude's budget only: an item routed to another source is held by that
# source's room, not by it (other_source_start). TOTAL_LIVE is every Claude session in the fleet state
# document (a codex or opencode run is not one: its row's account is the harness name, agent-core
# HARNESSES), hand starts included (they count toward the target and are never refused), but parked
# ones, finished ones (its vocab.finished, which the close verdict winds down), the shepherd pass, which
# its own .counts leaves out too, and ones waiting their landing turn (open_job queue): they spend no
# tokens and no CPU while a train ahead of them gates, and on 2026-11-14 22 of them held the pace target
# of 30 while 618 items waited. A NEEDS session waiting on the human is not counted either, so sessions
# that cannot move never fill the target (NEEDS_LIVE is how many: headroom `needs`); one carrying on
# past its own ask is busy and still counts (ar-3811, human 2026-11-20). WORKING_LIVE is how many of
# TOTAL_LIVE are busy (WORKING, or NEEDS carrying on: headroom `working`). TARGET_BY says what set
# TARGET: spare or unread. It is empty when the document is missing or older than state_stale_secs, and
# an unknown count holds every start.
pace_target() {
  local spare live
  spare=$(jq -r '.fleet.spare // empty' <<<"$(acct_rows)" 2>/dev/null)
  live=$(live_counts)
  # A profile file that fails its check reads every run as unwatched: no live run to count, so no pace (cmd_run holds).
  TOTAL_LIVE=$(run_types_ok && jq -r '.live // empty' <<<"$live" 2>/dev/null)
  NEEDS_LIVE=$(jq -r '.needs // empty' <<<"$live" 2>/dev/null)
  WORKING_LIVE=$(jq -r '.working // empty' <<<"$live" 2>/dev/null)
  NEEDS_NOTE=; [ "${NEEDS_LIVE:-0}" -gt 0 ] && NEEDS_NOTE=", not counting $NEEDS_LIVE waiting on the human"
  if [[ "$spare" =~ ^-?[0-9]+$ && "$TOTAL_LIVE" =~ ^[0-9]+$ ]]; then
    TARGET=$(( TOTAL_LIVE + spare )); [ "$TARGET" -ge 0 ] || TARGET=0; TARGET_BY=spare
  else
    TARGET=0 TARGET_BY=unread; [[ "$TOTAL_LIVE" =~ ^[0-9]+$ ]] && TARGET=$TOTAL_LIVE
    [ -z "$TOTAL_LIVE" ] || NEEDS_NOTE="$NEEDS_NOTE, held: account usage unreadable, so no spare"
  fi
}

# share_state -- SHARE_STATE, read once a process: {full, total, projects: {<project>: {cap, n, doors, full}}},
# total the queue items started in the last DISPATCH_PROJECT_SHARE_H hours (any state, hand starts and
# cancelled ones too, as each spent a session), and for each project of the DISPATCH_PROJECT_SHARE table
# its cap, its n of them, doors (n by share_door, share_doors), and full when n is cap percent or more of
# total; .full is any project full; doors is the read's, which share_count leaves. A project off the table, or at 0, has no cap. start_items adds this
# pass's own starts (share_count).
# Call it in the pass's own shell, not a $( ): a subshell's read is lost. An empty table or an
# unreadable queue is never full, so the cap never stops a pass.
share_state() {
  [ -z "${SHARE_STATE:-}" ] || return 0
  SHARE_STATE='{"full":false,"total":0,"projects":{}}'
  local s
  [ -n "${DISPATCH_PROJECT_SHARE// }" ] || return 0
  s=$({ agent-queue list --json --state done --since "$(( (DISPATCH_PROJECT_SHARE_H + 23) / 24 ))d" &&
    active_items; } 2>/dev/null |
    # bounded: arithmetic, one number
    jq -sc --argjson cut "$(( $(date +%s) - DISPATCH_PROJECT_SHARE_H * 3600 ))" --arg t "$DISPATCH_PROJECT_SHARE" "$SHARE_JQ"'
      [$t | splits("\\s+") | select(. != "") | split(":") | {key: .[0], value: (.[1] | tonumber)} | select(.value > 0)] as $caps
      | [.[] | select(.mode != "job" and ((.started // "") | sub("\\.[0-9]+"; "") | try fromdateiso8601 catch 0) >= $cut)] as $st
      | {total: ($st | length), projects: ($caps | map(.key as $p | [$st[] | select((.project // "") == $p)] as $ps
          | .value = {cap: .value, n: ($ps | length), doors: ($ps | share_doors)}) | from_entries)}') &&
    [ -n "$s" ] || return 0
  # The harnesses that spend from their own source, not a Claude account: a canary pinned to one passes (SHARE_JQ);
  # the slotted projects are load_sprints' (share_slotted), never a board read of their own.
  # bounded: harness names, one per harness; the sprint slot names, a handful
  s=$(jq -c --argjson src "$(jq -c '[.harnesses // {} | to_entries[] | select(.value.source) | .key]' "$HARNESSES" 2>/dev/null || echo '[]')" \
    --argjson sl "$(slotted_json)" '.sourced = $src | .slotted = $sl' <<<"$s") || return 0
  share_set "$s"
}

# slotted_json -> the projects whose open sprint has slots (SPRINT_SLOTS), as a JSON array: SHARE_STATE's .slotted.
slotted_json() { printf '%s\n' "${!SPRINT_SLOTS[@]}" | jq -Rsc 'split("\n") | map(select(. != ""))'; }

# share_set <state json> -- SHARE_STATE from its counts, each project's `full` and the whole's worked out again.
share_set() {
  SHARE_STATE=$(jq -c '.total as $t | .projects |= map_values(.full = ($t > 0 and .n * 100 >= .cap * $t))
    | .full = any(.projects[]; .full)' <<<"$1")
}

# share_count <item json> [<delta>] -- count a start this pass made into SHARE_STATE, once it has been read; start_items
# counts it at the pick and gives it back (-1) for a launch that did not start.
share_count() {
  [ -n "${SHARE_STATE:-}" ] || return 0
  share_set "$(jq -c --slurpfile it <(printf '%s\n' "$1") --argjson d "${2:-1}" '($it[0].project // "") as $p | .total += $d | if .projects[$p] then .projects[$p].n += $d else . end' <<<"$SHARE_STATE")"   # bounded: a count
}

# share_floor -> the floor a pass starts on whose items the project share never holds, its door: `human floor`
# (HUMAN_PASS) or `trainee` (TRAINEE_PASS); off those floors, nothing.
share_floor() {
  if [ "${HUMAN_PASS:-0}" = 1 ]; then echo "human floor"
  elif [ "${TRAINEE_PASS:-0}" = 1 ]; then echo trainee; fi
}

# share_why <item json> -> why the project share cap holds the item, or nothing: share_held (which passes an
# item that already holds work: a PR, a handoff or a requeue, or a sprint item its sprint's slots hold instead, SHARE_JQ), outside the human floor (HUMAN_PASS), which is the human's own work and never cut off, and outside the
# trainee floor (TRAINEE_PASS), whose start runs on a free trainee key and spends no session the cap
# guards. A Claude canary waits like any other item of its project. pick_item lets the first held item go when nothing
# else can start, so the cap never leaves a slot idle.
share_why() {
  [ -z "$(share_floor)" ] || return 0
  share_state
  # bounded: one row per project, the share table; a numeric setting
  jq -r --argjson s "$SHARE_STATE" --argjson h "$DISPATCH_PROJECT_SHARE_H" "$SHARE_JQ"'
    select(share_held($s)) | (.project // "") as $p | $s.projects[$p] as $x
    | "project share: \($p) started \($x.n) of the \($s.total) items in \($h)h, at or over its \($x.cap)% (DISPATCH_PROJECT_SHARE)"' <<<"$1" 2>/dev/null
  return 0
}

# share_door_of <item json> -> the door a pass's start of the item goes through, which it records as
# `share_door` (SHARE_JQ): the floor's (share_floor), else share_door_at, where an item the cap still holds
# at its start is one pick_item let go. Unreadable, nothing: the start reads `unstamped`.
share_door_of() {
  local f; f=$(share_floor)
  if [ -n "$f" ]; then echo "$f"; return 0; fi
  share_state
  # bounded: one row per project, the share table
  jq -r --argjson s "$SHARE_STATE" "$SHARE_JQ"'share_door_at($s)' <<<"$1" 2>/dev/null
  return 0
}

# held_return -- a canary queue item its pinned source holds goes back to its lane (canary_return) once it has
# queued DISPATCH_STARVED_MIN or longer. No board item goes back to its row: the project share cap
# holds starts, never the queue (the human, 2026-12-01: nothing stops board -> queue but the cap). Run after the pass.
held_return() {
  canary_return "$(date -u -d "-$DISPATCH_STARVED_MIN min" +%Y-%m-%dT%H:%M:%SZ)"
  return 0
}

# held_mark -- each queued item runnable leaves out (runnable_held) gets a skipped event naming its gate: files (another
# item holds a file it names, or an earlier queued one naming it goes first) or live (a run of its own is live). item_skip
# writes one an item a gate, so an item held pass after pass writes one. Run after the pass.
# Why: those items never reached a pick, so nothing named them: validate-ar-9120-19fe819e sat queued 3h behind the
# lock rule on 2026-12-15 with no line saying why (ar-9880).
held_mark() {
  local it by project
  while IFS= read -r it; do
    [ -n "$it" ] || continue
    # A client's project hidden here gets pick's hidden event, by slug: its headline and area stay off the chain log.
    project=$(jq -r '.project // ""' <<<"$it")
    [ -z "$project" ] || project=$(project_lookup "$project") || project=$(jq -r '.project' <<<"$it")
    if [ -n "$project" ] && ! project_visible "$project"; then item_skip "$it" hidden "$(jq -r .slug <<<"$it")"; continue; fi
    by=$(jq -r '.held.by // ""' <<<"$it")
    case $(jq -r '.held.gate // ""' <<<"$it") in
      files) item_skip "$it" files "$(item_headline "$it") (lock $(jq -r '.held.lock // ""' <<<"$it") is held by $by)" ;;
      live) item_skip "$it" live "$(item_headline "$it") (session $by is still live)" ;;
    esac
  done < <(runnable_held 2>/dev/null)
  return 0
}

# outside_mark -- records on each queued item what holds it from outside dispatch's own wait, as agent-queue's
# `outside_hold`: another open red ("cluster <fleet-shepherd infra>" for cluster work), or the human's core-only
# policy for its row (core_gate's reason, the words start_item_prep refuses it with). It clears the mark with an
# `outside_cleared` stamp once nothing holds it, so `ready` and the queued age count only the wait dispatch itself
# owns (ask eUUTE6, ar-4554). The item keeps no hold, so the pass weighs it as before and starts it once it may.
# A board that cannot be read leaves an item's mark as it was.
# Why: each fix since 2026-11-24 let one held class out of the age, and the next trip came from a class still
# counted: on 2026-12-01 hc-1103 (k3s NotReady) and db-429, db-461 (the unity pool finding) made the p90 436m against
# its 420m bound while each outage had its own watch; on 2026-12-11 four unity-core-playground items core-only held
# made it 790m with ten items ready.
outside_mark() {
  local it slug why was now cwords='' cread=0 row feed
  local CORE_ROW=$CORE_ROW
  now=$(date -u +%Y-%m-%dT%H:%M:%SZ)
  while IFS= read -r it; do
    [ -n "$it" ] || continue
    why=''
    if cluster_item "$it"; then
      [ "$cread" = 1 ] || { cwords=$(cluster_words); cread=1; }
      [ -z "$cwords" ] || why="cluster $cwords"
    fi
    row=$(jq -r '.row // ""' <<<"$it")
    if [ -z "$why" ] && [ -n "$row" ]; then
      # The board's core verdicts, read once for the whole loop (core_gate runs in a subshell and keeps none).
      [ -n "$CORE_ROW" ] || ! dispatch_off_project "${DISPATCH_CORE_PROJECTS:-}" "${row%%:*}" || ! feed=$(promote_feed </dev/null) || CORE_ROW=$(core_row_ids "$feed")
      why=$(core_gate "${row%%:*}" "${row#*:}" "$(jq -r '.task // "" | split("\n")[0]' <<<"$it")" </dev/null) || continue
    fi
    was=$(jq -r '.outside_hold // ""' <<<"$it")
    [ "$why" != "$was" ] || continue
    slug=$(jq -r .slug <<<"$it")
    if [ -n "$why" ]; then
      agent-queue set "$slug" outside_hold="$why" >/dev/null 2>&1 || say "queue item $slug: could not record its outside hold ($why)"
    else
      agent-queue set "$slug" outside_hold= outside_cleared="$now" >/dev/null 2>&1 || say "queue item $slug: could not clear its outside hold ($was)"
    fi
  done < <(agent-queue list --json --state queued 2>/dev/null | jq -c 'select(.hold == null)' 2>/dev/null)
  return 0
}

# active_items -> the active queue items, one JSON object a line (`agent-queue list --json --state active`); rc the
# read's. Every read of them in fleet-dispatch goes through it. A step that moves no item may keep its one read in a
# local ACTIVE_SNAP (each agent-queue start is about 50 ms, ar-9956), unset again when that read failed. Otherwise one
# command keeps one read in SCRATCH (scratch.sh), as record_read keeps the chain record, keyed by the mtimes of the
# queue dir and its active state dirs: every item write is a rename into or out of one of them, so a start, a move or
# another session's add keys a fresh read, and a pass that writes none lists the queue once. A failed read is not
# kept. With no scratch dir or no stat it reads now. Why: a read is 0.6 to 0.85 s, and on razer one run pass listed
# it 7 times and one kick 15 (2026-12-18, ar-10255).
active_items() {
  if [ -n "${ACTIVE_SNAP+x}" ]; then [ -z "$ACTIVE_SNAP" ] || printf '%s\n' "$ACTIVE_SNAP"; return 0; fi
  local q key f t old rc
  # Keyed before the read, so a write during it leaves this copy under a key the dirs no longer have. The root
  # too: a state dir not made yet (a fresh store has no review/) gives no stat, and making it moves the root.
  [ -n "${SCRATCH:-}" ] && [ -d "$SCRATCH" ] && q=${AGENT_QUEUE_DIR:-$(store_dir queue 2>/dev/null)} &&
    key=$(stat -c %.9Y "$q" "$q/queued" "$q/running" "$q/review" 2>/dev/null; :) && [ -n "$key" ] ||
    { agent-queue list --json --state active 2>/dev/null; return; }
  f=$SCRATCH/active.${key//$'\n'/.}
  [ ! -e "$f" ] || ! cat "$f" 2>/dev/null || return 0
  t=$SCRATCH/part.${f##*/}.$BASHPID
  agent-queue list --json --state active >"$t" 2>/dev/null; rc=$?
  [ "$rc" = 0 ] || { rm -f "$t"; return "$rc"; }
  mv -f "$t" "$f" || return 1
  for old in "$SCRATCH"/active.*; do [ "$old" = "$f" ] || rm -f "$old"; done   # one copy a command, as record_read
  cat "$f"
}

# room_sessions <active items> -> "<host>|<server>|<session> <rc>" for each worker session the items name, rc
# session_live's answer. pass_room keeps them in SESSION_SNAP for every count of one room (ar-7539). One ssh a
# worker asks tmux about each of its sessions (host_sessions): one ssh a session was 12.4 s of every kick round
# with 79 worker sessions (2026-12-07, ar-8066). A name that is not one word of [A-Za-z0-9._-] is left out, so
# session_live asks about it on its own ssh.
room_sessions() {
  local host t i r
  local -a row=() rc=()
  local -A targets=()
  fleet_hosts >/dev/null
  mapfile -t row < <(jq -rs --arg me "${FLEET_HOST:-}" '[.[] | select(.state != "queued" and (.mode // "") != "job" and (.host // "") != "" and .host != $me)
    | .host as $h | (.session // "") | select(test("^[A-Za-z0-9._-]+:[A-Za-z0-9._-]+$")) | "\($h)|\(.)"] | unique[]' <<<"$1" 2>/dev/null)
  for t in "${row[@]}"; do targets[${t%%|*}]+=" ${t#*|}"; done
  for host in "${!targets[@]}"; do
    mapfile -t rc < <(host_sessions "$host" "${targets[$host]}")
    i=0
    for t in ${targets[$host]}; do
      r=0; [ "${rc[i]:-}" != 1 ] || r=1
      echo "$host|${t%%:*}|${t#*:} $r"; i=$((i + 1))
    done
  done
}

# host_sessions <host> <server:session ...> -> tmux has-session's rc for each, one a line in the order given, from one
# ssh; 1 for each when the worker left the roster; nothing when the ssh failed or its answer fell short, which
# room_sessions reads as live (cannot-tell is live, as session_live).
host_sessions() {
  local out t n=0
  for t in $2; do n=$((n + 1)); done
  if ! fleet_host "$1" >/dev/null; then for t in $2; do echo 1; done; return 0; fi
  # shellcheck disable=SC2016 # the worker's shell expands these
  out=$(fleet_host_run "$1" env FLEET_ROOM_SESSIONS="$2" sh -c 'for t in $FLEET_ROOM_SESSIONS; do tmux -L "${t%%:*}" has-session -t "=${t#*:}" 2>/dev/null; echo $?; done' 2>/dev/null)
  [ "$(grep -c . <<<"$out")" != "$n" ] || printf '%s\n' "$out"
}

live_where() {
  active_items | jq -r '
    select(.state != "queued" and .by == "dispatch")
    | select('"$1"')
    | (.host // "") as $h | (.session // "") | select(contains(":")) | index(":") as $i | "\(.[:$i]) \(.[$i + 1:]) \($h)"' 2>/dev/null |
    while read -r server sess host; do session_live "$sess" "$server" "$host" && echo "$sess"; done
  return 0
}

# short_item <item json> -- the item is in a class under its classes.json min_live (agent-queue marks it `short`).
short_item() { jq -e '.short == true' <<<"$1" >/dev/null 2>&1; }

# short_floor_open -- SHORT_PASS says the start is a short item (short_item; start_item sets it per item,
# short_floor_start for its pass): an account refused for its weekly pace alone takes it, as on the run
# floor (acct_room). The reserve, the 5h window, committed burn, load, fleet-assess, agent-hold and
# the github budget still hold it (ar-4890: unity at 1 of its min_live 6 while the pace held every start).
short_floor_open() { [ "${SHORT_PASS:-0}" = 1 ]; }

# human_urgent <item json lines> -> the human's own work among them, which their standing rule keeps
# clear of the weekly pace (dotfiles CLAUDE.md, "Hard limits on budgets"; the human floor): the items they
# queued as urgent, their fresh asks (ASK_JQ), and the ready phases of the plans they approved
# (human_plan_phases), in queue order. Past a full pace target they wait in queue order like any item.
human_urgent() {
  # bounded: an epoch second or a count; a numeric setting
  jq -sc --slurpfile plan <(printf '%s\n' "$(human_plan_phases "$1" | jq -sc 'map(.slug)')") \
    --argjson now "$(date +%s)" --argjson h "$DISPATCH_ASK_FRESH_H" "$ASK_JQ"'
    .[] | select(human_urgent_item or fresh_ask($now; $h)
                 or (.slug as $s | $plan[0] | index($s)))' <<<"$1"
}

# human_plan_phases <item json lines> -> the first phase of each approved plan among them, in queue
# order: a plan item the human queued (`from: human`; agent-queue admits no machine filer's plan as
# approved), one a plan, and none of a plan the human floor already started a phase of this pass
# (PLANS_STARTED). The items are runnable ones, so an `after:` or tag hold already keeps a phase out.
# They pass the weekly pace on the human floor; under a full pace target they wait in queue order,
# as the plan floor that started them past it is gone (plan vast-soaring-prism P3).
human_plan_phases() {
  local p sup="[]"
  # A superseded plan's phases are another plan's (plan_superseded): none starts here.
  while IFS= read -r p; do
    if plan_superseded "$p"; then sup=$(jq -c --arg p "$p" '. + [$p]' <<<"$sup"); fi
  done < <(jq -r '.plan // empty' <<<"$1" 2>/dev/null | sort -u)
  jq -sc --arg done "${PLANS_STARTED:-}" --slurpfile sup <(printf '%s\n' "$sup") "$HUMAN_ASK_JQ"'($done | split("\n")) as $d
    | to_entries | map(select((.value | human_plan_item)
        and (.value.plan as $p | ($d | index($p) | not) and ($sup[0] | index($p) | not))))
    | group_by(.value.plan) | map(first) | sort_by(.key)[] | .value' <<<"$1" 2>/dev/null
  return 0
}

# sprint_slots_full -> "<project>\t<live>\t<slots>", one line per project whose open sprint runs as many of its
# `sprint` items as its slots: the live sessions dispatch started of them, on any harness. pick_item reads it
# once a pick, after sprint_rows_ready in its own shell, so a start earlier in the pass counts.
sprint_slots_full() {
  local p n
  for p in "${!SPRINT_SLOTS[@]}"; do
    n=$(live_where "(.project // \"\") == $(jq -cn --arg p "$p" '$p') and ((\" \" + (.tags // \"\") + \" \") | contains(\" sprint \"))" | grep -c . || true)
    [ "$n" -lt "${SPRINT_SLOTS[$p]}" ] || printf '%s\t%s\t%s\n' "$p" "$n" "${SPRINT_SLOTS[$p]}"
  done
  return 0
}

# sprint_slots_why <item json> <sprint_slots_full> -> why a sprint's slots hold the item, or nothing: a `sprint`
# item of a project whose open sprint runs its N slots (`--slots N`) waits for one to end. The slots are the
# sprint's share of the pace target, never more: an item under them still needs room under the target and its
# account's, and the project share cap does not hold it (share_slotted). A red or the human's own item (share_exempt
# `red`, `human`) passes it, as it passes the share; no floor or let-go passes it otherwise.
sprint_slots_why() {
  local p
  [ -n "$2" ] && [[ "$1" == *sprint* ]] || return 0
  p=$(jq -r "$SHARE_JQ"'select((" " + (.tags // "") + " ") | contains(" sprint "))
    | select(share_exempt | . != "red" and . != "human") | .project // empty' <<<"$1" 2>/dev/null)
  [ -n "$p" ] || return 0
  awk -F'\t' -v p="$p" '$1 == p { printf "sprint slots: the open sprint of %s runs %s of its %s (notes projects --commit --slots)\n", p, $2, $3 }' <<<"$2"
}

# sync_sprint_tags -- keep each queued board item's `sprint` tag in step with row_sprint so an item
# promoted during an open sprint loses `sprint` when the sprint closes or its row leaves it, and one
# queued before its row joined an open sprint gains it. Skips when the board read failed (SPRINT_LOADED
# empty) so an unreadable feed never strips sprint tags.
sync_sprint_tags() {
  local slug row tags project key has in_sprint new_tags t why tl
  [ "$DRY" = 0 ] || return 0
  sprint_rows_ready
  [ -n "$SPRINT_LOADED" ] || return 0
  while IFS=$'\t' read -r slug row tags; do
    [ -n "$slug" ] && [ -n "$row" ] || continue
    project=${row%%:*} key=${row#*:}
    [ "$project" != "$row" ] && [ -n "$project" ] && [ -n "$key" ] || continue
    has=0; [[ " $tags " != *" sprint "* ]] || has=1
    in_sprint=0; [ "$(row_sprint "$project" "$key")" = 0 ] && in_sprint=1
    [ "$has" != "$in_sprint" ] || continue
    if [ "$in_sprint" = 1 ]; then
      new_tags="${tags:+$tags }sprint"
      why="added sprint tag ($row is in an open sprint)"
    else
      new_tags=''
      read -ra tl <<<"$tags"
      for t in "${tl[@]}"; do
        [ "$t" = sprint ] || new_tags="${new_tags:+$new_tags }$t"
      done
      why="removed sprint tag ($row left the open sprint)"
    fi
    if agent-queue set "$slug" "tags=$new_tags" >/dev/null 2>&1; then
      say "queue item $slug: $why"
      unset NEXT_QUEUED
    else
      say "queue item $slug: agent-queue set failed, sprint tag left as it is (wanted: $why)"
    fi
  done < <(agent-queue list --json --state queued 2>/dev/null |
    jq -r 'select((.row // "") != "") | [(.slug // ""), (.row // ""), (.tags // "")] | @tsv' 2>/dev/null)
  return 0
}

# sprint_top_up -- queue an open sprint's dispatchable rows (fill_day's `sprint` floor) on every run pass,
# before the floors and the queue pass read the queue, so the queue order (agent-queue's `sprint` bucket, and
# pass_order for an urgent one) takes them ahead of the queued items off the sprint. The low-water fill reads the
# board only after the queue pass, and over the low water not for sprint rows at all, so on 2026-11-21 sprint rows
# that turned dispatchable could wait behind queued off-sprint low items (ar-3816). <room> is the pass's room: it queues up to that or DISPATCH_LOW_WATER, whichever is more,
# as the low-water fill does. Nothing to do with no unstarted open sprint row
# (SPRINT_PROJECT) or in a dry run: a gate stops the start, never the queueing. Its judge call reads the sprint's rows alone and keeps its JUDGE_RC to itself, so the
# pass's own fill still judges every new row; a judge that fails here fails rc 1 with SPRINT_JUDGE_RC and
# SPRINT_JUDGE_WHY set, which cmd_run makes the pass's, so the pass calls a failing judge once.
sprint_top_up() {
  local want JUDGE_RC='' JUDGE_WHY='' FILLED=0
  [ "$DRY" = 0 ] || return 0
  sprint_rows_ready
  sync_sprint_tags
  [ "${#SPRINT_PROJECT[@]}" -gt 0 ] || return 0
  want=$DISPATCH_LOW_WATER; [ "${1:-0}" -le "$want" ] || want=$1
  [ "$want" -gt 0 ] || return 0
  if ! fill_day "$want" sprint; then
    SPRINT_JUDGE_RC=$JUDGE_RC SPRINT_JUDGE_WHY=$JUDGE_WHY
    say "sprint: $(judge_failed), so no sprint row was queued ahead of the queue pass"
    return 1
  fi
  [ "$FILLED" = 0 ] && return 0
  say "queued $FILLED dispatchable row(s) of the open sprint ahead of the queue pass"
  unset NEXT_QUEUED
}

ask_rows_load() {
  local p i b
  ASK_ROW=()
  [ "${DISPATCH_ASK_FRESH_H:-0}" -gt 0 ] 2>/dev/null || return 0
  b=$(notes board --json 2>/dev/null) || return 0
  asker_map
  while IFS=$'\t' read -r p i; do
    [ -n "$p" ] && [ -n "$i" ] || continue
    ASK_ROW["$p"$'\t'"$i"]=1
  # bounded: an epoch second or a count; a numeric setting; one entry per asking role
  done < <(jq -r --argjson now "$(date +%s)" --argjson h "$DISPATCH_ASK_FRESH_H" --argjson askers "$ASKER_MAP" '
    .rows[]? | select(.state == "open" and .id != null and any(.tags[]?; . == "requested") and (($askers[.id] // "") != "agent"))
    | select(((.since // "") | try ("\(.)T00:00:00Z" | fromdateiso8601) catch null) as $t
        | $t != null and ($t + 86400) > ($now - $h * 3600))
    | "\(.project)\t\(.id)"' <<<"$b" 2>/dev/null)
}

# ask_top_up -- queue the human's fresh asks still on the board (fill_day's `ask` floor) on every run pass,
# before the pass reads the queue, so a full pace target or the weekly pace no longer leaves them unqueued:
# the human floor and the preempt only ever saw a QUEUED fresh ask, and the board fill does not run at a full
# target or past a gate, so a row asked today sat as a row until the pace cleared (ar-3471, as sprint_top_up
# for ar-3816). It only queues: what starts is the human floor's and the preempt's, past the same gates.
# Nothing to do with no fresh ask row or in a dry run: a gate stops the floor's start,
# never the queueing. Like sprint_top_up, its judge call keeps its JUDGE_RC to itself;
# a judge that fails rc 1 with ASK_JUDGE_RC and ASK_JUDGE_WHY set, which cmd_run makes the pass's.
ask_top_up() {
  local want JUDGE_RC='' JUDGE_WHY='' FILLED=0
  [ "$DRY" = 0 ] || return 0
  ask_rows_load
  want=${#ASK_ROW[@]}
  [ "$want" -gt 0 ] || return 0
  if ! fill_day "$want" ask; then
    ASK_JUDGE_RC=$JUDGE_RC ASK_JUDGE_WHY=$JUDGE_WHY
    say "ask: $(judge_failed), so no fresh ask row was queued ahead of the queue pass"
    return 1
  fi
  [ "$FILLED" = 0 ] && return 0
  say "queued $FILLED fresh ask row(s) (asked in the last ${DISPATCH_ASK_FRESH_H}h, DISPATCH_ASK_FRESH_H) ahead of the queue pass"
  unset NEXT_QUEUED
}

# human_floor_open -- HUMAN_PASS says the start is the human's urgent item or fresh ask (human_floor_start): an account
# refused for its weekly pace alone takes it, as on a floor (acct_room). The reserve, the 5h window,
# committed burn, load, fleet-assess, agent-hold and the github budget still hold it.
human_floor_open() { [ "${HUMAN_PASS:-0}" = 1 ]; }

# human_floor_start <item json lines> <room> <why> -- start the human's urgent items and fresh asks among them past
# <why>, the gates that held the pass, once nothing but the weekly pace holds it; the hold stands
# (start_item). Load, memory and fleet-assess hold them as any start: the plan load floor that started approved
# plan phases past this machine's load is gone (plan floors-obey-load P1). Rc FLOOR_SHUT when none is queued or
# another gate holds.
human_floor_start() {
  local urgent rc
  urgent=$(human_urgent "$1")
  [ -n "$urgent" ] && [ -z "$(HUMAN_PASS=1 gate)" ] || return "$FLOOR_SHUT"
  say "$3; the human's urgent items and asks start past the weekly pace"
  HUMAN_PASS=1
  start_items "$urgent" "$2"; rc=$?
  HUMAN_PASS=0
  return "$rc"
}

# acct_rows -> the `claude-acct room --json` answer the caller already read (ACCT_ROWS), else the one the round's
# pick read (PICK_ACCT_ROWS, start_round_pick), else one asked now.
acct_rows() { printf '%s\n' "${ACCT_ROWS:-${PICK_ACCT_ROWS:-$(claude-acct room --json 2>/dev/null)}}"; }

# shared_read <key> <command...> -> the command's stdout, stderr and rc, read once a round of picks: the first
# call in the round (PICK_SHARE, start_round_pick) runs it and keeps all three under <key>, each later call of the
# round replays them, a failed read too (a route's refusal is its nonzero rc); with no round open, it runs now.
# Its callers read in $(...), which can fill no variable of the round's, so the answer is kept in a file. Only a read no pick of the round changes goes through it:
# nothing launches until the round's picks end (start_round_run). Why: a 13-start queue step spent about 45 s
# reading the same github budget, started events, ladder rows and routes once a pick (ar-9334, ar-9444); the started
# events are the command's one record read now (record_read).
shared_read() {
  local f
  [ -n "${PICK_SHARE:-}" ] || { "${@:2}"; return; }
  f=$PICK_SHARE/${1//\//%}
  [ -e "$f.rc" ] || { "${@:2}" >"$f.out" 2>"$f.err"; echo "$?" >"$f.rc"; }
  cat "$f.out"; [ ! -s "$f.err" ] || cat "$f.err" >&2
  return "$(<"$f.rc")"
}

# acct_room -- the account a run start may take, from claude-acct's published answer: one
# `claude-acct room --json` a step (ACCT_ROWS holds it, local to the caller that shares it; each
# pick of a round reads afresh, since a start moves the burn: acct_rows). Its pick, the best account with room; while a
# floor is open and there is none, the best refused for its pace alone (room.reasons == ["pace"]):
# the reserve, its 5h window and committed burn still refuse. Sets ACCT_DIR (empty for the main
# account), ACCT_WHY (claude-acct's own refusal sentence, plus why an open floor lifted none) when none may, and ACCT_PAST_PACE=1 when
# the start goes past an account's pace. rc 1 when none may, 2 when none may and an account cannot
# be read, or claude-acct gave no answer.
acct_room() {
  local lift=false floor='' pick unread
  ACCT_DIR='' ACCT_WHY='' ACCT_PAST_PACE=0
  ACCT_ROWS=$(acct_rows)
  if ! jq -e '.accounts | type == "array"' <<<"$ACCT_ROWS" >/dev/null 2>&1; then
    ACCT_ROWS='' ACCT_WHY="claude-acct room --json gave no answer"; return 2
  fi
  if human_floor_open; then floor=human; elif short_floor_open; then floor=class; fi
  [ -z "$floor" ] || lift=true
  # bounded: lift is true or false
  pick=$(jq -r --argjson lift "$lift" '[(.pick as $p | .accounts[] | select(.name == $p) | "0 \(.dir)"),
      (select($lift) | .accounts | sort_by(.rank)[] | select(.room.reasons == ["pace"]) | "1 \(.dir)")]
    | first // empty' <<<"$ACCT_ROWS")
  if [ -n "$pick" ]; then ACCT_PAST_PACE=${pick%% *} ACCT_DIR=${pick#* }; return 0; fi
  # With a floor open and an account past its pace, say why the floor did not lift it.
  # bounded: lift is true or false, floor one of two names
  IFS=$'\x1f' read -r unread ACCT_WHY < <(jq -r --argjson lift "$lift" --arg floor "$floor" '
    [any(.accounts[]; .state == "unread"),
       (.why // "claude-acct gave no reason")
       + (if $lift and any(.accounts[].room.reasons[]?; . == "pace")
          then "; the \($floor) floor lifts an account refused for its pace alone, and every one past its pace has another refusal" else "" end)]
    | map(tostring) | join("\u001f")' <<<"$ACCT_ROWS")
  [ "$unread" = true ] && return 2
  return 1
}

# other_room -> rc 0 when a source some harness in the map spends (its `source`) has room, read from
# the sources claude-acct room --json carries (ACCT_ROWS, which acct_room read).
other_room() {
  [ -r "$HARNESSES" ] && [ -n "${ACCT_ROWS:-}" ] || return 1
  jq -e --slurpfile map "$HARNESSES" '[$map[0].harnesses[]? | .source // empty] as $s
    | any(.sources[]?; .room.ok == true and (.name as $n | any($s[]; . == $n)))' <<<"$ACCT_ROWS" >/dev/null 2>&1
}

# live_hand -> "<project>/<area> <weight>[ <host>]", as live_runs, per live queue item a run slot does not hold: any `by`
# but dispatch (a hand start, a resume, a --running record with no origin). They add load, which the gate reads, but no
# run slot; on a fleet worker their memory and load are in its probe like any session's (host_free). A parked one adds no load.
live_hand() {
  local slug server sess by project area state weight _agent _started _sids host
  while IFS=$'\x1f' read -r slug server sess by project area state weight _agent _started _sids host; do
    [ -n "$sess" ] || continue
    [ "$by" != dispatch ] || continue
    [ -n "$host" ] || ! parked "$sess" "$_sids" || continue
    session_live "$sess" "$server" "$host" && printf '%s/%s %s%s\n' "$project" "$area" "$weight" "${host:+ $host}"
  done < <(item_sessions)
  return 0
}

# other_source_start <item json lines> <why> -- past a full Claude pace target, start the items that route
# to a non-Claude source with room: the target is Claude's budget (pace_target), so codex, go, ocfree and
# the gateway teams wait on their own room (pace, reserve, budget and rpm cap, in claude-acct room --json), never on it.
# CLAUDE_FULL=1 makes route refuse claude, so an item starts only on another candidate. Tried: an item pinned
# to a harness whose source has room (a non-Claude lane's canary among them), one whose cached verdict (lane_cached) names such a harness, and at
# most one unclassified item a slot (its verdict is cached when it routes nowhere, so a pass asks
# model-lane little). Bound: the free slots of the sources with room (their cap less live: room --json max_live is rpm over run_rpm; 1 a pass for one
# with no cap); start_items reads the gate again each start.
# Rc FLOOR_SHUT when nothing is due.
other_source_start() {
  local items rows slots open s v fresh
  rows=$(acct_rows)
  open=$(jq -c --slurpfile map "$HARNESSES" '[.sources[]? | select(.room.ok == true) | .name] as $ok
    | [$map[0].harnesses | to_entries[]? | select(.value.source as $s | $s != null and any($ok[]; . == $s)) | .key]' <<<"$rows" 2>/dev/null)
  slots=$(jq -r --slurpfile map "$HARNESSES" '[$map[0].harnesses[]? | .source // empty] as $s
    | [.sources[]? | select(.room.ok == true and (.name as $n | any($s[]; . == $n)))
       | if .max_live then ([.max_live - (.live // 0), 0] | max) else 1 end] | add // 0' <<<"$rows" 2>/dev/null)
  [[ "$slots" =~ ^[0-9]+$ ]] && [ "$slots" -gt 0 ] || return "$FLOOR_SHUT"
  items=$(fresh=0; while IFS= read -r s; do
    [ -n "$s" ] || continue
    if item_pinned "$s"; then
      jq -e --slurpfile o <(printf '%s\n' "${open:-[]}") '.agent as $a | any($o[0][]; . == $a)' <<<"$s" >/dev/null 2>&1 && printf '%s\n' "$s"
      continue
    fi
    v=$(lane_cached "$(jq -r .slug <<<"$s")")
    if [ -n "$v" ]; then
      jq -e --slurpfile o <(printf '%s\n' "${open:-[]}") 'any(.candidates[]?; .harness as $h | $h != "claude" and any($o[0][]; . == $h))' <<<"$v" >/dev/null 2>&1 && printf '%s\n' "$s"
    elif [ "$fresh" -lt "$slots" ]; then fresh=$((fresh + 1)); printf '%s\n' "$s"; fi
  done < <(jq -c 'select(((" " + (.tags // "") + " ") | contains(" red ")) | not)' <<<"$1"))
  [ -n "$items" ] || return "$FLOOR_SHUT"
  [ -z "$(gate)" ] || return "$FLOOR_SHUT"
  say "$2; $slots slot(s) free on other sources, so items routed off Claude start past it"
  OTHER_PASS=1 CLAUDE_FULL=1 FLOOR_QUIET=1 UNITS_FREE=$(( slots * 2 )) start_items "$items" "$slots"
}

# short_floor_start <item json lines> <room> <why> -- start the short items among them (short_item) past
# <why>, the gates that held the pass, once nothing but the weekly pace holds them (short_floor_open);
# the hold stands (start_item). Rc FLOOR_SHUT when there is no room, none is short or another gate holds.
short_floor_start() {
  local short rc
  [ "${2:-0}" -gt 0 ] || return "$FLOOR_SHUT"
  short=$(jq -c 'select(.short == true)' <<<"$1" 2>/dev/null)
  [ -n "$short" ] && [ -z "$(SHORT_PASS=1 gate)" ] || return "$FLOOR_SHUT"
  say "$3; the items of a class under its classes.json min_live start past the weekly pace"
  SHORT_PASS=1; start_items "$short" "$2"; rc=$?
  SHORT_PASS=0
  return "$rc"
}

# record_read -> `notes log --days 2 --json`, the chain record the start window (started_epochs), the reap moves
# (hour_events) and the last run start (last_run_start) read, with notes' rc: nonzero when it cannot be read, so a
# reader fails closed rather than reading an empty record as no starts and no moves. One command keeps one read
# (in SCRATCH, the command's scratch dir, scratch.sh) while the record file (NOTES_INGEST) is
# unchanged: any line written since, by this command's own starts or any other writer, keys a fresh read. A failed
# read is not kept, so the next reader tries again. With no scratch dir, or a record file it cannot stat (so no change
# it could see), it reads now. Why: every gate of a pass, once a candidate, read the whole record again (ar-10092).
record_read() {
  local f key t rc
  # Keyed before the read: a line that lands during it leaves this copy under a key the file no longer has.
  [ -n "${SCRATCH:-}" ] && [ -d "$SCRATCH" ] && key=$(stat -c '%i.%s.%.9Y' "$NOTES_INGEST" 2>/dev/null) ||
    { notes log --days 2 --json 2>/dev/null; return; }
  f=$SCRATCH/log.$key
  # A copy another reader just replaced is gone before cat opens it: read afresh then.
  [ ! -e "$f" ] || ! cat "$f" 2>/dev/null || return 0
  t=$SCRATCH/part.$key.$BASHPID   # named here: in the command's own redirect, $BASHPID would expand in its forked child
  notes log --days 2 --json >"$t" 2>/dev/null; rc=$?
  [ "$rc" = 0 ] || { rm -f "$t"; return "$rc"; }
  mv -f "$t" "$f" || return 1
  # One copy a command: a copy under an older key is a record no reader keys again, so it goes now (a reader that
  # opened it keeps reading). Why: a long kick kept one 6.8 MB copy per record change, 59 copies and 376 MiB of
  # razer's tmpfs /tmp in 8 min (2026-12-17, ar-10135).
  local old
  for old in "$SCRATCH"/log.*; do [ "$old" = "$f" ] || rm -f "$old"; done
  cat "$f"
}

# record_unread -> the words for a record record_read could not read, which a reader that fails closed says.
record_unread() { echo "the chain record (notes log --days 2 --json) could not be read"; }

# started_epochs <now> -> the epoch second of each dispatch `started` event in the WAKE_SETTLE_MIN minutes before
# <now>, one a line; an event whose time cannot be parsed reads as <now>. pending_load's read; rc 1 when the
# record cannot be read (record_read).
started_epochs() {
  local log
  log=$(record_read) || return 1
  # bounded: two epoch seconds
  jq -r --argjson now "$1" --argjson c "$(( $1 - WAKE_SETTLE_MIN * 60 ))" "$JQ_EPOCH"'
    select(.stage == "dispatch" and .action == "started") | ((try (.ts | epoch) catch null) // $now) | select(. >= $c)' <<<"$log" 2>/dev/null
}

# pending_load [<cores>] -> "<starts> <load>": the sessions started in the last WAKE_SETTLE_MIN minutes (pace.conf, wake-pace.sh: the one settle window)
# (the `started` lines the log already holds) and the load they have
# not yet put on the pace's reading. A start's load arrives minutes late on the 1-min average, so a loop of starts that
# each read the load sees the same low number; counting the starts closes that. Hand starts and a
# pass's own earlier starts are dispatch `started` events on the chain record the moment cmd_start returns. A resume
# counts too (its event's why opens origin=resume): a restored session boots and loads like a new one. A dry run
# writes no event, so its own would-starts count instead, and it stops where the real pass would; so do the
# picks of a start_items round not yet launched (START_PENDING).
# When the cores busy now are the lower reading (pace_load), a start counts only until that reading
# shows it: the busy reading averages the CPU over its last <span> seconds, so a start <age> seconds
# old is in it for age/span of its load, and counts the rest (1 - age/span), nothing once older than
# the span. Counted whole for the window on top of the busy reading it was counted twice, and the
# double count capped starts at 28 of 35 on an idle machine (2026-12-01, ar-7228). A start whose time cannot be
# parsed counts whole. A record it cannot read (started_epochs) prints nothing, says so on stderr and returns 1: the
# starts are unknown, never 0, so the load gate holds (load_why).
pending_load() {
  local cores=${1:-$(pace_cores)} now eps busy span load1 decay=0
  [ "$DISPATCH_START_LOAD" != 0 ] || { echo "0 0.0"; return; }
  now=$(date +%s)
  eps=$(started_epochs "$now") || { echo "pending_load: $(record_unread), so the starts of the last ${WAKE_SETTLE_MIN} min are unknown" >&2; return 1; }
  read -r busy span < <(cpu_busy "$cores") || true
  load1=$(cut -d' ' -f1 "$DISPATCH_LOADAVG" 2>/dev/null)
  if [ -n "${busy:-}" ] && awk -v b="$busy" -v l="${load1:-0}" 'BEGIN { exit !(b < l) }'; then decay=1; fi
  local pend=${START_PENDING:-0}   # mechanism: the picks of a start_items round not yet launched, a count
  pend=$(( pend + ${LAUNCHING_N:-0} ))   # mechanism: a kick serve's launches still running (kick_serve), a count
  # The epochs may be the command's shared read (record_read), taken before now: the window is cut again here.
  LC_ALL=C awk -v now="$now" -v l="$DISPATCH_START_LOAD" -v decay="$decay" -v span="${span:-0}" -v win="$(( WAKE_SETTLE_MIN * 60 ))" -v dry="$(( $([ "${DRY:-0}" != 1 ] || echo "${STARTED:-0}") + pend ))" '
    NF { age = now - $1; if (age < 0) age = 0
         if (age > win) next
         w = (decay && span > 0) ? 1 - age / span : 1
         if (w > 0) { n++; s += w } }
    END { n += dry; s += dry; printf "%d %.1f\n", n, s * l }' <<<"$eps"
}

# load_why -> why this machine's load holds a start, or nothing. Every start reads it: no floor goes past it
# (plan floors-obey-load P1, the human 2026-12-08: only load and the weekly pace cap a start). Recent starts it
# cannot count (pending_load fails) hold too, as "load unknown: ...".
# over_pace <load> <cores> [pending] -- that load, plus what recent starts will add, is over the
# MAX_LOAD pace per core. This machine's gate (its load from pace_load) and each fleet worker's
# (its probe's 1-min load, host_why) read it the same way.
over_pace() { awk -v l="$1" -v c="$2" -v p="${3:-0}" -v m="$MAX_LOAD" 'BEGIN { exit !((l + p) / c > m) }'; }

# cpu_set -> the CPUs this process may run on, as a list ("2-11,18-27"): DISPATCH_CPUS_ALLOWED, else its
# Cpus_allowed_list, the set nproc counts.
cpu_set() { echo "${DISPATCH_CPUS_ALLOWED:-$(awk '$1 == "Cpus_allowed_list:" { print $2 }' /proc/self/status 2>/dev/null)}"; }

# pace_cores -> the cores the load pace judges, nproc over cpu_set's CPUs; the OMP_* limits a build
# exports would shrink it below the set cpu_jiffies sums.
pace_cores() { env -u OMP_NUM_THREADS -u OMP_THREAD_LIMIT nproc 2>/dev/null || echo 1; }

# cpu_jiffies -> "<busy> <total> <set>" since boot over the CPUs of cpu_set, summed from their cpuN lines
# of /proc/stat; nothing when the stat has cpuN lines and none is in the set, and the aggregate cpu line
# when it has none. The whole-machine line scaled by nproc read 20 busy CPUs of 32 as 12.5 of the 20 the
# agent cpuset holds (home-config agent-host-budget), so starts went on while that cpuset queued and
# NodeLoadHigh fired (2026-11-30, ar-7003). Iowait counts busy: a CPU waiting on a disk has no room a new
# session's git and installs would not fight for.
cpu_jiffies() {
  awk -v allow="$(cpu_set)" '
    BEGIN { n = split(allow, r, ","); for (i = 1; i <= n; i++) if (split(r[i], e, "-") == 2) { for (k = e[1] + 0; k <= e[2] + 0; k++) ok[k] = 1 } else if (r[i] != "") ok[r[i] + 0] = 1 }
    function add(k) { b[k] += $2 + $3 + $4 + $6 + $7 + $8 + $9; t[k] += $2 + $3 + $4 + $5 + $6 + $7 + $8 + $9 }
    $1 == "cpu" { add("all"); next }
    $1 ~ /^cpu[0-9]+$/ { per = 1; if ((substr($1, 4) + 0) in ok) add("set") }
    END { k = per ? "set" : "all"; if (k in t) printf "%.0f %.0f %s\n", b[k], t[k], allow == "" ? "-" : allow }' "$DISPATCH_PROC_STAT" 2>/dev/null
}

# cpu_sample -- add this machine's /proc/stat reading to DISPATCH_CPU_SAMPLES, "<epoch> <busy> <total>
# <set>" a line, oldest first, keeping those of the last CPU_SPAN_MAX seconds. The minute record
# (cmd_record) takes one, so the load pace reads CPU busy over the last minute or so without a sample of
# its own.
cpu_sample() {
  local j f="$DISPATCH_CPU_SAMPLES"
  j=$(cpu_jiffies) && [ -n "$j" ] || return 0
  mkdir -p "${f%/*}" 2>/dev/null
  { { awk -v now="$(date +%s)" -v hi="$CPU_SPAN_MAX" 'NF == 4 && now - $1 <= hi' "$f" 2>/dev/null; echo "$(date +%s) $j"; } > "$f.$$" && mv -f "$f.$$" "$f"; } 2>/dev/null || rm -f "$f.$$"
}

# cpu_busy <cores> -> "<busy cores> <span>", span the age in seconds of the sample it read against (pending_load
# decays a start over it). It reads only the samples taken over its own CPU set: a delta between two sets (a pinned
# timer's sample read from an unpinned shell, or a line from before the set was recorded) means nothing.
cpu_busy() {
  local j
  j=$(cpu_jiffies) && [ -n "$j" ] || return 0
  awk -v now="$(date +%s)" -v j="$j" -v c="$1" -v lo="$CPU_SPAN_MIN" -v hi="$CPU_SPAN_MAX" '
    BEGIN { split(j, n, " ") }
    NF == 4 && $4 == n[3] && now - $1 >= lo && now - $1 <= hi { b = $2; t = $3; ts = $1; got = 1 }
    END { if (got && n[2] > t) printf "%.1f %d\n", (n[1] - b) / (n[2] - t) * c, now - ts }' "$DISPATCH_CPU_SAMPLES" 2>/dev/null
}

# pace_load <cores> -> "<load> <load1> <busy>": the load this machine's pace judges, the lower of the
# 1-min load average and the cores busy now (cpu_busy), then each reading ("-" for one unread). Load
# average lags a spike by minutes and counts threads blocked in the kernel, which use no CPU: on
# 2026-11-17 the 0.9 pace held 150+ runnable items for an hour with the CPU 66% idle (ar-2851). A CPU
# at the pace, or waiting on its disks, reads busy too, and fleet-assess's HOLD still judges load average alone.
pace_load() {
  local load1 busy
  load1=$(cut -d' ' -f1 "$DISPATCH_LOADAVG" 2>/dev/null)
  busy=$(cpu_busy "$1"); busy=${busy%% *}
  if [ -n "$busy" ] && awk -v b="$busy" -v l="${load1:-0}" 'BEGIN { exit !(b < l) }'; then
    echo "$busy ${load1:--} $busy"
  else
    echo "${load1:-0} ${load1:--} ${busy:--}"
  fi
}

load_why() {
  local load load1 busy cores starts pend
  cores=$(pace_cores)
  read -r load load1 busy < <(pace_load "$cores")
  # Unknown starts hold the start (fail closed): read as none, a pass started into a load its starts had not shown yet.
  read -r starts pend < <(pending_load "$cores" 2>/dev/null) || { echo "load unknown: $(record_unread), so the starts of the last ${WAKE_SETTLE_MIN} min cannot be counted against the ${MAX_LOAD} pace"; return 0; }
  over_pace "$load" "$cores" "$pend" &&
    echo "load ${load}$([ "$busy" = - ] || echo " (1-min load $load1, $busy cores busy; the pace reads the lower)")$([ "$starts" = 0 ] || echo " plus $pend for $starts started in the last ${WAKE_SETTLE_MIN} min") on ${cores} cores is over the ${MAX_LOAD} pace"
  return 0
}

# assess_why -> "fleet-assess says HOLD" while fleet-assess puts this machine over its high mark (load,
# memory, stall, temperature, a local load hold), or nothing; no floor goes past it. It reads only this
# machine, so like load_why it holds a start here, not one a fleet worker takes. A critical Tctl
# (cpu-temp.sh FLEET_CRIT_TCTL), which the verdict names ahead of every other reason, is named in the
# hold (tuf-b550 powered off at 110 C, 2026-11-25, ar-6357).
assess_why() {
  local v
  v=$(fleet-assess --watch-probe 2>/dev/null) && return 0
  if [[ "$v" == "HOLD tctl "*" critical"* ]]; then echo "fleet-assess says ${v%% (*}"; return; fi
  echo "fleet-assess says HOLD"
}

# machine_why -> this machine's own holds (assess_why, load_why), "; "-joined, or nothing.
# gate reads it whole and drops it while a fleet worker is open; pick_item reads it per start.
machine_why() {
  local p parts=() out
  for p in "$(assess_why)" "$(load_why)"; do [ -z "$p" ] || parts+=("$p"); done
  [ "${#parts[@]}" -gt 0 ] || return 0
  out=$(printf '%s; ' "${parts[@]}"); printf '%s' "${out%; }"
}

# machine_here_why -> machine_why while no fleet worker takes a session (remote_open), else nothing:
# this machine's own pace holds only a start here, so while a worker takes one the pass goes on and
# pick_item places each item on whichever is open (place_host). gate reads it, and so does the
# trainee floor for its claude starts (trainee_floor_start), whose own gate skips it.
machine_here_why() {
  local mach
  mach=$(machine_why)
  [ -z "$mach" ] || ! remote_open || mach=''
  printf '%s' "$mach"
}

# gateway_why -> why the LiteLLM gateway cannot serve a run now, or nothing: its unauthenticated
# /health/readiness must answer status healthy with its database connected (budgets and keys live there).
# Unreadable refuses, as every gate does.
gateway_why() {
  local url body said
  url=$(jq -er '.gateway.url' "$HARNESSES" 2>/dev/null) || { echo "the gateway is unread ($HARNESSES names no gateway.url)"; return 0; }
  body=$(curl -sS -f -m 10 "$url/health/readiness" 2>/dev/null) || body=''
  jq -e '.status == "healthy" and ((.db // "connected") == "connected")' <<<"$body" >/dev/null 2>&1 && return 0
  said=$(jq -r '[.status, .db] | map(select(type == "string")) | join(", ")' <<<"$body" 2>/dev/null)
  echo "the gateway is not ready ($url/health/readiness: ${said:-no answer})"
}

# floor_gate -- FLOOR_WHY, why a floor of gateway harnesses (trainees, canaries) is shut: gate's
# answer, else the gateway when the cluster is red or unreadable (load_gateway_down). The gateway is the
# floor's one cluster dependency: a red k3s domain shut every trainee start on 11-19 while it answered (ar-3699);
# `fleet-shepherd infra` reads the cluster's nodes and components now, not its watches (ar-1608).
floor_gate() {
  FLOOR_WHY=$(gate)
  [ -n "$FLOOR_WHY" ] || { load_gateway_down; FLOOR_WHY=$GATEWAY_DOWN; }
  return 0
}

# cluster_item <item json> -- rc 0 for cluster work: an item of a project DISPATCH_CLUSTER_PROJECTS
# names, which waits while the cluster is red or unreadable (pick_item). Every other item starts
# whatever the cluster says.
# cluster_words -> why cluster work waits (`fleet-shepherd infra`): nothing while the k3s cluster reads green.
cluster_words() { fleet-shepherd infra 2>/dev/null; }
cluster_item() { [[ " $DISPATCH_CLUSTER_PROJECTS " == *" $(jq -r '.project // ""' <<<"$1") "* ]]; }

# cluster_login_item <item json> -- rc 0 for an item that needs the cluster login (kubeconfig, flux, the Pi
# host keys): one tagged needs:cluster (a session sets it on its own item,
# `agent-queue set <slug> tags="<its tags> needs:cluster"`, which replaces the list; trader tr-109 failed four runs on razer-laptop, Forbidden on
# freqtrade jobs, ar-5944), or a research row of a cluster_item project (hc-700 ran on a worker with no
# kubeconfig), or one whose title or task names the login's own tools (DISPATCH_CLUSTER_WORDS: kubectl, home-k3s, a trader-db
# port-forward; tr-608 started on hp-victus, which has no kube context, with no tag, ar-8830, and hc-1553, "Run kubectl
# on the workstation", a hand-filed row with no #needs/cluster, did the same past a match on kubectl --context, ar-9392). agent-land tags every after-merge and after-deploy item it adds: an ansible apply or a
# live step needs rbw, the SOPS age key and the fleet ssh aliases, and three ran on razer-laptop, which
# has none (asks lwG1vz and TFs3Mt, row hc-1300, 2026-11-28; hc-1337, ar-7354).
# It starts only on the machine with the login, the tools lease holder (fleet_tools_host, fleet-hosts.sh).
cluster_login_item() {
  [[ " $(jq -r '.tags // ""' <<<"$1") " == *" needs:cluster "* ]] && return 0
  [[ "$(jq -r '.from // ""' <<<"$1")" == research:* ]] && cluster_item "$1" && return 0
  local words   # a here-string, not a pipe into grep -q: pipefail reads its SIGPIPE as no match
  [ -n "${DISPATCH_CLUSTER_WORDS:-}" ] || return 1   # an empty ERE matches every title
  words=$(jq -r '[.title, .task] | map(. // "") | join(" ")' <<<"$1")
  grep -Eqi -- "$DISPATCH_CLUSTER_WORDS" <<<"$words"
}

# bot_grants [dir...] -> one "<dir>|<host/owner/repo> <permission>|<why unread>" line a checkout: the grant the forge bot
# DISPATCH_FORGE_BOT (fleet-worker, whose token every fleet worker pushes and merges with) holds on the Forgejo repo the
# checkout at <dir> lands on (GET collaborators/<bot>/permission: none, read, write, admin or owner). The repo is the
# checkout's (so_forgejo_repo) or, with no checkout here, the map's forgejo slug of the repo named for <dir> in .paths
# when it has no github slug. The grant is empty for a repo that lands on GitHub or that no forge names, and for a read
# that failed, whose reason is the third field: no grant holds such an item (fail open: an unread grant is one more
# failed push, as before this check). One try of DISPATCH_GRANT_READ_S seconds a repo, never so_forgejo_get's proxy
# retries; once the forge did not answer, or no token was found, the later dirs are skipped, so a forge that is down
# costs a probe one timeout. With no dir, every .paths checkout of the project map: probe_hosts reads them all once a
# probe, beside its ssh (bot_grants_keep).
bot_grants() {
  local dir repo rc slug perm out why down='' SO_FORGEJO_GATE_TRIES=1
  local -a dirs=("$@")
  [ $# -gt 0 ] || mapfile -t dirs < <(jq -r '.paths // {} | keys[]' "$(project_map_file)" 2>/dev/null)
  for dir in "${dirs[@]}"; do
    repo='' rc=0 perm='' why=''
    if [ -d "$dir" ]; then repo=$(so_forgejo_repo "$dir") || rc=$?; fi
    if [ "$rc" = 1 ]; then repo=''   # it lands on GitHub, which the bot's grant does not touch
    elif [ -z "$repo" ]; then
      slug=$(jq -r --arg d "$dir" '(.paths[$d] // "") as $n | (.trackers[$n] // {}) | select(type == "object" and (.github // "") == "") | .forgejo // empty' "$(project_map_file)" 2>/dev/null)
      [ -z "$slug" ] || repo=$(so_map_forgejo "$slug") || repo=''
    fi
    if [ -z "$repo" ]; then :
    elif [ -n "$down" ]; then why="$repo: skipped, $down"
    else
      rc=0; so_forgejo_auth "$repo" 2>/dev/null || rc=$?
      if [ "$rc" != 0 ]; then
        why="$repo: ${SO_FORGEJO_ERR:-no forge token}"; [ "$rc" = 2 ] || down=$why
      elif out=$(so_forgejo_get "$repo" "collaborators/$DISPATCH_FORGE_BOT/permission" --max-time "$DISPATCH_GRANT_READ_S" 2>/dev/null); then
        perm=$(jq -r '.permission // empty' <<<"$out" 2>/dev/null) || perm=''
        [ -n "$perm" ] || why="$repo: no permission in the forge's answer"
      elif jq -e '.message' <<<"$out" >/dev/null 2>&1; then why="$repo: the forge refused the read: $(jq -r .message <<<"$out" | tr '|\n' '  ')"
      else why="$repo: the forge did not answer in ${DISPATCH_GRANT_READ_S}s"; down=$why
      fi
    fi
    printf '%s|%s|%s\n' "$dir" "${perm:+$repo $perm}" "$why"
  done
}

# bot_grants_keep <pid> <file> -- waits for probe_hosts' bot_grants run <pid>, keeps its <file> as DISPATCH_GRANT_CACHE
# (this machine's, read by bot_read_item until the next read and by a hand start here) and logs the repos whose grant
# it could not read, once a read: those hold no item.
bot_grants_keep() {
  local unread
  [ -n "$1" ] || return 0
  wait "$1" || :
  unread=$(cut -d'|' -f3 "$2" | sed '/^$/d' | paste -sd ';' | sed 's/;/; /g')
  [ -z "$unread" ] || logline "probe: the forge bot's grant is unread on: $unread (no worker is kept from those repos this pass)"
  mkdir -p "$(dirname "$DISPATCH_GRANT_CACHE")" && cp "$2" "$DISPATCH_GRANT_CACHE.$$" && mv -f "$DISPATCH_GRANT_CACHE.$$" "$DISPATCH_GRANT_CACHE"
}

# bot_read_item <item json> -> "<repo> <permission>" and rc 0 when the item's repo grants the forge bot less than write
# (read or none): a fleet worker's push and merge there are refused (ar-8450 on hp-victus in asset-library, 2026-12-09,
# ar-8912), so only the tools lease holder, whose forge token is the human's, starts it. It reads the last probe's
# grants (DISPATCH_GRANT_CACHE), where a checkout that probe did not read holds nothing; with no probe ever kept on this
# machine it reads its one repo live.
bot_read_item() {
  local dir g
  dir=$(project_repo_path "$(jq -r .project <<<"$1")"); [ -n "$dir" ] || return 1
  if [ -f "$DISPATCH_GRANT_CACHE" ]; then
    g=$(awk -F'|' -v d="$dir" '$1 == d { print $2; exit }' "$DISPATCH_GRANT_CACHE")
  else g=$(bot_grants "$dir" | cut -d'|' -f2)
  fi
  case ${g##* } in none|read) echo "$g" ;; *) return 1 ;; esac
}

# dispatch_lease_item <item json> -- rc 0 for an item tagged needs:lease: its proof reads the fleet lease holder's live
# dispatch state (fleet-dispatch headroom --live and stats, claude-acct room --json), which answers only there: a worker
# holds no onward ssh key to the holder, so holder_hop ends in a refused ssh login (verify-ar-8419, ar-8906).
dispatch_lease_item() { [[ " $(jq -r '.tags // ""' <<<"$1") " == *" needs:lease "* ]]; }

# lease_item <item json> -- rc 0 for an item only one lease's holder starts (lease_host): it reads the fleet lease
# holder's dispatch state (dispatch_lease_item), needs the cluster login (cluster_login_item) or lands on a repo whose
# grant refuses the forge bot (bot_read_item), the last two on the tools lease holder (fleet_tools_host).
lease_item() { dispatch_lease_item "$1" || cluster_login_item "$1" || bot_read_item "$1" >/dev/null; }

# lease_host <item json> -> the holder of the lease a lease_item needs (fleet_lease_host): the fleet lease for a
# needs:lease item, the tools lease otherwise; nothing for this machine, rc 1 when no holder is known.
lease_host() { if dispatch_lease_item "$1"; then fleet_lease_host fleet; else fleet_tools_host; fi; }

# lease_why <item json> <host, empty for here> -> why that machine cannot start this item, or nothing when it can (it
# is no lease_item, or the machine holds each lease the item needs).
lease_why() {
  local login need tail g
  if dispatch_lease_item "$1"; then
    need="its proof reads the fleet lease holder's live dispatch state (needs:lease)" tail='which only %s, the fleet lease holder, answers locally'
    login=$(fleet_lease_host fleet) || { echo "$need, and no machine is known to hold the fleet lease (fleet-lease status)"; return 0; }
    # shellcheck disable=SC2059 # tail is the format above
    [ "${2:-}" = "$login" ] || { printf "%s, $tail\n" "$need" "${login:-this machine}"; return 0; }
  fi
  if cluster_login_item "$1"; then need='it needs the cluster login (needs:cluster)' tail='which only %s, the tools lease holder, has'
  elif g=$(bot_read_item "$1"); then need="it lands on ${g% *}, where the forge bot $DISPATCH_FORGE_BOT has $([ "${g##* }" = read ] && echo 'read access only' || echo 'no access')" tail='so only %s, the tools lease holder, may push there'
  else return 0
  fi
  login=$(fleet_tools_host) || { echo "$need, and no machine is known to hold the tools lease (fleet-lease status --lease tools)"; return 0; }
  [ "${2:-}" != "$login" ] || return 0
  # shellcheck disable=SC2059 # tail is one of the two formats above
  printf "%s, $tail\n" "$need" "${login:-this machine}"
}

# workflow_scope_item <item json> -- rc 0 for an item tagged needs:workflow-scope: its work may change .github/workflows, so
# its session pushes to that PR's branch (a merge-up of the base, a fix), which GitHub refuses from a token with no
# `workflow` scope (hp-victus took ar-8370's lander, PR 5194, and tr-606 hit the same, ask P0WIla, ar-8572).
# promote stamps it on a row whose words or brief name .github/workflows; own_parked_pr and adopt-prs on a requeue
# whose PR changes a workflow (stamp_workflow_scope).
workflow_scope_item() { [[ " $(jq -r '.tags // ""' <<<"$1") " == *" needs:workflow-scope "* ]]; }

# workflow_scope_why <item json> <host, empty for here> -> why that machine cannot start this item, or nothing
# when it can (it is no workflow_scope_item, or its gh token holds the scope: here workflow_scope_held, a worker
# `ghwf` in its kit).
workflow_scope_why() {
  local kit
  workflow_scope_item "$1" || return 0
  if [ -z "${2:-}" ]; then workflow_scope_held && return 0
  else
    if [ -n "${HOST_KIT[$2]+set}" ]; then kit=${HOST_KIT[$2]}; else kit=$(fleet_host_run "$2" fleet-dispatch kit 2>/dev/null) || kit=''; fi
    host_has "$kit" ghwf && return 0
  fi
  echo "its work may change .github/workflows (needs:workflow-scope), which only a host whose gh token holds the workflow scope can push to, and ${2:-this machine} has none"
}

# load_gateway_down -- GATEWAY_DOWN, read once a pass (cmd_run clears GATEWAY_READ): "<infra words>,
# and <gateway_why>" when the cluster is red or unreadable and the LiteLLM gateway does not answer
# ready, else nothing. A start that spends the gateway waits on it (floor_gate, route).
load_gateway_down() {
  local infra
  [ "${GATEWAY_READ:-0}" = 1 ] && return 0
  GATEWAY_READ=1 GATEWAY_DOWN=''
  infra=$(cluster_words); [ -n "$infra" ] || return 0
  GATEWAY_DOWN=$(gateway_why); [ -z "$GATEWAY_DOWN" ] || GATEWAY_DOWN="$infra, and $GATEWAY_DOWN"
}

# gate -> why this pass must not start anything, or nothing when it may. Anything it cannot read
# refuses: a start nobody can justify costs more than waiting for the next pass. Findings are not
# here: one is about a pool or a repo, so pick_item asks them per item.
# A nightly red is deliberately not here: nightlies stay red while sessions merge normally, so it
# would stop everything, and the shepherd's NIGHTLY row handles it.
# Every gate is read and every closed one named, joined by "; ": naming the first only hid a load
# hold behind an account hold for a whole day. A hold stops the reading: nothing else matters then.
# TRAINEE_GATE=1 (trainee_floor_why) reads neither the Claude accounts nor this machine's load: a
# trainee start spends its own free source, which route checks, and pick_item judges the load of the
# host it places on. The dispatcher's own load and an unreadable Claude usage shut it on 11-18 while
# every trainee run went to razer-laptop at load 4 (ar-3507).
gate() {
  local load github rc out hold why=()
  # The dispatch stage's hold (stage_held) names who set it and why ("by <who>: <reason>"), which the Stopped line shows.
  if hold=$(stage_held dispatch); then
    hold=$(sed -nE '1s/^held: [^ ]+ since [^ ]+ //p' <<<"$hold"); echo "held (agent-hold dispatch)${hold:+ $hold}"; return
  fi
  # A restore walk is reopening sessions: like a hold, nothing else matters until it ends. session-snapshot
  # up releases its dispatch hold once it hands the walk over (restore_defer), so this keeps its order.
  ! restore_walking || { echo "a restore walk is reopening sessions (fleet-restore.service; systemctl --user stop fleet-restore.service ends it)"; return; }
  if [ "${TRAINEE_GATE:-0}" = 0 ]; then
    # The verdict's own words say which account is short and why (ACCT_WHY); keep them.
    acct_room; rc=$?
    case $rc in
      0) ;;
      # No account room is not a stop while another source a harness spends has room (start_item
      # routes there); unreadable usage always is.
      1) other_room || why+=("$ACCT_WHY, and no other source has room") ;;
      *) why+=("account usage unreadable ($ACCT_WHY)") ;;
    esac
    local mach
    mach=$(machine_here_why)
    [ -z "$mach" ] || why+=("$mach")
  fi
  # The cluster is no gate here: a red or unreadable cluster (`fleet-shepherd infra`) holds only cluster work (cluster_item, in pick_item)
  # and starts that spend the gateway (load_gateway_down, in route and floor_gate).
  github=$(shared_read github fleet-assess --github 2>/dev/null)
  case "$github" in
    '' | *unreadable*) why+=("github budget unreadable") ;;
    *LOW*) why+=("$github") ;;
  esac
  [ "${#why[@]}" -eq 0 ] && return
  out=$(printf '%s; ' "${why[@]}"); echo "${out%; }"
}

# gate_id <gate's why> -> the gate id (DISPATCH_GATES) of its first reason, which an item it holds waits on: the words
# gate itself writes, so the two change together.
gate_id() {
  case "${1%%; *}" in
    'held (agent-hold dispatch)'*) echo hold ;;
    'a restore walk '*) echo restore ;;
    *', and no other source has room') echo room ;;
    'account usage unreadable'*) echo usage ;;
    github*) echo github ;;
    *) echo machine ;;
  esac
}

# low_water_floors <requested gap> <cleanup gap> [project gaps] -> the classes a run pass over the low water still
# reads the board for, space-separated: `requested` and `cleanup` while their class is under its classes.json
# min_live (class_gap), `project:<name>` for each project of a project class under its min_live
# (project_gaps' lines), and `gated` on every pass, for committed rows (an agent row whose #at/, #after/
# or other gates all cleared), which wait on no depth: on 2026-11-19, with 38 items runnable, ar-2894
# sat 10h past its #at/ and seven #after/ rows past the rows they waited on.
low_water_floors() {
  local only=''
  if [ "$1" -gt 0 ]; then
    only=requested
    say "requested is $1 under its min_live, topping requested rows up from the board"
  fi
  if [ -n "${DISPATCH_CLEANUP_PROJECTS// }" ] && [ "$2" -gt 0 ]; then
    only="${only:+$only }cleanup"
    say "cleanup is $2 under its min_live, topping cleanup up from the board"
  fi
  local gap ps p
  while read -r gap ps; do
    [ -n "$ps" ] || continue
    say "$ps is $gap under its min_live, topping $ps rows up from the board"
    for p in $ps; do only="${only:+$only }project:$p"; done
  done <<<"${3:-}"
  only="${only:+$only }gated"
  printf %s "$only"
}

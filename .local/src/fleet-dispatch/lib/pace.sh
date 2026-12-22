# shellcheck shell=bash
# fleet-dispatch lib/pace.sh: How many may start and whose: the pace target, live run units, load and machine gates and the reserved floors (trainee, ask, human, short).
# Function definitions only; the entry point sources it (docs/architecture.md "Fleet code").

# state_since -> the oldest generated_epoch a state document a pass reads may carry (`agent-core state stale-secs`).
state_since() { echo "$(($(date +%s) - $("$HERE/agent-core" state stale-secs)))"; }

# live_held <dispatch|other> -> "<project>/<area> <weight>[ <host>]" for each running queue item whose session is
# alive and that holds units or load (fleet src/dispatch/live.rs, which says which).
live_held() {
  local sess server host line
  while IFS=$'\x1f' read -r sess server host line; do
    session_live "$sess" "$server" "$host" && printf '%s\n' "$line"
  done < <(item_sessions | dispatch_store live-items --runner "$1" --parked "$PARKED_DIR" --profiles "$(run_types_ok && echo ok)" \
    --run-types "$DISPATCH_RUN_TYPES" --harnesses "$HARNESSES" --file "$FLEET_STATE_FILE" --since "$(state_since)")
  return 0
}

# live_runs -> the runs this runner started itself: what its run units are held by.
live_runs() { live_held dispatch; }

# weight_units <weight> -> the run units an item of that weight holds.
weight_units() { [ "$1" = heavy ] && echo 2 || echo 1; }

# units_on <host> < live_runs -> the run units those sessions hold on that fleet worker, or on this
# machine when <host> is empty.
units_on() { dispatch_store units-on --host "$1"; }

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

# live_counts -> the counts of the fleet state document ({live, needs, working, dispatch, stalled}; fleet
# src/live_sessions.rs), or nothing when it is missing, unreadable or older than state_since: pace_target's read, and
# stalled_full's.
live_counts() {
  dispatch_store live-counts --file "$FLEET_STATE_FILE" --since "$(state_since)" 2>/dev/null
}

# pace_target -- sets TARGET, the live Claude sessions the fleet fills to now, TOTAL_LIVE, NEEDS_LIVE, WORKING_LIVE,
# TARGET_BY and NEEDS_NOTE (fleet src/dispatch/gate.rs, which says how), from the account rows the caller already read
# (acct_rows) and the fleet state document (live_counts). A profile file that fails its check reads every run as
# unwatched: no live run to count, so TOTAL_LIVE is empty and no pace (cmd_run holds).
pace_target() {
  IFS=$'\x1f' read -r TARGET TOTAL_LIVE NEEDS_LIVE WORKING_LIVE TARGET_BY NEEDS_NOTE < <(
    dispatch_store pace-target --live "$(live_counts)" --profiles "$(run_types_ok && echo ok)" <<<"$(acct_rows)")
}

# held_return -- a canary queue item its pinned source holds goes back to its lane (canary_return) once it has
# queued DISPATCH_STARVED_MIN or longer. No board item goes back to its row: a gate holds starts, never
# the queue. Run after the pass.
held_return() {
  canary_return "$(date -u -d "-$DISPATCH_STARVED_MIN min" +%Y-%m-%dT%H:%M:%SZ)"
  return 0
}

# held_mark -- each queued item runnable leaves out (runnable_held) gets a skipped event naming its gate: files (another item holds a file it names, or an
# earlier queued one naming it goes first) or live (a run of its own is live). item_skip writes one an item a gate, so an item held pass after pass writes one.
# Run after the pass. A failed runnable_held read names nothing and says so on stderr; its jq -c output has no blank line, so an empty read ends the loop.
# Why: those items never reached a pick, so nothing named them: validate-ar-9120-19fe819e sat queued 3h behind the lock rule on 2026-12-15 with no line saying why (ar-9880).
held_mark() {
  local it by project held
  held=$(runnable_held) || { echo "held_mark: runnable_held failed, so no held item is named this pass" >&2; return 0; }
  while IFS= read -r it && [ -n "$it" ]; do
    # A client's project hidden here gets pick's hidden event, by slug: its headline and area stay off the chain log.
    project=$(jq -r '.project // ""' <<<"$it")
    [ -z "$project" ] || project=$(project_lookup "$project") || project=$(jq -r '.project' <<<"$it")
    if [ -n "$project" ] && ! project_visible "$project"; then item_skip "$it" hidden "$(jq -r .slug <<<"$it")"; continue; fi
    by=$(jq -r '.held.by // ""' <<<"$it")
    case $(jq -r '.held.gate // ""' <<<"$it") in
      files) item_skip "$it" files "$(item_headline "$it") (lock $(jq -r '.held.lock // ""' <<<"$it") is held by $by)" ;;
      live) item_skip "$it" live "$(item_headline "$it") (session $by is still live)" ;;
    esac
  done <<<"$held"
  return 0
}

# outside_mark -- records on each queued item what holds it from outside dispatch's own wait (fleet
# src/dispatch/marks.rs), and says what it could not write.
outside_mark() {
  local line
  while IFS= read -r line; do say "$line"; done < <(dispatch_store outside-mark --projects "$DISPATCH_CLUSTER_PROJECTS" --cluster "$(cluster_words)")
  return 0
}

# active_items -> the active queue items, one JSON object a line; rc the read's. Every read of them in fleet-dispatch
# goes through it. A step that moves no item may keep its one read in a local ACTIVE_SNAP, unset again when that read
# failed; otherwise one command keeps one read in SCRATCH until an item write (fleet src/dispatch/snap.rs).
active_items() {
  if [ -n "${ACTIVE_SNAP+x}" ]; then [ -z "$ACTIVE_SNAP" ] || printf '%s\n' "$ACTIVE_SNAP"; return 0; fi
  dispatch_store active-items --scratch "${SCRATCH:-}"
}

# kick_cache <name> -- the path of a file a kick keeps its reads in (cmd_kick clears them), empty outside a kick or with no
# scratch: a read that runs in a subshell passes its answer to the kick's later rounds and serves by it (ar-10364).
kick_cache() { [ "${KICK:-}" != 1 ] || [ -z "${SCRATCH:-}" ] || echo "$SCRATCH/kick-$1"; }
# room_sessions <active items> -> "<host>|<server>|<session> <rc>" for each worker session the items name, rc
# session_live's answer (fleet src/dispatch/snap.rs). pass_room keeps them in SESSION_SNAP for every count of one room.
room_sessions() { dispatch_store room-sessions --me "${FLEET_HOST:-}" --keep "$(kick_cache live)" <<<"$1"; }

# short_floor_open -- SHORT_PASS says the start is a short item (`store short-item`; start_item sets it per item,
# short_floor_start for its pass): an account refused for its weekly pace alone takes it, as on the run
# floor (acct_room). The reserve, the 5h window, committed burn, load, fleet-assess, agent-hold and
# the github budget still hold it (ar-4890: unity at 1 of its min_live 6 while the pace held every start).
short_floor_open() { [ "${SHORT_PASS:-0}" = 1 ]; }

# human_urgent <item json lines> -> the human's own work among them, which their standing rule keeps clear of the
# weekly pace (fleet src/dispatch/marks.rs): urgent, a fresh ask, or an approved plan's first phase. PLANS_STARTED
# names the plans the human floor already started a phase of this pass.
human_urgent() {
  dispatch_store human-urgent --fresh-h "$DISPATCH_ASK_FRESH_H" --now "$(date +%s)" --started "${PLANS_STARTED:-}" <<<"$1"
}

# sync_sprint_tags -- keep each queued board item's `sprint` tag in step with the board's open sprints (fleet
# src/dispatch/marks.rs). A board that does not read changes nothing.
sync_sprint_tags() {
  local b line
  [ "$DRY" = 0 ] || return 0
  b=$(promote_feed) || return 0
  while IFS= read -r line; do say "$line"; unset NEXT_QUEUED; done < <(dispatch_store sprint-tags <<<"$b")
  return 0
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
  local floor='' out rc=0 unread
  ACCT_DIR='' ACCT_WHY='' ACCT_PAST_PACE=0
  ACCT_ROWS=$(acct_rows)
  if human_floor_open; then floor=human; elif short_floor_open; then floor=class; fi
  out=$(dispatch_store acct-pick --floor "$floor" <<<"$ACCT_ROWS") || rc=$?
  case $rc in
    0) ACCT_PAST_PACE=${out%% *} ACCT_DIR=${out#* }; return 0 ;;
    2) ACCT_ROWS='' ACCT_WHY="claude-acct room --json gave no answer"; return 2 ;;
  esac
  # With a floor open and an account past its pace, the why says why the floor did not lift it.
  IFS=$'\x1f' read -r unread ACCT_WHY <<<"$out"
  [ "$unread" = true ] && return 2
  return 1
}

# live_hand -> as live_runs, the live items a run slot does not hold: any `by` but dispatch (a hand start, a resume, a
# --running record with no origin). They add load, which the gate reads, but no run slot.
live_hand() { live_held other; }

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

# short_floor_start <item json lines> <room> <why> -- start the short items among them (`store short-item`) past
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

# record_read -> `notes log --days 2 --json`, the chain record, with notes' rc: nonzero when it cannot be read, so a
# reader fails closed. One command keeps one read in SCRATCH while the record file is unchanged (fleet src/dispatch/snap.rs).
record_read() { dispatch_store chain-record --scratch "${SCRATCH:-}" --ingest "$NOTES_INGEST"; }

# load_read <op> <cores> -- one of the load ops (fleet src/dispatch/load.rs, which says what each answers) over this
# shell's settings, so a caller's (a test's) value is the one read, with the chain record on stdin when the op counts
# recent starts (record_read; one it cannot read is `unread`, which the op fails closed on).
load_read() {
  local log='' record=ok
  [ "$1" = pace-load ] || [ "$DISPATCH_START_LOAD" = 0 ] || log=$(record_read) || record=unread
  # --fresh: the starts no event records yet, a dry run's would-starts and `pend`.
  local pend=${START_PENDING:-0}   # mechanism: the picks of a start_items round not yet launched, a count
  pend=$(( pend + ${LAUNCHING_N:-0} ))   # mechanism: a kick serve's launches still running (kick_serve), a count
  dispatch_store "$1" --cores "$2" --record "$record" --max "$MAX_LOAD" --start-load "$DISPATCH_START_LOAD" \
    --settle-min "$WAKE_SETTLE_MIN" --loadavg "$DISPATCH_LOADAVG" --proc-stat "$DISPATCH_PROC_STAT" \
    --cpus "$DISPATCH_CPUS_ALLOWED" --samples "$DISPATCH_CPU_SAMPLES" \
    --fresh "$(( $([ "${DRY:-0}" != 1 ] || echo "${STARTED:-0}") + pend ))" <<<"$log"
}
pending_load() { load_read pending-load "${1:-$(pace_cores)}"; }   # [<cores>] -> "<starts> <load>" not yet on the reading
pace_load() { load_read pace-load "$1"; }   # <cores> -> "<load> <load1> <busy>", the load this machine's pace judges
# held_on <cmd> <op> [args] -- run a store read a start is held on, and say a hold when it fails: new bash over an old
# binary exits 64 with no output (the store path skips the build check), which every caller would read as open.
held_on() { "$@" || echo "held: store $2 failed, so this gate cannot be read"; }
load_why() { held_on load_read load-why "$(pace_cores)"; }   # why the load holds a start, or nothing
machine_why() { held_on load_read machine-why "$(pace_cores)"; }   # fleet-assess's hold and load_why's: gate reads it whole, pick_item per start

# pace_cores -> the cores the load pace judges, nproc over the CPUs this process may run on; the OMP_* limits a build
# exports would shrink it below the set the CPU busy sums.
pace_cores() { env -u OMP_NUM_THREADS -u OMP_THREAD_LIMIT nproc 2>/dev/null || echo 1; }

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

# floor_gate -- FLOOR_WHY, why a floor of gateway harnesses (trainees, canaries) is shut: gate's
# answer, else the gateway when the cluster is red or unreadable (load_gateway_down). The gateway is the
# floor's one cluster dependency: a red k3s domain shut every trainee start on 11-19 while it answered (ar-3699);
# `fleet-shepherd infra` reads the cluster's nodes and components now, not its watches (ar-1608).
floor_gate() {
  FLOOR_WHY=$(gate)
  [ -n "$FLOOR_WHY" ] || { load_gateway_down; FLOOR_WHY=$GATEWAY_DOWN; }
  return 0
}

# cluster_words -> why cluster work waits (`fleet-shepherd infra`): nothing while the k3s cluster reads green.
cluster_words() { fleet-shepherd infra 2>/dev/null; }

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

# The lease each item's start needs (fleet src/dispatch/lease.rs): the fleet lease holder for a needs:lease item, the
# tools lease holder for one that needs the cluster login, ssh-es to a fleet-client-only host (no fleet worker is one:
# hc-2068 got Permission denied on hp-victus, ar-10773) or lands on a repo the forge bot cannot push to (bot_read_item).
# lease_causes <item json> -> the first three that tie it, a line each; rc 1 with none.
lease_causes() {
  dispatch_store lease-causes --projects "$DISPATCH_CLUSTER_PROJECTS" --words "${DISPATCH_CLUSTER_WORDS:-}" \
    --ssh-words "${DISPATCH_FLEET_SSH_WORDS:-}" <<<"$1"
}
lease_item() { lease_causes "$1" >/dev/null || bot_read_item "$1" >/dev/null; }   # <item json>
lease_host() { dispatch_store lease-host <<<"$1"; }   # <item json> -> the holder it needs, nothing for here; rc 1 unknown
# lease_why <item json> <host, empty for here> -> why that machine cannot start the item, or nothing when it can.
lease_why() {
  local grant=''   # the forge is asked only when no lease word already ties the item to the tools holder
  case $(lease_causes "$1") in *"cluster login"*|*"fleet ssh"*) ;; *) grant=$(bot_read_item "$1") ;; esac
  held_on dispatch_store lease-why --host "${2:-}" --projects "$DISPATCH_CLUSTER_PROJECTS" --words "${DISPATCH_CLUSTER_WORDS:-}" \
    --ssh-words "${DISPATCH_FLEET_SSH_WORDS:-}" --bot "$DISPATCH_FORGE_BOT" --grant "$grant" <<<"$1"
}

# workflow_scope_why <item json> <host, empty for here> -> why that machine cannot start this item, or nothing
# when it can (it has no needs:workflow-scope tag, or its gh token holds the scope: here the store op workflow-scope-held (dispatch/worker.rs), a worker
# `ghwf` in its kit).
workflow_scope_why() {
  local kit
  dispatch_store item-tag needs:workflow-scope <<<"$1" || return 0
  if [ -z "${2:-}" ]; then dispatch_store workflow-scope-held && return 0
  else
    if [ -n "${HOST_KIT[$2]+set}" ]; then kit=${HOST_KIT[$2]}; else kit=$(fleet_host_run "$2" fleet-dispatch kit 2>/dev/null) || kit=''; fi
    host_has "$kit" ghwf && return 0
  fi
  echo "its work may change .github/workflows (needs:workflow-scope), which only a host whose gh token holds the workflow scope can push to, and ${2:-this machine} has none"
}

# load_gateway_down -- GATEWAY_DOWN, read once a pass (cmd_run clears GATEWAY_READ): why the gateway cannot serve a
# run while the cluster is red or unreadable, else nothing (fleet src/dispatch/marks.rs). A start that spends the
# gateway waits on it (floor_gate, route).
load_gateway_down() {
  local infra
  [ "${GATEWAY_READ:-0}" = 1 ] && return 0
  GATEWAY_READ=1 GATEWAY_DOWN=''
  infra=$(cluster_words); [ -n "$infra" ] || return 0
  GATEWAY_DOWN=$(held_on dispatch_store gateway-why --harnesses "$HARNESSES"); [ -z "$GATEWAY_DOWN" ] || GATEWAY_DOWN="$infra, and $GATEWAY_DOWN"
  return 0
}

# gate -> why this pass must not start anything, or nothing when it may (fleet src/dispatch/gate.rs: a hold or a
# restore walk alone, else every closed gate, "; "-joined). Findings are not here: one is about a pool or a repo, so
# pick_item asks them per item. A nightly red is deliberately not here: nightlies stay red while sessions merge
# normally, so it would stop everything, and the shepherd's NIGHTLY row handles it.
# TRAINEE_GATE=1 (trainee_floor_why) reads neither the Claude accounts nor this machine's load: a
# trainee start spends its own free source, which route checks, and pick_item judges the load of the
# host it places on. The dispatcher's own load and an unreadable Claude usage shut it on 11-18 while
# every trainee run went to razer-laptop at load 4 (ar-3507).
gate() {
  local held room=0 mach=''
  held=$(held_on dispatch_store hold-why)
  [ -z "$held" ] || { echo "$held"; return; }
  if [ "${TRAINEE_GATE:-0}" = 0 ]; then
    # The verdict's own words say which account is short and why (ACCT_WHY); keep them.
    acct_room; room=$?
    mach=$(machine_here_why)
  fi
  held_on dispatch_store gate-why --room "$room" --acct-why "${ACCT_WHY:-}" --harnesses "$HARNESSES" --machine "$mach" \
    --github "$(shared_read github fleet-assess --github 2>/dev/null)" <<<"${ACCT_ROWS:-}"
}

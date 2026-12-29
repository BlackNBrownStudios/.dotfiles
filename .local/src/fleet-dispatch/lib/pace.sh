# shellcheck shell=bash
# fleet-dispatch lib/pace.sh: How many may start and whose: live run units, load and machine gates and the reserved floors (trainee, ask, human, short).
# Function definitions only; the entry point sources it (docs/architecture.md "Fleet code").

# state_since -> the oldest generated_epoch a state document a pass reads may carry (`agent-core state stale-secs`).
state_since() { echo "$(($(date +%s) - $("$HERE/agent-core" state stale-secs)))"; }

# live_held <dispatch|other> -> "<project>/<area> <weight>[ <host>]" for each running queue item whose session is
# alive and that holds units or load (fleet src/dispatch/live.rs, which says which). The sessions a pass asked already
# (SESSION_SNAP) go along, so a worker's is asked once; outside a pass there are none and each worker row costs one ssh.
live_held() { local LIVE_FLAGS; live_store_flags; item_sessions | with_roster dispatch_store live-held --runner "$1" "${LIVE_FLAGS[@]}"; return 0; }
# live_store_flags -- LIVE_FLAGS, the flags live-held reads besides --runner, with the sessions a pass asked already (SESSION_SNAP).
live_store_flags() {
  local key snap=''
  for key in "${!SESSION_SNAP[@]}"; do snap+="$key ${SESSION_SNAP[$key]}"$'\n'; done
  LIVE_FLAGS=(--parked "$PARKED_DIR" --profiles "$(run_types_ok && echo ok)" --run-types "$DISPATCH_RUN_TYPES" --harnesses "$HARNESSES"
    --file "$FLEET_STATE_FILE" --since "$(state_since)" --snap "$snap")
}

# headroom_store <op> [args] -- a headroom op (fleet src/dispatch/headroom.rs, which says what each answers) over the pass's
# machine table (place_store) and this shell's settings: the load ops', live-held's, the level and the snapshot.
headroom_store() {
  local LIVE_FLAGS; live_store_flags
  place_store "$1" --cores "$(pace_cores)" --all-cpus "$(env -u OMP_NUM_THREADS -u OMP_THREAD_LIMIT nproc --all)" --max "$MAX_LOAD" \
    --settle-min "$WAKE_SETTLE_MIN" --fresh 0 --loadavg "$DISPATCH_LOADAVG" --proc-stat "$DISPATCH_PROC_STAT" --cpus "$DISPATCH_CPUS_ALLOWED" \
    --samples "$DISPATCH_CPU_SAMPLES" "${LIVE_FLAGS[@]}" --level "$LEVEL" --scratch "${SCRATCH:-}" --ingest "$NOTES_INGEST" \
    --headroom "$HEADROOM" --starved-min "$DISPATCH_STARVED_MIN" --cache "$LANE_CACHE" --ttl "$LANE_FALLBACK_TTL" "${@:2}"
}

# live_runs -> the runs this runner started itself: what its run units are held by.
live_runs() { live_held dispatch; }

# weight_units <weight> -> the run units an item of that weight holds.
weight_units() { [ "$1" = heavy ] && echo 2 || echo 1; }

# units_on <host> < live_runs -> the run units those sessions hold on that fleet worker, or on this
# machine when <host> is empty.
units_on() { dispatch_store units-on --host "$1"; }

# holder_room -> this machine's row's room, "<slots> <young> <share %> <sessions> <why>" as HOST_ROOM holds a worker's: the
# light sessions its own memory holds now, less what its own k3s pods book but do not use and, while it holds the fleet
# lease, room for the singletons to double (place.rs own_room).
holder_room() { place_store holder-room; }

# fill_own_row [<holder room>] -- fill this machine's row's room in the table (HOST_ROOM), from holder_room unless the caller
# read it. Its one writer.
fill_own_row() { HOST_ROOM[$FLEET_HOST]=${1:-$(holder_room)}; }

# own_room [<holder room>] -- UNITS_FREE, the run units this machine's own starts may take: what its measured memory holds
# beside the live ones (holder_room, or <holder room> when the caller read it), which its row keeps (HOST_ROOM, HOST_TAKEN
# reset). A floor starts on its own UNITS_FREE, never past its row's memory, which each start here takes from (start_units, host_why).
own_room() {
  fill_own_row "${1:-}"; HOST_TAKEN[$FLEET_HOST]=0
  UNITS_FREE=$(host_free "$FLEET_HOST")
}

# live_counts -> the counts of the fleet state document ({live, needs, working, dispatch, stalled}; fleet
# src/live_sessions.rs), or nothing when it is missing, unreadable or older than state_since: live_total's read, and
# the starved probe's.
live_counts() {
  dispatch_store live-counts --file "$FLEET_STATE_FILE" --since "$(state_since)" 2>/dev/null
}

# live_total -- sets TOTAL_LIVE, the live Claude sessions, NEEDS_LIVE, those waiting on the human, and WORKING_LIVE, from the
# fleet state document (live_counts). TOTAL_LIVE is empty when that is unreadable, or when a profile file fails its check, which
# reads every run as unwatched: the live runs cannot be counted then, so nothing starts (cmd_run).
live_total() {
  local counts=''
  ! run_types_ok || counts=$(live_counts)
  [ -n "$counts" ] || counts='{}'
  IFS=$'\x1f' read -r TOTAL_LIVE NEEDS_LIVE WORKING_LIVE < <(
    jq -r '[.live, .needs, .working] | map(. // "" | tostring) | join("\u001f")' <<<"$counts" 2>/dev/null) || :
}

# held_return -- a canary queue item its pinned source holds goes back to its lane (canary_return) once it has
# queued DISPATCH_STARVED_MIN or longer. No board item goes back to its row: a gate holds starts, never
# the queue. Run after the pass.
held_return() {
  canary_return "$(date -u -d "-$DISPATCH_STARVED_MIN min" +%Y-%m-%dT%H:%M:%SZ)"
  return 0
}

# held_mark -- each queued item runnable leaves out (runnable_held) gets a skipped event naming its gate: files (another item holds a file it names, or an
# earlier queued one naming it goes first), live (a run of its own is live) or merge-queue (its PR is in its merge queue, ar-11443). item_skip writes one an item a gate, so an item held pass after pass writes one.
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
      live | merge-queue) item_skip "$it" "$(jq -r .held.gate <<<"$it")" "$(item_headline "$it") ($(jq -r .held.say <<<"$it"))" ;;
    esac
  done <<<"$held"
  return 0
}

# outside_mark -- records on each queued item what holds it from outside dispatch's own wait (fleet
# src/dispatch/marks.rs), and says what it could not write.
outside_mark() {
  local line
  while IFS= read -r line; do say "$line"; done < <(dispatch_store outside-mark --projects "$DISPATCH_CLUSTER_PROJECTS" --cluster "$(cluster_words)")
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
# floor (acct_room). The reserve, the 5h window, load, fleet-assess and
# agent-hold still hold it (ar-4890: unity at 1 of its min_live 6 while the pace held every start).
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
}

# human_floor_open -- HUMAN_PASS says the start is the human's urgent item or fresh ask (human_floor_start): an account
# refused for its weekly pace alone takes it, as on a floor (acct_room). The reserve, the 5h window,
# load, fleet-assess and agent-hold still hold it.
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
acct_rows() { printf '%s\n' "${ACCT_ROWS:-${PICK_ACCT_ROWS:-$(dispatch_store acct-rows)}}"; }

# shared_read <key> <command...> -> the command's stdout, stderr and rc, read once a round of picks: the first
# call in the round (PICK_SHARE, start_round_pick) runs it and keeps all three under <key>, each later call of the
# round replays them, a failed read too (a route's refusal is its nonzero rc); with no round open, it runs now.
# Its callers read in $(...), which can fill no variable of the round's, so the answer is kept in a file. Only a read no pick of the round changes goes through it:
# nothing launches until the round's picks end (start_round_run). Why: a 13-start queue step spent about 45 s
# reading the same started events, ladder rows and routes once a pick (ar-9334, ar-9444); the started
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
# the reserve and its 5h window still refuse. Sets ACCT_DIR (empty for the main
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
  log=$(record_read) || record=unread
  # --fresh: the starts no event records yet, a dry run's would-starts and `pend`; --lands: this reap's land units (load.rs land_epochs).
  local pend=${START_PENDING:-0}   # mechanism: the picks of a start_items round not yet launched, a count
  pend=$(( pend + ${LAUNCHING_N:-0} ))   # mechanism: a kick serve's launches still running (kick_serve), a count
  dispatch_store "$1" --cores "$2" --record "$record" --max "$MAX_LOAD" \
    --settle-min "$WAKE_SETTLE_MIN" --loadavg "$DISPATCH_LOADAVG" --proc-stat "$DISPATCH_PROC_STAT" \
    --cpus "$DISPATCH_CPUS_ALLOWED" --all-cpus "$(env -u OMP_NUM_THREADS -u OMP_THREAD_LIMIT nproc --all)" --samples "$DISPATCH_CPU_SAMPLES" \
    --fresh "$(( $([ "${DRY:-0}" != 1 ] || echo "${STARTED:-0}") + pend ))" --lands "$(for u in ${LAND_STARTED[@]+"${!LAND_STARTED[@]}"}; do printf '%s=%s ' "$u" "${LAND_STARTED[$u]}"; done)" <<<"$log"
}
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
}

# cluster_words -> why cluster work waits (`fleet-shepherd infra`): nothing while the k3s cluster reads green.
cluster_words() { fleet-shepherd infra 2>/dev/null; }

# The lease each item's start needs (fleet src/dispatch/lease.rs): the fleet lease holder for a needs:lease item, the
# tools lease holder for one that needs the cluster login, ssh-es to a fleet-client-only host (no fleet worker is one:
# hc-2068 got Permission denied on hp-victus, ar-10773) or lands on a repo the forge bot cannot push to (grants.rs).
# lease_causes <item json> -> the causes that tie it, a line each; rc 1 with none.
lease_causes() { route_store lease-causes <<<"$1"; }
lease_item() { lease_causes "$1" >/dev/null; }   # <item json>
# lease_why <item json> <host, empty for here> -> why that machine cannot start the item, or nothing when it can.
lease_why() { held_on route_store lease-why --host "${2:-}" <<<"$1"; }

# workflow_scope_why <item json> <host, empty for here> -> why that machine cannot push the item's workflow change, or
# nothing (route.rs workflow_scope_why). Most items name no such tag, so one is not asked about.
workflow_scope_why() { [[ $1 != *needs:workflow-scope* ]] || PLACE_ITEM=$1 held_on place_store workflow-scope-why --host "${2:-}"; }

# load_gateway_down -- GATEWAY_DOWN, read once a pass (cmd_run clears GATEWAY_READ): why the gateway cannot serve a
# run while the cluster is red or unreadable, else nothing (fleet src/dispatch/marks.rs). A start that spends the
# gateway waits on it (floor_gate, route).
load_gateway_down() {
  local infra
  [ "${GATEWAY_READ:-0}" = 1 ] && return 0
  GATEWAY_READ=1 GATEWAY_DOWN=''
  infra=$(cluster_words); [ -n "$infra" ] || return 0
  GATEWAY_DOWN=$(held_on dispatch_store gateway-why --harnesses "$HARNESSES"); [ -z "$GATEWAY_DOWN" ] || GATEWAY_DOWN="$infra, and $GATEWAY_DOWN"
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
  held_on dispatch_store gate-why --room "$room" --acct-why "${ACCT_WHY:-}" --harnesses "$HARNESSES" --machine "$mach" <<<"${ACCT_ROWS:-}"
}
# Rust or bash: Rust, `src/dispatch/`; the fill (`fill.rs`) and the starved probe (`starved.rs`) already are | carried by: ar-8100 (P26) | system: dispatch

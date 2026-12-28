# shellcheck shell=bash
# fleet-dispatch lib/hosts.sh: Fleet worker probing and placement, and `hosts`' live read; its rules are the fleet crate's (dispatch/place.rs, route.rs, hostrows.rs), one store op each over place_store's table; the verbs a worker answers for the dispatcher (`kit`, mem, harness-ready, harness-prep, lane-sandbox) and `hosts`' read of the last probe are in the fleet crate (dispatch/worker.rs, dispatch/ready.rs, dispatch/hosts.rs).
# Function definitions only; the entry point sources it (docs/architecture.md "Fleet code").

# place_map <name> <associative array> -- one map of the machine table, as place.rs reads it: `<map> NUL <key> NUL <value> NUL` an entry.
place_map() {
  local -n _map=$2
  local k
  for k in "${!_map[@]}"; do printf '%s\0%s\0%s\0' "$1" "$k" "${_map[$k]}"; done
}

# place_store <store op> [args] -- an op over the machine table: the last probe_hosts, the pass's starts since, and the
# caller's own locals: SELF_PACE, UNITS_FREE, the item (PLACE_ITEM) with its harness when read once (HOST_AGENT_IT,
# HOST_AGENT_IS), and host_rows' and unplaced's PLACE_QUEUE, PLACE_OWN and PLACE_FAILS.
place_store() {
  local k agent='' agent_read=''
  fleet_hosts >/dev/null
  if [ -n "${PLACE_ITEM:-}" ] && [ "${HOST_AGENT_IT-}" = "$PLACE_ITEM" ]; then agent_read=1 agent=${HOST_AGENT_IS:-}; fi
  local -A vars=([booked]=$HOST_BOOKED [self_pace]=${SELF_PACE:-} [units_free]=${UNITS_FREE:-} [item]=${PLACE_ITEM:-} [agent]=$agent
    [agent_read]=$agent_read [queue]=${PLACE_QUEUE:-} [own]=${PLACE_OWN:-} [fails]=${PLACE_FAILS:-})
  {
    for k in probe:HOST_PROBE kit:HOST_KIT harn:HOST_HARN harn_why:HOST_HARN_WHY room:HOST_ROOM taken:HOST_TAKEN \
      missing:HOST_MISSING mem:HOST_MEM slot_full:_slot_full var:vars; do place_map "${k%%:*}" "${k#*:}"; done
  } | route_store "$@"
}

# place_routed <store op> [args] -- place_store for an op that routes the item to know which harness a worker must run
# (host_agent): the trainee lane and the gateway are read first.
place_routed() { trainee_load; load_gateway_down; place_store "$@"; }

# host_start_why <worker> <item> <harness> -> why `start --host` cannot open the item there, rc 1, or nothing (place.rs start_why).
host_start_why() { place_store host-start-why "$@"; }

# store_split_why -> why no worker can see what this machine writes to the store now, or nothing (place.rs split_why).
store_split_why() { held_on place_store store-split-why; }

# table_rows -> the inventory row of each machine in the table probe_hosts fills and host_rows prints: every worker, then
# this machine, tagged `holder: true`, while it holds the fleet lease and the roster lists it. Off the lease this machine is another holder's worker.
table_rows() {
  fleet_peer_rows
  if fleet-lease held >/dev/null 2>&1; then fleet_host "$FLEET_HOST" | jq -c '.holder = true'; fi
  return 0
}

# probed_workers -> the workers the last probe_hosts read, one a line: HOST_PROBE without this machine's own row. Every count
# over the workers reads this one; placement reads every row, this machine's too (host_takers).
probed_workers() {
  local h
  for h in "${!HOST_PROBE[@]}"; do [ "$h" = "${FLEET_HOST:-}" ] || printf '%s\n' "$h"; done
}

# probe_hosts [worker] -- fill the HOST_* maps from one probe of each placed worker and, on the lease holder, of this
# machine (table_rows), all at once; with <worker>, only that one, placed or not (hand_host_why: a hand start asks the
# one worker it names). The probe, its fan-out and its parse: fleet src/dispatch/probe.rs.
probe_hosts() {
  local map name value out gpid
  # A kick's later rounds keep each worker's kit and harnesses (`--kept`, probe.rs) and the first round's booked read,
  # which is two Prometheus queries. A worker no full probe reached gets one again.
  [ "${KICK:-0}" = 1 ] || HOST_HARN=() HOST_HARN_WHY=() HOST_KIT=()   # mechanism: KICK is cmd_kick's own mark, never a setting
  HOST_PROBE=() HOST_MISSING=() HOST_TAKEN=() HOST_ROOM=() HOST_MEM=()
  fleet_hosts >/dev/null
  [ "${KICK:-0}" = 1 ] && [ -n "$HOST_BOOKED" ] || HOST_BOOKED=$(dispatch_store booked)   # mechanism: KICK is cmd_kick's own mark, never a setting
  route_store bot-grants & gpid=$!   # the forge bot's grants, read beside the ssh and kept for this machine (DISPATCH_GRANT_CACHE, grants.rs)
  # The trainee lane and gateway state every item's route reads (host_agent), in this shell while the ssh runs: the per-item loops after
  # a probe (pick_item, unplaced) call host_agent in a subshell, so unread here each ran `model-lane trainee`,
  # 2 s an item, and held passes at the 30m RuntimeMaxSec from 2026-12-09 (ar-8959). A one-worker probe (hand_host_why) routes nothing.
  {
    [ -n "${1:-}" ] || { trainee_load; load_gateway_down; } </dev/null
    while IFS= read -r -d '' map && IFS= read -r -d '' name && IFS= read -r -d '' value; do
      printf -v "${map}[$name]" %s "$value"
    done
  } < <(if [ -n "${1:-}" ]; then fleet_peer_rows; else table_rows; fi | with_roster dispatch_store probe-hosts --kept "${!HOST_KIT[*]}" ${1:+--worker "$1"})
  wait "$gpid" || :
  # Each worker's room, and this machine's from its own memory, as a start here reads it, whether the roster lists it or not.
  while IFS= read -r -d '' name && IFS= read -r -d '' out; do HOST_ROOM[$name]=$out
  done < <(if [ -n "${1:-}" ]; then place_store host-rooms; else place_store host-rooms --own 1; fi)
}

# host_free <name> -> the run units free on a probed worker: its room's slots (HOST_ROOM) less what this pass's starts
# there took since (HOST_TAKEN, start_units).
host_free() { local k=${HOST_ROOM[$1]:-0}; echo $(( ${k%% *} - ${HOST_TAKEN[$1]:-0} )); }

# workers_free -> the run units free on every placed worker that takes a session now: the room a pass adds to this
# machine's own (place.rs workers_free). pass_room and headroom both read it.
workers_free() { place_store workers-free || echo 0; }

# host_why <name> [units] -> why the machine takes no session of that many run units (1) now, or nothing (place.rs why).
host_why() { held_on place_store host-why --need "${2:-1}" "$1"; }

# hand_host_why <host> <item json> -> why a hand start of the item on that worker would overfill it, or nothing:
# host_why's own answer (its measured memory room, its pace), from a probe of that one worker
# now, as a pass reads it. A pass's start is placed by host_why already, so only a hand start asks. About 29 hand
# starts OOM-rebooted razer-laptop 2026-12-05, when only a pass checked its room (ar-8162).
hand_host_why() {
  probe_hosts "$1"
  host_why "$1" "$(dispatch_store item-units <<<"$2")"
}

# remote_open -- some fleet worker takes a session now.
remote_open() { place_store remote-open; }

# host_agent <item json> -> the harness a start of the item runs, which a worker must run, or nothing when the item stays
# on this machine by design (route.rs host_agent says which do). A caller that asks it for one item several times
# (pick_item) sets HOST_AGENT_IT to the item and HOST_AGENT_IS to its answer, read once. The account room is
# the caller's (ACCT_RC), else read now, in this subshell.
host_agent() {
  [ "${HOST_AGENT_IT-}" != "$1" ] || { [ -z "${HOST_AGENT_IS:-}" ] || echo "$HOST_AGENT_IS"; return 0; }
  (
    local ACCT_RC=${ACCT_RC-}
    [ -n "${ACCT_RC}" ] || { ACCT_RC=0; acct_room || ACCT_RC=$?; }
    PLACE_ITEM=$1 place_routed host-agent
  )
}

# host_lacks_clone <name> <dir> -- the worker's probe found no checkout at <dir> though the roster lists it
# (fleet_repos, fleet_repos_extra): the play that clones it has not run or failed there, and a start would
# die in the worker's wt ("not a directory"), leaving the item queued for the next pass to try again
# (razer-laptop, unity-core-playground, 2026-11-24, ar-5245). A worker the probe could not reach lacks nothing.
host_lacks_clone() {
  case $'\n'"${HOST_MISSING[$1]:-}"$'\n' in *$'\n'"$2"$'\n'*) return 0 ;; *) return 1 ;; esac
}

# slot_full_mark <host> <dir>, slot_full [<host> <dir>] -- a start this process found no free worktree slot of the repo at
# <dir> on <host> ('' is this machine): wt new exited EX_TEMPFAIL (start_fresh's rc 8, start_item_done). For the rest of the
# pass place_host passes that worker over, pick_holds holds a start here and round_slot_hold the round's picks not yet launched, so a full slot pool costs the launches of the
# launch wave that found it (start_round_run; start_item_done marks it once they report), not a failed round after round until fail_run ends the pass (ar-9531). A pass or kick is one process, so the next one tries again. With no
# arguments slot_full says whether any start found a full pool, so a caller skips its lookups in the usual pass.
# The map is these two functions' own memo, as _liveness_memo is run_liveness's: nothing else reads or writes it.
declare -gA _slot_full=()
slot_full_mark() { _slot_full[${1:-.}]+="$2"$'\n'; }
slot_full() {
  [ "${#_slot_full[@]}" -gt 0 ] || return 1
  [ $# -gt 0 ] || return 0
  case $'\n'"${_slot_full[${1:-.}]:-}" in *$'\n'"$2"$'\n'*) return 0 ;; *) return 1 ;; esac
}

# own_checkout_why <item json> -> why this machine cannot cut the item's worktree, or nothing (route.rs own_checkout_why).
own_checkout_why() { PLACE_ITEM=$1 held_on place_store own-checkout-why; }

# own_runs <harness> -- this machine runs it: its own probed kit and ready harnesses, as any worker's; true when the
# roster does not list it, for it has no probed row then (place.rs own_runs).
own_runs() { place_store own-runs "$1"; }

# host_takers <item json> -> the machines provisioned for the item, one a line, in the inventory's order, this
# machine last when the roster does not list it (route.rs takers); with "may", also an unreachable one (oom_ask).
host_takers() { PLACE_ITEM=$1 place_routed host-takers ${2:+--may "$2"}; }

# place_host <item json> -> the machine host_takers names that takes the item now and has the most free room, one whose
# fleet_first names a class of the item ahead of the rest and a `local` one last; rc 1 with none (route.rs place).
place_host() { PLACE_ITEM=$1 place_routed place-host; }

# route_place <item json> <verdict json, or empty> -- the one step that puts a start on a machine (route.rs route_place):
# the first harness the item may take that a machine runs, cheapest first, on the pick's place (PLACE_HOST, '' for here) or
# moved off it. Sets ROUTE_HARNESS, ROUTE_MODEL (empty for claude, which runs the verdict's model) and ROUTE_HOST ('' for
# here); rc 1 with every refusal in ROUTE_WHY, 2 when claude was the one candidate.
route_place() {
  local r SELF_PACE=''
  [ -z "${PLACE_HOST:-}" ] || SELF_PACE=$(machine_why)   # a move here from a worker is a start here, so this machine's pace holds it
  trainee_load; load_gateway_down   # in this shell, so the pass keeps both reads
  mapfile -d '' -t r < <(PLACE_ITEM=$1 place_store route-place --verdict "$2" --host "${PLACE_HOST:-}")
  [ "${#r[@]}" = 5 ] || r=(1 '' '' '' 'held: store route-place failed, so no harness can be picked')
  ROUTE_HARNESS=${r[1]} ROUTE_MODEL=${r[2]} ROUTE_HOST=${r[3]} ROUTE_WHY=${r[4]}
  return "${r[0]}"
}

# oom_here <item json> -- an earlier run of the item was OOM-killed on this machine (`oom:` lists $FLEET_HOST): place_host
# skips that row, and pick_item says why when no other takes it, for the peer it was killed on can hold the lease (ar-9741).
oom_here() {
  [ -n "${FLEET_HOST:-}" ] && [[ "$1" == *'"oom":"'?* ]] && [[ " $(jq -r '.oom // empty' <<<"$1") " == *" $FLEET_HOST "* ]]
}

# host_sizes -> {"<worker>": <size>} for each worker the last probe read, the sessions it held then plus the ones its room
# took (hostrows.rs sizes), which headroom keeps so a worker's fleet-assess publishes its own from the store's copy.
host_sizes() { place_store host-sizes; }

# host_rows [active queue JSON] [fails] -- one `hosts --json` line per machine in the table (hostrows.rs), from the probe
# this process holds; the lease holder's row takes holder_row's figures, or is the probe's alone when they do not build,
# which is said. With no queue, stuck is null. [fails] is host_fails' object when the caller read it already.
host_rows() {
  local PLACE_QUEUE=${1:-} PLACE_FAILS=${2:-} PLACE_OWN=''
  [ -n "$PLACE_FAILS" ] || PLACE_FAILS=$(host_fails)
  [ -z "$(fleet_host "$FLEET_HOST")" ] || PLACE_OWN=$(holder_row "$PLACE_FAILS") ||
    { PLACE_OWN=''; say "hosts: this machine's headroom row did not build, so its row is the probe's alone"; }
  place_store host-rows
}

# host_fails -> one JSON object, {"<worker>": {"failed": n, "total": n}}, over the last
# HOST_FAIL_DAYS days of done items: the rule is fleet-dispatch's host-fails op (fleet/src/dispatch/hosts.rs).
# {} when agent-queue does not answer, never a failure: the snapshot is then written without it.
host_fails() {
  local q; q=$(agent-queue list --json --state done --since "${HOST_FAIL_DAYS}d" 2>/dev/null) || { echo '{}'; return 0; }
  dispatch_store host-fails --days "$HOST_FAIL_DAYS" --me "$FLEET_HOST" <<<"$q" 2>/dev/null || echo '{}'
}

# holder_row <fails> -> the figures for this machine while it holds the fleet lease, which host_rows lays over its probed row
# and hosts_write stores alone when the roster does not list it: the holder's cap, free slots and note are what a pass
# starts here, not a worker's room (ar-7611), so they are null, never the probe's, when headroom is unread. Nothing on a machine that does not hold the lease.
# The figures and the why are fleet-dispatch's holder-row op (fleet/src/dispatch/hosts.rs), from the pass's headroom and,
# only when that held nothing, machine_why.
holder_row() {
  local hr at='' mw='' open=''
  fleet-lease held >/dev/null 2>&1 || return 0
  hr=$(headroom_last)
  [ "$hr" = null ] || at=$(stat -c %Y "$HEADROOM" 2>/dev/null)
  jq -e '.held // "" | . != ""' <<<"$hr" >/dev/null || { mw=$(machine_why); ! remote_open || open=1; }
  route_store holder-row --name "$FLEET_HOST" --machine "$mw" --open "$open" --read "$at" --boot "$(awk '/^btime/ {print $2}' /proc/stat 2>/dev/null)" \
    --fails "$1" <<<"$hr"
}

# hosts_write -- the table as `hosts --json` reads it, this machine's row under its headroom while it holds the lease (holder_row), one
# JSON array in HOSTS_SNAP, beside the candidates snapshot: hub-core's bar reads each machine's max_live and free
# slots from it (hub_core::bar, its `hosts`), so no view runs ssh. A pass writes it right after its probe (cmd_run)
# and again at its end, from the probe and headroom: a worker neither probed has a null free. A kick that probed
# writes it too, beside a pass as well (cmd_kick), so a worker's reason is as old as the newest probe, each row's
# `probed`, never the last pass that reached its end (ar-7915, ar-8793). With --kick each row's fails is the last
# snapshot's, which only a pass's first write re-reads: a fresh one is a week of done items on every kick.
# Written whole or not at all: rows that do not build leave the last one, whose age the bar names.
hosts_write() {
  local rows fails
  fleet_hosts >/dev/null
  mkdir -p "${HOSTS_SNAP%/*}"
  if [ "${1:-}" = --kick ]; then fails=$(jq -c 'map(select(.name | type == "string") | {key: .name, value: .fails}) | from_entries' "$HOSTS_SNAP" 2>/dev/null)
  else fails=$(host_fails); fi
  jq -e 'type == "object"' <<<"$fails" >/dev/null 2>&1 || fails='{}'
  if rows=$(host_rows '' "$fails") && { [[ "$rows" == *'"holder":true'* ]] || rows+=$'\n'$(holder_row "$fails") || say "hosts snapshot: this machine's headroom row did not build, so it is left out"; } && jq -cs . <<<"$rows" > "$HOSTS_SNAP.$$" 2>/dev/null; then mv -f "$HOSTS_SNAP.$$" "$HOSTS_SNAP"; return 0; fi
  rm -f "$HOSTS_SNAP.$$"; say "hosts snapshot: the rows did not build, the last one is left as it was"; return 1
}

# hosts_probe_write -- the pass's write of the hosts snapshot right after its probe (cmd_run). Written only at the
# pass's end, a pass the unit killed at its RuntimeMaxSec or still in its judge wrote none, and the bar dropped every
# worker's slot for an hour (2026-12-10, ar-8793). Its holder row is the last pass's headroom until the end write. The
# snapshot's mtime goes to $HOSTS_SNAP.pass, which tells the end write whether a kick wrote since.
hosts_probe_write() {
  rm -f "$HOSTS_SNAP.pass"
  hosts_write && stat -c %.9Y "$HOSTS_SNAP" > "$HOSTS_SNAP.pass" 2>/dev/null
}

# hosts_end_write -- the pass's end write of the hosts snapshot (main): this pass's headroom in the holder row and the
# starts' slots taken, on the failure rates its probe write read (hosts_probe_write). Left when a kick beside the pass
# wrote since: its probe is newer, and this one would put the pass's older reasons back (ar-8793). A pass whose probe
# write did not land writes it whole.
hosts_end_write() {
  local at; at=$(cat "$HOSTS_SNAP.pass" 2>/dev/null) || at=; rm -f "$HOSTS_SNAP.pass"
  [ -z "$at" ] || [ "$(stat -c %.9Y "$HOSTS_SNAP" 2>/dev/null)" = "$at" ] || return 0
  hosts_write ${at:+--kick}
}

# cmd_hosts [--json] [--live] -- who holds the fleet lease (fleet-lease status), then the table: each worker in the roster
# and, on the holder, this machine, as a pass would read it now. The binary's `hosts` answers from the newest probe's snapshot (HOSTS_SNAP) while it is younger than
# DISPATCH_KEPT_MIN (dispatch/hosts.rs); a call it cannot answer (--live, a stale snapshot) is this, which probes every machine.
cmd_hosts() {
  local a json='' rows queue
  for a in "$@"; do case $a in --json) json=1 ;; esac; done
  fleet_roster_fetch
  fleet_hosts >/dev/null
  [ -n "$json" ] || fleet-lease status 2>&1
  probe_hosts
  queue=$(active_items)
  rows=$(host_rows "$queue")
  [ -n "$rows" ] || { [ -n "$json" ] || say "no fleet workers in $(fleet_inventory || echo the inventory)"; return 0; }
  if [ -n "$json" ]; then printf '%s\n' "$rows"
  else dispatch_store hosts-text <<<"$rows"; unplaced <<<"$queue"; fi
}

# unplaced -> one line per project and reason for the queued items no worker could take on any pass (route.rs unplaced).
# stdin: the active queue as `agent-queue list --json`. After probe_hosts.
unplaced() {
  local PLACE_QUEUE ACCT_ROWS='' ACCT_DIR='' ACCT_WHY='' ACCT_PAST_PACE=0 ACCT_RC=0
  PLACE_QUEUE=$(cat)
  acct_room || ACCT_RC=$?
  place_routed unplaced
}

# peer_ahead <slug> <host> <state> <item json> -- exit 0 when that fleet worker's own store may hold a newer state of the
# item than <state>, so reap leaves it for a later pass (dispatch/ahead.rs); a lost worker (host_lost), or one off the roster, is not asked, and
# its items go on as before. The wait is reap_stuck's; once over, its mark and its ask go, or settle_item would hold the item on it.
PEER_AHEAD_TITLE='chore(review): the worker store holding this item'
peer_ahead() {
  local why=''
  [ -z "$2" ] || [ "$2" = "${FLEET_HOST:-}" ] || ! fleet_host "$2" >/dev/null || host_lost "$2" ||
    why=$(dispatch_store peer-ahead --host "$2" --state "$3" --secs "$_FH_PANEL_SECS" "$1") || why="$2 could not be asked what its store holds"
  if [ -z "$why" ]; then
    [[ "$(cat "$DIR/stuck/$1" 2>/dev/null)" =~ ^[0-9]+\ ([01])$'\n'"$PEER_AHEAD_TITLE" ]] || return 1
    [ "${BASH_REMATCH[1]}" = 0 ] || ask_drop "$(jq -r '.ask // ""' <<<"$4")" "the wait on $2's store is over"   # 1: the item's ask: is this wait's
    reap_unstuck "$1"; return 1
  fi
  reap_stuck "$1" "$4" "$DISPATCH_ORPHAN_HOURS" "reap: queue item $1 left for a later pass: $why" \
    "$PEER_AHEAD_TITLE, $2, has been ahead of origin or silent for ${DISPATCH_ORPHAN_HOURS}h; fix its sync (store-sync-age there) or close the item" stay
}

# suggest [--json] -- the Candidates list: every open agent-lane row (and every row a worker takes)
# of each project from dev up with a repo, in each DISPATCH_PROFILES profile (the list `run` reads), in rank order. Each
# carries `why`; `auto`, whether a worker in workers.json takes it (widening one is a line there);
# `verdict`, the latest under this policy for this text, or `unjudged`; and `blocked`, every counted reason it would not start (the walk's nobody,
# a gate not yet clear (gate_wait), triage's (the ask that holds a cause it spent: TRIAGE_SPENT_FILE, a row of any key
# of the cause, none once the file is older than TRIAGE_SPENT_STALE_MIN), size, the judge's skip; a row whose gates cleared
# reads neither size nor skip, as picks does not), with `active` on a row no worker takes when its repo moved
# in the last day. Display only: it never judges, claims or queues (`store suggest`, suggest.rs).
cmd_suggest() {
  load_gates; load_pool_idle
  (walk_env; export TRIAGE_SPENT_FILE TRIAGE_SPENT_STALE_MIN TRIAGE_ROUTES; printf '%s\x1d\x1d%s' "${GATES_OUT:-}" "${POOL_IDLE:-}" | dispatch_store suggest -- "$@")
}

# candidates_write -- `suggest --write`: the `suggest --json` lines in CANDIDATES, in place of the last
# whole snapshot, for the hub's Candidates fold (hub-core Snapshot::Candidates). A failed read, or an
# empty one while notes does not answer, leaves the last one
# standing, and the fold's `as of` shows its age. An empty read with notes up is an empty list.
candidates_write() { cmd_suggest --write "$CANDIDATES"; }

# candidates_end_write -- the pass's tail write of the candidates snapshot (main). cmd_run wrote it right after its probe,
# ahead of its asks, starts and judge: written only at the tail, a pass the unit killed at its RuntimeMaxSec or stalled in
# a judge call wrote none, and the bar hid the candidates rows past SNAPSHOT_STALE_SECS (2026-12-10, ar-8872). The tail
# reads the boards again (26 s on 170 rows, 2026-12-10) only when the early write did not land (no snapshot, or one older
# than this pass: SECONDS is its age) or the judge wrote verdicts since (the verdicts file is newer). A start leaves the
# snapshot as it is, as promote took its row out (feed.rs); what the post-pass steps change shows from the next pass.
candidates_end_write() {
  local now; now=$(date +%s)
  [ ! -e "$CANDIDATES" ] || [ "$VERDICTS" -nt "$CANDIDATES" ] || (( now - $(stat -c %Y "$CANDIDATES") > SECONDS )) || return 0
  candidates_write
}

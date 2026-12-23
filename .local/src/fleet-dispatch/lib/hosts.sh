# shellcheck shell=bash
# fleet-dispatch lib/hosts.sh: Fleet worker probing and placement, and `hosts`' live read; its rules are the fleet crate's (dispatch/place.rs, route.rs, hostrows.rs), one store op each over place_store's table; the verbs a worker answers for the dispatcher (`kit`, mem, harness-ready, harness-prep, lane-sandbox) and `hosts`' read of the last probe are in the fleet crate (dispatch/worker.rs, dispatch/ready.rs, dispatch/hosts.rs).
# Function definitions only; the entry point sources it (docs/architecture.md "Fleet code").

# place_env -- export what a placement or refusal op of the fleet crate reads (dispatch/place.rs, mem.rs, refuse.rs,
# route.rs, lease.rs, grants.rs, hostrows.rs, trainee_gate.rs). Only ever in a subshell (env_store): these stay plain variables here.
place_env() {
  export FLEET_HOST FLEET_HOSTS_GROUP FLEET_HOSTS_JSON FLEET_SSH_WEDGED_DIR FLEET_SSH_DEADLINE FLEET_CRIT_TCTL MAX_LOAD WAKE_SETTLE_MIN \
    DISPATCH_SANDBOX_PROFILE DISPATCH_START_LOAD DISPATCH_HOST_MEM_MIN_PCT DISPATCH_SLICE_BURST_MIB DISPATCH_REAP_GRACE ALERTS_WATCH TRIAGE_WATCH_STATE \
    DISPATCH_KINDS DISPATCH_TRAINEE_REPOS DISPATCH_CLEANUP_PROJECTS DISPATCH_CLEANUP_NOT DISPATCH_PROJECT_MAP PROJECT_MAP_FILE \
    DISPATCH_CLUSTER_PROJECTS DISPATCH_CLUSTER_WORDS DISPATCH_FLEET_SSH_WORDS DISPATCH_FORGE_BOT DISPATCH_GRANT_CACHE DISPATCH_GRANT_READ_S \
    TRAINEE_CONF TRAINEE_PASS TRAINEE_HARNESS ACCT_ROWS ACCT_DIR ACCT_RC CLAUDE_FULL GATEWAY_READ GATEWAY_DOWN PICK_SHARE SCRATCH MATRIX CODEX_SESSIONS \
    LANE_CACHE LANE_FALLBACK_TTL DISPATCH_HARNESSES="$HARNESSES" DISPATCH_LANE_RUNS="$LANE_RUNS"
}

# env_store <store op> [args] -- dispatch_store under place_env.
env_store() { (place_env; dispatch_store "$@"); }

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
  } | env_store "$@"
}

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

# probe_hosts [worker] -- one ssh to each placed worker and, on the lease holder, the same probe run here (table_rows), all
# at once; with <worker>, only that one, placed or not (hand_host_why: a hand start asks the one worker it names). In turn, a kick's first probe waited out each
# worker's in a row (13 s with two workers, 2026-12-07, ar-8066).
probe_hosts() {
  local name place listed bad repos out h ready why answers mode d gpid i=0
  local -a p_name=() p_mode=() p_listed=() p_bad=() p_pid=()
  # A kick's later rounds keep each worker's kit and harnesses from its first full probe, which are about 3 s of ssh
  # a worker (kit, harness-ready), and re-read only its load, memory and repos (mode kept): a kick runs up to
  # KICK_ROUNDS probes within a minute or two (ar-7539). A worker no full probe reached gets one again.
  [ "${KICK:-0}" = 1 ] || HOST_HARN=() HOST_HARN_WHY=() HOST_KIT=()   # mechanism: KICK is cmd_kick's own mark, never a setting
  HOST_PROBE=() HOST_MISSING=() HOST_TAKEN=() HOST_ROOM=() HOST_MEM=()
  fleet_hosts >/dev/null
  # A kick's later rounds keep the first round's read too: it is two Prometheus queries.
  [ "${KICK:-0}" = 1 ] && [ -n "$HOST_BOOKED" ] || HOST_BOOKED=$(dispatch_store booked)   # mechanism: KICK is cmd_kick's own mark, never a setting
  d=$(scratch_mktemp -d) || d=''
  env_store bot-grants & gpid=$!   # the forge bot's grants, read beside the ssh and kept for this machine (DISPATCH_GRANT_CACHE, grants.rs)
  while IFS='|' read -r name place listed bad repos; do
    [ -z "${1:-}" ] || [ "$name" = "$1" ] || continue
    [ "$place" = true ] || [ -n "${1:-}" ] || continue
    mode=_; [ -z "${HOST_KIT[$name]+x}" ] || mode=kept listed=''
    p_name[i]=$name p_mode[i]=$mode p_listed[i]=$listed p_bad[i]=$bad
    # No temp dir: no probe can be kept, so every worker reads unreachable, as an ssh that failed.
    if [ -n "$d" ]; then
      # shellcheck disable=SC2016,SC2086 # the worker's shell expands these, not this one; listed splits into names
      { fleet_host_run "$name" env FLEET_PROBE_REPOS="$repos" sh -c 'st=$(bash -c ". $HOME/.local/lib/agent-store.sh && store_root" 2>/dev/null); cut -d" " -f1 /proc/loadavg; nproc; command -v wt >/dev/null && test -n "$st" && test -f "$st/.sync/peer" && echo 1 || echo 0; awk '\''/^MemTotal:/ {t = $2} /^MemAvailable:/ {a = $2} END {print t ? int(a * 100 / t) : -1}'\'' /proc/meminfo; test -n "$st" && test -e "$st/.sync/conflict" && echo 1 || echo 0; test -e "$HOME/.notes/.git" && echo 1 || echo 0; bash -c ". $HOME/.local/lib/cpu-temp.sh && read_tctl" 2>/dev/null || echo -; awk '\''/^btime/ {print $2}'\'' /proc/stat 2>/dev/null || echo -; date +%s; echo mem; fleet-dispatch mem 2>/dev/null || :; echo kit; [ "$0" = kept ] || fleet-dispatch kit 2>/dev/null || :; echo missing; for d in $FLEET_PROBE_REPOS; do test -e "$d/.git" || echo "$d"; done; [ $# -eq 0 ] || { echo harnesses; fleet-dispatch harness-ready "$@" 2>/dev/null || :; }' "$mode" $listed 2>/dev/null >"$d/$i"; } &
      p_pid[i]=$!
    fi
    i=$((i + 1))
  # fleet_place is about taking a holder's items, so the holder's own row is probed whatever it says.
  # '|', not a tab: IFS collapses a run of tabs, so an empty listed would shift bad into it.
  done < <(if [ -n "${1:-}" ]; then fleet_peer_rows; else table_rows; fi | jq -r '(.harnesses // [] | map(tostring)) as $h | [.name, (.place == true or .holder == true), ($h | map(select(test("^[a-z0-9][a-z0-9-]*$"))) | join(" ")), ($h | map(select(test("^[a-z0-9][a-z0-9-]*$") | not) | gsub("[|\n]"; "?")) | join(", ")), (.repos // [] | map(tostring | select(test("^/[^ |]+$"))) | join(" "))] | map(tostring) | join("|")')
  # The trainee lane every item's route reads (host_agent), in this shell while the ssh runs: the per-item loops after
  # a probe (pick_item, room_fits, unplaced) call host_agent in a subshell, so unread here each ran `model-lane trainee`,
  # 2 s an item, and held passes at the 30m RuntimeMaxSec from 2026-12-09 (ar-8959). A one-worker probe (hand_host_why) routes nothing.
  [ -n "${1:-}" ] || trainee_load
  for i in "${!p_name[@]}"; do
    name=${p_name[i]} mode=${p_mode[i]} listed=${p_listed[i]} bad=${p_bad[i]}
    if [ -n "${p_pid[i]:-}" ] && wait "${p_pid[i]}" && out=$(cat "$d/$i"); then
      HOST_PROBE[$name]=$(sed '/^mem$/,$d' <<<"$out" | tr '\n' ' ')
      HOST_MEM[$name]=$(sed '1,/^mem$/d; /^kit$/,$d' <<<"$out" | grep -E '^(mem|s) ')
      HOST_MISSING[$name]=$(sed '1,/^missing$/d; /^harnesses$/,$d' <<<"$out")
      [ "$mode" = _ ] || continue
      HOST_KIT[$name]=$(sed '1,/^kit$/d; /^missing$/,$d' <<<"$out" | tr '\n' ' ')
      ready='' why=${bad:+"$bad: not a harness name ([a-z0-9-]), so its probe never asks"} answers=$'\n'"$(sed '1,/^harnesses$/d' <<<"$out")"$'\n'
      for h in $listed; do
        case $answers in
          *$'\n'"$h"$'\n'*) ready+="${ready:+ }$h" ;;
          *$'\n'"$h: "*) why+="${why:+; }$(grep -m1 "^$h: " <<<"$answers")" ;;
          *) why+="${why:+; }$h: no answer from its fleet-dispatch harness-ready (an older fleet-dispatch there)" ;;
        esac
      done
      HOST_HARN[$name]=$ready HOST_HARN_WHY[$name]=$why
    else
      HOST_PROBE[$name]=unreachable
    fi
  done
  [ -z "$d" ] || rm -rf "$d"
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
# (pick_item, room_fits) sets HOST_AGENT_IT to the item and HOST_AGENT_IS to its answer, read once. The account room is
# the caller's (ACCT_RC), else read now, in this subshell.
host_agent() {
  [ "${HOST_AGENT_IT-}" != "$1" ] || { [ -z "${HOST_AGENT_IS:-}" ] || echo "$HOST_AGENT_IS"; return 0; }
  (
    local ACCT_RC=${ACCT_RC-}
    [ -n "${ACCT_RC}" ] || { ACCT_RC=0; acct_room || ACCT_RC=$?; }
    trainee_load
    PLACE_ITEM=$1 place_store host-agent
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

# host_takers <item json> [first] -> the machines provisioned for the item, one a line, in the inventory's order, this
# machine last when the roster does not list it; with "first", only those whose fleet_first names a class of it (route.rs takers).
host_takers() { trainee_load; PLACE_ITEM=$1 place_store host-takers ${2:+--first 1}; }

# place_host <item json> [first] -> the machine host_takers names that takes the item now and has the most free room, a
# `local` one last; rc 1 with none (route.rs place).
place_host() { trainee_load; PLACE_ITEM=$1 place_store place-host ${2:+--first 1}; }

# route_place <item json> <verdict json, or empty> -- the one step that puts a start on a machine (route.rs route_place):
# the first harness the item may take that a machine runs, cheapest first, on the pick's place (PLACE_HOST, '' for here) or
# moved off it. Sets ROUTE_HARNESS, ROUTE_MODEL (empty for claude, which runs the verdict's model) and ROUTE_HOST ('' for
# here); rc 1 with every refusal in ROUTE_WHY, 2 when claude was the one candidate. A gateway read it made is the pass's (load_gateway_down).
route_place() {
  local r SELF_PACE=''
  [ -z "${PLACE_HOST:-}" ] || SELF_PACE=$(machine_why)   # a move here from a worker is a start here, so this machine's pace holds it
  trainee_load
  mapfile -d '' -t r < <(PLACE_ITEM=$1 place_store route-place --verdict "$2" --host "${PLACE_HOST:-}")
  [ "${#r[@]}" = 7 ] || r=(1 '' '' '' 'held: store route-place failed, so no harness can be picked' "${GATEWAY_READ:-0}" "${GATEWAY_DOWN:-}")   # mechanism: 0 is "not read this pass", never a setting
  ROUTE_HARNESS=${r[1]} ROUTE_MODEL=${r[2]} ROUTE_HOST=${r[3]} ROUTE_WHY=${r[4]} GATEWAY_READ=${r[5]} GATEWAY_DOWN=${r[6]}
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
  env_store holder-row --name "$FLEET_HOST" --machine "$mw" --open "$open" --read "$at" --boot "$(awk '/^btime/ {print $2}' /proc/stat 2>/dev/null)" \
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
  trainee_load
  place_store unplaced
}

# host_btime <host> -> the boot time (btime in /proc/stat, an epoch) that fleet worker gave host_lost's probe this
# reap; nothing, rc 1, for no host, or one that did not answer or gave none (macOS has no /proc). Ask host_lost first.
host_btime() { [[ -n ${1:-} && ${REAP_HOST[$1]:-} =~ ^0\ ([0-9]+)$ ]] && echo "${BASH_REMATCH[1]}"; }

# host_live_mark <slug> <host> -- a reap read the item's run live on its worker (booted_since reads the mark's
# mtime); only a worker that gave its boot time is marked, as only its boot is compared.
host_live_mark() { [ -z "$(host_btime "$2")" ] || { mkdir -p "$DIR/host-live" && : > "$DIR/host-live/$1"; }; }

# host_session_live <slug> <tmux session> <server> [host] -- session_live, and a live read on a worker that gave its
# boot time marks the run (host_live_mark). The worker is asked first (host_lost): session_live reads one that does
# not answer as live, and a mark stamped as a rebooted worker comes up would postdate the boot and hide it.
host_session_live() {
  local rc=0
  [ -z "${4:-}" ] || host_lost "$4" || :
  session_live "$2" "$3" "${4:-}" || rc=$?
  [ "$rc" != 0 ] || host_live_mark "$1" "${4:-}"
  return "$rc"
}

# booted_since <host> <slug> <started> -- exit 0 when that fleet worker booted after the item's run started and no
# reap has read the run live since (host_live_mark): the run died with the machine, and a worker that answers again
# after a reboot reads its sessions as gone, as runs that ended would. A worker that gave no boot time, or a start
# that is empty or does not parse, is no witness. The mark keeps a run a restore reopened after the boot (its started: is the
# old one) from reading as lost when it ends. hp-victus froze and was power-cycled on 2026-12-10, and reap closed
# about 11 of its items failed stopped (ar-8935).
booted_since() {
  local b s
  [ -n "$3" ] && b=$(host_btime "$1") && s=$(date -d "$3" +%s 2>/dev/null) && [ "$s" -lt "$b" ] || return 1
  [ "$(stat -c %Y "$DIR/host-live/$2" 2>/dev/null || echo 0)" -lt "$b" ]
}

# oom_killed <host> <slug> <started> -- exit 0 when an OOM kill ended the item's agent scope on that machine since
# the run started: systemd-oomd ("systemd-oomd killed N process(es) in this unit.") or the kernel ("Failed with result
# 'oom-kill'") killed the session for the host's memory, and the run did nothing wrong. An oomd kill of a tmux pane
# scope logs only the first line, so either line is a witness (ar-9137 on razer-laptop, 2026-12-12; ar-9368).
# claude-acct names the scope agent-<project>-<item>-<pid>.scope, each part systemd-escaped
# (fleet acct/launch.rs unit_part: ar-8589 is ar\x2d8589), so the glob finds the item's scopes on the worker. A
# worker that does not answer, or a start that does not parse, is no witness. Reap reads it only for a gone item.
# hp-victus's oomd killed ar-8589's whole scope at 06:31Z on 2026-12-11 under memory pressure on its 9G slice, and
# reap closed it failed stopped (ar-9026).
# The journal is read whole into a variable, not piped into grep -q: the oomd line comes before the scope's last lines,
# so grep -q exits early and pipefail reads the writer's SIGPIPE as no match.
oom_killed() {
  local s u j
  [ -n "$1" ] && [ -n "$3" ] && s=$(date -d "$3" +%s 2>/dev/null) && u=$(systemd-escape -- "$2" 2>/dev/null) || return 1
  j=$(fleet_host_run "$1" journalctl --user -u "agent-*-$u-*.scope" --since "@$s" -q -o cat --no-pager 2>/dev/null)
  grep -qE "Failed with result .oom-kill.|systemd-oomd killed [1-9][0-9]* process" <<<"$j"
}

# host_down <host> <slug> <started> -- exit 0 when the item's run went with its fleet worker: lost (host_lost),
# rebooted since the run started (booted_since), or its scope OOM-killed (oom_killed). An item with no host has no worker to
# lose: reap_once asks oom_killed alone about this machine for one (ar-11264).
host_down() { [ -n "$1" ] && { host_lost "$1" || booted_since "$1" "$2" "$3" || oom_killed "$1" "$2" "$3"; }; }

# lost_why <host> <slug> <started> -> how settle_item says a run host_down took went, tab-separated: the reap event's
# cause, the console's words and the note's. In host_down's order, so the last case needs no second journal read.
lost_why() {
  [ -n "$1" ] || return 0
  if host_lost "$1"; then
    printf '%s\t%s\t%s\n' "host $1 lost" "its host $1 is lost" "lost with its host $1, unanswered for ${DISPATCH_HOST_DEAD}s"
  elif booted_since "$1" "$2" "$3"; then
    printf '%s\t%s\t%s\n' "host $1 lost to a reboot" "its host $1 is lost to a reboot" \
      "lost with its host $1, which booted at $(date -ud "@$(host_btime "$1")" +%FT%TZ) after the run started"
  else
    printf '%s\t%s\t%s\n' "oom-killed on $1" "oom-killed on $1" "oom-killed on $1: an OOM kill ended its agent scope"
  fi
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

# peer_lost <host> -- exit 0 when a second lease home (fleet-lease homes, this machine and <host> skipped) answers
# that it cannot reach that fleet worker either (its own fleet-host-run there exits 255): only then does host_lost
# read the worker as lost. The first home that answers decides. One that reaches the worker means the fault is this
# machine's own link to it, so its live items stay: ctl-hel1 holding the lease could not resolve the workstation's
# house-only .lan name, and its reap would have re-queued every live workstation item to run twice (2026-12-17,
# ar-10186). A home whose own miss is a fault on its side (fleet_ssh_why rc 0: it does not resolve the worker's house-only
# name either, as a second cloud home would not) or whose roster lacks the worker is no witness. With no witness,
# nothing is re-queued: an item held running until one answers costs less than a live one run twice.
peer_lost() {
  local p out
  for p in $(fleet-lease homes 2>/dev/null); do
    [ "$p" != "$FLEET_HOST" ] && [ "$p" != "$1" ] || continue
    # shellcheck disable=SC2016 # $1 is the peer's shell's; its ssh's stderr comes back for fleet_ssh_why
    out=$(fleet_host_run "$p" bash -c 'fleet-host-run "$1" true 2>&1 >/dev/null; echo "reach $?"' peer-reach "$1" 2>/dev/null) || :
    case ${out##*$'\n'} in
      'reach 255')
        if fleet_ssh_why "$1" "$out" >/dev/null || [[ $out == *"is not in "* ]]; then continue; fi
        logline "reap: fleet worker $1 does not answer $p either"; return 0 ;;
      'reach 12'[67]) ;;   # no fleet-host-run there: no witness
      'reach '[0-9]*)
        logline "reap: fleet worker $1 has not answered here for ${DISPATCH_HOST_DEAD}s but answers $p, so this machine's link to it is the fault (fleet-node ready names it): its items stay"
        return 1 ;;
    esac
  done
  logline "reap: fleet worker $1 has not answered for ${DISPATCH_HOST_DEAD}s, and no other lease home answered to confirm it is down: its items stay"
  return 1
}

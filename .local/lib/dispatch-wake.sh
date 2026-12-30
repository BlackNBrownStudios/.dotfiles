# shellcheck shell=bash
# dispatch-wake.sh - the one wake signal for fleet-dispatch (plan dispatch-event-wake, phase 2).
#
#   . dispatch-wake.sh; dispatch_wake <why>
#   dispatch-wake.sh wake|holder <why> run as a program (bash <path> ...): dispatch_wake or dispatch_wake_holder, for
#                                      a caller that is no shell (agent-queue, fleet src/queue/itemevent.rs; agent-ask, fleet-sessions)
#   dispatch-wake.sh release-holder    dispatch_release_holder, for agent-hold's release (fleet src/hold/release.rs)
#   dispatch-wake.sh worker <worker> <ns> <why>   dispatch_wake_worker, for the minute record (fleet src/dispatch/record.rs)
#   dispatch_wake_green <why>         dispatch_wake plus the .green marker a kick's reap clears (store green-reap, greenreap.rs)
#   dispatch_wake_note <dir> <mtime>   a kick round's note of the .wake it reads (cmd_kick)
#   dispatch_rewake                    the kick unit's ExecStopPost: start it again for a wake it did not read
#   dispatch_wake_unread <dir> [id]    rc 0 when .wake moved after the last noted read ([id]'s)
#   dispatch_events_mark, dispatch_events_rewake   the events unit's start mark and ExecStopPost: start it again for an event it did not read
#   dispatch_kick_start <dir> <why>    start the kick unit now, without a .wake write (dispatch_rewake, beside_reopen)
#   dispatch_wake_mtime <dir>          the .wake mtime a read notes and compares (stat %y)
#   dispatch_wake_holder <why>         a close on a worker wakes the lease holder's kick now (agent-queue item_event)
#   dispatch_wake_worker <worker> <ns> <why>   on the holder: wake for a worker's event once (worker_wake, the above)
#   dispatch_release_wake <why>        a lifted hold: wake a kick, and a promote of the ready board rows
#   dispatch_release_holder            a hold lifted off the lease holder: the holder pulls the release, which wakes it
#   dispatch_worker_dir                where the holder keeps each worker's record cursor and woke mark
#
# Rewrites ~/.agent/dispatch/.wake, which fleet-dispatch-kick.path watches: each write starts one
# `fleet-dispatch kick` (agentctl@fleet-dispatch-kick.service), the fast start-only path. systemd drops a
# write that lands while a kick runs, so the kick runs another round while .wake moved, and when it stops
# dispatch_rewake starts it again for a write it never read. The kick names the words written here,
# `<epoch> <why>`, on each outcome line it logs (cmd_kick, kick_wake). A writer is anything that frees a slot
# or adds something to start: agent-queue (an add, an item closed, a start or pull it asks for: fleet src/queue/events.rs), agent-hold (a release), agentctl (the stop of a run a job item started: its runner is free for the next job),
# agent-ask (an answer that releases held items), store-sync (a pull that changed queue/ or lifted a hold on the lease holder),
# a worker's close (dispatch_wake_holder, at once over ssh; the holder's minute fleet-dispatch record wakes for
# one that did not reach it, and for a worker's add: worker_wake), a fleet-sessions
# write of the state document (its live count dropped: a session that just finished is live in it until a
# write drops it), schedules-sync's PR sync (a PR merged or closed, or a red head: a session parked on it
# resumes, unpark_pr_waits; a green head: the kick starts the reap that lands it, store green-reap). The 15-minute `fleet-dispatch run` stays the resync for a start the gates held.
#
# Never fails and never waits: a wake that is not written is read by the next timed pass.
# shellcheck source=agent-store.sh
declare -F store_dir >/dev/null || . "$(dirname "$(readlink -f "${BASH_SOURCE[0]}")")/agent-store.sh"
# _dispatch_dir -> the dispatch store dir, made if missing; rc 1 when it cannot be.
_dispatch_dir() { local d; d="${FLEET_DISPATCH_DIR:-$(store_dir dispatch --write 2>/dev/null)}" && { [ -d "$d" ] || mkdir -p "$d" 2>/dev/null; } && printf '%s' "$d"; }
dispatch_wake() {
  local d
  d=$(_dispatch_dir) || return 0
  printf '%(%s)T %s\n' -1 "$*" > "$d/.wake" 2>/dev/null || true
}

# dispatch_wake_green <why> -- dispatch_wake for a PR whose head turned green (schedules-sync pr_events), after it
# leaves the marker .green, which the kick clears once it started the reap that lands it (store green-reap, greenreap.rs): .wake holds only
# the newest wake, cut to 160 characters, so a later write or a long event list loses the green one.
dispatch_wake_green() {
  local d
  d=$(_dispatch_dir) || return 0
  : > "$d/.green" 2>/dev/null || true
  dispatch_wake "$1"
}

# dispatch_release_wake <why> -- a lifted hold starts back what it held: the kick starts queued items, and a touch
# of the board flag starts `fleet-dispatch fill --wake` (fleet-promote.path), since a kick reads no board row.
dispatch_release_wake() {
  local f="${DISPATCH_PROMOTE_WAKE:-${XDG_STATE_HOME:-$HOME/.local/state}/notes/board.changed}"
  dispatch_wake "$1"
  { mkdir -p "${f%/*}" && touch "$f"; } 2>/dev/null || true
}

# dispatch_wake_note <dir> <mtime> -- each kick round (cmd_kick), and a pass shutting its window for its starts
# (beside_shut), notes in <dir>/.wake-read the .wake mtime (stat %y) its queue read serves, with its unit run's
# INVOCATION_ID.
dispatch_wake_note() { printf '%s %s\n' "${INVOCATION_ID:--}" "$2" > "$1/.wake-read" 2>/dev/null || true; }

# dispatch_wake_unread <dir> [id] -- rc 0 when <dir>/.wake moved after the read .wake-read notes, and with [id],
# only when that note is the run [id]'s. No note is no unread wake.
dispatch_wake_unread() {
  local id seen
  read -r id seen 2>/dev/null < "$1/.wake-read" || return 1   # 2> first: bash reports a failed < before a later 2> applies
  [ -z "${2:-}" ] || [ "$id" = "$2" ] || return 1
  [ "$(dispatch_wake_mtime "$1")" != "$seen" ]
}

dispatch_wake_mtime() { stat -c %y "$1/.wake" 2>/dev/null; }

# dispatch_rewake -- the kick unit's ExecStopPost (agentctl@fleet-dispatch-kick.service.d/rewake.conf): start
# the unit again when .wake moved after this run's last read. fleet-dispatch-kick.path drops a write that lands
# while the unit is active and does not look again when it stops (PathChanged= is an edge; probed on systemd
# 262), so a wake after the kick's last check (a pass waiting on the lock, its rounds used up)
# waited for the next writer or the timed pass: 7 closes on 2026-12-06 (ar-7894). A start queued while the
# unit stops runs once it is inactive. Only the run that wrote .wake-read rewakes, so a run that never read
# a wake (an ExecCondition skip, a crash, a stand-down) cannot start itself in a loop; a pass in its start
# phase starts the kick for a stand-down's wake (beside_reopen).
dispatch_rewake() {
  local d
  [ -n "${INVOCATION_ID:-}" ] || return 0
  d="${FLEET_DISPATCH_DIR:-$(store_dir dispatch 2>/dev/null)}" || return 0
  dispatch_wake_unread "$d" "$INVOCATION_ID" || return 0
  dispatch_kick_start "$d" "the kick stopped before it read the wake"
}

# dispatch_events_mark / dispatch_events_rewake -- the events unit's ExecStartPre and ExecStopPost
# (agentctl@fleet-dispatch-events.service.d/rewake.conf). fleet-dispatch-events.path drops a write to the queue's
# events dir that lands while the unit runs; `serve-events` reads again until it finds none, so only one written
# after its last read, as it exits or while the stop hooks run, is left. The rewake starts the unit again for
# one: on a run that exited 0, for an event file newer than the mark this run left as it started. A skipped
# start (ExecCondition: not the lease holder, a hold) exits non-zero and leaves no mark, and an event the run
# could not take is older than the next run's mark, so neither starts the unit in a loop (ar-11126).
dispatch_events_dir() { local q; q="${AGENT_QUEUE_DIR:-$(store_dir queue 2>/dev/null)}" || return 1; printf '%s/events' "$q"; }
dispatch_events_mark() { local s="${AGENTCTL_INBOX:-}"; [ -n "$s" ] && mkdir -p "$s" 2>/dev/null && : > "$s/.events-run" 2>/dev/null || true; }
dispatch_events_rewake() {
  # The mark is read once and removed, so a start ExecCondition skipped (no ExecStartPre, stale EXIT_*) finds none.
  local d f m="${AGENTCTL_INBOX:-}/.events-run" hit=
  if [ "${EXIT_CODE:-}" = exited ] && [ "${EXIT_STATUS:-}" = 0 ] && [ -e "$m" ] && d=$(dispatch_events_dir); then
    for f in "$d"/*; do
      [ -f "$f" ] && [ "$f" -nt "$m" ] && { hit=$f; break; }
    done
  fi
  rm -f "$m" 2>/dev/null
  [ -n "$hit" ] || return 0
  printf 'dispatch_events_rewake: %s was written after the last read; starting the events unit\n' "${hit##*/}" >&2
  agentctl start fleet-dispatch-events --no-block >/dev/null 2>&1 || true
}

# dispatch_kick_start <dir> <why> -- start the kick unit with --no-block, naming <why> and the .wake words on
# stderr. It writes no .wake, so the words stay the writer's and the kick's lines still join its close.
dispatch_kick_start() {
  local w=''
  IFS= read -r w 2>/dev/null < "$1/.wake" || true
  printf 'dispatch_kick_start: %s (%s); starting a kick\n' "$2" "${w:0:160}" >&2
  agentctl start fleet-dispatch-kick --no-block >/dev/null 2>&1 || true
}

# dispatch_worker_dir -> the lease holder's dir of each worker's record cursor (worker_records) and woke mark
# (dispatch_wake_worker).
dispatch_worker_dir() { printf '%s' "${WORKER_RECORD_DIR:-${XDG_STATE_HOME:-$HOME/.local/state}/fleet/worker-record}"; }

# dispatch_wake_worker <worker> <epoch ns> <why> -- on the lease holder, wake a kick for <worker>'s close or add
# at <epoch ns> (the worker's clock) unless one at or after it was woken for already: <worker>.woke in
# dispatch_worker_dir keeps the newest. The worker's own call at its close (dispatch_wake_holder) marks it at
# once, so the minute record import (worker_wake), which sees the close again, wakes only for one that call
# did not bring here. A mark covers the worker's earlier events too, an add among them: the holder's kick
# finds an add only once its store pulls it, and that pull wakes on its own (store-sync's wake_on_pull).
dispatch_wake_worker() {
  local d seen
  [[ "$1" =~ ^[A-Za-z0-9._-]+$ && "$2" =~ ^[0-9]+$ ]] || return 0
  d=$(dispatch_worker_dir)
  seen=$(cat "$d/$1.woke" 2>/dev/null); [[ "$seen" =~ ^[0-9]+$ ]] || seen=0
  [ "$2" -gt "$seen" ] || return 0
  mkdir -p "$d" 2>/dev/null && printf '%s\n' "$2" > "$d/$1.woke" 2>/dev/null
  dispatch_wake "$3"
}

# dispatch_wake_holder <why> -- a close on a machine another holds the fleet lease from wakes the holder's kick
# now: dispatch_wake_worker there, over fleet-host-run, marked with this machine's clock after the close's
# record line. Without it the close reached the holder only through its minute record import (worker_wake),
# 31 to 111 s late for 22 of 441 closes on 2026-12-06 (ar-8320); this machine's own .wake starts no kick (the
# kick unit's ExecCondition). The call is a transient user unit, so the caller's locks (the queue lock is
# held through item_event) and its pipes are not held for the ssh; a holder that refuses this machine's key
# fails the unit, said in its journal, and the import still wakes for the close.
dispatch_wake_holder() {
  local h me at
  me=$(_dispatch_me); h=$(_dispatch_other_holder) || return 0
  at=$(date +%s%N 2>/dev/null); [[ "$at" =~ ^[0-9]+$ ]] || return 0
  # shellcheck disable=SC2016 # the holder's shell expands these
  _dispatch_unit 60 "$(_dispatch_bin)/fleet-host-run" "$h" bash -c '. "$HOME/.local/lib/dispatch-wake.sh" && dispatch_wake_worker "$@"' \
    dispatch-wake "$me" "$at" "$me: $*"
}

# dispatch_release_holder -- a hold lifted on a machine another holds the fleet lease from: push the release, then
# have the holder pull it, whose wake_on_pull (store-sync) wakes its dispatch. The pull comes first because a kick
# that still reads the hold starts nothing. Without it an unpause on the workstation (2026-12-28 08:46) reached the
# holder on that store's next sync, and nothing woke dispatch for it: the first session started 3 minutes later.
dispatch_release_holder() {
  local h
  h=$(_dispatch_other_holder) || return 0
  # shellcheck disable=SC2016 # the unit's shell expands these
  _dispatch_unit 900 bash -c '. "$1" && dispatch_release_push "$2" "$3"' \
    dispatch-release "$(readlink -f "${BASH_SOURCE[0]}")" "$h" "$(store_root)"
}

# dispatch_release_push <holder> <store> -- dispatch_release_holder's unit: push the store, and once origin's holds/
# match it, have <holder> pull. rc 1, said in the unit's journal, when either did not happen.
# A full sync, never `--now`: one that finds another waiting on the lock leaves its write to that one and exits 0 at
# once, and a release starts one of its own (agent-hold's exit sync). The compare is the verdict, since a sync also
# exits 0 on a SKIP. On the holder `fresh`, not `--now`, which with nothing to commit exits before it fetches; it gives
# up on a running sync after 30 s, so it is asked up to 3 times. The unit's limit covers both syncs' lock waits (300 s).
dispatch_release_push() {
  local h=$1 store=$2 try
  for try in 1 2; do
    store-sync --store agent --no-backup
    git -C "$store" diff --quiet '@{u}' -- holds && break
    [ "$try" = 1 ] || { echo "dispatch-release: origin does not hold this store's holds/; $h was not asked to pull" >&2; return 1; }
  done
  fleet-host-run "$h" bash -c 'for _ in 1 2 3; do store-sync --store agent fresh && exit 0; done; exit 1' ||
    { echo "dispatch-release: $h did not pull the release; its next sync does" >&2; return 1; }
}

# _dispatch_me -> the roster's name for this machine, by fleet-hosts.sh's own rule.
_dispatch_me() { printf '%s' "${FLEET_HOST:-${HOSTNAME%%.*}}"; }

# _dispatch_other_holder -> the machine that holds the fleet lease; rc 1 when it is this one or none is known.
_dispatch_other_holder() {
  local rc h
  fleet-lease held >/dev/null 2>&1; rc=$?
  [ "$rc" = 1 ] || return 1   # 0: this machine's .wake is the holder's; 2: no holder known
  h=$(fleet-lease holder 2>/dev/null) && [ -n "$h" ] && [ "$h" != "$(_dispatch_me)" ] || return 1
  printf '%s' "$h"
}

_dispatch_bin() { printf '%s' "$(dirname "$(readlink -f "${BASH_SOURCE[0]}")")/../bin"; }

# _dispatch_unit <max secs> <command...> -- run it as a transient user unit, so the caller waits on no ssh and lends
# it no lock. Bounded: a user bus that does not answer would hold the caller's queue lock.
_dispatch_unit() {
  timeout 5 systemd-run --user --quiet --collect --no-block -p RuntimeMaxSec="$1" "${@:2}" </dev/null >/dev/null 2>&1 || true
}

# Run as a program, not sourced.
if [ "${BASH_SOURCE[0]:-}" = "$0" ]; then
  case "${1:-}" in
    wake) dispatch_wake "${*:2}" ;;
    holder) dispatch_wake_holder "${*:2}" ;;
    release-holder) dispatch_release_holder ;;
    worker) dispatch_wake_worker "${2:-}" "${3:-}" "${*:4}" ;;
    *) echo "usage: dispatch-wake.sh wake|holder <why> | release-holder | worker <worker> <ns> <why>" >&2; exit 2 ;;
  esac
fi
# Rust or bash: Bash: glue, a sourced helper over outside programs, paths or conf text, with no store logic | carried by: stays | system: dispatch

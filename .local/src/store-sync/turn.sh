# shellcheck shell=bash
# store-sync's locks, sourced by .local/bin/store-sync at start: the sync lock and whose turn it is,
# and the notes write locks a merge holds. sync_lock uses SYNC_DIR, LOCK_WAIT_S and log, and runs inside
# cmd_sync, whose mode and paths it may widen and whose paced it reads; write_lock uses WRITE_LOCKS and LOCK_WAIT_S.

# sync_lock: hold the sync lock on fd 9 for the rest of the run, or exit 0 when this sync leaves its
# write to another.
#
# Writes arrive faster than a --now sync runs, so --now syncs coalesce: at most one waits on the lock,
# and a write that finds one waiting leaves its paths to it. The waiter lets go of now-wait only once
# it holds the lock, before it commits, so a writer that finds now-wait held knows that commit is still
# ahead and carries its write. Without it 500+ waiters queued and most SKIPped at 300s (ar-3191).
#
# A background one (--paced) first waits out the host's pace, `rs pace`: 10 says a sync already waiting there
# carries this write, and any other answer, a missing build included, lets this sync go on. It comes before
# now-wait, so the waiter has not committed yet when a write leaves itself to it. Without it these syncs ran back
# to back, over 18,000 commits a day on two hosts (ar-13273).
#
# flock has no turn order, so a bulk pass waiting beside a stream of --now syncs can lose every
# release: on 2026-12-08 every 15-minute pass SKIPped behind 80 s --now syncs and the bulk paths sat
# uncommitted for an hour (ar-8782). A bulk pass that finds the lock busy leaves a request, and the
# next --now sync through the lock takes it and commits every path; an all-paths commit clears it.
sync_lock() {
  mkdir -p "$SYNC_DIR"
  if [ "$mode" = now ]; then
    [ "$paced" = 0 ] || { rs pace; [ $? != 10 ] || exit 0; }
    exec 8>"$SYNC_DIR/now-wait"
    flock -n 8 || exit 0
  fi
  exec 9>"$SYNC_DIR/lock"
  if ! flock -n 9; then
    local next="the next sync pushes this write"
    [ "$mode" = bulk ] && { : > "$SYNC_DIR/bulk-want"; next="the first sync through it carries this pass's paths"; }
    flock -w "$LOCK_WAIT_S" 9 || { log "SKIP: another sync held the lock past ${LOCK_WAIT_S}s; $next"; exit 0; }
  fi
  [ "$mode" = now ] && exec 8>&-
  [ "$mode" = now ] && [ -e "$SYNC_DIR/bulk-want" ] \
    && { log "BULK: a bulk pass asked for a turn (.sync/bulk-want); this --now sync commits every path"; mode=bulk paths=(.); }
  return 0
}

# bulk_done: an all-paths commit landed, so a waiting bulk pass's request is answered. Called only
# after the commit, so a sync that exits before it leaves the request for the next one.
bulk_done() { [ "$mode" = bulk ] && rm -f "$SYNC_DIR/bulk-want"; return 0; }

# write_lock: hold every notes-cli write lock that guards a vault file (WRITE_LOCKS, on fds 20 and up) while
# sync_one commits and merges the notes store. A merge rewrites the outbox, the sheets, the backlog and
# the other files those writers read and rename, and a write between git's up-to-date check and its own
# write of the file was lost: on hp-victus 2026-12-18 a line `notes ptask add` put in the outbox at
# 12:35:59 is in no commit (ar-10532). A writer now waits out the merge and lands after it, or before
# the commit that carries it. notes-cli nests some of these locks (ptask then outbox, phone then
# backlog), so this takes them all or none: every lock without waiting, and on a busy one it lets the
# others go and waits on that one alone, so it never holds a lock a writer waits on while it waits on
# that writer. Bounded by LOCK_WAIT_S, as the sync lock is: 1 when a writer held one past it.
WRITE_LOCK_FD=20 # mechanism: the first of the fds write_lock holds, past any the script opens; g closes 20 to 27
write_lock() {
  local i busy left end=$((SECONDS + LOCK_WAIT_S))
  [ "${#WRITE_LOCKS[@]}" -gt 0 ] || return 0
  [ "${#WRITE_LOCKS[@]}" -le 8 ] || { log "ERROR: write_lock holds 8 locks at most, and WRITE_LOCKS names ${#WRITE_LOCKS[@]}"; return 1; }
  for i in "${!WRITE_LOCKS[@]}"; do
    mkdir -p "$(dirname "${WRITE_LOCKS[$i]}")" && eval "exec $((WRITE_LOCK_FD + i))>>\"\${WRITE_LOCKS[$i]}\"" || { write_unlock; return 1; }
  done
  while :; do
    busy=''
    for i in "${!WRITE_LOCKS[@]}"; do flock -n $((WRITE_LOCK_FD + i)) || { busy=$i; break; }; done
    [ -n "$busy" ] || return 0
    for i in "${!WRITE_LOCKS[@]}"; do flock -u $((WRITE_LOCK_FD + i)); done
    left=$((end - SECONDS))
    [ "$left" -gt 0 ] && flock -w "$left" $((WRITE_LOCK_FD + busy)) || { write_unlock; return 1; }
  done
}

# write_unlock: let notes writers go again. Also on exit, before follow-merges' agent-queue rehome,
# which runs `notes ptask` and would wait on the ptask lock this run holds.
write_unlock() {
  local i
  for i in "${!WRITE_LOCKS[@]}"; do eval "exec $((WRITE_LOCK_FD + i))>&-"; done
}
# Rust or bash: Rust: they hold the run's lock fds and call its sync in process, so they go with the entry's sync loop | carried by: outbox: store-sync's join, fresh, turn and backup-pace in Rust | system: dispatch

# shellcheck shell=bash
# store-sync's locks, sourced by .local/bin/store-sync at start: the sync lock and whose turn it is,
# and the notes board locks a merge holds. sync_lock uses SYNC_DIR, LOCK_WAIT_S and log, and runs inside
# cmd_sync, whose mode and paths it may widen; board_lock uses BOARD_LOCKS and LOCK_WAIT_S.

# sync_lock: hold the sync lock on fd 9 for the rest of the run, or exit 0 when this sync leaves its
# write to another.
#
# Writes arrive faster than a --now sync runs, so --now syncs coalesce: at most one waits on the lock,
# and a write that finds one waiting leaves its paths to it. The waiter lets go of now-wait only once
# it holds the lock, before it commits, so a writer that finds now-wait held knows that commit is still
# ahead and carries its write. Without it 500+ waiters queued and most SKIPped at 300s (ar-3191).
#
# flock has no turn order, so a bulk pass waiting beside a stream of --now syncs can lose every
# release: on 2026-12-08 every 15-minute pass SKIPped behind 80 s --now syncs and the bulk paths sat
# uncommitted for an hour (ar-8782). A bulk pass that finds the lock busy leaves a request, and the
# next --now sync through the lock takes it and commits every path; an all-paths commit clears it.
sync_lock() {
  if [ "$mode" = now ]; then
    exec 8>"$SYNC_DIR/now-wait"
    flock -n 8 || exit 0
  fi
  exec 9>"$SYNC_DIR/lock"
  if ! flock -n 9; then
    local next="the next sync pushes this write"
    [ "$mode" = all ] && { : > "$SYNC_DIR/bulk-want"; next="the first sync through it carries this pass's paths"; }
    flock -w "$LOCK_WAIT_S" 9 || { log "SKIP: another sync held the lock past ${LOCK_WAIT_S}s; $next"; exit 0; }
  fi
  [ "$mode" = now ] && exec 8>&-
  if [ "$mode" = now ] && [ -e "$SYNC_DIR/bulk-want" ]; then
    log "BULK: a bulk pass asked for a turn (.sync/bulk-want); this --now sync commits every path"
    mode=all paths=(.)
  fi
  return 0
}

# bulk_done: an all-paths commit landed, so a waiting bulk pass's request is answered. Called only
# after the commit, so a sync that exits before it leaves the request for the next one.
bulk_done() { [ "$mode" = all ] && rm -f "$SYNC_DIR/bulk-want"; return 0; }

# board_lock: hold notes-cli's write locks on fds 6 and 7 while sync_one commits and merges the notes
# store: its ptask lock, then its outbox lock, the order every notes writer takes them in (outbox.rs
# `lock`, project_tasks LOCK under Profile::lock's state dir). A merge rewrites outbox.md and the
# sheets in the working tree, and an append between git's up-to-date check and its write was lost:
# on hp-victus 2026-12-18 a line `notes ptask add` put in the outbox at 12:35:59 is in no commit
# (ar-10532). A writer waits out the merge and lands after it, or before the commit that carries it.
# Bounded by LOCK_WAIT_S, as the sync lock is: 1 when a notes writer held one past it.
board_lock() {
  [ "${#BOARD_LOCKS[@]}" -eq 2 ] || return 0
  mkdir -p "$(dirname "${BOARD_LOCKS[0]}")" "$(dirname "${BOARD_LOCKS[1]}")" || return 1
  exec 6>>"${BOARD_LOCKS[0]}" 7>>"${BOARD_LOCKS[1]}" || return 1
  flock -w "$LOCK_WAIT_S" 6 && flock -w "$LOCK_WAIT_S" 7 && return 0
  board_unlock
  return 1
}

# board_unlock: let notes writers go again. Also on exit, before follow_merges' agent-queue rehome,
# which runs `notes ptask` and would wait on the ptask lock this run holds.
board_unlock() { exec 6>&- 7>&-; }

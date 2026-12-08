# shellcheck shell=bash
# store-sync's backup pacing, sourced by .local/bin/store-sync at start, whose helpers (sync_one)
# and state (SYNC_DIR, BACKUP_FAILS, and cmd_sync's down and why maps) it uses.

# How often a sync retries a backup that keeps refusing HEAD while origin takes it. Each try holds
# the sync lock for its whole upload: on 2026-12-08 GitHub refused two 160 MB archive bundles for
# hours, every sync queued behind the lock, and fleet-dispatch's reap, which needs a sync inside
# 60 s, settled no item for 7 hours.
BACKUP_RETRY_S=1800

# backup_due: whether this sync tries backup. One with no failure streak always; one in a streak
# once per BACKUP_RETRY_S, timed by the backup-tried stamp that track_backup sets when a streak
# starts. Decided once per sync (BACKUP_DUE), so a second round, which a merge retry or an origin
# merge that moved HEAD runs, keeps the first round's answer.
backup_due() {
  local tried="$SYNC_DIR/backup-tried"
  if [ -z "${BACKUP_DUE:-}" ]; then
    BACKUP_DUE=0
    if [ -f "$BACKUP_FAILS" ]; then
      if [ -n "$(find "$tried" -mmin "-$((BACKUP_RETRY_S / 60))" 2>/dev/null)" ]; then BACKUP_DUE=1; else touch "$tried"; fi
    fi
  fi
  return "$BACKUP_DUE"
}

# sync_paced <remote>: sync_one, except a failing backup not yet due while origin takes writes,
# which returns 1 (down) with FETCH_ERR saying why. Offline, backup is the only copy and is tried.
sync_paced() {
  local first
  if [ "$1" = backup ] && [ -z "${down[origin]:-}" ] && ! backup_due; then
    read -r first _ < "$BACKUP_FAILS"
    FETCH_ERR="refusing HEAD for $(( ($(date +%s) - ${first:-0}) / 60 )) min, retried every $((BACKUP_RETRY_S / 60)) min"
    return 1
  fi
  sync_one "$1"
}

# uses_backup: this sync takes backup into account. `--no-backup` (the whole-store fresh) leaves it to the timer's bulk sync.
uses_backup() { [ "$SYNC_NO_BACKUP" != 1 ] && has_remote backup; }

# backup_verdict <short head>: the backup half of the sync's closing line, and the failure streak it tracks.
backup_verdict() {
  if uses_backup; then
    if at_head backup; then
      track_backup 0; echo "backup at $1"
    else
      # With origin down too this machine is offline, which says nothing about backup.
      [ -n "${down[origin]:-}" ] || track_backup 1
      echo "backup failed: ${why[backup]:-behind}"
    fi
  elif [ "$SYNC_NO_BACKUP" = 1 ] && has_remote backup; then echo "backup left to the timer"
  else echo "backup none"
  fi
}

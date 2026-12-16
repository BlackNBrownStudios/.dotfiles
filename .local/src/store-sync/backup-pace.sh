# shellcheck shell=bash
# store-sync's backup pacing, sourced by .local/bin/store-sync at start, whose helpers (sync_one)
# and state (SYNC_DIR, BACKUP_FAILS, and cmd_sync's mode, down and why maps) it uses.

# How often a sync retries a backup that keeps refusing HEAD while origin takes it. Each try holds
# the sync lock for its whole upload: on 2026-12-08 GitHub refused two 160 MB archive bundles for
# hours, every sync queued behind the lock, and fleet-dispatch's reap, which needs a sync inside
# 60 s, settled no item for 7 hours.
BACKUP_RETRY_S=1800

# backup_due: whether this sync tries backup (status 0; BACKUP_DUE=1 holds it back). One with no failure
# streak always; one in a streak once per BACKUP_RETRY_S, timed by the backup-tried stamp that track_backup
# sets when a streak starts. A --now sync (cmd_sync's mode; sync_lock widens one that takes a bulk-want to
# all) is never due and leaves the stamp alone, so the retry stays due for the bulk pass: each retry holds
# the sync lock for its whole upload, and on 2026-12-11 a failing GitHub push held a worker's new queue
# items 7 minutes behind the started rows the notes sync had carried (hc-2065). Decided once per sync
# (BACKUP_DUE), so a second round, which a merge retry or an origin merge that moved HEAD runs, keeps the
# first round's answer.
backup_due() {
  local tried="$SYNC_DIR/backup-tried"
  if [ -z "${BACKUP_DUE:-}" ]; then
    BACKUP_DUE=0
    if [ -f "$BACKUP_FAILS" ]; then
      if [ "${mode:-}" = now ] || [ -n "$(find "$tried" -mmin "-$((BACKUP_RETRY_S / 60))" 2>/dev/null)" ]; then BACKUP_DUE=1; else touch "$tried"; fi
    fi
  fi
  return "$BACKUP_DUE"
}

# backup_file_limit: the largest file the backup host takes, empty when it names none. GitHub refuses
# a push holding a blob over 100 MB; the env form sets it for any host, and lets a test lower it.
GITHUB_MAX_FILE_BYTES=104857600 # mechanism: GitHub's per-file push limit, a fact of the host
backup_file_limit() {
  if [ -n "${STORE_BACKUP_MAX_FILE_BYTES:-}" ]; then echo "$STORE_BACKUP_MAX_FILE_BYTES"; return; fi
  case "$(g remote get-url backup 2>/dev/null)" in *github.com[:/]*) echo "$GITHUB_MAX_FILE_BYTES" ;; esac
}

# backup_cannot_take: whether history backup lacks holds a file over backup_file_limit, with FETCH_ERR
# naming the first one. sync_one asks it after fetching backup, so the range is the one a push would
# send; a backup with no branch yet lacks all of HEAD. Such a push can never land, and building its
# pack is what ran the user slice out of memory: on 2026-12-14 the 31,597 commits GitHub lacked
# packed to 4-6 GB every half hour, and the kernel killed that git at 4.4 GB along with mkt-drafts
# (ar-9633). The scan reads object sizes only: 4 s and 310 MB on that range. A scan that fails
# says so and leaves the push to try, as before.
backup_cannot_take() {
  local max base out n bytes path
  max=$(backup_file_limit)
  [ -n "$max" ] || return 1
  base="refs/remotes/backup/$BRANCH"
  g rev-parse -q --verify "$base" >/dev/null || base=""
  if ! out=$(g rev-list --objects HEAD ${base:+"^$base"} \
    | g cat-file --batch-check='%(objecttype) %(objectsize) %(rest)' \
    | awk -v max="$max" '$1 == "blob" && $2 > max { n++; if (n == 1) { sub(/^blob /, ""); first = $0 } } END { if (n) print n, first }'); then
    log "WARN: the scan of what backup lacks for files over $max bytes failed; pushing anyway"
    return 1
  fi
  read -r n bytes path <<< "$out"
  [ -n "$n" ] || return 1
  FETCH_ERR="$n file(s) in history it lacks are over its $((max / 1048576)) MB file limit, first $path ($((bytes / 1048576)) MB); not pushed"
}

# sync_paced <remote>: sync_one, except a failing backup not yet due while origin takes writes,
# which returns 1 (down) with FETCH_ERR saying why. Offline, backup is the only copy and is tried.
sync_paced() {
  local first by=""
  if [ "$1" = backup ] && [ -z "${down[origin]:-}" ] && ! backup_due; then
    read -r first _ < "$BACKUP_FAILS"
    [ "${mode:-}" != now ] || by=" by the bulk pass"
    FETCH_ERR="refusing HEAD for $(( ($(date +%s) - ${first:-0}) / 60 )) min, retried every $((BACKUP_RETRY_S / 60)) min$by"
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

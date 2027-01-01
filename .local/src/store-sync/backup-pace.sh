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
# bulk) is never due and leaves the stamp alone, so the retry stays due for the bulk pass: each retry holds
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

# snapshot_tree: set SNAPSHOT_TREE to the tree backup's snapshot of HEAD holds, HEAD's tree less each file over
# backup_file_limit, and SNAPSHOT_LEFT_OUT to those files, one "<path> (<n> MB)" a line. Kept for one HEAD tree
# (SNAPSHOT_OF), since at_head and the verdict ask again; nothing is kept across syncs, as listing HEAD's 54k files
# with their sizes takes 0.2 to 0.3 s on ~/.agent (2026-12-16). 1 when git fails.
snapshot_tree() {
  local head max big idx="$STORE/.git/store-sync-snapshot.index"
  head=$(g rev-parse -q --verify 'HEAD^{tree}') || return 1
  [ "$head" != "${SNAPSHOT_OF:-}" ] || return 0
  SNAPSHOT_TREE=$head SNAPSHOT_LEFT_OUT=""
  max=$(backup_file_limit)
  if [ -n "$max" ]; then
    big=$(g ls-tree -r -l -z HEAD | tr '\0' '\n' \
      | awk -v max="$max" '{ t = index($0, "\t"); split(substr($0, 1, t - 1), m, " ") }
        m[2] == "blob" && m[4] + 0 > max + 0 { print m[4] "\t" substr($0, t + 1) }') || return 1
    if [ -n "$big" ]; then
      rm -f "$idx"
      if ! { GIT_INDEX_FILE="$idx" g read-tree HEAD \
        && printf '%s\n' "$big" | cut -f2- | tr '\n' '\0' | GIT_INDEX_FILE="$idx" g update-index -z --force-remove --stdin \
        && SNAPSHOT_TREE=$(GIT_INDEX_FILE="$idx" g write-tree); }; then
        rm -f "$idx"; return 1
      fi
      rm -f "$idx"
      SNAPSHOT_LEFT_OUT=$(printf '%s\n' "$big" | awk -F'\t' '{ printf "%s (%d MB)\n", substr($0, length($1) + 2), $1 / 1048576 }')
    fi
  fi
  SNAPSHOT_OF=$head
}

# backup_snapshot: sync_one for backup, a write-only off-site copy. Nothing comes back from it. GitHub refuses a
# file over 100 MB, and ~/.agent's history has held two 160 MB archive bundles since 514f856fc8 (2026-12-08), so no
# push of real history can land there without rewriting origin. backup gets its own lineage instead: a commit of
# snapshot_tree on backup's last snapshot, or on its master (frozen at 40ab5bdcfd) for the first, pushed to
# refs/heads/snapshot. It always fast-forwards, and backup's master and origin stay as they are (ar-10056). A
# snapshot whose tree the last one already holds is not pushed. Each snapshot names the commit it was taken of in a
# Snapshot-Of trailer. sync_one's codes: 0 backup holds HEAD's snapshot, 1 unreachable (FETCH_ERR), 3 not pushed
# (PUSH_ERR; another machine's snapshot landed first, and the next round builds on it, or backup's snapshot is of a
# commit this clone has not merged yet).
backup_snapshot() {
  local out tip parent from=snapshot c src ref=refs/remotes/backup/snapshot
  if ! out=$(net backup -C "$STORE" ls-remote backup refs/heads/snapshot "refs/heads/$BRANCH" 2>&1); then
    FETCH_ERR=$(printf '%s' "$out" | tail -n 1 | cut -c1-200)
    return 1
  fi
  tip=$(awk '$2 == "refs/heads/snapshot" { print $1 }' <<<"$out")
  parent=$tip
  [ -n "$tip" ] || { from=$BRANCH; parent=$(awk -v b="refs/heads/$BRANCH" '$2 == b { print $1 }' <<<"$out"); }
  # The parent is fetched only when this clone lacks it: the commit-tree and the push both need it here.
  if [ -n "$parent" ] && ! g cat-file -e "$parent^{commit}" 2>/dev/null \
    && ! FETCH_ERR=$(net backup -C "$STORE" fetch -q backup "refs/heads/$from" 2>&1); then
    FETCH_ERR=$(printf '%s' "$FETCH_ERR" | tail -n 1 | cut -c1-200)
    return 1
  fi
  if [ -n "$tip" ]; then g update-ref "$ref" "$tip"; else g update-ref -d "$ref" 2>/dev/null; fi
  snapshot_tree || { PUSH_ERR="git could not build the snapshot's tree"; return 3; }
  log_left_out
  [ -z "$tip" ] || [ "$(g rev-parse "$tip^{tree}")" != "$SNAPSHOT_TREE" ] || return 0
  # A snapshot never goes back: when backup's tip was taken of a commit this clone has not merged (a peer pushed it
  # first), this tree would drop that peer's writes. The sync that brings that commit here takes the snapshot on.
  src=""; [ -z "$tip" ] || src=$(g log -1 --format='%(trailers:key=Snapshot-Of,valueonly)' "$tip" 2>/dev/null)
  if [ -n "$src" ] && ! g merge-base --is-ancestor "$src" HEAD 2>/dev/null; then
    PUSH_ERR="backup's snapshot is of ${src:0:10}, which this clone has not merged yet"
    return 3
  fi
  c=$(g commit-tree "$SNAPSHOT_TREE" ${parent:+-p "$parent"} -m "$HOST_TAG store-sync: snapshot of $(g rev-parse --short HEAD)" \
    -m "Snapshot-Of: $(g rev-parse HEAD)") \
    || { PUSH_ERR="git could not commit the snapshot"; return 3; }
  if PUSH_ERR=$(net backup -C "$STORE" push -q backup "$c:refs/heads/snapshot" 2>&1); then
    g update-ref "$ref" "$c"
    return 0
  fi
  PUSH_ERR=$(printf '%s' "$PUSH_ERR" | tail -n 1 | cut -c1-200)
  return 3
}

# log_left_out: log the files backup's snapshot leaves out, by path and size, when the list differs from the last
# one logged (kept in backup-left-out), so a write hook's sync does not repeat it.
log_left_out() {
  local seen="$SYNC_DIR/backup-left-out" n
  [ "$SNAPSHOT_LEFT_OUT" != "$(cat "$seen" 2>/dev/null)" ] || return 0
  if [ -z "$SNAPSHOT_LEFT_OUT" ]; then rm -f "$seen"; return 0; fi
  n=$(grep -c '' <<<"$SNAPSHOT_LEFT_OUT")
  log "WARN: backup's snapshot leaves out $n file(s) over its $(( $(backup_file_limit) / 1048576 )) MB file limit: $(paste -sd ';' <<<"$SNAPSHOT_LEFT_OUT" | sed 's/;/, /g')"
  printf '%s\n' "$SNAPSHOT_LEFT_OUT" > "$seen"
}

# sync_paced <remote>: sync_one for origin, backup_snapshot for backup, except a failing backup not yet due while
# origin takes writes, which returns 1 (down) with FETCH_ERR saying why. Offline, backup is still tried: its
# snapshot is the only off-site copy of the write.
sync_paced() {
  local first by=""
  if [ "$1" = backup ] && [ -z "${down[origin]:-}" ] && ! backup_due; then
    read -r first _ < "$BACKUP_FAILS"
    [ "${mode:-}" != now ] || by=" by the bulk pass"
    FETCH_ERR="refusing HEAD for $(( ($(date +%s) - ${first:-0}) / 60 )) min, retried every $((BACKUP_RETRY_S / 60)) min$by"
    return 1
  fi
  [ "$1" != backup ] || { backup_snapshot; return; }
  sync_one "$1"
}

# uses_backup: this sync takes backup into account. `--no-backup` (the whole-store fresh) leaves it to the timer's bulk sync.
uses_backup() { [ "$SYNC_NO_BACKUP" != 1 ] && has_remote backup; }

# backup_verdict <short head>: the backup half of the sync's closing line, and the failure streak it tracks.
# "backup at <head>" means backup's snapshot holds HEAD's tree, less the files snapshot_tree leaves out.
backup_verdict() {
  if uses_backup; then
    if at_head backup; then
      track_backup 0; echo "backup at $1"
    else
      # Backup follows origin, so a sync whose origin did not take HEAD (offline, or refused while peers push) says
      # nothing about backup. On 2026-12-17 one contended sync's deferred snapshot started the half-hour pacing.
      if [ -z "${down[origin]:-}" ] && { ! has_remote origin || at_head origin; }; then track_backup 1; fi
      echo "backup failed: ${why[backup]:-behind}"
    fi
  elif [ "$SYNC_NO_BACKUP" = 1 ] && has_remote backup; then echo "backup left to the timer"
  else echo "backup none"
  fi
}
# Rust or bash: Rust: they hold the run's lock fds and call its sync in process, so they go with the entry's sync loop | carried by: outbox: store-sync's join, fresh, turn and backup-pace in Rust | system: dispatch

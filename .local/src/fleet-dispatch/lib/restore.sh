# shellcheck shell=bash
# fleet-dispatch lib/restore.sh: Keeps each world's pane record here and on fleet workers and reopens a lost server's conversations (record, restore).
# Function definitions only; the entry point sources it (docs/architecture.md "Fleet code").

# The pane record itself, the workers' events and the dotfiles pulls are `fleet-dispatch record`
# (src/fleet/src/dispatch/record.rs); restore reads and writes through these until it ports (P235).

# record_here -- this machine's pane records, under record's lock.
record_here() { dispatch_store record-here; }

# on_workers <verb> [args...] -- `fleet-dispatch <verb> --here [args...]` on every fleet worker.
on_workers() { dispatch_store on-workers -- "$@"; }

# fans_out -> rc 0 when this machine holds the fleet lease, so it asks every other worker.
fans_out() { fleet-lease held >/dev/null 2>&1; }

# wound_down <id> <spin-down dir> -- it asked to close: armed, or fired since its window last showed in a record.
# wind-down.sh disarm clears both on the next prompt, so a conversation taken up again is reopened.
wound_down() { compgen -G "$2/$1.[rf]*" >/dev/null || compgen -G "$2/*__$1.[rf]*" >/dev/null; }

# restore_tree <pane> <cwd> <conversation> <gone 1|''> -- put back the tree a conversation resumes
# in, or say why it is skipped (rc 1). A reaped worktree is revived (wt revive, as agent-ask reopen
# does): claude --resume finds the conversation by the directory it ran in. A linked worktree still
# there goes through wt revive too, which refuses one wt new re-cut for another branch, so the
# conversation is not resumed in another session's tree (ar-7353). A folder wt cannot put back (or one
# it puts back without this subdirectory) is listed, not reopened.
restore_tree() {
  local pane=$1 cwd=$2 id=$3 gone=$4 out
  [ -n "$gone" ] || is_linked_checkout "$cwd" || return 0
  if ! out=$(wt revive "$cwd" --branch "$("$HERE/sessions" _branch "$id")" </dev/null 2>&1); then
    if [ -n "$gone" ]; then
      echo "$pane: $cwd is gone and wt could not put it back (${out##*$'\n'}), skipped (claude --resume $id)"
    else
      echo "$pane: $cwd is on another branch than its conversation now (${out##*$'\n'}), skipped (claude --resume $id)"
    fi
    return 1
  fi
  echo "$pane: ${out##*$'\n'}"
  [ -d "$cwd" ] || { echo "$pane: wt put the tree back but $cwd is not in it, skipped (claude --resume $id)"; return 1; }
}

# tree_note <cwd> <gone 1|''> -- what a dry run says restore_tree would do first.
tree_note() {
  if [ -n "$2" ]; then echo ' (gone: wt revive is tried first)'
  elif is_linked_checkout "$1"; then echo ' (a linked worktree: wt revive checks its branch first)'; fi
}

# restore_world <lost record> <dry run 0|1> -- reopen each conversation as a window of the session it was in, through
# start, with the running queue item that lists its Claude session (`agent-queue mine --sid --newest`: when several do,
# a running one, then the one updated last), so the item records where it runs again. A claude conversation whose item
# is running gets RESTORE_PROMPT as its first message and carries on; any other comes back at an empty prompt (the
# human's own conversation, or an item waiting on someone). The manifest brings back the declared sessions and windows
# first; a plain shell is listed, not reopened. A prompted reopen is a wake (it reruns the session's gate, suite or
# Unity run) and is paced (agent-core wake take): one past the batch is left for a later pass, listed in RESTORE_OWED
# (restore_pace reads it). Consumed only when every reopen worked and none is owed, so a rerun finishes, and only as
# read at the start, under record's lock: a death world_lost adds to it meanwhile stays owed. Each reopened pane is
# tagged @fleet_restored with the record's time, when its server was last seen alive, so fleet-sessions runs its close
# timer on from the quiet it had then. rc 1 when a reopen failed, 2 when the walk could not be finished because the
# running sessions or the spin-down store do not read: that record is not in RESTORE_WALKED, so it stays owed
# (unwalked_lost) and the minute record walks it again.
restore_world() {
  local f=$1 dry=$2 srv sess win cwd id mode project item it prompt said gone failed=0 opened=0 owed=0 walked alive spin rc unread=''
  spin=$(store_dir spin-down) || return 2   # wound_down's, once a pass
  walked=$(sha256sum < "$f")
  srv=$(jq -r .server "$f")
  alive=$(date -d "$(jq -r '.at // empty' "$f")" +%s 2>/dev/null) || alive=
  [ "$dry" = 1 ] || tmx ensure "$srv" >/dev/null || say "restore: tmx ensure $srv failed"
  while IFS=$'\037' read -r sess win cwd id; do
    if [ -z "$id" ]; then echo "$srv:$sess:$win: no conversation, not reopened ($cwd)"; continue; fi
    if wound_down "$id" "$spin"; then echo "$srv:$sess:$win: wound down on purpose, skipped"; continue; fi
    # Not claude_pid_live, which reads a failed read as live: the pane would be skipped and the record consumed.
    rc=0; "$HERE/agent-core" live alive "$id" || rc=$?
    case $rc in
      0) echo "$srv:$sess:$win: already running, skipped"; continue ;;
      1) ;;
      *) say "restore: the running sessions cannot be read (agent-core live alive: rc $rc), so $srv:$sess:$win and the panes after it are not reopened and $f is kept"
         unread=1; break ;;
    esac
    gone=''; [ -d "$cwd" ] || gone=1
    item=$(agent-queue mine --sid "$id" --newest 2>/dev/null) || item=''
    it=''; [ -z "$item" ] || it=$(agent-queue show "$item" --json 2>/dev/null) || it=''
    mode=$(resume_mode "$id" "$(jq -r '.mode // empty' <<<"$it" 2>/dev/null)")
    it=$(dispatch_store newest-owner -- "$id" <<<"$it"); [ -n "$it" ] || item=''; prompt='' said='' START_PANE=''
    if [ "$(jq -r '[.state, .agent // "claude"] | join(" ")' <<<"$it" 2>/dev/null)" = 'running claude' ]; then
      prompt=${RESTORE_PROMPT//\%s/$item}; said=', prompted to carry on'
    fi
    if [ "$dry" = 1 ]; then echo "$srv:$sess:$win: would reopen $id in $cwd$(tree_note "$cwd" "$gone") ($mode)${item:+ for queue item $item}$said${prompt:+, in a wake batch}"; continue; fi
    if [ -n "$prompt" ] && ! wake_take restore "$id"; then
      echo "$srv:$sess:$win: $WAKE_REFUSED${item:+ (queue item $item)}"; RESTORE_OWED+=("$id"); owed=$((owed + 1)); continue
    fi
    # Its tree first, once its wake batch is due, so an owed pane's tree is not cut early.
    restore_tree "$srv:$sess:$win" "$cwd" "$id" "$gone" || continue
    project=$(resolve_project_name "$cwd")
    if cmd_start --project "$project" --server "$srv" --session "$sess" --window "$win" \
        --cwd "$cwd" --resume "$id" ${item:+--item "$item"} ${prompt:+--prompt "$prompt"} </dev/null >/dev/null; then
      echo "$srv:$sess:$win: reopened in $mode${item:+ for queue item $item}$said"; opened=$((opened + 1))
      # Its claude is new but its conversation is not: fleet-sessions adds the quiet it had when the
      # server was last seen to its age, so a window closed-now before the reboot closes now again, not
      # an hour after its reopen, and the outage itself is not quiet (ar-4141). The option dies with the pane.
      if [ -z "$START_PANE" ] || [ -z "$alive" ]; then
        say "restore: $srv:$sess:$win has no pane or record time to tag @fleet_restored; it closes an hour after its reopen"
      elif ! tmux -L "$srv" set-option -pq -t "$START_PANE" @fleet_restored "$alive"; then
        say "restore: could not tag $srv:$sess:$win @fleet_restored; it closes an hour after its reopen"
      fi
    else
      failed=$((failed + 1))
    fi
  done < <(jq -r '.panes[] | [.session, .window, .cwd, .claude] | join("\u001f")' "$f")
  if [ -n "$unread" ]; then echo "$srv: reopened $opened, failed $failed, stopped early"; return 2; fi
  RESTORE_WALKED+=("$f")
  [ "$dry" = 1 ] && return 0
  echo "$srv: reopened $opened, failed $failed"
  [ "$owed" = 0 ] || { echo "$srv: $owed wait for a wake batch"; return $((failed > 0)); }
  [ "$failed" = 0 ] || return 1
  (
    flock 7 || exit 1
    [ "$(sha256sum < "$f")" = "$walked" ] || { echo "$srv: its record grew during the restore; rerun fleet-dispatch restore"; exit 1; }
    mv -f "$f" "${f%.lost.json}.restored.json"
  ) 7>"$PANES/.lock"
}

# cmd_restore [--here] -- the one verb after a lost server or a reboot: this machine's lost servers,
# then, on the lease holder (fans_out), each fleet worker's on that worker (on_workers), unless --here. A record
# first, so a death the minute timer has not seen yet counts, and a server already restarted by
# hand is not missed. The wakes are paced (restore_pace): the rest wake from the minute record.
cmd_restore() {
  local server='' dry=0 here='' defer='' rc=0
  while [ $# -gt 0 ]; do
    case "$1" in
      --server) [ $# -ge 2 ] || { say "restore: --server needs a value"; return 2; }; server=$2; shift 2 ;;
      --dry-run) dry=1; shift ;;
      --here) here=1; shift ;;
      --defer) defer=1; shift ;;
      *) say "restore: unknown argument: $1"; return 2 ;;
    esac
  done
  if [ -n "$defer" ] && { [ -n "$server" ] || [ "$dry" = 1 ]; }; then
    say "restore: --defer hands over the walk of every lost server and walks nothing, so it takes no --server or --dry-run"; return 2
  fi
  record_here
  if [ -n "$defer" ]; then
    restore_defer || rc=1
  else
    # One walk at a time, so a hand restore and the minute's next batch never reopen one conversation twice.
    exec 6>"$PANES/.restore.lock"
    flock 6 || return 1
    # 6>&-: the walk runs with the lock fd closed (bash keeps its saved copy close-on-exec), so nothing
    # it starts, a tmux server, a claude or a notify, holds the lock once the walk ends.
    restore_here "$dry" "$server" 6>&- || rc=1
    exec 6>&-
  fi
  local wargs=(); [ -z "$server" ] || wargs+=(--server "$server"); [ "$dry" = 0 ] || wargs+=(--dry-run)
  [ -z "$defer" ] || wargs+=(--defer)
  if [ -z "$here" ] && fans_out; then on_workers restore "${wargs[@]}" || rc=1; fi
  return "$rc"
}

# restore_defer -- hand this machine's walk to fleet-restore.service and return at once. The owed
# marker goes first, so a walk the unit's own start timeout cuts short is walked again by the minute
# record (record.rs restore_tick), and the walk's restore_pace clears it once nothing is owed. session-snapshot
# up runs it at boot: a walk inside up's unit reopened 12 of 23 conversations in its 600s start, was
# killed and left dispatch held and agentctl paused (2026-11-19, ar-3601). While the walk runs, gate
# reads closed (restore_walking), so no pass starts new work beside what it reopens.
restore_defer() {
  local f n=0 c records=0
  for f in "$PANES"/*.lost.json; do
    [ -r "$f" ] || continue
    records=$((records + 1))
    c=$(jq '[.panes[]? | select(.claude != "")] | length' "$f" 2>/dev/null) || c=0
    n=$((n + c))
  done
  [ "$records" -gt 0 ] || { echo "restore: no lost server on record"; return 0; }
  printf '%s\n' "$n" > "$RESTORE_OWED_FILE"
  systemctl --user start --no-block fleet-restore.service ||
    { echo "restore: could not start fleet-restore.service; $n conversation(s) still wait (fleet-dispatch restore)"; return 1; }
  echo "restore: handed $n conversation(s) on $records lost record(s) to fleet-restore.service"
}

# restore_walking -> rc 0 while a restore walk (fleet-restore.service, a oneshot: activating until it
# exits) runs on this machine, or a start of it is queued (restore_defer's --no-block start returns
# before the unit leaves inactive). Read from systemd, so a walk that dies holds nothing.
restore_walking() {
  [ "$(systemctl --user show fleet-restore.service -p ActiveState --value 2>/dev/null)" = activating ] ||
    [ -n "$(systemctl --user show fleet-restore.service -p Job --value 2>/dev/null)" ]
}

# restore_here <dry run 0|1> [<server>] -- walk this machine's lost records (that server's alone when
# named), then pace what they still owe (restore_pace). The caller holds the restore lock.
restore_here() {
  local dry=$1 server=${2:-} f rc failed='' unread=''
  RESTORE_OWED=() RESTORE_WALKED=()
  compgen -G "$PANES/${server:-*}.lost.json" >/dev/null || echo "restore: no lost server on record"
  for f in "$PANES"/${server:-*}.lost.json; do
    [ -r "$f" ] || continue
    rc=0; restore_world "$f" "$dry" || rc=$?
    case $rc in 0) ;; 2) unread=1 ;; *) failed=1 ;; esac
  done
  [ "$dry" = 1 ] || restore_pace "$server"
  # A walk in fleet-restore.service (the boot hand-over or a batch) has nobody reading its output, so it
  # pages. A failed start is not retried each minute: it would fail again. A walk that could not be
  # finished is, and pages as what it is, under its own key, so it never mutes a failed reopen.
  if [ "$dry" = 0 ] && [ -n "${FLEET_RESTORE_PAGE:-}" ]; then
    [ -z "$failed" ] || restore_page failed "a reopen failed" "Reopen them: fleet-dispatch restore"
    [ -z "$unread" ] || restore_page unread "the walk could not finish" "The running sessions or the spin-down store do not read; it is retried each minute until they do"
  fi
  [ -z "$failed$unread" ]
}

# restore_page <kind> <what> <next step> -- page once per kind while the lost records stay the same.
restore_page() {
  local host left; host=$(hostname -s)
  left=$(jq -s '[.[].panes[]? | select(.claude != "")] | length' "$PANES"/*.lost.json 2>/dev/null) || left='?'
  agent-notify -p normal -t "restore: $2 on $host" -d "restore-$1:$host:$(cat "$PANES"/*.lost.json 2>/dev/null | sha256sum | cut -c1-12)" \
    "${left:-?} conversation(s) are still on lost pane records. $3 (journalctl --user -u fleet-restore says why)" ||
    say "restore: could not page: $2"
}

# restore_pace [<server>] -- after a walk: while a conversation waits for a wake batch, the load hold
# `restore` stands, its roster the ones still waiting (re-set when that changes, a hold someone else
# set left alone), and the owed marker tells the minute record to walk again (record.rs restore_tick). A load
# hold, as a fleet-pace `hold` is: the machine reads HOLD until it is back under the low mark, so
# dispatch starts nothing new meanwhile and the next batch wakes only on CLEAR, fleet-pace's `go`.
# Once none waits, the hold is released (only the one restore set) and the marker goes; a walk of
# one --server leaves both to a full walk.
restore_pace() {
  local owed=${#RESTORE_OWED[@]} hold roster
  hold=$(agent-hold show restore 2>/dev/null)
  if [ "$owed" -gt 0 ]; then
    roster=$(printf '%s\n' "${RESTORE_OWED[@]}" | paste -sd, -)
    if [ -z "$hold" ] || { [ "$(sed -n 's/^by: //p' <<<"$hold")" = "$RESTORE_BY" ] &&
                           [ "$(sed -n 's/^roster: //p' <<<"$hold")" != "$roster" ]; }; then
      agent-hold set restore --kind load --by "$RESTORE_BY" --roster "$roster" \
        "a restore wakes its reopened sessions $WAKE_BUDGET at a time, on CLEAR; $owed wait for a batch" >/dev/null ||
        say "restore: could not set the restore hold"
    fi
    printf '%s\n' "$owed" > "$RESTORE_OWED_FILE"
    echo "restore: $owed wait for a wake batch of at most $WAKE_BUDGET; the minute record wakes the next on CLEAR"
  elif [ -z "${1:-}" ] && unwalked_lost; then
    # A lost record this walk never read (restore_defer handed it over while the walk ran, or the running
    # sessions could not be read) is still owed.
    printf '%s\n' 0 > "$RESTORE_OWED_FILE"
  elif [ -z "${1:-}" ]; then
    rm -f "$RESTORE_OWED_FILE"
    if [ "$(sed -n 's/^by: //p' <<<"$hold")" = "$RESTORE_BY" ]; then
      agent-hold release restore >/dev/null && echo "restore: every conversation is awake; released the restore hold"
    fi
  fi
  return 0
}

# unwalked_lost -> rc 0 when a lost record exists that this walk (RESTORE_WALKED) did not read.
unwalked_lost() {
  local f w
  for f in "$PANES"/*.lost.json; do
    [ -e "$f" ] || continue
    for w in "${RESTORE_WALKED[@]}"; do [ "$w" != "$f" ] || continue 2; done
    return 0
  done
  return 1
}

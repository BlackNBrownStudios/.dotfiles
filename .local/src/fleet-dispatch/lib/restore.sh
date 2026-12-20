# shellcheck shell=bash
# fleet-dispatch lib/restore.sh: Keeps each world's pane record here and on fleet workers and reopens a lost server's conversations (record, restore).
# Function definitions only; the entry point sources it (docs/architecture.md "Fleet code").

# planned_reboot -- session-snapshot down's marker predates this boot, and the boot is under
# PLANNED_REBOOT_WINDOW_S old. Bounded both ways, so a down with no reboot yet, or a marker an `up`
# never cleared, still lets a real server death page.
planned_reboot() {
  local m boot
  m="${AGENT_MAINTENANCE:-$(store_dir maintenance)}" || return 1
  [ -e "$m" ] || return 1
  boot=${FLEET_BOOT_TIME:-$(awk '/^btime/ {print $2}' /proc/stat)}
  [ "$(stat -c %Y "$m")" -lt "$boot" ] && [ $(( $(date +%s) - boot )) -lt "$PLANNED_REBOOT_WINDOW_S" ]
}

# world_lost <server> -- the recorded server is gone: keep its record for restore, and page.
# A record with no conversations has nothing to restore, so it never replaces one that does. A
# restore that reopened only some keeps its lost record (a rerun finishes it), so when the server dies
# again the new record's conversations join that one instead of replacing it. A conversation in both
# takes the new record's window and cwd (the newer); shell panes of the old record stay, listed only.
world_lost() {
  local srv=$1 n lost="$PANES/$1.lost.json"
  n=$(jq '[.panes[] | select(.claude != "")] | length' "$PANES/$srv.json" 2>/dev/null)
  n=${n:-0}
  if [ "$n" -eq 0 ]; then
    rm -f "$PANES/$srv.json"
  elif [ ! -s "$lost" ]; then
    mv -f "$PANES/$srv.json" "$lost"
  elif jq --slurpfile old "$lost" '
      [.panes[] | select(.claude != "")] as $new
      | .panes = ([$old[0].panes[] | select(.claude as $c | $c == "" or ($new | map(.claude) | index($c) | not))] + $new)' \
      "$PANES/$srv.json" > "$lost.new"; then
    mv -f "$lost.new" "$lost"; rm -f "$PANES/$srv.json"
  else
    # An unreadable old record restores nothing (restore reads it with jq too), so it is replaced, said aloud.
    rm -f "$lost.new"; mv -f "$PANES/$srv.json" "$lost"
    logline "tmux server $srv: the earlier lost record was unreadable and is replaced"
  fi
  logline "tmux server $srv died with $n conversation(s) on it"
  # A planned reboot (session-snapshot down) is not an outage: its `up` pages what came back.
  ! planned_reboot || return 0
  agent-notify -p high -t "tmux $srv server died" "$n conversation(s) were on it. Reopen them: fleet-dispatch restore" ||
    say "could not page: tmux server $srv died"
}

# record_world <server> <panel file> -- rewrite its record, after noticing the server it described
# is gone. A server has an instance (pid and start time), so one restarted between two records
# still shows. agent-panel owns the pane to conversation join; no panel file keeps the last record.
record_world() {
  local srv=$1 panel=$2 file="$PANES/$1.json" inst was panes
  inst=$(tmux -L "$srv" display-message -p '#{pid} #{start_time}' 2>/dev/null)
  was=$(jq -r '.instance // empty' "$file" 2>/dev/null)
  [ -z "$was" ] || [ "$was" = "$inst" ] || world_lost "$srv"
  [ -n "$inst" ] && [ -n "$panel" ] || return 0
  # Tab, not \037: tmux 3.4 and 3.5a print a control byte in a -F format as octal text, and a tab raw.
  panes=$(tmux -L "$srv" list-panes -a -F $'#{pane_id}\t#{session_name}\t#{window_name}\t#{pane_current_path}' 2>/dev/null) || return 0
  jq -Rn --arg server "$srv" --arg instance "$inst" --arg at "$(date -Iseconds)" --slurpfile panel "$panel" '
    (reduce ($panel[] | select((.harness // "claude") == "claude")) as $row ({}; .[$row.pane] = $row)) as $by |
    {server: $server, instance: $instance, at: $at, panes: [inputs | split("\t") | $by[$server + "/" + .[0]] as $c |
      {session: .[1], window: .[2], cwd: ($c.cwd // .[3]), claude: ($c.session_id // "")}]}' \
    <<<"$panes" > "$file.tmp" && mv -f "$file.tmp" "$file"
}

# on_workers [--quiet] <verb> [args...] -- run `fleet-dispatch <verb> --here [args...]` on each fleet
# worker but this machine (fleet_peers), all at once, then print each one's output in roster order,
# each line prefixed with the worker's name. A worker's tmux servers die on their own and only it can
# read them, so each one keeps its own pane record and reopens its own sessions; --here keeps it from
# fanning out again. Rc 1, said, when a worker's own verb failed. One that does not answer (ssh 255)
# is no failure: its record stays there for its own next run, and a laptop asleep is not a failed
# reopen. Restore says it; the minute record (--quiet) does not, or it would every minute.
on_workers() {
  local quiet='' name rc=0 r dir names=() pids=()
  [ "$1" != --quiet ] || { quiet=1; shift; }
  fleet_hosts >/dev/null
  mapfile -t names < <(fleet_peers)
  [ "${#names[@]}" -gt 0 ] || return 0
  dir=$(scratch_mktemp -d) || return 1
  for name in "${names[@]}"; do
    { fleet_host_run "$name" fleet-dispatch "$1" --here "${@:2}" >"$dir/$name" 2>&1; echo $? >"$dir/$name.rc"; } &
    pids+=("$!")
  done
  wait "${pids[@]}"
  for name in "${names[@]}"; do
    sed "s/^/$name: /" "$dir/$name"
    r=$(cat "$dir/$name.rc")
    case "$r" in
      0) ;;
      255) [ -n "$quiet" ] || say "$1: $name did not answer; its own record stays there" ;;
      *) say "$1: $name exited $r"; rc=1 ;;
    esac
  done
  rm -rf "$dir"
  return "$rc"
}

worker_records() {
  local name dir pids=()
  dir=$(dispatch_worker_dir)
  fleet_hosts >/dev/null
  mkdir -p "$dir" || return 0
  # One read at a time per cursor: a hand-run record beside the minute tick would import twice.
  exec 6>"$dir/.lock"
  flock -n 6 || return 0
  # All workers at once, as on_workers does, so a sleeping laptop's ssh timeout is not added up.
  while read -r name; do
    worker_record_one "$name" "$dir" &
    pids+=("$!")
  done < <(fleet_peers)
  [ "${#pids[@]}" -eq 0 ] || wait "${pids[@]}"
  pull_live "$dir"
  exec 6>&-
  return 0
}

# worker_record_one <worker> <cursor dir> -- one worker's read. A worker that does not answer (ssh
# 255, or no record yet) is quiet, its lines wait for the next read; a failed `notes ingest import`
# is said, since it is the fault that would leave the drift where it was.
worker_record_one() {
  local name=$1 dir=$2 cur at lines
  cur=$(cat "$dir/$name" 2>/dev/null)
  lines=$(fleet_host_run "$name" timeout "$WORKER_RECORD_SECS" sh -c \
    'f="$HOME/.local/state/notes/ingest.jsonl"; [ -r "$f" ] && awk -v c="$1" '\''substr($0, 8, length(c)) >= c'\'' "$f"' _ "$cur" 2>/dev/null) || return 0
  at=$(notes ingest import <<<"$lines" 2>/dev/null) || { say "record: $name: notes ingest import failed"; return 0; }
  [ -z "$at" ] || printf '%s\n' "$at" > "$dir/$name"
  worker_wake "$name" "$lines"
}

# worker_wake <worker> <lines> -- a close or an add on a worker wakes a kick here, as agent-queue's item_event
# does for one on this machine. A worker's close wakes this machine's kick itself, at once (dispatch_wake_holder),
# and marks it here; this minute read wakes for an add, which this store has only once it pulls it, and for a
# close whose call did not get here: a worker the holder's ssh refuses (hp-victus on 2026-12-08), or one that
# lost the race with this read. Before that call, 22 of 441 closes on 2026-12-06 waited 31 to 111 s for this
# read (ar-8320). dispatch_wake_worker keeps the newest event woken for, since the import cursor repeats two
# hours of lines.
worker_wake() {
  local ts newest
  ts=$(jq -r 'select(.stage == "queue" and (.to == "done" or (.action == "item-added" and .to == "queued"))) | .ts // empty' \
    <<<"$2" 2>/dev/null)
  [ -n "$ts" ] || return 0
  # Compared as epoch nanoseconds, since the worker's offset changes with DST and ISO strings then misorder.
  newest=$(paste -d' ' <(date -f - +%s%N <<<"$ts" 2>/dev/null) - <<<"$ts" | sort -n | tail -n 1)
  dispatch_wake_worker "$1" "${newest%% *}" "record: $1 closed or queued an item (${newest#* })"
}

# pull_live <cursor dir> -- agent-land runs dotfiles-autopull only on the machine that merged, and stow
# serves each machine's own checkouts, so a dotfiles PR merged on one host is live nowhere else:
# ~/.dotfiles-private sat four merges behind here on 2026-11-23 (ar-2453), and with razer-laptop
# holding the lease its own landings never reached the workstation (ar-8165). The lease holder's
# record, once worker_records imported every peer's lines, holds every host's `done` events, so it
# reads what was appended since <cursor dir>/pull.offset (a byte offset, as an import appends lines
# with their own older ts; a catch-up import that puts them in at their stamps' place leaves the
# lowest byte it rewrote in the record's rewind mark, which the read takes and steps back to, notes
# ingest.rs `rewound`) and, for each stowed checkout a done line names a PR of, marks that
# checkout pending on every roster host, this one included (the host that merged pulls again and
# finds it current). Pending pairs live in <cursor dir>/pull.pending as `<host> <pub|priv>` lines;
# each read launches every pair (pull_one) and keeps those that did not start: one whose host did not
# answer until it does, so a laptop asleep pulls once it is back, any other for PULL_TRIES reads, each
# said, with a count as a third field. A host gone from the roster is dropped.
PULL_TRIES=3   # mechanism: a start that fails on a host that answers is a fault to say, not a minute retry
pull_live() {
  local dir=$1 off size refs hosts h key fails new='' keep='' rc pairs=() pids=() i
  local ofile="$dir/pull.offset" pfile="$dir/pull.pending" mark="${NOTES_INGEST%.jsonl}.rewound" back
  # Taken by a rename before the size is read (an import that rewrites after it marks again for the next read)
  # into pull.rewound, which goes once the offset is written, so a read killed in between leaves it for the next.
  # Named once: a pipeline's brace group is a subshell with its own BASHPID.
  local taken="$mark.$BASHPID"
  if mv -f "$mark" "$taken" 2>/dev/null; then
    { cat "$dir/pull.rewound" 2>/dev/null; cat "$taken"; } | sort -n | awk 'NR == 1' > "$dir/pull.rewound.tmp" &&
      mv -f "$dir/pull.rewound.tmp" "$dir/pull.rewound"
    rm -f "$taken"
  fi
  back=$(cat "$dir/pull.rewound" 2>/dev/null)
  size=$(stat -c %s "$NOTES_INGEST" 2>/dev/null) || return 0
  off=$(cat "$ofile" 2>/dev/null)
  # First read: start at the end, the mark dropped with what is before it; what landed before it is the
  # shell-start pass's to bring. Otherwise the bytes before the mark are as they were, so stepping back to it
  # reads the lines a catch-up import put in behind the offset.
  if [[ ! "$off" =~ ^[0-9]+$ ]]; then off=$size
  elif [[ "$back" =~ ^[0-9]+$ ]] && [ "$back" -lt "$off" ]; then off=$back
  fi
  [ "$off" -le "$size" ] || off=0   # a rewritten record: read it again, pending dedupes the repeats
  # A line still being appended is read whole on the next read: stop at its start.
  if [ "$off" -lt "$size" ] && [ -n "$(ingest_bytes "$((size - 1))" 1 | tr -d '\n')" ]; then
    size=$((size - $(ingest_bytes "$off" "$((size - off))" | tail -n 1 | wc -c)))
  fi
  hosts=$({ echo "$FLEET_HOST"; fleet_peers; } | awk 'NF && !s[$0]++')
  if [ "$off" -lt "$size" ]; then
    refs=$(ingest_bytes "$off" "$((size - off))" | grep -F '"action":"done"' |
      jq -rR 'fromjson? | select(.action == "done") | .pr // empty | split(" ")[] | select(contains("#")) | ascii_downcase' 2>/dev/null |
      cut -d'#' -f1)
    for key in pub priv; do
      case $key in pub) h=$(origin_repo "$PUB") ;; priv) h=$(origin_repo "$PRIV") ;; esac || continue
      grep -qxF "${h,,}" <<<"$refs" || continue
      new+=$(awk -v k="$key" '{ print $0 " " k }' <<<"$hosts")$'\n'
    done
  fi
  # Written before the launches, so a record killed mid-launch leaves them pending, not lost.
  mapfile -t pairs < <({ cat "$pfile" 2>/dev/null; printf '%s' "$new"; } |
    awk 'NR == FNR { if (NF) live[$0] = 1; next } NF >= 2 && ($1 in live) && !s[$1 " " $2]++' <(printf '%s\n' "$hosts") -)
  { [ "${#pairs[@]}" -eq 0 ] || printf '%s\n' "${pairs[@]}"; } > "$pfile"
  echo "$size" > "$ofile" && rm -f "$dir/pull.rewound"
  for i in "${!pairs[@]}"; do read -r h key _ <<<"${pairs[$i]}"; pull_one "$h" "$key" & pids[i]=$!; done
  for i in "${!pairs[@]}"; do
    rc=0; wait "${pids[$i]}" || rc=$?
    [ "$rc" -ne 0 ] || continue
    read -r h key fails <<<"${pairs[$i]}"
    # A host that did not answer is asleep or away: tried on every read until it does, quietly.
    [ "$rc" -ne 255 ] || { keep+="${pairs[$i]}"$'\n'; continue; }
    fails=$(( ${fails:-0} + 1 ))
    if [ "$fails" -lt "$PULL_TRIES" ]; then
      keep+="$h $key $fails"$'\n'
      say "record: dotfiles-autopull of $key on $h failed to start (rc $rc); the next read tries again"
    else
      say "record: dotfiles-autopull of $key on $h failed to start $fails times (rc $rc); dropped; run there: dotfiles-autopull --now ~/$(stowed_rel "$key")"
    fi
  done
  printf '%s' "$keep" > "$pfile"
  return 0
}

# ingest_bytes <offset> <count> -- <count> bytes of the record from <offset>, read whole (no pipe to cut short).
ingest_bytes() { dd if="$NOTES_INGEST" iflag=skip_bytes,count_bytes skip="$1" count="$2" status=none; }

# stowed_rel <pub|priv> -> that stowed checkout's path under $HOME, the same on every host.
stowed_rel() { if [ "$1" = pub ]; then echo "${PUB_STOWED#"$HOME"/}"; else echo "${PRIV_STOWED#"$HOME"/}"; fi; }

# pull_one <host> <pub|priv> -- start `dotfiles-autopull --now <checkout> --bg` on <host>; rc is the
# launch's (255: the host did not answer). Here, a oneshot unit's cgroup is killed when it stops, so
# under systemd the pass starts in a scope of its own (agent-ask's detach), with --collect: a stop
# that kills systemd-run before the manager attaches it fails that scope, and the next read pulls
# again (ar-6516). On a peer the checkout is named under that host's $HOME, and --bg detaches it there.
pull_one() {
  local h=$1 dir rel autopull=${DOTFILES_AUTOPULL:-$HERE/dotfiles-autopull}
  if [ "$2" = pub ]; then dir=$PUB; else dir=$PRIV; fi
  rel=$(stowed_rel "$2")
  if [ "$h" = "$FLEET_HOST" ]; then
    no_inherit "$autopull" --now "$dir" --bg </dev/null >/dev/null 2>&1
  else
    # shellcheck disable=SC2016 # the peer's shell expands $HOME
    # Backgrounded there too: with no setsid (macOS) --bg runs the pass inline and would hold this read.
    fleet_host_run "$h" sh -c 'command -v dotfiles-autopull >/dev/null || exit 127
      nohup dotfiles-autopull --now "$HOME/$1" --bg </dev/null >/dev/null 2>&1 &' pull "$rel" </dev/null >/dev/null 2>&1
  fi
}

# fans_out -> rc 0 when this machine holds the fleet lease (`fleet-lease held`), so it asks every
# other worker: the holder runs fleet-state.service, the one minute record, and no other machine
# fans out, or each would ask every one.
fans_out() { fleet-lease held >/dev/null 2>&1; }

# cmd_record [--here] -- every world a manifest declares, then, on the lease holder (fans_out), each
# fleet worker's (worker_records takes their events in, on_workers has each its own pane record), unless --here. fleet-state.service runs it each minute, so a record is at
# most that old; a world's sockets give no event to await for a pane's cwd or id. That tick is also
# what wakes a paced restore's next batch here (restore_tick) and takes the CPU sample the load pace
# reads (cpu_sample).
cmd_record() {
  local here=''
  [ "${1:-}" != --here ] || here=1
  [ -n "$here" ] || cpu_sample   # the lease holder's tick, on the machine whose pass reads it; a worker's pace reads load average
  record_here || return 1
  restore_tick
  [ -n "$here" ] || ! fans_out || {
    # The `timeout` inside a worker call runs on the worker, where a wedged one (hp-victus, sshd up and
    # the command never returned, 2026-12-10, ar-8759) never starts it, so every worker call of this fan-out
    # ends locally at WORKER_CALL_SECS, or sooner when the caller's deadline is tighter. The entry's verb-wide
    # bound (SSH_DEADLINE, ar-8767) is longer, and it fills FLEET_SSH_DEADLINE first, so a default would never apply (ar-8855).
    local d=${FLEET_SSH_DEADLINE:-$WORKER_CALL_SECS}
    local -x FLEET_SSH_DEADLINE=$(( d < WORKER_CALL_SECS ? d : WORKER_CALL_SECS ))
    worker_records; on_workers --quiet record
  }
}

# record_here -- the pane record of every world a manifest declares on this machine, under record's lock.
# agent-panel lists every harness, and the record's `claude` field is a Claude conversation restore reopens
# (record_world reads only the harness claude rows), so a codex thread is never resumed as a Claude.
record_here() {
  local f srv panel="$PANES/.panel"
  mkdir -p "$PANES"
  exec 8>"$PANES/.lock"
  flock 8 || return 1
  agent-panel list --json > "$panel" 2>/dev/null || { say "record: agent-panel failed; each record stays as it was"; panel=''; }
  for f in "${TMUX_SERVERS_DIR:-$HOME/.config/tmux-servers}"/*.conf; do
    [ -r "$f" ] || continue
    srv=${f##*/}
    record_world "${srv%.conf}" "$panel"
  done
  exec 8>&-
}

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

# restore_world <lost record> <dry run 0|1> -- reopen each conversation as a window of the session
# it was in, through start, with the running queue item that lists its Claude session
# (`agent-queue mine --sid --newest`: when several do, a running one, then the one updated last),
# so the item records where it runs again. A claude conversation whose item is running gets
# RESTORE_PROMPT as its first message and carries on; any other comes back at an empty prompt (the
# human's own conversation, or an item waiting on someone). The manifest brings back the declared
# sessions and windows first; a plain shell is listed, not reopened. A prompted reopen is a wake and
# is paced (agent-core wake take): one past the batch is left for a later pass, listed in RESTORE_OWED
# (restore_pace reads it). Consumed only when every reopen worked and none is owed, so a rerun
# finishes, and only as read at the start, under record's lock: a death world_lost adds to it
# meanwhile stays owed. Each reopened pane is tagged @fleet_restored with the record's time, when its
# server was last seen alive, so fleet-sessions runs its close timer on from the quiet it had then.
restore_world() {
  local f=$1 dry=$2 srv sess win cwd id mode project item it prompt said gone failed=0 opened=0 owed=0 walked alive spin
  spin=$(store_dir spin-down) || return 2   # wound_down's, once a pass
  walked=$(sha256sum < "$f")
  srv=$(jq -r .server "$f")
  alive=$(date -d "$(jq -r '.at // empty' "$f")" +%s 2>/dev/null) || alive=
  [ "$dry" = 1 ] || tmx ensure "$srv" >/dev/null || say "restore: tmx ensure $srv failed"
  while IFS=$'\037' read -r sess win cwd id; do
    if [ -z "$id" ]; then echo "$srv:$sess:$win: no conversation, not reopened ($cwd)"; continue; fi
    if wound_down "$id" "$spin"; then echo "$srv:$sess:$win: wound down on purpose, skipped"; continue; fi
    if claude_pid_live "$id"; then echo "$srv:$sess:$win: already running, skipped"; continue; fi
    gone=''; [ -d "$cwd" ] || gone=1
    item=$(agent-queue mine --sid "$id" --newest 2>/dev/null) || item=''
    it=''; [ -z "$item" ] || it=$(agent-queue show "$item" --json 2>/dev/null) || it=''
    mode=$(resume_mode "$id" "$(jq -r '.mode // empty' <<<"$it" 2>/dev/null)")
    it=$(newest_owner "$id" <<<"$it"); [ -n "$it" ] || item=''; prompt='' said='' START_PANE=''
    if [ "$(jq -r '[.state, .agent // "claude"] | join(" ")' <<<"$it" 2>/dev/null)" = 'running claude' ]; then
      prompt=${RESTORE_PROMPT//\%s/$item}; said=', prompted to carry on'
    fi
    if [ "$dry" = 1 ]; then echo "$srv:$sess:$win: would reopen $id in $cwd$(tree_note "$cwd" "$gone") ($mode)${item:+ for queue item $item}$said${prompt:+, in a wake batch}"; continue; fi
    # A prompted reopen is a wake (it reruns the session's gate, suite or Unity run): it waits on the lost record for a batch
    # and comes back with its prompt then. Once one is refused (1) or the budget faults (2), the rest of the walk wait too:
    # wake_no is restore_here's local, so it spans every record of the walk. `! wake_no=$?` keeps the take's refusal true.
    if [ -n "$prompt" ] && { [ -n "${wake_no-}" ] || ! { agent-core wake take restore "$id" || ! wake_no=$?; }; }; then
      echo "$srv:$sess:$win: waits for a wake batch${item:+ (queue item $item)}$([ "$wake_no" = 1 ] || echo ", the budget unreadable (agent-core wake take exit $wake_no)")"; RESTORE_OWED+=("$id"); owed=$((owed + 1)); continue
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
  [ "$dry" = 1 ] && return 0
  echo "$srv: reopened $opened, failed $failed"
  [ "$owed" = 0 ] || echo "$srv: $owed wait for a wake batch"
  [ "$failed" = 0 ] || return 1
  [ "$owed" = 0 ] || return 0
  (
    flock 7 || exit 1
    [ "$(sha256sum < "$f")" = "$walked" ] || { echo "$srv: its record grew during the restore; rerun fleet-dispatch restore"; exit 1; }
    mv -f "$f" "${f%.lost.json}.restored.json"
  ) 7>"$PANES/.lock"
}

# newest_owner <claude id> < item json -> the item json back when <claude id> is the item's newest Claude,
# else nothing. An item dispatch restarted after a server death has a later Claude, so its earlier
# conversation on the lost record is not its own: restore reopens that one in the item's mode but
# unprompted, so it does not carry on beside the item's session (restoring's rule in settle.sh).
newest_owner() {
  jq -c --arg id "$1" 'select(((.sessions // "") | split(" ") | map(select(. != "")) | last) == $id)' 2>/dev/null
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
# record (restore_tick), and the walk's restore_pace clears it once nothing is owed. session-snapshot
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
  local dry=$1 server=${2:-} f rc=0 found=0 left wake_no=""
  RESTORE_OWED=() RESTORE_WALKED=()
  for f in "$PANES"/${server:-*}.lost.json; do
    [ -r "$f" ] || continue
    found=1; RESTORE_WALKED+=("$f")
    restore_world "$f" "$dry" || rc=1
  done
  [ "$found" = 1 ] || echo "restore: no lost server on record"
  [ "$dry" = 1 ] || restore_pace "$server"
  # A walk in fleet-restore.service (the boot hand-over or a batch) has nobody reading its output, so a
  # failed reopen pages once. Not retried each minute: the same start would fail again.
  if [ "$dry" = 0 ] && [ "$rc" = 1 ] && [ -n "${FLEET_RESTORE_PAGE:-}" ]; then
    left=$(jq -s '[.[].panes[]? | select(.claude != "")] | length' "$PANES"/*.lost.json 2>/dev/null) || left='?'
    agent-notify -p normal -t "restore: a reopen failed on $(hostname -s)" \
      "${left:-?} conversation(s) are still on lost pane records. Reopen them: fleet-dispatch restore (journalctl --user -u fleet-restore says why)" ||
      say "restore: could not page the failed reopen"
  fi
  return "$rc"
}

# restore_pace [<server>] -- after a walk: while a conversation waits for a wake batch, the load hold
# `restore` stands, its roster the ones still waiting (re-set when that changes, a hold someone else
# set left alone), and the owed marker tells the minute record to walk again (restore_tick). A load
# hold, as a fleet-pace `hold` is: the machine reads HOLD until it is back under the low mark, so
# dispatch starts nothing new meanwhile and the next batch wakes only on CLEAR, fleet-pace's `go`.
# Once none waits, the hold is released (only the one restore set) and the marker goes; a walk of
# one --server leaves both to a full walk.
restore_pace() {
  local owed=${#RESTORE_OWED[@]} hold roster
  hold=$(agent-hold show restore 2>/dev/null)
  if [ "$owed" -gt 0 ]; then
    roster=$(IFS=,; printf '%s' "${RESTORE_OWED[*]}")
    if [ -z "$hold" ] || { [ "$(sed -n 's/^by: //p' <<<"$hold")" = "$RESTORE_BY" ] &&
                           [ "$(sed -n 's/^roster: //p' <<<"$hold")" != "$roster" ]; }; then
      agent-hold set restore --kind load --by "$RESTORE_BY" --roster "$roster" \
        "a restore wakes its reopened sessions $WAKE_BUDGET at a time, on CLEAR; $owed wait for a batch" >/dev/null ||
        say "restore: could not set the restore hold"
    fi
    printf '%s\n' "$owed" > "$RESTORE_OWED_FILE"
    echo "restore: $owed wait for a wake batch of at most $WAKE_BUDGET; the minute record wakes the next on CLEAR"
  elif [ -z "${1:-}" ] && unwalked_lost; then
    # A lost record this walk never read (restore_defer handed it over while the walk ran) is still owed.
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

# restore_tick -- the minute record's half of a paced restore: while a walk left wakes owed and the
# budget has room (agent-core wake room), the next batch, `restore --here`, in fleet-restore.service, started
# without waiting: the record's own unit times out in 2 minutes and kills its cgroup, a server
# restore starts included. Nothing owed starts nothing, so a lost server nobody restored stays the
# human's page.
restore_tick() {
  [ -e "$RESTORE_OWED_FILE" ] || return 0
  [ "$(agent-core wake room)" -gt 0 ] || return 0
  systemctl --user start --no-block fleet-restore.service ||
    say "restore: could not start fleet-restore.service; $(cat "$RESTORE_OWED_FILE") still wait (fleet-dispatch restore)"
}

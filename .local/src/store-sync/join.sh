# shellcheck shell=bash
# store-sync join, sourced by .local/bin/store-sync, whose helpers (g, net, log, die, load_conf, apply_remotes,
# apply_merge_drivers, apply_local_excludes, merge_ref) it uses.

# cmd_join: make this agent-store clone a peer, once per machine. A clean clone that origin already holds joins in
# place by a fast-forward. Anything else (no clone, commits origin lacks, dirty or untracked files) becomes a fresh
# clone of origin, the old dir moves to $STORE.pre-peer-<stamp>, and carry_old merges the old store's own writes into
# the new clone. backup is never cloned: it holds snapshots on its own lineage, which origin does not share (ar-10056).
cmd_join() {
  local stamp url moved=""
  [ "$#" = 0 ] || die "unknown argument $1 (try --help)"
  [ "$NEEDS_JOIN" = 1 ] || die "the $STORE_NAME store has no join: its clone already syncs as a peer"
  load_conf
  url="${STORE_PRIMARY_URL:-$(g remote get-url origin 2>/dev/null)}"
  [ -n "$url" ] || die "no origin: set STORE_PRIMARY_URL in $CONF"
  stamp=$(date +%Y%m%d%H%M%S)
  if [ -d "$STORE/.git" ]; then
    apply_remotes
    net origin -C "$STORE" fetch -q origin "+refs/heads/$BRANCH:refs/remotes/origin/$BRANCH" 2>/dev/null || die "origin ($url) is unreachable; join needs it"
    if g merge-base --is-ancestor HEAD "refs/remotes/origin/$BRANCH" 2>/dev/null && [ -z "$(g status --porcelain)" ]; then
      g merge -q --ff-only "refs/remotes/origin/$BRANCH" >/dev/null 2>&1 || die "the fast-forward to origin failed in $STORE"
      mkdir -p "$SYNC_DIR"; printf 'joined %s in place\n' "$(date -Is)" > "$(store_peer_file)"
      log "JOIN: $STORE is a peer clone in place at $(g rev-parse --short HEAD)"
      start_skipped_timers
      return 0
    fi
  fi
  # Not a clone, ahead of origin, or dirty: the remote's copy replaces it, the old one is kept, and carry_old merges
  # the old one's own writes in.
  local new="$STORE.peer-new-$stamp" clone_err
  # The error names the clone's own last line: origin can answer and still fail the clone (cachyos-rog 2026-12-12,
  # fetch-pack "invalid index-pack output"), and "origin unreachable" sent that one the wrong way (hc-2082).
  clone_err=$(net origin clone -q --single-branch -b "$BRANCH" "$url" "$new" 2>&1 | tail -n 1)
  [ -d "$new/.git" ] || { rm -rf "$new"; die "clone of $url failed${clone_err:+: $clone_err}"; }
  # The no-lease marker is this machine's policy, not the store's (home-config's fleet-worker role
  # and the fleet-agent entrypoint write it), so it follows the machine into the new clone, before
  # the swap: a fleet-lease renew in between would otherwise take the lease on a worker.
  if [ -f "$STORE/.sync/no-lease" ]; then
    { mkdir -p "$new/.sync" && cp "$STORE/.sync/no-lease" "$new/.sync/no-lease"; } \
      || { rm -rf "$new"; die "could not carry $STORE/.sync/no-lease into the new clone; $STORE is unchanged"; }
  fi
  if [ -e "$STORE" ]; then
    moved="$STORE.pre-peer-$stamp"
    mv "$STORE" "$moved" || die "could not move $STORE aside"
  fi
  mv "$new" "$STORE" || die "could not move the clone into $STORE"
  apply_remotes
  apply_merge_drivers
  apply_local_excludes
  mkdir -p "$SYNC_DIR"; printf 'joined %s by a fresh clone\n' "$(date -Is)" > "$(store_peer_file)"
  [ -z "$moved" ] || carry_old "$moved"
  log "JOIN: $STORE is a fresh peer clone at $(g rev-parse --short HEAD)${moved:+; the old store is kept at $moved}"
  start_skipped_timers
}

# start_skipped_timers -> one log line when it started a timer or failed to. A timer gated on the peer file
# (ConditionPathExists=%h/.agent/.sync/peer: day-log, fleet-state, fleet-node-publish and the rest) was skipped
# when this user manager came up unjoined, and systemd checks a condition only on a start, so it would wait for
# the next boot (ar-10533). It starts each timer the stow wants that sits inactive on a failed condition; one
# whose condition still fails is skipped again. A timer stopped on purpose passed its check, so it stays stopped.
start_skipped_timers() {
  local dir="$HOME/.config/systemd/user/timers.target.wants" units todo
  command -v systemctl >/dev/null 2>&1 || return 0
  [ -d "$dir" ] || return 0
  mapfile -t units < <(find "$dir" -maxdepth 1 -name '*.timer' -printf '%f\n' | sort)
  [ "${#units[@]}" -gt 0 ] || return 0
  todo=$(systemctl --user show -p Id -p ActiveState -p ConditionResult -- "${units[@]}" 2>/dev/null | awk -F= '
    function end_unit() { if (id != "" && p["ActiveState"] == "inactive" && p["ConditionResult"] == "no") print id; id = ""; split("", p) }
    /^$/ { end_unit(); next }
    $1 == "Id" { id = $2; next }
    { p[$1] = $2 }
    END { end_unit() }' | paste -sd ' ' -)
  [ -n "$todo" ] || return 0
  # shellcheck disable=SC2086 # unit names carry no spaces; one start for all of them
  if systemctl --user start -- $todo 2>/dev/null; then
    log "JOIN: started $todo, skipped until this machine joined"
  else
    log "JOIN: $todo did not start and wait for the next boot: systemctl --user start $todo"
  fi
}

# carry_old <old dir>: merge the old store's own writes (its commits origin lacks, plus its dirty and untracked
# files) into the new clone, on the base the two share, as a sync would have merged them. Left out first: a path
# the old tree holds that the new tip lacks and that the tip's history deleted, and in a *.jsonl the old side
# changed, a row the tip's history removed that the tip does not hold. Copied by hand or merged on the wrong base,
# those come back as adds. Why: cachyos-rog joined by a fresh clone on 2026-12-11, and its old store's rows and
# sessions/agent, deleted on origin weeks before, landed again in ~/.agent fdf2dd4b853 (ar-9342). A conflict
# carries nothing: the writes stay in <old dir>, and the log says so.
carry_old() {
  local old="$1" tmp="$STORE/.git/carry" tip c rc paths rows
  [ -d "$old/.git" ] || return 0
  tip=$(g rev-parse HEAD)
  c=$(carry_commit "$old" "$tip" "$tmp"); rc=$?
  paths=$(cat "$tmp.paths" 2>/dev/null) rows=$(cat "$tmp.rows" 2>/dev/null)
  rm -f "$tmp.paths" "$tmp.rows"
  if [ "$rc" != 0 ]; then
    log "JOIN: $c; its writes stay in $old"
  elif g merge-base --is-ancestor "$c" "$tip"; then
    log "JOIN: the old store held no writes the new clone lacks"
  else
    merge_ref "$c" "$HOST_TAG store-sync join: the old store's writes from $old"
    case $? in
      0) log "JOIN: merged the old store's writes; left out $paths path(s) and $rows row(s) origin had deleted, which stay in $old" ;;
      2) log "JOIN: the old store's writes conflict with the new clone in ${CONFLICT_FILES:-some files}; they stay in $old" ;;
      3) log "JOIN: the merge of the old store's writes was refused (${MERGE_ERR:-git}); they stay in $old" ;;
      *) log "ERROR: the join's merge of the old store's writes was refused and could not be aborted; in $STORE: git merge --abort, then store-sync (the writes stay in $old)"
        exit 1 ;;
    esac
  fi
}

# carry_commit <old dir> <tip> <tmp dir>: print a commit of the old store's tree (its HEAD plus its dirty and untracked
# files) on its own HEAD, less what drop_deleted_paths and drop_removed_rows leave out, whose counts go in
# <tmp dir>.paths and <tmp dir>.rows; on failure print why and return 1. A temp index, so the new clone's own index
# and work tree are untouched until the merge.
carry_commit() {
  local old="$1" tip="$2" tmp="$3" ref=refs/store-sync/carry base tree head why=''
  if ! g fetch -q "$old" "+HEAD:$ref" 2>/dev/null; then
    echo "the old store's commits did not fetch"; return 1
  fi
  head=$(g rev-parse "$ref") && g update-ref -d "$ref"
  if ! base=$(g merge-base "$tip" "$head" 2>/dev/null); then
    echo "the old store shares no history with the new clone"; return 1
  fi
  rm -rf "$tmp"; mkdir -p "$tmp"
  export GIT_INDEX_FILE="$tmp/index"
  if g read-tree "$head" && carry_add "$old"; then
    drop_deleted_paths "$tip" "$tmp" > "$tmp.paths" && drop_removed_rows "$tip" "$base" "$tmp" > "$tmp.rows" && tree=$(g write-tree) || why="could not filter the old store's files"
  else
    why="could not read the old store's files"
  fi
  unset GIT_INDEX_FILE
  rm -rf "$tmp"
  [ -z "$why" ] || { echo "$why"; return 1; }
  if [ "$tree" = "$(g rev-parse "$head^{tree}")" ]; then
    echo "$head"
  else
    g commit-tree "$tree" -p "$head" -m "$HOST_TAG store-sync join: the old store's uncommitted files"
  fi
}

# carry_add <old dir>: stage the old store's work tree into the index at $GIT_INDEX_FILE, retried as commit_paths
# retries: a lane still writing there moves a queue file between git's readdir and its stat.
carry_add() {
  local try=0
  until git -C "$1" --git-dir="$STORE/.git" --work-tree="$1" add -A . 2>/dev/null; do
    try=$((try + 1))
    [ "$try" -lt "$ADD_TRIES" ] || return 1
  done
}

# drop_deleted_paths <tip> <tmp dir>: remove from the index at $GIT_INDEX_FILE each path <tip> lacks that <tip>'s
# history deleted, in a merge commit too (-m: a merge driver, settle_closes and drop_twins delete there); prints how
# many. The deletion log takes no pathspec: a stale store's new files can number in the
# thousands, past ARG_MAX, and git matches every pathspec against every tree entry it walks.
drop_deleted_paths() {
  local tip="$1" tmp="$2" p n=0 absent=()
  local -A del=()
  mapfile -d '' absent < <(g diff-index -z --cached --no-renames --name-only --diff-filter=A "$tip")
  [ "${#absent[@]}" -gt 0 ] || { echo 0; return 0; }
  while IFS= read -r -d '' p; do [ -z "$p" ] || del[$p]=1; done < <(g log -m --no-renames --diff-filter=D --name-only -z --format= "$tip")
  for p in "${absent[@]}"; do
    [ -n "${del[$p]:-}" ] || continue
    n=$((n + 1))
    printf '%s\0' "$p"
  done > "$tmp/gone"
  [ "$n" = 0 ] || g update-index -z --force-remove --stdin < "$tmp/gone"
  echo "$n"
}

# drop_removed_rows <tip> <base> <tmp dir>: in each *.jsonl the index at $GIT_INDEX_FILE changed since <base>, drop
# a row <tip>'s history removed that <tip> does not hold; prints how many. One history walk serves every file: on
# ~/.agent (130k commits) a walk costs 0.4 to 3.5 s, so one a file took minutes. Each file's removed rows go to
# <tmp dir>/rm/<n>, n its place in the list.
drop_removed_rows() {
  local tip="$1" base="$2" tmp="$3" meta p i mode sha n rows=0 jl=() modes=() shas=()
  while IFS= read -r -d '' meta && IFS= read -r -d '' p; do
    read -r _ mode _ sha _ <<<"$meta"
    jl+=("$p") modes+=("$mode") shas+=("$sha")
  done < <(g diff-index -z --cached --raw --no-abbrev --no-renames --diff-filter=AM "$base" -- '*.jsonl')
  [ "${#jl[@]}" -gt 0 ] || { echo 0; return 0; }
  mkdir -p "$tmp/rm"
  printf '%s\n' "${jl[@]}" > "$tmp/list"
  g -c core.quotePath=false --literal-pathspecs log -m --no-renames -p -U0 --format= "$tip" -- "${jl[@]}" | awk -v dir="$tmp/rm" '
    FILENAME == ARGV[1] { at[$0] = FNR - 1; next }
    /^--- a\// { cur = substr($0, 7); sub(/\t$/, "", cur); next }
    /^--- \/dev\/null/ { cur = ""; next }
    /^\+\+\+ / { if (cur == "" && substr($0, 1, 6) == "+++ b/") { cur = substr($0, 7); sub(/\t$/, "", cur) }
      if (f != "") close(f)
      f = (cur in at) ? dir "/" at[cur] : ""; next }
    /^-/ && f != "" { print substr($0, 2) >> f }' "$tmp/list" -
  for i in "${!jl[@]}"; do
    p=${jl[$i]}
    [ -s "$tmp/rm/$i" ] || continue
    g cat-file -p "$tip:$p" > "$tmp/kept" 2>/dev/null || : > "$tmp/kept"
    g cat-file -p "${shas[$i]}" > "$tmp/old"
    awk 'FILENAME == ARGV[1] { rm[$0]; next } FILENAME == ARGV[2] { if ($0 in rm) keep[$0]; next }
      $0 != "" && ($0 in rm) && !($0 in keep) { next } { print }' "$tmp/rm/$i" "$tmp/kept" "$tmp/old" > "$tmp/new"
    n=$(( $(grep -c '' "$tmp/old") - $(grep -c '' "$tmp/new") ))
    [ "$n" -gt 0 ] || continue
    sha=$(g hash-object -w "$tmp/new") && g update-index --cacheinfo "${modes[$i]},$sha,$p" && rows=$((rows + n))
  done
  echo "$rows"
}

# shellcheck shell=bash
# store-sync's queue twins, sourced by .local/bin/store-sync at start: the copies of one item a clean or settled merge
# leaves in two places, found (open_twins, slug_twins, moved_twins) and dropped from the merge commit (drop_twins). sync_one
# calls merge_settle; they use its g, log, settle_lease and settle_closes.

# open_twins <tree> -> the paths in <tree> of an item open (queued, running, review) that
# queue/done/ also holds, one a line. A close on one side and a move on the other that git does not pair
# as renames (a short item, or one under 50% alike) merge clean as two deletes and two adds, leaving both
# copies: the open one is a ghost agent-queue lists with no page (ar-3439 /code-review high, ar-4262).
open_twins() {
  g ls-tree -r --name-only "$1" -- queue | awk '
    /^queue\/done\/[^\/]+\/[^\/]+\.md$/ { n = $0; sub(/.*\//, "", n); closed[n] = 1; next }
    /^queue\/(queued|running|review)\/[^\/]+\.md$/ { n = $0; sub(/.*\//, "", n); open[$0] = n }
    END { for (p in open) if (open[p] in closed) print p }'
}

# slug_twins <tree> <ref> [skip] -> the paths in <tree> to drop of a queue item two hosts each added: one slug
# in two or more active files under different names (agent-queue add names one <yyyymmdd-hhmmss>-<slug>.md),
# when neither HEAD nor <ref> held two of them, so this merge made the twin. One copy stays: the one past
# queued (running or review) when there is exactly one, else, all queued, the oldest name. Two
# copies past queued are two runs, left for a person: nothing goes, and fleet-dispatch starved names it.
# The [skip] paths (moved_twins', one a line) are no copy: a re-add beside one is the only active copy left.
# Each host's add refuses a slug its own queue holds, under its own lock, but the lock is per host: two
# adds inside one sync gap both pass. Why: validate-ar-8107-225b6ad6 was added on razer-laptop at 07:55:29
# and on the workstation at 07:56:09 (2026-12-08); the merge kept both, and agent-queue refused every op
# on it for 4h, so dispatch never started it (fix-queue-twin-item-write).
slug_twins() {
  local tree="$1" ref="$2" p n key side c keep slug s past paths=()
  local -A by=()
  while IFS= read -r p; do
    n=${p##*/} n=${n%.md}
    [[ "$n" =~ ^[0-9]{8}-[0-9]{6}-(.+)$ ]] && n=${BASH_REMATCH[1]}
    by[$n]+="$p"$'\n'
  done < <(g ls-tree -r --name-only "$tree" -- queue | grep -E '^queue/(queued|running|review)/[^/]+\.md$' | grep -vxF -f <(printf '%s\n' "${3:-}"))
  for key in "${!by[@]}"; do
    mapfile -t paths < <(printf '%s' "${by[$key]}" | sort)
    [ "${#paths[@]}" -gt 1 ] || continue
    for side in HEAD "$ref"; do
      c=0
      for p in "${paths[@]}"; do g cat-file -e "$side:$p" 2>/dev/null && c=$((c + 1)); done
      [ "$c" -le 1 ] || continue 2
    done
    # The name only narrows it: every copy's header names the one slug.
    slug=''
    for p in "${paths[@]}"; do
      s=$(item_slug "$tree:$p")
      [ -n "$s" ] && [ "${slug:-$s}" = "$s" ] || continue 2
      slug=$s
    done
    past=()
    for p in "${paths[@]}"; do [[ "$p" == queue/queued/* ]] || past+=("$p"); done
    [ "${#past[@]}" -le 1 ] || continue
    keep=${past[0]:-${paths[0]}}
    for p in "${paths[@]}"; do
      [ "$p" != "$keep" ] || continue
      QUIET=1 log "merge: $slug was added on both hosts; keeping $keep, dropping its twin $p"
      printf '%s\n' "$p"
    done
  done
}

# moved_twins <tree> <ref> <merge base> -> `<twin path> <side> <kept path>` for each queued copy in <tree> that one
# side kept as slug_twins' oldest name, dropping the base's queued copy of the slug, which the other side has since
# started or closed: <kept path> is that other copy, at <side>. The twin goes and the moved copy stays, as slug_twins
# keeps the one past queued. Paired by the base's path, not by the slug alone: a slug closed and added again later has
# no queued copy in the base under the closed name, so the re-add stays. Why: cachyos kept 052757 of
# validate-dev-lane-steam-3d94993c and dropped razer-laptop's 055506, which razer-laptop then ran to done; settle_closes
# matched copies by file name, found none for 052757 on origin and refused the merge, so the store stopped (2026-12-22, ar-11323).
moved_twins() {
  local tree="$1" ref="$2" mb="$3" p n bp key side other w s cand=()
  local -A open=() at_tree=() at_HEAD=() at_ref=()
  [ -n "$mb" ] || return 0
  while IFS= read -r p; do
    n=${p##*/} n=${n%.md}
    [[ "$n" =~ ^[0-9]{8}-[0-9]{6}-(.+)$ ]] && open[${BASH_REMATCH[1]}]+="$p"$'\n'
  done < <(g ls-tree -r --name-only "$tree" -- queue/queued | grep -E '^queue/queued/[^/]+\.md$')
  # A candidate: a queued copy in the base whose slug has another queued file in the tree.
  while IFS= read -r bp; do
    key=${bp##*/} key=${key%.md}
    [[ "$key" =~ ^[0-9]{8}-[0-9]{6}-(.+)$ ]] && [[ "${open[${BASH_REMATCH[1]}]:-}" != "$bp"$'\n' ]] &&
      [ -n "${open[${BASH_REMATCH[1]}]:-}" ] && cand+=("$bp")
  done < <(g ls-tree -r --name-only "$mb" -- queue/queued | grep -E '^queue/queued/[^/]+\.md$')
  [ "${#cand[@]}" -gt 0 ] || return 0
  # Each rev's queue paths by file name, read once: a store holds thousands of closes.
  for side in tree HEAD ref; do
    local -n at=at_$side
    case $side in tree) w=$tree ;; HEAD) w=HEAD ;; ref) w=$ref ;; esac
    while IFS= read -r p; do at[${p##*/}]+="$p"$'\n'; done < <(g ls-tree -r --name-only "$w" -- queue |
      grep -E '^queue/(queued|running|review|done/[^/]+)/[^/]+\.md$')
    unset -n at
  done
  for bp in "${cand[@]}"; do
    n=${bp##*/} key=${n%.md}
    # The tree still holding the base's copy is no drop.
    [[ $'\n'"${at_tree[$n]:-}" != *$'\n'"$bp"$'\n'* ]] || continue
    [[ "$key" =~ ^[0-9]{8}-[0-9]{6}-(.+)$ ]] && key=${BASH_REMATCH[1]}
    for side in HEAD ref; do
      other=ref; [ "$side" = HEAD ] || other=HEAD
      local -n sn=at_$side on=at_$other
      # <side> dropped the base's copy, and <other> moved its one copy past queued.
      w=${on[$n]:-} w=${w%$'\n'}
      if [ -z "${sn[$n]:-}" ] && [ -n "$w" ] && [[ "$w" != *$'\n'* && "$w" != queue/queued/* ]] && g cat-file -e "$tree:$w" 2>/dev/null; then
        [ "$side" = HEAD ] || side=$ref
        [ "$other" = HEAD ] || other=$ref
        s=$(item_slug "$other:$w")
        while IFS= read -r p; do
          [ -n "$s" ] && [ -n "$p" ] || continue
          g cat-file -e "$side:$p" 2>/dev/null && ! g cat-file -e "$other:$p" 2>/dev/null && ! g cat-file -e "$mb:$p" 2>/dev/null || continue
          [ "$(item_slug "$side:$p")" = "$s" ] || continue
          QUIET=1 log "merge: $s was added on both hosts and $other moved the copy $side dropped; keeping $w, dropping its twin $p"
          printf '%s %s %s\n' "$p" "$other" "$w"
        done <<<"${open[$key]}"
      fi
      unset -n sn on
    done
  done
}

# conflict_twins <ref> <merge-tree tree> <conflict path>... -> moved_twins' lines whose twin is among the conflict paths,
# for settle_closes, which drops each twin and keeps its moved copy whole. Nothing on a criss-cross merge base.
conflict_twins() {
  local ref="$1" tree="$2" mb p side at
  shift 2
  mb=$(g merge-base --all HEAD "$ref") && [ "$(wc -l <<<"$mb")" = 1 ] || return 0
  while read -r p side at; do
    [ -n "$p" ] && grep -qxF -- "$p" <<<"$(printf '%s\n' "$@")" && printf '%s %s %s\n' "$p" "$side" "$at"
  done < <(moved_twins "$tree" "$ref" "$mb")
  return 0
}

# item_slug <rev>:<path> -> the slug: line of that queue item's header.
item_slug() { g cat-file -p "$1" 2>/dev/null | awk '/^---$/ && NR > 1 { exit } sub(/^slug: */, "") { sub(/[ \t\r]+$/, ""); print; exit }'; }

# drop_twins <ref> <tree> <twins> <message>: the merge commit of HEAD and <ref> with <tree> less the
# <twins> paths (open_twins, slug_twins): the close or the kept copy wins, as settle_closes keeps a close
# on a conflict. Prints the commit.
drop_twins() {
  local idx t rc=0 paths=()
  mapfile -t paths <<<"$3"
  idx=$(scratch_mktemp) && rm -f "$idx" || return 1   # under SCRATCH, which store-sync's EXIT trap removes
  GIT_INDEX_FILE=$idx g read-tree "$2" &&
    GIT_INDEX_FILE=$idx g update-index --force-remove -- "${paths[@]}" &&
    t=$(GIT_INDEX_FILE=$idx g write-tree) || rc=1
  rm -f "$idx"
  [ "$rc" = 0 ] || return 1
  g commit-tree "$t" -p HEAD -p "$1" -m "$4, a twin dropped: ${paths[*]##*/}"
}

# requeued_runs <tree> <ref> <merge base> -> `<side> <file name>` for each item <tree> holds in running/ that one side
# (HEAD or <ref>) requeued after the other side's run started: its queued copy's `requeued:` is later than that running
# copy's `started:` (both agent-queue's fixed-width UTC, so the strings sort by time). The requeue ended that run. A
# start after a requeue has the later stamp, so it stays. So does a run resumed since the base held the item in review:
# a resume keeps its first `started:`, and the requeue was of the item in review, not of that run.
requeued_runs() {
  local side other n at st
  for side in HEAD "$2"; do
    other=$2; [ "$side" = HEAD ] || other=HEAD
    while IFS= read -r n; do
      at=$(item_stamp "$side:queue/queued/$n" requeued) st=$(item_stamp "$other:queue/running/$n" started)
      [ -n "$at" ] && [ -n "$st" ] && [[ "$at" > "$st" ]] || continue
      [ -n "$3" ] && g cat-file -e "$3:queue/review/$n" 2>/dev/null || printf '%s %s\n' "$side" "$n"
    done < <(comm -12 <(item_names "$1" running) <(item_names "$side" queued))
  done
}

# item_names <rev> <state> -> the queue file names <rev> holds in that open state, sorted.
item_names() { g ls-tree -r --name-only "$1" -- "queue/$2" | sed -n 's|^queue/[a-z]*/\([^/]*\.md\)$|\1|p' | sort; }

# item_stamp <rev>:<path> <key> -> the header's UTC stamp under <key>; nothing when the file, the key or the form is missing.
item_stamp() {
  g cat-file -p "$1" 2>/dev/null |
    sed -n "/^---\$/,\$d;s/^$2: *\([0-9]\{4\}-[0-9][0-9]-[0-9][0-9]T[0-9][0-9]:[0-9][0-9]:[0-9][0-9]Z\) *\$/\1/p"
}

# The headers a requeue drops: REQUEUE_DROPS of the fleet crate's queue/moveverbs.rs, which store_sync_requeue.bats holds this to.
REQUEUE_DROPS='session window started review origin lane_run host desk_start pos'

# requeued_item <queued rev:path> <running rev:path> <merge base> <file name> -> the blob of the requeued copy with what
# the run it ended had recorded on its own copy (open_pr:, sessions:, a comment): the two merged by merge-item, where the
# requeue wins a key both set, less the headers a requeue drops. With no copy in the base, the body lines both hold are
# the base. Bodies that conflict keep the queued one, and merge-item saves the running copy under lost/.
requeued_item() {
  local d st rc=0
  d=$(scratch_mktemp -d) || return 1
  g cat-file -p "$1" > "$d/q" && g cat-file -p "$2" > "$d/r" || rc=1
  for st in queued running; do
    [ -n "$3" ] && [ ! -s "$d/b" ] && g cat-file -p "$3:queue/$st/$4" > "$d/b" 2>/dev/null
  done
  [ -s "$d/b" ] || diff --old-line-format= --new-line-format= --unchanged-line-format=%L \
    <(sed -n '/^---$/,$p' "$d/q") <(sed -n '/^---$/,$p' "$d/r") > "$d/b"
  cp "$d/q" "$d/out" && [ "$rc" = 0 ] && cmd_merge_item "$d/b" "$d/out" "$d/r" "queue/queued/$4" >&2 &&
    awk -v drops="$REQUEUE_DROPS" 'BEGIN { split(drops, a, " "); for (i in a) drop[a[i]] = 1 }
      { k = body ? "" : substr($0, 1, index($0, ":") - 1) }
      NR == FNR { if ($0 == "---") body = 1; if (k != "") own[k] = 1; next }
      FNR == 1 { body = 0; k = substr($0, 1, index($0, ":") - 1) }
      $0 == "---" { body = 1 }
      body || !(k in drop) || k in own' "$d/q" "$d/out" > "$d/kept" &&
    g hash-object -w -- "$d/kept" || rc=1
  rm -rf "$d"
  return "$rc"
}

# keep_requeues <tree> <ref> <merge base> <requeued_runs lines> -> <tree> with each of those items back in queued/
# (requeued_item) and its running copy gone. Why: oomd killed ar-11240's run on hp-victus, razer-laptop requeued it, and
# hp-victus, which had never synced the item, kept its own running copy as the one past queued. The item then sat in
# running/ with no session, so nothing could start or settle it (2026-12-22, ar-11302).
keep_requeues() {
  local idx t rc=0 side n other blob
  idx=$(scratch_mktemp) && rm -f "$idx" || return 1
  GIT_INDEX_FILE=$idx g read-tree "$1" || rc=1
  while [ "$rc" = 0 ] && read -r side n; do
    other=$2; [ "$side" = HEAD ] || other=HEAD
    blob=$(requeued_item "$side:queue/queued/$n" "$other:queue/running/$n" "$3" "$n") &&
      GIT_INDEX_FILE=$idx g update-index --force-remove -- "queue/running/$n" &&
      GIT_INDEX_FILE=$idx g update-index --add --cacheinfo "100644,$blob,queue/queued/$n" || rc=1
    QUIET=1 log "merge: $n was requeued after its run started; keeping the queued copy over the running one"
  done <<<"$4"
  [ "$rc" = 0 ] && t=$(GIT_INDEX_FILE=$idx g write-tree) || rc=1
  rm -f "$idx"
  [ "$rc" = 0 ] && printf '%s\n' "$t"
}

# merge_settle <ref> <merge-tree exit> <merge-tree output> <message>: the merge commit of HEAD and <ref> that
# merge_ref fast-forwards to, in MERGED, and the open copies it dropped, one a line, in DROPPED (record_kept_closes):
# a conflict settle_lease and settle_closes settle between them (the lease paths first, the rest by settle_closes),
# or a clean merge, each with a later requeue kept over the run it ended (keep_requeues), then less its twins. MERGED is empty for a conflict nothing settles. Twins go from a settled
# merge too: a close conflict in the sync gap two hosts each added one slug in kept both copies, and agent-queue
# refused the slug, so dispatch never started it (ar-8392).
merge_settle() {
  local ref="$1" trc="$2" tree="$3" msg="$4" base='' twins dt lt runs mb moved
  MERGED='' DROPPED=''
  # Every conflict on a lease path: the settled tree merges clean. A conflict left: settle_closes takes it.
  if [ "$trc" = 1 ] && lt=$(settle_lease "$ref" "$tree"); then
    tree=$lt
    [ "$(wc -l <<<"$lt")" != 1 ] || trc=lease
  fi
  if [ "$trc" = 1 ] && MERGED=$(settle_closes "$ref" "$tree" "$msg"); then
    DROPPED=$(tail -n +2 <<<"$tree") base=$(g rev-parse "$MERGED^{tree}") msg=$(g show -s --format=%s "$MERGED")
  elif [ "$trc" = lease ] && MERGED=$(g commit-tree "$tree" -p HEAD -p "$ref" -m "$msg, settled by the lease rule"); then
    base=$tree msg=$(g show -s --format=%s "$MERGED")
  elif [ "$trc" = 0 ] && MERGED=$(g commit-tree "$(head -n 1 <<<"$tree")" -p HEAD -p "$ref" -m "$msg"); then
    base=$(head -n 1 <<<"$tree")
  else
    MERGED=''
  fi
  [ -n "$base" ] || return 0
  mb=$(g merge-base HEAD "$ref" 2>/dev/null) || mb=''
  runs=$(requeued_runs "$base" "$ref" "$mb")
  if [ -n "$runs" ]; then
    msg="$msg, a requeue kept: $(cut -d' ' -f2 <<<"$runs" | paste -sd' ')"
    if lt=$(keep_requeues "$base" "$ref" "$mb" "$runs") && dt=$(g commit-tree "$lt" -p HEAD -p "$ref" -m "$msg"); then
      base=$lt MERGED=$dt
    else
      MERGED='' ; log "ERROR: a merge could not keep a requeue over the run it ended (${runs//$'\n'/ }); not merged"
      return 0
    fi
  fi
  moved=$(moved_twins "$base" "$ref" "$mb" | cut -d' ' -f1)
  twins=$({ open_twins "$base"; slug_twins "$base" "$ref" "$moved"; printf '%s\n' "$moved"; } | sed '/^$/d' | sort -u)
  [ -n "$twins" ] || return 0
  if dt=$(drop_twins "$ref" "$base" "$twins" "$msg"); then
    MERGED=$dt DROPPED=$(printf '%s\n%s\n' "$DROPPED" "$twins" | sed '/^$/d')
  else
    log "ERROR: a merge kept a queue twin it could not drop (${twins//$'\n'/ }); agent-queue refuses its slug until one copy goes"
  fi
}
# Rust or bash: Bash: glue, runs outside programs or our tools as programs, with no store logic | carried by: stays | system: dispatch

# shellcheck shell=bash
# store-sync's queue twins, sourced by .local/bin/store-sync at start: the copies of one item a clean or settled merge
# leaves in two places, found (open_twins, slug_twins) and dropped from the merge commit (drop_twins). sync_one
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

# slug_twins <tree> <ref> -> the paths in <tree> to drop of a queue item two hosts each added: one slug
# in two or more active files under different names (agent-queue add names one <yyyymmdd-hhmmss>-<slug>.md),
# when neither HEAD nor <ref> held two of them, so this merge made the twin. One copy stays: the one past
# queued (running or review) when there is exactly one, else, all queued, the oldest name. Two
# copies past queued are two runs, left for a person: nothing goes, and fleet-dispatch starved names it.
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
  done < <(g ls-tree -r --name-only "$tree" -- queue | grep -E '^queue/(queued|running|review)/[^/]+\.md$')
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
      s=$(g cat-file -p "$tree:$p" 2>/dev/null | awk '/^---$/ { exit } sub(/^slug: */, "") { sub(/[ \t\r]+$/, ""); print; exit }')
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

# merge_settle <ref> <merge-tree exit> <merge-tree output> <message>: the merge commit of HEAD and <ref> that
# merge_ref fast-forwards to, in MERGED, and the open copies it dropped, one a line, in DROPPED (record_kept_closes):
# a conflict settle_lease and settle_closes settle between them (the lease paths first, the rest by settle_closes),
# or a clean merge, each less its twins. MERGED is empty for a conflict nothing settles. Twins go from a settled
# merge too: a close conflict in the sync gap two hosts each added one slug in kept both copies, and agent-queue
# refused the slug, so dispatch never started it (ar-8392).
merge_settle() {
  local ref="$1" trc="$2" tree="$3" msg="$4" base='' twins dt lt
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
  twins=$({ open_twins "$base"; slug_twins "$base" "$ref"; } | sort -u)
  [ -n "$twins" ] || return 0
  if dt=$(drop_twins "$ref" "$base" "$twins" "$msg"); then
    MERGED=$dt DROPPED=$(printf '%s\n%s\n' "$DROPPED" "$twins" | sed '/^$/d')
  else
    log "ERROR: a merge kept a queue twin it could not drop (${twins//$'\n'/ }); agent-queue refuses its slug until one copy goes"
  fi
}

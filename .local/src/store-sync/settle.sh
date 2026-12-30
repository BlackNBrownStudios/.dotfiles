# shellcheck shell=bash
# store-sync's merge settle, sourced by .local/bin/store-sync at start: merge_settle, which merge_ref calls to settle a
# conflicted merge by the lease and close rules and to have `rs settle-twins` drop the queue twins. It uses the entry's g,
# log and rs (settle-lease and settle-closes: store_sync::settle).

# merge_settle <ref> <merge-tree exit> <merge-tree output> <message>: the merge commit of HEAD and <ref> that
# merge_ref fast-forwards to, in MERGED, and the open copies it dropped, one a line, in DROPPED (store-sync record-kept-closes):
# a conflict `rs settle-lease` and `rs settle-closes` settle between them (the lease paths first, the rest by settle-closes),
# or a clean merge. In the agent store, `rs settle-twins` then keeps a later requeue over the run it ended and drops
# the merge's queue twins (store_sync::twins says why); MERGED is empty for a conflict nothing settles, a requeue it
# could not keep, or a settle-twins that did not run.
merge_settle() {
  local ref="$1" trc="$2" tree="$3" msg="$4" base='' lt out
  MERGED='' DROPPED=''
  # Every conflict on a lease path: the settled tree merges clean. A conflict left: settle-closes takes it.
  if [ "$trc" = 1 ] && lt=$(rs settle-lease "$ref" <<<"$tree"); then
    tree=$lt
    [ "$(wc -l <<<"$lt")" != 1 ] || trc=lease
  fi
  if [ "$trc" = 1 ] && MERGED=$(rs settle-closes "$ref" "$msg" <<<"$tree"); then
    DROPPED=$(tail -n +2 <<<"$tree") base=$(g rev-parse "$MERGED^{tree}") msg=$(g show -s --format=%s "$MERGED")
  elif [ "$trc" = lease ] && MERGED=$(g commit-tree "$tree" -p HEAD -p "$ref" -m "$msg, settled by the lease rule"); then
    base=$tree msg=$(g show -s --format=%s "$MERGED")
  elif [ "$trc" = 0 ] && MERGED=$(g commit-tree "$(head -n 1 <<<"$tree")" -p HEAD -p "$ref" -m "$msg"); then
    base=$(head -n 1 <<<"$tree")
  else
    MERGED=''
  fi
  # The queue is the agent store's alone.
  [ -n "$base" ] && [ "$STORE_NAME" = agent ] || return 0
  if ! out=$(rs settle-twins "$ref" "$base" "$MERGED" "$msg"); then
    MERGED=''; log "ERROR: agent-core store-sync settle-twins failed, so the merge's twins and requeues went unread; not merged"
    return 0
  fi
  MERGED=$(head -n 1 <<<"$out")
  DROPPED=$(printf '%s\n%s\n' "$DROPPED" "$(tail -n +2 <<<"$out")" | sed '/^$/d')
}
# Rust or bash: Bash: glue, runs outside programs or our tools as programs, with no store logic | carried by: stays | system: dispatch

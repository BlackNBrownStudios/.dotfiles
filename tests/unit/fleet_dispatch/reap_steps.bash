# shellcheck shell=bash
# The reap's steps a test drives one at a time, each by its store op (the reap itself is fleet src/dispatch/reaploop.rs).
# row_settle <slug> [item json] -- settle the item's started board row by how the item ended (closers.rs settle-row)
row_settle() {
  local it=${2-}
  [ $# -ge 2 ] || it=$(agent-queue show "$1" --json 2>/dev/null) || return 0
  dispatch_store settle-row -- "$1" <<<"$it"
}
# row_close <slug> [open] [item json] -- close the item's board row on its proof (closers.rs close-row)
row_close() {
  local it=${3:-}
  [ -n "$it" ] || it=$(agent-queue show "$1" --json 2>/dev/null) || return 0
  dispatch_store close-row -- "$1" ${2:+"$2"} <<<"$it"
}
# done_rows_settle -- row_settle for each item done-rows lists: the first sweep of the reap and of route's settle
done_rows_settle() { local s; while IFS= read -r s; do row_settle "$s" </dev/null; done < <(dispatch_store done-rows); }
# orphan_sweep -- the orphan sweep with the reap's limits (orphans.rs unstart-orphans)
orphan_sweep() {
  dispatch_store unstart-orphans --grace "$DISPATCH_REAP_GRACE" --orphan-hours "$DISPATCH_ORPHAN_HOURS" \
    --row-hours "$DISPATCH_ORPHAN_ROW_HOURS" </dev/null
}
# item_stuck <slug> <item json> <reason> <title> -- the reap's ask on an item it cannot settle (stuck.rs reap-stuck)
item_stuck() { dispatch_store reap-stuck --reason "$3" --title "$4" -- "$1" <<<"$2"; }
# open_ask_of <slug> <item json> -> "<id>=<options>" of the open ask that holds the item (board.rs item-ask)
open_ask_of() { dispatch_store item-ask "$1" --item "$2" <<<"$(agent-ask list --all --open </dev/null 2>/dev/null)"; }

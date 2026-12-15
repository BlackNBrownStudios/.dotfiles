# shellcheck shell=bash
# Sourced by agent-queue: a parent row whose own item finished while its children are open.

# row_parent_unstart <slug> <key> <close error> <notes args up to ptask's verb...> -- an item's row
# close that notes refused for open children (settle_children: "<id> has N open child row(s) (<ids>);
# ...") un-starts the row and prints "<slug>: board row <key> un-started, it closes with its open
# children (<ids>)"; fails on any other error or a failed un-start. notes closes a parent with the last
# of its children (close_spent_parents), but never while a live queue item holds it (queued or running), and dispatch
# skips a parent with open children (fleet-dispatch row_off_set), so un-started is where it waits.
# Left started, no item named it and it read as board_orphan_started (ar-6517: ar-5639 under its
# running child ar-5867). agent-queue reclose and fleet-dispatch's orphan pass take the line as handled.
row_parent_unstart() {
  local slug=$1 key=$2 err=$3 kids
  shift 3
  [[ "$err" == *" open child row(s) ("* ]] && notes "$@" unstart "$key" >/dev/null 2>&1 || return 1
  kids=${err#*" open child row(s) ("}
  echo "$slug: board row $key un-started, it closes with its open children (${kids%%)*})"
}

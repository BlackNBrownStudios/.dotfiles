# shellcheck shell=bash
# store-sync fresh, sourced by .local/bin/store-sync, whose helpers (g, net, has_remote, cmd_sync) it uses.

# cmd_fresh <slug>: make this clone's copy of queue item <slug> current with origin before a caller
# decides on it. Fetches origin into a ref of its own (refs/store-sync/fresh, so a sync running beside it
# keeps its own view of origin), and when origin changed a file of that item since its merge base with
# HEAD, runs the full foreground sync, which waits on the lock and merges it in. Origin already in HEAD,
# or the item untouched there, costs the fetch alone. With origin unreachable there is nothing newer to
# read, so the caller goes on and the next sync merges as before; a clone that is not a peer reads
# nothing either. agent-queue runs it before each transition.
# Why: four of the store-sync-fresh trips were a start, claim or close decided on a copy a sync interval
# behind an origin that already held the other side's move (ar-3439: a worker's claim started an item
# 12 seconds after origin held the dispatcher's start, 2026-12-03).
cmd_fresh() {
  local slug="${1:-}" ref base
  [ $# -eq 1 ] && [ -n "$slug" ] || die "fresh needs one item slug"
  [ "$STORE_NAME" = agent ] || die "fresh reads queue items, so only the agent store has them"
  [ -d "$STORE/.git" ] && [ -f "$PEER" ] || return 0
  has_remote origin || return 0
  net origin -C "$STORE" fetch -q origin "+refs/heads/$BRANCH:refs/store-sync/fresh" 2>/dev/null || return 0
  ref=$(g rev-parse -q --verify refs/store-sync/fresh) || return 0
  g merge-base --is-ancestor "$ref" HEAD 2>/dev/null && return 0
  base=$(g merge-base HEAD "$ref" 2>/dev/null) || base=""
  # An item file is queue/<state>[/<day>]/<YYYYMMDD-HHMMSS>-<slug>.md.
  [ -z "$base" ] || g diff --no-renames --name-only "$base" "$ref" -- queue 2>/dev/null |
    awk -v want="$slug.md" '{ n = $0; sub(/.*\//, "", n) } substr(n, 17) == want { hit = 1 } END { exit !hit }' ||
    return 0
  cmd_sync
}

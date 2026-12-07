# shellcheck shell=bash
# store-sync fresh, sourced by .local/bin/store-sync, whose helpers (g, net, log, has_remote, cmd_sync) it uses.

# How long a fresh pre-read waits on a sync already running before it lets its caller go on: the caller
# is a queue transition, and a full sync took 7.8 to 16.5s (2026-12-02), so this covers one with room.
# The sync then gives up on the lock with a SKIP line, never killed mid-merge.
FRESH_LOCK_WAIT_S=60 # mechanism: a bound on a caller's wait behind one running sync, not an operator choice

# cmd_fresh <slug>: make this clone's copy of queue item <slug> current with origin before a caller
# decides on it. Fetches origin into a ref of this process's own (refs/store-sync/fresh-<pid>, deleted
# after), so neither a sync nor another fresh beside it moves the ref it reads, and when origin changed a
# file of that item since its merge base with HEAD, runs the full foreground sync, waiting at most
# FRESH_LOCK_WAIT_S on its lock. `--refmap=` keeps the fetch off refs/remotes/origin/<branch>: git
# otherwise updates that ref too, and a sync fetching beside it failed on "cannot lock ref", logged origin
# unreachable and merged backup only (cachyos-x8664-main 2026-12-06 14:30 and 14:36, ar-8035).
# Origin already in HEAD, or the item untouched there, costs the fetch
# alone. With origin unreachable there is nothing newer to read: it logs that and the caller goes on, and
# the next sync merges as before. A clone that is not a peer reads nothing. agent-queue runs it before
# each transition and when a show finds no item here (ar-8035).
# Why: four of the store-sync-fresh trips were a start, claim or close decided on a copy a sync interval
# behind an origin that already held the other side's move (ar-3439: a worker's claim started an item
# 12 seconds after origin held the dispatcher's start, 2026-12-03).
cmd_fresh() {
  local slug="${1:-}" ref base own="refs/store-sync/fresh-$$" err
  [ $# -eq 1 ] && [ -n "$slug" ] || die "fresh needs one item slug"
  [ "$STORE_NAME" = agent ] || die "fresh reads queue items, so only the agent store has them"
  [ -d "$STORE/.git" ] && [ -f "$PEER" ] || return 0
  has_remote origin || return 0
  if ! err=$(net origin -C "$STORE" fetch -q --refmap= origin "+refs/heads/$BRANCH:$own" 2>&1); then
    QUIET=1 log "fresh: fetching origin failed ($(printf '%s' "$err" | tail -n 1 | cut -c1-200)); $slug is decided on this clone's copy"
    g update-ref -d "$own" 2>/dev/null
    return 0
  fi
  ref=$(g rev-parse -q --verify "$own") || ref=""
  g update-ref -d "$own" 2>/dev/null
  [ -n "$ref" ] || return 0
  g merge-base --is-ancestor "$ref" HEAD 2>/dev/null && return 0
  base=$(g merge-base HEAD "$ref" 2>/dev/null) || base=""
  [ -z "$base" ] || fresh_item_changed "$base" "$ref" "$slug" || return 0
  LOCK_WAIT_S=$FRESH_LOCK_WAIT_S
  cmd_sync
}

# fresh_item_changed <base> <ref> <slug>: 0 when <ref> changed a queue file of item <slug> since <base>.
# The name only narrows it, as agent-queue's slug_files does (`*-first.md` also matches `x-first`, and a
# second finish on one day carries a `-2` suffix); the `slug:` header of the file at <ref>, else at
# <base> for one it deleted or moved, decides.
fresh_item_changed() {
  local p v
  while IFS= read -r p; do
    case "${p##*/}" in *"$3"*.md) ;; *) continue ;; esac
    v=$(g show "$2:$p" 2>/dev/null) || v=$(g show "$1:$p" 2>/dev/null) || continue
    [ "$(sed -n '/^---$/q;s/^slug: //p' <<<"$v")" = "$3" ] && return 0
  done < <(g diff --no-renames --name-only "$1" "$2" -- queue 2>/dev/null)
  return 1
}

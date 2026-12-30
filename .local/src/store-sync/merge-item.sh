# shellcheck shell=bash
# store-sync merge-item, sourced by .local/bin/store-sync at start: the driver for a queue item, which settle_closes
# also calls, and the last resort it shares with merge-ask. They use store-sync's log, scratch_mktemp and SYNC_DIR.

# cmd_merge_item <base> <ours> <theirs> <path>: the driver, leaving the result in <ours>. A clean text merge stands.
# Two closes with different statuses keep the higher of ok > cancelled > failed whole, and sync.log names it: a failed
# is a reaper reading a stale copy (ar-4091), and an ok records work that happened, so it stands over a cancel (ar-3439).
# That needs both sides to have moved `status:` off the base; a re-close of a closed item goes by key.
# Otherwise the header (each `key: value` line before the first `---`) merges by key, the rules in merge-item.awk,
# and the rest as text, two `## Comments` appends both kept (merge-comments.awk), so two hosts that set different
# keys both keep theirs. What no rule settles (a key, or the body) keeps this side's value of that alone and the
# other copy as a lost file (keep_ours); everything else of both sides stays. Why by key: a queued copy kept whole
# under running/ dropped the run's session:, host: and started: over one clash on model: (canary-bnb-money-thousands,
# 2026-12-22, ar-11239).
# A header no key merge reads (a repeated key, a line that is not `key: value`, no `---`) keeps this side whole; an
# empty base, both sides adding the item, is fine.
cmd_merge_item() {
  [ $# -eq 4 ] || die "merge-item needs <base> <ours> <theirs> <path>"
  local tmp f ro rt so st sb mk='' clash
  tmp=$(scratch_mktemp -d) || return 1
  if git merge-file -q -p "$2" "$1" "$3" > "$tmp/out"; then
    cat "$tmp/out" > "$2"; rm -rf "$tmp"; return 0
  fi
  status_of() { sed -n '/^---$/q;s/^status: //p' "$1"; }
  close_rank() { case "$1" in ok) echo 3 ;; cancelled) echo 2 ;; failed) echo 1 ;; *) echo 0 ;; esac; }
  so=$(status_of "$2") st=$(status_of "$3") sb=$(status_of "$1")
  ro=$(close_rank "$so") rt=$(close_rank "$st")
  if [ "$ro" -gt 0 ] && [ "$rt" -gt 0 ] && [ "$ro" != "$rt" ] && [ "$so" != "$sb" ] && [ "$st" != "$sb" ]; then
    [ "$ro" -gt "$rt" ] || cat "$3" > "$2"
    QUIET=1 log "merge-item: $4 closed $so here and $st there; kept the $([ "$ro" -gt "$rt" ] && echo "$so" || echo "$st") close whole"
    rm -rf "$tmp"; return 0
  fi
  case "$4" in queue/running/*) mk=started ;; queue/review/*) mk=review ;; esac
  if ! { grep -qx -- '---' "$2" && grep -qx -- '---' "$3" && { [ ! -s "$1" ] || grep -qx -- '---' "$1"; } &&
    awk -v mk="$mk" -v won="$tmp/won" -v clash="$tmp/clash" -f "$(dirname "$(realpath "${BASH_SOURCE[0]}")")/merge-item.awk" "$1" "$2" "$3" > "$tmp/out"; }; then
    rm -rf "$tmp"; keep_ours "$3" "$4"; return
  fi
  for f in 1 2 3; do sed -n '/^---$/,$p' "${!f}" > "$tmp/rest$f"; done
  if ! git merge-file -q -p "$tmp/rest2" "$tmp/rest1" "$tmp/rest3" > "$tmp/body" &&
     ! awk -f "$(dirname "$(realpath "${BASH_SOURCE[0]}")")/merge-comments.awk" "$tmp/rest1" "$tmp/rest2" "$tmp/rest3" > "$tmp/body"; then
    cat "$tmp/rest2" > "$tmp/body"; printf ' body' >> "$tmp/clash"
  fi
  [ ! -s "$tmp/won" ] || QUIET=1 log "merge-item: $4 $(paste -sd ';' "$tmp/won")"
  clash=$(cat "$tmp/clash" 2>/dev/null)
  cat "$tmp/out" "$tmp/body" > "$2" || { rm -rf "$tmp"; return 1; }
  rm -rf "$tmp"
  [ -z "$clash" ] || keep_ours "$3" "$4" "$clash"
}

# keep_ours <theirs> <path> [<keys>]: the last resort of merge-item and merge-ask. This side stands, whole or, with
# <keys>, for those alone, and the remote copy is kept as $SYNC_DIR/lost/<path, / as __>.lost-<its blob hash>, named
# by content, so a merge retried, or the in-memory merge-tree run before the real merge, finds it and logs nothing more;
# store-sync-age reads any file there as red until someone settles it (re-applies what the remote side should have
# kept, with agent-queue set) and deletes it. Exit 1, the conflict as before, only when the file cannot be written.
# Logged, never printed: a driver's stdout is git's. Why: one item set two ways stopped every sync of the store until
# a human resolved it, with no record of which side lost (35 minutes on 2026-11-21, ar-3439, ar-4471).
keep_ours() {
  local h lost
  h=$(git hash-object -- "$1" 2>/dev/null) || return 1
  lost="$SYNC_DIR/lost/${2//\//__}.lost-${h:0:12}"
  [ -e "$lost" ] && return 0
  mkdir -p "${lost%/*}" && cp -- "$1" "$lost" || return 1
  QUIET=1 log "merge-item: $2 differs on both sides past what merges${3:+, in$3 alone}; kept this side's copy${3:+ of that}, the other is in ${lost/#"$HOME"/\~}"
}
# Rust or bash: Rust: merge and renumber rules over queue item files | carried by: outbox: store-sync's merge and renumber logic in Rust | system: dispatch

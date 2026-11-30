# shellcheck shell=bash
# canary-cancel.sh - the two ways a queued canary leaves the queue unrun: canary_retire (an earlier week's) and
# canary_release (back to its lane). Sourced by fleet-bench, whose say, canary_week, BENCH_CANARY_QUEUE_CMD and
# CANARY_RELEASE_CANCEL it uses; split out because fleet-bench is at its file cap (shape-grow).

# canary_retire -- cancel the queued canary items of an earlier week than canary_week: a week's set
# replays the same tasks, so a leftover only spends a slot on last week's lane beside this week's
# (22 week-46 codex items still queued on 2026-11-17). A running one is left to finish. canary_top_up runs it
# first. Returns 1 when one could not be cancelled.
canary_retire() {
  local week items slug out rc=0 n=0
  week=$(canary_week)
  items=$($BENCH_CANARY_QUEUE_CMD list --json --state queued 2>/dev/null) || { say "canary: the queue is unreadable, so no earlier week's run is retired"; return 1; }
  while IFS= read -r slug; do
    [ -n "$slug" ] || continue
    if out=$($BENCH_CANARY_QUEUE_CMD cancel "$slug" --why "canary: superseded by the $week set" 2>&1); then n=$((n + 1))
    else say "canary: could not cancel $slug: ${out##*$'\n'}"; rc=1; fi
  done < <(jq -r --arg w "$week" 'select(.from == "canary")
    | ((.title // "") | capture("^check\\(canary\\): [^ ]+ (?<w>[0-9]{4}w[0-9]{2})( |$)").w) as $iw
    | select($iw < $w) | .slug' <<<"$items" 2>/dev/null)
  [ "$n" = 0 ] || say "canary: retired $n queued item(s) of an earlier week than $week"
  return "$rc"
}

# canary_release <slug> --why <text> -- cancel one queued canary item with CANARY_RELEASE_CANCEL, so canary_known
# leaves it out and its lane queues it again in its week, at the next top-up whose room check its source passes
# (canary_top_up asks the same room). fleet-dispatch's held_return runs it on a canary its pinned source has held
# DISPATCH_STARVED_MIN: a canary has no board row to go back to, and held it sat queued (2026-11-29: three
# agy-claude canaries 14-19.5h while agy-3p ran over its weekly pace, watch queue-age, ar-4554). Rc 2 on a bad
# call, 1 when the slug is no queued canary or the cancel fails.
canary_release() {
  local slug="${1:-}" why='' it
  [ -n "$slug" ] && [ "${slug:0:1}" != - ] || { say "usage: fleet-bench canary release <slug> --why <text>"; return 2; }
  shift
  while [ $# -gt 0 ]; do
    case "$1" in
      --why) why="${2:?canary release: --why needs a reason}"; shift 2 ;;
      *) say "usage: fleet-bench canary release <slug> --why <text>"; return 2 ;;
    esac
  done
  [ -n "$why" ] || { say "canary release: --why <text> says what holds it"; return 2; }
  it=$($BENCH_CANARY_QUEUE_CMD show "$slug" --json 2>/dev/null) || { say "canary release: no queue item $slug"; return 1; }
  jq -e '(.from // "") == "canary" and .state == "queued"' <<<"$it" >/dev/null 2>&1 ||
    { say "canary release: $slug is no queued canary item"; return 1; }
  $BENCH_CANARY_QUEUE_CMD cancel "$slug" --why "$CANARY_RELEASE_CANCEL: $why" >/dev/null || { say "canary release: could not cancel $slug"; return 1; }
}

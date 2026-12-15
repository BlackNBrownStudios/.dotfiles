# shellcheck shell=bash
# canary-return.sh - canary_return, which sends a canary its pinned source holds back to its lane, and
# source_held_why, the one answer route and canary_return both read on whether a source takes a start.
# Sourced by fleet-dispatch, whose provider_hold_why, harness_*, item_pinned, shared_read, say, logline, CANARY_JQ and
# DISPATCH_* settings it uses; split out because fleet-dispatch is at its file cap (shape-grow).

# source_held_why <harness> <model> <source> -> why <source> takes no start of the harness's model now, rc 0, or
# nothing and rc 1: a provider hold (provider_hold_why), no room in ACCT_ROWS (claude-acct room --json), or the
# model's own route spent (its deployment budget or pace), which every start but a claude-cloud one asks
# (gateway_launch), so what would refuse the start is skipped, never a failed start on every pass. route refuses
# a candidate by it, and canary_return sends back a canary its pinned source holds by the same answer.
source_held_why() {
  local h="$1" m="$2" src="$3" why
  if why=$(provider_hold_why "$src"); then echo "$why"; return 0; fi
  if ! jq -e --arg s "$src" 'any(.sources[]?; .name == $s and .room.ok == true)' <<<"$ACCT_ROWS" >/dev/null 2>&1; then
    jq -r --arg s "$src" '[.sources[]? | select(.name == $s) | "\($s): \(.room.why)"][0] // "no source \($s) in claude-acct room --json"' <<<"$ACCT_ROWS"
    return 0
  fi
  route_held_why "$h" "$m" "$src"
}

# route_held_why <harness> <model> <source> -> why the model's own route takes no start now (claude-acct room
# --source --model: its deployment budget, its pace, or the upstream's refusal until its window resets), rc 0,
# or nothing and rc 1. A claude-cloud launcher has no route to ask. source_held_why and the trainee ladder
# (ladder_route_why) read it, once a round of picks for each source and route (shared_read): the route's own
# limits do not move with the round's pending picks, and each caller reads the source's room fresh first.
route_held_why() {
  local why r
  if [ "$(harness_launcher "$1")" != claude-cloud ] && r=$(harness_route "$1" "$2") && [ -n "$r" ] &&
    ! why=$(shared_read "route $3 $r" claude-acct room --source "$3" --model "$r" 2>&1); then echo "$why"; return 0; fi
  return 1
}

# canary_return <cut> -- each canary queued at or before <cut> (DISPATCH_STARVED_MIN ago) that is pinned to a
# harness (item_pinned) whose source holds it (source_held_why) goes back to its lane (fleet-bench canary
# release): it has no board row for held_return to send it to, and the lane queues it again in its week once
# its source has room, the room canary_top_up asks before it queues. Held, it kept a DISPATCH_CANARY_KEEP slot
# and the queued age p90 with it: three agy-claude canaries sat 14-19.5h while agy-3p ran 4-10 points over
# its weekly pace (2026-11-29, watch queue-age, ar-4554). A Claude baseline canary is pinned to no source: the
# pace target and the share cap hold it, as any item. Room unreadable, nothing goes back.
canary_return() {
  local cut="$1" it slug h m src why err ACCT_ROWS=''
  while IFS= read -r it; do
    [ -n "$it" ] || continue
    item_pinned "$it" || continue
    { read -r slug; read -r h; read -r m; } < <(jq -r '.slug, .agent, (.model // "")' <<<"$it")
    src=$(harness_source "$h"); [ -n "$src" ] || continue
    if [ -z "$ACCT_ROWS" ]; then
      ACCT_ROWS=$(claude-acct room --json 2>/dev/null)
      jq -e '.sources | type == "array"' <<<"$ACCT_ROWS" >/dev/null 2>&1 ||
        { say "canaries stay queued: claude-acct room --json gave no sources, so no source's hold can be read"; return 0; }
    fi
    why=$(source_held_why "$h" "$m" "$src") || continue
    why=${why//$'\n'/; }   # one line: agent-queue cancel takes a one-line --why
    if ! err=$(fleet-bench canary release "$slug" --why "queued ${DISPATCH_STARVED_MIN}m or more and held by its source: $h: $why" 2>&1 >/dev/null); then
      say "canary $slug stays queued, held by its source ($h: $why): fleet-bench canary release refused it${err:+: ${err//$'\n'/; }}"; continue
    fi
    say "returned canary $slug to its lane: its source holds it ($h: $why)"
    logline "returned canary $slug to its lane: held by its source ($h: $why)"
    rm -f "$DIR/canary-idle"   # its lane is asked again next pass, not after canary_idle's wait
  done < <(agent-queue list --json --state queued 2>/dev/null |
    jq -c --arg cut "$cut" "$CANARY_JQ"'select(canary_item) | select((.queued // "") != "" and .queued <= $cut)' 2>/dev/null)
  return 0
}

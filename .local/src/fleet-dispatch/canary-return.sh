# shellcheck shell=bash
# canary-return.sh - canary_return, which sends a canary its pinned source holds back to its lane.
# Sourced by fleet-dispatch, whose trainee_store, harness_source, item_pinned, say, logline, CANARY_JQ and DISPATCH_* settings it uses; split out because fleet-dispatch is at its file cap (shape-grow).

# canary_return <cut> -- each canary queued at or before <cut> (DISPATCH_STARVED_MIN ago) that is pinned to a
# harness (item_pinned) whose source holds it (`store source-held`, fleet src/dispatch/source_gate.rs) goes back to its lane (fleet-bench canary
# release): it has no board row for held_return to send it to, and the lane queues it again in its week once
# its source has room, the room canary_top_up asks before it queues. Held, it kept a DISPATCH_CANARY_KEEP slot
# and the queued age p90 with it: three agy-claude canaries sat 14-19.5h while agy-3p ran 4-10 points over
# its weekly pace (2026-11-29, ar-4554). A Claude baseline canary is pinned to no source: the
# pace target holds it, as any item. Room unreadable, nothing goes back.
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
    why=$(route_store source-held "$h" "$m" "$src") || continue
    why=${why//$'\n'/; }   # one line: agent-queue drop takes a one-line --why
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
# Rust or bash: Rust, `src/dispatch/`: the entry goes once every verb is native | carried by: hamster P239 | system: dispatch

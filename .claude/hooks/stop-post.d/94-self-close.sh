#!/bin/bash
# Stop-post: a dispatched session that closed its queue item winds itself down in that same turn.
#
# A session started for a queue item ($AGENT_QUEUE_ITEM) is done once agent-land or agent-queue move
# takes its item out of running. If it then stops without /wind-down auto, it sits until the
# shepherd's 15-minute check types the close, at least FLEET_IDLE_CLOSE_MIN (60) later, past the
# prompt cache: that wind-down turn re-writes the whole context (66k to 250k tokens a close,
# sampled 2026-11-20, when about 70 such closes a day were typed into dispatched sessions). Run in
# the last turn, the same wind-down reads the context warm.
#
# Fires in an attended session (a headless run has no window to close) whose item names this
# session and is done, with no spin-down armed, when `fleet-sessions close --self` reads now (it
# skips the quiet timer for its own row). Blocks once per session, kept in a marker, so a finished
# session the human resumes is not told again; the JSON-on-stdout protocol of 88-ask-filed.sh, and
# run_post holds 95-wind-down on the block. Any other verdict passes: the shepherd's typed close
# stays the backstop, and the closer for sessions the human opened, whose last answer the human may
# still be reading.

# The item names this session by its id on `sessions:` or by its `session:` (<server>:<tmux session>)
# plus, when the item records one, its `window:` (a hand start in a shared tmux session): a restart in
# that place can run under an id the item never claimed (ar-6466, 2026-11-29: d49a6402 live, ff699889
# claimed), so on a now verdict the hook claims the live id. A claude started elsewhere inherits the
# env but matches neither.
# A matched item it lets pass (review, or done with a verdict short of now) or a done one it cannot
# match is one line in $MARKS/why-<date>.log, once per session and reason a day, so a session left
# open can be read later (ar-6680 passed and left no trace).

set -uo pipefail

item="${AGENT_QUEUE_ITEM:-}"
[ -n "$item" ] || exit 0
[ "${CLAUDE_CODE_SESSION_ATTENDED:-0}" = 1 ] || exit 0
command -v jq >/dev/null 2>&1 || exit 0

. "$(dirname "$(readlink -f "${BASH_SOURCE[0]}")")/../../../.local/lib/stop-hook-context.sh" ||
  { echo "94-self-close: cannot source stop-hook-context.sh, so the hook did not run" >&2; exit 0; }
hook_payload || exit 0
hook_context "$PAYLOAD"
case "$SID" in ''|*/*|.|..) exit 0 ;; esac
# shellcheck source=/dev/null
. "$(dirname "$(readlink -f "${BASH_SOURCE[0]}")")/../../../.local/lib/settings.sh" 2>/dev/null || hook_mode() { echo deny; }
# hook.self-close.MODE report: the block is still printed (pre-stop-checks logs it and lets the Stop through),
# but the item is not claimed and the once-per-session marker is not written.
MODE=$(hook_mode self-close)

SPIN_DIR="${AGENT_SPIN_DOWN_DIR:-$(store_dir spin-down)}" || exit 0
[ -f "$SPIN_DIR/$SID.request" ] && exit 0
MARKS="${XDG_STATE_HOME:-$HOME/.local/state}/self-close"
[ -e "$MARKS/$SID" ] && exit 0

# why <reason>: one line for a finished item this Stop lets pass, the first time this session gives
# that reason today (a session waiting at review stops every turn).
why() {
  local log
  log="$MARKS/why-$(date +%F).log"
  mkdir -p "$MARKS" 2>/dev/null || return 0
  grep -qF " $SID $item $1" "$log" 2>/dev/null && return 0
  printf '%s %s %s %s\n' "$(date -u +%FT%TZ)" "$SID" "$item" "$1" >> "$log" 2>/dev/null
  find "$MARKS" -type f -name 'why-*.log' -mtime +7 -delete 2>/dev/null || true
}

# This pane's <server>:<tmux session> and window id, the shapes agent-queue records as `session:` and
# `window:`; empty outside tmux.
own="" win=""
if [ -n "${TMUX:-}" ]; then
  read -r name win < <(tmux display-message -p ${TMUX_PANE:+-t "$TMUX_PANE"} '#{session_name} #{window_id}' 2>/dev/null)
  [ -z "${name:-}" ] || own="$(basename "${TMUX%%,*}"):$name"
fi

# Cheap gate first: close --self takes about 10 seconds, so it runs only once the item is done.
# --sid: a copy not naming this session is read again from origin; exit 3 (this run's own start has not
# reached this clone or origin) passes, so a reused session is not claimed onto an earlier run's done copy (ar-9389).
show=$("${AGENT_QUEUE_BIN:-agent-queue}" show "$item" --json --sid "$SID" 2>/dev/null) || exit 0
IFS=$'\t' read -r state by < <(jq -r --arg s "$SID" --arg o "$own" --arg w "${win:-}" '[.state,
  (if ((.sessions // "") | split(" ") | index($s)) != null then "sid"
   elif $o != "" and (.session // "") == $o and ((.window // "") == "" or .window == $w) then "session"
   else "-" end)] | @tsv' <<<"$show" 2>/dev/null)
case "$state" in
  done) ;;
  review) [ "$by" = - ] || why "item is review, not done: its PR has not landed or its close has not run"; exit 0 ;;
  *) exit 0 ;;
esac
[ "$by" != - ] || { why "item is done but names neither this id nor session ${own:--} ${win:--}"; exit 0; }

verdict=$("${FLEET_SESSIONS_BIN:-fleet-sessions}" close --self "$SID" 2>/dev/null) ||
  { why "close --self: $(head -n1 <<<"${verdict:-no verdict}")"; exit 0; }
if [ "$MODE" != report ]; then
  [ "$by" != session ] || "${AGENT_QUEUE_BIN:-agent-queue}" claim "$item" --sid "$SID" >/dev/null 2>&1 || true
  mkdir -p "$MARKS" 2>/dev/null && : > "$MARKS/$SID"
  find "$MARKS" -type f -mtime +7 -delete 2>/dev/null || true
fi

# gate: hook-stop-self-close
jq -n --arg i "$item" --arg v "$(head -n1 <<<"$verdict")" '{decision: "block", reason: (
  "self-close: your queue item \($i) is closed and your close verdict reads \($v). "
  + "Your report is already written, so do not repeat it: run /wind-down auto now, in this turn, so the shepherd does not type it an hour from now into a cold context.")}'
exit 0

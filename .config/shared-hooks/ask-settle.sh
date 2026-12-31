#!/bin/bash
# ask-settle.sh answered - settle the pending asks of the Claude session in the hook payload
# (UserPromptSubmit: the human typed into the session). Every pending ask leaves the list: one
# naming an option is answered (so is a free-text ask given a statement), one a queue item or board
# row waits on stays pending, the rest are cancelled (`agent-ask settle-session`). A session ending leaves its asks pending: the question keeps
# its one home, the ask file, until the human answers or drops it.
#
# Without this an ask outlives what it asked about: 2026-10-28 an ask held its session open
# after the human had answered in the conversation. A hook must never fail the prompt, so
# every path exits 0.

[ "${1:-}" = answered ] || exit 0
command -v jq >/dev/null 2>&1 && command -v agent-ask >/dev/null 2>&1 || exit 0
payload=""
[ ! -t 0 ] && payload=$(cat 2>/dev/null || true)
sid=$(jq -r '.session_id // empty' <<<"$payload" 2>/dev/null)
sid="${sid:-${CLAUDE_CODE_SESSION_ID:-}}"
[ -n "$sid" ] || exit 0
prompt=$(jq -r '.prompt // empty' <<<"$payload" 2>/dev/null)
# The harness submits its notices as prompts too (29 asks closed that way by 2026-11-01), and a
# prompt the fleet typed (/wind-down, a restore, a dispatch brief, a resume) is not the human
# either: settle-session reads .config/agent-panel/harness-prefixes.conf and typed-prefixes.conf
# and settles nothing on one.
# A /loop or cron prompt is not the human either. The payload carries no origin, so it is the
# text of a prompt the transcript records as scheduled: on 2026-11-04 a /loop shepherd's own next
# tick closed its ask about dispatch starting nothing, and nobody saw it.
tp=$(jq -r '.transcript_path // empty' <<<"$payload" 2>/dev/null)
if [ -n "$prompt" ] && [ -r "$tp" ] && grep -q '"turnOrigin":"scheduled"' "$tp" 2>/dev/null; then
  grep '"turnOrigin":"scheduled"' "$tp" | jq -en --arg p "$prompt" '
    def trim: sub("^\\s+"; "") | sub("\\s+$"; "");
    [inputs | select(.type == "user" and .turnOrigin == "scheduled") | .message.content
     | if type == "array" then map(select(.type == "text").text) | join("") else . end
     | if test("<command-name>") then
         (capture("<command-name>(?<n>[^<]*)</command-name>").n)
         + ((capture("<command-args>(?<a>[^<]*)</command-args>").a // "") | if . == "" then "" else " " + . end)
       else . end | trim]
    | any(.[]; . == ($p | trim))' >/dev/null 2>&1 && exit 0
fi
# stdout is UserPromptSubmit context: the session is told which of its asks the reply cancelled,
# so it stops calling them pending. Only those notice lines pass; anything else a callee prints
# stays out of the prompt.
agent-ask settle-session "$sid" answered "$prompt" 2>/dev/null | grep '^agent-ask: ask ' || true
exit 0
# Rust or bash: Bash: glue, a hook or sourced helper that calls our tools as programs or sets env | carried by: stays | system: sessions

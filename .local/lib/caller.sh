# shellcheck shell=bash
# This file is SOURCED, never executed.
#
# caller.sh - who is calling, as `agent-panel caller --json` derives it (agent-core src/caller.rs, the one
# implementation: the process's cgroup, its claude ancestor's /proc environ and the fleet tool above it).
# Nothing here reads CLAUDE_CODE_ENTRYPOINT, AGENT_QUEUE_PULL or any other variable the caller sets: an env
# var is a claim, and any shell can make one. With no agent-panel, no /proc (the mac-mini) or no answer the
# kind is `unknown`, which every test below reads as "not the human, not a pull": board-only, never trusted.
#
# caller_load reads it once per process into CALLER_*; the predicates below answer from those.
#   CALLER_KIND     human | session | dispatch | land | machine | unknown
#   CALLER_ITEM     the queue item the claude ancestor works on, empty with none
#   CALLER_SESSION  its Claude session id, empty with none
#   CALLER_CLAUDE   true with a claude ancestor at all
#   CALLER_HEADLESS true when that claude is headless (`claude -p`)
#   CALLER_TOOL     the fleet tool between the caller and its claude (fleet-dispatch, agent-land) or empty
# The tests (tests/helpers/stubs/agent-panel, notes-cli's fixtures build) set AGENT_CALLER_FAKE to a JSON line.

# An exported CALLER_* is a claim like any other env var: sourcing clears them, so only this process's own
# derivation sets them.
CALLER_KIND='' CALLER_ITEM='' CALLER_SESSION='' CALLER_CLAUDE='' CALLER_HEADLESS='' CALLER_TOOL='' _CALLER_LOADED=''

caller_load() {
  [ -z "$_CALLER_LOADED" ] || return 0
  _CALLER_LOADED=1
  local json sep=$'\x1f'
  json="$(agent-panel caller --json 2>/dev/null)" || true
  [ -n "$json" ] || json='{"kind":"unknown"}'
  IFS="$sep" read -r CALLER_KIND CALLER_ITEM CALLER_SESSION CALLER_CLAUDE CALLER_HEADLESS CALLER_TOOL < <(
    jq -r '[(.kind // "unknown"), (.item // ""), (.session // ""), (.claude // false), (.headless // false), (.tool // "")] | join("\u001f")' <<<"$json" 2>/dev/null
  ) || true
  [ -n "${CALLER_KIND:-}" ] || CALLER_KIND=unknown
}

# caller_kind -> the kind, on stdout.
caller_kind() { caller_load; printf '%s\n' "$CALLER_KIND"; }

# caller_is <kind>... -> the caller is one of these kinds.
caller_is() { caller_load; local k; for k in "$@"; do [ "$CALLER_KIND" = "$k" ] && return 0; done; return 1; }

# caller_headless -> a headless Claude run (`claude -p`): no human sits at it, with or without a queue item.
caller_headless() { caller_load; [ "$CALLER_HEADLESS" = true ]; }

# caller_in_session -> some Claude session runs this, the human's own or an agent's, or the caller works a queue item.
caller_in_session() { caller_load; [ "$CALLER_CLAUDE" = true ] || [ -n "$CALLER_ITEM" ]; }

# caller_human_session -> the caller is the human, in an interactive Claude session (not a terminal).
caller_human_session() { caller_load; [ "$CALLER_KIND" = human ] && [ "$CALLER_CLAUDE" = true ] && [ "$CALLER_HEADLESS" != true ]; }

# caller_item / caller_session / caller_tool -> the field, on stdout, empty when there is none.
caller_item() { caller_load; printf '%s' "$CALLER_ITEM"; }
caller_session() { caller_load; printf '%s' "$CALLER_SESSION"; }
caller_tool() { caller_load; printf '%s' "$CALLER_TOOL"; }

# caller_land -> agent-land's own add (kind land), or the human running agent-land by hand (kind human, tool agent-land:
# the derivation never turns a human into a tool's kind).
caller_land() { caller_load; [ "$CALLER_KIND" = land ] || { [ "$CALLER_KIND" = human ] && [ "$CALLER_TOOL" = agent-land ]; }; }

# caller_pull -> the board's own pull: fleet-dispatch's adds (kind dispatch), agent-land's merge-owed steps (caller_land), or
# the human running fleet-dispatch by hand (`fleet-dispatch start`), whose --from board:... is theirs. A session or a
# script that sets a variable is none of these: the kind is derived, never claimed.
caller_pull() { caller_load; [ "$CALLER_KIND" = dispatch ] || caller_land || caller_start; }

# caller_start -> the human running the dispatcher by hand (`fleet-dispatch start`, `promote`): kind human, tool fleet-dispatch.
caller_start() { caller_load; [ "$CALLER_KIND" = human ] && [ "$CALLER_TOOL" = fleet-dispatch ]; }

# caller_hand <from> <from_given> -> true for the human's hand: the kind is human (a terminal, or a session they
# opened: the derivation says which) and no --from but `human` is named.
caller_hand() { caller_load; [ "$CALLER_KIND" = human ] && { [ -z "$2" ] || [ "$1" = human ]; }; }

# caller_at_hand <from> -> the human filed this at once, with no queue item of their own session between: from human,
# a human kind and no item. A hand start skips the load and run-unit gates, so a machine filer, or an unattended
# session that took the default from, waits for a dispatch pass.
caller_at_hand() { caller_load; [ "$1" = human ] && [ "$CALLER_KIND" = human ] && [ -z "$CALLER_ITEM" ]; }

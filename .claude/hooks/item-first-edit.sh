#!/usr/bin/env bash
# item-first-edit.sh - PreToolUse on the edit tools (its settings.json matcher): a hand session is told once,
# at its first edit, to record its work as a queue item before it starts.
#
# P3 of plan jaunty-dancing-goblet (ar-7423). On 2026-12-02 a hand session built the bar for half an hour
# with no item, so dispatch started a second session on the same work: intake (`intake::file`) can match a
# new line against live work only once that work is recorded. `agent-queue add --running` records it and
# files its row through intake.
#
# Fires in the main thread (no agent_id) of an attended session at its first edit, counted by a marker per
# session id, unless the session already has an item: `$AGENT_QUEUE_ITEM`, the item its claude ancestor
# works (caller.sh), or a live item naming this session (`agent-queue mine --sid`). A headless run is
# skipped. A write to a plan file, an edit manual mode denies and a check that could not read the queue do
# not use up the one telling, since none of them is the session starting its work.
# Warns, never denies: the message is PreToolUse's hookSpecificOutput.additionalContext on stdout, and
# every error exits 0 with nothing printed. `settings set hook.item-first-edit.MODE off` turns it off.

set -uo pipefail

[ -z "${AGENT_QUEUE_ITEM:-}" ] || exit 0
command -v jq >/dev/null 2>&1 || exit 0
payload=$(cat 2>/dev/null) || exit 0
# A unit separator, not a tab: tab is IFS whitespace, so read would collapse an empty agent_id field.
IFS=$'\x1f' read -r sid agent cwd path < <(jq -r '[.session_id // "", .agent_id // "", .cwd // "",
  (.tool_input.file_path // .tool_input.notebook_path // "")] | map(tostring) | join("\u001f")' <<<"$payload" 2>/dev/null) || exit 0
[ -z "$agent" ] || exit 0
case "$sid" in '' | */* | . | ..) exit 0 ;; esac
case "$path" in */.agent/plans/* | */.claude*/plans/*) exit 0 ;; esac

state="${ITEM_FIRST_EDIT_STATE:-${XDG_STATE_HOME:-$HOME/.local/state}/item-first-edit}"
mark="$state/$sid"
# Touched on each call, so the week-old prune below never takes the marker of a session still editing.
[ ! -e "$mark" ] || { touch "$mark" 2>/dev/null; exit 0; }
# Manual mode denies every edit (manual-mode-investigate.sh), so that edit is not the first one.
[ "$(jq -r '.permission_mode // empty' <<<"$payload" 2>/dev/null)" != default ] || exit 0

here="$(dirname "$(readlink -f "${BASH_SOURCE[0]}")")/../.."
[ "$(agent-core settings hook-mode item-first-edit 2>/dev/null || echo deny)" != off ] || exit 0
# shellcheck source=/dev/null
. "$here/.local/lib/caller.sh" 2>/dev/null || exit 0
command -v agent-queue >/dev/null 2>&1 || exit 0
# take_mark: claim the one telling, or the one check that found an item; noclobber makes it atomic, so two
# parallel edits print the line once. A check that could not answer claims nothing and runs again next edit.
take_mark() { mkdir -p "$state" 2>/dev/null && (set -o noclobber; : >"$mark") 2>/dev/null; }
if caller_headless || [ -n "$(caller_item)" ]; then take_mark; exit 0; fi
# mine --sid: 0 or 2 is an item (2: several), 1 with nothing said is none, anything else could not read the queue.
# Bounded under the hook's own timeout: a stalled queue read (124) could not answer, so it claims nothing.
err=$(timeout 3 agent-queue mine --sid "$sid" 2>&1 >/dev/null); rc=$?
case "$rc" in 0 | 2) take_mark; exit 0 ;; 1) [ -z "$err" ] || exit 0 ;; *) exit 0 ;; esac

project='<project>'
if [ -r "$HOME/.config/shared-hooks/project-name.sh" ]; then
  # shellcheck source=/dev/null
  . "$HOME/.config/shared-hooks/project-name.sh" 2>/dev/null
  if declare -F resolve_project_name >/dev/null 2>&1; then
    p=$(resolve_project_name "${cwd:-$PWD}" 2>/dev/null) && [ -n "$p" ] && project="$p"
  fi
fi

msg="item-first-edit: this session has no queue item. Record the work before this edit, so intake matches it against live work and dispatch does not start a second session on it: agent-queue add --running --project $project \"<task>\" (with --row <id> when it is a board row). Told once; nothing is denied."
# The message is built before the telling is claimed, so a lookup that fails above spends nothing.
out=$(jq -nc --arg m "$msg" '{hookSpecificOutput: {hookEventName: "PreToolUse", additionalContext: $m}}') || exit 0
take_mark || exit 0
find "$state" -type f -mtime +7 -delete 2>/dev/null
printf '%s\n' "$out"
# Rust or bash: Bash: glue, a Claude hook that reads its payload and calls our tools as programs | carried by: stays | system: sessions

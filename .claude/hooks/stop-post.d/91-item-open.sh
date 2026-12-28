#!/bin/bash
# Stop-post: a dispatched session does not end its turn with its queue item still running and no wait named.
#
# A session started for a queue item ($AGENT_QUEUE_ITEM) that stops with the item running, no ask and no PR
# leaves reap nothing to settle it by: once the window goes, reap fails the item with end_reason stopped.
# About 14 runs in 7 days (ar-8790 cause C, 2026-12-10) ended so on a final report: nothing to do, a
# dependency not ready, or a red the run did not cause. stop-checks.d runs only when the session changed
# files, and those runs end on a clean tree, so this check is a stop-post.d script, which runs on every Stop.
#
# Fires in an attended session (fleet-dispatch starts a Claude run in a tmux window, attended; a headless
# harness runs no Claude Stop hook) whose item names this session on `sessions:` (a claude started from
# that pane inherits the env, and the item is not its to close) and is running, was not filed by the landing train (auto:train,
# whose failed close records stopped on purpose, ar-8501), records no PR, open PR or report (reap settles
# those by the PR), is held by no open or parked ask of this session or naming the item (ask_held), and
# whose session has no background run still going (hook_inflight: a Bash or Monitor run holds its
# tasks/<id>.output open; a background subagent's output is a link to its transcript, held by nothing, and a
# scheduled wake has no file, so the block tells those to say so and stop) and is no coordinator
# (89-coord-watch owns its wait). The item is read with `agent-queue show --sid` (cmd_show): a dispatched run
# whose start has not reached this clone yet reads as running, not as the done copy of an earlier run (ar-9389).
# Blocks once per turn (stop_hook_active guards the loop), the JSON-on-stdout protocol of
# 88-ask-filed.sh, with the closes to choose from.
#
# Off: hook.item-open.MODE (settings set hook.item-open.MODE off --for 2h), read by
# pre-stop-checks.sh, which runs this script.

set -uo pipefail

item="${AGENT_QUEUE_ITEM:-}"
[ -n "$item" ] || exit 0
[ "${CLAUDE_CODE_SESSION_ATTENDED:-0}" = 1 ] || exit 0
command -v jq >/dev/null 2>&1 || exit 0

LIB="$(dirname "$(readlink -f "${BASH_SOURCE[0]}")")/../../../.local/lib"
. "$LIB/stop-hook-context.sh" ||
  { echo "91-item-open: cannot source stop-hook-context.sh, so the hook did not run" >&2; exit 0; }
hook_payload || exit 0
hook_context "$PAYLOAD"
case "$SID" in ''|*/*|.|..) exit 0 ;; esac

# --sid: a copy not naming this session is read again from origin, then a done copy naming it answers
# (its run landed, the item promoted again: ar-10353), and exit 3 (SHOW_UNSEEN) is this run's
# own start, recorded by dispatch but not yet on this clone or origin: running with no PR yet (ar-9389). It
# still prints an earlier copy when there is one, whose from: and tags: are this run's too.
rc=0
show=$("${AGENT_QUEUE_BIN:-agent-queue}" show "$item" --json --sid "$SID" 2>/dev/null) || rc=$?
train='(.from // "") == "auto:train" or ((.tags // "") | test("(^|[ ,])auto:train([ ,]|$)"))'
case "$rc" in
  0) jq -e --arg s "$SID" '.state == "running" and ((.sessions // "") | split(" ") | index($s)) != null
       and (('"$train"') | not)
       and ((.pr // "") + (.open_pr // "") + (.report // "")) == ""' <<<"$show" >/dev/null 2>&1 || exit 0 ;;
  3) [ -n "$show" ] && jq -e "$train" <<<"$show" >/dev/null 2>&1 && exit 0 ;;
  *) exit 0 ;;
esac

hook_inflight "$SID" && exit 0
# shellcheck source=../../../.local/lib/ask-store.sh
. "$LIB/ask-store.sh" || { echo "91-item-open: cannot source ask-store.sh, so the hook did not run" >&2; exit 0; }
ask_held "$SID" "$item" && exit 0
# shellcheck source=../../../.local/lib/shepherd-stores.sh
. "$LIB/shepherd-stores.sh" || { echo "91-item-open: cannot source shepherd-stores.sh, so the hook did not run" >&2; exit 0; }
shepherd_has_label "$SID" coordinator && exit 0

# gate: hook-stop-item-open
jq -n --arg i "$item" '{decision: "block", reason: (
  "item-open: your queue item \($i) still reads running, with no PR recorded, no ask and no background run, so once this window closes reap fails it as stopped. "
  + "If the work is not finished, carry on; if you wait on a background agent, a Monitor or a scheduled wake, say so in one line and end the turn. Otherwise close it the way that fits: "
  + "a PR that is open and not landing now: agent-queue set \($i) pr=<owner>/<repo>#<N>; agent-queue move \($i) review; "
  + "a dependency not ready: agent-queue return \($i) --why \"<what it waits on>\" --gate after/<row-id>; "
  + "the work is already done: agent-queue drop \($i) --done-by <owner/repo#N> --why \"<what that PR did>\" when a merged PR did it, else agent-queue move \($i) done --status ok --why \"<why it opened no PR>\"; "
  + "a red this run did not cause, or a decision for the human: agent-ask post --task \($i) (one-shot step 7, blocked mode), and end: once this session is gone, reap holds the item on that ask (its row, else queued/).")}'
exit 0
# Rust or bash: Bash: glue, a Claude hook that reads its payload and calls our tools as programs | carried by: stays | system: sessions

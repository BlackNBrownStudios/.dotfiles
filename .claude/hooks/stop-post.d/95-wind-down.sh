#!/bin/bash
# Stop-post: fire an armed self-teardown of Claude's tmux window. Never blocks.
#
# Runs last, so every other post script has finished before the window dies. Logic:
#   1. Look for this session's spin-down sentinel; none -> exit 0.
#   2. CI gate: if the content-check phase FAILED, DEFER (leave sentinel, exit 0)
#      so we never nuke the window over broken/unfinished work. It spins down on
#      the next clean Stop. PASS / SKIPPED -> proceed.
#   3. Remove the sentinel (re-trigger required) and hand off to wind-down fire,
#      which captures scrollback and schedules the detached kill.
# No loop guard of its own: pre-stop-checks.sh runs it on a loop-guarded Stop only for an armed
# session, after checks that gave a fresh verdict (its ARMED_RETRY), and it never blocks.

set -uo pipefail

# --- stdin payload (the session id) ---
STDIN_JSON=""
[ ! -t 0 ] && STDIN_JSON=$(cat 2>/dev/null || true)

# --- project + sentinel ---
. "$(dirname "$(readlink -f "${BASH_SOURCE[0]}")")/../../../.local/lib/stop-hook-context.sh" ||
  { echo "95-wind-down: cannot source stop-hook-context.sh, so the hook did not run" >&2; exit 0; }

# THIS session's sentinel is keyed by the Stop payload's session_id alone, so concurrent
# Claude windows never fire each other's teardown and a session that armed from a cwd outside
# its project is still found. Only with no session id at all is the project-only name used.
hook_context "$STDIN_JSON"
# A request is consumed by its own session's next Stop. One whose session ended first
# (window closed by hand, process killed) is never consumed; 54 of 65 had piled up by
# 2026-10-28, back to July. A day is long past any real deferral, so reap those here.
SPIN_DIR="$(store_dir spin-down --write)" || exit 0
find "$SPIN_DIR" -maxdepth 1 \( -name '*.request' -o -name '*.fired' \) -mmin +1440 -delete 2>/dev/null || true
if [ -n "$SID" ]; then
  SENTINEL="$SPIN_DIR/${SID}.request"
else
  hook_project_name
  SENTINEL="$SPIN_DIR/$PROJECT_NAME.request"
fi

[ -f "$SENTINEL" ] || exit 0

# --- CI gate: don't tear down while content checks are failing ---
# Named and exported by pre-stop-checks.sh, which writes it (keyed by session id).
# Only this session's file counts (pre-stop-checks.sh names it ci-result-<sid>.txt): an inherited
# one, such as the outer Stop hook's while it runs the bats suite, is another session's verdict.
CI_RESULT_FILE="${CI_RESULT_FILE:-}"
[ -z "$SID" ] || [ "${CI_RESULT_FILE##*/}" = "ci-result-$SID.txt" ] || CI_RESULT_FILE=""
CI_STATUS_VAL=""
if [ -n "$CI_RESULT_FILE" ] && [ -f "$CI_RESULT_FILE" ]; then
  CI_STATUS_VAL=$(grep -m1 '^status=' "$CI_RESULT_FILE" 2>/dev/null | cut -d= -f2- || true)
fi
if [ "$CI_STATUS_VAL" = "FAIL" ]; then
  echo "wind-down deferred: stop-hook checks failing — will spin down on the next clean Stop." >&2
  exit 0
fi

# --- fire ---
# Copy the sentinel to a temp and remove the original first, so a stale sentinel
# can never trigger a second teardown. fire reads the target from the temp copy.
WIND_DOWN="$HOME/.dotfiles/.local/bin/wind-down"
TMP_SENT=$(mktemp 2>/dev/null) || exit 0
cp "$SENTINEL" "$TMP_SENT" 2>/dev/null || { rm -f "$TMP_SENT"; exit 0; }
# Kept as .fired: fleet-dispatch restore skips a conversation that closed on purpose even when
# the server died before the pane record lost its window.
mv -f "$SENTINEL" "${SENTINEL%.request}.fired"

if [ -x "$WIND_DOWN" ]; then
  "$WIND_DOWN" fire "$TMP_SENT" || true
else
  # A build link with no build behind it: say so where a close that never came is looked for.
  echo "[$(date '+%F %T')] not fired: $WIND_DOWN is not built" >>"$SPIN_DIR/fire.log"
  echo "95-wind-down: $WIND_DOWN is not built, so this window was not closed" >&2
fi
rm -f "$TMP_SENT" 2>/dev/null || true
exit 0
# Rust or bash: Bash: glue, a Claude hook that reads its payload and calls our tools as programs | carried by: stays | system: sessions

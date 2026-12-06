#!/bin/bash
# Stop-hook coordinator. Single Stop hook entrypoint, two phases:
#
#   checks  parallel, exit-code aggregated, may BLOCK (exit 2)
#           - lint / typecheck / etc.; runs only when there are local changes, and
#             not again while the dirty tree is unchanged since a passing run
#   post-d  sequential, stdout/stderr passed through verbatim, may BLOCK; runs ALWAYS
#           (incl. no-changes), so anything that must fire on a Q&A turn goes here
#
# Per-check exit codes (checks + post): 0 pass, 1 warn, 2 block, * block.
#
# --checks-only skips the post phase, for a harness with no Claude session for post-d to register,
# ask about or wind down: Codex runs it from ~/.codex/hooks.json beside codex-item-stop.sh, under
# the same exit-2 contract.
# Pre-checks: 0 ok, anything else = warn (non-blocking).
#
# Contract with stop-post.d/ (95-wind-down.sh):
#   Writes status=PASS|FAIL|SKIPPED and note=... to $CI_RESULT_FILE, and exports that path
#   to the post scripts, so the file name is decided here and nowhere else.
#
# Output policy - why this script is almost entirely silent:
#   A Stop hook's stderr is not a log. Per the hook contract, stderr from a hook that
#   exits 0 goes to the debug log and is never shown; but on exit 2 Claude Code turns the
#   ACCUMULATED stderr into the blocking message the model reads. So every unconditional
#   line printed on the success path is invisible right up until something blocks, and
#   then it becomes padding wrapped around the one instruction that mattered.
#   Hence two channels, and nothing is ever lost:
#     note   -> $LOG only (plus stderr when CLAUDE_STOP_VERBOSE=1)
#     emit   -> $LOG and stderr; reserved for what a human or the model must act on
#   $LOG always receives the full firehose, including every check's complete output.

set -uo pipefail

cd "${CLAUDE_PROJECT_DIR:-.}"

PAYLOAD=$(cat 2>/dev/null || echo '{}')

# --- CI result file (consumed by stop-post.d/95-wind-down.sh) + the full-firehose log ---
. "$HOME/.config/shared-hooks/project-name.sh"
PROJ=$(resolve_project_name "${CLAUDE_PROJECT_DIR:-$PWD}")
DATE=$(date +%Y-%m-%d)
CACHE_DIR="${XDG_CACHE_HOME:-$HOME/.cache}/claude-stop-hook"
# Keyed by the Stop payload's session id. Keyed by project and day, two sessions in one
# project shared a file, so one session's FAIL deferred another's wind-down and one
# session's SKIPPED hid another's FAIL from it. project-day stays only for a payload
# with no id.
SID=""
command -v jq >/dev/null 2>&1 && SID=$(printf '%s' "$PAYLOAD" | jq -r '.session_id // empty' 2>/dev/null)
export CI_RESULT_FILE="$CACHE_DIR/ci-result-${SID:-${PROJ}-${DATE}}.txt"
# The checks run with no stdin, so the session id reaches them here (10-git-workflow.sh).
export STOP_SESSION_ID="$SID"
LOG="$CACHE_DIR/last-stop-${PROJ}.log"
mkdir -p "$CACHE_DIR" 2>/dev/null || true
# One ci-result file per session, and nothing else ever deletes them.
find "$CACHE_DIR" -maxdepth 1 -name 'ci-result-*.txt' -mtime +7 -delete 2>/dev/null || true

VERBOSE="${CLAUDE_STOP_VERBOSE:-0}"
# Lines of a failing check's output to replay inline. The tail, not the head: bats, cargo
# and the linters all put their summary last. The rest stays one `cat "$LOG"` away.
REPLAY_LINES="${CLAUDE_STOP_REPLAY_LINES:-40}"
# Guard per check (seconds). A hung check would otherwise run until Claude Code kills the
# whole hook, and the post phase (session register, wind-down) would never run.
# The number is hook.stop.TIMEOUT (settings_get); with the registry unreadable there is no guard (0).
# The settings lib is sourced by its stowed path, as project-name.sh is: it holds each script's switch,
# hook.<name>.MODE, and an unreadable one runs every script (script_mode).
# shellcheck source=/dev/null
. "$HOME/.local/lib/settings.sh" 2>/dev/null || { hook_mode() { echo deny; }; settings_get() { :; }; hook_report() { :; }; }
CHECK_TIMEOUT="${CLAUDE_STOP_CHECK_TIMEOUT:-$(settings_get hook.stop.TIMEOUT 2>/dev/null)}"
TIMEOUT_UNREAD=""
[[ "$CHECK_TIMEOUT" =~ ^[0-9]+$ ]] || { CHECK_TIMEOUT=0; TIMEOUT_UNREAD=1; }

note() {
  printf '%s\n' "$*" >>"$LOG" 2>/dev/null || true
  [ "$VERBOSE" = "1" ] && printf '%s\n' "$*" >&2
  return 0
}
[ -z "$TIMEOUT_UNREAD" ] || note "pre-stop-checks: hook.stop.TIMEOUT is unreadable, so no per-check timeout"

# script_mode FILE -> deny, report or off for the stop script FILE: its name less the NN- prefix and
# .sh, as hook.<name>.MODE (10-git-workflow.sh is hook.git-workflow.MODE). Off skips it; report runs it
# and logs the block it would have made (hook_report) instead of making it. The old off switch, chmod -x,
# is gone: bash runs a file whatever its mode.
script_mode() {
  local n
  n=$(basename "$1" .sh)
  hook_mode "${n#[0-9][0-9]-}"
}

emit() {
  printf '%s\n' "$*" >>"$LOG" 2>/dev/null || true
  printf '%s\n' "$*" >&2
}

# --- Phase 0: loop guard (before the log is truncated, so the blocking run's log survives) ---
# A Stop after one that blocked this turn never blocks again. When this session armed /wind-down,
# though, it is the last Stop of the turn, so it still runs the checks for a fresh verdict and then
# 95-wind-down alone (ARMED_RETRY): the request otherwise kept the blocked run's FAIL and waited for
# a Stop that never came (home-config-agent-40 and -44, 2026-11-17).
ARMED_RETRY=""
# shellcheck source=/dev/null
. "$HOME/.local/lib/agent-store.sh" 2>/dev/null
SPIN_DIR="$(declare -F store_dir >/dev/null && store_dir spin-down)" ||
  note "pre-stop-checks: no spin-down store (~/.local/lib/agent-store.sh), so an armed wind-down is not seen"
if command -v jq >/dev/null 2>&1 \
   && [ "$(echo "$PAYLOAD" | jq -r '.stop_hook_active // false' 2>/dev/null)" = "true" ]; then
  if [ -n "$SID" ] && [ -n "$SPIN_DIR" ] && [ -f "$SPIN_DIR/$SID.request" ] && [ "${1:-}" != --checks-only ]; then
    ARMED_RETRY=1
    note "pre-stop-checks: loop guard - blocked once this turn, wind-down armed: verdict only"
  else
    note "pre-stop-checks: loop guard - already blocked once this turn, exiting clean"
    exit 0
  fi
fi

[ -n "$ARMED_RETRY" ] || : >"$LOG" 2>/dev/null || true
note "=== stop-hook $(date -Is) proj=$PROJ cwd=$PWD ==="

write_result() {
  { echo "status=$1"; echo "note=$2"; echo "ts=$(date +%s)"; } > "$CI_RESULT_FILE" 2>/dev/null || true
}

SELF=$(readlink -f "$0" 2>/dev/null || echo "$0")
HOOK_DIR="$(dirname "$SELF")"
CHECKS_DIR="$HOOK_DIR/stop-checks.d"
POST_DIR="$HOOK_DIR/stop-post.d"
[ "${1:-}" != --checks-only ] || POST_DIR=""   # run_post finds no dir and runs nothing

# --- run_post: sequential, stdout/stderr passed through. Returns max exit code. ---
# A post script that blocks this Stop (exit 2, or a "decision": "block" on stdout and exit 0, as 88
# does) holds the teardown on it: the model was just told to act, an ask to file, and firing
# would close the window under it. The Stop after it is the armed retry, which fires on its own
# fresh verdict, as 88 blocks only once a turn. Stdout goes through a file, not $(...), so a
# background child holding the pipe cannot stall the hook.
run_post() {
  local dir="$1" worst=0 rc out blocked="" decided="" mode
  [ -d "$dir" ] || return 0
  out=$(mktemp "$CACHE_DIR/post-out.XXXXXX" 2>/dev/null) || out=""
  for s in "$dir"/*.sh; do
    [ -e "$s" ] || continue
    mode=$(script_mode "$s")
    [ "$mode" != off ] || continue
    if [ "${s##*/}" = 95-wind-down.sh ]; then
      [ -z "$blocked" ] || { note "wind-down held: a post script blocked this Stop"; continue; }
    else
      # The armed retry fires the teardown only; the rest ran on the Stop that blocked.
      [ -z "$ARMED_RETRY" ] || continue
    fi
    # Forward original stdin (the JSON payload) so post-checks can see stop_hook_active
    if [ -n "$out" ]; then
      bash "$s" < <(printf '%s' "$PAYLOAD") >"$out"
      rc=$?
      if [ "$mode" = report ] && { [ "$rc" -ge 2 ] || grep -q '"decision": *"block"' "$out"; }; then
        hook_report "$(basename "$s" .sh | sed 's/^[0-9][0-9]-//')" "exit $rc: $(head -c 300 "$out")"
        : >"$out"; rc=0
      fi
      # One decision per Stop: Claude Code parses stdout as one JSON document, so a second block
      # printed after the first (86 and 89 both block a coordinator on an expired Monitor) would
      # void both. Its script still ran; its text goes to the log.
      if grep -q '"decision": *"block"' "$out"; then
        blocked=1
        if [ -n "$decided" ]; then note "${s##*/} also blocked; the first block stands: $(head -c 300 "$out")"; else cat "$out"; decided=1; fi
      else
        cat "$out"
      fi
    else
      bash "$s" < <(printf '%s' "$PAYLOAD")
      rc=$?
      if [ "$mode" = report ] && [ "$rc" -ge 2 ]; then
        hook_report "$(basename "$s" .sh | sed 's/^[0-9][0-9]-//')" "exit $rc"
        rc=0
      fi
    fi
    [ "$rc" -lt 2 ] || blocked=1
    [ "$rc" -gt "$worst" ] && worst=$rc
  done
  [ -z "$out" ] || rm -f "$out"
  return "$worst"
}


# SessionStart owns the baseline. A session without one cannot attribute old dirt.
# Export the same path list to content checks so their selectors cannot widen it again.
if [ -n "$SID" ]; then
  export STOP_CHANGED_FILES
  if ! STOP_CHANGED_FILES=$(python3 "$HOME/.config/shared-hooks/stop-session-changes.py" changed "$PWD" "$SID" 2>/dev/null); then
    write_result "SKIPPED" "session baseline unavailable"
    run_post "$POST_DIR"
    exit $?
  fi
  if [ -z "$STOP_CHANGED_FILES" ]; then
    write_result "SKIPPED" "no session changes"
    run_post "$POST_DIR"
    exit $?
  fi
elif git rev-parse --git-dir >/dev/null 2>&1 \
   && git diff --quiet HEAD 2>/dev/null \
   && git diff --cached --quiet 2>/dev/null; then
  write_result "SKIPPED" "no local changes"
  run_post "$POST_DIR"
  exit $?
fi

# --- unchanged-since-last-pass early exit ---
# A tree left dirty across turns would otherwise re-run cargo/turbo/bats on every Stop,
# including Q&A turns that touched nothing. The fingerprint is HEAD plus every changed or
# untracked path with its size and mtime, plus the check scripts themselves and their modes; an edit moves
# the mtime, and stat is cheap where hashing a Unity tree's untracked binaries is not.
# Empty output means "cannot tell" (no GNU stat / sha256sum), and the checks run.
dirty_fingerprint() {
  local head
  command -v sha256sum >/dev/null 2>&1 && stat -c %s / >/dev/null 2>&1 || return 0
  head=$(git rev-parse HEAD 2>/dev/null) || return 0
  {
    echo "$head"
    printf '%s\n' "${STOP_CHANGED_FILES:-}"
    git diff HEAD --name-status 2>/dev/null
    { git diff HEAD --name-only -z; git ls-files --others --exclude-standard -z; } 2>/dev/null \
      | xargs -0 -r stat -c '%n %s %y' 2>/dev/null
    # each check's mode too: a pass under report or off must not stand for a deny run once the mode flips
    for s in "$CHECKS_DIR"/*.sh; do [ -f "$s" ] && { stat -c '%n %s %y' "$s"; script_mode "$s"; }; done
  } | sha256sum | cut -d' ' -f1
}

FP=""
FP_FILE=""
if git rev-parse --git-dir >/dev/null 2>&1; then
  FP=$(dirty_fingerprint)
  FP_FILE="$CACHE_DIR/pass-fp-${SID:-legacy}-$(git rev-parse --show-toplevel 2>/dev/null | sha256sum 2>/dev/null | cut -c1-16).txt"
  find "$CACHE_DIR" -maxdepth 1 -name 'pass-fp-*.txt' -mtime +7 -delete 2>/dev/null || true
  if [ -n "$FP" ] && [ "$(cat "$FP_FILE" 2>/dev/null)" = "$FP" ]; then
    note "worktree: dirty but unchanged since the last passing run"
    write_result "SKIPPED" "unchanged since last pass"
    run_post "$POST_DIR"
    exit $?
  fi
fi

# --- Informational: uncommitted/untracked state. Gates nothing, so it is log-only.
# "Uncommitted changes" is tautological here anyway: the clean-tree early-exit above is
# the only way past this point, so reaching it already means the tree is dirty. ---
if git rev-parse --git-dir >/dev/null 2>&1; then
  note "worktree: dirty (may be pre-existing)"
  UNTRACKED=$(git ls-files --others --exclude-standard 2>/dev/null | awk 'NR<=5')
  [ -n "$UNTRACKED" ] && note "untracked:" && note "$UNTRACKED"
fi

# --- Phase 1: parallel content checks ---
note "=== Running stop-hook checks in parallel ==="

OUT_DIR=$(mktemp -d)
trap 'rm -rf "$OUT_DIR"' EXIT

# Assigned empty, not merely declared: under `set -u` this bash throws "unbound variable"
# on ${#pids[@]} for a declared-but-unassigned array, so an empty stop-checks.d killed the
# hook on line 1 of the tally instead of reaching its "no executable checks" branch.
declare -a pids=() names=() modes=()
if [ -d "$CHECKS_DIR" ]; then
  for s in "$CHECKS_DIR"/*.sh; do
    [ -e "$s" ] || continue
    mode=$(script_mode "$s")
    [ "$mode" != off ] || continue
    name=$(basename "$s" .sh)
    modes+=("$mode")
    timeout "$CHECK_TIMEOUT" bash "$s" >"$OUT_DIR/$name.out" 2>"$OUT_DIR/$name.err" &
    pids+=("$!")
    names+=("$name")
  done
fi

CONTENT_BLOCKED=0
WARNED=0
TIMED_OUT=0
declare -a notes=()

# replay <name> <sink>
# Full output always lands in $LOG. `sink` decides what reaches stderr: the last
# $REPLAY_LINES lines, with a pointer to $LOG when there was more than that.
replay() {
  local name="$1" sink="$2" combined total
  combined=$(cat "$OUT_DIR/$name.out" "$OUT_DIR/$name.err" 2>/dev/null)
  [ -n "$combined" ] || return 0
  printf '%s\n' "$combined" >>"$LOG" 2>/dev/null || true
  [ "$sink" = "note" ] && return 0
  total=$(printf '%s\n' "$combined" | wc -l)
  if [ "$total" -gt "$REPLAY_LINES" ]; then
    printf '%s\n' "$combined" | tail -n "$REPLAY_LINES" >&2
    printf '... %s earlier lines: %s\n' "$((total - REPLAY_LINES))" "$LOG" >&2
  else
    printf '%s\n' "$combined" >&2
  fi
}

if [ "${#pids[@]}" -eq 0 ]; then
  write_result "SKIPPED" "no checks to run"
else
  for i in "${!pids[@]}"; do
    wait "${pids[$i]}"
    rc=$?
    name="${names[$i]}"
    # only an exit that would have blocked is logged and let through: a warn (1) and a timeout (124) keep their own paths
    if [ "${modes[$i]}" = report ] && [ "$rc" -ne 0 ] && [ "$rc" -ne 1 ] && [ "$rc" -ne 124 ]; then
      hook_report "${name#[0-9][0-9]-}" "exit $rc: $(head -c 300 "$OUT_DIR/$name.err" "$OUT_DIR/$name.out" 2>/dev/null)"
      rc=0
    fi
    case $rc in
      0) ;;
      # A warn does not block, so its stderr would be discarded by the hook contract
      # anyway -- until some LATER check blocks, at which point it joins the blocking
      # message as padding. Log-only is what it already effectively was.
      1)
        WARNED=1
        note "[WARN] $name"
        replay "$name" note
        notes+=("$name=warn")
        ;;
      124)
        TIMED_OUT=1
        # A timeout is incomplete, not a failure. Preserve failures already printed
        # by test runners before they were killed (including TAP's "not ok").
        if grep -qE '^(not ok [0-9]+|FAIL(ED)?([ :]|$)|error:)' "$OUT_DIR/$name.out" "$OUT_DIR/$name.err"; then
          CONTENT_BLOCKED=1
          emit "[FAIL] $name (failures before timeout after ${CHECK_TIMEOUT}s)"
          replay "$name" emit
        else
          note "[WARN] $name (timed out after ${CHECK_TIMEOUT}s; result unknown)"
          replay "$name" note
        fi
        notes+=("$name=timeout")
        ;;
      *)
        CONTENT_BLOCKED=1
        emit "[FAIL] $name (exit $rc)"
        replay "$name" emit
        notes+=("$name=fail")
        ;;
    esac
  done

  # No closing banner on any path: [FAIL] already said it, and on the two quiet paths
  # a banner is the whole problem this policy exists to remove.
  if [ $CONTENT_BLOCKED -eq 1 ]; then
    note "=== Stop-hook checks FAILED ==="
    write_result "FAIL" "$(IFS=,; echo "${notes[*]}")"
  elif [ $TIMED_OUT -eq 1 ]; then
    write_result "SKIPPED" "$(IFS=,; echo "${notes[*]}")"
  elif [ $WARNED -eq 1 ]; then
    write_result "PASS" "advisory: $(IFS=,; echo "${notes[*]}")"
    note "=== All stop-hook checks passed (with warnings) ==="
  else
    write_result "PASS" "all checks passed"
    note "=== All stop-hook checks passed ==="
  fi
  # Only a pass is remembered, so a FAIL or timeout always runs again next Stop.
  if [ $CONTENT_BLOCKED -eq 0 ] && [ $TIMED_OUT -eq 0 ] && [ -n "$FP" ]; then
    printf '%s\n' "$FP" > "$FP_FILE" 2>/dev/null || true
  fi
fi

# --- Phase 2: post-d (register, plans, wind-down) - runs after PASS or FAIL ---
run_post "$POST_DIR"
POST_RC=$?

# --- Phase 3: aggregated exit ---
# The armed retry is still the loop guard's Stop: it never blocks.
[ -z "$ARMED_RETRY" ] || exit 0
# gate: hook-pre-stop-checks
if [ $CONTENT_BLOCKED -eq 1 ]; then exit 2; fi
[ "$POST_RC" -gt 1 ] && exit "$POST_RC"
exit 0

# shellcheck shell=bash
# This file is SOURCED, never executed, so it carries a shell directive rather
# than a shebang (SC2148).
#
# agent-proof.sh — did the headless agent actually DO anything?
#
# Source this from an agentctl wrapper. It answers the one question systemd
# cannot: a headless `claude --print` exits 0 whether it did the whole job or
# politely declined and wrote nothing, so `Result=success` is not evidence of
# work. Two separate multi-week outages on this box came from trusting it:
#
#   * agentctl-dream ran 150 consecutive no-op sweeps (2026-07-09 .. 07-25).
#     settings.json set "defaultMode": "plan", the headless run inherited it,
#     and the agent wrote a plan file asking for approval nobody was there to
#     give. Seventeen nights of memory consolidation were lost silently.
#   * agentctl-nightly-sync repeated it from 2026-07-22, writing zero mem0
#     entries for six nights. The guard had been added to dream but not here.
#
# dream grew an artifact-watermark guard in response; this is that idea lifted
# out so every runner gets it, plus the plan-mode detector the outage taught us
# to look for. The verdict is written where a reader can see it, because an
# outcome nobody surfaces is the failure mode all over again.
#
# Usage:
#   source "$HOME/.local/lib/agent-proof.sh"
#   proof_watch "$dreams_md" "$staging_json"      # BEFORE the run
#   ... run the agent, tee its output to $LOG ...
#   proof_verdict "$LOG" "$rc"                    # -> one of AGENT_VERDICTS
#   proof_why "<reason>"                          # each reason a failure has
#   proof_report nightly-sync "$verdict"          # -> last-outcome file
#
# proof_verdict exits non-zero on FAILED and STALLED so a wrapper can `|| exit 1`
# and let systemd record the failure, which is what turns the fleet row red.

# The one verdict vocabulary. Every last-outcome on the fleet is one of these, plus
# the engine's transient PENDING (agentctl seeds it at start and promotes it to
# STALLED if the runner never reports). Readers match on these words, so a runner
# inventing its own (it happened: FAILED existed in one runner and no reader's
# trip list) is refused by proof_report below.
#   WORKED   the run changed what it was meant to change
#   NOOP     nothing to do, and the run said so
#   BLOCKED  the run had work it could not do: it posted a pending ask, or a gate held
#            runnable work (fleet-dispatch). A warning on every dashboard, never a page.
#   FAILED   the run errored: the harness or a step it needs exited non-zero
#   STALLED  exit 0 but no work and no NOOP marker, or a plan instead of work
AGENT_VERDICTS='WORKED NOOP BLOCKED FAILED STALLED'
# The classes every reader acts on, each a line hub-core's fleet.rs (word_ok) reads too: a bad
# verdict fails a dashboard and counts toward bad_streak, a waiting one is a warning and never a
# page, and every other verdict is ok.
AGENT_VERDICTS_BAD='FAILED STALLED'
AGENT_VERDICTS_WAIT='BLOCKED'
# AGENT_VERDICT_JQ: the jq defs a reader classes a verdict by, prepended to its program:
# `verdict_class` -> "bad", "wait", "ok", null for a word that is no verdict (the engine's PENDING);
# `verdicts_flagged` -> the bad then the waiting words, in that order, for a summary that counts them.
AGENT_VERDICT_JQ="def verdict_class: . as \$w | if (\"$AGENT_VERDICTS_BAD\" | split(\" \") | any(. == \$w)) then \"bad\"
  elif (\"$AGENT_VERDICTS_WAIT\" | split(\" \") | any(. == \$w)) then \"wait\"
  elif (\"$AGENT_VERDICTS\" | split(\" \") | any(. == \$w)) then \"ok\" else null end;
def verdicts_flagged: \"$AGENT_VERDICTS_BAD $AGENT_VERDICTS_WAIT\" | split(\" \");
"

# ask_root and ask_open: proof_blocked reads the ask store through them.
# shellcheck source=ask-store.sh
. "$(dirname "$(readlink -f "${BASH_SOURCE[0]}")")/ask-store.sh"

# Phrases that mean the model produced a PLAN instead of doing the work. This is
# the signature of the plan-mode regression, and it is definitive: a headless run
# with no human present has nobody to approve anything.
: "${AGENT_PROOF_STALL_RE:=ExitPlanMode|ready for your approval|the plan above|awaiting your approval|would you like me to proceed}"

# Phrases a wrapper's prompt instructs the agent to emit when there was
# legitimately nothing to do. Override per wrapper. Without an explicit marker a
# run that changed nothing counts as STALLED, not NOOP — "silence" must not be
# allowed to read as "healthy", which is the whole point of this file.
: "${AGENT_PROOF_NOOP_RE:=no new facts|nothing to capture|nothing met the bar|no new material|nothing to promote}"

_AGENT_PROOF_PRE=""
_AGENT_PROOF_T0=""
_AGENT_PROOF_WHY=()
# How many distinct reasons one outcome line carries; the rest are counted.
: "${AGENT_PROOF_WHY_MAX:=3}"

# proof_why REASON - record why this pass failed, stalled or was blocked, in a few plain words.
# The one way a runner gives a reason: proof_report carries every distinct one given since the
# last report. Call it in the runner's own shell, not inside $( ), where it would be lost.
proof_why() {
  local r="$*" x
  [ -n "$r" ] || return 0
  for x in "${_AGENT_PROOF_WHY[@]}"; do [ "$x" = "$r" ] && return 0; done
  _AGENT_PROOF_WHY+=("$r")
}

# proof_reasons - the reasons given since the last report as one line, the distinct ones up to
# AGENT_PROOF_WHY_MAX and the rest counted. proof_report clears them, so call it before that.
proof_reasons() {
  local why="" i
  for ((i = 0; i < ${#_AGENT_PROOF_WHY[@]} && i < AGENT_PROOF_WHY_MAX; i++)); do
    why+="${why:+; }${_AGENT_PROOF_WHY[i]}"
  done
  [ "${#_AGENT_PROOF_WHY[@]}" -le "$AGENT_PROOF_WHY_MAX" ] || why+=" (+$((${#_AGENT_PROOF_WHY[@]} - AGENT_PROOF_WHY_MAX)) more)"
  printf '%s' "$why"
}

# proof_watch FILE... — record a fingerprint of each artifact before the run.
# mtime AND size: two writes inside the same second are common for small files,
# and mtime alone would call that "unchanged".
proof_watch() {
  local f
  _AGENT_PROOF_PRE=""
  _AGENT_PROOF_T0="$(date +%s)"
  for f in "$@"; do
    _AGENT_PROOF_PRE+="$f=$(stat -c '%Y:%s' "$f" 2>/dev/null || echo 0:0)"$'\n'
  done
}

# proof_mark FILE / proof_restore FILE: keep proof_watch's fingerprint across processes, for a
# runner that starts the agent in one run and scores it in a later one (fleet-shepherd's tmux pass).
proof_mark() { printf '%s\n%s' "$_AGENT_PROOF_T0" "$_AGENT_PROOF_PRE" > "$1"; }
proof_restore() {
  [ -r "$1" ] || return 1
  _AGENT_PROOF_T0="$(head -n 1 "$1")"
  _AGENT_PROOF_PRE="$(tail -n +2 "$1")"
}

# proof_changed - 0 if any watched artifact changed since proof_watch.
proof_changed() {
  local line f pre now
  while IFS= read -r line; do
    [ -n "$line" ] || continue
    f="${line%%=*}"; pre="${line#*=}"
    now="$(stat -c '%Y:%s' "$f" 2>/dev/null || echo 0:0)"
    [ "$now" != "$pre" ] && return 0
  done <<< "$_AGENT_PROOF_PRE"
  return 1
}

# proof_blocked — 0 if this runner posted a still-pending ask since proof_watch.
# Matched on the ask's `agent:` field, which agent-ask fills from $AGENTCTL_NAME, so a
# concurrent session's ask in the same window cannot make this runner read BLOCKED.
proof_blocked() {
  local name="${AGENTCTL_NAME:-}" root f
  root="$(ask_root)"
  [ -n "$name" ] && [ -n "$_AGENT_PROOF_T0" ] && [ -d "$root" ] || return 1
  while IFS= read -r f; do
    [ "$(stat -c %Y "$f" 2>/dev/null || echo 0)" -ge "$_AGENT_PROOF_T0" ] || continue
    grep -qx "agent: $name" "$f" && ask_open "$f" && return 0
  done < <(find "$root" -mindepth 2 -maxdepth 2 -name '*.md' 2>/dev/null)
  return 1
}

# proof_verdict [LOGFILE] [RC] — echo one of AGENT_VERDICTS; non-zero on FAILED/STALLED.
#
# Order matters:
#   1. A non-zero exit is FAILED before anything else looks at the run. Without the rc,
#      a run that died on `Error: Reached max turns` after touching a watched file
#      scored WORKED (reproduced 2026-09-06).
#   2. The plan-mode check beats a changed artifact, because a plan-mode run does write a
#      file (the plan) and would otherwise be scored as real work - exactly how the dream
#      outage stayed invisible.
#   3. BLOCKED beats WORKED: a run that did half its job and then asked is waiting on a
#      human, and that is the fact a reader needs.
proof_verdict() {
  local log="${1:-}" rc="${2:-0}"
  if [ "$rc" != 0 ]; then echo FAILED; return 1; fi
  if [ -n "$log" ] && [ -r "$log" ] && grep -qiE "$AGENT_PROOF_STALL_RE" "$log"; then
    echo STALLED; return 1
  fi
  if proof_blocked; then echo BLOCKED; return 0; fi
  if proof_changed; then echo WORKED; return 0; fi
  if [ -n "$log" ] && [ -r "$log" ] && grep -qiE "$AGENT_PROOF_NOOP_RE" "$log"; then
    echo NOOP; return 0
  fi
  echo STALLED; return 1
}

# proof_report NAME VERDICT [DETAIL] — publish the verdict where readers look.
# fleet.sh and the drift/liveness watches read last-outcome; the activity log is
# what `agentctl status <name>` tails.
# Both names resolve to the one state dir, in the same precedence agentctl uses.
# The two used to disagree - agentctl wrote via $AGENTCTL_STATE (exported by the
# unit) while this read via $AGENTCTL_STATE_DIR - so a run that set only one of
# them had its verdict written somewhere the reader never looked, and both halves
# reported success. Keep this expression identical to .local/bin/agentctl's.
proof_state_dir() {
  printf '%s' "${AGENTCTL_STATE_DIR:-${AGENTCTL_STATE:-$HOME/.local/state/agentctl}}"
}

# A FAILED, STALLED or BLOCKED line ends `why: <reasons>` from proof_why, or `why: unrecorded`
# when the runner gave none: a missing reason is a counted defect (fleet-bench
# failed_unexplained), never silence. The reasons are cleared for the next pass.
proof_report() {
  local name="$1" verdict="$2" detail="${3:-}" why=""
  local dir="$(proof_state_dir)/$name"
  # A word outside the vocabulary is a caller bug. Record it as FAILED, loudly, rather
  # than store a value no reader's trip list knows (a runner's free-text FAILED once sat
  # invisible to fleet-liveness for exactly this reason).
  case " $AGENT_VERDICTS " in
    *" $verdict "*) ;;
    *) proof_why "invalid verdict '$verdict'"; verdict=FAILED ;;
  esac
  case "$verdict" in
    FAILED|STALLED|BLOCKED)
      why="$(proof_reasons)"
      detail+="${detail:+ }why: ${why:-unrecorded}"
      ;;
  esac
  _AGENT_PROOF_WHY=()
  mkdir -p "$dir" 2>/dev/null || return 0
  # The bad streak: bad_streak counts the FAILED and STALLED reports in a row, and a WORKED or NOOP
  # ends it. fleet-liveness pages on a streak, not one pass, because last-outcome changes only on the
  # runner's next pass: a daily runner whose fix merged stayed red for 12h with the fault already
  # gone (#3686, ar-7123). Every report is a pass: a persistent runner reports once per sweep inside
  # one unit run (agentctl-inbox-triage --watch), with no PENDING seed between, and a runner that
  # reports bad twice in one pass pages on that pass, as before the count. A BLOCKED pass did no work,
  # so it says nothing about the fault and leaves the count as it is. Written before last-outcome, so
  # a reader never sees a new bad verdict without its count. PROOF_BAD_STREAK=<n> sets the count
  # instead: agentctl-steps passes its longest bad step's, since a fault lives in a step.
  case "$verdict" in
    FAILED|STALLED)
      local streak
      if [[ "${PROOF_BAD_STREAK:-}" =~ ^[1-9][0-9]*$ ]]; then
        streak="$PROOF_BAD_STREAK"
      else
        proof_streak_carry "$name"
        streak="$(cat "$dir/bad_streak" 2>/dev/null)" || streak=0
        [[ "$streak" =~ ^[0-9]+$ ]] || streak=0
        streak=$((streak + 1))
      fi
      printf '%s' "$streak" > "$dir/bad_streak" 2>/dev/null || true ;;
    BLOCKED) ;;
    *) rm -f "$dir/bad_streak" ;;
  esac
  printf '%s' "$verdict" > "$dir/last-outcome" 2>/dev/null || true
  # The standing hold: held_since is the first BLOCKED pass of an unbroken run, held_why the latest
  # one's reason. A hold says passes are stopped, so a WORKED pass ends the run whatever gate it went
  # past (a floor start included: one kept a 9h Stopped line through 43 starts, ar-4387), and a NOOP
  # ends it unless it never read the gates (PROOF_HELD_KEEP=1). FAILED and STALLED leave it: they say
  # nothing about the gate. proof_unhold ends a hold from outside a pass (a gate that let one through,
  # a kick's start: proof_hold_end). Readers: fleet-dispatch stopped and stats, Sessions' Runners (hub-core fleet.rs).
  case "$verdict" in
    BLOCKED)
      [ -s "$dir/held_since" ] || date +%s > "$dir/held_since" 2>/dev/null
      printf '%s' "${why:-unrecorded}" > "$dir/held_why" 2>/dev/null || true ;;
    WORKED) proof_hold_end "$name" ;;
    NOOP) [ "${PROOF_HELD_KEEP:-0}" = 1 ] || proof_hold_end "$name" ;;
  esac
  printf '[%s] outcome=%s %s\n' "$(date -Is)" "$verdict" "$detail" >> "$dir/activity.log" 2>/dev/null || true
}

# proof_streak_carry NAME - a FAILED or STALLED last-outcome with no bad_streak beside it was written
# before the count existed (or by a writer other than proof_report): it is at least one bad pass, so
# the carry records 1 and the next bad one makes a streak of 2 (until then fleet-liveness pages the
# uncounted verdict, failing closed). Callers: proof_report, and every writer of a pass's PENDING seed
# (agentctl's start, agentctl-steps), the last point that can read the old verdict.
proof_streak_carry() {
  local dir
  dir="$(proof_state_dir)/$1"
  [ -e "$dir/bad_streak" ] && return 0
  case "$(cat "$dir/last-outcome" 2>/dev/null)" in
    FAILED|STALLED) printf '1' > "$dir/bad_streak" 2>/dev/null || true ;;
  esac
  return 0
}

# proof_hold_end NAME - NAME's standing hold is over, whatever its reason: NAME started work, under its
# own outcome or another's (a fleet-dispatch kick). A hold says NAME is stopped, and a start disproves it.
proof_hold_end() {
  local dir="$(proof_state_dir)/$1"
  rm -f "$dir/held_since" "$dir/held_why"
}

# proof_unhold NAME WHY - the gate that held NAME let a pass through, so a standing hold whose
# reasons (proof_report joins them with "; ") include WHY is over. A hold for another reason is
# left to its own gate. A called runner needs this: a call that succeeds writes no outcome line,
# so no WORKED pass would ever end its budget hold.
proof_unhold() {
  local dir="$(proof_state_dir)/$1" held
  held="$(cat "$dir/held_why" 2>/dev/null)" || return 0
  case "; $held; " in
    *"; $2; "* | *"; $2 (+"*) rm -f "$dir/held_since" "$dir/held_why" ;;
  esac
  return 0
}

# proof_outcome NAME VERDICT WORDS - for a runner whose one line of words is its reason when the
# pass failed, stalled or was blocked, and its summary otherwise.
proof_outcome() {
  case "$2" in
    FAILED|STALLED|BLOCKED) proof_why "${3:-}"; proof_report "$1" "$2" ;;
    *) proof_report "$1" "$2" "${3:-}" ;;
  esac
}

# proof_start_args NAME - the arguments the start of runner NAME carried (`agentctl start NAME -- args`),
# one a line on stdout; nothing when it carried none. The file stays until the run's stop report removes it,
# so a restart of the same run reads the same arguments. Use: mapfile -t args < <(proof_start_args "$NAME").
proof_start_args() {
  cat "$(proof_state_dir)/$1/args" 2>/dev/null
  return 0
}

# proof_runner_outcome VERDICT WORDS - proof_outcome for the runner this pass runs as
# ($AGENTCTL_NAME, exported into every unit); outside agentctl it does nothing. For a tool that
# is also run by hand: under agentctl a pass that declares no outcome is promoted to STALLED,
# which trips fleet-liveness.
proof_runner_outcome() {
  [ -z "${AGENTCTL_NAME:-}" ] || proof_outcome "$AGENTCTL_NAME" "$1" "${2:-}"
}

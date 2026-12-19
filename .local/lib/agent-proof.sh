# shellcheck shell=bash
# This file is SOURCED, never executed, so it carries a shell directive rather
# than a shebang (SC2148).
#
# agent-proof.sh - did the headless agent actually DO anything?
#
# A headless `claude --print` exits 0 whether it did the whole job or wrote a
# plan nobody was there to approve, so `Result=success` is not evidence of work
# (dream ran 150 no-op sweeps in 2026-07, nightly-sync six nights). The verdict
# and outcome logic lives in Rust, .local/src/fleet/src/proof.rs; these
# functions are thin wrappers over `agent-core proof <verb>`, which a runner
# finds on PATH. The watch and the reasons stay in the runner's shell and are
# handed to each call.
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

_AGENT_PROOF_PRE=""
_AGENT_PROOF_T0=""
_AGENT_PROOF_WHY=()

# _proof_core VERB ARGS... - one `agent-core proof` call. The variables it reads are passed by
# name, so a runner's unexported setting (PROOF_BAD_STREAK=3 in its own shell) still reaches it.
# A checkout with no release build has a dangling .local/bin/agent-core: say so and return 127.
_proof_core() {
  command -v agent-core >/dev/null || {
    echo "agent-proof: agent-core is not on PATH; build it: cargo build --release --features front --manifest-path ~/.dotfiles/.local/src/fleet/Cargo.toml" >&2
    return 127
  }
  AGENTCTL_STATE_DIR="${AGENTCTL_STATE_DIR-}" AGENTCTL_STATE="${AGENTCTL_STATE-}" \
    AGENTCTL_NAME="${AGENTCTL_NAME-}" PROOF_BAD_STREAK="${PROOF_BAD_STREAK-}" \
    PROOF_HELD_KEEP="${PROOF_HELD_KEEP-}" AGENT_ASK_ROOT="${AGENT_ASK_ROOT-}" \
    agent-core proof "$@"
}

# proof_why REASON - record why this pass failed, stalled or was blocked, in a few plain words.
# The one way a runner gives a reason: proof_report carries every distinct one given since the
# last report. Call it in the runner's own shell, not inside $( ), where it would be lost.
proof_why() {
  local r="$*" x
  [ -n "$r" ] || return 0
  for x in "${_AGENT_PROOF_WHY[@]}"; do [ "$x" = "$r" ] && return 0; done
  _AGENT_PROOF_WHY+=("$r")
}

# proof_reasons - the reasons given since the last report as one line, the first few distinct
# ones and the rest counted. proof_report clears them, so call it before that.
proof_reasons() { _proof_core reasons "${_AGENT_PROOF_WHY[@]}"; }

# proof_watch FILE... - record a fingerprint (mtime and size) of each artifact before the run:
# agent-core prints T0, a newline, then one FILE=mtime:size line each.
proof_watch() {
  local out
  _AGENT_PROOF_T0="" _AGENT_PROOF_PRE=""
  out="$(_proof_core watch "$@")" || return
  _AGENT_PROOF_T0="${out%%$'\n'*}"
  [[ "$out" == *$'\n'* ]] && _AGENT_PROOF_PRE="${out#*$'\n'}"
  return 0
}

# proof_changed - 0 if any watched artifact changed since proof_watch.
proof_changed() { _proof_core changed "$_AGENT_PROOF_T0" "$_AGENT_PROOF_PRE"; }

# proof_verdict [LOGFILE] [RC] - echo one of AGENT_VERDICTS; non-zero on FAILED/STALLED.
# The order (FAILED, plan-mode STALLED, BLOCKED, WORKED, NOOP, STALLED) and why: Watch::verdict.
proof_verdict() { _proof_core verdict "${1:-}" "${2:-0}" "$_AGENT_PROOF_T0" "$_AGENT_PROOF_PRE"; }

# proof_state_dir - the one state dir, in the precedence agentctl uses; keep this expression
# identical to .local/bin/agentctl's (they once disagreed, and verdicts went where no reader looked).
proof_state_dir() {
  printf '%s' "${AGENTCTL_STATE_DIR:-${AGENTCTL_STATE:-$HOME/.local/state/agentctl}}"
}

# proof_report NAME VERDICT [DETAIL] - publish the verdict where readers look: last-outcome,
# bad_streak, the standing hold and activity.log (proof::report says what each is for). A FAILED,
# STALLED or BLOCKED line ends `why: <reasons>` from proof_why, or `why: unrecorded`. The reasons
# are cleared for the next pass. This and the other writers below return 0 as their bash bodies
# did, so a caller under set -e is not stopped mid-settle; a failure is on stderr.
proof_report() {
  _proof_core report "$1" "$2" "${3:-}" "${_AGENT_PROOF_WHY[@]}" || true
  _AGENT_PROOF_WHY=()
}

# proof_outcome NAME VERDICT WORDS - for a runner whose one line of words is its reason when the
# pass failed, stalled or was blocked, and its summary otherwise.
proof_outcome() {
  _proof_core outcome "$1" "$2" "${3:-}" "${_AGENT_PROOF_WHY[@]}" || true
  _AGENT_PROOF_WHY=()
}

# proof_streak_carry NAME - count a bad last-outcome written before bad_streak existed as one bad
# pass. Callers: every writer of a pass's PENDING seed (agentctl's start, agentctl-steps).
proof_streak_carry() { _proof_core streak-carry "$1" || true; }

# proof_hold_end NAME - NAME's standing hold is over: NAME started work (a fleet-dispatch kick).
proof_hold_end() { _proof_core hold-end "$1" || true; }

# proof_unhold NAME WHY - the gate that held NAME let a pass through, so a hold whose reasons
# include WHY is over. A called runner needs this: a call that succeeds writes no outcome line.
proof_unhold() { _proof_core unhold "$1" "$2" || true; }

# proof_start_args NAME - the arguments the start of runner NAME carried (`agentctl start NAME --
# args`), one a line. Use: mapfile -t args < <(proof_start_args "$NAME").
proof_start_args() { _proof_core start-args "$1" || true; }

# proof_runner_outcome VERDICT WORDS - proof_outcome for the runner this pass runs as
# ($AGENTCTL_NAME, exported into every unit); outside agentctl it does nothing. For a tool that
# is also run by hand: under agentctl a pass that declares no outcome is promoted to STALLED,
# which trips fleet-liveness.
proof_runner_outcome() {
  [ -z "${AGENTCTL_NAME:-}" ] || proof_outcome "$AGENTCTL_NAME" "$1" "${2:-}"
}

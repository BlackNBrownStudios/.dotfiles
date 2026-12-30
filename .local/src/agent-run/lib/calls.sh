# shellcheck shell=bash
# lib/calls.sh - one line per registered agent call in ~/.local/state/agentctl/calls.jsonl. The
# line is built and appended by `agent-core calls` (.local/src/fleet/src/calls.rs), which reads
# CALLS_RAW_MAX and CALLS_RC_CAPPED from this file.
#
# Written only here: by agentctl-run for a named print call (--agent, or a runner by its
# unit's AGENTCTL_NAME, calls_name), and by calls_session for a runner whose model runs in an
# interactive session instead (the shepherd's passes). lib/budget.sh sums these lines. runs.jsonl is per runner
# pass and written by the unit's stop hook, so a call inside a script (a judge) never had a
# record of its own: no model, no latency, no cost, no prompt version. Field names follow the
# OTel GenAI conventions where one exists (gen_ai.*); full prompt and response text are in
# Langfuse under session_id, so `raw` keeps only the model's final text, capped.
#
# A caller may set AGENTCTL_CALL_ID to link its own record (an ask's judge_call) to this line.

AGENTCTL_CALLS="${AGENTCTL_CALLS:-${XDG_STATE_HOME:-$HOME/.local/state}/agentctl/calls.jsonl}"
# shellcheck disable=SC2034 # read by calls.rs (agent_core::shlib)
CALLS_RAW_MAX=4096
# A call that stopped at its per-call cap (--max-budget-usd; the result's subtype
# error_max_budget_usd) exits this, so a caller can shrink its batch on the code, never on text.
# shellcheck disable=SC2034 # read by its callers and calls.rs (agent_core::shlib)
CALLS_RC_CAPPED=76

# shellcheck source=../../../lib/exit-codes.sh
. "$(dirname "$(readlink -f "${BASH_SOURCE[0]}")")/../../../lib/exit-codes.sh"   # EX_CONFIG, EX_TEMPFAIL

# A call budget_stop refused exits this: it was not made at all.
# shellcheck disable=SC2034 # read by budget.sh and each caller of a named call
EX_BUDGET=$EX_TEMPFAIL
# A call agent_enabled_check refused (runner.<name>.ENABLED is no) exits this, the same code: callers
# read both as "not called".
# shellcheck disable=SC2034 # read by agent.sh
EX_OFF=$EX_TEMPFAIL

# calls_name -> the name a call is recorded (and budgeted) under, empty for a hand run
calls_name() { printf '%s' "${AGENTCTL_AGENT:-${AGENTCTL_NAME:-}}"; }

# _calls_core VERB ARGS... - one `agent-core calls` call. The fields a line takes from the
# caller's shell are passed by name, since agent_load sets them unexported.
_calls_core() {
  command -v agent-core >/dev/null || {
    echo "calls: agent-core is not on PATH; build it: cargo build --release --features front --manifest-path ~/.dotfiles/.local/src/fleet/Cargo.toml" >&2
    return 127
  }
  AGENTCTL_CALLS="$AGENTCTL_CALLS" AGENTCTL_AGENT="${AGENTCTL_AGENT-}" AGENTCTL_NAME="${AGENTCTL_NAME-}" \
    ROLE_NAME="${ROLE_NAME-}" ROUTE_ACCOUNT="${ROUTE_ACCOUNT-}" \
    SANDBOX_FILE="${SANDBOX_FILE-}" SANDBOX_PROFILE="${SANDBOX_PROFILE-}" \
    LLM_MODEL="${LLM_MODEL-}" ANTHROPIC_MODEL="${ANTHROPIC_MODEL-}" \
    AGENT_PROMPT="${AGENT_PROMPT-}" AGENT_PROMPT_SHA="${AGENT_PROMPT_SHA-}" \
    agent-core calls "$@"
}

# calls_kill <pid> - TERM a call and its children. A harness whose call is a shell function runs a
# pipeline in it (agy's env -i, srt and agy, then jq), and a TERM to the function's subshell alone
# would leave agy running on after its caller gave up.
calls_kill() {
  [ -n "$1" ] || return 0
  pkill -TERM -P "$1" 2>/dev/null || true   # none is no fault, and agentctl-run runs under set -e
  # The call may be gone already (bash reaps it once its children die); under set -e a failed kill
  # here exits the trap's script before calls_record writes the call line.
  kill -TERM "$1" 2>/dev/null || true
}

# calls_record <harness> <cmd...>: run a print-mode harness command that emits one JSON result object
# (claude --output-format json, or an OpenAI chat completion from harnesses/raw.sh), print its
# reply to stdout as the plain run would, append the call line, and return the command's exit
# code. The reply is .structured_output as one JSON line when the agent has a SCHEMA, else
# .result (claude) or the first choice's content (raw). A schema run that ended without valid
# output has no such field, so its prose goes out and the caller's parse fails visibly. A claude
# error result with no result key (error_max_budget_usd, error_during_execution) prints its
# `errors`, one line, and keeps its subtype on the call line. A capped call returns CALLS_RC_CAPPED.
calls_record() {
  local harness="$1" t0 t1 rc=0 tmp pid="" killed="" traps wfd rfd
  shift
  t0="$(date +%s%3N)"
  # A call its caller kills (agent-ask's timeout guard) still leaves its line, with the signal's
  # exit code: killed inside a command substitution it left none, so three hung ask-judge calls on
  # 2026-11-07 read as "0 failed" with no account or duration to tell why (ar-782).
  tmp="$(mktemp)"
  # The reply file has no name past here, so a kill of this run leaves nothing in TMPDIR (tests/lint.sh rule 10).
  exec {wfd}>"$tmp" {rfd}<"$tmp"; rm -f -- "$tmp"
  # The caller's own traps come back after the call, never the default: a scratch_open tool traps these to an exit,
  # and a default TERM or HUP can end bash with no EXIT trap run (scratch.sh, ar-10335).
  traps="$(trap -p TERM INT HUP)"
  trap 'killed=1; calls_kill "$pid"' TERM INT HUP
  "$@" <&0 >&"$wfd" {wfd}>&- {rfd}<&- &
  pid=$!
  [ -z "$killed" ] || calls_kill "$pid"
  wait "$pid" || rc=$?
  # A trapped signal ends the first wait early; the second is the call's own exit.
  # A killed call never reads as a success, even from a harness that exits 0 on TERM.
  if [ -n "$killed" ]; then rc=0; wait "$pid" || rc=$?; [ "$rc" -gt 128 ] || rc=143; fi
  trap - TERM INT HUP; eval "$traps"
  exec {wfd}>&-
  t1="$(date +%s%3N)"
  _calls_core record "$harness" "${AGENTCTL_CALL_ID:-}" "$((t1 - t0))" "$rc" <&"$rfd" || rc=$?
  exec {rfd}<&-
  return "$rc"
}

# calls_session <name> <at epoch> <duration ms> <usage json>: append the line for a call that ran
# as an interactive session and so has no print result. <usage json> is `agent-usage session <id>
# --json`, the session's measured cost. The model is the one that spent the most. A session with
# no cost writes nothing, never a $0 line.
calls_session() { _calls_core session "$1" "$2" "$3" <<<"$4" || true; }
# Rust or bash: Bash: the launcher builds one environment and execs the harness; role, route and budget turn conf files into that environment and read no store, and harness is glue | carried by: stays | system: dispatch

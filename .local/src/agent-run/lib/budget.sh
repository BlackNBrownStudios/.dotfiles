# shellcheck shell=bash
# lib/budget.sh - an automated call runs on the budget in its conf and stops itself at it.
#
# Three keys, read from the runner's conf (it arrives as the unit's environment) or, for an
# `--agent` call, from that agent's conf (agent_load):
#   BUDGET_CALL_USD   the most one print call may spend: claude's --max-budget-usd
#   BUDGET_DAY_USD    the most the name may spend today, summed from calls.jsonl
#   MAX_CALLS_HOUR    the most calls the name may make in an hour, counted from calls.jsonl
# A conf without a key gets the default below. The day and hour checks run BEFORE the call:
# over either, the run does not call, says why, reports BLOCKED and exits 75 (EX_TEMPFAIL). A
# wrapper around the call does the same, and the oneshot drop-in counts 75 as a clean exit.
# Only a named call (--agent, or AGENTCTL_NAME from the unit) is budgeted; a person running
# agentctl-run by hand is not an automated lane.
#
# A cap is a checkpoint, not a wall: development comes first. The first stop of the day pages
# once, naming the raise (`agentctl budget <name> raise <usd>`), which lifts today's day cap and
# hour cap without a conf edit. The raise is in the name's state dir and expires at midnight.
#
# The logic is `agent-core budget` (.local/src/fleet/src/budget.rs); the defaults below and
# BUDGET_HELD_WHY are its data, read there too.

# shellcheck disable=SC2034 # read by agentctl and budget.rs (agent_core::shlib)
BUDGET_DEFAULT_CALL_USD=2
# The day and hour caps every lane runs on, the human's call (ar-4732, 2026-11-23): a day cap of 1000
# and an hour cap of at least 120, caps a lane is unlikely to hit, while each conf's BUDGET_CALL_USD
# still bounds a runaway call. A conf sets its own only to differ from these.
# shellcheck disable=SC2034 # read by budget.rs (agent_core::shlib)
BUDGET_DEFAULT_DAY_USD=1000
# shellcheck disable=SC2034 # read by budget.rs (agent_core::shlib)
BUDGET_DEFAULT_CALLS_HOUR=120

# shellcheck source=../../../lib/agent-proof.sh
. "$(dirname "${BASH_SOURCE[0]}")/../../../lib/agent-proof.sh"
# shellcheck source=calls.sh
. "$(dirname "${BASH_SOURCE[0]}")/calls.sh"
# The runner confs, one <name>.conf each; AGENTCTL_CONF_DIR for a test or a second roster.
: "${AGENTCTL_CONF_DIR:=$HOME/.config/agentctl/agents}"
budget_state() { printf '%s/%s' "$(proof_state_dir)" "$1"; }
# The reason a budget stop holds its name with (agent-proof's held_why); a call let through ends it.
# shellcheck disable=SC2034 # read by budget.rs (agent_core::shlib)
BUDGET_HELD_WHY="at its budget cap"

# _budget_core VERB ARGS... - one `agent-core budget` call. The variables it reads are passed by
# name, so a runner's unexported setting (BUDGET_DAY_USD from agent_load) still reaches it.
_budget_core() {
  command -v agent-core >/dev/null || {
    echo "budget: agent-core is not on PATH; build it: cargo build --release --features front --manifest-path ~/.dotfiles/.local/src/fleet/Cargo.toml" >&2
    return 127
  }
  AGENTCTL_STATE_DIR="${AGENTCTL_STATE_DIR-}" AGENTCTL_NAME="${AGENTCTL_NAME-}" AGENTCTL_AGENT="${AGENTCTL_AGENT-}" AGENTCTL_CALLS="$AGENTCTL_CALLS" \
    AGENTCTL_CONF_DIR="$AGENTCTL_CONF_DIR" BUDGET_CALL_USD="${BUDGET_CALL_USD-}" \
    BUDGET_DAY_USD="${BUDGET_DAY_USD-}" MAX_CALLS_HOUR="${MAX_CALLS_HOUR-}" \
    PROOF_BAD_STREAK="${PROOF_BAD_STREAK-}" PROOF_HELD_KEEP="${PROOF_HELD_KEEP-}" \
    AGENT_ASK_ROOT="${AGENT_ASK_ROOT-}" agent-core budget "$@"
}

# A runner that sends a model many items a call sizes the call to fit BUDGET_CALL_USD: halve
# the batch when a call stops at the cap (CALLS_RC_CAPPED), grow it a quarter after a clean full
# one, never past the caller's max. No cost model: the cap is the signal. State is the name's
# `batch` file; no file is the max.
# budget_batch <name> <max> -> how many items the next call carries, 1 to max
budget_batch() { _budget_core batch "$1" "$2"; }

# budget_batch_note <name> capped|ok <n>: a call of <n> items stopped at the cap, or finished.
budget_batch_note() { _budget_core batch-note "$1" "$2" "$3"; }

# budget_raise <name> -> "<dollars> <calls>" raised for today, "0 0" when none
budget_raise() { _budget_core raise "$1"; }

# budget_caps <name> -> "<day cap> <hour cap>": the conf's (or the default), plus today's raise
budget_caps() { _budget_core caps "$1"; }

# budget_spent <name> -> "<dollars today> <calls in the last hour>" from calls.jsonl
budget_spent() { _budget_core spent "$1"; }

# budget_conf <name> -> the name's BUDGET_CALL_USD, BUDGET_DAY_USD and MAX_CALLS_HOUR, one a line, empty
# for a key it leaves out: its conf's line under a live override of runner.<name>.<KEY> (the settings
# registry). A malformed override row closes the budget (0) rather than reverting to the conf's value.
budget_conf() { _budget_core conf "$1"; }

# budget_over <name> -> why, and success, when the name is over its day or hour cap (budget_caps,
# from the environment); nothing, and failure, when it may call.
budget_over() { _budget_core over "$1"; }

# budget_page <name> <why>: the first stop of the day pages once, naming the raise, at high
# priority as a decision (only the human raises a cap), so the FYI buzz budget never silences it.
# Why: inbox-plan sat at its cap for 7 days on a normal page while rows waited on it.
budget_page() { _budget_core page "$1" "$2" || true; }

# budget_skip <name> <why>: a caller that would start <name>'s unit at its budget starts none. The
# stop is recorded as budget_stop records it, once: a later skip for the same cap finds it already
# the newest outcome line (the hub's budget signal and the hold read that line). It pages too.
# The reasons proof_why gathered go with it, and are spent.
budget_skip() {
  _budget_core skip "$1" "$2" "${_AGENT_PROOF_WHY[@]}" || true
  _AGENT_PROOF_WHY=()
}

# budget_stop <name> <why>: the call is not made, the runner's state says so, and it pages
# (budget_page). The detail starts "budget:", which the briefing reads.
budget_stop() {
  _budget_core stop "$1" "$2" "${_AGENT_PROOF_WHY[@]}"
  exit "$EX_BUDGET"
}

# budget_check: refuse a named call that is over its day or hour budget: it exits EX_BUDGET (75),
# or 127 when agent-core is not built.
budget_check() { _budget_core check "${_AGENT_PROOF_WHY[@]}" || exit; }

# budget_call_usd -> the per-call cap for a named call, empty for a hand run
budget_call_usd() { _budget_core call-usd; }

budget_explain() { _budget_core explain; }
# Rust or bash: Bash: the launcher builds one environment and execs the harness; role, route and budget turn conf files into that environment and read no store, and harness is glue | carried by: stays | system: dispatch

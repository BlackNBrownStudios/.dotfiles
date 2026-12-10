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

BUDGET_DEFAULT_CALL_USD=2
# The day and hour caps every lane runs on, the human's call (ar-4732, 2026-11-23): a day cap of 1000
# and an hour cap of at least 120, caps a lane is unlikely to hit, while each conf's BUDGET_CALL_USD
# still bounds a runaway call. A conf sets its own only to differ from these.
BUDGET_DEFAULT_DAY_USD=1000
BUDGET_DEFAULT_CALLS_HOUR=120

# shellcheck source=../../../lib/agent-proof.sh
. "$(dirname "${BASH_SOURCE[0]}")/../../../lib/agent-proof.sh"
# shellcheck source=calls.sh
. "$(dirname "${BASH_SOURCE[0]}")/calls.sh"
# shellcheck source=../../../lib/settings.sh
. "$(dirname "${BASH_SOURCE[0]}")/../../../lib/settings.sh"
AGENTCTL_CONF_DIR="${AGENTCTL_CONF_DIR:-$HOME/.config/agentctl/agents}"
budget_state() { printf '%s/%s' "$(proof_state_dir)" "$1"; }
# The reason a budget stop holds its name with (agent-proof's held_why); a call let through ends it.
BUDGET_HELD_WHY="at its budget cap"

# A runner that sends a model many items a call sizes the call to fit BUDGET_CALL_USD: halve
# the batch when a call stops at the cap (CALLS_RC_CAPPED), grow it a quarter after a clean full
# one, never past the caller's max. No cost model: the cap is the signal. State is the name's
# `batch` file; no file is the max.
# budget_batch <name> <max> -> how many items the next call carries, 1 to max
budget_batch() {
  local n
  n="$(cat "$(budget_state "$1")/batch" 2>/dev/null)" || n=""
  [[ "$n" =~ ^[0-9]+$ ]] && [ "$n" -ge 1 ] || n="$2"
  [ "$n" -le "$2" ] || n="$2"
  printf '%s\n' "$n"
}

# budget_batch_note <name> capped|ok <n>: a call of <n> items stopped at the cap, or finished.
budget_batch_note() {
  local f cur
  f="$(budget_state "$1")/batch"
  cur="$(cat "$f" 2>/dev/null)" || cur=""
  [[ "$cur" =~ ^[0-9]+$ ]] || cur=""
  case "$2" in
    capped) mkdir -p "$(dirname "$f")" && echo $(($3 > 1 ? $3 / 2 : 1)) > "$f" ;;
    ok) [ -n "$cur" ] && [ "$3" -ge "$cur" ] && echo $((cur + (cur + 3) / 4)) > "$f" ;;
  esac
  return 0
}

# budget_raise <name> -> "<dollars> <calls>" raised for today, "0 0" when none
budget_raise() {
  local d usd calls
  if read -r d usd calls 2>/dev/null < "$(budget_state "$1")/budget-raise" && [ "$d" = "$(date +%F)" ]; then
    printf '%s %s\n' "${usd:-0}" "${calls:-0}"
  else
    echo "0 0"
  fi
}

# budget_caps <name> -> "<day cap> <hour cap>": the conf's (or the default), plus today's raise
budget_caps() {
  local usd calls
  read -r usd calls < <(budget_raise "$1")
  awk -v d="${BUDGET_DAY_USD:-$BUDGET_DEFAULT_DAY_USD}" -v r="$usd" \
      -v h="${MAX_CALLS_HOUR:-$BUDGET_DEFAULT_CALLS_HOUR}" -v c="$calls" 'BEGIN { print d + r, h + c }'
}

# budget_spent <name> -> "<dollars today> <calls in the last hour>" from calls.jsonl. `at` is
# local ISO time, so a string compare against a local cutoff orders it.
budget_spent() {
  [ -r "$AGENTCTL_CALLS" ] || { echo "0 0"; return 0; }
  jq -rn --arg n "$1" --arg day "$(date +%F)" --arg since "$(date -Iseconds -d '-1 hour')" '
    reduce (inputs | select(.agent == $n)) as $c ([0, 0];
      [.[0] + (if ($c.at // "")[0:10] == $day then ($c.cost_usd // 0) else 0 end),
       .[1] + (if ($c.at // "") >= $since then 1 else 0 end)])
    | "\(.[0] * 100 | round / 100) \(.[1])"' "$AGENTCTL_CALLS"
}

# budget_conf <name> -> the name's BUDGET_CALL_USD, BUDGET_DAY_USD and MAX_CALLS_HOUR, one a line, empty
# for a key it leaves out: its conf's line under a live override of runner.<name>.<KEY> (the settings
# registry). The conf is read in a subshell, so no other conf key leaks into the caller.
budget_conf() {
  local -a v
  mapfile -t v < <( set +eu; unset BUDGET_CALL_USD BUDGET_DAY_USD MAX_CALLS_HOUR
    # shellcheck disable=SC1090
    . "$AGENTCTL_CONF_DIR/$1.conf" >/dev/null 2>&1
    printf '%s\n' "${BUDGET_CALL_USD:-}" "${BUDGET_DAY_USD:-}" "${MAX_CALLS_HOUR:-}" )
  local i k o
  i=0
  for k in BUDGET_CALL_USD BUDGET_DAY_USD MAX_CALLS_HOUR; do
    # a malformed override row closes the budget (0) rather than reverting to the conf's looser value
    o=$(settings_override "runner.$1.$k") || o=0
    printf '%s\n' "${o:-${v[i]:-}}"
    i=$((i + 1))
  done
}

# budget_over <name> -> why, and success, when the name is over its day or hour cap (budget_caps,
# from the environment); nothing, and failure, when it may call.
budget_over() {
  local usd hour day cap
  read -r day cap < <(budget_caps "$1")
  read -r usd hour < <(budget_spent "$1")
  if awk -v u="$usd" -v d="$day" 'BEGIN { exit !(u >= d) }'; then
    printf 'over its daily budget: $%s of $%s (BUDGET_DAY_USD)\n' "$usd" "$day"
  elif [ "$hour" -ge "$cap" ]; then
    printf 'rate: %s calls in the last hour, cap %s (MAX_CALLS_HOUR)\n' "$hour" "$cap"
  else
    return 1
  fi
}

# budget_page <name> <why>: the first stop of the day pages once, naming the raise, at high
# priority as a decision (only the human raises a cap), so the FYI buzz budget never silences it.
# Why: inbox-plan sat at its cap for 7 days on a normal page while rows waited on it.
budget_page() {
  local seen; seen="$(budget_state "$1")/budget-paged"
  if [ "$(cat "$seen" 2>/dev/null)" != "$(date +%F)" ] && command -v agent-notify >/dev/null 2>&1; then
    mkdir -p "$(dirname "$seen")" && date +%F > "$seen"
    agent-notify -p high -k decision -t "$1 stopped at its budget" "$1 $2. To go on today: agentctl budget $1 raise <usd>" >/dev/null 2>&1 || true
  fi
  return 0
}

# budget_skip <name> <why>: a caller that would start <name>'s unit at its budget starts none. The
# stop is recorded as budget_stop records it, once: a later skip for the same cap finds it already
# the newest outcome line (the hub's budget signal and the hold read that line). It pages too.
budget_skip() {
  if ! tail -n 1 "$(budget_state "$1")/activity.log" 2>/dev/null | grep -qF "outcome=BLOCKED budget: ${2%%:*}:"; then
    proof_why "$BUDGET_HELD_WHY"
    proof_report "$1" BLOCKED "budget: $2" || true
  fi
  budget_page "$1" "$2"
}

# budget_stop <name> <why>: the call is not made, the runner's state says so, and it pages
# (budget_page). The detail starts "budget:", which the briefing reads.
budget_stop() {
  echo "agentctl-run: $1 $2; not calling. To go on today: agentctl budget $1 raise <usd>" >&2
  proof_why "$BUDGET_HELD_WHY"
  proof_report "$1" BLOCKED "budget: $2" || true
  budget_page "$1" "$2"
  exit "$EX_BUDGET"
}

# budget_check: refuse a named call that is over its day or hour budget
budget_check() {
  local name why
  name="$(calls_name)"
  [ -n "$name" ] || return 0
  if why="$(budget_over "$name")"; then budget_stop "$name" "$why"; fi
  proof_unhold "$name" "$BUDGET_HELD_WHY"
  return 0
}

# budget_call_usd -> the per-call cap for a named call, empty for a hand run
budget_call_usd() {
  [ -n "$(calls_name)" ] || return 0
  printf '%s' "${BUDGET_CALL_USD:-$BUDGET_DEFAULT_CALL_USD}"
}

budget_explain() {
  local name; name="$(calls_name)"
  if [ -z "$name" ]; then printf 'budget:      none (a hand run)\n'; return 0; fi
  local usd hour day cap; read -r usd hour < <(budget_spent "$name"); read -r day cap < <(budget_caps "$name")
  printf 'budget:      %s: $%s a call, $%s of $%s today, %s of %s calls this hour\n' "$name" \
    "$(budget_call_usd)" "$usd" "$day" "$hour" "$cap"
}

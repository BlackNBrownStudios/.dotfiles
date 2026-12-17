# shellcheck shell=bash
# This file is SOURCED, never executed, so it carries a shell directive rather than a shebang.
#
# stage-hold.sh - a pipeline stage's switch. Each stage of the stage registry (`flow.json`) but intake names one
# agent-hold resource, its `hold` (a stage that names none, or is not an arrow, reads as held here), and that hold is the stage's only switch: it records who, why, since and
# until, and Home and Alerts already show it (plan lib-caller-sh-69-caller-hand-breezy-prism P3, ar-7247).
# The registry is $AGENT_FLOW_FILE, else ~/.config/agentctl/flow.json, as notes-cli reads it. The check runs
# $STAGE_HOLD_BIN, else the agent-hold on PATH (agent-land points it at its own HOLD_BIN).
#
#   stage_held <stage> [agent-hold check flags...]   rc 0 while the stage is held, its hold line on stdout
#       (`held: <resource> since <time> by <who>: <reason>`); rc 1 when it is free. A registry that cannot
#       be read, or names no hold for the stage, reads as held, with why: a switch nobody can read stops
#       its stage, as dispatch's gate refuses what it cannot read, and the line says so. While
#       `human.in_loop` is on, a stage with a hold and no hold standing reads as held too, `held: <resource>
#       since - by human.in_loop: human in loop`: the setting is the one switch for a person approving
#       before work moves, so no hold file is written and a grant (`--for`) does not lift it (the human's own
#       start passes at the caller, `caller_start`). A setting that cannot be read reads as off, said on stderr.
#   stage_free <stage> [flags...]   the inverse, silent: a command a `*_HOLD_CMD` seam can run (exit 0 = go).
#   stage_hold <stage>   the stage's hold resource on stdout; rc 1 and why on stderr when the registry cannot say.
#   stage_ids            each stage id with a hold, one a line, in registry order (intake names none: no switch).

_STAGE_HOLD_DIR=$(dirname "$(readlink -f "${BASH_SOURCE[0]}")")

stage_file() { printf '%s\n' "${AGENT_FLOW_FILE:-$HOME/.config/agentctl/flow.json}"; }

stage_hold() {
  local f=${AGENT_FLOW_FILE:-$HOME/.config/agentctl/flow.json}
  jq -er --arg s "$1" 'first(.arrows[] | select(.id == $s) | .hold | strings | select(length > 0))' "$f" 2>/dev/null ||
    { echo "stage_held: the stage registry $f names no hold for stage $1" >&2; return 1; }
}

# stage_in_loop: rc 0 while human.in_loop is on, the value in force: settings_get when the caller sourced settings.sh
# (fleet-dispatch: a pass asked about 10 times, 40 ms a `settings` run), else `settings get` ($STAGE_SETTINGS_BIN,
# else the settings beside this file's bin dir). Anything it cannot read is off, with the fault on stderr.
stage_in_loop() {
  local v
  if [ -z "${STAGE_SETTINGS_BIN-}" ] && declare -F settings_get >/dev/null; then
    # settings_get prints the value, or nothing and why on stderr
    v=$(settings_get human.in_loop 2>&1)
    case $v in on) return 0 ;; off) return 1 ;; esac
  elif v=$("${STAGE_SETTINGS_BIN:-$_STAGE_HOLD_DIR/../bin/settings}" get human.in_loop 2>&1); then
    [ "$v" = on ]
    return
  fi
  echo "stage_held: human.in_loop cannot be read ($(printf '%s' "$v" | tail -n 1 | cut -c1-200)), so it reads as off" >&2
  return 1
}

stage_held() {
  local stage=$1 res out
  shift
  res=$(stage_hold "$stage" 2>/dev/null) ||
    { echo "held: $stage since - by stage-registry: $(stage_file) names no hold for it, so its switch cannot be read"; return 0; }
  # agent-hold check: 0 free (or granted to the caller), 1 held, anything else a failed read, which holds too.
  if out=$("${STAGE_HOLD_BIN:-agent-hold}" check "$res" "$@" 2>/dev/null); then
    stage_in_loop || return 1
    printf '%s\n' "held: $res since - by human.in_loop: human in loop"
    return 0
  fi
  printf '%s\n' "${out:-held: $res since - by agent-hold: agent-hold check $res failed, so the switch cannot be read}"
  return 0
}

stage_free() { ! stage_held "$@" >/dev/null; }

stage_ids() { jq -r '.arrows[] | select((.hold | strings | length) > 0) | .id' "$(stage_file)" 2>/dev/null; }

# shellcheck shell=bash
# This file is SOURCED, never executed, so it carries a shell directive rather than a shebang.
#
# stage-hold.sh - a pipeline stage's switch. Each stage of the pipeline (the factory definition's `pipeline`
# part) but intake names one agent-hold resource, its `hold` (a stage that names none, or is not an arrow, reads
# as held here), and that hold is the stage's only switch: it records who, why, since and until, and Home and
# Alerts already show it (plan lib-caller-sh-69-caller-hand-breezy-prism P3, ar-7247).
# The pipeline is what `agent-core factory show --json` loads: the definition in $AGENT_FACTORY_DIR, else
# ~/.config/agentctl/factory, validated, as every Rust reader reads it (agent_core::stages). The check runs
# $STAGE_HOLD_BIN, else the agent-hold on PATH (agent-land points it at its own HOLD_BIN).
#
#   stage_held <stage> [agent-hold check flags...]   rc 0 while the stage is held, its hold line on stdout
#       (`held: <resource> since <time> by <who>: <reason>`); rc 1 when it is free. A pipeline that cannot
#       be read, or names no hold for the stage, reads as held, with why: a switch nobody can read stops
#       its stage, as dispatch's gate refuses what it cannot read, and the line says so.
#   stage_free <stage> [flags...]   the inverse, silent: a command a `*_HOLD_CMD` seam can run (exit 0 = go).
#   stage_hold <stage>   the stage's hold resource on stdout; rc 1 and why on stderr when the pipeline cannot say.
#   stage_pipeline   the pipeline as JSON on stdout; rc 1 when the definition does not load.

stage_source() { printf '%s\n' "the pipeline of ${AGENT_FACTORY_DIR:-$HOME/.config/agentctl/factory}/factory.json"; }

stage_pipeline() { agent-core factory show --json 2>/dev/null | jq -ce '.definition.pipeline | objects'; }

stage_hold() {
  stage_pipeline | jq -er --arg s "$1" 'first(.arrows[] | select(.id == $s) | .hold | strings | select(length > 0))' 2>/dev/null ||
    { echo "stage_held: $(stage_source) names no hold for stage $1, or does not load" >&2; return 1; }
}

stage_held() {
  local stage=$1 res out
  shift
  res=$(stage_hold "$stage" 2>/dev/null) ||
    { echo "held: $stage since - by stage-registry: $(stage_source) names no hold for it, so its switch cannot be read"; return 0; }
  # agent-hold check: 0 free (or granted to the caller), 1 held, anything else a failed read, which holds too.
  out=$("${STAGE_HOLD_BIN:-agent-hold}" check "$res" "$@" 2>/dev/null) && return 1
  printf '%s\n' "${out:-held: $res since - by agent-hold: agent-hold check $res failed, so the switch cannot be read}"
  return 0
}

stage_free() { ! stage_held "$@" >/dev/null; }
# Rust or bash: Bash: glue, a sourced helper over outside programs, paths or conf text, with no store logic | carried by: stays | system: dispatch

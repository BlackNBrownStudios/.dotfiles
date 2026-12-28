# shellcheck shell=bash
# shot-time.sh - sourced by deploy-check and seat-check: the one way they time every tab of every
# site host with agent-web-shot and read its verdict.
#
#   AGENT_WEB_SHOT  the agent-web-shot to run (default: this checkout's)

_shot_bin="$(dirname "${BASH_SOURCE[0]}")/../../bin"
SHOT="${AGENT_WEB_SHOT:-$_shot_bin/agent-web-shot}"
# agent-web-shot --login runs fleet-lease; a unit's, a runner's or a probe's PATH may lack ~/.local/bin.
PATH="$_shot_bin:$PATH"

# shot_time <budget ms> [<timeout s>]: one `--login --kept --time --every-tab --budget` run, under `timeout`
# when given. Sets SHOT_OUT (its `<ms> <page>` lines), SHOT_RC, SHOT_OVER (the pages over budget with
# their ms, which agent-web-shot names on an `over` line of its stderr; empty when none), SHOT_SLOWEST
# (`<page> <ms> ms`, the slowest line) and SHOT_LAST (its last stderr line, the why of a failed run).
shot_time() {
  local err slow own=${TMPDIR:?shot_time needs a TMPDIR its caller removes on exit}
  # deploy-check and seat-check each set TMPDIR to a dir of their own that their EXIT trap removes.
  err=$(mktemp -p "$own") || { SHOT_RC=2 SHOT_OUT='' SHOT_OVER='' SHOT_SLOWEST='' SHOT_LAST='cannot make a temp file'; return; }
  SHOT_OUT=$(${2:+timeout "$2"} "$SHOT" --login --kept --time --every-tab --budget "$1" 2>"$err")
  SHOT_RC=$?
  SHOT_OVER=$(sed -n "s/^agent-web-shot: over $1 ms: //p" "$err" | tail -n 1)
  SHOT_LAST=$(tail -n 1 "$err")
  slow=$(printf '%s\n' "$SHOT_OUT" | grep '^[0-9]' | sort -n | tail -n 1)
  SHOT_SLOWEST="${slow:+${slow#* } ${slow%% *} ms}"
  rm -f "$err"
}
# Rust or bash: Bash: glue, runs outside programs or our tools as programs, with no store logic | carried by: stays | system: views

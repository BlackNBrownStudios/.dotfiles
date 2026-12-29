# shellcheck shell=bash
# triage-routes.sh - where a red row goes: the TRIAGE_ROUTES lookup (fleet-bench store triage-routed) and the one rule for which routed rows
# are queued as red fixes. fleet-triage triage files and promotes by it; fleet-dispatch leaves each row it
# queues to triage_promote (ROW_JQ triage_queued), so the two read one rule (ar-7445).

# shellcheck source=board-keys.sh
. "$(dirname "${BASH_SOURCE[0]}")/board-keys.sh"   # key_watch: the one parser of a watch red's key

# TRIAGE_SPENT_FILE: the causes triage spent (triage_spent_write), cause TAB row key TAB ask id TAB every key of the
# cause (\037 between them), rewritten every pass; fleet-dispatch names the ask a spent row waits on
# (suggest.rs), and reads it as unknown past TRIAGE_SPENT_STALE_MIN.
: "${TRIAGE_SPENT_FILE:=${XDG_STATE_HOME:-$HOME/.local/state}/agentctl/triage-spent}"
# TRIAGE_REDS_FILE: every key the last finished pass read red, key TAB priority, rewritten
# with TRIAGE_SPENT_FILE and stale with it; the reds_unfixed KPI leaves out a red no pass has seen yet (ar-11103).
: "${TRIAGE_REDS_FILE:=${XDG_STATE_HOME:-$HOME/.local/state}/agentctl/triage-reds}"
: "${TRIAGE_SPENT_STALE_MIN:=60}"   # mechanism: four fleet-dispatch passes (*:12/15) with no triage rewrite mean triage stopped, so the file is no evidence

# triage_queues <key> <route>: the row is queued as a red item. An agent route is; so is a tripped
# watch on any route but a human's, so every tripped watch has an owner (TRIAGE_WATCH_AFTER): an
# alert or owned watch's session files the decision or chases the owner.
triage_queues() { [ "$2" = agent ] || { key_watch "$1" >/dev/null && [[ "$2" != human:* ]]; }; }

# triage_queued_rows: of the board row texts on stdin, one a line, those triage_queues by the route their
# text reads: the first TRIAGE_ROUTES line whose ERE matches (fleet-bench's triage-routed; unset, the
# binary's default). With TRIAGE_ROUTES unreadable no line routes, so only a watch red is printed.
triage_queued_rows() {
  local l
  "$(dirname "$(readlink -f "${BASH_SOURCE[0]}")")/../bin/fleet-bench" store triage-routed ${TRIAGE_ROUTES:+--routes "$TRIAGE_ROUTES"} --unrouted - |
    while IFS= read -r l; do
      ! triage_queues "${l#*$'\t'}" "${l%%$'\t'*}" || printf '%s\n' "${l#*$'\t'}"
    done
}
# Rust or bash: Rust: a Rust twin already holds the rule, so the lib goes with its last bash reader | carried by: outbox: delete each shared rule lib with a Rust twin | system: dispatch

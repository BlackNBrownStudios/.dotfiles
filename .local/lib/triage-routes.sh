# shellcheck shell=bash
# triage-routes.sh - where a red row goes: the TRIAGE_ROUTES lookup and the one rule for which routed rows
# are queued as red fixes. fleet-triage triage files and promotes by it; fleet-dispatch leaves each row it
# queues to triage_promote (ROW_JQ triage_queued), so the two read one rule (ar-7445).

# shellcheck source=board-keys.sh
. "$(dirname "${BASH_SOURCE[0]}")/board-keys.sh"   # key_watch: the one parser of a watch red's key

: "${TRIAGE_ROUTES:=$HOME/.config/agentctl/triage-routes}"   # triage: where each red goes; the format is in the file

# triage_line <text>: the first TRIAGE_ROUTES line whose ERE matches, into the caller's re, route,
# skill, fix and tags. Status 1 when none does.
triage_line() {
  [ -r "$TRIAGE_ROUTES" ] || return 1
  while IFS=$'\t' read -r re route skill fix tags; do
    [[ -n "$re" && "$re" != \#* && -n "$fix" ]] || continue
    [[ "$1" =~ $re ]] && return 0
  done < "$TRIAGE_ROUTES"
  return 1
}

# triage_queues <key> <route>: the row is queued as a red item. An agent route is; so is a tripped
# watch on any route but a human's, so every tripped watch has an owner (TRIAGE_WATCH_AFTER): an
# alert or owned watch's session files the decision or chases the owner.
triage_queues() { [ "$2" = agent ] || { key_watch "$1" >/dev/null && [[ "$2" != human:* ]]; }; }

# triage_queued_rows: of the board row texts on stdin, one a line, those triage_queues by the route their
# text reads. With TRIAGE_ROUTES unreadable no line routes, so only a watch red is printed.
triage_queued_rows() {
  local text re route skill fix tags
  while IFS= read -r text; do
    [ -n "$text" ] || continue
    triage_line "$text" || route=-
    ! triage_queues "$text" "$route" || printf '%s\n' "$text"
  done
}

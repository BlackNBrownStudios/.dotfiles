# shellcheck shell=bash
# launch-ready.sh -- the one reader of when a launched session is ready for its brief: the `ready` field every
# harness states in harnesses.json (claude included), sourced by fleet-dispatch (launch_mode, start) and
# fleet-shepherd (its pass window). A harness's ready is one of:
#   {"signal": "pane-text", "text": {"<permission mode>": "<what the pane shows once that mode is on>"}}
#       an interactive TUI: the launcher waits for the text (claude-acct trust, which also answers the folder trust
#       prompt), and a mode the object leaves out shows nothing to wait on;
#   {"signal": "none", "why": "<why its pane takes no later input>"}
#       a run whose brief is an argument of its command: there is nothing to wait for.
# The wait itself stays claude-acct's one bounded loop (park/sys.rs poll_until, CLAUDE_ACCT_MOVE_TIMEOUT): a TUI dialog has no event.

# launch_ready <map> <harness> <mode> -> the text the harness's pane shows once <mode> is on, nothing when it has none
# to wait for, rc 0. rc 2 with the reason on stdout when the map cannot say: unreadable, no entry for the harness,
# no `ready` on it, or one that breaks the shape above. The caller says so and does not wait: the pane is already
# launched, so a start that cannot know its readiness is loud and goes on.
launch_ready() {
  local v
  v=$(jq -r --arg h "$2" --arg m "$3" '.harnesses[$h] as $e
      | if ($e | type) != "object" then "unread\tno entry for it"
        elif ($e.ready | type) != "object" then "unread\tit states no ready"
        elif $e.ready.signal == "none" then (if (($e.ready.why // "") | test("\\S")) then "ok\t" else "unread\tits ready none names no why" end)
        elif $e.ready.signal == "pane-text" then
          (if ($e.ready.text | type) == "object" and all($e.ready.text[]; type == "string") then "ok\t" + ($e.ready.text[$m] // "")
           else "unread\tits ready text is not an object of strings" end)
        else "unread\tits ready signal is not pane-text or none" end' "$1" 2>/dev/null) || v=$'unread\tthe map cannot be read'
  [ -n "$v" ] || v=$'unread\tthe map is empty'
  case "${v%%$'\t'*}" in
    ok) printf '%s' "${v#*$'\t'}"; return 0 ;;
  esac
  printf '%s (ready in %s)' "${v#*$'\t'}" "$1"
  return 2
}

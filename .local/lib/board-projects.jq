# board_projects: the agent board per project, for `fleet-dispatch stats` (ar-3461). Input is `notes board
# --json --done-days 7`, whose done feed always spans the last 7 days; output is {board_projects: {<project>: {...}}},
# or {} when the board has no `today` or no rows (an older notes), so a reader shows - and never 0. A row with no
# project sits under "-", so the open keys sum to board_agent. Each project with agent rows has:
#   open          its open agent rows (rows still carrying the retired backlog token excluded, as board_agent does)
#   filed_today   rows whose filed day (else their since day, the created stamp) is the board's today, closed ones included
#   closed_today  rows closed today with a PR on them: shipped work, not a dup or a drop
#   closed_7d     the same over the done feed, so days_left follows board_days' rule
#   days_left     open divided by the 7-day closed average, one decimal; null with nothing closed in 7 days
def board_projects:
  def agent: select(.lane == "agent") | . + {p: ((.project | strings) // "-")};
  def sum(f): map(f) | add // 0;
  def shipped: if (.prs // [] | length) > 0 then 1 else 0 end;
  .today as $ts
  | if ($ts | type) == "string" and (.rows | type) == "array" then
      {board_projects: ([(.rows[] | agent | select(.backlog != true)
                          | {p, open: 1, filed: ((.filed // .since) == $ts | if . then 1 else 0 end), closed: 0, c7: 0}),
                         ((.done // [])[] | agent
                          | {p, open: 0, filed: ((.filed // .since) == $ts | if . then 1 else 0 end),
                             closed: (if .closed == $ts then shipped else 0 end), c7: shipped})]
        | group_by(.p)
        | map({key: .[0].p, value: {open: sum(.open), filed_today: sum(.filed), closed_today: sum(.closed), closed_7d: sum(.c7),
               days_left: (sum(.c7) as $c | sum(.open) as $o | if $c > 0 then (($o / ($c / 7)) * 10 | round / 10) else null end)}})
        | from_entries)}
    else {} end;

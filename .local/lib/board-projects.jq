# board_projects: the agent board per project, for `fleet-dispatch stats` (ar-3461). Input is `notes board
# --json --done-days 7`; output is {board_projects: {<project>: {...}}}, or {} when the board has no `today` or
# no rows (an older notes), so a reader shows - and never 0. Each project with agent rows has:
#   open          its open agent rows, so the keys sum to board_agent (rows still carrying the retired backlog token excluded)
#   filed_today   rows whose filed day (else their since day) is the board's today, closed ones included
#   closed_today  done rows whose closed day is the board's today
#   closed_7d     done rows in the 7-day done feed
#   days_left     open divided by the 7-day closed average, one decimal; null with nothing closed in 7 days, or while
#                 the done feed does not reach back 7 days (its oldest closed day is under 6 days old)
def board_projects:
  def day: strptime("%Y-%m-%d") | mktime;
  def agent: select(.lane == "agent" and (.project | type) == "string");
  def sum(f): map(f) | add // 0;
  (.today // null) as $ts
  | (try ($ts | day) catch null) as $today
  | ([(.done // [])[] | agent | .closed // empty] | min) as $oldest
  | ($today != null and $oldest != null and (try ((($today - ($oldest | day)) / 86400) >= 6) catch false)) as $full
  | if $today != null and (.rows | type) == "array" then
      {board_projects: ([(.rows[] | agent | select(.backlog != true)
                          | {p: .project, open: 1, filed: ((.filed // .since) == $ts | if . then 1 else 0 end), closed: 0, c7: 0}),
                         ((.done // [])[] | agent
                          | {p: .project, open: 0, filed: ((.filed // .since) == $ts | if . then 1 else 0 end),
                             closed: (if .closed == $ts then 1 else 0 end), c7: 1})]
        | group_by(.p)
        | map({key: .[0].p, value: {open: sum(.open), filed_today: sum(.filed), closed_today: sum(.closed), closed_7d: sum(.c7),
               days_left: (sum(.c7) as $c | sum(.open) as $o | if $full and $c > 0 then (($o / ($c / 7)) * 10 | round / 10) else null end)}})
        | from_entries)}
    else {} end;

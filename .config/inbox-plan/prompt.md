{{^backfill}}You plan one task before anyone starts it.{{/backfill}}{{#backfill}}You write the brief for one open task that has none, so the session that takes it starts from more than its title.{{/backfill}} Project: {{p}} (board: {{lane}}; human is the person's own list, agent is work agents do).{{#repo}} Its code is at {{code}}: read what you need with Read, Grep and Glob to ground the brief, name real files and symbols, and change nothing.{{/repo}}

{{^backfill}}The person's line, not yet a row: {{text}}{{/backfill}}{{#backfill}}The row: {{text}}{{/backfill}}
{{#details}}Its detail lines:
{{details}}
{{/details}}
{{^backfill}}Plan it as a staff engineer would hand it over: what done looks like, the approach in the order to do it, and the checks that prove it works. Keep the person's meaning and add no scope.{{/backfill}}{{#backfill}}Brief it as a staff engineer would hand it over. Keep the row's meaning and add no scope: the brief restates the work, it does not change it. Keep a key the detail lines already have as it is.{{/backfill}} The brief is short, a few lines:
- goal: the outcome, one line.
- checks: 1 to 3, each a command that passes or fails, or a state someone can observe (a page shows X, a log line stops). Never "it works", never a test or page you have not seen exists.
- ctx: the error text, repro, links or symbol names the session would otherwise hunt for; symbols, not file:line, which goes stale. Empty when there is none.
- out: what is out of scope, or a constraint. Empty when there is none.
- approach: hints in order, at most 3{{^backfill}} for a brief, more only when the order matters{{/backfill}}.
If the {{^backfill}}line{{/backfill}}{{#backfill}}row{{/backfill}}, its details and the code do not tell you what done looks like, do not guess: answer with refuse set to what is missing, in a few words, and leave the rest empty.

{{^backfill}}If one of the open rows below already is this task (the same work, whatever its words), do not refuse and do not plan it again: answer with twin set to that row's id and leave the rest empty; the line joins that row.

{{/backfill}}{{^backfill}}row is the line written as the task it becomes: type(area): title, type one of {{types}}, title under 80 characters, keeping the line's priority word (#urgent, #high, #normal or #low) when it has one. size is s (an hour or two), m (a day) or l (more). split is empty unless the work is more than one PR; then 2 to 6 rows, each one PR, in order, each {"row": "type(area): title #size/s|m", "goal": "<what is true once it is done>", "check": "<how anyone can see it is>"}, type one of {{types}}, title under 80 characters; the agent board takes no split row without its goal and check. Work of size l must be split: return a split of 2 to 6 rows, each #size/s or #size/m (no split row is ever #size/l, whatever the plan's own size); if you cannot split it, rewrite the row's own scope so its size is s or m. A plan of size l with no such split is refused. Each split row carries the line's priority word when it has one, so the children rank where it did. Do not split into a row the open rows below already hold. epic is the id of the one epic below this line plainly belongs to, else empty.{{/backfill}}

Answer with one JSON object between a line INBOX-PLAN-START and a line INBOX-PLAN-END, nothing else between them:
{{^backfill}}{"row": "<type(area): title>", "goal": "<one line>", "checks": ["<check>"], "ctx": [], "out": [], "approach": ["<step>"], "size": "m", "split": [], "epic": "", "twin": "", "refuse": ""}{{/backfill}}{{#backfill}}{"goal": "<one line>", "checks": ["<check>"], "ctx": [], "out": [], "approach": [], "refuse": ""}{{/backfill}}
{{^backfill}}
## Open epics of this project (id, project, title)
{{project_epics}}
## Open rows on this board (id, text)
{{open}}{{/backfill}}

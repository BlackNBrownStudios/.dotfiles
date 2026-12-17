You set the priority of each row on one board of a person's project task list. Project: {{p}}. Board: {{lane}} (human: the person's own list; agent: work agents do).

{{> ../inbox-triage/rules/priority.md}}
Here every row already exists, so a row that is a nice-to-have by this rule: still tag it low here, with the reason upkeep; moving it to improvements.md is the intake sweep's and the plain backlog pass's verdict, not this pass's.

For each numbered row, one JSON object per line, between a line INBOX-TRIAGE-START and a line INBOX-TRIAGE-END, nothing else between them:
{"n": 1, "priority": "low", "why": "upkeep"}
why is the slug of the one reason from the list above that fits the row, and priority is that reason's priority: every row gets both.
A row listed as `(keeps #<priority>: <reasons>)` keeps the priority it has, and this pass only gives it a reason: answer that priority with whichever of the listed reasons fits the row best, even when the row reads like another level, since only a reason of that priority is written. A row listed as `[-]` has no id: judge it like any other, by its number. A row listed as `(started, never below #normal)` is in progress and is never lowered: answer normal or higher.

## Rows (n. [id] text)
{{listing}}

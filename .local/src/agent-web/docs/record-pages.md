# Record pages: a session and a task

What agent-web's two cross-tab record pages show and where each reads from. The Session and Task pages row of [internals.md](internals.md) links here.

| Page | Source |
|---|---|
| Session page | `#sessions/sessions/<id>` (an older `#sessions/<id>` still opens), the session id, else the row's target or item. `/api/sessions/page?t=<id>` (`src/sessions.rs` over `hub_core::session_page`, the last page cached 15s; drawn by `static/sessions.js`): the queue item (linking `#flow/<slug>`), its project, board row and epic (each linking its task page), plan and phases, worktree and branch, PR, CI (linking the PR's checks), spend against `fleet-shepherd budget`, the account and harness it ran on, the models that answered and the skills it called (counted from its transcript through the registry row, `transcript::uses`, by `hub transcript --uses` on the row's host when the file is not on this disk; a host that cannot answer reads as `could not be read from <host>`; a lone skill links to the Stack tab on it), who started it (its lane), the asks its session filed, the shepherd's ledger, then a Fleet state fold (the session's fleet-state card) and, once it has ended, its outcome card. It re-reads with the table's feed. Conversation, Details (this page) and Screen are the three views, and a session opens on its Conversation; an ended session's conversation is what its harness kept, here or on the machine that ran it (the Transcript row above), and Screen and the compose box need a pane here. Another tab's Open lands on the conversation |
| Task page | `#projects/rows/<id>` (a row id or item slug), in place of the Projects list. `/api/task/page?k=<id>` (`src/task_page.rs` over `hub_core::task_page`, cached 15s, outdated by queue and outbox events; drawn by `static/task.js`). A session's transcript and screen and a PR's newest CI log read only when opened. Every surface that draws a task (Board, Tasks, Sprints, Flow's Candidates, the item fold, Log's Work, Home's Needs you, a project's queue, the intake steps) links its id, title or slug here, served as a `Kind::Row` link or built by `hrefTo("row", key)`; `tests/agent-web/links.test.mjs` fails on one drawn as plain text |

## Task actions

The task header offers Start, Done, Drop, Reopen and Priority when the row policy allows them. Start writes immediately. Done and Drop ask for proof or a reason, Reopen asks why the close was false, and Priority offers the existing priority list. These use Board's dialogs and `board-write` action with the exact row read by the page. An item without a row has no row actions. Each write refreshes the task page and Board counts.

| Symptom | Cause and fix |
|---|---|
| A task action refuses a row changed elsewhere | The exact raw line no longer matches. The page reads it again; review the current row before repeating the action. A refused dialog keeps the words typed. |

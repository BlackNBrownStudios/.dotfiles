# hub tabs: the day and the work

What Overview, Home, Daily, Reports, Projects, Tasks and Flow show. The machinery's tabs are in [tabs-machinery.md](tabs-machinery.md), the keys in [keys.md](keys.md). Each tab draws what a `hub_core` reader returns, the one agent-web uses.

## Overview

Is everything OK? WORK, AGENTS and OPS, red first (`hub_core::cards::overview`). Each card is counted by its tab's own reader and shows `-` until that answers: a big number, a bar of `=` ok, `+` needs a look and `!` broken, the labelled counts, and the first place to look or why its read failed.

Under AGENTS sit the vitals (`hub_core::vitals`): a tally, then one line per question unless all are on target. A question not read is dim, never green. With `CC_GRAFANA_URL` set, a `graph` line links Grafana's Agents / Overview.

Last is DIRECTORY (`hub_core::sites::List::directory`): each section's systems by name and host, from the list agent-web keeps in `~/.config/agent-web/sites.json`. With no copy on this machine it says so.

## Home

What waits on you, read by `hub_core::home`. From the top:

- The work chain's strip.
- NEEDS YOU: one row per tmux session, so an ask stands for its session and its queue item. It holds pending asks, sessions waiting on a dialog, queue items waiting on you, human-sheet rows and reds. `hub_core::home::needs` ranks them until you pick a sort.
- SINCE LAST NIGHT: a row per area with its level and fix (`hub_core::briefing`).
- PROPOSALS: what analysis streams filed with `agent-propose`, one row per stream. Enter opens its table, Enter again the record: why, evidence, and what accept runs.

Running items are on Flow, each with its session. An empty section says nothing.

## Daily

The daily note's `## Focus` lanes item by item, then Done, the rollup and the note's other sections counted and named (`hub_core::focus`). Read-only: `notes focus` and the editor write it. It is off the bar; `hub --tab daily` opens it.

`o`, or `hub --tab outbox`, shows the outbox in its place (`hub_core::outbox`): the waiting lines, then Handled today, which says what intake did with each line, the row id and why.

## Reports

Reports filed for you, from `notes report list --json --all` (notes-cli owns the contract). Reading one here does not mark it read: agent-web does that.

- Today: what needs you, then today's reports and unread ones under a week old, then the day's digests and your notes.
- Archive: every other day with its count. An unread report past the week is counted in `N unread moved to archive`.
- Rundowns: the shepherd's kept rundowns in `~/.agent/shepherd/rundowns/`, newest first.

## Projects

Inner tabs Projects, Sprints, Deliverables and Ladder.

- Projects: one row per lab project (`hub_core::projects`), in flight first, with stage, version, priority, open and done counts, the open release window and its due day, pace (rows closed in 28 days over 4) and its running, waiting and queued items. Then the active queue items no card claims.
- Sprints: the sprint windows across projects.
- Deliverables: one row per open feature epic, those ready to verify first (`hub_core::deliverables`). `fleet-bench epics --json` takes about 10s, so it is read in a worker, only while shown, every `DELIVERABLES_REFRESH`.
- Ladder: stages.md at a glance. The Gate, Filer and Kinds tiles, Projects by stage (from `stages.json`, which the nightly `agentctl-project-index` writes), Requirements (read live with `project-stage-check --requirements --json`) and Coverage, each product's departments against what its stage requires.

### An opened project

Enter on a project opens its page (`hub_core::page`): a header with the release window, goal, Flow line, releases, alerts and next stage, then the inner tabs of `hub_core::layout::PROJECT_PAGE`. `hub --tab projects <name>/<inner>` opens one. A source that fails is named and the rest still shows.

| Inner tab | Shows |
|---|---|
| Overview | NEEDS YOU, IN FLIGHT with plan phases, SYSTEMS; Enter on a system opens Deliverables filtered to it |
| Sprint | Its open and queued windows, and the scored past ones |
| Board | Its rows, as on Tasks |
| Deliverables | Its epics; Enter opens Board searched to the epic's rows |
| Releases | The versions on the release line, its apps, then the Legacy fold |
| Changelog | What each version shipped |
| Stage | The next stage's checks not met, failing first |
| Activity | What shipped, the dev timeline and the agent note |
| Knowledge | Status, cadence, docs, ADRs, plans, lessons, sessions, outcomes, knowledge notes, asks and queue (`hub_core::space`) |
| Departments | One chip per department the project's type gets |

## Tasks

Every project's rows, human sheet and agent board, in the sheet's order: Epics, Now, Next up, Backlog, then Done newest first (`hub_core::tasks`, `hub_core::sheet_view::feed`). Tab reaches it, and `hub --tab board` or `hub --tab 'tasks id:=ar-1'` opens it, the second one searched. Focus rows are only counted, in the head line.

The selected row shows in full under the table in a window of 18 lines or more. WHEN is the queue state and the forecast day, or a closed row's date and PR; the forecast walks the sheet's order at the net closing rate of the last 28 days.

A write passes the row's raw line to the board writer (`kblab board write`), matched exactly, so a row edited since the read matches nothing, nothing is written, and the status line shows the error. Start is the exception: it runs `kblab dispatch promote`.

## Flow

What is queued, running and on a PR. The rail heads it (`hub_core::flow::Rail`, `flowline.rs`): the six main states with their counts, each link's moves in 24h and whether it is held or paused, then the open entry's detail and the verdict on each entry. A verdict that could not be read says so.

Under it is one table of the queue (`hub_core::queue`, from `kblab item list --json --state all` and `agent-queue stats --json`, never the store's files). It opens on `active`, every item not done, and a new pick on the rail sets its state chip. LANDS is `fleet-bench`'s estimate. A frame formats only the rows in view; `hub --once` prints every row.

- ACTIONS (`a`, `actmenu.rs`) offers the rows agent-web's buttons post, which depend on the item's state. They run through hub-core's action table, which writes the audit line.
- INBOX (`I`, shut at first) lists each waiting line with its source and the kept answer. Its controls are in [Flow inbox controls](../../agent-web/docs/flow.md#inbox-controls).
- CANDIDATES (`C`, open at first) is the first 30 of the agent board in rank order with each verdict, from the lease holder's `kblab dispatch list --json` snapshot, whose time its head gives.

An opened item shows its headers, links, timeline and HISTORY (`item_history`). With the gauges absent the inbox reads `-`, and so does the agent board once the snapshot is over an hour old, never zeros.

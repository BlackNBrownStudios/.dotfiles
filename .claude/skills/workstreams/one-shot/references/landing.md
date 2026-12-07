# one-shot: landing cases off the main path

The cases step 6 and step 7 of `../SKILL.md` name by section. Read the one the run is in.

## Work that can only run later

Work that can only run after a set time, a day of data or a night's log is not waited on. Land what is done, queue the rest with an `at:` tag and a task text that names the plan file (the `at:` rule in agentctl `QUEUE.md`; a new session's brief carries only the task text). That gated add sends a line tagged `#at/` to the outbox (inbox-triage files it as a board row), prints `inboxed <slug> -> inbox` and exits 5; mark those phases `- [-] <name>: waits on <time>, sent to the outbox` (its text names the plan file, which is how the filed row is found), and go to step 7. A session sitting on a `sleep` reads as STALLED, holds a dispatch unit, and holds back every row gated `#after/` on it.

## Blocked on another queue item

Work blocked on another queue item (one that fixes its red, or a PR that must land first) is not waited on either: nothing wakes an idle session when that item lands, and reap keeps this item in `running/`. Check the blocker first (`agent-queue show <blocker>`): done ok means carry on now.

- Record the open PR on this item, never on the blocker: `agent-queue set $AGENT_QUEUE_ITEM pr=<owner>/<repo>#<N>` (`set` refuses it on another item unless the PR body names that item, bk-306).
- Gate first when the blocker only sets the landing order (this item is `after:` it, or a PR must merge first) and your branch does not build on its change: run the project's gate without its land step now (its CI doc names it), so the pool works while the line waits, and the queued step is only the landing, whose gate-and-land re-checks a green the blocker's merge made stale. Why: a gate handed off with the landing leaves the runners idle and the PR red on a missing gate line.
- Queue the rest: `agent-queue add --project <p> --priority low --after <blocker> "<next step, naming the plan file, the PR and its branch>"` (pass `--after <blocker>` yourself: a follow-up that says land, filed from an item with a PR recorded, gets the item's own blockers when you pass none) (exit 5: it prints `inboxed <slug> -> inbox`, and inbox-triage files a board row gated `#after/<blocker's row>`, which `fleet-dispatch pull-after` starts when the blocker closes ok), and mark the phase `- [-] <name>: waits on <blocker>, sent to the outbox` (the task text names the plan file and its branch, which is how the filed row is found). A blocker that closes failed leaves that gate dead, never released (`agent-queue gate after/<blocker's row id>` says so), so the wind-down note names the blocker.
- Wind down without `auto`, as `--pr-only` does: once the session is gone, reap parks this item in `review/` and closes it when the PR merges.

## Blocked mode

A red gate you cannot fix, or a hard gate with nothing else in the task left to build (the `go` hard-stop pauses only that action). A red that another queue item fixes is not blocked mode: it is "Blocked on another queue item" above, which queues an `--after` item instead of filing an ask. File the blocker with `agent-ask post`, which is what `fleet-dispatch reap` reads to hold a live session's item in `waiting/` (a bare `agent-queue move <slug> waiting` goes back to `running/` on its next pass), and finish with the blocker and the exact next step. With no board row behind the item, stop there and leave the window open: reap fails a row-less item whose session is gone (`fleet-dispatch` `ask_rule`). With a row, run `/wind-down auto` last. When its step 1 reads `keep: land it` (an open red PR is unlanded work), stop there without arming: the ask is filed and the window stays. With nothing unlanded it reads `now` and closes, and the teardown sets the ask to reopen this conversation on the answer. Why: the close flow reads a quiet session whose only blocker is its own ask as `now` (ar-1865).

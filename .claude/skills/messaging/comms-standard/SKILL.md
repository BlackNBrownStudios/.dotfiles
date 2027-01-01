---
name: comms-standard
description: >-
  The standard for anything the fleet writes for the human: pages, briefing, rundowns, status, PR bodies, client EODs, UI text, chat answers. Use before writing or changing one, or for "why is this message bad". Prose tells: de-ai-writing.
metadata:
  category: messaging
  tags: [writing, notifications, briefing, status, standards]
  system: [any]
  reviewed: "2026-11-19"
---

# comms-standard

Every message the fleet sends the human follows these rules, whether code or a model writes it. Each channel's numbers (length budgets, item caps, emoji, banned patterns) live in `~/.config/comms-lint/channels.toml`. `comms-lint` checks a message against them, and `comms-lint report` grades everything the fleet has already sent. Prose tells (dashes, "not X but Y", stock phrases) belong to `de-ai-writing`, and the lint runs its `check.py` on prose channels. The work voice for replies to a colleague is `work-comms`. Agent-to-agent messages are `fleet-comms`.

## Scope and triggers

Covers every message the fleet writes for the human to read: pages, the briefing, the Morning block, rundowns, status, PR bodies, client EODs, UI text and answers in chat.

Use before writing or changing one, or when asked why a message is bad. Prose tells: `de-ai-writing`. The work voice: `work-comms`.

## Rules

1. The first line stands alone: what happened, or what the reader must do. Why: a lock screen, the Morning block and the ntfy list show only that line. Checked: `lead-too-long`.
2. A "needs you" item is one verb, one action, and where to do it. Why: the briefing's `-> do:` runbook hints were a paragraph nobody acts on. Checked: `forbid` on `-> do:`.
3. Plain words first, ids after the point. An ask id, a session slug, a PR number or a path may appear, but never as the first word. Why: "lusBbd (unity-core-playground, session ended (prompt_input_exit))" buried the question. Checked: `lead-id`, `item-id`.
4. One message, one subject. In a pushed message, a group of N becomes the count, the top three, and a link to the rest. Why: the briefing put 7 stale asks on one 2 KB line. Checked: `items`, `item-too-long`.
5. Priority is how soon only the human can act. See "Priority" below. Why: in the week to 2026-11-05 the phone buzzed 63 times a day, 55 of them for recoveries. Checked: `quiet-buzzed`, and the report's buzzes per day.
6. Write the state and what it blocks ("dispatch is stuck: nothing started in 3h"). A line about the fleet's own activity ("escalated hub:3") leaves the reader to work out what it means.
7. A number earns its place only by changing a decision, and comes with its baseline ("63 buzzes a day, target under 15"). Why: "223 page(s), 110 high" means nothing without the normal value.
8. A status update has one shape (Status shape below), for the human and for a client alike. Why: one shape is scannable, and the client EOD and the fleet rundown answer the same question. Checked: channel `status`.
9. A pushed message (a page, the briefing, a rundown) says only what is new since the reader last looked. An answer in chat says what the reader needs to follow it, old context included. Why: the same trip paging on every flap teaches the human to ignore the phone, and an answer cut to the delta left the human asking what it meant.
10. The numbers are data in `channels.toml`, never in the generator. Why: tuning a channel should not need a code change. Checked: `comms-lint` rejects unknown keys.
11. ASCII only, and prose passes `de-ai-writing`'s `check.py`. Emoji go only where the channel allows them (client Slack channels, within a budget). Why: symbols read as machine-written, and client Slack has its own voice. Checked: `non-ascii`, `emoji`, `prose`.
12. A generator written in code ships a test that lints its output, so CI fails when the output drifts. Text a model writes is graded by `comms-lint report` instead of being blocked. Why: code drifts silently, and a page must never be held back by a lint.

## Priority

Every page goes through `agent-notify` to ntfy. The phone buzzes only at high and urgent. Choose the level by what the human has to do:

| Level | Phone | Use for |
|---|---|---|
| urgent | buzz + pop-over | Prod or infra down, or overnight tests red: only the human can fix it, now |
| high | buzz | Only the human can unblock it, and waiting costs something within the hour |
| normal | silent | Something the human should see today. The briefing and agent-web carry it too |
| low | silent | The fleet handles it itself, or it recovered. Recoveries and all-clears always go low |

Several act-now items within one pass go out as one page (rule 4). A self-healing condition at high trains the human to ignore the phone. The four words mean the same on every scale: `~/.local/src/docs/priority.md`. Each watch's level is its `severity:` (`grep -h '^severity:' ~/.agent/watches/*.yaml`).

## Channel shapes

**Page.** The title is a subject of 40 characters or less. The body leads with the state in plain words, then one action, then an id if one helps. A page about a fact another caller may page too passes its key, `-d <key>`, so the fact pages once; the key forms are in the header of `agent-notify`. Example: "Nightly tests red for 5 days, no session owns it. Pick an owner on the agent board (playground-nightly)."

**Report** (`notes report add`, through the `inbox-report` skill; channel `report` lints the summary). Report or page: anything longer than a page's 300 characters that the human reads at leisure is a report, and it pages only when it needs the human (`--needs-you`). A page points at a report by its id and never repeats it. The title names the subject. The summary is one to five lines: what was found, what was done, what waits on the human; its first line is what the inbox's Reports section and the Reports tab show, so it stands alone (rule 1). The body holds the detail, every claim named by the run, PR or row that proves it.

**Briefing** (`refs/<date>/briefing.md`, the human overview `hub briefing --md` renders). A headline that opens "As of" ("As of Fri 06:45: 3 things need you. Yesterday 246 PRs, 12 urgent, 89 fixes."), then `## Needs you`, no more than 5 items of one line each, a group of one kind folded into one. An item leads with the action, then the place, and ends with the id ("Answer this ask: Send the post (dotfiles, 9h, ask dNreTJ)"; a kind with no action of its own, such as mail, says its text); it is a `next` text (`hub_core::briefing::next_line`), cut in its words so the id is never the part that goes. Then `## Landed yesterday` (product changes, urgent and high first, then fixes; the fleet's own tooling is one count line), `## Projects` (one line per project that merged, went red or shipped, red first, at most 8 and an "and N more" line, each ending in its lab summary link or its anchor path), `## Builds and releases`, `## Overnight`, `## Money`, and one `## Agents` line that links `agents.md`. Each section is required (`require`), the first five capped. **Agent briefing** (`refs/<date>/agents.md`, channel `briefing-agents`): the briefing as it was before the split: `## Needs you`, `## Areas` (one line per area: Infra, Sessions, Workers overnight, Nightly, Delivery, Costs, its level, then one sentence), and everything else under `## Details`, where only the page-wide checks apply.

**Morning block.** The outbox and inbox links, the briefing link with its top three Needs you items copied as they are (notes-cli re-cuts nothing; the rest are counted on the link line), yesterday's shipped line and the knowledge line. The headline sits under the note's title. Eight lines at most.

**Status shape** (rundowns, wind-down notes, lab status, day summaries, client EODs). Group by project, then (a lab STATUS block puts each label on its own line, `--channel lab-status`):
- Done: what landed, one plain line each, with the link at the end.
- Doing: what is in progress and how far along it is.
- Next: what comes next, in order.
- Needs you: rule 2 items, or "nothing".

A client update adds what the job config asks for, such as a greeting, a heads-up section or an internal section.

**PR body.** The change and why it was made, in the first line. What it removed (or why nothing could be removed). How it was verified.

**UI text** (agent-web, the hub TUI, trader, any page the human reads). In hub-core it is a role (`hub_core::display`: title, sub, chip, next, note), whose caps are `[channel.ui]` in channels.toml (`ui.md` rule 16); `comms-lint --channel ui --role <role> -` checks one text, and `hub ui-text --json` is what the report grades. The bullets are what each role says:
- A label or heading is a noun the human already uses ("Queue", "Questions for you"). Internal terms ("ptask", "oneshot", "lane") stay out of it.
- A chip is a state in one or two words ("running", "needs you").
- A button is the verb for what happens ("Approve", "Restart session").
- An error says what failed and what to do next ("Could not load the queue. Reload, or check agent-web's log.").
- A summary line is a sentence that starts with its subject ("Queue: nothing can start now."), and an id comes after the point (rule 3).
- An empty state says what would appear there and why it is empty.

**Answers in chat** (a session answering the human in conversation). The reader built the system but has not looked at this part lately. Keep the system's own names (the UI rule against internal terms does not apply here) and make the answer explain itself:
- A question gets an answer first, and the work waits. Write the finding as soon as the cause is known, and a one-line progress note ("checked X and Y, looking at Z") rather than more than about 5 tool calls with no text. Offer or queue the fix; start it in that turn only when the human asked for one or it is an automated lane's (the lever bullet). `claude-recall answer-lag` measures it.
- Explain in plain words. A system name (shepherd, dispatch, lane, pace, queue item, pass) gets a few-word gloss the first time it appears ("dispatch, which starts queued work"). When the finding depends on how a piece works, say how in a sentence or two, after the finding. The reader should not need a follow-up question to understand it.
- Say where a task is with the place word `kblab item where` prints (in the inbox, on the board, in the queue, running, in review, done) and its row id: "ar-12923 is on the board, after ar-12922". "Queued" means in the queue and nothing else. Why: one word for two places left the human asking where the work was (2026-12-31).
- Lead with the finding and its cause, measured against the last point the system recorded (the previous pass report, the last summary). A number appears only when it moves the finding.
- End with the one lever you would pull and why. Pull it yourself when it is an automated lane's; for the human's own sessions, recommend it. "That is your call" with no recommendation is not an answer.
- "What is waiting on me" gets every open item, in one table (`#`, what it is, id), numbered straight through so the human can reply "do 3 and 7". One line above the table says where to start and why. Why: a list of only the asks hid 18 of the human's own tasks (2026-12-30), and the human found the grouped table very helpful.
  - Sources: the `needs` list of `hub needs --json` (questions and sessions) and `kblab board show` (rows with `owner` human and `type` not epic). An item in both is listed once. The asks in `parked` get one count line under the table, since the human set them aside.
  - The `decisions` list is the daily Decisions batch: asks the judge levelled below critical, which the human clears in one sitting on Home's Decide fold. It gets one count line under the table pointing there, and its asks get no rows; a session raises only its own ask from it. Why: 145 of 149 asks relayed in session (2026-12-28 to 12-31) were other sessions' batch asks, raised one at a time a median 8h after posting, so the human answered 30 to 50 a day by hand (ar-13063).
  - Groups: each item goes in the first it fits, in this order, empty ones left out: Holding up work now (a question or session that stops running work), Security (a leaked or exposed key or password), Decisions (a choice to make), Hands-on (be there, plug in, or test by hand), Money (pay, cancel or check a bill or plan), Setup (a key, store or payment switch to turn on).
  - Within a group, the nearest deadline comes first, then priority.
- A reader who says they have lost the thread ("catch me up", "what is going on here") gets the `catch-up` shape, which adds the session's purpose, what it did, and each option spelled out.
- Why: on 2026-11-06 an answer about the fleet's burn spent its length on the shepherd's budget cap, which the question did not ask about, and ended with no recommendation (the lead and lever bullets). Answers that used bare system names with no gloss left the human asking "what are you asking?" and shipped the wrong change on a bare yes (the plain-words bullet; dotfiles lessons 2026-11-07 and 2026-11-19). On 2026-11-19 "why have we been stuck at 16/27?" got 31 tool calls, then code, and no answer until the human interrupted; over the 3 days before, 312 of 1042 typed questions passed 5 calls before any text and 89 edited first (the first bullet). The map of the system and its instruments is `~/.config/agentctl/ARCHITECTURE.md`.

## Steps

1. Writing or changing a generator: find its channel in `channels.toml`, or add one along with a `source` that the report can read. Shape the output to the channel, then add a test that runs `comms-lint --channel <c>` on the generated output.
2. Writing a message by hand or as a model: write it, then `comms-lint --channel <c> -`. Fix every finding, or say why it stands.
3. Grading: `comms-lint report --since 7d` shows each channel's pass rate, its top findings, its worst messages, and the buzzes per day by sender. The briefing's evening run stores it nightly as `comms-lint snapshot`; the morning briefing carries its `comms-lint line`, and `fleet-triage retro` files a board row when `buzzes_per_day` or `comms_pass_pct` is past its threshold. Row streams (board writes and proofs, asks, queue items, the shepherd log) are `group = "rows"` channels and grade apart as `rows_pass_pct`, so their volume never moves `comms_pass_pct`. A recurring finding gets fixed in its generator. When a rule turns out wrong, change it here or in `channels.toml`, never in the generator.
4. Each week, read the snapshot's worst messages. One that broke a rule the lint missed becomes a file in `tests/fixtures/comms/<channel>/fail/`, with its ids and hosts replaced, and the rule is tightened in `channels.toml` in the same PR. The fixture replay case in `tests/unit/comms_lint.bats` runs every file there, plus each `pass/` file.

## Do NOT

- Do not block or delay a page because it fails the lint. Fix the generator.
- Do not copy these rules into another skill or doc. Link to this one.
- Do not add a channel without a `source` unless its messages are written nowhere, and then say so in `channels.toml`.

Key reference for `channels.toml`: `references/channels.md`.

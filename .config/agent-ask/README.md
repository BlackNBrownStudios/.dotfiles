# agent-ask - the human<->agent ask queue

The two-way channel a headless agent uses to ASK the human a question and later READ
the answer. Fills the gap where a blocked agent could only fire a one-way `agent-notify`
and stop. This is the shared data source behind the `prefix g` agent-bridge surface and
agent-web's asks list.

- CLI: `~/.dotfiles/.local/bin/agent-ask` (public, symlinked into `~/.local/bin`).
- Store: `~/.agent/asks/{project}/{id}.md`, one flat `key: value` file per ask. `AGENT_ASK_ROOT` moves the store for every script and binary that reads it (agent-ask, fleet-sessions, agent-queue, agent-proof, session-outcomes, the 88-ask-filed hook, agent-core, hub-core). The systemd path units (`fleet-state.path`, `agent-ask-deliver.path`), the comms-lint channel glob and agent-web's file watch name `~/.agent/asks` literally and stay on the default.
- `{project}` is ALWAYS the canonical name (resolved via `shared-hooks/project-name.sh`),
  so an ask lines up with `sessions.jsonl` and the queue.

## One record for "waiting on the human"

An ask file is the only record that something waits on the human, for attended sessions as much as headless runs. The sessions and boards around it work like this:

- An attended session asks in its conversation and runs `agent-ask post` in the same turn, then ends the turn on the question card `post` prints (the question and its numbered options), never on "filed as ask X". `post` does not page: the shepherd's "N need you" page and the briefing cover pending asks.
- `.claude/hooks/stop-post.d/88-ask-filed.sh` blocks a turn that ends waiting on the human (`agent-panel asks-human`: a question, a step for them to take, an open dialog) while the session owns no pending ask.
- The human answers either in the session ("What a reply does" below) or from a board (`agent-ask answer` records it, and its delivery types the answer into the live session's pane).
- A question has one home, its ask file. It stays pending until the human answers or drops it, or it settles itself ("Asks that settle themselves"), also after its session ends: nothing marks it stale and nothing copies it onto a board. The card says "session gone", where the answer will go, and that g reopens the session when it is a Claude conversation; an owner with no Claude transcript (a Codex thread) is answered on the card.
- An answer that no live session takes and no `resume` consumes becomes one plain agent board row, `<question> -> answered: <answer> (ask <id>)`, so the work it decides is not lost. An open twin (notes exit 3) or the outbox (exit 4) carries it too; a board that refuses the row fails the delivery, and its `delivery_note` names the refusal, so the boards show it not sent.
- On the terminal: `Prefix y` opens the questions panel (`.local/src/tmux/questions.sh`): every pending ask in a list, each row marked `LIVE` (a running session waits, from `agent-ask live-sessions`), `dead` (its asking session ended) or `none` (no session filed it, sorted with the live ones) and its question, live rows first, with under it the judge when it did not defer (`judge leans answer`, `judge answers at HH:MM` for an armed ask, `judge error`; a deferral or an unjudged ask is bare, the card says which) and the session's registry title, the selected one's card beside it (pgup/pgdn scroll it), answered in place; parked asks stay hidden until `P` (see Parked asks below). Enter records the answer and returns: the row stays, tagged `sending`, below the open questions until its delivery goes out (`list --undelivered` adds those rows, `wait-delivered` reloads the panel when it ends), and the cursor moves to the next question. A failed delivery stays a `failed` row with its note until `d` then enter clears it (`delivery-seen`). Nothing locks while one sends, a dialog press included. The `Prefix g` preview shows the card above the pane.
- fleet-sessions NEEDS, the agent-panel `A` mark, the agent-web Waiting tab, the tmux status glyph and `fleet-bench asks` all read these files. None of them guesses from the chat text.
- A human-only action the session will not wait on is a human-sheet row, not an ask, so it does not hold the session open.

## Ask or act

A session asks the human only for what it can neither do nor decide itself. This section and "What a reply does" are the one home for the ask rules a session follows; the skills and hooks link here.

- An action (run, click, sign in, label, merge, re-run): `~/.local/src/docs/capabilities.md` decides. Do every action outside its human-only table yourself. An ask for one inside it carries a `capability: <key>` line in `--context`.
- A decision (taste, a private fact, an approval, anything external): post it. The judge's policy (`policy.md`, "The answer judge" below) decides which ones it answers and which wait for the human.
- A plan phase another PR already landed is not a cancel and needs no ask: tick its box with that PR and stop, and the queue closes the item (`landed_by_other`). Cancelling work the human asked for does need one: an ask with a `cancel` or `drop` option, answered so (`agent-queue` `cancel_guard`, contract.md).
- To ask, ask in the conversation and run `agent-ask post` in the same turn, then end the turn on the card it prints ("One record" above). The flags and the rules `post` checks: "A question is one line" below and the `fleet-asks` skill.

## What a reply does

When the human types into a session, the UserPromptSubmit hook `shared-hooks/ask-settle.sh` runs `agent-ask settle-session`, which takes every pending ask the session owns off the human's list:

- A reply that picks one of the ask's options answers it with that option. A pick is the option or its card number ("rows", "2", "option 2") leading a clause, with only approval, filler or pick words before it ("ok b", "go with b", "no, wait for the row"). A reply holding a `?` picks nothing, and neither does an option inside a sentence about something else ("still many rows"): that reply leaves the ask pending and prints one `agent-ask: ask <id> ... stays pending` line, and the session answers the human in chat and relays a pick it reads there (`agent-ask answer --by human --quote`). 2026-12-06 a question recorded option `rows` of a decision sheet (ar-7791).
- A reply that agrees and names no option answers with the recommendation. That holds only when the ask is the session's one pending ask, has a recommendation and no other session shares it. It agrees when it is a bare yes ("yes", "sure do it", "ok go off your rec": approval and filler words only) or ends in two or more of those words after a clause break ("why ask me, do it"). A `?` or a veto word (`AGENT_ASK_YES_VETO`: a no, a hold, or a word that makes the yes conditional or later, such as but, then, unless, after) makes it no answer.
- An ask with no options takes the reply as its answer, unless the reply is a question or a slash command.
- Any other reply cancels the ask as `replied in session` and prints one `agent-ask: ask <id> ... was cancelled` line, which `ask-settle.sh` hands the session as context. The session then answers the human in chat. It posts a new ask only when a later step changes the question, never the same one again.
- Some asks stay as they are. A prompt the fleet typed (`.config/agent-panel/typed-prefixes.conf`: `/wind-down`, a restore, a dispatch brief, a resume, a board's `Answer to ask <id>:`) or one the harness submitted (`.config/agent-panel/harness-prefixes.conf`: a task notification, a peer's message, an idle or delivery notice) settles nothing. A parked ask settles only on a picked option. A reply that would cancel (the case above) leaves an ask a queue item waits on pending, and only takes this session off a shared blocker ask.
- The same reply also reviews a judge answer on the ask ("The answer judge" below).

## Design: async is primary

The main producers are headless (timer runners, queue items) and CANNOT block.

So the first-class flow is: post-now -> exit -> answer-later -> consumed by the ask's
`resume` command, which the answer's delivery hands to `ask-resume`. `post --wait` (block until answered, print the answer) is a
SECONDARY convenience for an attended agent only; producers never use it.

## A question is one line

`post` refuses a question that does not end in `?` or runs past `AGENT_ASK_QUESTION_MAX` (150) characters, because the question is what the human reads first on every surface. The detail goes elsewhere:

- `--context "<why, what it blocks>"` is the `why:` line under the question. It names every session term the question, an option's meaning or `--why` uses (camelCase, a dotted name or file, snake_case, a `--flag`, an id like `ucp-526`, a backticked span; double-quoted text is exempt), and opens with one plain-words line saying what each is: `post` warns on stderr about a term the context never names, and files the ask anyway (the human released the refusal on 2026-11-22, after it refused 318 posts). Why: 2026-11-09 YVyqvq led with `scale.net.botsPredicted` and the human could only ask what was going on.
- `--options 'now=ship it today|later=wait for review'` gives each option its meaning, and every option needs one: `post` refuses a bare `a|b`, and comms-lint's ask channel reports one as `bare-options`. The slugs alone stay in `options:`, which agent-web, settle matching and the judge read; the meanings go to `option_notes:`, pipe-aligned with them.

`agent-ask card <id>` prints the card: who asks (`<slug>:<agent number>` and the project, as the panel row reads), age, the question, numbered options with their meaning (a long one wraps under itself) and `(recommended)` with its `because:` line, the why, the answer once there is one, and last the judge line: `Judge: <what it did or would do> (<rule>) - <reason>`, such as `Judge: answered (ship_deploy) - rules say land it`, with `deferred` for a call that left the ask to you, `, overridden: <option>` after a live answer you overrode, and `Judge: not judged` before any call. A pending ask also has one line saying where its answer goes: `answer releases: <items> (on <options>)` for queue items held behind it, then its `resume` command, the asking session, or a board row. Under it, one labelled block each, only when it has data and capped so the card reads on one screen, the story of the asking session: `from` (queue item, runner, tmux session, Claude session live or ended), `request` (the registry title and the session's first typed prompt, 3 lines), `you said` (the prompt the asking turn answered, when it is a later one, 2 lines), `it said` (the newest text of that turn from `agent-panel said`, without the question, its option list, tables or code, 6 lines; an older block when the newest only repeats the ask), and `telemetry` (the nightly `agentctl-session-outcomes` row: friction with its rank this week and its terms, cost, wall time, PRs, when observed). `post` prints the card alone into the asking pane: that session already holds the story. The questions panel shows that card beside the list (each row is `<slug>:<agent number>`, the project's `trackers.<project>.slug` or its initials, then age and question): `1`-`9` then Enter answers, `t` types an answer (the header names the question, the `answer>` line starts empty), `g` goes to the asking session, and one that has ended it reopens first through `fleet-dispatch start --resume` (in the directory it started in, as window `ask-<id>` of the session that directory routes to), or says why it cannot (an owner with no Claude transcript, such as a Codex thread, is answered here), `d` then Enter drops it, `ctrl-/` moves the card under the list or hides it, Esc closes. The header and footer sit in the list column, so they wrap to fit it. Answering or dropping needs Enter, so a stray key sends nothing. Enter shows `sending ...` in the footer and the card at once and sends in the background; until it is through every key says so and does nothing, so a second Enter sends nothing more.

## One open question per session

`post` refuses a second pending ask from the same Claude session (`claude_session`), names the one already open, and exits 2. Several decisions become one question: options such as `take-all=<each recommendation>|one-by-one=go through them here`, with the per-decision detail in `--context`. To replace the open one, `agent-ask cancel <id> superseded` first. So every board reads one row per asking session. A post with no session id (a bare shell) is not checked. Why: by 2026-11-05, 22 sessions had posted bursts of 2 to 6 asks minutes apart, 54 extra rows, one trader session 6 in the same second. Test: `tests/integ/agent_ask/agent_ask_post.bats`.

## One ask per blocker

An ask that waits on something outside the session that stops other sessions too (an account's billing, a quota, an outage) names it: `--blocker <owner/repo>:<cause>`, the cause one word (`billing`, `quota`, `outage`, `auth`) or, for a human-only action, its `capabilities.md` key as `human-actions.conf` writes it (`gate-label`, `local-auth-state-gh-workflow`), stored lowercase with any github URL, `git@github.com:` or `.git` taken off the repo. When a pending ask already carries that `blocker:`, from any project, `post` files nothing (one lock spans the lookup and the new file, so sessions that hit it at once file one ask): it adds the session to that ask as another `claude_session:` line (the first stays the asker), prints that ask's id, and shows its card to an attended session. Every reader of `claude_session:` lines (agent-panel, fleet-sessions, `88-ask-filed.sh`) then counts the ask as that session's too, and the boards show one row. The answer goes to every one of them: `deliver` types it into each live session (a live judge answer at post goes out the same way to every session but the asker, which reads it at post), `reopen-on-answer` records the calling session as a `reopen:` line, and `reopen` restarts each such ended session (an attached one in window `ask-<id>-<sid prefix>`). A reply in one session that names an option answers it for all; a reply that would cancel it only takes that session off while others still wait. A blocker ask leaves room for one question of the session's own, but a second, different blocker is a second question; a post with `--resume` stays its own ask. When the last session that asked for a reopen leaves, the reopen resume is cleared. A post that names no `--blocker` and no `--resume` still gets one when its question and option meanings name exactly one human-only action listed in `human-actions.conf` (`AGENT_ASK_ACTIONS_CONF`: the gh `workflow` scope, the gate-change label), the key the row's key (`kblack0610/fleet:<cause>`); a post that names two of them stays its own ask. The join reuses the lookup above, so the post prints the kept ask's id and no board row waits on a folded one. Why: on 2026-11-16 GitHub billing on `.dotfiles-private` drew 9 pending asks, one per session, and on 2026-11-27 one action (the workflow scope) was asked 9 times in 3 days. Test: `tests/integ/agent_ask/agent_ask_blockers.bats`.

## Asks that settle themselves

On 2026-11-19, 25 of 44 open asks needed no human. The closers below handle those cases, and each keeps the file and writes why it acted. Nothing goes to a board.

- A pending ask whose question names one board row (`<code>-<n>`, a tracker code from project-map.json) is cancelled by `expire` as a duplicate once the human answers another ask that names the same row, if that answer came after this ask was posted. The wording does not matter, and approvals and audits count too. Only the human's answer counts (`answered_by: human`, or empty in an old file). The closer skips an ask a live session or a queue item waits on. Why: on 2026-11-22, hc-820 had three asks pending, each worded differently, and ar-4328 had a retry ask beside a judge audit. The judge's same-question join never reads an approval or an audit.
- A pending audit whose question names one board row is cancelled by `expire` as moot once that row's queue item (the item whose slug is the row id) lands, if it landed after the audit was posted (`outcome: landed`, `finished` later than `created`). It has the same guards as the closer above. Only an audit: a question or approval posted before a landing (deploy it?) is often about what comes after it. Why: on 2026-11-23, audit 9sW8iy of the judge's retry answer on tr-186 stayed pending after tr-186 landed (home-config#1411), since the judge's `settled_by` never reads an audit.
- An ask whose question says today or tonight (also this morning, afternoon or evening) is cancelled by `expire` when the day it was posted on is over and at least `DATED_HOURS` (park.conf, 12) have passed since it was posted. The closer skips an ask a queue item waits on.
- An audit nobody reviewed within `AUDIT_HOURS` (park.conf, 24) is cancelled by `expire`. It counts as silence, the same as an unanswered audit did before.
- `expire` parks an ask older than `IDLE_DAYS` (park.conf, 3) when no live session waits on it, no queue item holds it, it has no resume command of its own, and it has no check (An ask with a check). A parked audit waits out its park too. The park runs for the ask's PARK_DAYS and writes `parked_by: idle`. If the ask comes back from that park still idle, it is cancelled. A park or unpark by hand clears the mark.
- The judge sees the older pending asks, never the holds: a hold the human set narrows by `agent-hold grant --ask <id>` (rows, epics, plans or sessions; the ask is the human's `grant` answer naming them), which the queue's gate reads, not by its reason text. Post such an ask with the options `grant|hold`: `agent-hold release` answers `grant` to each open ask whose options are `grant` plus only `hold` or `keep` and that names the released hold and no other one still set, as the human from their own terminal and as the agent otherwise; an ask only the human answers is cancelled then, since its hold is gone. When `settled_by` names `ask:<id>` for an older pending question, this ask's sessions and reopen lines move to that ask, and this ask is cancelled `joined <id>`. At `post` the asker gets that id back, the same way a shared blocker works, and a `post --wait` already waiting follows the join. None of this applies to an approval, an audit, an ask a queue item holds, an ask with a resume command of its own, or, for a join, an ask with no session or with a `blocker:` key. When the queue's holds cannot be read, nothing closes.
- `assume-due` runs `expire` on every pass.

## An ask with a check is answered once the check passes

An ask that waits on an act (a login, a key restored, a host back) can carry the proof that the act is done: `check:`, a command that exits 0 once it is, run on the ask's `host:`. `post --check '<cmd>'` gives it one (one line, run with `bash -c`) and refuses the ask while the check already passes here: rerun the step that failed, and if it still fails, find the real cause. `agent-ask check <id> '<cmd>'` gives a pending ask one later, from the machine it should run on, and answers it at once when it passes: the asker that finds the act done gives that proof, never only a `recommend` why, which is a claim no pass re-runs. Each fleet-state pass, `assume-due` runs every pending ask's check on its host (here, or a roster worker through `fleet_host_run`, `AGENT_ASK_CHECK_TIMEOUT` seconds) and, once it passes, answers it as the judge (rule `check`) with its recommendation when it has options and one, else "done: ...", which delivers to every waiting session and releases the queue items held on it. `sweep` does the same, parked asks included. A failing or unreachable check, an approval, an audit, a human-only ask, an ask whose answer would not release every item held on it, or one at the human floor (it names the judge's own authority, or its answer could take the human's own work off the queue) stays with the human; `expire` never closes an ask with a check. An ask that says gh is signed out (a question asking for `gh auth login` or saying gh or GitHub is signed out, logged out or lost its login, or a `<host>/gh:auth` blocker) gets the check `gh auth status --hostname github.com --active` with no flag. Why: on 2026-11-17 gh was back by 16:30, but asks filed at 17:00, 17:02 and 18:18 said it was still signed out, and 4 waited 6h on the human; on 2026-12-03 ask Rc359I's why said razer ssh worked since 12-02 14:20, and the high H2 item held on it waited for the human until 12-03 10:36 (ar-7494). Test: `tests/integ/agent_ask/agent_ask_blockers.bats`.

## Verbs

```
agent-ask post [opts] "question"          create a pending ask; print its id
  --project P     canonical project (default: resolve from $PWD)
  --profile X     profile section (personal / a job profile)
  --session S     link to a sessions.jsonl session id
  --agent A       who asked (kb-coordinator, shepherd, ...)
  --task T        link to a Focus task key, tracker ticket or queue item (default: $AGENT_QUEUE_ITEM; ask-resume gives the resume item that item's board row)
  --kind K        question | gate | approval  (gate/approval default options: approve|hold; a gate is judged, an approval is the human's)
  --options a=..|b=..  pipe-separated choices, each with its meaning (required; post refuses a bare a|b)
  --context TEXT  why it is asked and what it blocks (the card's why: line)
  --recommend O   the option you would pick; must be one of --options
  --why TEXT      why you recommend it, one sentence (the card's because: line); needs --recommend
  --check CMD     a command that exits 0 once what the ask waits on is done; refused while it passes, answered with --recommend once it does (An ask with a check)
  --blocker R:C   <owner/repo>:<cause> outside the session; a pending ask on it takes this session instead (One ask per blocker)
  --resume CMD    the command that consumes the answer: a prompt for the ask-resume agent (e.g. /bug-bash resume) or `run: <command>`; a bare fleet command is refused
  --wait          SECONDARY: block until answered, print the answer to stdout

agent-ask list [project|--all] [--pending|--parked|--open|--answered] [--undelivered]  TSV: id project profile status kind question options task answered_at resumed_at recommend created session closed_at closed_reason claude_session judge answered_by option_notes context recommend_why judge_rule judge_reason answer_note assume_at resume parked_until (parked_until is filled only while the ask is parked; new columns only ever go at the end; option_notes is the `--options` meanings joined by `|`)
agent-ask count [project|--all]             a project's pending asks, parked ones left out; --all is Home's Question count (hub-figure), ? when it cannot be read
agent-ask show <id>                          print the ask file
agent-ask card <id>                          print the question card
agent-ask decision <id>                      the human's answer on one line, for the brief of the item it released
agent-ask trace <id> [--json]                the Full log: timeline (posted, judged, armed, disarmed, answered and by whom, overridden, delivered or not sent and why, resumed, closed), the judge's calls.jsonl line (agent, model, time, cost, tokens, prompt sha, exit, raw) and its Langfuse session link (`SO_LF_URL` and `SO_LF_PROJECT` of the private nightly-measure.conf)
agent-ask target [--reopen] <id>             the live asking session as an agent-panel jump target; fails saying why, a session live on a fleet worker included. --reopen starts an ended one through fleet-dispatch start --resume, in its first cwd and that cwd's world, as window ask-<id>
agent-ask live-sessions                      the Claude session ids running now (what the questions panel and the card read to tell a live session from a dead one)
agent-ask titles                             Claude session ids on stdin -> `<id><TAB><title>` from the session registry (card and questions rows)
agent-ask answer [--by who] <id> <answer...> record answer; status->answered; queue its delivery and return; --by human (default from a board) | judge | shepherd | agent sets answered_by; inside an agent session (`CLAUDE_CODE_SESSION_ID` or `AGENT_QUEUE_ITEM` set) the default is `agent` and a bare `--by human` is refused, so `human` means a board, a reply typed into the session, or a relay with proof: an attended session (no `AGENT_QUEUE_ITEM`) answers `--by human --quote "<their words>" <id> <answer>`, accepted only when one entry of its own transcript newer than the ask (`agent-panel human`: a typed prompt or a dialog answer, never a paste or a prompt the fleet typed) contains the quote and has the ask id in its words or in what they were shown, and, on an ask with options, the answer is one of them and the words do not contradict it (neither the quote nor the whole entry names another option; words that name no option, such as "yes, go off your recs", are the human answering and the session reads which option they mean); it records `answered_by: human`, `relayed_by: <session>` and `answer_note: relayed in session <sid>: <quote>` (prefixed `the session's reading of their words as '<option>':` when the words name no option), and anything short of that is refused naming the missing piece (the boards strip those variables). An agent answer reads "answered by another agent session" in the asker and only fills a pending ask. Any answer, the judge's or an agent's too, releases the queue items and board rows held on the ask (agent-queue `ask_pending`). An agent answer is refused on an ask that needs the human: an approval, one the judge marked `judge_human_only`, or one at the human floor (it names the judge's own authority or could take work the human asked for off the queue, "The answer judge")
agent-ask deliver <id> | --all               run a queued delivery: type the answer into the live session, else a board row; run `resume`; start the queue items it releases
agent-ask delivery-seen <id>                 the human read a failed delivery's note; it leaves the boards
agent-ask wait-delivered <id>                block (inotify) until the delivery leaves queued and delivering, then print it; AGENT_ASK_WAIT_TIMEOUT (120 s) is the guard
agent-ask judge <id>                         the answer judge's call on one pending ask, replacing any older verdict (post runs it in the foreground); an answered ask is refused
agent-ask sweep [project|--all]              judge every pending ask again and answer each live one as the judge through `answer`'s delivery, or arm it when its type has a wait; prints `<project> <id> answered <x>|armed <x>|yours <rule> <reason>` per ask. Run after a policy or DELAY_RULES change
agent-ask assume-due                         answer every armed ask whose wait has passed, after reading its verdict again, and every ask whose check passes on its host, judge once more one pending ask whose judge call timed out at post, and run `expire`; `fleet-state.service` runs it each pass
agent-ask expire [--dry-run]                 cancel same-row duplicates of a human answer, audits on a row whose item landed since, past today/tonight asks and stale audits, park then cancel idle asks ("Asks that settle themselves"); prints `<project> <id> cancel|park <why>` per ask it acts on
agent-ask standing [--propose]               the ask shapes the human answered the same way `STANDING_BAR` (3) times running within `STANDING_DAYS` (60), none already in `standing-orders.conf`: `project kind shape answer n ids` a line; `--propose` files each as one `agent-propose` (stream `standing-orders`, verb `queue`). `assume-due` runs it at most hourly ("Standing orders")
agent-ask batch [--take]                     the daily Decisions batch ("The daily Decisions batch"): park what the last batch listed and nobody answered, then list today's; `--take` answers each pending ask of it with its recommendation
agent-ask check <id> '<command>'             give a pending ask its check (the proof that what it asks for is done), run here; answered at once when it passes (An ask with a check)
agent-ask cancel <id>                        status->cancelled
agent-ask park <id> [--until <date>]         keep a pending ask off the boards until <date> (any `date -d` string); with no --until, PARK_DAYS of park.conf by the held item's priority. Drops a judge arm
agent-ask unpark <id>                        put a parked ask back on the boards now
agent-ask recommend <id> <option> [why...]   set the recommendation; its why is replaced, or cleared when none is given
agent-ask settle-session <sid> answered [text]  settle the pending asks a Claude session owns when the human types into it (UserPromptSubmit hook): "What a reply does"
```

## Ask file schema

```
id: 4r8tR1
project: bnb-platform
profile: work
session: <session_id>
agent: kb-coordinator
task: <task-key|ticket>
kind: question            # question | gate | approval
created: 2026-07-24T13:47:04-0700
status: pending           # pending | answered | cancelled (stale in files from before 2026-11-05)
question: which auth provider should ledger use?
options: oauth|magic
option_notes: hosted, SSO later|email links, nothing to run   # optional, aligned with options
context: the login screen is blocked on this                   # optional, the card's why: line
recommend: oauth          # optional, one of options
recommend_why: SSO is on the roadmap and oauth gets it free     # optional, the card's because: line
answer:                   # filled by `answer`
answered_at:
answered_by:              # human | judge | shepherd | agent (hold on a record written before 2026-11-24)
answer_note:              # how it was answered: the session's words (or, on an older record, the hold that settled it)
judge:                    # the answer judge: human | take-recommend | answer:<text> | error
judge_rule:               # what decided it: the criterion that sent it to the human, else its type
judge_type:               # the kind of question, from the policy's list, on every model verdict
judge_met:                # the criteria that held, space separated
judge_reason:
judge_evidence:           # the quote behind judge_rule; for an answerable verdict, what grounded it
judge_call:               # the call's line in calls.jsonl
judge_level:              # how far a wrong answer reaches: self | repo | fleet
judge_level_evidence:     # the quote behind it, or the floor name the ask carries
judge_level_raised:       # true when judge_level is above what the judge rated
judge_human_only:         # true when external is met or reversible is not: a human-stop rule, never a level; absent otherwise
judge_human_only_evidence: # the quote behind it
judge_settled_by:         # ask:<id> when the judge says an older ask asks the same
judge_human_said:         # <n> lines: the hits of what the human already said the last verdict was judged with (human_fact)
judged_at:
judge_override:           # on a live answer: kept (the human named the judge's option), the other option they named, or none (silence)
judge_override_note:      # that message
judge_override_at:
resume: /bug-bash resume
parked_until:             # set by `park`: UTC, the ask is off the boards until then
parked_at:
parked_by:                # idle when `expire` parked it; its next idle return cancels it
blocker:                  # set by post --blocker: <owner/repo>:<cause>, shared by every session it stops
claude_session:           # one line per session waiting on it, the asker first (a shared blocker adds the rest)
reopen:                   # one line per session reopen-on-answer restarts with the answer
```

## The answer judge

`post` runs `agent-ask judge <id>` in the foreground, behind a `AGENT_ASK_JUDGE_TIMEOUT` guard (30s; past it the verdict is `judge: error`, "timed out", and the next `assume-due` pass judges it once more, one ask a pass, under the same guard and acting on the verdict as `sweep` does; a second timeout reads "at post and again on the next pass" and the ask stays with the human). One call to the registered agent `ask-judge` (`AGENT_ASK_JUDGE_CMD`, default `agentctl-run --agent ask-judge`; its conf sets role, model and prompt) reads [`policy.md`](policy.md) and the ask, and writes `judge`, `judge_rule`, `judge_type`, `judge_reason`, `judge_evidence`, `judge_call` and `judged_at`. A `gate` is a stop a session chose for itself, and the judge scores it as it scores a question, under the same level ceiling. An `approval` ask is never sent to the model: its judge is `human` by rule `gate`. An approval is what the machinery posts for the human (a plan item's plan, an outbox line's project, an audit) and what a session posts when only the human may decide. A question or gate that names the judge's own authority (a name under "Judge authority" in the policy, such as `DELAY_RULES` or `ask-judge`) is posted as an `approval`, with a note on stderr, so the judge never rules on its own powers. So is an ask that could take work the human asked for off the queue (ar-5962): `agent-queue human-work <id>` names each active `from: human` or `#requested` item that its resume cancels, returns with `--drop` or returns with no board row left, or that the ask names while offering a `cancel` or `drop` option. `post` files such an ask as an `approval` whose options hold drop or cancel, the only answers `cancel_guard` takes: none, or the default `approve|hold`, become `drop|keep`, and any others refuse the post (exit 2) with the form to post again. A queue agent-ask cannot read holds an ask that runs agent-queue or offers cancel or drop, the same way. `judge`, `sweep` and `assume-due` hold one posted before this rule for the human, so the judge never answers a cancel of the human's work; agent-queue's `cancel_guard` still checks the answer when the session runs the cancel.

The judge never picks the call. It names the ask's type, then answers each criterion of the policy with a quote and yes or no, per decision of the ask (a decision is the act the picked answer commits the fleet to: `external` and `reversible` are scored on that act, so an option the judge turns down never makes the ask the human's through them, while the other criteria read the whole ask; with no pick, every option is scored and the worst counts), and `judge_derive` in `.local/lib/judge.sh` derives the rule: `knowledge`, `external`, `taste`, `unclear-ask` or `against-precedent` on any decision, or `reversible` missing on any decision, is `human` and names that criterion; otherwise the rule is the type. `grounded` is scored and shown, never a stop: `DELAY_RULES` decides which types act, and an answerable verdict with nothing to take (no recommendation, no answer of its own) stays `human` under `grounded`. A criterion is a `- (id) ...` bullet in the policy and a key in `verdict.schema.json`, and a type is a `` - `id`: ... `` bullet and a value of the schema's `type` enum; `agent_ask_judge.bats` "the policy, the schema and judge_derive name the same criteria and types" keeps them equal. `other` is what no type covers: it is never live, and its count says a type is missing.

Every decision also carries an `impact` level, `self`, `repo` or `fleet`, and the bundle takes its widest. `judge_derive` flags the ask `judge_human_only: true` beside its level when `external` is met or `reversible` is not, and an ask naming a name under "Judge authority" or "Fleet floor" in the policy (such as `CLAUDE.md`) is `fleet` at least; `judge_level_raised` marks a level above the judge's own rating. The level never decides the call: it is the second axis `judge-eval cells` scores by, beside the type.

The input also carries the human's latest disagreements (`agent-ask precedents <before>`): asks they answered with another option than the recommendation, and live answers they overrode, all decided before this ask was posted and capped by the setting `runner.ask-judge.PRECEDENTS` (its `PRECEDENTS` conf line is the default; an unreadable value is an `error` verdict, never a judge run without them). One that covers the same decision meets `against-precedent`, so a disagreement changes the next verdict with no rule written. They are computed from the ask files.

### Standing orders

The human answering one ask shape the same way 3 times running is a precedent, and the judge never has to be asked again. A shape is the question lowercased, each quoted or backticked span `Q`, each token opening with a digit `N` (`Start board row ar-4282 again after its last 2 runs failed?` is `start board row ar-N again after its last N runs failed?`), within one project and kind. `agent-ask standing --propose` (an `assume-due` pass runs it at most hourly) files one `agent-propose` per shape: stream `standing-orders`, verb `queue`, so nothing changes until the human accepts, and a rejected shape is not proposed again. Accepting queues a PR that adds one row, `<project>/<kind>/<shape>=<answer>`, to `standing-orders.conf` beside `ask-judge.conf` in the private repo (`AGENT_ASK_STANDING_FILE` replaces the path); deleting the row undoes it.

At post, after the judge's verdict and the knowledge routes, an ask whose project, kind and shape match a row is answered with that row's answer: `answered_by: judge` with `standing_order: <row>`, told to the asker on stderr like a live answer. It never settles an ask with a resume of its own (the answer starts work, such as a post to send), an audit, one at the human floor, one the judge marked human-only or critical (an approval is never judged, so an approval is held back only by the human floor), one the judge routed as `external` or `knowledge`, or one whose answer is not among its options or is empty. An approval is the human's by rule, and a standing order is that same human's accepted word for the shape, not an agent's answer: it is why only an exact shape, accepted as a proposal, ever settles one. A shape is the whole question, never cut short, so two long questions that differ late are two shapes. Only asks with options count as precedent. A failed proposal is logged to stderr and tried at the next hourly pass. `judge-eval` leaves a standing order's answer out of its verdicts, and a human override of one is recorded but demotes no judge cell. Not built: orders for asks that carry a resume, so releases and sends stay approvals the human answers.

### Knowledge asks

Once the judge has named the type at post, three kinds of knowledge ask are routed away from the human. What waits on the human has one home each: an action is a row on the human sheet, a decision is an ask, and Needs you counts both with nothing hidden (`hub needs --json` `needs_headline` is the open asks plus the open human rows):

- `credential_or_account`: when the question (not its context) names a service in the first table of home-config `docs/credentials.md` (`AGENT_ASK_CREDENTIALS_DOC`, under `HOME_CONFIG`; the Service cell's first word, whole-word; an unreadable doc is warned on stderr) or a specific rbw item name (one with a `-`, `.`, `/`, `_` or digit, asked only when `rbw unlocked`), `post` cancels the ask, prints the mint path or `rbw get <name>` on stderr and exits 2 (a plain question only: a gate, an approval, a blocker ask, an audit or an ask with its own `--resume` stays an ask). An account at a service we do not run still goes through.
- `human_physical_action`, and `credential_or_account` that is not refused above: not a decision. `post` adds a `run(<project>)` row (a human-only kind, with a `capability: <key>` detail line) to the human sheet of the project's board (`project_board`: dotfiles files on agent-runtime, personal-sites on black-dev; the project itself when the map names none) with `notes ptask <board> add "run(<project>): <question> ..."`, on the ask's profile, in plain ASCII, sets a resource hold `human-<id>` (`agent-hold set --kind resource`), cancels the ask, and exits 2 like a refusal, naming the hold on stderr (stdout stays empty: it is an ask id for every other post). `notes` exit 3 (an open twin) and 4 (the outbox for inbox-triage) count as filed. Work that needs the action waits on `agent-hold check human-<id>`, and the human releases it when done. A hold nobody releases shows in `agent-hold aged` once its sheet row is closed; while the row is open, the row is its record. A gate, an approval, a blocker ask, an audit or an ask with its own `--resume` stays an ask (its answer is what resumes work), and so does one whose hold or sheet row cannot be filed or whose ask cannot be closed (the hold is released).
- The same route runs after post (`route_late`) for an ask the judge typed later: `rejudge` (a sweep) and `assume-due` (`route_actions`, at most `ROUTE_PER_PASS` a pass, parked asks included) route a pending plain question no session or queue item waits on. One that names no human-only key is the agent's (capabilities.md), so it becomes an agent board row (`chore(ask): ...`), never a silent cancel.
- `human_fact`: a verdict that sends it to the human is judged once more with a `## What the human already said` section, the mem0 search hits (`mem0_search` in `.local/lib/mem0.sh`) and the `lessons pick --matched` hits of the project's lessons file for its question and context. With no hit there is no second call, and a second call that fails or that the guard ends leaves the first verdict. An ask judged that way (`judge_human_said`) is judged with the section on every later pass, in one call. The mem0 search makes one 5s try there. `human_fact` stays a hard stop (`JUDGE_HARD_STOPS`), so the second verdict is a shadow one: judge-eval scores it, and only the human can make the type live.

### Live types

`DELAY_RULES` in the private `~/.config/agentctl/agents/ask-judge.conf` lists the types the judge may answer, each with the highest impact level it answers at and a wait in minutes: `ship_deploy@repo=0 engineering_design@self=30`. A row answers its type at its level and every level under it (`self`, then `repo`, then `fleet`), never above; a type may carry one row per level band, lowest first (`t@repo=0 t@fleet=240`), and a second row that does not reach a higher level is refused; and an ask with no `judge_level` is never live; a human-only ask always goes to the human (`live_answer` refuses it whatever its level), so no row can open it. A type is answered when the call is `take-recommend` or `answer` and the ask is not an approval; every other type is shadow, and an answerable one shows "type not proven": the card and agent-web's ask card show `Judge: would ...` and `judge-eval` scores the call against the human's answer. A hard stop (`JUDGE_HARD_STOPS` in `.local/lib/judge.sh`: every policy criterion, `gate`, `grounded`, `other` and the human-only types) and a row that is not `<type>@<level>=<minutes>` are refused on stderr, never read as 0; `agent_ask_judge.bats` "every policy rule id is a hard stop" ties the constant to the policy.

At 0, `post` records the answer with `answered_by: judge` and prints, on stderr, `Answered by the judge (<rule>): <option> - <reason>. Proceed; the human can override in this session.` The asker reads it there, so nothing is typed into its pane and no board row is filed.

Above 0 the ask is armed: it stays pending with `assume_answer` and `assume_at`, and the card says `Judge: assumes "<option>" at <HH:MM> unless you reply`. `agent-ask assume-due` (an `ExecStartPre` of `fleet-state.service`) answers it once the time passes, through `answer --by judge`, after reading the verdict again: an error, a demote, a removed row or a changed recommendation drops the arm instead, and the ask stays with the human. A session sitting in a dialog keeps its arm for the next pass. `assume_at` stays on a fired ask as its record.

The human's messages review the judge's answer, given or waiting (`settle-session` from the UserPromptSubmit hook, and `answer` from a board). Naming the judge's own option records `judge_override: kept`, and naming exactly one other option records `judge_override: <option>`; an option inside a longer named one does not count. After an answer at post, the next message in that session closes the review with `none` when it names no option, so later messages about other things cannot read as an override. On an armed ask, a message naming no option changes nothing: the answer stays armed until the human answers that ask (ar-4765), and after an assumed answer a later pick still counts, since the human may not have seen the question yet. A board answer on an ask the judge already answered keeps the judge's `answer` and `answered_by` and stamps the override, and the judge never writes over an answer that got there first. An override demotes the cell (the type at the ask's level) when precision over its last `AGENT_ASK_LIVE_BAR` (30) live answers falls under `AGENT_ASK_DEMOTE_PRECISION` (85%), counted once it has `AGENT_ASK_DEMOTE_MIN` (10). A demote appends the cell, `<type>@<level>`, to `~/.local/state/agent-ask/demoted` (runtime state, so no script edits the tracked conf), pages high, and files a `check(judge):` row on the agent-runtime board. The cell is shadow from then until its line is deleted there (re-promote) or its row is lowered or dropped in `DELAY_RULES` by PR; the type's other levels stay live.

No answer is sampled back to the human: an override by the human is the precision signal (ar-4765). An audit posted before then (`audit_of: <id>`) is still read as that answer's review when the human answers it.

A pending ask is judged again whenever `judge` runs on it, so a verdict made under an older policy never pins it. `agent-ask sweep` does that for the whole queue and answers each live one with `answer --by judge`, or arms it: typed into the live asking session as `Answer to ask <id>: <option> (the judge, <rule>: <reason>; the human can override in this session)`, otherwise filed as a board row that names the override command, then `resume`. What is left pending is the human's, and its card says why.

Scores come only from `judge-eval` (every judge lane against its ground truth, per rule, under the current prompt; the standard is `~/.local/src/docs/judges.md`), which also counts assumed answers and how many were overridden. A type, its level ceiling and its wait are the human's call, by a PR to `DELAY_RULES`; `judge-eval cells` shows each type at each level with its precision interval to inform it, and `judge-eval promote` weighs each shadow cell against the bar for its level (the setting `runner.ask-judge.PROMOTE_BAR_<LEVEL>`, its default the line in `ask-judge.conf`); on Mondays the briefing posts one approval ask per candidate (`judge-eval promote --ask`).

`runner.ask-judge.ENABLED` no (`agentctl disable ask-judge`, or Settings > Runners) skips the call and keeps any verdict the ask already had, which a sweep then does not act on (an approval or a human_floor ask still records its no-call `human` gate verdict); `runner.ask-resume.ENABLED` no stops only the model resume (a `run:` resume still runs; an answer is still typed into a live asker and still wakes dispatch for held items); and `AGENT_ASK_<key>` replaces a conf key that is not a setting, such as `DELAY_RULES`, which the test sandbox sets; `PRECEDENTS` is a setting, moved with `settings set`, never by the environment. The test sandbox switches the judge and the resume off.

## The daily Decisions batch

A pending question or gate the judge levelled below critical (`judge_level` self, repo or fleet), and a plan approval, no longer page and leave the briefing's Needs you. They list once a day under `## Decisions` in `briefing.md` (hub-core `briefing.rs`, `decisions`), each with its recommendation picked: `<ask> (project, age, ask <id>) -> <recommend>`. Everything else stays in Needs you and pages: a critical ask, an approval (never judged, so never levelled) and any ask with no level, since nothing proves it can wait a day.

`agentctl-briefing` runs `agent-ask batch` before its reader, once a day. The pass parks each ask the last batch listed that is still pending, for its `PARK_DAYS` (`park.conf`, by the held item's priority; a parked ask is not answered, so a decision nobody made is never taken for them), then keeps today's batch in `AGENT_ASK_BATCH` (`~/.local/state/agent-ask/batch`, `<day> <id> <project> <recommend> <question>` a row). A second call the same day prints the same batch. `agent-ask batch --take` is the one reply: it answers each ask of the batch still pending with its recommendation, as the human; one with no recommendation stays for its card, and a session running it answers as an agent, so what only the human may answer stays pending. `[pager.needs]` pages only a critical ask that holds a session or a queue item, at most `max_buzz_day` (2) a day.

## Parked asks

An ask that waits on something the human must do with their hands (wear a headset, fly the drone) is parked, not left on the boards. `park` keeps it `pending` and writes `parked_until`, so its queue item stays held (fleet-dispatch's `item_ask` reads `list --open`) and an answer still resumes it. Until that time `list --pending`, `count` (the status bar's !N), the questions panel's waiting line and Home's Needs you leave it out, `sweep` passes it by, and `settle-session` settles it only on a reply naming one of its options, so other talk in its session leaves it parked. The questions panel hides it, with the parked count and a `(P shows)` hint in its header; `P` shows the parked asks last, each tagged `park` with how long until it is back, and `P` again hides them (`p` parks or unparks the selected row), and agent-web shows it in a shut Parked fold under Needs you, each row with an Unpark button. On the date it is back on every board with no write and no timer: `list` compares `parked_until` with the clock once and fills its last column only while the ask is parked, so no reader compares dates itself. `list --parked` lists only parked asks, `list --open` every pending one. Test: `tests/integ/agent_ask/agent_ask_lifecycle.bats`.

## Producer / consumer wiring

Producers post an ask on a genuine decision-block, record the id, then exit; a headless one sets `--resume <command>` so the answer restarts it.

An answer to an ask from a live attended session is also typed into that session with `agent-panel send` (skipped while the session sits in a dialog). A session on a fleet worker is found in the snapshot of every worker's agent-panel rows that the minute record publishes (`fleet_panel_row`, fleet-hosts.sh; no ssh to read it, with none fresh, or for a worker it names silent, it asks that worker live, all at once) and typed into on that worker, through `fleet_host_run <host> agent-panel send`; `target` and `reopen` read the same row, so a session live on a worker is never reopened here. If the session does not take the Enter, or its worker does not answer, the delivery ends `failed` with a note saying where the text is.

Consumers: `ask-resume` runs an answered ask's `resume` command headless through agentctl-run, once (the delivery calls it; `ask-resume --all` drains by hand).

The reopen-on-answer resume (`run: agent-ask reopen`) starts each ended session again on a queue item of its own: `ask-<id>`, from `ask:<id>` with origin `ask` and its own story row, its task the decision (`answer_item`). The session lands the work under it, or closes it ok when the answer needs no change; one that ends with the item still running is settled failed by reap, which un-starts the row for a fresh session. The item is claimed by the session when filed. A second reopen reuses the item the first filed (a queued one is left to the queue), a session a live item already records keeps that one, a session still running outside tmux gets the board row and no item, and a reopen that fails queues the item instead of filing a board row. Why (ar-4670): KERild's answer reopened its session with no item, the session closed without building it, and nothing recorded the work.

## Delivery

`answer` returns as soon as the answer is written, so a board is free for the next question. The slow part (typing into a pane, a board row, `ask-resume`, a fleet-dispatch start for the queue items the answer releases) is the delivery, and the ask file holds its state:

| `delivery:` | Meaning | Written by |
|---|---|---|
| `queued` | recorded, not sent yet | `answer`, which also rewrites `~/.agent/asks/.deliver` |
| `delivering` | a `deliver` run claimed it under the project lock | `deliver` |
| `done` | sent; `delivery_note` says where (typed into a session, a board row, its resume) | `deliver` |
| `failed` | not sent; `delivery_note` says why (a dialog was open, the pane did not take the Enter) | `deliver` |
| `seen` | a failed one the human read on a board | `delivery-seen` |

`agent-ask-deliver.path` watches `.deliver` and runs `agent-ask-deliver.service` (`deliver --all`, which repeats until nothing is queued). `fleet-state.service` starts `agent-ask-deliver.service` each pass, without waiting, as the backstop. A `delivering` claim older than `AGENT_ASK_DELIVERY_STALE` seconds (600) died with its run and is taken again. An ask with no `delivery:` field was answered before deliveries were queued and reads as delivered. An answer typed in the asking session itself (`settle-session`) is already where it needs to be and queues none. A human answer beside a judge answer whose delivery is still queued sends the judge's first, since that one runs the resume.

When answers stop arriving (the panel's footer says `still sending to ... is agent-ask-deliver.path running?`): `systemctl --user status agent-ask-deliver.path`, then `agent-ask deliver --all` by hand.

Surfaces:
- `prefix g` agent-bridge -> `agent-ask list --pending --all` + sentinel trips + gates + live panes.
- agent-web -> `agent-ask list --all --pending`, answered in place via `agent-ask answer`.

## Keep distinct from the lab release feed

The ask queue carries ONLY what-needs-you (asks / blocks / gates). Release status (open
PRs, ready-for-release) stays in the lab "Release & status feed" (turn-1 cockpit surface).
Two surfaces, no overlap - that separation is what keeps the bridge from becoming inbox noise.

## Troubleshooting

| Symptom | Cause | Fix |
|---|---|---|
| An answer reached the session but sat unsent in its input box, and showed up the next time you typed there | `agent-ask` pasted and pressed Enter at once; Claude Code drops an Enter on the heels of a paste | `agent-panel send` waits for the paste to be drawn, retries a dropped Enter once, and reports a second drop (`tests/ui/session_send.bats`) |
| An answer to a busy session (spinner running) sat unsent in its input box, though `answer` said nothing | `agent-panel send` judged the whole screen, and the spinner redrawing passed for the paste drawn and for the Enter taken | `agent-panel send` judges only the input box between Claude Code's two bottom rules (`tests/ui/session_send.bats` busy cases, `send.rs` unit tests) |

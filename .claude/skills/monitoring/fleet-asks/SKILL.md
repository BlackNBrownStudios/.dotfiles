---
name: fleet-asks
description: >-
  File, read, unstick and review agent asks and proposals. Use for "post an ask", "review pending asks", "go over the suggestions", "answer went nowhere", "stuck ask", "ask-filed blocked my turn". Wait counts: fleet-bench.
metadata:
  category: monitoring
  tags: [agent-ask, asks, agent-propose, proposals, judge, resume, stop-hook]
  system: [sessions]
  reviewed: "2026-11-06"
---

# fleet-asks

An ask is one question an agent files for the human, stored as `~/.agent/asks/<project>/<id>.md`. Answering an ask starts the work again, so an ask that is filed badly or answered into nothing strands a session. This skill is the operator path for filing, reading and unsticking one. `~/.config/agent-ask/README.md` owns the format and `policy.md` is the judge's prompt; read them for detail.

## Scope and triggers

- You are about to wait on the human, or the Stop check blocked your turn for not filing.
- An ask you posted is answered, or the human says they answered and nothing moved.
- An ask is pending with no live session, or the judge answered something it should not have.
- The human wants the pending backlog gone over: `answer-pass` (Review the backlog, below).
- The human wants the open proposals (Home "Proposals", the "suggestions") gone over: what to post, queue or reject.

Not for what is waiting on the human across the fleet (`fleet-bench`), or moving a stalled session (`shepherd`).

## File an ask

Whether to ask at all, and what the human's reply in chat does to the ask: `~/.config/agent-ask/README.md` "Ask or act" and "What a reply does".

1. Ask in the conversation AND file it in the same turn:
   `kblab ask add --options 'a=<what a does>|b=<what b does>' --recommend a --why '<why a>' --context '<why>' '<one-line question>?'`
2. The rules `post` enforces: one line ending in `?`, at most 150 characters (`AGENT_ASK_QUESTION_MAX`); every option is `slug=meaning`; `--why` needs `--recommend`, and the recommendation must be one of the options. It warns, and still files, when `--context` does not name a session term the question, an option's meaning or `--why` uses (camelCase, a dotted name or file, snake_case, a `--flag`, an id like `ucp-526`, a backticked span; double-quoted text is exempt): open `--context` with one plain-words line saying what each is. `--kind` is question, gate or approval. `--resume '<cmd>'` continues the work once answered: a prompt, or `run: <command>` for a command (a bare fleet command is refused). A queue item waiting on the ask restarts on the answer with no resume; a `run: fleet-dispatch start --item <slug>` of an item a park ended is pointed at the live item of its row. `--preview <image>` (repeatable) shows an image above the answers on the Waiting page; agent-web serves only files inside the outbound ledger (`mkt draft` uses it).
   - `{ask}` in a `--resume` is filled with the ask's own id, so a row it files can carry `#ask/{ask}/<option>`.
   - A session's ask with options (a gate's default `approve|hold` too) needs `--recommend`, unless it is a taste or knowledge question: `--no-recommend taste|knowledge`.
   - A session's `--kind approval` names the human-only act in `--context` as `capability: <key>` (a human-only key or a go hard gate); anything else is a gate (agent-ask README, "Ask or act").
3. One pending ask per Claude session. A second `post` exits 2. Drop the first with `kblab ask drop <id> superseded` and fold both decisions into one question.
   A wait on something outside the session that stops others too (account billing, a quota, an outage) names it with `--blocker <owner/repo>:<cause>` (for example `kblack0610/.dotfiles-private:billing`). A pending ask on the same blocker then takes your session instead of a new ask; `post` prints its id, and its answer comes to you too. A known human-only action (the gh `workflow` scope, the gate-change label; `human-actions.conf`, keyed by the capabilities.md key) gets that blocker with no flag. README "One ask per blocker". An ask that waits on an act a command can prove (a login, a key, a host back) carries `--check '<cmd>'`: it is refused while the check passes, answered with `--recommend` once it does, and never by a judge verdict before then, so it holds as a gate; an ask saying gh is signed out gets the gh check with no flag (README "An ask with a check is answered once the check passes"). An ask for a setting carries `--set 'KEY=VALUE|'`, one entry per option: the human's answer applies it, and a check that reads a `who: human` key is refused without one (settings.md "Who may set a key").

   A wait on a machine (a hold, a PR, a CI run, another row) is no ask: `post` and `check` refuse it and name the queue gate that holds the item.
   - An ask about another session's PR names that one PR (`<owner>/<repo>#<N>`) in its question: `post` records it as `about_pr:`, and the session on that PR waits on the answer and is not nudged about it.
4. End the turn on the card `post` prints. A dispatched or `one-shot` session whose item came from a board row and whose ask is all that is left runs `/wind-down auto` last in that same turn, after the card; its teardown sets the ask to reopen the conversation on the answer (`wind-down` `reopen_asks`). If wind-down will not close, leave the window open. An item with no board row keeps its window open (fleet-dispatch's `brief.rs`). A headless run follows its brief instead: post with `--task <slug>`, then stop; reap returns the item to its board row behind the ask. Do not poll. `--wait` exists and polls every 5 seconds, but async is the path.
5. The judge runs inside `post` (30 second limit, `AGENT_ASK_JUDGE_TIMEOUT`). If it answers, the text goes to your stderr: "Answered by the judge ... Proceed; the human can override". Read it and proceed. Only the types in `DELAY_RULES` (in `~/.config/agentctl/agents/ask-judge.conf`), at or under the impact level each row names, are answered live, a `--kind gate` too; a `--kind approval` never is, nor an ask with a `--check` (only its check or the human answers it), so post one only when the human must decide (money, a public post, a plan sign-off, legal), never for a session's own stop or an eval's own rule. On an ask that could cancel or drop work the human asked for (`agent-queue human-work`), only a cancel or drop answer waits for the human; the judge gives keep, park or return; a queue item waiting on the answer is no reason, since any answer releases it. If the judge is over its day budget the ask simply stays with the human.

## Read an answer

- `agent-ask list [project|--all] [--pending|--answered] [--since 3d]`, then `kblab ask file <id>`. The `answered_by` field says human, judge, shepherd, agent or hold; `agent` is an answer typed by a session, never the human.
- An answer is typed into the live session when there is one, and a judge answer at post is read there on stderr; that session carries on, so a prompt `resume` is only marked consumed (a `run:` one still runs). Otherwise `ask-resume <id>` starts a headless run of the ask's `resume` command (`agentctl-run --agent ask-resume`, max turns 60, the ask's answer appended to a prompt resume and its item brief so an answer other than the one the resume assumed wins, log `ask-resume/<project>.log` under `~/.local/state/agentctl/`, made on its first run).
- The human answered pause, hold or stop: the pause is theirs, so it lasts until they lift it. Set its hold in the human's name on that ask, `--kind resource --by human --pause-ask <id> --until released` (`agent-hold` usage; the ask is the proof, used once, by its asker or the session that relayed its answer, within a day of it), then `agent-queue requeue <item> --hold <resource>` for each paused item. A hold set in your own name ends within 24h, and its items start again. Why: ask jNNGA6's pause stood only on 24h agent holds (ar-12182).

## Relay the human's answer

- In an attended session, when the human's message says go ("do it", "go off your recs"), post each pick you hold with `kblab ask answer <id> by=human quote='<their words>' answer='<option>'` and report what was done; never ask for a separate yes (their words must follow the ask's creation and need not name it). Words that say no go ("only show me the ones that need me") are an instruction, never a yes: show each ask and take its answer; the relay refuses them past one ask. Only an ask at the `human_floor` (the judge's own authority, or work the human asked for) is shown back as an `<id> <option>` line and waits for a yes given after it. Why: 2026-12-01 a go on recs took three more yeses (ar-7270).
- If the reply changes or drops one ("but skip Xbox"), post the rest and show the corrected line. Never explain the matcher or the wording it needs to the human.

## Review the backlog

When the human says "go over my asks", follow the `answer-pass` skill (read `~/.claude/skills/answer-pass/SKILL.md`; it is human-invoked, so it is not listed). A go in the same message ("go over my asks, do it") means no `--review`; the go is the kind "Relay the human's answer" names.

## Review proposals

A proposal is a decision an analysis stream or dream filed with `agent-propose`: accept runs its fixed verb (`mem0` posts `arg` verbatim, `queue` runs `agent-queue add`, `none` only records; a board row is no verb, it goes through the outbox (`kblab board add <project> --owner agent`)), reject records the no and blocks the same key for 90 days. When the human says "go over the suggestions", turn the open pile into one table they approve once.

1. Read `kblab ask proposals --json`: per record its id, key, stream, project, verb, title, why, arg, evidence and created. A pile over about 25 can be split by project across read-only Explore agents that run step 2 only and return one row each; this session merges the rows, writes the one table and runs every verb.
2. Check each premise now, not as filed: `git log` since `created` in the repo it cites, the cited file:line at HEAD, the live state (`kubectl`, `systemctl --user`), mem0 `/search` per candidate (`mem0-ops`; a hit near 0.7 stating the same fact is a duplicate), `~/.agent/lessons/<project>.md`, `~/.claude/CLAUDE.md` and the owning skill.
3. Every row ends accepted or rejected, so nothing is left to expire. Each row is the id, the pick and one line of evidence:
   - Accept (`mem0`): true today, about the human or cross-project, not in mem0, and the arg reads well as written.
   - Accept (`queue`, `none`): a lever still live, not already queued (`kblab item list`), on the board or merged (`schedules-sync prs <owner/repo> --state all --since <asked, UTC ...Z> | jq -r '.[] | "#\(.number) \(.title)"'`, read for the lever; exit 1 or 3 reads unchecked), within the standing rules.
   - Reword: right fact, stale detail or meta text ("Block 1 -", "post this instead") in the arg; write the corrected text.
   - Reject, with the reason: stale (fixed, retired, refuted), duplicate (name the one kept), already homed (a lesson, skill or repo rule holds it), or not worth doing.
   - A live defect filed as a memory is rejected and becomes a queue item or board row; a security one is a high queue item the same turn.
4. Write it per `comms-standard`. Run nothing until the human says go. Then `kblab ask accept|reject <id> by=human-plan`. A reword is `reject <id>`, then `agent-propose add --stream <stream> --project <project> --verb <verb> --arg '<corrected text>' --why '<old why>' --evidence '<old evidence>' --key '<old key>/v2' '<old title>'` with every value read from the old record, then `accept` the id it prints; a later reword of the same fact takes `/v3`, since a rejected `/v2` is blocked too. A mem0 row a post makes wrong is fixed in the same step (`PUT /memories/<id>` with `{"text": ...}`, or `DELETE`).
5. Verify: `agent-propose count` is 0, each post comes back first from `/search`, and the reasons go in the plan's Results, since `reject` stores none.

## Stuck asks

1. Answered but nothing moved: `kblab ask file <id>`. An empty `resumed_at` on an answered ask with a `resume` is the signal. `agent-ask resumable` lists them. `ask-resume --dry-run <id>` shows what it would run; `ask-resume <id>` runs it, `ask-resume --all` drains the list. It marks the ask resumed before it runs, so a crashed run is not retried; read the log.
2. An answered ask with no `resume` becomes a board row instead. Read the answer yourself and carry on.
3. Pending with the session gone: `agent-ask expire` (every `assume-due` pass) parks an ask idle past park.conf's `IDLE_DAYS` that no live session or queue item waits on, and cancels it when it comes back still idle; it also cancels an unreviewed audit, a dated ask whose day is over, an ask on a board row the human answered since or whose PRs all merged or closed, and one whose task row was dropped with its work handed to no other row (parked or with a check too). Sooner: `kblab ask target --reopen <id>` points it at a live session, or `kblab ask drop <id> '<reason>'` if the question is dead. A board row gated on a cancelled ask gets the ask posed again by fleet-dispatch, unless the reason gives the human's words as `human <date>: <words>` (`cancelled_by_human`): the human decided. A reason that opens `moot` or `premise gone` (`cancelled_moot`) is not posed again either: nothing waits on the answer, so the gate comes off and the row goes on; `agent-hold release` cancels a grant ask it cannot answer this way. When the dated form (`human <date>:`) also says close or skip and no other gate holds the row, the row is dropped in their words (`cancel_closes_row`); otherwise it goes on its board's decision sheet, recommended sheet, as does a row on a re-post cancelled again or on a routed ask cancelled after routing (`sheet_dead`), and a cancelled decision sheet's rows join the next sheet (ar-8874). An ask routed to the human's sheet as an action (`routed_row:`) is never posed again: its row keeps its `#ask/<id>` gate until the sheet row closes (ar-8410, ar-8574).
4. The judge answered wrongly: tell the human, who overrides with `kblab ask answer <id> answer="<text>"`. A policy or `DELAY_RULES` change is re-applied to the pending queue by `agent-ask sweep --all`.
5. `ask-judge` or `ask-resume` calls failing on a cap: `fleet-runners`, "budget".
6. An agent answered an ask only the human answers (an approval, a human-only ask, `judge: human`), so its session reads STALLED instead of NEEDS: `agent-ask return --refused --dry-run` lists them, and `agent-ask return <id>` puts one back to pending, the agent's answer kept as `agent_answer`. `answer` refuses such an answer since ar-5156.
## Settle an ask by a fact

A fact a command can prove settles a pending ask (ssh to the host works again, the tool is installed, the PR merged): `agent-ask check <id> '<the command>'` from the machine it should run on, after `agent-ask recommend <id> <option>` when the ask has options and that option is the answer (with no recommendation it answers "done: ..."). It answers at once when the check passes, the judge's answer even on an ask sent to the human, and every assume-due pass runs it again until it does (ar-7494: Rc359I's why said ssh worked, and its item waited a day). For a fact no command proves, or an option an agent can do that needs no human: `agent-ask recommend <id> <option> '<the fact>'` (it replaces the asker's recommendation and drops its assume deadline), then `agent-ask judge <id>`. Answer with `kblab ask answer <id> by=agent answer='<option> <the fact>'` only when `kblab ask file <id>` reads `judge: take-recommend`; on `human` the ask stays the human's, and on `error` or a budget stop judge it again on the next pass (8zcL4L, 2026-11-29). Never drop a decided ask: a drop says nothing was decided, so the queue items it gates stay held and fleet-dispatch posts it again for its board row (`repose_ask`). Cancel only an ask whose question is dead.

## The Stop check

The Stop hook's ask-filed step (`.local/src/fleet/src/stop_hook/waits.rs`) fires only in an attended session (`CLAUDE_CODE_SESSION_ATTENDED=1`). It blocks a turn that ends waiting on the human when the session owns no pending ask, once per turn. The fix is to file the ask, not to skip the check. It has no off switch: a change to it is a PR.

## Do NOT

- Do not answer an ask on the human's behalf, or file one to get approval you already have.
- Do not ask the human for a credential to a service we run: mint it through its admin path into SOPS, by its row in home-config `docs/credentials.md`; a service with no row yet gets its steps written into its README and a row. Ask only for an outside account (GitHub, stores, brokers, SaaS) or the human's own login.
- Do not edit files under `~/.agent/asks/` by hand; use the verbs.
- Do not run `answer`, `ask-resume` or `sweep` as an experiment: answering is starting a session. The switches `runner.ask-resume.ENABLED` and `runner.ask-judge.ENABLED` (`kblab runner disable ask-resume`) stop the resume and the judge; the test sandbox sets both off.

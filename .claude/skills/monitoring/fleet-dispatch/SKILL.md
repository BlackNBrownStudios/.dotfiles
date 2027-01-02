---
name: fleet-dispatch
description: >-
  Top the agent-queue up from the board as pace, load and room allow; start a session by hand (`fleet-dispatch start`). Use for "what would dispatch pick", "why did it skip that row", "start a session for this row", "pause dispatch". Live sessions: shepherd.
metadata:
  category: monitoring
  tags: [agents, fleet, dispatch, queue, board]
  system: [dispatch]
  reviewed: 2026-12-30
  # An agent reopens a conversation only through the start's resumed path (startrun.rs `resumed`), which pins the model, target and park ledger.
  # A headless claude -p --resume is a question, not a relaunch. The two rows share one wrapper list; change both.
  replaces:
    - match: |-
        (?m)(?:^|[;&|(){}])[ \t]*(?:\w+=\S*[ \t]+)*(?:(?:\S*/)?(?:exec|env|nohup|command|then|do|setsid|timeout|sudo|nice|ionice|time|stdbuf|ssh)(?:[ \t]+[^\s;&|]+)*?[ \t]+)?(?:\S*/)?claude(?![^;&|\n]*[ \t](?:-p|--print)(?=[\s;&|)]|$))[ \t]+(?:[^;&|\n]*[ \t])?(?:--resume|-r)(?=[\s=;&|)]|$)
      panes: true
      use: "fleet-dispatch start --resume <session id> --item <slug> --session <name> --cwd <dir>"
      why: "a raw claude --resume skips the model pin, the token env and the park ledger (2026-12-24: 4d42bcf6 on razer-laptop relaunched by hand said Not logged in and kept origin run, ar-11974)"
    - match: |-
        (?m)(?:^|[;&|(){}])[ \t]*(?:\w+=\S*[ \t]+)*(?:(?:\S*/)?(?:exec|env|nohup|command|then|do|setsid|timeout|sudo|nice|ionice|time|stdbuf|ssh)(?:[ \t]+[^\s;&|]+)*?[ \t]+)?(?:\S*/)?claude-acct[ \t]+run[ \t]+(?:[^;&|\n]*[ \t])?(?:--resume|-r)(?=[\s=;&|)]|$)
      panes: true
      use: "fleet-dispatch start --resume <session id> --item <slug> --session <name> --cwd <dir>"
      why: "claude-acct run -r by hand records no dispatch started line and no park ledger, and the item keeps origin run (ar-11974)"
---

# fleet-dispatch

The intake role of `fleet-lead` (Binks). `fleet-dispatch` keeps the agent-queue fed from the boards and starts sessions as room allows. The agentctl runner `fleet-dispatch` runs `fleet-dispatch run` on the `SCHEDULE` in `~/.config/agentctl/agents/fleet-dispatch.conf` (`kblab runner enable|disable fleet-dispatch`), and events run the fast `kick` path between passes. This skill is for running it by hand and reading what it decided. It is the only thing that starts sessions from the board unasked: a `fleet-lead` pass starts one only to heal a starved queue ([references/starved.md](references/starved.md)).

Promote (board row to queue item) and dispatch (queue item to session) are two of the work flow's four arrows; the arrows, loops back and exits are `~/.config/agentctl/ARCHITECTURE.md` "Words".

The verb list with every flag is `fleet-dispatch --help` (`usage` in `.local/src/fleet/src/dispatch/entry.rs`); `kblab dispatch` wraps the common ones (`list`, `promote`, `reap`, `restore`, `run`, `verdicts`). The numbers below that have no conf key are constants in `.local/src/fleet/src/dispatch_constants.rs`.

## Scope and triggers

Covers keeping the agent-queue topped up from the board, the room to start, and starting a session by hand (`fleet-dispatch start`).

Use for "what would dispatch pick", "why did it skip that row", "start a session for this row", "pause dispatch". Moving live sessions through their plans: `shepherd`. Load and holds: `fleet-pace`.

## Room to start

- No target count, fixed cap or floor of sessions exists. Load (CPU, memory, run units) and measured account use bound how many start. Why: the human wants the machine used to its limits, never past them.
- `kblab acct room` refuses an account that is unread, capped, inside its reserve, over its weekly pace line, out of its 5h window or at its `max_live`. It never predicts what running sessions will spend.
- `live` is every non-parked session in the fleet state document `fleet-sessions` writes each minute, outside the finished buckets, the shepherd pass and codex or opencode accounts (`live_sessions.rs`), less one waiting its landing turn (`open_job` `queue`), a NEEDS session waiting on the human, a CHAT session idle in plan mode past `vocab.idle_min`, and a STALLED one the shepherd paged about (`takeover_paged`). A document older than `FLEET_STATE_STALE_SECS` holds every start.
- A heavy item holds 2 run units, a light one 1 (`kblab item add --weight`). Only sessions a pass started count; hand starts, restores and parked sessions hold no unit.
- Presence (`fleet-presence`, published by `fleet-presence-publish.timer` every 2 minutes to `presence/<host>` in the agent store) sets no limit on starts; it only gates what `human_here` guards. An `unread` source counts as here ([references/pass.md](references/pass.md), Away).
- `fleet-dispatch headroom` prints the room now, `run --dry-run` the gates a real pass would hit.

## Which reference to read

| Question | Read |
|---|---|
| What a `run` pass does, step by step: reap, gates, floors, fill, judge, picks, launch | [references/pass.md](references/pass.md) |
| Which rows dispatch takes: projects, workers, tiers, kinds, `route`, the decision sheet, stage holds | [references/rows.md](references/rows.md) |
| Starting a session by hand, harness routing, the model pick, resuming, the lease, `restore` | [references/start.md](references/start.md) |
| Trainee and direct runs, `rollup`, headless replays | [references/ladder.md](references/ladder.md) |
| Focus, the queue order, `starved`, `sprint-stalled`, `requested-stalled`, `row-state`, `stats` | [references/starved.md](references/starved.md) |

## Common asks

- "What would dispatch pick": `fleet-dispatch run --dry-run` (judges new rows, starts nothing), `fleet-dispatch suggest`, `fleet-dispatch fill --dry-run`.
- "Why did it skip that row": `kblab dispatch verdicts` (latest verdict per row, its rule and reason; stale when made under an older policy), `fleet-dispatch route --dry-run` (the move a pass would make), `fleet-dispatch row-state --dry-run`.
- "Start a session for this row": `fleet-dispatch start --project <p> --row <id> --brief <file>` ([references/start.md](references/start.md)).
- "Get work going": `kblab item add` or the outbox wakes a kick. Never call `kblab dispatch run` for that (a long CPU-bound pass, NOOP while one runs) nor a hand `start --item` (it holds no run unit).
- "Pause dispatch": `agent-hold set dispatch "<reason>"` stops starts; `agent-hold set promote` stops promotes. `fleet-dispatch stopped` lists each held stage ([references/rows.md](references/rows.md), Stage switches).

## Starved queue: a fleet-lead pass may start the head item

`fleet-dispatch starved` exits 1 when work has waited past its bar (each branch: [references/starved.md](references/starved.md)). A `fleet-lead` pass that sees it:

1. Run `fleet-dispatch run --dry-run` and `kblab hold list` in one call, to read what stops a real pass.
2. If the block is load (the pace check says HOLD), account room (`kblab acct room`), or an `agent-hold` anyone set, leave it: those are the gates working. Answer the line with `fleet-shepherd skip` naming the gate; the watch has already paged the human.
3. Otherwise start the oldest item `starved` named, one per pass: `fleet-dispatch start --item <slug>`. Log it (`fleet-shepherd log "healed starved: <slug>, gate was <what dry-run said>"`) and file the gate that held it as an agent-board row, because a start by hand fixes only the item; the pass stays stuck.

## Do NOT

The fleet-wide list is in `fleet-lead`; this is this role's own.

- Set or clear a project's focus, or change a project's `#dispatch/off` tag, without the human asking: they are the human's levers for where the fleet works.
- Widen dispatch beyond the profiles in `DISPATCH_PROFILES`, shrink the human-merge list (`DISPATCH_T3_SKIP`, or a `#needs/human-merge` tag off a row), relax the policy, raise a worker's `max_tier` or add a worker, without the human asking. An agent filing a row may add its own `#tier/N` reading.
- Open a session with `wt new` plus `claude`, or a raw `claude --resume`, or set `@dispatch` on a session by hand: every agent start goes through `fleet-dispatch start`, which records the session on its item and pins the model (the `replaces` rows above deny the raw forms).
- Promote by hand without the human's order: only the human's own Start passes the promote hold ("Hand promote" in [references/start.md](references/start.md)).
- Append `cleared` to a row's verdicts by hand: reap writes it.

## Related

- `fleet-lead`: the pass, and the rule that it never starts board work.
- `one-shot`: what every dispatched code session runs (a kind's `entry` in `kinds.json` names any other).
- `session-snapshot`: the reboot restore that calls `start --resume`.
- `fleet-pace`: load, holds and bulk wakes. `shepherd`: a session once it runs.
- `~/.local/src/agent-queue/docs/item.md` "States" and `~/.local/src/agent-queue/docs/board.md` "Board contract".

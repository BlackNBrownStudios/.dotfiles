---
name: fleet-runners
description: >-
  Operate agentctl runners (conf, verdicts, why one is failed or BLOCKED, re-run) and read Claude account room. Use for "why is X failed", "runner BLOCKED", "no account has room", "which account has room", "lift the cap".
paths:
  - ".config/agentctl/**"
  - ".local/bin/agentctl*"
  - ".local/src/agent-run/**"
  - ".local/bin/claude-acct"
  - ".local/src/fleet/src/acct/**"
  - ".local/bin/fleet-dispatch"
  - ".local/src/fleet-dispatch/**"
metadata:
  category: monitoring
  tags: [agentctl, runners, verdicts, budgets, systemd, claude-acct, accounts, pace]
  system: [dispatch]
  reviewed: "2026-11-23"
---

# fleet-runners

An agentctl runner is one `.conf` in `~/.config/agentctl/agents/` that becomes a systemd user unit pair (`agentctl@<name>.service` plus `agentctl-<name>.timer`). This skill is the operator path: read the verdict, find the reason, fix the cause, run it once. The docs own the schema and the catalog; do not copy them here.

## Scope and triggers

- A watch or page says a runner is failed, STALLED or BLOCKED, or `agentctl list` shows it so.
- You must change a runner's conf (schedule, caps, `ENABLED`) or run one by hand.
- A `KIND=call` conf (a judge called from a script) misbehaves.
- A dispatch pass or page says "no account has room", queue items sit queued with free run units, or someone asks which account has headroom or what the reserve is ("Account room", below).

Not for a spend alert (`sentinel`), why one queue item is not starting (`fleet-queue`), dispatch selection (`fleet-dispatch`), or machine load and holds (`fleet-pace`).

## Read first

- `~/.config/agentctl/README.md` for the conf schema (KIND oneshot, persistent or call; lane; `EFFECT` none, draft, shadow or acts) and the verdicts. `~/.config/agentctl/PIPELINES.md` for the catalog. `ARCHITECTURE.md` only for design questions.
- Confs live in the private repo (`~/.config/agentctl` is a symlink into `~/.dotfiles-private`), so a conf fix is a private-repo PR (`dotfiles-land`). The scripts are public, in `.local/bin`.

## Steps

1. `agentctl list` shows each runner by lane with state, last verdict, age and next run. A conf that does not parse shows under "invalid"; `agentctl reload` skips it and says why. `PENDING` on a running oneshot is normal.
2. `agentctl status <name>` prints the outcome and its reason. The verdicts are `WORKED NOOP BLOCKED FAILED STALLED`, kept in `~/.local/state/agentctl/<name>/last-outcome`. The agent seeds PENDING at start and promotes it to STALLED if the runner never reports.
3. Read the reason: `tail -n 20 ~/.local/state/agentctl/<name>/activity.log`. A FAILED, STALLED or BLOCKED line ends with `why: <reason>` or `why: unrecorded`. Then `agentctl logs <name>` (merged stdout, stderr, inbox), or `tail -n 40 ~/.local/state/agentctl/<name>.stderr.log`.
4. Map the reason to a cause.
   - `budget: ... (BUDGET_DAY_USD)` or exit 75: a cap stopped the call. `agentctl budget` lists spend against caps. `agentctl budget <name> raise <usd> [calls]` lifts the day cap until midnight; the hour cap (`MAX_CALLS_HOUR`) rises only by the `[calls]` count, so a rate stop needs `raise <usd> <calls>`. A cap is a checkpoint, and the first stop of the day pages once. A runner at its cap reads BLOCKED with a clean unit: a wrapper passes the 75 on and the oneshot drop-in counts it as success, so a failed unit with a budget reason is a wrapper bug.
   - Exit 78: `agentctl-run` refused a role, route or harness. `agentctl-run --agent <name> --explain` prints the resolved invocation and runs nothing; fix the conf.
   - `held_why` file set: a gate holds runnable work (for example dispatch on "no account has room", or an `agent-hold dispatch`, whose reason names who set it). That is BLOCKED by design, not a fault. Find the gate with `fleet-dispatch stopped`.
   - `STALLED`: the runner exited without reporting. Read the stderr log, then fix the script.
5. Fix at the cause: a conf edit (private repo), a script fix (public repo), or a raise for a cap that is too tight for real work. Lowering a lane's budget in its conf is fine.
6. Re-run once: `agentctl start <name>` runs a oneshot now. Confirm `agentctl status <name>` reads WORKED or NOOP and the `held_since` and `held_why` files are gone (a good run clears them).

## Other verbs

- `agentctl stop|restart <name>`; `start` and `restart` refuse `KIND=call` (its caller starts it).
- `agentctl disable <name>` and `enable <name>` set the settings override `runner.<name>.ENABLED` (`settings`, `~/.local/src/docs/settings.md`) and reload; the conf is not touched, so nothing dirties the private repo. `agentctl enabled <name>` exits 0 when it is on and is the unit's start check. Every runner with a conf has the switch; it needs no registry row.
- The whole fleet: `kblab fleet hold "<why>"`, `kblab fleet release`, `kblab fleet show` (dispatch, runners and promote on every machine, each one confirmed). While `runners` is held no answered ask resumes a session either, and while `dispatch` is held none starts one; the release of either picks them up.
- The runners alone: `agent-hold set runners "<why>"` (add `--until <time>` for a timed stop; from an agent session it is required, at most 24h, ar-8461) stops every oneshot from starting on every machine until `agent-hold release runners`, except `CRITICAL=yes` ones (the RAM and disk reapers) and persistent runners. `runners.<host>` (the host as `uname -n` to its first dot) does the same on one machine; `session-snapshot down` sets it before a reboot. Each is a hold like any other: synced in `~/.agent/holds`, audited, shown under Holds in the hub and agent-web, and paged by the hold-age watch once a day old; `agentctl list` leads with one while it is set. Only `agent-hold check` exit 1 is a hold: a check that cannot run stops no start, and `agentctl liveness` reports it.
- `agentctl liveness` exits 1 with one line per fault: a runner not running at its times (timer not armed, a persistent runner down, never reported, PENDING with the unit down, or a fire with no run after it), STALLED or FAILED that has held for two runs (`bad_streak` in its state dir, kept by `proof_report`), 3 starts in a row skipped on the fleet lease holder with the runners holds free (`skip_streak`, kept by the stop hook), an invalid conf, a fleet lease with no holder, a failed runners-hold check, or an empty roster. Each line prints only once the same fault shows on two liveness passes in a row (`fault_streak` in the runner's state dir, or `$STATE_DIR/.liveness/<key>` for a fleet-level line); a run under 10 minutes after the last does not advance it. `agentctl liveness --peek` prints every fault standing now, with no streak, and counts nothing: the hub (`hub-core` schedules, which agent-web's Schedules tab reads too) runs that, so only the `fleet-liveness` probe's passes count.
- Every named model call is one line in `~/.local/state/agentctl/calls.jsonl`; budgets are computed from it. Defaults: `BUDGET_DEFAULT_*` in `.local/src/agent-run/lib/budget.sh`; a conf sets only `BUDGET_CALL_USD`.

## Account room

Automated starts (dispatch, queue sessions, runners) go to a Claude account only when it is under its weekly pace. When none is, a pass says "no account has room" and starts nothing. Spend alerts are `sentinel` (`~/.config/agentctl/SENTINEL.md`, "Spend alerts").

### Read the room

1. `claude-acct room` prints the account dir to use and exits 0. Exit 1 means none has room; exit 2 means none has room and one account is unreadable. When refused, the last stderr line names the closest account, its points over pace, and when it runs out at this rate.
2. `claude-acct status` (or `--json`) is the table: 5H, WEEK, GONE (share of the week elapsed), RUNS-OUT, RESETS (a clock more than 6 days out prints `MM-DD HH:MM`, else the weekday), LIVE sessions, 24H-$, ON-PACE, ROOM (ok, or the reason). There is no `pace` verb and no over or under word: the ROOM column is the gate. The hub Fleet and Costs tabs and agent-web print the same verdict from the `claude_account_room*` series, and say `stale` when the textfile is over an hour old (the `claude-acct-usage` timer has stopped).
3. The verdict is each account's `room` object in `claude-acct status --json` and in `claude-acct room --json` (`{pick, why, accounts}`: `pick` is the best account with room, null when none; `why` is the refusal sentence). A `room` object has `ok`, `reason` (`unread`, `capped`, `reserve`, `pace`, `five_hour`, `committed`, or `ok`, the first that refuses), `reasons` (every one, in that order), `why`, `over_points` past the pace line after the slack, `headroom_points` (signed) and `capped`. The rule is written once, in the Rust row (`fleet/src/acct/usage.rs`, fed by the usage pass in `fleet/src/acct/fetch.rs`): week used at most week gone plus the slack, week used under 100 minus the reserve, the 5 hour window under 100 minus the reserve, and the working sessions (busy or in a shell; an idle or waiting one spends nothing) not already using the rest of the week. The reserve is kept for the human's own work. An account with an expired token counts as having room, so check `claude-acct check usage` when `status` looks odd. The machine-mode level scales slack and reserve; the mid numbers are in `.config/claude-acct/pace.conf`, read by `claude-acct` only, with no env override. `fleet-dispatch` and `fleet-shepherd` read `room --json` and never re-derive the verdict. The textfile carries `claude_account_room`, `claude_account_room_headroom_points` and `claude_account_room_reason{reason}`, which the waybar queue chip names when the account gate holds dispatch.
4. Sources that are not Claude accounts (Codex Plus, the LiteLLM keys, the Lazer pool) are rows of `~/.config/claude-acct/sources` (header gives the grammar); each cap on one is the setting `source.<name>.<opt>`, which `settings set` moves live. `status` lists them below the accounts with the same ROOM verdict; `claude-acct room --source <name>` prints one row's verdict (exit 0 room, 1 refused, 2 unread, 3 no such source); `room` and `pick` stay Claude-only. A dollar budget has no pace line: its reasons are `capped`, `reserve`, `parent` (the pool it spends inside is spent) and `max_live` (live items at the cap the row's `rpm` over `run_rpm` sets, canaries too); with `--model`, also `route`, `route_pace` and `route_rpd` (the route took the row's `rpd` requests since 00:00 UTC; its room line counts them). Dispatch reads these through `claude-acct`, never from the gateway or `agent-codex`.
5. Dispatch side: `fleet-dispatch stopped` (add `--json`) and `fleet-dispatch run --dry-run` name every gate in one line each: account room, `fleet-assess` HOLD, load against `DISPATCH_MAX_LOAD`, run units.

### What lifts it

- Time. Pace is a share of the week, so a held account comes back under pace as the week goes by, or when it resets (`RESETS`). Usually that is the only honest fix.
- No run floor: a plain start waits on an account under its weekly pace plus slack (the human, 2026-12-08, deleted `DISPATCH_RUN_FLOOR`), so a pace refusal with every account past its pace is expected. No floor lifts load, memory or a HOLD, and reds start first by the pass order with no floor of their own (plan floors-obey-load P1); an urgent `from: human` item or fresh ask has a human floor that lifts the pace reason alone.
- A hand start (`cl`, `claude-acct pick`) is told which account is closest and is never refused.
- Another account is a human step: `claude-acct setup-token <name>` mints its token into rbw. There is no /login: renew with `setup-token --renew` (once a year; `claude-acct check tokens` shows expiry), and never edit a credentials file (`docs/operations/claude-acct-tokens.md`).
- "Not logged in" on a session: its account has no setup token, the token expired, or rbw was locked on a machine with no pushed copy. `claude-acct check tokens` names which (hourly `claude-acct-tokens` watch); the fix is `rbw unlock`, `claude-acct token push <host>`, or the human's `setup-token --renew <name>`, then resume the session.
- Runner day caps: `agentctl budget <name> raise <usd> [calls]` (Steps, 4). Read why it was spent first; an over-cap `ask-judge` leaves asks with the human, which is safe, and over-cap dispatch work means sessions do not start.

## Do NOT

- Do not raise the slack or reserve in `.config/claude-acct/pace.conf` to make a refusal go away: they set how much of the week the fleet may spend, the human's call and a conf PR.
- Do not refuse or block `cl`, a hand start or a running session on pace, and do not add a deny or a blanket model downgrade.
- Do not hand-edit account token files or `budget-raise` files; use `claude-acct` and `agentctl budget`.
- Do not start a probe session to see if an account works; `claude-acct check usage` reads usage without one. The one probe call is `setup-token`'s verify, which the human runs.
- Do not edit `last-outcome`, `activity.log`, `calls.jsonl` or any file in the state dir to turn a runner green. That is runtime state; fix the cause and re-run.
- Do not raise a cap before reading why the spend happened. A raise on a looping runner just spends more.
- Do not call `claude -p` directly to test a runner; go through `agentctl-run`, which applies the budget and the role contract.
- Do not add a pipeline outside `agentctl-run` without a row in `PIPELINES.md` (`tests/unit/pipelines_doc.bats` fails on it).

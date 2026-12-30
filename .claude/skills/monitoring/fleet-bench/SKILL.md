---
name: fleet-bench
description: >-
  Benchmark the fleet from counted facts: ETAs and accuracy, scorecard, KPIs, blocking asks. Use for "when will agent-N be done", "show me the scorecard", "what is waiting on me", "what rows are left on the boards". Load: fleet-pace.
metadata:
  category: monitoring
  tags: [agents, fleet, benchmark, estimates, observability]
  system: [telemetry]
  reviewed: 2026-12-30
---


# fleet-bench

Benchmarks the agent fleet from counted facts: where every live session is in its plan, when it should finish, how far off that prediction was, and the KPIs, findings and reds that say where the fleet is slow or broken. It is model-free: every number is counted from samples, because model-graded evals on this fleet read 10/10 almost every time and rank nothing. The shepherd and the hub only read it. Its acting half, `fleet-triage` (improve, retro, triage), files rows and queues fixes from these measurements.

## Scope and triggers

Use for "how accurate are the ETAs", "when will agent-N be done", "is work coming in faster than it gets done", "show me the scorecard", "how often does CI go red before merge", "how long do queue items wait", "which asks are blocking", "what is waiting on me", "did anything act on that alert", "which KPI should we work on next", "did that fix move the number", "what rows are left on the boards", and for the ETA per session in a shepherd "where are we" summary. Not for load or holds (`fleet-pace`) and not for what one ended session did (session-outcomes).

## Where to look

- The hub's Scorecard tab: vitals, every KPI past its bar, bottlenecks, the queue and the model lanes. `hub scorecard --md` prints the same page; the 06:45 briefing carries it, the headline and the pending-asks line.
- `kblab bench show`: every live session (phase done/total, bucket, ETA and its basis), ETA accuracy so far, and the last outcome of the bench runners. `kblab bench eta [--json]` is one line per live session; the shepherd's summary takes its ETAs from it.
- `~/.notes/lab/projects/current/agent-runtime/docs/bench/asks.md`: every pending ask in hub Home's order, rewritten by the briefing (`fleet-bench asks --write`). New asks page from `hub needs --page`.
- `fleet-bench requests [--json]`: the human's urgent requests, a plan chain as one row, then what finished since the last rundown. A view reads its `--json`, never its own copy of the grouping (`src/queue/requests.rs`).
- fleet-view (Prefix + Ctrl-g) has a bench section under the asks: the headline, then one ETA row per live session.
- `kblab runner status fleet-bench` and `kblab runner logs fleet-bench -f` for one run.

## Which verb answers what

`fleet-bench --help` is the flag reference for every verb, in the code (`.local/src/fleet-bench/fleet-bench`). This table is the router; the references say how to read the output.

| Question | Verb | Read |
|---|---|---|
| When will each session finish, and how good are the ETAs | `eta`, `report`, `accuracy --json`, `headline` | [method](references/method.md) |
| Per-session hours, nudges, merges, CI | `sessions --json`, `stats --json` | [method](references/method.md) |
| Is work draining, where does it sit | `flow`, `throughput`, `pipeline`, `queue`, `landing`, `waits`, `epics` | [verbs](references/verbs.md) |
| CI reds before merge, cost per repo section | `review`, `sections` | [verbs](references/verbs.md) |
| Which model, skill, size or source pays off | `models`, `skills`, `sizes`, `sources`, `landed` | [verbs](references/verbs.md) |
| What is on the boards, where it came from | `board`, `inflow`, `churn`, `room`, `prio-defaults` | [verbs](references/verbs.md) |
| Runner and launch count, gate changes, asks | `ledger`, `gates`, `asks` | [verbs](references/verbs.md) |
| Is every part of the fleet working | `health`, `bottleneck`, `reds`, `chain` | [verbs](references/verbs.md) |
| Which KPI is past its bar, did a change move it | `kpi`, `effect` | [kpis](references/kpis.md) |
| Does each provisional rule still hold its number | `rules` | `fleet-bench --help`; the register is `~/.config/agentctl/rules.jsonl`, described in `~/.local/src/docs/standards.md` |
| What wants a decision, did anything act on it | `findings`, `loop`, `respond` | [method](references/method.md) |
| Which KPI to work next, which fault gets a row | `fleet-triage improve`, `retro`, `triage` | [triage](references/triage.md) |

## Runners

Three runners run the bench, all confs in the private repo's `.config/agentctl/agents/`, each with `SKILL=fleet-bench`:

- `fleet-bench`: `fleet-bench sample` every 10 minutes. `fleet-sessions` has no event to wait on, so this is a steady poll.
- `nightly-measure` (02:30): its `fleet-review` step is `fleet-bench review`, after the session-outcomes step.
- `briefing` (06:45 and 18:45, `agentctl-briefing`): the morning run carries the scorecard page and runs `asks --write`, and on Mondays `fleet-triage retro`; the evening run stores the comms snapshot.

`fleet-triage triage` runs from every `fleet-dispatch run` pass (`.local/src/fleet-dispatch/lib/pass.sh`). Nothing registers with `fleet-liveness` by hand: `kblab runners liveness` takes every enabled conf with a `SCHEDULE` or `AUTOSTART`, so a bench runner left STALLED or FAILED is named by the watch. Each runner publishes its outcome under its own name through `agent-proof.sh`'s `proof_report`; the contract is DREAMING.md "Fleet bench".

- `sample`: WORKED when it wrote lines, NOOP when no session is live, FAILED (exit 1) when `fleet-sessions` failed. A failed pass writes nothing, so the history has a gap and every number around it stays correct.
- `review`: WORKED when it counted a PR, NOOP when nothing new merged, FAILED (exit 1) when `gh` failed while counting.

The sampler, the scorecard page, the CI count and the ask digest call no model, so they use no subscription or gateway allowance.

## Troubleshooting

| Symptom | Cause and fix |
| --- | --- |
| `sample` is BLOCKED or FAILED and the history has a gap | BLOCKED (exit 0): the fleet state document is stale or missing, so fix `fleet-sessions`. FAILED (exit 1): another reader error or a failed record step. Never backfill `progress.jsonl` |
| `review` counts a red CI run from 20 s before the PR opened | The CI window starts at the PR's first commit, so a red push just before the PR opened counts. Working as designed |
| `kpi` off the lease holder prints `unreadable: ... (rc 255)` and exits 2 | It reads the holder's kept answer over ssh and the holder did not answer in time. Run it on the holder, or `BENCH_HOLDER_HOP=1` to read this machine's sources |
| A chain KPI reads `?` | Its source could not be read; `chain --check` names it on an `unreadable:` line. A `?` is never past its bar |

## Do NOT

- Read a score as a grade of the session. A long ratio usually means uneven phases or a wait on the human, which the samples' `bucket` field shows.
- Edit `progress.jsonl` or any other file under `~/.agent/bench/` to fix a number. Fix the sampler: the history is what every number is rebuilt from.
- Add a model call to `sample`. Judgment belongs in a separate runner that reads these files.
- Copy a figure or a grouping into a view. A view reads the verb's `--json`.

## Related

- `shepherd` and `fleet-lead`: the shepherd's `overdue:` lines are measured against `kblab bench eta`, and its `improve:` due line comes from `fleet-triage improve`.
- `agentctl-session-outcomes` (DREAMING.md "Session outcomes"): PRs, reverts, corrections and cost per ended session. The bench joins it by `session_id` and does not count those again.
- `fix-red`: owns a red once triage queues it. `board-cleanup`: its steps 2 and 8 are `fleet-bench board` calls.

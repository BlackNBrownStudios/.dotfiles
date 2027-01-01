# Priority

One meaning for every priority word the fleet uses, and the table of scales that keep their own field. A scale links here for what its levels mean and keeps only its own mechanics (who types it, which command, which reader). A scale whose level changes nothing is deleted.

## The four meanings

| Word | Means | Order it gives work | What it reaches, where a scale pages |
| --- | --- | --- | --- |
| urgent | Prod, money, data or a red on main is broken now, or the human asked for it today | Starts now | The human's phone |
| high | Blocks a release, a focus-project epic or another agent | Next in line | The phone, and the shepherd for a watch |
| normal | The default for real work | Waits its turn | Silent |
| low | Upkeep, cleanup or FYI | May wait or be dropped | Silent |

A work scale (queue, board) only orders work: it never pages. A paging scale (watch severity, page priority) adds the page rules of the `comms-standard` skill on top: a page goes out at high only when the human alone can unblock it, so a high queue item that blocks another agent is not a high page.

Why: nine scales grew apart, so "high" meant a page on one, a default on another and nothing on a third (2026-11-21 read: 68-72% of done queue items were high, 25.6 buzzes a day against a cap of 15). A level that most items carry ranks nothing.

- A scale with fewer words uses the nearest ones and says which in the table below. It never adds a fifth word.
- A level earns its place only by changing what a reader does. The "Reader and effect" column says what; an empty cell means the scale is a candidate for deletion.
- An agent never raises a label it set to urgent because its parent was urgent. Urgent comes from the human's own words or from a red; a plan phase an agent wrote is high at most, except the fix phase of an urgent human bug, marked `(urgent)` in an approved plan (`planning.md`, Phases).

The words, their rank order (0 is the most urgent, `urgent` 0 to `low` 3) and the default of an untagged row (`normal`) are data: `.config/priority/priorities.json`. Shell reads it through `.local/lib/priority.sh` (`prio_rank`, `prio_text_rank_set`) and Rust through `agent_core::priority`, which embeds the same file (hub-core, agent-web and hub-tui import it from there). A caller that wants the other order compares the other way; it never re-codes the words. Why: five tools each coded the words and two of them inverted the order (ar-6694).

## The scales

| Scale | Where | Levels | Maps to the four | Set by | Reader and effect |
| --- | --- | --- | --- | --- | --- |
| Queue item priority | `priority:` in an `agent-queue` item (`~/.local/src/agent-queue/docs/item.md`) | urgent, high, normal, low; default high for the human's add by hand | identical | `kblab item add --priority`, `bump`; a session names its own; dispatch's promote takes the row's (an untagged row gives normal) | `agent-queue` order (`item-list --order`, `.local/src/fleet/src/queue/order.rs`): red, urgent, sprint, the human's own `#requested` items (any priority), then high, normal, low, a ready urgent or high chain successor first in its tier; urgent runs now past the cap and the pace, and its PR enters the merge queue first (`ci.md`); urgent and high start at add, normal and low wait for a dispatch pass |
| Board row tag | `#urgent`, `#high`, `#normal` or `#low` on a row, exactly one, none on an epic row, which ranks as its most urgent open row (`epics::Index::epic_priority`), or shows as `empty` and ranks as low with none (`notes-cli` README, "Row format") | urgent, high, normal, low; untagged is untriaged and ranks as normal | identical | the writer of the row; `notes inbox-triage --priority` tags the rest by the rubric `.config/inbox-triage/rules/priority.md`, and `--retag <word>` re-judges the open rows carrying one word (a started row is never asked: its tag ranks the live item) | `notes-cli/src/rank.rs`: the one order rows are worked in, after a row due soon and before `#requested` |
| Retired row words | `#medium`, `#p0`..`#p3` | none | none | nobody: every `ptask` edit refuses to write one | no reader: a row carrying one ranks as untagged (`RETIRED_PRIORITIES` in `projects/shape.rs`), and `notes doctor --projects` names it |
| Project `#prio/focus` | `#prio/focus` on a project's `Version:` line, with its `Focus until:` | focus, or no tag | not a level of work: the sprint switch, so it maps to none and orders nothing | the human, `notes projects --prio <name> --set focus\|normal` | `window::runs_sprints`: only a focus project's release windows run as sprints (`stages.md`). No project has a share of starts: load and cost alone bound how many start (the `fleet-dispatch` skill, Room to start) |
| Runner `PRIORITY` | `PRIORITY=` in a runner conf (`~/.config/agentctl/README.md`) | must, low; a conf with a `ROLE` is must unless it says low, one without takes none (no model, no reader); a runner is off by `ENABLED=no` | must is high, low is low | the runner's author | the Costs tab's Consumers (hub-core `gateway.rs`) lists each runner that has one, calls a must runner on a low team, key or source a MISMATCH and reads a stopped must runner as bad; nothing throttles on it (a consumer with its own gateway key declares `metadata.priority` on the key instead, where `off` stays a key level) |
| Runner `CRITICAL` | `CRITICAL=yes` in a runner conf | yes, no | a boolean flag only | the runner's author | the runner starts while the `runners` hold is set (a reaper whose disk or RAM cannot wait) |
| Sentinel watch severity | `severity:` in `~/.agent/watches/<name>.yaml` (`SENTINEL.md`, "Paging") | low, normal, high, urgent; `sentinel-manifest validate` refuses any other word | identical | the watch's author | high and urgent buzz the phone and reach the shepherd as a due line; `notify_priority:` overrides the page level, and a command probe's `page: <word>` line overrides both for that trip; the red-watch item floor waits `TRIAGE_WATCH_HIGH_AFTER` at high or urgent |
| Alertmanager severity | `severity` label on a rule (home-config `apps/monitoring/helm-values.yaml` routes) | critical, warning, info | critical is high, warning is normal, info is low: only an urgent watch paints a surface red, and an Alertmanager critical (a failed backup, a down app, a full host) is amber, while high still buzzes the phone (the human, 2026-12-15); hub-core `am_sev` and the `alertmanager-fleet` probe both read this mapping, so a change edits both | the rule's author | routes: critical to `ntfy-critical` hourly (a stale-backup critical once a day), info dropped; topics `homelab-alerts`, `homelab-security` (digest) and `homelab-trading`, none of them the phone's `agents` topic; the Sentinel watch `alertmanager-fleet` pages a firing `fleet=fix` alert at the level this row maps it to, the highest when several fire |
| Ask impact | `judge_level` of an ask (`.config/agent-ask/policy.md`, "Impact") | self, repo, fleet | not a priority: it is how far a wrong answer reaches | the judge scores it; a policy floor name raises it to fleet | the judge's delay rows: a type answers itself up to its ceiling |
| Ask human-only | `judge_human_only: true` on an ask | true, or absent | a stop rule, not a level: a human-stop rule fired (external, takes-away, or not reversible) | `agent-ask`, from the judge's criteria | the ask always goes to the human, whatever its level; `judge_human_only_live_pct` trips on one the judge answered |
| Page priority | `agent-notify -p low\|normal\|high\|urgent` | low, normal, high, urgent | identical | the sender, by the page table in the `comms-standard` skill ("Priority") | ntfy 2, 3, 4, 5; the phone subscribes at minimum High, so only high and urgent buzz |

Which scale to read for a question:

- What starts next: the `agent-queue` order, red, urgent, sprint, the human's `#requested` items, then the item's priority (its row's, while it has one), a chain successor first in its tier. No project rank.
- What the phone does: page priority; a watch's severity sets it unless `notify_priority:` says otherwise.
- What the judge answers alone: ask impact, never a priority.
- CI and release have no scale of their own. They take the four words through the table below: a red on main is urgent, a release-blocking check is high.

## What is critical, per system

Only urgent is red on any surface: the urgent watches are the critical systems, prod apps, the home cluster and the fleet dead or deaf (pages undelivered); every other firing watch is amber (`dashboards.md` rule 5; the human, 2026-12-15).

DRAFT. The rows are proposed from the watches and routes that exist today, keyed by the ids in `systems.md`. They are not the rule until the human approves them in the ask filed with this doc; a changed row is edited here in the same PR that changes the watch or route it describes.

| System | Urgent: broken now | High: blocks a release or another agent | Low: may wait |
| --- | --- | --- | --- |
| ci | main red; the merge gate down for every PR | a required check red on a release branch; a quarantine entry about to expire | a flake in a non-required job |
| tests | none: a red nightly is CI work, amber (the human, 2026-12-15) | the nightly `Tests (all)` red with no owner; a failing test in a release-blocking suite | a quarantined test with a live owner and expiry |
| deploy | a prod deploy failed or rolled back | a release run red before its promised date | deploy drift |
| telemetry | a prod health signal down (an API or a payout path returns errors) | an error or crash rate past its budget | a missing dashboard |
| docs | never | a doc that sends a release step wrong | stale wording |
| security | a leaked secret or a prod credential exposed; a hole below that is live in prod | a critical CVE in a running image; an auth check missing or trusted from the client; private data (PHI, PII, secrets) readable by the wrong person; a private service reachable from the internet | an advisory in a dev dependency |
| auth | prod sign-in broken | a role or session bug blocking a feature | none |
| data | data loss, or a data invariant broken in prod | a stale backup; a migration blocking a release | retention tuning |
| payments | a payout wrong or failing | a purchase flow blocking a release | none |
| recovery | a host down with no restore path | a restore untested past its interval | runbook polish |
| store | a live listing pulled | a review or upload blocking a promised release | listing copy |
| save | player data lost or corrupted on update | a save migration blocking a release | none |
| netcode | the dedicated server down during a live playtest | a sync bug blocking a playtest date | none |
| gameplay, ui, input, audio, look, onboarding, perf | never | blocks a focus-project epic or a playtest date | everything else |
| dispatch | nothing starts on any lane, or a landing merges a red head or loses work | a fault that happens now or recurs and starts the wrong item, strands an item, a worktree or a PR, or holds a landing | a runner conf tidy-up; a queue label nobody acts on |
| sessions | every session stuck (one stuck session is the sessions plane row below) | a session read in the wrong state, a false nudge or page, or an ask or answer lost | wind-down wording |
| views | never | the hub, agent-web, waybar or the wall shows a wrong state or number the human acts on | layout, colour or wording |
| notes | a board, note or memory write lost or corrupted | a row or tag dropped or filed to the wrong board, or a count the board, pace or forecast reads that is wrong | stale skill or rule wording; a missing doctor check |

Fleet planes, by the same four words:

| Plane | Urgent | High | Low |
| --- | --- | --- | --- |
| queue | the human asked for it today, or a red on main | blocks a focus-project epic or another agent | upkeep; a plan phase an agent wrote is high at most |
| sessions and shepherd | a session holding a prod fix is stuck | a session another is waiting on is stuck | a session closing its own housekeeping |
| pages | prod down, the workstation at 3x its cores over 5 minutes (`fleet-thermal`) | only the human can unblock it and waiting costs within the hour | recoveries and all-clears |
| asks | a human-stop ask on prod, money, data or secrets | a fleet-level rule change | a self-level choice the judge answers |

The dispatch, sessions, views and notes rows are agent-runtime's own systems (its `systems` in `project-map.json`). Their high cell, and a fault in the runtime's own telemetry or CI gates that recurs or gives a wrong state, a false page or lost work, hold until the human ends their ask of 2026-11-24, runtime stability first (its switch was agent-runtime's `#prio/high`, retired in ar-5207); then such a fault is normal. Its telemetry, ci and tests otherwise take the base rows above.

The `runtime-fault` reason also needs the row to name its live evidence: a red check or tripped watch, a FAILED run or a STALLED item, by id, date or count. Why: the 2026-12-19 board-cleanup pass read 48 rows carrying it and 13 (27%) named none (perf targets, a refactor, a hygiene row, a decision); those are normal or low.

A fault or a feature with a named benefit is normal at least, under a "to standard" epic too; only the faults these tables list as low stay low (on 2026-11-24, 579 fix and 609 feat rows sat at low, filed so by their sessions). `project-stage-check --file` files its gap rows untagged for that rubric to judge, no longer `#low` by origin.

## The reason on every row

A board row carries a priority word and a `#why/<slug>` from `.config/inbox-triage/rules/priority-reasons.tsv`, each slug naming one priority. A row with no reason, or no priority, is a default: `fleet-bench prio-defaults` counts them by the filer that wrote the row.

- Backfill: `notes inbox-triage --priority --reasons --retag high`, run from the deployed `notes` on PATH with its default `--prompts` (a worktree copy of a prompt is refused: its rendered prompt is not one of the agent's PROMPT files). It stops at `MAX_CALLS_HOUR` (120 calls, about 2,100 rows an hour) with "stopped at its budget". Never raise the cap for it.
- A resume asks again every open or started row still without a reason, the said mismatches included, and with `--retag high` every open high row of both lanes, at 40 rows a call, before it reaches a row the last run never asked.
- It keeps the priority a row has. When the model's reason belongs to another priority, the pass says so and writes nothing, so the row stays a default until `--retag` names its priority or the human changes the word. `--retag high` re-judges the open high rows and can lower an agent-lane one; a human row is never lowered (the pass says the lowering and the human decides).
- The count after each run is `fleet-bench prio-defaults`; each run's figures are in the P4 Results of `~/.agent/plans/_live/priority-reasons-default-count.md`. A re-run can lower it, as the model may answer a mismatched row with a reason of its own priority the next time (2026-11-24: 946 -> 812 on the second run). Stop when a run that did not stop at its budget leaves it flat; the rest is then mismatches for `--retag` or the human.

## Checks

- A scale this doc misses shows up as a new hit of `rg -ln "^priority:|^severity:|^PRIORITY=|judge_level" ~/.agent/watches ~/.config/agentctl`: a file that is neither a watch manifest, a runner conf nor a queue item is a new scale and gets a row.
- The watch levels in use: `grep -h '^severity:' ~/.agent/watches/*.yaml | sort | uniq -c`. `SENTINEL.md` keeps no list of them.
- `kblab bench kpi` carries `buzzes_per_day`, with its threshold in `~/.config/agentctl/kpi-thresholds`, and `requested_unstarted_h`; `requested_unstarted_h` is report-only, a backlog age with no bar, and a split request (open rows under it by `#of/`) ages by its oldest open child, which the chain notes name (`via its open child`), or not at all once a child is started; `fleet-dispatch requested-stalled` is its per-row bar, each human-asked `#requested` row past 72 hours unstarted named with why. This doc adds none.
- `tests/unit/lsd_index.bats` checks this doc has its row in `README.md`.

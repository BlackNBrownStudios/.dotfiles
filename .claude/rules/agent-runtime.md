---
paths:
  - ".local/bin/agentctl*"
  - ".local/bin/agent-queue"
  - ".local/src/agent-queue/**"
  - ".local/src/agent-land/**"
  - ".local/bin/fleet-*"
  - ".local/bin/claude-acct"
  - ".local/src/claude-acct/**"
  - ".local/src/fleet-*/**"
  - ".local/src/fleet/**"
  - ".local/lib/session-outcomes.sh"
  - ".local/src/agent-run/**"
  - ".config/systemd/user/**"
  - ".config/fleet-bench/**"
  - ".config/claude-acct/**"
  - ".claude/hooks/stop-post.d/90-session-spend.sh"
  - ".claude/hooks/stop-post.d/91-item-open.sh"
  - "tests/**/agent_*.bats"
  - "tests/**/agentctl_*.bats"
  - "tests/**/fleet_*.bats"
  - "tests/unit/session_*.bats"
  - "tests/unit/pipelines_doc.bats"
---

# Agent runtime

- Session evals: `agentctl-session-outcomes` records each session nightly in `~/.agent/outcomes/{project}/` from transcript structure, git and gh, and the `fleet-bench` scorecard turns those into KPIs; `agentctl-session-outcomes worst` lists the sessions to look at first, and `agentctl-session-outcomes lessons` says whether a lesson with a sig changed behaviour. `~/.agent/evals/` is the read-only archive of the retired per-Stop judge. The rule and its why: "Session quality" in `.local/src/docs/standards.md`.
- Automated lanes run on budgets and stop themselves at them; human sessions get alerts. A runner's conf sets `BUDGET_CALL_USD`; `BUDGET_DAY_USD` and `MAX_CALLS_HOUR` are one default for every lane, which no conf copies (`BUDGET_DEFAULT_*` in `.local/src/agent-run/lib/budget.sh`, 1000 and 120 by ar-4732; over one it reports BLOCKED and exits 75; `tests/integ/agent_run_budget.bats`). A cap is a checkpoint; how it is checked, paged and raised is `~/.config/agentctl/README.md` and the `fleet-runners` skill. A queue session is held to its item's budget by `#size/` tag (`FLEET_SHEPHERD_BUDGET_*`, the `runner.shepherd.*` settings in its conf, read by `.local/src/fleet/src/shepherd/conf.rs`) as checkpoints: the shepherd lets one still WORKING carry on to `FLEET_SHEPHERD_BUDGET_EXTEND` budgets and parks one stalled or past that, paging once (`tests/integ/fleet_shepherd/fleet_shepherd_samples.bats`). A STALLED session that survives its nudge `FLEET_SHEPHERD_TAKEOVER_MIN` is closed for a fresh agent to take over, which spends its own item budget (`takeover_sample`; the same file). A `fleet-dispatch run` pass starts only on an account `claude-acct room` says is under its weekly pace and under load, memory and `fleet-assess`; reds start first but no floor lifts those gates for them (`tests/unit/fleet_dispatch/fleet_dispatch_run_floors_part3.bats` "floors obey load"); the other floors are the fleet-dispatch skill's, "A pass". Spend is watched by the Sentinel watches, and a hand-started session's spend by `stop-post.d/90-session-spend.sh` (`CLAUDE_SESSION_ALERT_USD` and its doubling steps, both in that script; `tests/unit/session_spend.bats`) (runbook: `~/.config/agentctl/SENTINEL.md` "Spend alerts"). The hard limits on what a budget may do are in the repo `AGENTS.md`, "Hard limits on budgets".
- Every pipeline is catalogued from its source: a runner's trigger, model and `EFFECT` live in its conf (`agentctl list --md`), and a systemd timer, path unit, service or model call outside `agentctl-run` gets a row in `~/.config/agentctl/PIPELINES.md`. `tests/unit/pipelines_doc.bats` fails on a missing or dead row. Why: no doc listed every pipeline, and the hand-kept table in the 2026-11 architecture review went stale in two days.
- No project ranks another's work: a row's own priority orders it, `#prio/focus` (`notes projects --prio`) only turns a project's sprints on (as a running sprint lock does on any project), and each project's share cap is its page's `#dispatch/share/<percent>` tag (Flow's dispatch panel; fleet-dispatch skill, "Steering the fleet"). Why: a project ladder set to one value on most projects was noise that hid side effects (the cap read `#prio/low`, so raising agent-runtime to high uncapped it, ar-5207), and a second store (project-map `queue_rank`) drifted within a day.
- Memory consolidation: `nightly-sync` ingests notes into mem0, `dream` promotes durable signal into lessons and `memory/` and proposes facts about the human for mem0 on Home (`agent-propose`, accept posts), and `lab-sync` mirrors git and `~/.agent` into the lab bus, each on its timer in `~/.config/agentctl/PIPELINES.md`. Runbook: `~/.config/agentctl/DREAMING.md`.

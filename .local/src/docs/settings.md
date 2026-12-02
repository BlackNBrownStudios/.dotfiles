# Settings

A setting is one tunable number, switch or list the fleet reads at run time, such as claude-acct's room verdict, dispatch's pace target (`spare`) or the bulk-wake budget. Each one is a row in the registry, `~/.config/agentctl/settings.json`, which lives in the private repo. `settings` (`.local/bin/settings`) lays a standing override or a time-bounded window over any key without a PR. `settings_get` (`.local/lib/settings.sh`) reads the value in force for every caller, in this order:

1. a window for the key that is in force now;
2. else the key's standing override;
3. else the default: the key's line in the conf the registry names, or the row's own `default`.

A window beats a standing override because it is the narrower, timed value: a 300% window inside a standing 100% applies while it runs. When a window ends, the next source is back the next time anything reads the key. No timer resets it: the window expires when it is read.

## Use

```bash
settings                                                  # every key: value in force, source, default, range
settings --group pace                                     # only the pace.* keys
settings --json                                           # the same for the hub, plus the schedule and each row's state
settings get pace.WAKE_BUDGET                             # the value in force; exit 1 when it cannot be read
settings set pace.BURN_OVER_PCT 300 --for 4h              # a window from now (<n>m, <n>h or <n>d)
settings set pace.BURN_OVER_PCT 300 --until 'tue 22:00'   # a window from now to a time
settings set pace.BURN_OVER_PCT 50 --from 'tomorrow 09:00' --until 'tomorrow 18:00'
settings set pace.BURN_OVER_PCT 200                       # a standing override, in place of the last one
settings end pace.BURN_OVER_PCT @1795586400               # end the window that starts then (settings lists each one's)
settings end pace.BURN_OVER_PCT                           # end the standing override
settings history pace.BURN_OVER_PCT                       # every set and end, oldest first, with who made it
settings stale                                            # standing overrides older than stale_days; exit 1 when there is one
settings promote pace.BURN_OVER_PCT --dry-run             # the conf change and PR a promote would make
settings promote pace.BURN_OVER_PCT                       # make the standing override the default, by PR
settings overrides model                                  # a group's live overrides: key, value, conf name, type, tab separated
```

Times are anything `date -d` reads. A window lasts at most the registry's `window_max_days` (7), so a forgotten one ends by itself, and two windows of one key may not overlap. Ending a window in force ends it now, and ending one that has not started removes it.

## The registry

Each row of `settings.json` names a key and how to check a value for it:

| Field | Meaning |
| --- | --- |
| `key` | `<group>.<NAME>`; the group is what `--group` and the hub sort by (`pace.BURN_OVER_PCT`) |
| `type` | `int`, `float`, `bool` (`true` or `false`), `enum` (one of `values`) or `list` (comma-separated) |
| `min`, `max` | the bounds a set must sit inside; a read checks only the type, so a conf line past `max` still reads |
| `conf` or `default` | exactly one: `conf` names an entry of `confs`, whose file holds the default as a `NAME=value` line (a `confs` entry with `dir` and `file` is one file per id: `runner.<id>.<NAME>` reads `<NAME>` in `<dir>/<id>.conf`, `~` is `$HOME`, and its `env` names a variable that moves the dir, for a test; a `path` starting `~/` is a file outside this repo, such as a stowed conf; `prefix` goes before the name on the conf line, so `dispatch.TARGET_PRESENT` reads `DISPATCH_TARGET_PRESENT=`; `json: true` makes the file JSON and the rest of the key a dot path into it, so `kinds.feat.enabled` reads `.feat.enabled`; `yaml: true` is the same for a YAML file, read with python3 and PyYAML; `opts: true` makes it a file of whitespace-separated lines whose first word names the line and whose `opt=value` tokens are the values, so `source.codex.reserve` reads the `reserve=` token on the line starting `codex`); `default` is the value itself |
| `label`, `description` | the hub's name and help text for the key |
| `scope` | `fleet` or `host` |
| `reader` | the tool that reads it, so a change says where it lands |
| `who` | who may set or end it: `human` (an agent session is refused) or `any`; see "Who may set a key" |
| `rule` | the id of the `rules.jsonl` row that says why the key has its `who`, or for a locked row why it is locked |
| `type: "locked"` | a safety switch under an invariant rule, or a tuned bar under a provisional one (model-lane's promote and trainee bars), shown on the page and changed only by a PR: it has `reason`, `file` (the code that holds it) and `rule`, and no `conf`, `default`, `who` or bounds |

A new setting is a registry row by PR to the private repo; the pace.conf keys also need their conf line, and `tests/unit/settings_registry.bats` checks the two agree. The public CI cannot see the private repo, so it reads a byte-identical copy at `tests/fixtures/settings/settings.json` (the sandbox points `SETTINGS_REGISTRY` at it). A registry change updates both in one pair of PRs. The case that compares the two needs the private checkout (`SETTINGS_PRIVATE_REPO`) and skips without it, so the private repo's CI (the `queue-doc` workflow) runs it and fails when they differ. `settings_registry.bats` also checks each row is well formed and that each default passes its own type and bounds.

## Who may set a key

An agent session may not set or end a `who: human` key: the human sets it on agent-web's Settings page, and an agent that wants it moved asks with `agent-ask post`. A `who: human` key is a budget or a cap that bounds the fleet itself: pace, the runner budgets, the shepherd's spend checkpoints, its pass debounce and the delays before it pages (unhandled, stuck), the ask judge's promote bars and precedents, a capacity source's reserve, live cap, run cost and alert, the notify buzz budget, intake, the queue and propose caps, the kinds, and the dispatch targets, floors and caps. The rest are `who: any`, which any caller may set: runner ENABLED and runner tunables (the shepherd's nudge gap among them), a capacity source's rate limits and priority, the CI nodes, classes, and the dispatch timings, retries and display sizes. The rows `settings-who-human` and `settings-who-any` in `rules.jsonl` carry this rule.

`settings set`, `settings end` and `settings promote` (`settings_refusal`, `.local/lib/settings.sh`) take an agent session to be any caller with one of `SETTINGS_AGENT_ENV` set (`CLAUDE_CODE_SESSION_ID`, `CLAUDECODE`, `CODEX_THREAD_ID`, `GEMINI_CLI`, `OPENCODE`, `AGENT_QUEUE_ITEM`). agent-web's audited path is the human's, so it may set a `who: human` key even when agent-web itself runs under one of them. Each refusal goes to history as op `refused` with `by` naming the variable (`CLAUDECODE=1`), so `settings history KEY` shows what an agent tried. Two limits: a shell that inherited one of them (a tmux server an agent started) is refused as an agent session, so the human there unsets it or uses the page; and `AGENT_AUDITED` is the same kind of claim, so a session that sets it to its own pid passes as agent-web. A malformed row of a `who: human` key is not a value anyone chose, so any caller may `settings end` it.

A locked key is refused to everyone, agent-web included: `settings get` prints nothing for it, a hand-written override row of it is ignored, and the page shows its reason, file and rule with no editor. Changing one is a PR to its `file`, under its `rules.jsonl` row.

## Coverage

Every switch the fleet runs on has a registry row, settable or locked, or an entry in the registry's `pending` list. `pending` holds the surfaces whose phase has not landed yet, and it only shrinks. `tests/unit/settings_coverage.bats` checks the public surfaces: each hook in `.claude/settings.json` and `.config/codex/hooks.json`, each walker-guards `GUARDS` entry and each stop-checks.d and stop-post.d script, as `hook.<name>`; and each cap token (`reserve`, `max_live`, `rpm`, `rpd`, `run_usd`, `alert`, `priority`) in `.config/claude-acct/sources`, as `source.<name>.<opt>`, with no row left over for a token that is gone. `settings_registry.bats` checks the private ones with the private checkout: each `agents/*.conf` line (`runner.<id>.<NAME>`, `dispatch.<NAME>` for fleet-dispatch's prefixed lines) and each `kpi-thresholds` bar (`kpi.<name>`). A row covers the conf line its default resolves to, whatever its group. Each case also fails on a pending entry that no longer matches a surface without a row. A new switch therefore needs a row; a pending entry is only for a surface whose plan phase is still open.

## Hard-coded policy lint

A policy-shaped default in code, a shell `${NAME:-<number>}` or `${NAME:=<number>}` or a Rust int or float `const` under `.local/bin`, `.local/lib` or `.local/src`, is a registry row of its tool (its key ends in `.NAME`, or the variable the default is assigned to, and its `file` or `reader` names the tool), carries a `# mechanism: <reason>` comment (`// mechanism:` in Rust) on its line or the line above, or is a line of `tests/policy-defaults.baseline`. A mechanism number is how the code works (a retry count, a poll interval, a guard timeout, a display width), where an operator has nothing to choose; one marker speaks for one default. The baseline holds what was in the tree when the lint landed, a line per default, and only shrinks: a line no default needs fails, and so does a line the base branch did not have, so a new default gets a row or a marker. Not scanned: Duration consts, Python and TOML defaults, Rust test modules. `tests/lint-policy-defaults.py` holds the rule and `tests/lint.sh` (house rule 5) runs it on every PR; `--write-baseline` prints the baseline the tree needs, for the PR that shrinks it.

## Hooks

Each hook, guard and stop script that is not a safety switch has a `hook.<name>.MODE` row (`deny`, `report` or `off`, default `deny`, `who: human`), and its numbers are rows beside it: `hook.session-spend.ALERT_USD`, `hook.large-read-guard.MAX_LINES`, `hook.empty-wakes.MAX`, `hook.stop.TIMEOUT`, `hook.long-session-handoff.TURNS`, `.EVERY` and `.MAX`. A safety guard (release, skip, gh-login and the rest of the `locked` rows) has no mode a session can move.

- One reader per language, the same rules: `settings_get` and `hook_mode <name>` in `.local/lib/settings.sh` for shell, `hooklib.hook_mode(name)` and `hooklib.hook_value(key)` in `.claude/hooks/hooklib.py` for Python. A window beats the standing override, which beats the row's default. A hook with no row, a locked row, a bad value or an unreadable registry runs as `deny`: a hook never relaxes by accident. A number that cannot be read makes its hook allow (large-read-guard) or skip its page (session-spend, handoff), never block.
- `report` runs the hook, logs the denial it would have made as a line of `~/.agent/settings/hook-report.jsonl` (`at`, `hook`, `mode`, `session`, `text`; `SETTINGS_HOOK_REPORT` moves it) and lets the call or Stop through. The line carries the hook's own name. Nothing reads the file yet but a person (`jq` over it), and it is not capped; a hook left in report mode appends a line per would-be denial. `off` skips the hook and logs nothing.
- Walker-guards reads the mode once per guard, so one guard can be off while the rest of the Bash guards run. `pre-stop-checks.sh` reads it once per script: the script's file name less its `NN-` prefix and `.sh` is the hook name (`10-git-workflow.sh` is `hook.git-workflow.MODE`). The old switches, `chmod -x` on a stop script and `CLAUDE_SKIP_ASK_GATE`, are gone: bash runs a file whatever its mode, and `hook.ask-filed.MODE` is the one switch of the ask gate.
- A `metadata.replaces` row in a skill takes `setting: <name>` in place of `mode:`, and its mode is `hook.<name>.MODE`. The shell-test-harness rows are `setting: test-suite`: `settings set hook.test-suite.MODE report --for 2h` lets suite runs through for a window, with each one logged.
- Not yet rows: the `pending` hooks (session-preflight, wind-down and the others), which move in a later phase.

## Runners

`runner.<id>.ENABLED` and a runner's `BUDGET_CALL_USD`, `BUDGET_DAY_USD` and `MAX_CALLS_HOUR` are rows of the `runner` group, so the hub and `settings set` change them with no conf edit or PR. The runner's conf stays the default; a row has `conf: runner` when the conf has the line, else its own `default`. An override reaches the code three ways, all reading the one file:

- `agentctl load_agent` (every verb, `reload` included) lays `runner.<id>.ENABLED` over the conf's `ENABLED`, and `agentctl enable|disable <id>` sets that override (ending it when the conf already says the same) and reloads, so the timer follows. `agentctl enabled <id>` is the unit's start check, so a hand start of an off runner refuses too; fleet-bench's runner counts read it the same way (`settings_runner_enabled`).
- `agentctl-run`'s `budget_conf` lays an override over the conf's budget lines, so a raise or cut applies to the next call.
- `agentctl-run` refuses a call of a runner whose `ENABLED` is no (the conf's line under the override), a hand call too: it prints which switch is off and exits 75, the code every caller already reads as "call not made". A call-kind runner has no timer, so this is its only switch: `agentctl disable ask-judge` stops the judge, `agentctl disable ask-resume` the resume starts, and a malformed `ENABLED` row refuses the call (`--explain` still runs). `agent-ask` reads the same switch for `ask-judge` and `ask-resume`.
- The unit (`agentctl@.service`) runs `eval "$(settings env runner.<id>)"` before `exec ${COMMAND}`, so a runner that reads its budget or tunable from its environment sees the override too. `settings env GROUP.ID` prints an `export NAME=value` for each key with a live override and nothing for the rest; it exits 1, naming the file, on a malformed row.
- A runner's own tunables are rows of the same group, read by the script with `settings_get` and never given a second default in code or in the environment: `runner.shepherd.FLEET_SHEPHERD_GHOST_CANCEL` (`fleet-shepherd ghost-runs`), `runner.inbox-plan.INBOX_PLAN_MAX` and `INBOX_PLAN_REVIEW_MAX`, `runner.inbox-triage.INBOX_SWEEP_QUIET` and `INBOX_TRIAGE_MAX`, the shepherd's `FLEET_SHEPHERD_DEBOUNCE_MIN`, `UNHANDLED_MIN`, `NUDGE_GAP_MIN`, `STUCK_MIN` and spend checkpoints `FLEET_SHEPHERD_BUDGET_S`, `_M`, `_L` and `_USD` (`fleet-shepherd`, every verb), and the ask judge's `runner.ask-judge.PRECEDENTS` (`agent-ask`) and `PROMOTE_BAR_SELF` and `PROMOTE_BAR_REPO` (`judge-eval promote`; fleet has no bar, so no row). A script that needs one reads the key with `settings_require` (`settings_get`, but exit 1 when nothing readable comes back), and a missing conf line is an error, so a test writes the line (`agent_conf_set` in `tests/helpers/sandbox.bash`) rather than exporting a variable.
- `notify.buzzes_per_day_max` (`agent-notify`'s daily buzz budget) is a row of the `notify` group whose conf is the `kpi` entry of `confs`, the `kpi-thresholds` file: its line is the KPI target, and an override moves the budget, not the target. Its reader (`agent-notify`'s `buzz_budget`) reads it only when a high or urgent FYI page is about to buzz, and an unreadable value means no budget, with a line on stderr.
- `notify.PHONE_FLOOR` (`low`, `normal` or `high`; default `low`, no floor; `who: human`) is the lowest priority `agent-notify` sends to the phone, a row of the `notify` group with its own `default`. A page under it skips ntfy and goes to the held log (`agent-notify held`), the ledger and the desktop, with delivery result `held`, so it is not counted undelivered, and it gives its repeat key back so the same fact reaches the phone once the floor is gone. Urgent and safety pages always pass (a decision page does not: at normal it is held, and agent-web still lists the ask), the bound stops at high, and a page the buzz budget turned to low is judged at low. `settings set notify.PHONE_FLOOR high --for 8h` is quiet hours. An unreadable value is no floor, with a line on stderr. Reader: `agent-notify`'s `phone_floor_rank`, read once per page.

A call runner (`KIND=call`: inbox-backlog, inbox-priority, inbox-size) has no timer: agentctl-inbox-triage calls it, and its `ENABLED` row still decides whether the call is made (`agent_enabled_check` in `agent-run/lib/agent.sh`: an off runner is not called, exit `EX_OFF`). Stopping intake as a whole is the intake hold, `agent-hold set intake`, not each runner's `ENABLED`.

A window on `ENABLED` (`settings set runner.dream.ENABLED no --for 4h`) turns a runner off for four hours: the start check refuses from the moment it begins, and `agentctl reload` removes the timer (the verbs and `store-sync` run one). Nothing runs at the window's end, so the timer comes back when `dotfiles-autopull`'s `reload --if-stale` next sees it lag (`timers_lag` lists an armed timer of an off runner and an unarmed one of an on runner alike). `agentctl enable` while a window holds says so and changes nothing.

## Capacity sources

Each cap on a line of `.config/claude-acct/sources` (`reserve`, `max_live`, `rpm`, `rpd`, `run_usd`, `alert`, `priority`) is the setting `source.<name>.<opt>`, conf `source` (`opts: true`; `CLAUDE_ACCT_SOURCES` moves the file). The token on the line is the default. claude-acct reads the group's live overrides once at start (`settings_overrides source`) and lays each after its line's own tokens in `sources()`, so the override wins for `room`, `status` and `check pace` alike, and a malformed override row stops claude-acct, naming it, the way a pace row does. `run_rpm`, `parent` and `host` describe the source and are no caps, so they have no row. A new cap token needs its row (`settings_coverage.bats`); `settings promote` refuses a `source.*` key, so a value worth keeping is changed on the line by PR, then `settings end`.

## Dispatch, kinds, classes, queue and intake

The caps and switches dispatch and intake read are rows too, so the Settings tab and `settings set` change them live. Each reader still lets its environment variable win, for a test or a hand run.

| Group | Default from | Reader |
| --- | --- | --- |
| `dispatch.<NAME>` | the `DISPATCH_<NAME>=` line of `~/.config/agentctl/agents/fleet-dispatch.conf` | `dispatch_conf_pairs` (`.local/lib/dispatch-conf.sh`) puts each live override ahead of the conf lines, for fleet-dispatch's `dispatch_conf_load` and every `dispatch_conf_value` caller; a `DISPATCH_*` variable beats both |
| `kinds.<kind>.enabled` | `.config/fleet-dispatch/kinds.json` | fleet-dispatch's `load_kinds` and `skip_exits` read the file through `settings_json_overlay kinds`, and the hub's Ladder through `settings::read` |
| `classes.on`, `classes.window_days`, `classes.starve_days`, `classes.<class>.share`, `classes.<class>.min_live` | `.config/fleet-dispatch/classes.json` | agent-queue's `class_cfg` (pick, mix) reads the file through `settings_json_overlay classes`; a class row's `path` names the class by its `name` (`classes.bug.share`), a class that sets no `min_live` has no row for it, and `starve_days` must stay at or under `window_days` or `agent-queue mix` refuses the file |
| `workers.<name>.max_tier` | `.config/fleet-dispatch/workers.json` | fleet-dispatch's `workers` reads the file through `settings_json_overlay workers`; the unattended tier ceiling still caps it |
| `queue.cap` | its row | agent-queue's `aq_cap` (admission, make_room); `AGENT_QUEUE_CAP` wins |
| `propose.max` | its row | `agent-propose add`; `AGENT_PROPOSE_MAX` wins |
| `intake.daily_cap` | its row | `notes` gate (`intake_daily_cap` runs `settings get intake.daily_cap`) |
| `land.REVIEW_SHARE` | its row | `agent-land` reads it once at start; `AGENT_LAND_REVIEW_SHARE` wins |
| `queue.AQ_HELD_DAYS` | its row | `agent-queue`'s `aq_held_days` (the admission log's window and `admission`'s held count); `AGENT_QUEUE_HELD_DAYS` wins |
| `gh.BUDGET_RESERVE` | its row | the `gh` wrapper, only when a read could wait (the budget is under its reading, no human at a terminal); `GH_BUDGET_RESERVE` wins; an unreadable value defers nothing and says so on stderr |
| `session.AWAY_AFTER_MIN`, `session.FLEET_IDLE_MIN`, `session.FLEET_IDLE_CLOSE_MIN`, `session.AGENT_BROWSER_CAP` | their rows | `fleet-presence` (`AWAY_AFTER_MIN`), `fleet-sessions` and `fleet-shepherd` (the idle minutes; `fleet-close-diff` follows the version it compares), `fleet-sessions`' browsers lib; each name's env variable wins, and a value that is not a whole number stops the tool, never a default in code |

Four dispatch lines stay conf-only: `DISPATCH_CLEANUP_PROJECTS`, `DISPATCH_PROFILES`, `DISPATCH_ROLLUP_BOARD` and `DISPATCH_ROLLUP_TAGS` are space-separated word lists, which the registry's comma-separated `list` cannot hold. `settings_registry.bats` checks every other `DISPATCH_` line has a row and every kinds.json kind has its `enabled` row. `settings promote` writes a dispatch key on its line in the private conf and a kinds or classes key on its own line of the JSON file.

## Models

The `model.*` rows are three lines of model-lane's `lanes.yaml` (private, `~/.claude/skills/model-lane/lanes.yaml`; `MODEL_LANE_YAML` moves it, for a test), each row's `path` naming its line. model-lane holds those lines as its defaults and runs `settings overrides model` once per call, laying each override at its path before its own checks; a failed read stops it with the reason, so a rollback the human set is never run past on the defaults.

| Key | Line | Who |
| --- | --- | --- |
| `model.LANE_MODE` | `mode`: `auto`, or `shadow`, the rollback that routes everything on opus | human |
| `model.TRIAL_SHARE.<lane>` | `lanes.<lane>.trial_share`: one in N of the lane's classed LLM picks runs on a trial, 0 none | any |
| `model.CODEX_FILL_TARGET` | `fill.codex:sol.target`: the percent of the week gone that codex:sol's used share keeps up with | any |

`model.PROMOTE_BARS` and `model.TRAINEE_BARS` are locked: tuned numbers under provisional rules with revisit triggers, changed by a PR to `lanes.yaml`. `settings_registry.bats` checks every lane with a `trial_share` has its row. `settings promote` refuses the group, since it writes `NAME=value` lines only.

## KPI bars, sessions and landing

Each line of `kpi-thresholds` (`confs.kpi`, env `AGENTCTL_KPI_DIR`) is a row `kpi.<name>`: a number a person tunes, so `settings set` and the Settings tab change a bar with no PR, who `human` (an agent could loosen a bar to go green). The conf line is the default and the KPI's target; an override moves the bar the readers see, not the line. Every reader takes the bars through `settings kpi FILE` (`settings_kpi_lines`), which prints the file's `name=value` lines with each live override laid over its line, so a reader that filters, greps or `kv_json`s the lines (fleet-bench's `kpi_lines`, `skill-drift --dups --check`, `comms-lint`) needs no key by key lookup, and a test's own threshold file still works. `notes doctor` and the board's urgent guard read `kpi.urgent_per_board_max` and `kpi.stale_urgent_d_max` through `settings get`; a read that fails is a warning, never a number in code.

A ratchet bar only moves by a PR, so its row is locked: the ratchet bars of kpi-thresholds only move down, by a PR, and are never raised or set from a page. They are `dup_pairs_max`, `chain_drift_max`, `chain_inbox_drift_max`, `worktrees_held_max`, `worktrees_held_over_7d_max`, `ask_wait_p90_min_max` and `fn_over_cap_max`. A locked row has no override, so `settings kpi` prints its conf line as written. A burn-down bar (`fn_over_cap_max=<base> -<n>/week from <YYYY-MM-DD>`) moves down with no PR: `settings kpi` prints <base> less <n> for each whole week since the date, never below 0. `land.CHECKS_WAIT_TIMEOUT` is locked too: a red is never passed by raising a timeout (`ci.md`).

## CI per machine

`ci.<node>.ENABLED` (yes or no, default yes) is a row of the `ci` group for each CI node, so the Settings tab and `settings set` switch a machine off for CI with no PR and with the node still a runner. `ci-node` (`.local/bin/ci-node`) is the one writer on the cluster side:

```bash
ci-node                          # each CI node: its setting in force, source and taint now
ci-node off tuf-b550 --for 4h    # the setting no for 4 hours (settings set's own --for/--until), then apply
ci-node on tuf-b550              # back: ends the override, then apply
ci-node apply                    # make every node's taint match its setting
```

A node whose setting is `no` carries `<domain>/ci-off=true:NoSchedule`. The CI scale sets tolerate only `<domain>/ci`, so no new CI pod lands there; the pods already running finish (nothing is evicted), and the node keeps its `ci` taint, label and inventory entry, so switching back is the whole of returning it. A non-CI pod is unaffected: it never tolerated the `ci` taint. The domain is read from the nodes' own `<domain>/ci` taint, so it never appears in this repo. The hub's machine rows read the taint as the state `off for CI` (`hub_core::jobpods`).

`apply` runs from `ci-node off|on`, by hand, and every 5 minutes from `ci-node-apply.timer`, which is armed on every host and acts only where the login can patch nodes (the workstation's; elsewhere it says so and exits 0). The timer is the one sample because a window ends with no write, and the Settings tab's write is a direct `settings` child: a change made there takes effect within 5 minutes, or at once with `ci-node apply`. A node added to CI needs its `ci.<node>.ENABLED` row in the registry (both copies, as for any key); a row whose node has no `ci` taint is reported by `apply` as stale and changes nothing.

## Where the overrides live

`~/.agent/settings/overrides` holds one `key|value|from|until|by` row each (epoch seconds; an empty `until` is a standing override). `by` is `agent-web` when the hub's audited route ran the command (`AGENT_AUDITED` is its pid, the test `lib/audit.sh` makes) and `hand` otherwise. Only `settings_write` writes the file, under a lock, replacing it whole, and dropping ended windows as it writes. Each set and end also appends a line to `history.jsonl` beside it.

The file syncs across hosts with the rest of the store (`store-sync`), so a set on one host reaches every host's readers. Its merge goes row by row: a set on each host keeps both, a row one host ended stays ended, and a row both hosts changed differently keeps the one that moved from the last common copy. The lock and temp files stay on each host.

`claude-acct status` names the allowance in force on its fleet line ("allowance 400% (default)", "allowance 300% to Tue 22:00"). The textfile publishes `claude_fleet_allowed_points_per_hour` (what the pool sustains times the allowance) and `claude_fleet_spare_sessions` (dispatch's pace target, which dispatch itself reads live from `claude-acct room --json`), so a surface reads them with no second formula. The allowance loosens only room's `committed` check: pace, reserve, five_hour and capped still refuse on their own.

## A standing override is not a default

A standing override has no end, so one left alone becomes a second default that no PR reviewed. `SETTINGS_STALE_DAYS` (14, in `lib/settings.sh`, the only copy: `settings --json` carries it as `stale_days`) is how long one may stand. Past it, `settings stale` names it and exits 1, the Settings tab marks the row, and the `settings-stale` Sentinel watch trips. A window is never stale: it ends by itself.

There are two ways out. `settings end KEY` drops the override and the default is back. `settings promote KEY` makes the override the default, in the file the key's readers take their default from, wherever that file lives. For each repo that holds such a file it cuts a branch from the trunk in its own worktree (`~/.worktrees/<repo>-promote-<key>`), makes the edit, pushes, and opens a PR: through `gh` for this repo, through the Forgejo API (`so_forgejo_get`) for the private one. The edit depends on where the default lives:

- A conf line (pace, dispatch, a runner's conf) is set in the quotes it had.
- A JSON conf value (kinds, classes, workers) is changed on one line: the first that holds its field at or after the step before it (its class's `"name"`, its worker's key). jq checks the result is the old file with only that value set.
- A registry row's own `default` (intake, queue, propose, ci) is changed in the private registry and in its public fixture. That makes two PRs, the fixture's first, because the private CI compares the registry with public main's fixture byte for byte.
- A runner row with its own default (a conf with no `ENABLED=` line) gets the line added to its conf, and the row names `conf: runner` in place of its default (`settings_registry.bats`: a row has a conf exactly when its conf has the line).
- A capacity source token (`source.*`, an `opts` conf) is refused: promote writes no token on a sources line yet, so the line is changed by PR, then `settings end`.

The last PR's body ends with `After deploy: settings end KEY`, so `agent-land` drops the override when that PR merges; until then the override stays in force. Every edit is first made on a scratch copy and the forges are read before anything is cut, so a refusal there cuts nothing; a failure while opening the second PR leaves the first one open and names it. `--dry-run` prints each edit and PR and writes nothing. Promote takes only a standing override that differs from the default.

## Where to see and set it

The Settings tab has six inner tabs in agent-web, Fleet, Intake, Projects, Apps, Switches and Watches (`hub_core::layout`), and the page draws and reads only the one that shows: the registry while one of the first three shows, the app flags on Apps, the live switches on Switches or Watches. Which registry group Fleet or Intake draws is `hub_core::settings_page::INTAKE_GROUPS`, carried on each group as `inner`. The hub TUI's Settings steps the same six with Left and Right and draws only the open one; Apps there is a pointer to agent-web. `#settings/settings-intake`, `settings-projects` and `settings-apps` open their inner tab. Fleet (agent-web and the hub) lists every registry key by group with its value in force, source, default, range and reader, the schedule (each override and window, who set it and until when), a stale mark, and each key's history (`hub_core::settings_page`, one read of `settings --json` and `settings history` shared by both). The Pace group leads: it shows the allowance in force and what it lets through (the fleet burn against the sustainable and allowed rates, and the spare sessions) as Costs > Limits does, which keeps that read-only picture and links here.

agent-web alone sets and ends: a typed editor on each key (a number, a switch, a choice or a list by the key's type) with a for/until picker posts to `/api/settings/set` and `/api/settings/end`, audited as every agent-web write is, so the row's `by` is `agent-web`. `hub_core::settings` checks the key against the registry, the value against its type and bounds, and the times against `@<epoch>` or `YYYY-MM-DDTHH:MM` before building the `settings` argv. The page sends `@<epoch>` from its own clock, so the browser's time zone is the one that counts. On a refusal the page shows the CLI's own words. A `who: human` key carries a human pill and says who sets it. The locked rows are one Locked group, whatever their key's group, each with its reason, file and rule and no editor; `hub_core::settings` refuses a set of one (a locked key takes no value), and the CLI refuses an end and logs it. The hub TUI is read-only, and promote is the CLI's (the page shows its command on a stale row). The page repaints when the overrides file changes; a window that ends with no write shows as ended within the read's cache time.

The Intake inner tab is the gates on new agent rows: the daily cap and the queue cap (`queue.cap` set to 0 means no cap, so it never closes the queue), and a table of each project's own intake and inbox (one button each, see below) with the rows its cap admitted and refused today (`notes ingest cap --days 1`, `hub_core::settings_page::IntakeGroup`; the counts are read with the page, so a refusal after the page loaded shows on its next read, at most a few minutes on, and a failed read says so rather than showing 0). The queue cap has no per-day count: its refusals are not in the intake record. The fleet switch is not a setting: it is the intake stage's hold (`agent-hold set intake`, or Switches with resource `intake`), which the tab names.

The Projects inner tab is each project's switches, tags on its page rather than registry keys: intake (`#intake/paused`: the board takes no new agent row; its button is on Intake), inbox (`#inbox/off`: inbox-triage leaves its lines waiting; also on Intake), dispatch (`#dispatch/off`: dispatch starts none of its rows, the old `DISPATCH_OFF_PROJECTS`) and share (`#dispatch/share/<percent>`: the most of the starts it gets, the old `DISPATCH_PROJECT_SHARE`). The project's priority is a column too: normal, or focus for 2, 8 or 24 hours (`projects::FOCUS_HOURS`), and the page writes it through the existing `POST /api/projects/prio` (`notes projects --prio NAME --set focus|normal [--hours H]`, audited as `project.prio-set`), so the Projects tab and the hub's `P` key are two more doors to the one writer. agent-web sets the other four through `POST /api/settings/project` (`hub_core::projects::set_switch`, audited as `settings.project-set`); the hub shows the ones set, and keeps its `I` intake key on the Projects tab. `notes projects --switches` lists every set switch, the one read dispatch and inbox-triage take. A two-state switch (dispatch, intake, inbox) is one button that reads the state in force, amber when it is off its default, and a click sets the other (`ui.md` rule 7); share and focus stay picks.

### Switches and Watches

The Settings tab's Switches and Watches inner tabs (`static/settings-live.js`) are the live state that has a writer of its own. The registry page is event-driven; these are read by `hub_core::settings_live` (one error per section, so an unread store is never drawn as an empty one) and cached for 15 seconds in agent-web, read every 15 seconds only while one of the two shows, and each write goes through the existing CLI, never a second copy of its rule:

| Switch | Reads | Writes (agent-web only) |
| --- | --- | --- |
| Stages | the stage registry and the hold files (`hub_core::stage_switch`), one row per registry stage | the stage's own hold: `agent-hold set <hold>` for the hours and reason of the Hold form under Holds, and `agent-hold release <hold>`; a stage held by a claim has no button |
| Holds | the hold files (`agent-hold`) | `agent-hold set dispatch --by human --kind resource --until @<epoch>` for 1, 4, 12 or 24 hours; Release is `agent-hold release`. Any resource name can be held from the page (the Resource box, `dispatch` when empty), and a claim (one session's) is released only by its holder, so the page lists it with no button |
| Fleet pause | `$STATE_DIR/PAUSED` | `agentctl pause -- <reason>`, `agentctl resume` |
| Machine mode | `machine-mode --json` | `machine-mode <mode>`, `machine-mode auto` or `machine-mode undo`, never a hold |
| Watches | `~/.agent/watches/*.yaml[.paused]` and the sentinel state | `watch-companion-loop pause NAME` and `resume NAME` (a watch already in the asked state is refused); `quarantine NAME --owner human --until @<epoch> --why <text>` for 4, 24, 72 or 168 hours (`QUARANTINE_HOURS`) on a tripped or erroring watch only, with a reason the form requires, and `unquarantine NAME` to end one early. The quarantine in force is read from `<state>/<name>.quarantine` (`UNTIL OWNER AT WHY`), live only while UNTIL is ahead |

Pause, Release, a stage's Hold and Release, and a watch's Pause ask twice (`Sure?`, then `Yes`); a hold, Resume, a mode, a watch's Resume, Quarantine (its form is the confirmation) and End quarantine go at once. A mode, hold or Resume click that went through shows a toast for 10 seconds (`SETTINGS_TOAST_MS`) with what it was and what it is, and an Undo that posts the opposite: `{"mode":"undo","at":<undo_at>}` (which `machine-mode undo` refuses once the mode has moved since), a Release of the held resource, or a Pause with the reason Resume ended. The machine mode row links Infra and CI. Each write is audited (`hold.set`, `hold.released`, `fleet.paused`, `fleet.resumed`, `machine.mode`, `watch.paused`, `watch.resumed`, `watch.quarantined`, `watch.unquarantined`) at `/api/settings/{pause,resume,mode,watch,quarantine,unquarantine}`, the two hold ones at `POST /api/action/{hold-set,hold-release}` (the action table, so Home's and Alerts' hold controls are the same rows). The CLI keeps its own rules (it probes the watch and refuses one that reads OK, and caps the span at `SENTINEL_QUARANTINE_MAX`), and its words reach the page on a refusal. The TUI shows the same read below the registry and writes nothing. Only the machine holding the fleet lease runs Sentinel, so a watch paused on another host changes nothing there.

### Stage switches

Each stage of the work flow's registry (`~/.config/agentctl/stages.json`, its fixture `tests/fixtures/stages/stages.json`) names one agent-hold resource, its `hold`, and that hold is the stage's only switch: `agent-hold set <res> "<why>"` stops the stage, `agent-hold release <res>` restarts it, and Switches' Stages rows above set either. The flow strip (`hub_core::flow`, the hub's Queue line and agent-web's) reads the same list: a chip per state in registry order, each stage's chip just before the state it moves work to, marked stopped with its hold while one stands, and every stage stopped, with the reason under the line, while the holds cannot be read. Shell readers ask through `.local/lib/stage-hold.sh` (`stage_held <stage>`), and the notes gate through `config::intake_held`. A registry that cannot be read, or a stage it names no hold for, reads as held. `fleet-dispatch stopped` adds one line per held stage, each with how it clears (with `--json`, objects carrying `stage`).

| Stage | Hold | What stops while it is held | What still passes |
| --- | --- | --- | --- |
| intake | `intake` | every new agent row on every board (`notes` gate, "intake is closed for every board") | the person's own words (`--want`), a story row of an item already started, a plan phase |
| promote | `promote` | every automatic board -> queue move: the run's fill, adopt and judge, a hand `fleet-dispatch fill`, pull-after, the trainee floor, skip_exits; each skipped row is one `promote held` ledger event | the human's own Start or promote (`fleet-dispatch start`/`promote` under the human's caller, `caller_start`), logged as passing |
| dispatch | `dispatch` | starts only: run, kick, unpark and `start_jobs` start nothing; the pass still tops the queue up to the low water (`held_fill`) unless promote is held too | a hand `fleet-dispatch start`, which reads no dispatch hold |
| land | `land` | `agent-land` merges nothing (a granted item still lands), and settle closes no row and hands none back (the registry folds settle into land); a later pass picks them up | nothing |

The intake hold replaced the `intake.open` setting (P3 of plan lib-caller-sh-69-caller-hand-breezy-prism, ar-7247), and a machine-level switch (`runner.<n>.ENABLED`, `agentctl pause`, the machine mode) is not a stage switch: the registry's `not_stages` names them.

### Stage switches

Each stage of the work flow's registry (`~/.config/agentctl/stages.json`, its fixture `tests/fixtures/stages/stages.json`) names one agent-hold resource, its `hold`, and that hold is the stage's only switch: `agent-hold set <res> "<why>"` stops the stage, `agent-hold release <res>` restarts it, and the Holds row above sets either. Shell readers ask through `.local/lib/stage-hold.sh` (`stage_held <stage>`), and the notes gate through `config::intake_held`. A registry that cannot be read, or a stage it names no hold for, reads as held. `fleet-dispatch stopped` adds one line per held stage, each with how it clears (with `--json`, objects carrying `stage`).

| Stage | Hold | What stops while it is held | What still passes |
| --- | --- | --- | --- |
| intake | `intake` | every new agent row on every board (`notes` gate, "intake is closed for every board") | the person's own words (`--want`), a story row of an item already started, a plan phase |
| promote | `promote` | every automatic board -> queue move: the run's fill, adopt and judge, a hand `fleet-dispatch fill`, pull-after, the trainee floor, skip_exits; each skipped row is one `promote held` ledger event | the human's own Start or promote (`fleet-dispatch start`/`promote` under the human's caller, `caller_start`), logged as passing |
| dispatch | `dispatch` | starts only: run, kick, unpark and `start_jobs` start nothing; the pass still tops the queue up to the low water (`held_fill`) unless promote is held too | a hand `fleet-dispatch start`, which reads no dispatch hold |
| land | `land` | `agent-land` merges nothing (a granted item still lands), and settle closes no row and hands none back (the registry folds settle into land); a later pass picks them up | nothing |

The intake hold replaced the `intake.open` setting (P3 of plan lib-caller-sh-69-caller-hand-breezy-prism, ar-7247), and a machine-level switch (`runner.<n>.ENABLED`, `agentctl pause`, the machine mode) is not a stage switch: the registry's `not_stages` names them.

A burn passing the allowed rate is red (dispatch holds there), over sustainable within it amber, and while claude-acct's allowed figure still belongs to the allowance before the last change (more than a point off the percent in force) both surfaces say so (`lagging`).

## Apps

The Apps inner tab of the Settings tab (agent-web) lists the feature flags of the apps we run, which are not registry keys: their one home is `apps/<app>/flags.properties` in home-config on Forgejo master (home-config `docs/app-lifecycle.md`, Feature flags), and a flag is on or off only as the cluster holds it. `app-flags` is the one reader and writer (`hub_core::app_flags` words it for the page):

- `app-flags [--json]` reads master through the Forgejo API (no checkout): each flag's value, the comment above it (what it gates), the commit that last changed the file, and the rollout. The rollout compares master's values with the newest `<app>-flags-<hash>` ConfigMap on `home-k3s`: `applied` when they match, `pending` when Flux has not applied the commit yet, `unread` when the cluster did not answer or holds no such ConfigMap for the app (shown as "not read", never as applied).
- `app-flags set APP NAME true|false` commits that one line to master (`flags(APP): NAME old -> new (by hand|agent-web)`); Flux applies it and the hash on the ConfigMap rolls the app, as for a merge. Undo a flip with a revert commit or the opposite flip. Only a true/false flag is flipped; any other value is a PR. A flag listed under `confirm` in the config (the auth and compliance flags) needs `--confirm`, which the page asks for in a dialog (the dialog is the UI's guard: the CLI checks only that `--confirm` was passed, and agent-web's routes are the audited, signed-in ones).
- The token is `forgejo-token`'s (env, a worker's file, rbw `forgejo_repo_admin`) and goes only to the host in the config; a host with none shows the page's error instead of the group.
- The config (`host`, `repo`, `ref`, `kube_context`, `confirm`, `links`) is `~/.config/app-flags/app-flags.json`, from the private overlay (`~/.dotfiles-private/.config/app-flags/`), because it names hosts and repos; with none, `app-flags` exits 1 saying where it looked.
- agent-web posts `/api/settings/apps/set {app, name, value, confirm}`, audited as `settings.flag_flipped`; `hub_core::app_flags` checks the app and flag are on master, the value is true or false and a guarded flag is confirmed before the argv is built.
- PMP's own in-app flags (platform `feature-flags.service.ts`) are a runtime override in its audited admin screen behind an admin sign-in. The page links to it (`links` in the config) and does not toggle them: the route takes a signed-in admin, there is no service credential, and a flag there is a database row where ours is a commit.

## Troubleshooting

| Symptom | Cause | Fix |
| --- | --- | --- |
| claude-acct exits 1 with "a pace.BURN_OVER_PCT row in ~/.agent/settings/overrides is not key\|value\|from\|until\|by" | a hand edit left a malformed row; it stops readers the way a bad conf line does | `settings end pace.BURN_OVER_PCT` drops it |
| `settings set` says "KEY is who: human, and this is an agent session" | an agent session (one of `SETTINGS_AGENT_ENV` set) tried to move a human key | ask the human with `agent-ask post`; they set it on the Settings page. A key agents keep needing may become `who: any` by a PR to its row and its rule |
| `settings set` or `settings get` says "KEY is locked" | the key is a safety switch or a PR-tuned bar | change it by a PR to the `file` its row names; no override reads |
| `settings_coverage.bats` or `settings_registry.bats` names a surface with "no registry row and no pending entry" | a new hook, stop script, conf line or KPI bar | add its registry row (and the fixture copy); a pending entry only while its plan phase is open |
| The same tests say "pending X ... delete it" | a row now covers the surface, or the surface is gone | delete the entry from `pending` in both copies |
| model-lane exits 1 with "cannot read the model.* settings" | `settings overrides model` failed: a malformed `model.*` override row (its message names it), an unreadable registry, or no `settings` on PATH | `settings end <KEY>` drops a bad row; on a host with no dotfiles, `MODEL_LANE_SETTINGS` names the binary |
| A hook is off or in report and nobody set it | an old override, or a window still open | `settings` lists `hook.*.MODE` overrides; `settings end hook.<name>.MODE`; `jq -c . ~/.agent/settings/hook-report.jsonl` shows what a report mode let through |
| A guard still denies after `settings set hook.<name>.MODE off` | the key is `locked` (a safety guard), the name is not the hook's (a stop script's name less `NN-`), or the override is not in force yet | `settings get hook.<name>.MODE`; locked rows change by PR only |
| `settings set` says "it overlaps the ... window" | windows of one key never overlap | `settings end <KEY> @<from>` for the old one, then set the new one |
| `settings set` says "'KEY' is not a setting in ..." | a typo, or a key with no row (the names carry their group: `pace.WAKE_BUDGET`) | `settings` lists every key; a new one is a registry row by PR |
| A reader exits 1 with "cannot read the settings registry ..." | the registry is missing or unreadable (the private repo is not stowed on this host) | stow `~/.dotfiles-private`, or point `SETTINGS_REGISTRY` at a copy |
| The hub's spare or allowed figure lags a set or an end | those two come from the claude-acct textfile, written every 15 minutes; dispatch and room read the value in force on each call | wait for the timer (claude-acct-usage); `settings` and `claude-acct status` show the new value at once |
| The Settings tab or the Allowance section says "settings: ..." or shows no schedule | `settings --json` failed (a malformed override row, or the conf missing); the error is the CLI's own | run `settings` by hand and fix what it names |
| The Apps section says "app-flags: no config at ..." | the private overlay is not stowed on this host | stow `~/.dotfiles-private`, or point `APP_FLAGS_CONF` at a copy |
| `settings stale` exits 1, or the `settings-stale` watch is red | a standing override has stood past `stale_days` | `settings promote KEY` for a value worth keeping, `settings end KEY` for one that is not; `settings stale` names each |
| claude-acct exits 1 naming "a source.NAME.OPT row in ~/.agent/settings/overrides" | a malformed override of a capacity source | `settings end source.NAME.OPT` |
| `settings promote` says the default "is a token on a line of" the sources file | promote writes only a `NAME=value` line | change the token in `.config/claude-acct/sources` by PR, then `settings end KEY` |
| `settings promote` says "... is not ... byte for byte, so a promote would carry their drift" | the public fixture and the private registry differ, which `settings_registry.bats` fails on in the private CI | land the PR that brings them in step, then promote again |
| `settings promote` says "cannot promote KEY in ...: no line of it matches" or "has N ... values, not one" | the JSON file has no one line that holds the value, so a one-line edit cannot change it (a rewrite would reformat every line) | change it by PR, keeping one entry a line, then `settings end KEY` |
| `settings promote` says "the value ... has a quote" | the value holds a quote, a dollar sign, a backtick or a backslash, which a sourced conf would read differently | set a value without them, or change the conf by hand |
| `settings promote` says "... is not in a git checkout, so there is no PR to cut" | the file the readers read is a copy (a `SETTINGS_REGISTRY` or conf env var pointing outside a checkout) | change the default there by hand, then `settings end KEY` |
| `settings promote` stops at "cannot open the PR" | the branch is pushed but `gh` or the Forgejo API refused the PR; any PR it already opened is named | open the PR from the worktree it names (`gh pr create`, or the forgejo-ops Pull requests recipe); the reason the forge gave is in the brackets |
| `settings promote` stops with "(already open: URL)" | the first repo's PR opened, the next one failed and its branch and worktree were removed | fix the cause, then either open the second PR by hand or close the first, remove its worktree and branch (`git worktree remove`, `git branch -D settings-promote-<slug>`), and run promote again |
| fleet-dispatch exits 78 naming "a dispatch.NAME row in ~/.agent/settings/overrides" | a malformed override row of the dispatch group; dispatch refuses to run on a conf it cannot read whole | `settings end dispatch.NAME` |
| agent-queue says "admission could not read its cap, so this add goes in unchecked" | `settings get queue.cap` failed (a malformed row, or no registry on this host); admission never blocks work on its own fault | run `settings get queue.cap` and fix what it names |
| `notes` refuses an agent add with "`settings get intake.daily_cap` failed" | the same, read by the notes gate | run `settings get intake.daily_cap` and fix what it names |
| `notes` refuses an agent add with "cannot run `agent-hold check intake`", "`agent-hold check intake` failed" or "the stage registry ... is unreadable" | `agent-hold` is not on PATH, or the stage registry (`~/.config/agentctl/stages.json`, the private overlay) is missing or names no hold for `intake` | put `~/.local/bin` on PATH; `jq '.stages[] | select(.id == "intake")' ~/.config/agentctl/stages.json` |
| every agent add says "intake is closed for every board" | the `intake` hold is set (`agent-hold list`) | `agent-hold release intake`, or Release on Settings, Switches |
| `settings promote` says "an earlier promote of KEY is open" | its worktree is still under `~/.worktrees` | merge or close that PR, then `wt reap`; or `settings end KEY` if the value is no longer wanted |
| `agentctl disable X` says "runner.X.ENABLED is not a setting" | a runner conf with no ENABLED row | add `runner.X.ENABLED` to the private registry (and the fixture copy) |
| `agentctl enable X` says a window holds it | a timed `runner.X.ENABLED` window is in force | `settings end runner.X.ENABLED @<from>` |
| The Switches or Watches group says "not read: the holds" (or the pause flag, machine mode or watches) | that store failed to read (permissions, a missing `machine-mode`, a malformed `--json`); the other groups still draw | run the tool it names by hand: `agent-hold list`, `machine-mode --json`, `agentctl status`, `watch-companion-loop status` |
| A hold from the page is refused with "--until is at most 24h ahead" | `agent-hold` ends a human hold on its own within 24h; the page offers 1, 4, 12 and 24 hours only | pick a listed span |
| A set on one host does not show on another | the store has not synced since | `store-sync` on both; the merge keeps both hosts' rows |
| `ci-node off X` says "ci.X.ENABLED is not a setting" | the node has no registry row | add `ci.X.ENABLED` to the private registry and the fixture copy |
| `ci-node apply` says "skipped, this account cannot patch nodes" | this host's login is read-only or kubectl is missing, by design | run it on the workstation; the timer there applies every 5 minutes |
| `ci-node apply` (or `ci-node-apply.service`) fails with "cannot ask home-k3s whether this login may patch nodes" | the API is unreachable or the login expired (the message carries kubectl's own words; a stderr warning next to a yes is ignored) | `kubectl --context home-k3s auth can-i patch nodes` on the workstation, then renew the login or wait for the API |
| A node stays tainted `ci-off` after the setting is yes | no host that can patch nodes has run `apply` yet, or the store has not synced | `ci-node apply` on the workstation, or `store-sync` then wait for the timer |
| `ci-node on X` says a window holds it | a timed `ci.X.ENABLED` window is in force | `settings end ci.X.ENABLED @<from>` |
| Apps shows "no token: ..." | `forgejo-token` found no env, token file or rbw entry on the host agent-web runs on | give that host a Forgejo token (`~/.config/forgejo/token`, or rbw `forgejo_repo_admin`) |
| A flipped flag stays "committed, not yet in the cluster" | Flux has not applied master yet, or the apply failed | `flux get kustomizations -A` on home-k3s; the page re-reads on a flip, on a reload and every 5 minutes |
| `app-flags set` says "Forgejo refused ... sha" | the file changed between the read and the commit | run it again; it reads the file's sha each time |

# Settings

A setting is one tunable number, switch or list the fleet reads at run time, such as claude-acct's pace slack or the load a machine may carry. Each one is a row in the registry, `~/.config/agentctl/settings.json` (private repo). `settings` (`.local/src/fleet/src/settings_cli/`) lays a standing override or a time-bounded window over any key without a PR. `agent_core::settings` reads the value in force for every caller, in this order:

1. a window for the key that is in force now;
2. else the key's standing override;
3. else the default: the key's line in the conf the registry names, or the row's own `default`.

No timer resets a key: a window ends the next time anything reads it past its end.

## Use

The full usage is `.local/src/fleet/src/settings_cli/usage.txt`. The common calls:

```bash
settings [--group pace] [--json]                          # every key: value in force, source, default, range (--json adds schedule and why)
kblab setting show pace.WAKE_SETTLE_MIN                   # the value in force; exit 1 when it cannot be read
kblab setting set pace.PACE_SLACK_PCT 20 --for 4h         # a window from now (<n>m, <n>h, <n>d; or --from/--until T)
kblab setting set pace.PACE_SLACK_PCT 15                  # a standing override, in place of the last one
kblab setting end pace.PACE_SLACK_PCT [@<from>]           # end the standing override, or the window starting then
settings history [KEY]                                    # every set and end, with who made it
settings stale                                            # stale standing overrides and overrides of dropped keys; exit 1 when one exists
settings why dispatch.MAX_LOAD                            # the comment block above the default's conf line
settings promote KEY [--dry-run]                          # make the standing override the default, by PR
```

A `raise_needs_end` key takes a value above its default only with `--for` or `--until`. Times are what the fleet's one time reader takes (`epoch_of`, `.local/src/fleet-base/src/clock.rs`). A window lasts at most the registry's `window_max_days` (7), and two windows of one key may not overlap. Ending a window in force ends it now; ending one that has not started removes it.

## The registry

Each row of `settings.json` names a key and how to check a value for it:

| Field | Meaning |
| --- | --- |
| `key` | `<group>.<NAME>`; the group is what `--group` and the hub sort by |
| `type` | `int`, `float`, `bool`, `enum` (one of `values`), `list` (comma-separated), `model` (a full Claude model id) or `locked` |
| `min`, `max` | the bounds a set must sit inside; a read checks only the type |
| `raise_needs_end` | a standing set above the default is refused (`pace.PACE_SLACK_PCT`) |
| `conf` or `default` | exactly one: `conf` names an entry of `confs`, whose file holds the default as a `NAME=value` line (`dir` plus `file` is one file per id, `env` moves it for a test, `prefix` goes before the name, so `dispatch.MAX_LOAD` reads `DISPATCH_MAX_LOAD=`); `default` is the value itself |
| `label`, `description`, `detail`, `scope`, `reader` | the hub's name, one-line help (at most 80 characters) and longer text; `fleet` or `host`; the tool that reads it |
| `who`, `rule` | `human` or `any` (see "Who may set a key"); the `rules.jsonl` row that says why |
| `reason`, `file` | a `locked` row only, which has no `conf`, `default`, `who` or bounds |

A new setting is a registry row by PR to the private repo, plus its conf line where it has one. The public CI reads a byte-identical copy, `tests/fixtures/settings/settings.json`, so a registry change is two PRs, the public fixture's first, since the private CI compares against public main (through Forgejo's pull mirror; dotfiles-land covers a lagging one). With two pairs in flight, the second private PR merges the first's branch. `tests/unit/settings_registry.bats` checks each row and default, and (with `SETTINGS_PRIVATE_REPO`) that the two copies match.

## Who may set a key

An agent session may not set or end a `who: human` key: the human sets it on agent-web's Settings page, and an agent asks with `kblab ask add`. A `who: human` key bounds the fleet itself (pace, the load cap, runner budgets, the judge's bars); the rest are `who: any`. The registry's `who` field is the list, and the `rules.jsonl` rows `settings-who-human` and `settings-who-any` carry the rule.

An ask names the set per option, `kblab ask add --options 'on=...|off=...' --set 'KEY=VALUE|'`, and the human's answer applies the picked option (`setting` in `.local/src/fleet/src/ask/answer.rs`), its `by` reading `agent-web (ask <id>)`; a refused set leaves the ask pending. Post refuses a `--check` on a `who: human` key with no `--set` for it. Only the human's own answer on a pending ask applies a set: the judge, an agent, a standing order, a relayed answer or a pick in chat applies nothing, so the session gives the human the `kblab setting set` command.

`set`, `end` and `promote` (`Settings::refusal` in `.local/src/agent-core/src/settings/ops.rs`) treat any caller with one of its `AGENT_ENV` variables set as an agent session, `kblab` calls included, and log the refusal as op `refused`; `agent_core::caller::who` reads the same list for agent-queue writes. agent-web's audited path drops those variables. A shell that inherited one (a tmux server an agent started) is refused too. Any caller may end a malformed row of a `who: human` key, but not a well-formed window beside it.

Over ssh the caller's process tree and variables stay behind, so `fleet-host-run` sends `AGENT_SSH_CALLER` with every command an agent runs: its queue item, else its session id, Codex thread or CLI name (`caller::over_ssh`). `settings` on the peer refuses by it and names it. The gate cannot see an agent that reaches a peer by bare `ssh`, or one that unsets the variable there: it reads as a person logged in. The gate stops an accident, not a hostile session, so an agent runs a peer's command through `fleet-host-run`.

A locked key is refused to everyone, agent-web included: `kblab setting show` prints nothing for it, an override row of it is ignored, and changing one is a PR to its `file`, under its rule.

## Coverage

A switch needs no registry row: a runner's budget and tunables are lines of its conf, the KPI bars and the buzz budget lines of `kpi-thresholds`, hooks and source caps their own files, each changed by a PR (ar-11759); a runner's on/off is the implicit switch in Runners below. `tests/unit/settings_registry.bats` fails on a `runner.`, `notify.` or `kpi.` row. The `pending` list is empty and goes with the rest of the override layer (ar-11762).

## Hard-coded policy lint

`tests/lint-policy-defaults.py` holds these rules (its docstring is the full spec) and `tests/lint.sh` runs it on every PR. A policy-shaped default in code is a registry row of its tool or carries `# mechanism: <reason>`; a limit-named one (MAX, CAP, LIMIT, QUOTA, RESERVE, SLOTS) carries `# limit(<class>): <reason>` instead, since work waits only for load or cost; a start-path time limit carries `# measured: <where> p99 <N>s` and is at least twice that p99; and a setting nothing in the tree sets (any env read in Rust; a limit, time or count switch in shell and Python) is a constant, names its outside setter with `# set-by:`, or, in Rust, is named in a tracked doc (`.md` or `usage.txt`) that tells the human to set it. What predates the lint only shrinks (counted against the PR's base; `tests/start-path-limits.baseline`).

## Hooks

Hooks, guards and stop scripts have no rows: each always runs, and a change is a PR to its file. `settings stale` lists an old `hook.*.MODE` override, or any override with no row.

## Readers

One reader, `agent_core::settings`: the fleet tools, both hubs and `notes inbox-triage` read it in process, and shell calls the `agent-core settings` verbs (`.local/src/fleet/src/core_cli/settings.rs`), so shell and Rust cannot read a key two ways. Nothing is cached, and without `agent-core` on PATH the call exits 127. The conf paths a script sets (`_SETTINGS_ENVS` of `agent-core settings shell`) are exported so the verb sees them.

## Runners

A runner's budget (`BUDGET_CALL_USD`, and a `BUDGET_DAY_USD` or `MAX_CALLS_HOUR` it sets) and its tunables are lines of its conf, `~/.config/agentctl/agents/<id>.conf` (private), changed by PR; a PR that adds or removes a budget line or an ask-judge `PROMOTE_BAR_` line merges only on the human's yes (`.config/agent-ask/protected-files.md`, Protected lines; ask 4VH0OR). `agentctl-run` (`.local/src/fleet/src/budget.rs`) and `agent-core conf get <id> <NAME>` (`agent_core::conf::runner_value`) read them; for a tunable read by `conf get`, a missing or empty line is an error naming the file. Caps a conf leaves out are `DEFAULT_DAY_USD` and `DEFAULT_CALLS_HOUR` in `budget.rs`; `agentctl budget <name> raise` lifts them for a day. Tests write these lines with `agent_conf_set` in `tests/helpers/sandbox.bash`, never an exported variable.

`runner.<id>.ENABLED` (yes or no, `who: any`) is a runner's one setting, an implicit row every runner with a conf has, defaulting to the conf's `ENABLED` line, else yes. `kblab runner enable|disable <id>` sets the override and reloads; `kblab runners list` shows what is off. The registry still holds budget and tunable rows for some runners, which `budget.rs` and `conf get` never read; but the unit exports any live override of a runner key, so a reader that takes its environment first sees one (`STEP_TIMEOUT`, `.local/src/fleet/src/steps.rs:245`).

- `agentctl load_agent` (every verb) lays the override over the conf's `ENABLED`, so the timer follows, and `agentctl enabled <id>` is the unit's start check, so a hand start of an off runner refuses too.
- `agentctl-run` refuses a call of an off runner, a hand call too, exit 75 ("call not made"). A call runner (`KIND=call`) has no timer, so this is its only switch (`kblab runner disable ask-judge` stops the judge).
- The unit (`agentctl@.service`) runs `eval "$(settings env runner.<id>)"` before `exec ${COMMAND}`, exiting 1 on a malformed row. It unsets another group's key whose default is a line of that runner's conf (`dispatch.MAX_LOAD`), which the unit's EnvironmentFile set, so its reader takes the live setting.

A window on `ENABLED` refuses starts from its first moment, and `agentctl reload` removes the timer; nothing runs at its end, so the timer returns when `dotfiles-autopull`'s `reload --if-stale` sees it lag. No hold stops the inbox runners as a whole: each runner's `ENABLED` does, and a board's `#intake/paused` closes that board.

## Capacity sources

A non-Claude source's caps and `alert=off` have no rows: they are tokens on its line of `.config/claude-acct/sources`, changed by PR.

## Dispatch, queue and intake

Only `dispatch.MAX_LOAD` and `dispatch.YOUNG_SESSION_MIB` have rows, defaulting to their `DISPATCH_` lines in `~/.config/agentctl/agents/fleet-dispatch.conf`; `dispatch_conf_pairs` (fleet's `dispatch_conf.rs`) puts each live override ahead of the conf lines, and a `DISPATCH_*` variable beats both. Every other `DISPATCH_` line is a conf line with no row. Dispatch's fixed values are `.local/src/fleet/src/dispatch_constants.rs` (shell: `fleet-dispatch store constants`); the class mix is `.config/fleet-dispatch/classes.json`.

Session timers and retention bounds are not settings: each lives with its one reader (fleet `src/sessions/defaults.conf`, `src/shepherd/defaults.conf`, `src/defaults.rs`, `src/presence.rs`, `src/queue/handoffprune.rs`; the gh reserve in `.local/lib/gh-budget.sh`), and its env variable wins for a test or a hand run.

## Models

No model choice is a setting. model-lane reads its mode, trial shares and promote bars from `~/.claude/skills/model-lane/lanes.yaml` (private), changed by PR.

## KPI bars, sessions and landing

The KPI bars are not settings: `kpi-thresholds` (`confs.kpi`) is their one home, a bar moves by a PR to it with its reason above the line, and ratchet bars only move down. `agent-notify`'s daily buzz budget is its `buzzes_per_day_max` line. A bar that is no operator's choice is `fixed_max` in `.local/src/fleet/src/bench/kpi.rs`. The checks wait cap (`CHECKS_WAIT_TIMEOUT`, `.local/src/fleet/src/land/run/mod.rs`) has no row, since a red is never passed by raising a timeout (`ci.md`).

## Why a default is what it is

A conf line's default carries its reason in the comment block above it, written by the PR that changes it. `settings why KEY` prints the contiguous `#` lines right above, so a section header keeps a blank line under it or it reads as its first key's reason. `settings --json` carries it as each row's `why`.

## Where the overrides live

`~/.agent/settings/overrides` holds one `key|value|from|until|by` row each (epoch seconds; an empty `until` is a standing override). `by` is `agent-web` from the hub's audited route, else `hand`. Only `agent_core::settings::write` writes it, under a lock, whole; each set and end also appends to `history.jsonl` beside it.

The file syncs across hosts with the store (`store-sync`), row by row: a set on each host keeps both, a row one host ended stays ended, and a row both changed keeps the one that moved from the last common copy.

## A standing override is not a default

A standing override left alone becomes a second default no PR reviewed. `STALE_DAYS` (14, `.local/src/fleet/src/core_cli/settings.rs`) is how long one may stand; past it, `settings stale` names it and exits 1, the Settings tab marks it, and the `settings-stale` Sentinel watch trips. A window is never stale. An override of a key the registry dropped is read by nothing, so `settings stale` lists it too, and `kblab setting end` takes such a key while the file holds a row of it.

There are two ways out: `kblab setting end KEY` drops the override, and `settings promote KEY` makes it the default by PR, in each repo that holds the default (a worktree `~/.worktrees/<repo>-promote-<key>` per repo; `gh` here, the Forgejo API for the private one). A conf line keeps its quotes; a registry row's `default` changes in the registry and its fixture, the fixture's PR first; a runner's `ENABLED` with no conf line gets one. The last PR's body ends with `After deploy: settings end KEY`, so `agent-land` drops the override on merge. Promote takes only a standing override that differs from the default.

## Where to see and set it

agent-web's Settings tab is the human's editor; its layout and API are in `.local/src/agent-web/docs/internals.md` (Pieces, Settings) and `hub_core::settings_page` (`SECTIONS` maps each group prefix to its section). Each key is one setting row (`static/setrow.js`), which Flow's dispatch panel draws too: a typed editor runs the action table's `setting-set` and `setting-end` rows, audited, so the row's `by` is `agent-web`. `hub_core::settings` checks key, type, bounds and times before building the `settings` argv, and a refusal shows the CLI's words. The hub TUI is read-only, and promote is CLI only.

A project's own switches (`#intake/paused`, `#inbox/off`, `#dispatch/off`, its focus) are tags on its page (`#intake/paused` takes no new want, while work under way still passes by the admission row `notes-continue`), written through the action table's `project-switch` and `project-focus` rows; `notes projects --switches` lists every set one.

### Switches and the watches' controls

The Switches inner tab (`static/settings-live.js`, read by `hub_core::settings_live`) shows the holds (`agent-hold`), the machine mode (`machine-mode`) and, on Alerts' Watches (`static/alerts.js`), each watch's pause and quarantine (`kblab watch hold|resume|quarantine|unquarantine`, spans `QUARANTINE_HOURS`). Each is live state with a writer of its own, and each write goes through that writer's CLI, audited through the action table or `/api/alerts`. A stage's hold sits on Flow, never under Holds. Only the machine holding the fleet lease runs Sentinel, so a watch paused on another host changes nothing there.

### Stage switches

Each stage of the work flow (the factory definition's `pipeline`, fixture `tests/fixtures/factory/factory/factory.json`) but intake names one agent-hold resource, its `hold`, which is the stage's only switch: `agent-hold set <res> "<why>"` stops it and `agent-hold release <res>` restarts it. Flow's connector in agent-web (`static/flow.js` `railSwitch`) and `H` on the hub's Flow set a 4-hour hold (`RAIL_HOLD`) or one until released (`RAIL_UNTIL`). A hold the human set (`by: human`) is released only with `--by human`, which a session passes only with `--quote` naming the human's words; one held until released pages after `HUMAN_RELEASED_AGE_DAYS`. Rust reads stages with `agent_core::stages::read`, switches with `stage_hold.rs`; a definition that does not load, or a stage with no hold, reads as held.

| Stage | Hold | What stops while it is held | What still passes |
| --- | --- | --- | --- |
| intake | none | No switch on Flow. A board's valve is its own `#intake/paused` (notes `gate.rs` `pause_refusal`), before the kind check and evidence gate (`gate.rs` `kind_refusal`, `refusal`; private `QUEUE.md`, intake gate) | on a paused board: the person's own words (a `--want`, or the `#want/` a session's outbox line carries, `gate.rs` `carried_want`), a fault happening now, work already on the board |
| promote | `promote` | every automatic board -> queue move, each logged `promote held` | the human's own Start or promote (`promote.rs` `by_the_human`) |
| dispatch | `dispatch` | starts only; the pass still promotes | a hand `fleet-dispatch start` |
| land | `land` | `agent-land` merges nothing (a granted item still lands), and settle closes no row | nothing |

The `runners` hold, `runner.<n>.ENABLED` and the machine mode are not stage switches: the registry's `not_arrows` names them.

## Apps

The feature flags of the apps we run are not registry keys: their one home is `apps/<app>/flags.properties` in home-config on Forgejo master (home-config `docs/app-lifecycle.md`, Feature flags), and agent-web shows them on Releases' Flags inner tab (`dashboards.md`). `app-flags` is the one reader and writer, and its header is the usage: `app-flags set APP NAME true|false` commits one line to master and Flux rolls the app, only a true/false flag is flipped, and a flag under `confirm` (auth, compliance) needs `--confirm`. Its config, `~/.config/app-flags/app-flags.json`, comes from the private overlay. PMP's in-app flags live in its own admin screen, which the page links to.

## Troubleshooting

| Symptom | Cause | Fix |
| --- | --- | --- |
| A reader exits 1 naming a row "in ~/.agent/settings/overrides is not key\|value\|from\|until\|by" | a hand edit left a malformed row, which stops its readers (fleet-dispatch exits 78) | `kblab setting end KEY` |
| `kblab setting set` says "KEY is who: human, and this is an agent session" | an agent session tried a human key | `kblab ask add`; a key agents keep needing may become `who: any` by PR |
| `kblab setting set` says "KEY above its default of N needs an end" | the row has `raise_needs_end` | add `--for` or `--until`; a lasting change is a PR to the default |
| A reader exits 1 with "cannot read the settings registry ..." | the private repo is not stowed on this host | stow `~/.dotfiles-private`, or point `SETTINGS_REGISTRY` at a copy |
| `settings stale` exits 1, or `settings-stale` is red | an override past `stale_days`, or of a dropped key | `settings promote KEY` to keep it, `kblab setting end KEY` to drop it |
| `settings promote` refuses a sources token, a JSON file with no one matching line, a value with a quote, `$`, backtick or backslash, or a file outside a checkout | promote makes only a one-line edit in a checkout | change the default by PR or by hand, then `kblab setting end KEY` |
| A runner prints "agent-core conf: <file> sets no NAME" | its conf lacks the tunable | add the line by PR; in a test, `agent_conf_set <id> NAME value` |

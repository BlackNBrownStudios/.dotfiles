# The queue and its items

What `agent-queue` is, what an item file holds, the four states, and which project an item counts on. The code is `.local/src/fleet/src/queue/` (`front.rs` lists the verbs, `additem.rs` writes the header, `setlink.rs` lists the settable fields) and `.local/src/hub-core/src/queue.rs` (the reader the views use). Verb behaviour is in [contract.md](contract.md), the file layout in [store.md](store.md), the ledger fields in [ledger.md](ledger.md).

## What the queue is, and is not

- The one intake for agent work. Every piece of agent work that is set up to run, or running, is one item. The row is the task, the item is the run: a board row holds the task's words and its brief, and the item's body is a snapshot of that brief taken when it is added or promoted. `add` writes that body to the item's story row as the brief, and `return` only un-starts the row, so a returned item loses nothing.
- A directory of files, `~/.agent/queue/` (or `AGENT_QUEUE_DIR`), runtime state like the rest of `~/.agent/`. It is not a sheet: no markdown list in `~/.notes` holds it.
- `agent-queue` is the only writer and reader of the store. The web page, the hub TUI, the shepherd and the CLI are views; hub-core runs `agent-queue` (`list --json`, `show --json`, `stats --json`) and opens no item file itself.
- Trainee items stay row-less: a trainee works the trained item, whose row is the record.
- There is no waiting state. A live session that asks the human keeps its item where it is, and the wait is a session status. An item whose session ended on a pending ask is covered under [States](#states).

## The flow: inbox to ledger

Work arrives from the human (the CLI, the hub's Add, a `--want`), from a session's own `add --running`, from a plan chain, or from the board through `fleet-dispatch`. The item waits in `queued/` until dispatch starts it (order and holds: [order.md](order.md), [admission.md](admission.md)), works in `running/`, waits on its PR in `review/`, and ends in `done/<date>/`, where it stays as the ledger. `fleet-dispatch run` starts the queue head before any board row and promotes the rows the board offers each pass. `agent-land` closes an item with merge proof. The step flow of the whole chain is in [ledger.md](ledger.md).

## Where a task's record lives

One record per piece of work, so nothing is marked done in two places.

| Record | Holds | Written when |
| --- | --- | --- |
| Queue item `~/.agent/queue/<state>/*.md` | The task, its state, session, PR, status | always, for any work that runs |
| Agent board row, an `#owner/agent` row of `<project>/README.md` | Rows an agent filed for later | when work is filed for later, and for every item `add` writes that did not come from the board (below) |
| Human sheet row, any other row of the same sheet | An action only the human can do (`.local/src/docs/capabilities.md`; a choice is an ask, never a row) | never by the queue |
| Plan `~/.claude/plans/*.md` | The plan and its `## Phases` | by a plan-mode session; the item carries `plan:` |
| Session note `~/.agent/sessions/<project>/` | What happened, by wind-down | at the end |

An item that did not come from the board gets a story row, filed started (`[/]`, so dispatch never promotes it), under `#of/<epic>` from `--epic` or the plan's `epic:` line. Only a project whose registry entry has `lab` and `code` gets one. The item's `row:` names the row, and the item finishing closes it: on the merge with `--proof pr:<owner>/<repo>#<N> commit:<12 of the sha>`, or on an ok close with no `pr:` with `--proof item:<slug>`. A failed or cancelled item does not close it, and `return` un-starts it.

`/one-shot` writes one record per task, its item. A session `fleet-dispatch` started has it in `AGENT_QUEUE_ITEM`. A one-shot started by hand adds it with `agent-queue add --running`, which records the tmux session from `$TMUX`. Every hand-started session adds its item.

`agent-land <N>` finds the item in this order (`land/run/args.rs`, `find_item`):

1. `--item <slug>`.
2. `$AGENT_QUEUE_ITEM`.
3. `agent-queue mine`: the item whose `sessions:` holds this Claude session, else the running item recording this tmux session. Exit 1 means none, exit 2 more than one.

With no item, it dies before any `gh` or git call. `--project` and `--title` die with "is gone".

An item not named by `--item` (found from the env or `mine`) takes only a PR in its project's repo that it records, or whose body names it on an `Item: <slug>` line (gate `al-own-item`, `land/run/item.rs`). A side PR in another repo is refused before anything is touched. The item must be `running`, `review` or `queued`, or done and landed, or done and returned (which reopens it).

The merge commit is checked first by `agent-core merge-proof`: it must be an ancestor of `origin/<base>`, else landing fails with `REFUSING` before any record step. After the merge the item gets `pr: <owner>/<repo>#<N>`, this session in `sessions:`, and moves to `done/`, and its `row:` is closed.

Critical work merges only on a second agent's pass. The factory land rules (`.local/src/docs/factory.md`) plus `judge::work_level` over `.config/agent-ask/policy.md` decide it. When a PR reads as critical, `agent-land` queues a validate item through `fleet-dispatch validate` and exits 5 (`VALIDATE_WAIT`, `land/gate/validate.rs`). That item's session records its verdict and lands the PR, or sends the author item back with the findings. Test: `tests/unit/agent_land/agent_land_gates.bats`, "validate:".

## The item

`~/.agent/queue/<state>/<yyyymmdd-hhmmss>-<slug>.md`. The state is the directory, so every transition is one atomic `mv` and two writers cannot both move an item. A header of `key: value` lines comes first, then `---`, then the task as typed. Unknown keys are kept, so a new field never needs a migration.

```
slug: dodge-menu-sides
project: dodginballs
mode: oneshot
priority: high
weight: light
title: Dodge menu: sides
type: fix
area: agent-land
tags: ui
after: other-slug
from: human
agent: claude
queued: 2026-11-03T18:40:00Z
sessions: <id> <id>
---
<the full task, as typed>
```

`add` writes the keys in the order of `additem.rs` (`Item::text`). Fields the ledger also records (`pr`, `merged`, `cost_usd`, `outcome`, `salvage`, `handoff`, `lost`, `model`, `account`, `ready` and the rest) are described once, in [ledger.md](ledger.md).

| Field | Meaning | Writer |
| --- | --- | --- |
| `slug` | The name; unique among active items. The file stem is the id that stays unique forever. A board row redispatched later reuses its slug | `add` |
| `title` | What the views show. Else the task's first sentence, cleaned of `type(area):`, ids and `#tags` and capped (`hub_core::queue::Item::title`) | `add` |
| `project` | The lab project credited (see [Which project an item counts on](#which-project-an-item-counts-on)) | `add`, `agent-land`, `set` |
| `touches` | Every project whose registry `path` the PR changed | `agent-land` |
| `mode` | `oneshot`, `plan` or `job`. A job runs an agentctl runner with no session ([jobs.md](jobs.md)) | `add` |
| `run` | A `mode: job` item only: the runner and its arguments | `add --run` |
| `priority` | `urgent`, `high`, `normal` or `low` (table below) | `add`, `set` |
| `weight` | `heavy` or `light`: the run units it holds (2 or 1). Job: light. Plan mode or two or more phases: heavy. A Unity checkout: heavy. Else light. `--weight` overrides | `add` |
| `tags` | Free tags. The queue holds on `at:`, `pr:`, `ask:`, `hold:`, `rbw:`, `nightly:` and `ci:` ([order.md](order.md)) | `add`, `set` |
| `after` | Start only once every slug named is done ok. Space separated; `--after` and `set after=` take a comma or space list and refuse an unknown slug, the item's own and a cycle. An item live with an open PR still holds it until it closes ok, and a plan phase's too, except a `#why/red-main` fix, which holds only until its test passes on main. A `validate` item stacks on the PR it reviews | `add`, `set` |
| `from` | Where it came from: `human`, `session`, `shepherd`, `trainee`, `research:<facet>`, `auto:<filer>`, `item:<slug>`, `ask:<id>` or `board:<project>:<id>`. An old `canary` value is read only. `--row` is refused for `board:` and trainee items | `add` |
| `row` | The item's row: from `board:`, else the open row named by `--row` or the title's subject, else the story row `add` filed. `agent-land` closes it; settable | `add` |
| `agent` | The harness: `claude`, or an entry of `harnesses.json` ([harnesses.md](harnesses.md)) | `add`, dispatch at start |
| `type`, `area` | Parsed from a `type(area): title` task or `--title`, the board's row grammar | `add` |
| `plan`, `phases` | The plan file and this item's phase numbers | `add --plan` |
| `validate`, `review_pr` | The validate item that reviews this head, and on a validate item the PR it reviews (it owns no `pr:`) | `agent-land`, `fleet-dispatch validate` |
| `verdict`, `verdict_head`, `note` | On a validate item: `pass` or `fail`, the 7 to 40 character sha it read, and its findings | the validate session |
| `proves_at` | A red fix's UTC time when its probe can first read the fix: `agent-queue set <slug> proves_at=<time>`. Triage counts the closed item as its cause's owner until then, at most `TRIAGE_PROVES_MAX` (86400 seconds) after the close, or `TRIAGE_PROVES_DAYS` when the close stamped `proves_run`. Done ok on a red item with no `merged:` and no `proves_at` exits 6 while triage still lists its cause (gate `aq-red-close`, `queue/redclose.rs`) | the fix's session |
| `report` | The url or path of what the session made instead of a PR: `agent-queue set <slug> report=<url>` | the session |
| `ask` | The id of the ask a doc-and-ask kind handed over | the session |
| `fix_tries`, `land_tries`, `pr_owner`, `fix_human` | Parked-PR bookkeeping (below) | `fleet-dispatch` |
| `lane_run` | The model-lane run id that `agent-queue move` reports the outcome to | dispatch at start (`dispatch/lanepick.rs`) |
| `size`, `host`, `routed`, `pin`, `trainee`, `direct` | Start-time routing facts | dispatch at start |

A session that only queues an item is not one of the item's `sessions`. `priority` is decided in `additem.rs`:

| Caller | Priority |
| --- | --- |
| A bare add by hand | `high` |
| A session's add | Must pass `--priority`, else it is refused, unless it is `--running`, `--want` or `--dry-run`, or a filer's `auto:*` plan |
| A session's `--plan` | `high` at most. `urgent` only for a red, a `from: board:` item, or an approved plan's `(urgent)` phase |
| An `auto:*` filer's plan with none named | `normal` |
| A session's `--running` add with none named | `normal` |

A slug whose latest item finished ok is refused unless `add --repeat` says the new item is new work under it (a nightly pass, a red that came back). The refusal exits 4, which `fleet-dispatch` reads. A slug cut from the task's words is refused only when the first line matches too. `add --plan` skips a phase whose item finished ok, queues the rest, and exits 4 only when every phase is landed. A slug whose last item failed or was cancelled re-queues as a retry and keeps the story row by id.

`fix_tries` and `land_tries` are written when `fleet-dispatch` requeues a review item whose session is gone and whose PR checks finished or that conflicts with its base (`dispatch/parked.rs`, `own_parked_pr`). The value is `<n> <head sha>` with ` conflict` appended when the PR conflicts. The item is requeued as a oneshot, with `pr_owner` set. After `DISPATCH_FIX_TRIES` there is one ask, then `fix_human: <head> <owners>`; a push that moves the head starts the count again.

### Plans and starts

- `agent-queue plan-approved`, the approval hook, records each approval in `~/.agent/plans/approved.jsonl` and files the plan's phases as a chain (`add --plan <plan> --project <p> --from auto:plans`) only when the plan has more than one open phase. Each phase is its own item, held `after:` only on a phase its line names with `(after N[, M]; needs <result>)`. A human's own session with no item keeps the first open phase. Mark a dropped phase `- [-]`.
- `fleet-dispatch reap` (`reconcile_plans`, `dispatch/reapplans.rs`) files every pass any plan no session holds, once its transcript has been quiet for 60 minutes. A plan left unfiled shows in the `plans_unqueued` KPI, and a failed or held filing writes `plans-unfiled/<plan name>`.
- A start at add: `add` writes a start event the dispatcher serves (`events/<slug>.start`, `queue/writers.rs`) when the item is not `--running`, `AGENT_QUEUE_START` is unset or `1`, it has no plan phase, and it is plan mode, or a human is at hand and it is urgent, has `--want`, or comes from their own session. Normal and low never start at add. The dispatch hold also blocks the start. `AGENT_QUEUE_START=0` only queues. A failed start leaves the item in `queued/` for the next `run` pass.
- On an ok close of an item, `pull_after` (`queue/moveverbs.rs`) writes a `pull` event for its row id, else its slug, and `fleet-dispatch pull-after <id>` (`dispatch/restorepull.rs`) promotes each open row gated `#after/<row>` whose other gates are clear, starting urgent and high ones at once. Low and normal wait for a `run` pass. The promote hold pulls nothing, the dispatch hold lets only a review start, and `--queue-only` starts none.

## States

| State | Meaning | Moved there by |
| --- | --- | --- |
| `queued/` | Set up, waiting its turn | `agent-queue add` |
| `running/` | A session is working on it | `fleet-dispatch run` through `agent-queue move`, or `add --running`; neither starts an item whose hold is pending (`move`, [contract.md](contract.md)) |
| `review/` | On its open PR: its session ended or stopped there, and reap closes it when the PR merges. A partial landing waits here for its final one | `fleet-dispatch reap`, or the session (`agent-queue move <slug> review` after a `--pr-only` run) |
| `done/<date>/` | Finished; `status: ok`, `failed` or `cancelled` | `agent-land`, `agent-queue move <slug> done`, `drop` (it folds cancel in), or `reap` when the session is gone |

The active states are `queued`, `running` and `review` (`ACTIVE` in `store.rs`). Once a session that named a pending ask ends with the work unfinished, `fleet-dispatch` `ask_home` (`dispatch/askhome.rs`) sends the item back to its board row gated `#ask/<id>` (`agent-queue return <slug> --gate #ask/<id>`) when that row can carry the wait, keeping `pr:`, the branch and the salvage. Otherwise it keeps the item in `queued/` tagged `ask:<id>[=<options>]`. Dispatch starts nothing held on a pending ask, and the answer releases it.

## Which project an item counts on

One resolver in `agent-queue`, so the mapping has one writer. It only moves an item between projects that share a checkout (a playground's games, dotfiles' agent-runtime and notes-cockpit, the apps of a monorepo).

- At `add` (`addsteps.rs`, `project_resolve`): an alias becomes its project, and a repo key with an `owner` in the project map becomes that project (`dotfiles` -> `agent-runtime`), so no item stays on a repo with no sheet. The project must reach a checkout. Then the item's own evidence wins (`project_credit`): the sheet its row is on (`from: board:<p>:<id>`), else the project whose row code the plan's `epic: <code>-<N>` line carries, if it shares the same checkout.
- At land: `agent-land` pipes the changed files of each PR it lands before the item is done into `agent-queue attribute <slug>` (`land/run/item.rs`, `setops.rs` `credit_of`). Among the registry trackers on the item project's repo that have a `path`, a file belongs to a project when it is under its `path`, else when a directory is named after the project. The project owning the most files gets the item, and every one owning any is written to `touches:`. Files outside every path, or a tie for the most, leave `project:` as it is. A failed file read says so on the item line and never fails the landing.
- A wrong credit is fixed with `agent-queue set <slug> project=<p>`.

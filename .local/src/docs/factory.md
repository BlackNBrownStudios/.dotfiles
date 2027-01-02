# The factory definition

One definition says how work moves through the factory: the pipeline of states and arrows, the stages, the worker each runs on, the rules that route between them and the merge gates. It is `~/.config/agentctl/factory/factory.json` in the private overlay, read only by `agent_core::factory` (`.local/src/agent-core/src/factory.rs`).

The pipeline, gates and stage handoffs run from it. Views and counts read `pipeline`; agent-land runs `gates.order` and routes its ready head through the `land` stage's `to` rules. The stage runner (`dispatch/stage.rs`) files each worker stage selected by a completed stage. Review is its first caller: its existing validate item identity, independent session and commit-status proof are preserved. A review failure follows its configured route; a route back to the author's build stage resumes that item, so there is one owner of the PR. Further workers must finish before land continues. Each stage's role, harness, model and effort come from its worker ("How a worker is applied").

`max_runs` bounds stage attempts on the root item (`stage_runs_<stage>`). Repeating a live handoff repairs its metadata without consuming another run. Handoffs and reservations share a lock. At the limit, the item parks on an approval ask; only the human's unused `continue` answer authorizes one extra attempt. The count remains intact.

## Commands

| Command | What it prints |
| --- | --- |
| `kblab factory show [project] [--json]` | Every value the project runs on and the file that set it; the base with no project |
| `kblab factory diff <project> [--json]` | What the project changes from the base |
| `kblab factory check [--json]` | Whether the base and every project file are valid; exit 1 and a line per fault |
| `fleet-dispatch stage-finish ROOT STAGE OUTPUT [--pr owner/repo#N --head SHA --why TEXT --facts JSON]` | Routes a worker output, files its next worker, resumes the author, or prints the command for inline land. It records and closes the completed child. A review verdict goes through `kblab land merge --verdict` |

To check an edit before it lands: `AGENT_FACTORY_DIR=<worktree>/.config/agentctl/factory kblab factory check`.

## Its hash, the stamp and the views

A definition's hash is the first 12 hex digits of SHA-256 over its merged JSON with every object's keys sorted (`agent_core::factory::hash`), so a reorder of keys keeps it and any changed value moves it. `kblab factory show` prints it first. Each move of a queue item to `running` stamps the hash of its project's definition as `factory:` (agent-queue `docs/contract.md`), and `fleet-bench models --by factory` gives one row per hash with its cost, escaped rework and first-pass CI, so two versions of the definition compare by the work that ran on each. An item started before the stamp, or on a definition that did not load, reads `unstamped`.

agent-web's Flow tab shows each definition on its Factory inner tab (`#flow/factory`, `/api/factory`, `hub_core::factory`): the base, then each project file, each with its hash, what it changes from the base, its stages with their workers and routes, and its gates in order. The hub TUI's Flow tab draws the short form under INBOX, a line per definition with its hash, stages and gate count.

## The parts

| Part | Holds |
| --- | --- |
| `pipeline` | The states work sits in, the arrows between them (each switched by its `hold`, one agent-hold resource), the loops back and the exits out, with the ledger names each one counts; what each word means is `~/.config/agentctl/ARCHITECTURE.md` "Words". Only the base sets it: the fleet runs one flow |
| `entry` | The rules that pick the stage a new item starts at |
| `stages` | Each stage's `worker` and `prompt`, the `outputs` (verdicts) it can end on, the `to` rules that route them, and `max_runs`, the most times one item may run it |
| `workers` | `role` (a file in `roles/`), `harness` (a key of `harnesses.json`), `model`, `floor` and `effort`; `auto` lets the system pick, and `floor` is the lowest lane `model-lane` may pick |
| `gates` | `order`, the gates in the order a landing runs them, and `when`, the rule an optional gate runs under |

Only `land` runs inline without a worker. The `review` prompt belongs to the `review` stage, whose verdict is a commit status; other worker stages use `item` or `plan`. `done` is where work ends. The gate `checks` waits for CI: gates before it need no result, gates after it judge the head that merges. `split` runs when the landing owns its item, on a merged PR too, so it leads the order or is left out. A gate's `when` reads only `project`, `tier` and `forge` (`GATE_FACTS`), the facts agent-land knows before its first gate; an item whose tier cannot be read is held as tier 3. Order matters beyond correctness: `overlay` comes before the second `hold` because it may wait long for its turn to build, and a hold set meanwhile must still stop the merge.

## How a worker is applied

`fleet-dispatch` (`dispatch/stage_worker.rs`) finds the stage an item runs next: the `factory_stage` it records, its author's stage once that has run, else the first `entry` rule that holds. It lays that stage's worker on the item for the round's pick, the route and the start alike, a hand start included.

- What is named closer to the work wins: `--harness` and `--model` on the command line, then the item's own `agent:`, `model:` and `effort:`, then the worker. A harness or model the worker gave is not recorded as a pin, so a requeued item follows the definition as it is then.
- `harness: auto` with a `model` means Claude. Any other harness needs a `model`, since `model-lane` picks only Claude ones. `floor` is passed to `model-lane` as it is; no floor means none is passed.
- A resumed conversation keeps the harness and model it started on and takes the worker's effort and role. The human's own conversation takes nothing.
- The role's tool denials apply on every start, as Claude's `--disallowedTools`, so a role that denies a tool runs on Claude only. Its MCP set does not apply: a dispatched session keeps its checkout's own servers. A role that sets `ROLE_FAMILY_EXCLUDE` or `SANDBOX_PROFILE` is refused, since a dispatched session cannot be held to either.

## Rules

Rules are read in order and the first that matches wins. A rule holds when every fact it names holds, and a rule with no `when` always holds. The facts are a closed set, so routing needs no model call.

| Fact | Holds when |
| --- | --- |
| `project`, `kind`, `size`, `tier`, `forge` | The item's value is in the list; `kind` is the row's type word, or `plan` for a row tagged `#plan` |
| `work_level` | The landing's level (`repo`, `fleet`, `critical`) is in the list |
| `paths` | A changed path starts with one of the prefixes |
| `gate_label` | The PR carries, or does not carry, the human-only label `gate-guard` names |
| `reviewed` | The review passed the head that would merge, or has not; a later merge of the base alone keeps the pass, any other commit ends it |
| `verdict` | The stage ended on one of the listed outputs |
| `unproven` | A free model `model-lane score` has not promoted for the item's class ran it (the item's `trainee:`, while the item is still on that harness: a redo on claude is not), or not; agent-land refuses such a landing that no rule sends to review |
| `sample` | The item is drawn, one in this many (a whole number above 0) |

A `land` rule reads only what agent-land knows at its review gate: `project`, `tier`, `forge`, `work_level`, `paths`, `gate_label`, `reviewed`, `verdict`, `sample` and `unproven` (`LAND_FACTS`). It reads the PR's labels and draws the sample only when a rule names them.

## A project's own file

`factory/projects/<project>.json` holds only what the project changes, under the project its work runs as: the name in the project map, or the `owner` its tracker there names. Dotfiles work runs as `agent-runtime`, so its file is `agent-runtime.json`; `check` refuses a `dotfiles.json`, which no item would read, and `show dotfiles` prints agent-runtime's. It lays over the base as a JSON Merge Patch (RFC 7396): objects merge by key, any other value replaces the base's, lists included, and null removes a key. The file sits beside the base and not in the project's repo, so a PR cannot loosen the gates that judge it.

A project that changes one of a stage's `to` rules carries that stage's whole list, so a rule later added to the base does not reach it by itself. `tests/unit/factory_definition.bats` fails when a project's `land` rules lack one of the base's, its `sample` rule aside: copy the new rule in, in the same private PR.

## What is refused

An invalid definition is an error that names the file and the fault, never a default. The loader refuses:

- a worker on a harness other than `claude` with `model: auto`;
- an unknown field, stage, worker, prompt, role, harness or gate (inside `pipeline`, a field the loader does not type is kept for the reader that uses it, such as the ledger's);
- a gate's `when` that names no fact or one outside `project`, `tier` and `forge`, or a `split` that is not first;
- a `pipeline` in a project file, or one a view cannot draw: no states, a state, arrow, loop or exit with no id, an arrow that feeds no state, or one loop or exit id twice;
- a definition where `hold`, `pin`, `quarantine`, `protected`, `second-review` or `redmain` is missing after `checks`, or has a `when`, or where `checks` is not there exactly once. Why: these gates are safety, so config can add to them and never drop them;
- a stage nothing reaches, or one that never reaches `done`;
- a loop with no `max_runs` on any of its stages;
- an output no rule is sure to match;
- a rule that is never taken, because the rules before it always match first;
- no `land` stage, one with a worker or with no `ready` output, or a `land` rule that reads a fact outside `LAND_FACTS`;
- a `land` stage whose rules let critical work, a GitHub change under `.github/workflows/`, or a change to the approval code, the review gate and these rules, the release guard, the public copy of this definition or the kept-view tests, reach `done` before a passed review (`MUST_REVIEW`), or that send a head the review passed anywhere but `done` (agent-land merges a reviewed head only on a rule to `done`).

Past those two, a project's file can change which work gets a second agent's review, down to none. Why: how much review a project needs is its own policy, and `protected` still holds a change to a protected file for the human; critical work (ask nkhNK3) and a workflow change (rule `al-workflow-gate`: a leaked secret, a widened grant or a `pull_request_target` checkout) are not a project's to waive.

A new kind of gate is a function in agent-land, registered once in `step` (`.local/src/fleet/src/land/run/order.rs`), plus its name in `GATES`; a unit test there fails when a name in `GATES` has no function.

## Checks

`tests/unit/factory_definition.bats` holds the overlay's file to the loader and to its public fixture, `tests/fixtures/factory/`, which the crate's tests read. The queue-doc workflow runs it on each private PR. A change to the definition is a private PR and the same change to the fixture here.

## Stage handoffs

A worker item records `factory_stage`, `factory_root` and `factory_head`. The root's `factory_next` names its latest worker and `factory_facts` preserves the landing facts for later routes. Generic workers have their own queue record (`auto:stage`) and no board row; review retains `auto:validate`, its `validate` tag and its stack on the author's PR. `stage-finish` checks the source stage and head before changing the queue. Unknown stages, outputs, facts and unsupported inline executors fail before work is filed.

| Symptom | Action |
| --- | --- |
| A handoff reports a live item with incomplete metadata | Repeat the handoff for that head; it repairs the child and parent pointers without another run |
| A stage reached `max_runs` | Inspect its attempts in the root and child items. Answer the approval ask with `continue` only to authorize one further attempt |
| A worker closed without `factory_output` | Complete it through `stage-finish` with its declared output; land refuses an unrecorded result |
| `queue item X does not start: ...`, or a round lists it with no route | The role its stage's worker names does not load or cannot be enforced, or on a hand start the definition does not load; the line names the fault. Fix it and run `kblab factory check`; the item stays queued. In a pass, a definition that does not load holds every start first (`held (agent-hold dispatch) by stage-registry`) |
| A definition puts `prompt: review` on another stage | Give that stage an `item` or `plan` prompt; the review prompt requires the review stage's commit-status proof |

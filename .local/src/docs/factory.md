# The factory definition

One definition says how work moves through the factory: the pipeline of states and arrows, the stages, the worker each runs on, the rules that route between them and the merge gates. It is `~/.config/agentctl/factory/factory.json` in the private overlay, read only by `agent_core::factory` (`.local/src/agent-core/src/factory.rs`).

**Only the pipeline runs from it yet.** Every view, gate and count that names a state or arrow reads the `pipeline` part (`agent_core::stages`, and `stage_held` in `.local/lib/stage-hold.sh` for the shell), so an edit to it is live on the next read (P2, ar-11657, which retired `flow.json`). The other parts state what dispatch and agent-land do today; the plan's later phases (epic ar-11655) switch each of them to read it and delete the code it replaces, and until a part is switched an edit to it changes no behavior. `max_runs` is the one value with no counterpart in today's code, which has no limit.

## Commands

| Command | What it prints |
| --- | --- |
| `kblab factory show [project] [--json]` | Every value the project runs on and the file that set it; the base with no project |
| `kblab factory diff <project> [--json]` | What the project changes from the base |
| `kblab factory check [--json]` | Whether the base and every project file are valid; exit 1 and a line per fault |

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

A stage with no worker runs in agent-land. `done` is where work ends. The gate `checks` waits for CI: gates before it need no result, gates after it judge the head that merges.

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
| `sample` | The item is drawn, one in this many: a number, or the settings key that owns the number |

## A project's own file

`factory/projects/<project>.json` holds only what the project changes, under its name in the project map. It lays over the base as a JSON Merge Patch (RFC 7396): objects merge by key, any other value replaces the base's, lists included, and null removes a key. The file sits beside the base and not in the project's repo, so a PR cannot loosen the gates that judge it.

## What is refused

An invalid definition is an error that names the file and the fault, never a default. The loader refuses:

- an unknown field, stage, worker, prompt, role, harness or gate (inside `pipeline`, a field the loader does not type is kept for the reader that uses it, such as the ledger's);
- a `pipeline` in a project file, or one a view cannot draw: no states, a state, arrow, loop or exit with no id, an arrow that feeds no state, or one loop or exit id twice;
- a definition where `hold`, `pin`, `quarantine`, `protected` or `redmain` is missing after `checks`, or has a `when`, or where `checks` is not there exactly once. Why: these gates are safety, so config can add to them and never drop them;
- a stage nothing reaches, or one that never reaches `done`;
- a loop with no `max_runs` on any of its stages;
- an output no rule is sure to match;
- a rule that is never taken, because the rules before it always match first.

The review is not on that list: a project's file can change which work gets a second agent's review, down to none. Why: how much review a project needs is its own policy, and `protected` still holds a change to a protected file for the human.

A new kind of gate is a function in agent-land plus its name in `GATES`.

## Checks

`tests/unit/factory_definition.bats` holds the overlay's file to the loader and to its public fixture, `tests/fixtures/factory/`, which the crate's tests read. The queue-doc workflow runs it on each private PR. A change to the definition is a private PR and the same change to the fixture here.

# Run-type profiles

A run type is a kind of run the fleet starts, ends and scores: a claude session, codex, opencode, nim, ocfree, agy, a claude-cloud run, a canary (gone since ar-12044; its done items stay in the models window, so its mode stays until they age out), a trainee run, a raw call. Each is one entry in `.config/fleet-dispatch/run-types.json`. The end, requeue and outcome-scoring paths (ar-3981), the reap witness and a worker's ready check (ar-3937) read it, and fleet-bench keys its models table by it (ar-3982). The branches still in code are the rows of `.local/src/fleet-dispatch/docs/run-type-inventory.md` not marked `done`. `contract.md` in this folder says what a role means; this file says what a run type is.

## Run type and harness

A harness is one launchable instance in `harnesses.json` (`claude-lazer`, `opencode-go`, `ocfree`, `codex`). A run type groups the harnesses that behave alike, so opencode holds `opencode` and `opencode-go`, and agy holds `agy` and `agy-claude`. A mode (`canary`, `trainee`) is not a harness: it is an item that wraps a harness run and is judged another way. `raw` is the agentctl-run harness `.local/src/fleet/src/run/harness/raw.rs`, a plain chat call that dispatch never starts.

## Fields

The schema is the `schema` block of the file, and the loader refuses a profile that has a field the schema lacks or lacks one it names.

| Field | Values | Meaning |
|---|---|---|
| `kind` | `harness`, `mode`, `agent-run` | how the run type exists |
| `harnesses` | list of `harnesses.json` keys | the `.agent` values of a queue item this type takes; empty for a mode and for raw |
| `default` | true or false | the type of an item with no `.agent`; exactly one profile is true |
| `item_match` | a jq filter, or empty | selects a mode's items from an item's JSON (canary: `.from`, trainee: `.trainee`); empty for a harness type |
| `liveness` | `panel`, `process`, `none` | the witness reap uses that a run is gone: the agent-panel row (claude), a process (codex), or none of its own; `run_liveness <agent> <var>` reads it, so a run counts as a live Claude session only when its type is `panel` |
| `process_match` | a pgrep pattern, empty unless `liveness` is `process` | the processes a live run leaves (codex: `agent-codex (run|resume)`); a run is live while one of them has `AGENT_QUEUE_ITEM=<slug>` in its environment (`process_run_live`) |
| `ready_probe` | null, or an object | what a fleet worker checks before it runs a harness of this type: `tools` that must be on PATH, then `cmd` (argv) within `timeout` seconds, `sandboxed` (true: the harness also needs its lane sandbox and srt, as agy does; false: the probe stands alone, as codex's login check does), the three messages `harness-ready` prints: `tools_missing`, `no_answer` (the timeout) and `failed` (`{rc}` is the exit code), and `models`: null, or `{cmd, unknown}`, a command that lists the models the harness serves and the message when it lists none of a mapped id (`{models}` the missing ids, `{harness}` the harness), so a retired model refuses the start by name (agy: `agy models`, ar-7425); null for a type no worker probes (a sandboxed opencode harness is read from the map: its config and key file) |
| `judged_by` | `end_classifier`, `fleet-bench`, `pr`, `none` | who says how a run ended and whether it was good |
| `end_classifier` | `claude`, `codex`, `opencode`, `agy`, `none` | which record `item_end` reads why a run ended (`end_reason`) from; read for a harness whose map entry states none (`claude`), the map's own `end_classifier` winning where it states one, and the bats holds the two equal |
| `outside_ends` | list of `end_reason` values | the ends of this type that say nothing about the model: such a run is queued again (`trainee-reject --end`); empty for a harness type |

What a profile does not hold: anything `harnesses.json` already says. `launcher`, `source`, `sandbox`, `resume`, `reports` and the model table stay in the map (a second copy would drift). `host_tool` and `holds_claude_room` in the inventory are read from `launcher`. A field is added to the schema only when an inventory row needs it, and the same PR gives every profile a value.

## Loading

fleet `src/runtypes/` reads the file named by `DISPATCH_RUN_TYPES` (default: `.config/fleet-dispatch/run-types.json` in the checkout, which stow links to `~/.config/fleet-dispatch/`).

- `fleet-dispatch store run-types-check --run-types <file>` (fleet `src/runtypes/check.rs`) exits 0 for a valid file, else prints one line per fault on stderr and exits 1: a missing file, bad JSON, a missing or extra field, a value outside its enum, a harness in two profiles, an `item_match` that is not a jq filter, a `process_match` that is not an extended regex, a count of default profiles other than one, or a kind its other fields contradict (a harness type with no harness or an `item_match`, a mode with a harness or no `item_match`, an agent-run type with either, a default that is not a harness type). It does not check that a harness exists in `harnesses.json`: the harness-map test does, where the private overlay is present.
- `fleet-dispatch store run-type-of --run-types <file> --harnesses <map> <agent>` prints the type that watches an agent: its own, else its launcher's in the harness map (the default type for none). An agent no type takes, or a file that fails its check, is an error, never an empty answer. fleet-dispatch's entry (src/dispatch/entry.rs `reap_pass`) runs the check each pass and says each fault; `run_label` (src/dispatch/settle.rs) names a run by `run-type-of`.
- fleet `src/runtypes/mod.rs` reads the modes (canary, trainee): the mode an item is by its `item_match`, the ends a type lists in `outside_ends`, and a harness's `end_classifier` for fleet-dispatch's item-end. `ready_probe` is read natively by `fleet-dispatch harness-ready` (fleet `src/dispatch/ready.rs`); `liveness` and `process_match` are read by the crate (`RunTypes::liveness`, `process_match`). Bench tags the models stream in process (`RunTypes::mode_indices`, `bench/native/models_in.rs`): Rust looks up each mode independently, jq evaluates its configured `item_match`, and a missing mode or failed expression fails the bench read.

## Keying a run

Dispatch writes no run-type field on an item or a model-lane run: a record's run type is derived each time from the profiles, so an old record keys the same as a new one. A record with no harness is the default profile's (`claude`); a harness no profile takes keys to `unprofiled`, so every record has exactly one key and a missing profile shows up as a row of its own. A mode is not a key: a canary or trainee item keys to the run type of its harness, and the mode reader says it is a canary or trainee, since a trainee pair is judged per harness and a canary is an eval beside the work. `fleet-bench models` keys its rows by model and run type (`run_type` in `--json`).

The file holds names and enums only. A route that needs a key stays in `harnesses.json` and the private overlay; nothing in a profile is a secret.

## Adding a run type

One entry in `.config/fleet-dispatch/run-types.json`, which `store run-types-check` validates:

1. Name it, give it every schema field (the loader refuses a missing or extra one), and list the `harnesses.json` keys it takes under `harnesses` (a mode lists none and an `item_match` instead). A harness new to the map goes in the `harnesses` list of the type it behaves like, or in a new type.
2. How it ends and is scored: `end_classifier`, `outside_ends` and `judged_by` (ar-3981). No code edit.
3. How reap watches it: `liveness` `panel` (an agent-panel row), `process` with the `process_match` of its launch line, or `none`. No code edit.
4. How a worker readies it: a `ready_probe`, or null. No code edit.
5. The test for a type that exists only as a profile: `fleet_dispatch_run_types.bats` "watch and ready" (probed and watched), `fleet_dispatch_reap_settle_part2.bats` "a run type that exists only as a profile" (reaped through `cmd_reap`), and `a_classifier_is_the_maps_then_the_run_types` in `.local/src/fleet/src/dispatch/runend.rs` (ended).

What stays code: the launch command. Each launcher builds its own command line, sandbox wrap and resume line (the arms of `launch` in `.local/src/fleet/src/dispatch/gateway.rs`; claude's own is `claude_start.rs`), so a type that needs a launcher no arm builds needs its arm until the launch line itself is data (the inventory rows not marked `done`). The record readers of a type (`so_*_rows`, the `item_end` classifier of a new record shape) are code too.

Trainee runs open a PR through `direct-land`; `kblab land merge` reviews unproven pairs before landing. Their `judged_by` is `pr`. Outcome indexing and outside-end handling select the `trainee` mode by name, so another PR-judged run type cannot take its place.

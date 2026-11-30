# Run-type profiles

A run type is a kind of run the fleet starts, ends and scores: a claude session, codex, opencode, nim, ocfree, agy, a claude-cloud run, a canary, a trainee run, a raw call. Each is one entry in `.config/fleet-dispatch/run-types.json`. `fleet-dispatch profiles` prints it, the end, requeue and outcome-scoring paths read it (ar-3981), and fleet-bench keys its models table by it (ar-3982); the rows marked `open` in `.local/src/fleet-dispatch/docs/run-type-inventory.md` do not read it yet. `contract.md` in this folder says what a role means; this file says what a run type is.

## Run type and harness

A harness is one launchable instance in `harnesses.json` (`claude-lazer`, `opencode-go`, `ocfree`, `codex`). A run type groups the harnesses that behave alike, so opencode holds `opencode` and `opencode-go`, and agy holds `agy` and `agy-claude`. A mode (`canary`, `trainee`) is not a harness: it is an item that wraps a harness run and is judged another way. `raw` is the agent-run harness `harnesses/raw.sh`, a plain chat call that dispatch never starts.

## Fields

The schema is the `schema` block of the file, and the loader refuses a profile that has a field the schema lacks or lacks one it names.

| Field | Values | Meaning |
|---|---|---|
| `kind` | `harness`, `mode`, `agent-run` | how the run type exists |
| `harnesses` | list of `harnesses.json` keys | the `.agent` values of a queue item this type takes; empty for a mode and for raw |
| `default` | true or false | the type of an item with no `.agent`; exactly one profile is true |
| `item_match` | a jq filter, or empty | selects a mode's items from an item's JSON (canary: `.from`, trainee: `.trainee`); empty for a harness type |
| `liveness` | `panel`, `process`, `none` | the witness reap uses that a run is gone: the agent-panel row, the `agent-codex` process, or none of its own |
| `judged_by` | `end_classifier`, `fleet-bench`, `trainee-review`, `pr`, `none` | who says how a run ended and whether it was good |
| `end_classifier` | `claude`, `codex`, `opencode`, `agy`, `none` | which record `item_end` reads why a run ended (`end_reason`) from; read for a harness the harness map has no entry for (`claude`), the map's own `end_classifier` winning for a harness it lists, and the bats holds the two equal |
| `outside_ends` | list of `end_reason` values | the ends of this type that say nothing about the model: such a run is queued again (`canary-close`, `trainee-reject --end`) and the canary scores it not run; empty for a harness type |

What a profile does not hold: anything `harnesses.json` already says. `launcher`, `source`, `sandbox`, `resume`, `reports` and the model table stay in the map (a second copy would drift). `host_tool` and `holds_claude_room` in the inventory are read from `launcher`. A field is added to the schema only when an inventory row needs it, and the same PR gives every profile a value.

## Loading

`.local/lib/run-types.sh`, sourced by fleet-dispatch, fleet-bench and agentctl-session-outcomes (the one reader, no second parser), reads the file named by `DISPATCH_RUN_TYPES` (default: `.config/fleet-dispatch/run-types.json` in the checkout the library sits in, which stow links to `~/.config/fleet-dispatch/`).

- `run_types_check` returns 0 for a valid file, else one line per fault on stderr and 1: a missing file, bad JSON, a missing or extra field, a value outside its enum, a harness in two profiles, an `item_match` that is not a jq filter, a count of default profiles other than one, or a kind its other fields contradict (a harness type with no harness or an `item_match`, a mode with a harness or no `item_match`, an agent-run type with either, a default that is not a harness type). It does not check that a harness exists in `harnesses.json`: the harness-map test does, where the private overlay is present.
- `run_type_names`, `run_type_get <type> [field]` and `run_type_of_harness <harness>` check first (once per process while the file is unchanged), so an unknown run type, field or harness is an error with the valid names, never an empty answer.
- `run_type_item_mode <item json>` names the mode (canary, trainee) an item satisfies by its `item_match`, `run_type_by_judge <judged_by>` the type a judge owns, `run_type_outside_end <type> <end>` and `run_type_item_outside_end <item json> <end>` ask a type's `outside_ends`, and `run_type_end_classifier <harness>` its `end_classifier`.
- `run_type_jq` prints the profiles as jq defs for a reader that keys records inside jq: `run_type` (a record's run type from `.harness`, else `.agent`), `run_type_of($h)`, `run_type_default`, `run_type_harnesses` (each harness type's harness list, which `models --json` puts on each row as `harnesses` so hub-core's Costs tab finds a session's row without reading the profiles) and `run_mode_is($k)` (whether an item satisfies mode `$k`'s `item_match`, each mode tested on its own, so the order of the file changes no answer).
- `fleet-dispatch profiles [--json]` prints one line per run type, or the profiles as JSON.

## Keying a run

Dispatch writes no run-type field on an item or a model-lane run: a record's run type is derived each time from the profiles, so an old record keys the same as a new one. A record with no harness is the default profile's (`claude`); a harness no profile takes keys to `unprofiled`, so every record has exactly one key and a missing profile shows up as a row of its own. A mode is not a key: a canary or trainee item keys to the run type of its harness, and `run_mode_is` says it is a canary or trainee, since a trainee pair is judged per harness and a canary is an eval beside the work. `fleet-bench models` keys its rows by model and run type (`run_type` in `--json`), and its `parity_bad_gap_<run type>_<model>` KPIs compare each run type with the default one.

The file holds names and enums only. A route that needs a key stays in `harnesses.json` and the private overlay; nothing in a profile is a secret.

## Adding a run type

Add one entry with every schema field and run `fleet-dispatch profiles`. A harness that is new to `harnesses.json` goes in the `harnesses` list of the type it behaves like, or in a new type. Its end, requeue and score behaviour follow from its `end_classifier`, `outside_ends` and `judged_by` with no code edit; the branches the inventory still marks `ar-3981` or `open` do not read it yet.

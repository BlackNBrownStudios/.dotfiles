# Run-type profiles

A run type is a kind of run the fleet starts, ends and scores: a claude session, codex, opencode, nim, ocfree, agy, a claude-cloud run, a canary, a trainee run, a raw call. Each is one entry in `.config/fleet-dispatch/run-types.json`. Today only `fleet-dispatch profiles` reads it; ar-3981 and ar-3982 move the branches in `.local/src/fleet-dispatch/docs/run-type-inventory.md` onto it. `contract.md` in this folder says what a role means; this file says what a run type is.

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

What a profile does not hold: anything `harnesses.json` already says. `launcher`, `source`, `sandbox`, `resume`, `reports`, `end_classifier` and the model table stay in the map (a second copy would drift). `host_tool` and `holds_claude_room` in the inventory are read from `launcher`. A field is added to the schema only when an inventory row needs it, and the same PR gives every profile a value.

## Loading

`.local/src/fleet-dispatch/run-types.sh`, sourced by fleet-dispatch, reads the file named by `DISPATCH_RUN_TYPES` (default `~/.config/fleet-dispatch/run-types.json`).

- `run_types_check` returns 0 for a valid file, else one line per fault on stderr and 1: a missing file, bad JSON, a missing or extra field, a value outside its enum, a harness in two profiles, an `item_match` that is not a jq filter, a count of default profiles other than one, or a kind its other fields contradict (a harness type with no harness or an `item_match`, a mode with a harness or no `item_match`, an agent-run type with either, a default that is not a harness type). It does not check that a harness exists in `harnesses.json`: the harness-map test does, where the private overlay is present.
- `run_type_names`, `run_type_get <type> [field]` and `run_type_of_harness <harness>` check first (once per process while the file is unchanged), so an unknown run type, field or harness is an error with the valid names, never an empty answer.
- `fleet-dispatch profiles [--json]` prints one line per run type, or the profiles as JSON.

The file holds names and enums only. A route that needs a key stays in `harnesses.json` and the private overlay; nothing in a profile is a secret.

## Adding a run type

Add one entry with every schema field and run `fleet-dispatch profiles`. A harness that is new to `harnesses.json` goes in the `harnesses` list of the type it behaves like, or in a new type. Until ar-3981 lands, a new type also needs its branches in the inventory rows.

# The list store verbs

A list store is any place where lines or items wait for someone: a project's `## Inbox`, the outbox, captures, reports, board rows, asks, queue items, tickets. Every one of them answers the same verbs, so a person, agent-web or a triage sweep can drop, edit or restore an entry the same way in any store. The registry `.config/notes/stores.json` lists the stores and `store-verbs-check` checks them. (Not the `~/.agent` state stores of `.config/agent-stores/stores.json`, which `agent-store-check` owns.)

## The verbs

The registry's `verbs` key is the list. A store still missing a verb has it in quarantine (see Registry); `store-verbs-check list` shows which. What each verb means:

| Verb | Does |
| --- | --- |
| `add <text>` | Append an entry |
| `list` | The live entries, oldest first, with `--json` |
| `show <ref>` | One entry, whole |
| `edit <ref> <text>` | Change one entry's text in place: its place, state and tags stay |
| `drop <ref> --why <reason>` | Take the entry out of the live list without doing it. It moves to the store's dropped list, and its reason stays with it |
| `restore <ref>` | A dropped entry back where it was |
| `dropped` | The dropped entries, newest first, each with its reason, date and who dropped it |

1. A store answers each verb under its own CLI (`notes ptask <p> inbox drop`, `agent-ask drop`). The grammar the `kblab` front door maps them onto is [cli.md](cli.md). `edit`, `restore` and `dropped` are outside its rule 2 list on purpose: `set` takes `key=value`, while `edit` takes the entry's whole text, and nothing in that list undoes or lists a `drop`. Why: one word per job in every store, so nobody has to learn a store's own word for it.
2. A reason is a code first, then words if they help. The codes are data in the CLI's config, never a list in code; the first set is `vague`, `dup`, `done`, `stale`, `not-work` and `split`. Why: a new code is a config change, and a sweep can count drops by code.
3. A dropped entry lives in its own store's file, under `## Dropped`, as `dropped: <reason> <date> by <who>`. `notes ptask <p> sweep` rolls entries past the Done window into `versions/`, as it does for Done. A board row already works this way: it stays on its sheet, ticked, with the reason in its marker. Why: the vault syncs to every host and stays private to the human. The event log is per host, and the intake ledger leaves the human's own lines out, so a drop recorded only there is lost to every other host. The event log still records each `dropped` and `restored`.
4. A verb that belongs to one store (`file`, `move`, `answer`, `archive`, `split`) stays that store's own. A store never keeps two words for one contract verb: renaming one updates every caller in the same PR. Why: two names for one job is the drift this contract removes.

## Registry

`.config/notes/stores.json` holds one line per store. `holds` says what it holds. `help` is the command that prints its verbs, with `PROJECT` standing in for a project name. `line` is the regex a verb's line matches in that output, with `{verb}` marking the word. `verbs` maps each contract verb to the store's word for it today (`asks` maps `drop` to `cancel` until it is renamed). `repo` names a store whose CLI lives in another repo. Adding a store means adding its line and running `store-verbs-check`.

A contract verb that a store lacks goes in `quarantine`, with an `owner`, the board `row` that gives the store that verb, a `why`, and an `expires` date no more than `quarantine_max_days` (14) days out, matching [ci.md](ci.md) rule 2 for a quarantined test. `quarantine_pinned` must equal the number of entries, so any change to the quarantine list shows up in the diff. When the row lands, its PR maps the verb, deletes the entry and lowers the pin. An expired entry fails: map the verb, or renew the entry and give the row's reason.

## The check

`store-verbs-check` (`.local/bin`) runs two parts. `--registry` fails when a store neither maps nor quarantines a verb, when a verb is both mapped and quarantined, when a quarantine entry is incomplete, past its expiry or set too far out, and when the pin does not match. `--probe` runs each store's `help` and fails when a mapped word has no matching line, or when the CLI is missing from PATH. A store with `repo` set prints "not probed" and is skipped, since this repo's CI does not have its CLI; `--all-repos` probes it too. The probe reads the help listing rather than running `<verb> --help`, because the fleet fronts reject that form (`agent-queue` says "unknown option", and `agent-ask` takes `--help` as an ask id), and running a verb bare could change state. `store-verbs-check list` prints every store and verb, with its word or its quarantine row.

CI runs both parts. `tests/unit/store_verbs.bats` runs the registry part on the real tree and the negative controls on stub CLIs. `tests/integ/store_verbs_live.bats` runs the probe in the notes job, against the built `notes` and the fleet fronts.

# event-catalogue

The Analytics tab of a product page (plan `can-we-add-aspsecae-hashed-cloud`, P5) shows which events the product sends. `event-catalogue` builds that list: one JSON file per product at `~/.agent/event-catalogue/<project>.json`, written by the runner `event-catalogue` once a day and by hand with `event-catalogue build`. It reads source files from git, fetching each source repo's default branch first with the checkout's own remote access, and needs no other credentials.

```json
{"project": "beta", "generated_epoch": 1794766592,
 "sources": ["bnb-platform:packages/game-platform/analytics/src/shared/types.ts"],
 "events": [{"name": "app_banner_shown", "group": "Mobile app install banner on the web", "props": ["platform"]}]}
```

`event-catalogue show <project>` prints one file; `event-catalogue check <project>` exits 0 when the file has an event or says the product sends none (below), and is the check of the alpha stage row "An event catalogue" in `stages.md`.

## Sources

A source is an `analytics` row of kind `file` in `departments.tsv` (the department catalog in `~/.config/agentctl/`), written `<repo-key>:<path>`. The file is read as merged on that repo's default branch (`merge_proof_ref` in `.local/lib/agent-merge-proof.sh`, fetched once per build), never from the checkout's working tree, which can sit on any branch or an old commit (ar-2940: the platform checkout sat 83 commits behind develop, so a source merged since read as missing). A product with several rows gets one file with all their events. The file name picks the reader.

| Source | Reader | Events | Props |
|---|---|---|---|
| `*.ts` | the `AnalyticsEvents` const, the PostHog names in the platform's analytics package | each `NAME: 'value'` line; a `// Heading` comment is its group | only a heading that says "(all carry a `p` property)" gives its events `p`; the file maps no other event to its properties |
| `*.md` | the table under `## Usage events` (Kind, When, Props) | each backticked name in the Kind cell | the backticked names in the Props cell up to its first colon, for every event of the row |

A group headed "<Product> specific events" goes to that product only (squashed to lowercase letters and digits, `Alpha` is `alpha`); every other group goes to each product that names the file. Unity's six session events sit in `unity-core-playground`'s `docs/operations/online.md`, so that row, not `UsageSharing.cs`, is the source. The table gives a Props cell per row, so `session_start` carries `seconds` here although only the end event does.

A product that sends no events by design (the portfolio sites) says so in its analytics doc with one line, exactly `<!-- event-catalogue: sends no events -->`, anywhere in a `.md` source. That source then gives no events and no error, and a product whose sources all say it gets a file with `"events": []` and `"sends_nothing": true`; the flag is the contract for the Analytics tab to show "sends no events"; nothing in this repo reads a catalogue's contents yet (the tab lists the department rows), so a reader is the change that makes the tab show it. `check` passes it. A source with the marker and a `## Usage events` table is an error (the doc contradicts itself), and a source with neither the marker nor events still fails with `no events in <source>`, so an unreadable or empty source is never taken for a declaration. The marker covers every product that names the doc, so put it only in a doc one product uses. A marker line is matched even inside a fenced example, so quote it with a different spacing.

A product whose rows include a source that cannot be read gets no file at all, and its last good file is removed: a catalogue missing some of its events is worse than none, and `check` then fails instead of passing on a stale file. A Props or When cell holding a literal `|` shifts the table columns; none does today.

To add a product: add its `analytics` file row to `departments.tsv`. To add a reader: a function in `.local/bin/event-catalogue` and a case on the file's suffix.

## Troubleshooting

| Symptom | Cause and fix |
|---|---|
| `cannot read <source>` | The repo is not cloned here, the path is not on its default branch (the build fetches it first; a `fetch of <ref> failed` line above means it read the last fetch), or the path moved. The line before it names which. Check the `paths` entry in `project-map.json` and the row in `departments.tsv` |
| `no events in <source>` | The const or the `## Usage events` heading was renamed. The reader looks for `export const AnalyticsEvents =` and the exact heading. A product that really sends nothing adds the marker line to that doc instead |
| `declares no events but lists some` | The doc has the marker and a Usage events table: drop one |
| `no reader for <source>` | The row names a file that is neither `.ts` nor `.md`; point it at the doc that lists the events |
| The files are missing or a day old | The runner `event-catalogue` (private overlay, `.config/agentctl/agents/event-catalogue.conf`) is not armed: `agentctl reload`. A hand run is `event-catalogue build` |
| The fleet row for `event-catalogue` is FAILED | The runner declares WORKED, or FAILED with the reason (`unreadable: <products>`, or the error that stopped it), in `~/.local/state/agentctl/event-catalogue/`. Fix the source the build output names, then rerun it. A hand run declares nothing |
| `check` fails for a product | No file yet (run `event-catalogue build`), the product has no analytics row, or one of its sources could not be read (the build says which) |

## Not built yet

Per-event counts need the PostHog exporter (a personal API key and a project id per product, not in rbw yet), and feature-level Unity events are a change in `unity-core-playground`.

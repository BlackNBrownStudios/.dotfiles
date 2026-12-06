# Per-case test ledger

One row per execution of a test case, read once from every finished run of a repo's declared test workflow, so the flake score counts executions and not a run's verdict. Code: `hub_core::cases` (`.local/src/hub-core/src/cases.rs`) and its bin `hub-cases`; the reader of the artifacts is `hub_core::junit`.

## What is where

| Fact | Home |
|---|---|
| The ledger | `~/.local/state/ci/cases/<owner>_<repo>/<run>-<attempt>.tsv.gz` (`$HUB_CASES_DIR` moves it). Columns: `hub_core::cases::COLUMNS`, a `#` header first |
| A run with no rows | a mark beside where its file would be: `.infra` (mass red), `.refused` (an artifact it will not read), `.none` (no results after 4 hours) |
| Which runs, which artifacts | the registry (`testWorkflows`, `testArtifacts` of the repo's tracker in the private `project-map.json`), the builds ledger for finished runs |
| What is left out as infra | the module doc of `cases.rs`; the mass-red share repeats the playground's `quarantine.py` `MAX_FAILED_SHARE` |
| Who runs it | `schedules-sync.service`: an `ExecStartPost=-` that runs `hub-cases ingest` after each sync of the fleet lease holder only (the holder's pass marks `$XDG_RUNTIME_DIR/schedules-sync/holder`; any other machine runs `sync --local` and no hub-cases, `docs/operations/fleet-failover.md` "What every machine keeps"). The `-` keeps a failure from failing the sync; the summary and errors are in `journalctl --user -u schedules-sync` |
| Retention | rows and marks 90 days (`KEEP_DAYS`) |
| The score | `hub_core::flake` (`.local/src/hub-core/src/flake.rs`), the one home of the Wilson bound and the verdict rules; output `~/.local/state/ci/flake.json` (`$HUB_FLAKE_JSON` moves it): `{generated_at, repos: {OWNER/NAME: Score}}`. Readers (agent-web, `quarantine.py lift`, Sentinel) read it and never recompute |
| The cause table and the lift bound | the file the tracker's `flakeCauses` names in the repo's checkout (default `scripts/test/flake-causes.json`): `causes` and `policy.liftBound.value`. No checkout or no file: no cause is named and the bound is `DEFAULT_LIFT_BOUND` (5%); the score says so in `causes_from` and `lift_bound_from` |
| Who writes it | `schedules-sync.service`: `ExecStartPost=-hub-cases score` after the ingest |

## Use

- `hub-cases ingest` reads the last 3 days of runs not yet in the ledger, newest first, at most 40 fetched and 240 seconds of wall time. Each run is read once; a run is done when it has a file or a mark. A rerun (attempt 2) is read as its own file, minus the rows an earlier attempt already holds.
- Back-fill, once after deploy: `hub-cases ingest --backfill --days 30 --bundle 'test-runs-*'`. It reads main's nightly and `Tests (all)` runs and the same-SHA proof runs, and for a run from before `meta.json` falls back to the old `test-runs-*` bundles, whose rows say `bundle` in `source` and carry the run's head, since no tested commit exists. Run it again to drain a backlog the cap stopped.
- Reading it: `hub_core::cases::files` and `read_file`; the flake score below is the one reader that counts.
- GitHub reads go through the fleet `gh` wrapper and its REST reserve. When the wrapper defers ("REST calls left"), the pass stops and says so; the next timer pass continues.

## The flake score

`hub-cases score [--repo NAME] [--case TEXT] [--class CLASS] [--since DAY] [--until DAY] [--json] [--out FILE]` scores every case per arm (`normal`, `frame_ms=N`, `random-order`, `repeat`) and pooled. A bare `score` scores every repo and writes `flake.json`; any filter or `--out` prints and writes only what you name (`--until` is exclusive). `hub-cases causes` lists the cases with flake evidence or a break, worst first.

| Field | Meaning |
|---|---|
| `n`, `f` | clean executions, and the fails that count as flake evidence; `p_hat = f/n`, `upper` the Wilson 95% upper bound |
| `flips` | commits (the tested sha) with a pass and a fail; every fail on one is evidence |
| `order_flips` | runs where the case failed in a batch and passed alone |
| `unproven` | fails left out of `f`: a lone red on a branch (it may be the change's own red) and a break |
| `verdict` | `broken` (failed 2 commits in a row, latest state), else `flaky` (`f > 0`), else `stable` (bound at or under the lift bound), else `thin` |
| `cause` | the cause table's first signature that matches the failures; with none, the cause naming the one arm the fails came from (`batch` for a batch-only fail); else `unclassified` |
| `false_red` | gate runs (lane `gate`) red where a later green run of the same tested commit ran every class that went red, over gate runs with rows; a green of other classes, or one started before the red class's failed cases began (a fan-out sibling), clears nothing (the full rule: the module doc of `flake.rs`) |

The rules and their numbers are the module doc of `flake.rs`; the counts are provisional (revisit when a lone red is read as a break). The false-red rate counts only runs the ledger holds: a run with an infra mark is in neither count, so it is lower than the run-level rate until a back-fill covers the window.

## The flake table, the watches and the flip filer

- **The table.** Infra -> Tests, under the Quarantine: one row per scored case of the picked repo, worst first (`hub_core::flake_read`, read through an mtime cache because the file is about 16 MB). Columns: case, verdict, fails/runs, bound95, flips (an `o` after the count is an order flip), cause, patterns. Its footer is the gate's false-red line (7 days against the policy budget, 0.5%) and when the score was written. A file over 36 h old (`flake_read::FLAKE_STALE_SECS`) or one that does not parse shows its own red line. A missing file draws nothing. Page size: `PAGE_ROWS` `flake` in `layout.rs`.
- **Watches.** `hub-cases check false-red` and `hub-cases check stale` print each problem a line and exit 1 on any: `false-red` when the window's rate is over its budget, `stale` when the file is missing, unreadable or over 36 h old (an unreadable file trips both, a missing one only `stale`). Sentinel runs them as `~/.agent/watches/flake-false-red.yaml` and `flake-json-stale.yaml`. A file scored before the window existed reads OK on `false-red` until the next score; `stale` covers a stopped scorer.
- **Flip filer.** `hub-cases flips` (`schedules-sync.service`, `ExecStartPost=-hub-cases flips`, after the score) files one `fix(ci): flake: <case>` row through `notes ptask <board> --agent add --origin hub-cases` for each new flip of a case the quarantine does not hold, its shas and failing runs in the details; the title carries no sha, so a later flip of a case files the same line and joins the open row or the waiting outbox line, adding no detail (every flip stays in `flake.json`, the table's flips column), and a case over 80 chars keeps its end, the part that tells two tests of one class or bats file apart; the board is the repo's project tracker. The flips already filed are in `flake-flips.json` beside `flake.json` (`$HUB_FLAKE_FLIPS` moves it). A repo the record has not read yet (the first pass, or a repo new to `flake.json`) only has its flips recorded, none filed. A flip whose failing run is over 7 days old is recorded and not filed. One pass files at most 5 rows (`flake_watch::MAX_ROWS`); the rest are counted as held and wait for the next. A score from before flips were kept (no false-red window) is not read, so the record is never started empty. A repo no project tracker names is skipped and its flip retried next pass while other repos go on; a refusal from `notes` (the daily cap, the intake gate) ends the pass, and the flip is retried. Exit 0, 3 (an open twin) and 4 (the outbox) count as filed.

## Per-class history

`hub-cases class-history --repo NAME [--nights N] [--all] [--class CLASS] [--json]` (`--project` is `--repo`; `NAME` is a slug, a repo name or a project) is the one home of the per-class pass history and flake rate (`hub_core::class_history`), the numbers unity-core-playground's `scripts/test/class-history.py` printed. It reads the results of each declared workflow's newest `N` (14) nightly runs on `main` (event `schedule` or `workflow_dispatch`, no `, all red` title) through `junit::load`. The ledger is not read: a night it marked `.infra` still counts here, flagged `infra` on the night. Quarantined failures are marked as the Tests tab marks them, by the quarantine as it stands now. Per class: `runs`, `passes`, `fails`, `rate = fails / runs`, `clean` (the newest nights in a row that passed), `kind` (`flaky`, `red`, `fixed`, `known`, `clean`), `strip` (`.` pass, `k` only a quarantined case failed, `F`, `-` skipped or absent) and `history` (one result word per night). A class missing from a night that has results is absent, neither a pass nor a fail; a night with no results is no entry and its id is in `no_results`. Without `--json` it prints the script's table (only classes that did not always pass, unless `--all`). Exit 1 when a run could not be read. A cold cache downloads each night's artifacts one by one, so the first read of a repo can take minutes; the hub cache keeps them. The Infra -> Tests view reads this JSON, and the flake figure of `flake.json` stays the per-case score above; the script goes in ar-6250.

Differences from the script: it read `summary.txt`, which also says `UNCONFIRMED` and `NOT RUN` (`?`); the results carry no line for such a class, so it is absent here. Only the workflows a repo declares in `testWorkflows` are lanes, so the playground's multi lanes are not read until they are declared.

## Troubleshooting

| Symptom | Cause and fix |
|---|---|
| The ledger stops growing | Read `journalctl --user -u schedules-sync`: the summary line and each fetch or write error are there. A missing binary (the unit's `-` hides it) means the link is absent: `cd ~/.dotfiles/.local/src/hub-core && cargo build --release && ln -sf "$PWD/target/release/hub-cases" ~/.local/bin/hub-cases` |
| A run says `refused: Unity results with no meta.json` | The artifact predates the playground's `meta.json` (phase 1). It is read only by a back-fill with `--bundle`; otherwise it stays marked `.refused` |
| A night has no rows and a `.infra` mark | A Unity run: over 10% of at least 20 classes failed (a bats run is never mass red): one infra event, deliberately no failure for any case. The mark's text says the count |
| A run has a `.none` mark but results exist | The mark is written 4 hours after the start. Delete the mark; the next pass reads it |
| `flake.json` is missing or its `generated_at` is over 36 h old | The score runs after each sync: read `journalctl --user -u schedules-sync` for `hub-cases:` errors (a bad regex in the cause table names the cause and the pattern). A missing binary: build and link it as in the first row. A node that holds no fleet lease never writes it |
| The Flake table is missing from Infra -> Tests | `flake.json` has no score of the picked repo (a missing file draws nothing): `hub-cases check stale` says why, then the rows above |
| `hub-cases flips` files nothing | Read its summary line in `journalctl --user -u schedules-sync`: a new repo only records; a case the quarantine holds files none; `skipped:` names a repo no project tracker covers; `stopped:` carries the `notes` exit (the daily cap, the intake gate) and the flip is retried next pass |
| Every case says `cause: null` | No cause table was read: `causes_from` is null. Clone the repo here, or name the file with `flakeCauses` on its tracker |
| `still to read` stays above 0 | The cap or the time budget stopped the pass; the next passes drain it, newest first |

# Per-case test ledger

One row per execution of a test case, read once from every finished run of a repo's declared test workflow, so the flake score counts executions and not a run's verdict. Code: `hub_core::cases` (`.local/src/hub-core/src/cases.rs`) and its bin `hub-cases`; the reader of the artifacts is `hub_core::junit`.

## What is where

| Fact | Home |
|---|---|
| The ledger | `~/.local/state/ci/cases/<owner>_<repo>/<run>-<attempt>.tsv.gz` (`$HUB_CASES_DIR` moves it). Columns: `hub_core::cases::COLUMNS`, a `#` header first |
| A run with no rows | a mark beside where its file would be: `.infra` (mass red), `.refused` (an artifact it will not read), `.none` (no results: at once for a GitHub run, 4 hours after the start for a run of a repo with an `artifactStore`) |
| Which runs, which artifacts | the registry (`testWorkflows`, `testArtifacts` of the repo's tracker in the private `project-map.json`), the builds ledger for finished runs |
| What is left out as infra | the module doc of `cases.rs`; the mass-red share repeats the playground's `quarantine.py` `MAX_FAILED_SHARE` |
| Who runs it | `schedules-sync.service`: an `ExecStartPost=-` that runs `hub-cases ingest` after each sync on every machine, lease holder or not (the ledger and `flake.json` are each machine's own files, like the run ledger, so a peer's `hub-cases check` reads its own current score, not one frozen at its last tenure: ar-8391; `docs/operations/fleet-failover.md` "What every machine keeps"). The `-` keeps a failure from failing the sync; the summary and errors are in `journalctl --user -u schedules-sync` |
| Retention | rows and marks 90 days (`KEEP_DAYS`) |
| The score | `hub_core::flake` (`.local/src/hub-core/src/flake.rs`), the one home of the Wilson bound and the verdict rules; output `~/.local/state/ci/flake.json` (`$HUB_FLAKE_JSON` moves it): `{generated_at, repos: {OWNER/NAME: Score}}`. Readers (agent-web, `quarantine.py lift`, Sentinel) read it and never recompute |
| The cause table and the lift bound | the file the tracker's `flakeCauses` names (default `scripts/test/flake-causes.json`), read with `git show origin/main:<file>` in the repo's checkout (`flake::CAUSES_REF`), never its working tree, which may be on a branch or behind a move of the file (ar-11932): `causes`, `policy.liftBound.value` and `policy.gateFalseRedBudget`. The checkout's `origin/main` is as fresh as its last fetch. No checkout, or no file at `origin/main`: no cause is named and the bound is `DEFAULT_LIFT_BOUND` (5%); the score says so in `causes_from` and `lift_bound_from` |
| Who writes it | `schedules-sync.service`: `ExecStartPost=-hub-cases score --if-stale` after the ingest |

## Use

- `hub-cases ingest` reads the last 3 days of runs not yet in the ledger, newest first, at most 40 fetched and 240 seconds of wall time. Each run is read once; a run is done when it has a file or a mark. A rerun (attempt 2) is read as its own file, minus the rows an earlier attempt already holds.
- Every machine keeps its own ledger, so each reads a run once (steady state: only the runs since its last pass, so the fetches are a few per pass per machine; a new or long-off machine drains 3 days at 40 a pass) and each machine's back-fill below is its own. A machine with no checkout of a repo names no cause for it (`cause: null`), so two machines' tables can differ in cause only.
- Back-fill, once per machine after deploy: `hub-cases ingest --backfill --days 30 --bundle 'test-runs-*'`. It reads main's nightly and `Tests (all)` runs and the same-SHA proof runs, and for a run from before `meta.json` falls back to the old `test-runs-*` bundles, whose rows say `bundle` in `source` and carry the run's head, since no tested commit exists. Run it again to drain a backlog the cap stopped.
- Reading it: `hub_core::cases::files` and `read_file`; the flake score below is the one reader that counts.
- `hub-cases main-green --project NAME|--repo OWNER/NAME --by EPOCH FILE...` says whether each test file passes on main's own runs since its red was filed (the rule: the module doc of `main_green.rs`). agent-queue asks it for an item or `#after/` gate that waits on an open `#why/red-main` row naming a `.bats` file in its title or `goal:`: on a yes the wait is over with the row still open. For an item's `after:` the reason is `hold_cleared` in `kblab item show <slug> --json`; for a row's `#after/` gate `agent-queue gate after/<row>` prints it. A row that calls its test flaky waits for its close, since one pass does not end a flake. A merge queue run's pass does not count, so the wait ends with main's next run of the file; a queue failure, a full run without the file or a run with no results after main's pass keeps the wait until main passes it again.
- `gh run download` spends one API call per artifact, and a full dotfiles run has about 40. So the `gate` job of `tests.yml` uploads all of them again as one artifact, `junit.<attempt>`, and the reader takes that (2 calls); only a run without it is read artifact by artifact.
- GitHub reads go through the fleet `gh` wrapper and its REST reserve. When the wrapper defers (exit 75, whichever budget is spent), the pass leaves the rest of that owner's GitHub runs and says so; the next timer pass continues.

## The flake score

`hub-cases score [--repo NAME] [--case TEXT] [--class CLASS] [--since DAY] [--until DAY] [--json] [--out FILE] [--if-stale]` scores every case per arm (`normal`, `frame_ms=N`, `random-order`, `repeat`) and pooled. A bare `score` scores every repo and writes `flake.json`; any filter or `--out` prints and writes only what you name (`--until` is exclusive). `hub-cases causes` lists the cases with flake evidence or a break, worst first. `--if-stale` (the unit's form) leaves a whole `flake.json` alone when it is under an hour old, or under 6 h old with no ledger file or cause table changed since it was written (the key is in `flake.json.key`); a manual `score` always rescores.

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

## The flake table and the watches

- **The table.** Infra -> Tests, under the Quarantine: one row per scored case of the picked repo, worst first (`hub_core::flake_read`, read through an mtime cache because the file is about 16 MB). Columns: case, verdict, fails/runs, bound95, flips (an `o` after the count is an order flip), cause, patterns. Its footer is the gate's false-red line (7 days against the policy budget, 0.5%) and when the score was written. A file over 36 h old (`flake_read::FLAKE_STALE_SECS`) or one that does not parse shows its own red line. A missing file draws nothing. Page size: `PAGE_ROWS` `flake` in `layout.rs`.
- **Watches.** `hub-cases check false-red` and `hub-cases check stale` print each problem a line and exit 1 on any. Sentinel runs them as `~/.agent/watches/flake-false-red.yaml` and `flake-json-stale.yaml`.
  - `false-red`: the window's rate is over its budget. It prints a `RED` line with the rate, then one for each class that went red in the window's false-red runs, with its count and newest run, so a watch quarantine holds until a class it was not taken on goes red. A file scored before the window existed reads OK until the next score; `stale` covers a stopped scorer.
  - `stale`: the file is missing, unreadable or over 36 h old (an unreadable file trips both, a missing one only `stale`).
  - A flaky case gets no row of its own: a `flake-false-red` trip files one row for the repo, and that row's work is the cause and quarantine pass its action names (the quarantine's owner row and expiry: `~/.local/src/docs/ci.md`, "Red handling").

## Per-class history

`hub-cases class-history --repo NAME [--nights N] [--all] [--class CLASS] [--json]` (`--project` is `--repo`; `NAME` is a slug, a repo name or a project) is the one home of the per-class pass history and flake rate (`hub_core::class_history`), the numbers unity-core-playground's `scripts/test/class-history.py` printed. It reads the results of each declared workflow's newest `N` (14) nightly runs on `main` (event `schedule` or `workflow_dispatch`, no `, all red` title) through `junit::load`. The ledger is not read: a night it marked `.infra` still counts here, flagged `infra` on the night. Quarantined failures are marked as the Tests tab marks them, by the quarantine as it stands now. Per class: `runs`, `passes`, `fails`, `rate = fails / runs`, `clean` (the newest nights in a row that passed), `kind` (`flaky`, `red`, `fixed`, `known`, `clean`), `strip` (`.` pass, `k` only a quarantined case failed, `F`, `-` skipped or absent) and `history` (one result word per night). A class missing from a night that has results is absent, neither a pass nor a fail; a night with no results is no entry and its id is in `no_results`. Without `--json` it prints the script's table (only classes that did not always pass, unless `--all`). Exit 1 when a run could not be read. A cold cache downloads each night's artifacts one by one, so the first read of a repo can take minutes; the hub cache keeps them. The Infra -> Tests view reads this JSON, and the flake figure of `flake.json` stays the per-case score above; the script goes in ar-6250.

Differences from the script: it read `summary.txt`, which also says `UNCONFIRMED` and `NOT RUN` (`?`); the results carry no line for such a class, so it is absent here. Only the workflows a repo declares in `testWorkflows` are lanes, so the playground's multi lanes are not read until they are declared.

## Troubleshooting

| Symptom | Cause and fix |
|---|---|
| The ledger stops growing | Read `journalctl --user -u schedules-sync`: the summary line and each fetch or write error are there. A missing binary (the unit's `-` hides it) means the link is absent: `cd ~/.dotfiles/.local/src/hub-core && cargo build --release && ln -sf "$PWD/target/release/hub-cases" ~/.local/bin/hub-cases` |
| A run says `refused: Unity results with no meta.json` | The artifact predates the playground's `meta.json` (phase 1). It is read only by a back-fill with `--bundle`; otherwise it stays marked `.refused` |
| A night has no rows and a `.infra` mark | A Unity run: over 10% of at least 20 classes failed (a bats run is never mass red): one infra event, deliberately no failure for any case. The mark's text says the count |
| A run has a `.none` mark but results exist | A store run's last put came over 4 hours after the start, or a GitHub run's uploads failed and were made again by hand. A mark names the globs asked for, so a corrected `testArtifacts` is read again by itself. Otherwise delete the mark; the next pass reads it |
| `flake.json` is missing or its `generated_at` is over 36 h old | The score runs after each sync: read `journalctl --user -u schedules-sync` for `hub-cases:` errors (a bad regex in the cause table names the cause and the pattern). A missing binary: build and link it as in the first row. Every machine scores after its own sync, so a file that stays old on one machine means that machine's `schedules-sync` or `hub-cases` fails there (its journal), not that it lacks the lease |
| The Flake table is missing from Infra -> Tests | `flake.json` has no score of the picked repo (a missing file draws nothing): `hub-cases check stale` says why, then the rows above |
| Every case says `cause: null` | No cause table was read: `causes_from` is null, and `journalctl --user -u schedules-sync` has a `hub-cases: <repo>:` line saying why. No checkout: clone the repo here. `git show origin/main:<file> ... exited 128`: the checkout's `origin/main` predates the file, so `git -C <checkout> fetch origin`, or the tracker's `flakeCauses` names the wrong file |
| `still to read` stays above 0 | The cap or the time budget stopped the pass; the next passes drain it, newest first |
| An item still waits on a red-test row whose test is green again | `agent-queue gate after/<row>` says what it reads. The row's title needs `#why/red-main` and its title or `goal:` must name the `.bats` file, with no `flaky` in either; `hub-cases main-green --project <project> --from <epoch the filing day starts> --by <epoch it ends> <file>` prints why not (an item, filed at a known time: that time as `--by` alone). An answer stands 10 minutes, and a run is in the ledger only after the next `schedules-sync` |

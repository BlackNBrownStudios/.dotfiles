# Trainee and direct runs, rollup, replays

The model ladder: a cheaper harness and model earns work by its record. Trainee runs are reviewed before they land; direct runs land on green checks alone. Model-lane owns the scores (`model-lane score`, `model-lane report`); dispatch owns the starts. Code: `src/dispatch/trainee*.rs`, `direct.rs`, `ladder.rs`, `gateway.rs`, `rollup*.rs`; tests: `tests/unit/fleet_dispatch/fleet_dispatch_run_trainee*.bats` and `fleet_dispatch_start_harness.bats`.

## Who a trainee takes

- A queued row is offered first to the `trainee:` candidates in `lanes.yaml` when it is in a size band of `trainee: sizes` and either at a tier in `trainee: tiers` (default tier 1) or a tier-3 row the cleanup verdict accepts whose slug's cksum is a multiple of `tier3_share`; its kind opens a PR (not a plan, verify or review item); it has no model of its own and no ladder run before.
- One model per harness gets it: of its pairs short of the promotion bar's sample in the row's class, the one with the most rated runs, so one pair reaches the bar.
- Each harness is bound by its `projects` allowlist, its source's room (`kblab acct room --source`) and `max_waiting` waiting diffs (2 when unset). An approved diff waiting on CI holds no place.
- A trainee's provider is a free key, so the public check (`public_why` in `trainee_gate.rs`) refuses a row whose repo is not in `DISPATCH_TRAINEE_REPOS`, whose words match that repo's `.githooks/sensitive-tokens.txt`, or that names a file the repo does not track. In a repo with a Cargo.toml or package.json it also refuses a row that names no file the sandbox can work (markdown, or shell and bats outside a cargo or npm tree), because the gateway sandbox builds no cargo or npm. `trainee-review` rejects a diff that touches such a file.
- The run is stamped `trainee: <harness>:<model>`, logs under lane `trainee`, and cannot commit. Its tail, `fleet-dispatch direct-land <slug> --rc <exit>` outside the sandbox, commits the diff and opens a PR, which the land rule `unproven` holds on a validate item until a second agent passes it. A run that left no diff is a reject.

## The trainee floor

The floor runs each pass, past full run units. Its gate is `floor_gate` on the trainee's own resources (`TRAINEE_GATE=1`): the `dispatch` hold and, while the cluster reads red, the gateway; never the Claude accounts or this machine's load. Why: a trainee spends its own source, and placement judges the load of the host it lands on.

- First it starts a trainee PR's queued lander or fix-ci item (`trainee_land_start`). Only one trainee review, batch or lander, runs at a time.
- It files and starts one `trainee-batch-<stamp>` review item (`--from trainee`, tags `trainee-review trainee-batch`, claude on the `reviewer` lane's model, or `reviewer_fallback` while no Claude account has room) once `review_batch` diffs wait, a trainee holds its `max_waiting`, or the oldest has waited `DISPATCH_TRAINEE_REVIEW_HOURS` (6). The review records `kblab item set <slug> review_fix=none|small` before it lands each diff.
- Then each trainee harness with a free slot, oldest last start first, starts the first queued row it takes, else promotes and starts the top open agent-board row it takes, one board row a harness a pass.
- A waiting row whose fix already landed on origin/main (a squash commit whose subject is the row's title, 5 words or more) is dropped as done before a batch counts it (`trainee_drop_landed`).
- Each pass that starts no trainee run says why in the journal (`journalctl --user -t fleet-dispatch`) and in `trainee-floor.jsonl` in the dispatch store, a line when a host's cause changes or a UTC day starts. `candidates: []` turns the floor off.
- A harness with a slot and no row it takes is marked dry in `trainee-dry`; `starved` prints each one dry past an hour.
- `fleet-dispatch trainee-pool [--json]` prints the rows the floor reads, how many a trainee takes, how many each refusal turns away, the floor's gate now, and per source its slots, busy count and the next row each harness takes.

## Rejects

- The review lands each row with `kblab land merge <N> --item <slug>` or runs `fleet-dispatch trainee-reject <slug> --why "<why>"`, which sends the row back to the queue on claude as a redo on the trainee's run.
- A run that left no diff is a reject unless it wrote `already-fixed` or `blocked` on the first line of `.no-diff` in its worktree: then `trainee-reject --cause already-fixed|blocked` files the run unrated, no miss for the model.
- A run that ended for a reason outside the model (`UNRATED_ENDS` in `.local/lib/end-reasons.conf`: refused, limit, provider, cut and the like) goes back through `trainee-reject --end <reason>`, filed unrated, never a redo.

## Direct runs

- Once `model-lane score` promotes a trainee pair for a class, the verdict lists it in `direct` for that class. Route takes it for any tier-1 row of the class that opens a PR, any size, never one a ladder run took before, inside its source's room and `max_waiting` (`direct_why`).
- The run is stamped `direct: <harness>:<model>` and logs under lane `trainee`, so the pair keeps one record.
- Its tail, `fleet-dispatch direct-land <slug> --rc <exit>` (`direct.rs`), lands nothing from a run that exited non-zero, left no diff, touched hook or CI paths (`GUARDED` in `direct.rs`, plus `core.hooksPath`), or that the deployed pre-commit refuses. Otherwise it commits, pushes with hooks off (a hook the tree reaches would run the run's own code), opens the PR (`Item:`, `Task:`, `Direct run:` lines) and runs `kblab land merge <N> --item <slug> --ran-checks`, which merges on checks that ran green with no review.
- Any failure closes the PR and sends the row back on claude as a redo.

## Replays

- A sandboxed gateway run's tail (trainee or direct) runs only after `fleet-dispatch run-oomed <slug> <since>` on the machine that ran it finds no OOM kill (`replay` in `gateway.rs`). A killed run stays running; reap requeues it with `oom:` and `wt archive` keeps the half diff.
- After its tail the run leaves its pane open as a replay: it tags the tmux session `@headless <slug>` and opens `opencode --standalone --session <sid>` on the run's transcript. agent-core reads it as `done`, its row from `AGENT_RUN_PAIR` and `fleet-dispatch run-result <slug>`, and fleet-sessions buckets it DONE with the close step `headless`.
- `start` records the replay in `replay/<slug>@<session>` under the dispatch state dir; reap (`reap_replays`) closes it with `tmux-close` once its item is no longer running, waiting or in review on it.

## Standing fix pass: `fleet-dispatch rollup`

`fleet-dispatch rollup [--dry]`, a nightly-measure step, groups the last `DISPATCH_ROLLUP_DAYS` (7) of runs that did not land by cause and files one row on the agent-runtime board, under the `#of/ar-4724` epic, for each cause seen `DISPATCH_ROLLUP_MIN` (3) times. It files rows and patches nothing.

- Inputs: trainee rejects in model-lane's run log (`fix(trainee):` rows); done items of any harness whose agent-queue `outcome` is `failed` or `no-pr`, by `end_reason` (`fix(runs):` rows); model-lane demotes and retirements in `demotions.jsonl` no later promote undid (`fix(model-lane):` rows, one event is enough).
- Each row carries `rollup:<kind>:<hash of the cause>`, so a later night joins the open row with that cause. `~/.agent/dispatch/rollup.tsv` stamps counted events.
- A row whose cause has no event left in the window retires from the board; a row in hand stays.
- Outcome: WORKED when it filed or joined a row, NOOP when no cause reached the bar or the board's daily cap held every row, FAILED with the reason. `--dry` declares none.

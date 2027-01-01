# How CI works

Findings beyond this doc: `kblab knowledge show core/ops/ci`.

The one home for CI doctrine across every repo the fleet works in. A repo's own CI doc holds its specifics and links here, never restating a rule. The global rule "A merge gate finishes in minutes" (`~/.claude/CLAUDE.md`) is the invariant core of this page.

## Tiers

- A suite whose whole run fits the gate budget (10 minutes at the shards the repo can afford) gets no picker: a PR runs one fixed set written in the workflow, and the merge queue runs every test once on the merged tree (dotfiles: `.github/workflows/tests.yml` header; `tests/unit/ci_gate.bats`).
- A suite that cannot fit runs what the change can affect plus a small broad set on a PR (platform `.github/actions/affected`).
- A picker fails open: a lookup failure, a root config change or a harness change runs everything, and the job summary says which. Why: a picker that fails closed reports green on work it never ran.
- A picker that misses a dependency is taught that dependency, with a test; the gate is never widened. Why: each widening grows the gate back to the full suite.
- Every push to main, or a scheduled run on main, runs the full suite, and no run covers more than about 20 merges (dotfiles: every three hours; others nightly). Why: a red over 150 commits names none of them.
- A red on main stops the line: find the PR that broke it and land the fix or a revert before your own work.

## Budgets

- Each repo declares a p90 wall budget for its PR gate (the table below); the fleet default is 10 minutes. Why: "minutes" without a number cannot be checked.
- A job's `timeout-minutes` is a hang guard above that job's own p99, about 2 times its p90, never a lever: a slow run or a re-set gate budget never raises it. Why: a generous timeout lets a hung job hold a runner for hours.
- A gate that queues or runs past about an hour is a CI bug: report it and fix it, never reroute or restart it.
- A budget is re-set from the highest of its watch's hourly readings over a week of normal load, rounded up to the half minute, never from one reading. Why: one reading sits inside the normal swing.
- Every budget has an alert that fires when p90 over the last N runs passes it. Why: a budget nobody watches erodes.

## Speed levers, in this order

1. Pick less: affected-only, and skip heavy jobs on a docs-only change. Why: the cheapest minute is one not run.
2. Cut fixed per-job cost before adding shards. Why: each shard pays setup again.
3. Run cheap work first: before the push, then with a draft tier. Every repo commits a `.githooks/pre-push` (the table's Has column; dispatcher: `docs/operations/git-hooks.md`) that runs the offline checks picked by changed path, with lint tools pinned in one file the hook and CI both read, chains `git lfs pre-push "$@"` where the repo uses LFS, and stays under about 10 seconds; CI reruns them as the authority. `.claude/hooks/skip-guard.py` denies `--no-verify`, a moved `core.hooksPath` and a direct push to a default branch. In CI the expensive tier starts only on a PR ready for review.
4. Build each program once a run and pass the binary on, under one build identity (version, target, flags), and run each test file once a run. Why: a build per shard multiplies the slowest step.
5. Shard in a fixed order, every n-th file by name; weigh shards only when the slowest one passes the budget, and then from the last main run, never a hand table. Why: a committed weights file drifts.
6. Only then add runners or slots, with a measured before and after. Why: capacity costs every month and hides the first five problems.

- Test logic in the program's own language, and the command line in a few shell cases a verb: `tests/lint-port-ratchet.py` rule 4 fails a dotfiles PR that raises a Rust tool's bats case count, and rule 5 one that deletes bash or Python and adds Rust over the `size` bar (`.config/port-ratchet/ratio.conf`). Why: a bats case starts bash and a stub tree for each check.
- Test code follows the copy rule: a helper two test files need lives in `tests/helpers/` or the suite's `common.bash` (`shape-grow`, `.config/shape-grow/copy.conf`).
- Every lever ranks deletion first: a change that removes a step, knob or duplicate beats one that adds.

## Gate correctness

- One aggregate check is the required one, and it goes red on missing work: a missing shard, missing results, or a job that skipped when expected (dotfiles `tests.yml` `gate`).
- A PR that changes `.github/workflows` merges only past a second agent's review for a leaked secret or a widened grant (agent-land `workflow_gate`, `validate_gate`); no workflow PR waits on the human.
- gate-guard (`.github/workflows/gate-guard.yml`, rules in `.local/bin/gate-guard`) reports a PR that loosens a gate and passes it: an edit to a file `.github/gate-files` lists, a raised baseline or threshold, a dropped job, an added `continue-on-error`, or fewer tests, skips or assertions in the test files it touches. `--hold` turns back on the human's `gate-change` label requirement. Other repos call it on `pull_request_target`, so it runs from the base branch; `gate-guard report` lists a week's gate changes.
- A `gate-change` PR, and one tier-3 item in ten, merges only on a second agent's success `review` status (agent-land `validate_gate`); skip-guard denies an agent the label and the status.
- gate-guard's docs check fails a PR that changes a path `.github/doc-map` lists while that line's doc is unchanged. Pass it by updating the doc or by a PR body line `Docs: none, <why>`. The map is read at the merge base, and a repo with no map passes. Why: no gate checked docs, so they went stale.
- Cancel a superseded run of your own PR only, never another PR's run, a run on main, or a gate whose test job has started (`gh run cancel` needs its marker: gh-workflows `metadata.replaces`, `.claude/hooks/hand_methods.py`). Tool cancels: `fleet-shepherd sweep-cancel` and `ghost-runs`, `claude-acct park --cancel-ci`. Why: a started gate's shards are lost.
- A new push cancels its branch's older runs of every workflow, except on main (`concurrency` off main; a `pull_request_target` workflow groups by PR number). A main-only workflow and a merge queue run never cancel. (`tests/unit/ci_gate.bats`).
- GitHub neither cancels nor signals a queue run whose entry or group it dropped, so `queue-guard`, the first job of every dotfiles queue run, cancels each `merge_group` run whose queue ref is gone (rules: its comments in `tests.yml`).
- Tests are judged by the faults they catch: a mutation run (`tests/mutants.sh`, `.github/workflows/mutants.yml`) runs nightly and by hand on a branch, never on the merge path, red when no test notices any break in a function; a port PR shows its result.
- Test the SHA you name: a green on an older commit does not carry past a change it depends on.
- Gates never poll with `gh run watch`; share one cached run list per machine. Why: per-gate polling spent the fleet's API limit.
- On a GitHub base with a merge queue the queue tests the combined tree and merges it, and nothing merges `main` into a branch except to resolve a conflict. Only the human changes dotfiles' `merge_queue` rule (the table below). Stuck queue: [docs/operations/merge-queue.md](../../../docs/operations/merge-queue.md).
- `queue-guard` fails a dotfiles queue run on a fork head, and `fast`, `ui`, `rust`, `notes` and `lint` fail at their first step once the group's ref is gone. A cut shard reads red. In a queue run the first red `fast` shard cancels the others. Why: the entries behind it wait for the gate.
- agent-land on a queue base merges nothing up, enqueues with `gh pr merge --auto`, waits until merged or removed, and while main reads red on one test holds PRs that do not touch it (`red_main_gate`). Behaviour: `.local/src/fleet/src/land/usage.txt`.

  | Ruleset key | Value | Why | Change it when |
  | --- | --- | --- | --- |
  | `merge_method` | SQUASH | one-commit revert | - |
  | `grouping_strategy` | ALLGREEN | the queue run is a PR's only full suite | never for a flaky test |
  | `max_entries_to_build` | 5 | green p90 well under the timeout | green p90 nears the timeout |
  | `max_entries_to_merge`, `min_entries_to_merge`, `min_entries_to_merge_wait_minutes` | 5, 1, 0 | a green PR waits for no other | a merge starts a slow deploy |
  | `check_response_timeout_minutes` | 60 | only a stuck run reaches it | - |

  A jump to the front or a forced merge rebuilds every group in flight, so it is only for the fix or revert that gets `main` green, batched in one `kblab land unjam`.
- A base with no queue (Forgejo; private GitHub repos) keeps agent-land's catch-up: a green head lands behind a moved base unless the move touches its lines within `HUNK_NEAR` (`base_touches_head`), which is merged up and re-run (`.local/src/fleet/src/land/run/base/catchup.rs`, `moves.rs`). A guard cut is a red, never a pass.
- A Forgejo PR run checks out the head alone, so a check against another repo's main merges its base in first (`tests/pr-merge-base.sh`).
- JSON that grows with a store, log or board reaches jq on stdin (`--slurpfile`, `--rawfile`), never `--argjson` or `--arg`; `--argjson` takes only a value that cannot pass one argv entry (128 KB), marked `# bounded: <why>` (rule 7 of `tests/lint.sh`, `tests/unit/lint_argjson.bats`). Why: past 128 KB the call fails, once as a silent no-op.

## Runners

- Only the human sets or deletes a repo variable: `release-guard.py` denies a session, so hand them the command. Why: every run reads it, with no PR to review it.
- A CI job's tools come from one image; a runner is docker plus a label, chosen once per workflow. No step installs a tool on the runner (apt, rustup, a setup action), and the runner is one YAML anchor every job references, except jobs that name GitHub-hosted (`runs-on: ubuntu-24.04`, dotfiles' fast shards among them) and the rust job, its lint part always hosted (`tests/unit/ci_gate.bats`). Other repos adopt it when they next touch CI.
- Apart from those, a run's runner comes from repo variables alone (`LINUX_RUNNER_LIGHT`, `LINUX_RUNNER_JOB_POD`, `LINUX_RUNNER_RUST`; unset, the job runs hosted). No count caps jobs on the home pool, and no label or priority picks a runner. A fork's PR always runs hosted, so a stranger's code never runs on the LAN.
- A merge queue run takes hosted runners for every job, `gate` included (`tests/unit/ci_gate.bats`). Why: a home cluster stop would stop every merge.
- A CI node leaves the pool by a home-config PR dropping it from `ci_hosts`; `kubectl cordon` is for a few hours only.
- A pool pod loads a shared image and never builds it: one job per run pushes it to the LAN registry ahead of the jobs that need it, and the rest only pull. A job that can skip the image does, and one whose whole run is in it takes it as its job container. A failed pull fails the job at once.
- A pool pod moves anything over about 100 MB through the LAN registry, never `actions/cache`; a hosted runner keeps `actions/cache` (`.github/actions/cargo-cache`, `test-image`, `fleet-bin`). Why: the Actions cache crosses the WAN and a stalled GET fails it.
- A pool job hands a binary to another pool job through the LAN registry, never as an artifact; an artifact hosted shards need is built on a hosted runner and copied into the registry after the merge (`main-fronts.yml`). Each transfer has its own measured `timeout-minutes` (`tests/unit/ci_tier_uploads.bats`). Why: a pool pod's upload crosses the home uplink.
- No test file weighs past about 220 s: split it (`<file>_part2.bats`, setup in `common.bash`) instead of adding shards.

## Rust advisories

`.github/workflows/advisories.yml` runs daily at 06:23 UTC and by hand with `gh workflow run advisories.yml --ref <branch>`. It loads the shared Rust CI image, whose `tests/Dockerfile` pins cargo-deny, and checks the workspace lockfile with `cargo deny --locked --all-features check advisories`. It fetches the current RustSec database on each run. There is no pull request or merge queue trigger, and `.config/ci/run-classes.toml` classes it maintenance.

Before checking the workspace, `tests/advisories.sh --self-test` must reject the deliberately vulnerable smallvec 0.6.13 lockfile with RUSTSEC-2021-0003. It reads metadata without compiling the fixture. A failed scan stays a failed workflow in the run ledger and follows the existing red handling below. For a red, read the advisory ID and affected dependency in the run log, update the dependency and lockfile in their owning crate, then dispatch the scan again. A database or registry fetch error also fails the run; its log distinguishes it from an advisory.

## Red handling

One decision list. Walk it top to bottom for every red.

1. Classify the red from its log and the same-commit history, never by rerunning it (`ci-cleanup` Reds buckets: infra, timeout, test, check, derived, pending).
2. A test red is fixed, its cause reverted, or quarantined with an owner, an expiry of at most two weeks, and a board row. Why: a quarantine without an expiry is permanent.
3. A hand rerun is allowed only for a red classified infra with evidence: the log shows a runner lost, a network error, a rate limit or a registry pull failure before the job's main work started, and the cause is filed on the board or queue first. A test assertion or a timeout inside the tests is never infra. Why: blanket reruns hide flakes until main is red every night.
4. No automatic retry, at the job or test level, except one registry transfer retried on a transient answer (5xx, timeout, reset) with a `::warning::` (the test-image pull, `containers/fleet-agent/push.sh`, `cargo-cache`, `tests/agent-web/tilecast-schema.sh`) and rule 5.
5. fleet-dispatch reruns a parked PR's failed jobs once per head, with no session, when every red is a runner cut (`infra_rerun` in `.local/src/fleet/src/dispatch/prreds.rs`, the cut lines in `.local/src/fleet/src/pr_ci.rs`, `tests/unit/pr_ci.bats`). A red that repeats on the rerun is a test red under rule 2.
6. Never raise a timeout or a ceiling to pass. Why: it moves the hang guard into the budget.

## Harness changes

- A change to the CI harness or the picker ships with a test and a negative control that proves the test can fail, and a fix ships a test that fails without it: dotfiles' `fail-before` job checks the fix PR's new or changed bats case fails on the merge base (`tests/fail-before.sh`; a notes-cli fix is proved by a Rust test). Why: a gate that cannot fail is not a gate.
- A gate that cannot enumerate its inputs fails rather than reporting clean.
- A cost or speed change is measured before and after with the same script and window, and that number replaces the plan's estimate (`ci-cleanup`, Cost step 5).

## Agents and pipeline security

Checked against primary sources on 2026-12-28.

- An agent gets a check it can run and read as pass or fail, and a rule it must not break is a hook or a gate, never prose alone ([Claude Code best practices](https://code.claude.com/docs/en/best-practices)).
- The session that wrote a change never judges it: a review this page asks for comes from a second agent ([Anthropic](https://www.anthropic.com/engineering/harness-design-long-running-apps)).
- A PR that drops, skips or loosens a test says why in its body, and its reviewer reads the test diff first. Why: models pass impossible tests by editing them ([ImpossibleBench](https://arxiv.org/html/2510.20270)).
- On a public repo an outside contributor's PR waits for approval before its workflows run, and the approver reads its `.github/` diff first. Why: a fork's PR runs its own workflow file ([secure use](https://docs.github.com/en/actions/reference/security/secure-use)).
- An outside action is pinned to a full commit SHA with its tag in a comment (`sha_pinning_required`; `gh api repos/<owner>/<action>/commits/<tag> -q .sha`). Why: a tag can move.
- A workflow's token is read-only by default; a job that writes asks for that one permission.

## Analysis

- A run's class, `kind`, cost and stamps come only from `.config/ci/run-classes.toml` via `schedules-sync`; a reader takes them from the ledger, never from a workflow name. Why: two name lists drift.
- Read PRs from `schedules-sync prs`, runs from `schedules-sync runs`, `ci-failures.py` and `ci-cost.py`; never sweep `gh api` live in a loop. A pass rate is `hub ci pass` (hub-core `builds::verdict`), never a second formula. Why: every session shares one API limit. <!-- skill-drift: ignore -->
- Quote only a number counted this session or read from a dated doc.

## Queue waits

- A shard, job-list or runner-capacity change is judged by `fleet-bench waits --from T --to T`, beside the same window before it.
- Pool (`home`) waits follow load from every repo, so only pool size moves them.

## Client bars

- A client's CI bar applies only in that client's repos. G2I: every test on the PR, no job over 45 minutes, nothing nightly (`~/.notes/employment/jobs/g2i/best-practices.md`, "Gate shape").

## Per-repo CI docs

| Repo | CI doc | PR gate budget (p90) | Gate shape | Budget alert | Has |
| --- | --- | --- | --- | --- | --- |
| unity-core-playground | `~/dev/bnb/games/engine/unity-core-playground/docs/operations/ci.md` | 15 min, `config/ci/ci-budgets.json` `tiers.gate` | affected classes on the pool, nightly every class | Sentinel `playground-gate-budget` | pre-push, gate-guard |
| platform | `~/dev/bnb/platform/docs/deployment/PIPELINES.md` | fleet default 10 | turbo affected plus draft tier, nightly full | none | pre-push, gate-guard |
| dotfiles | skill `shell-test-harness`, section 5 | 9.5 min of gate work (`schedules-sync work`, newest 150 PR runs); the three-hourly full run 95.5 min of bats shard time | fixed set on a PR, every file in the queue, full every three hours (`tests.yml` header) | Sentinel `dotfiles-gate-budget`, `dotfiles-full-run-budget`, `dotfiles-pool-queue`, `dotfiles-drift-sweep` | pre-push, gate-guard |
| unity-core | none | fleet default 10 | ruleset requires `Package declarations` | none | pre-push, gate-guard |
| unity-core-harness | none | fleet default 10 | ruleset requires `EditMode Tests` | none | pre-push |
| dotfiles-private | none | fleet default 10 | Forgejo-primary; requires `skill lint`, `ledger check` | none | pre-push, gate-guard |
| home-config | none | fleet default 10 | Forgejo-primary; requires `checks / *` | none | pre-push |
| personal-sites | none | fleet default 10 | Forgejo; requires `CI / Lint, typecheck, test, build (pull_request)` | none | pre-push |
| bnb-game-servers | none | fleet default 10 | Forgejo-primary; requires `go-test`, `copies` | none | none |
| binks-agent-orchestrator, crypto-indexer | none | fleet default 10 | no branch protection | none | none |
| dodginballs | archived | - | - | - | - |

A repo that adds a CI doc adds its row in the same PR. Rows without a doc were read on 2026-12-08; re-read the live ruleset before relying on one.

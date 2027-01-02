---
name: fix-ci
description: >-
  Fix a red CI run at its root cause (a PR's checks, a suite on main), or unjam a stuck merge queue. Use for "fix CI on this PR", "the checks are red", "fix the nightly", "main is red", "unjam the queue", "nothing is merging". Reds across runs: ci-cleanup.
argument-hint: "[pr | owner/repo#N]"
allowed-tools: [Bash, Read, Write, Edit, Glob, Grep, Task]
metadata:
  category: ops
  tags: [ci, github, pr]
  system: [ci]
  reviewed: "2026-12-23"
---

# fix-ci

Fix a red CI run: the failing checks on the current branch's PR, or a suite red on main. If the repo has a CI doc (`docs/operations/ci.md` or what its CLAUDE.md names), it wins over this file.

## Scope and triggers

- One PR's red checks: `/fix-ci <pr>`, or the current branch's PR with no argument. fleet-dispatch starts a session on it for a parked PR that went red.
- A suite red on main (unity-core-playground's `Tests (all)` nightly): the `playground-nightly` route starts this skill the hour the watch trips, or "fix the nightly", "main is red", a Nightly row on Home. Steps 2 to 6 apply to each cause; "A red on main" below adds the owner and rows.

Not for reds that recur across many runs or a whole CI cleanup pass - that is `ci-cleanup`. The human is here and wants to work through several: `fix`.

## Steps

1. Find the PR: the argument when given (`owner/repo#N` means `-R owner/repo` on every `gh` call below), else the current branch's (`gh pr view --json number,headRefOid --jq '[.number,.headRefOid]|@tsv'`). Then its red checks (`gh pr checks <pr>`).
2. Read the failure: `gh run view <run> --log-failed`. Diff it against the last green run of the same workflow on the base branch (`gh run list --workflow <wf> --branch <base> --status success -L 1`); a line both logs share is not the cause. A job that "lost communication with the server" or got "a shutdown signal" lost its runner, not its code: `ci-lost-runner <owner/repo> <red job ids>` names the machine and whether it rebooted while the job ran (agent-land prints the same on a red).
3. Check the base: if the same check is red on a clean `origin/<base>`, it still blocks this PR. Fix it, revert its cause, or quarantine it the way the repo's CI doc says, through its own PR. If that is beyond this session, file a board row naming the check and the base run, and stop. Never excuse it on this PR. A PR whose red is the base's alone stays on its own item: queue its landing `--after` the item that fixes the base (one-shot `references/landing.md`, "Blocked on another queue item"). When that fixer has no board row, the add is refused ("which has no board row"): hold this item on it instead, `kblab item set $AGENT_QUEUE_ITEM after=<fixer>`, and wind down (same section). On GitHub `own_parked_pr` then gives the parked PR no fix-ci try while the fixer is live and every check red on the PR is red on the base tip too (`stack_held`, ar-10115); a red of the PR's own still gets its tries, and a Forgejo PR gets them all the same, each ending at this step and counting against `DISPATCH_FIX_TRIES`. Never add it to that item's `pr:`: `kblab item set` refuses a PR whose body does not name the item on an `Item:` or `Task:` line, since a listed PR becomes that item's to land (bk-306).
4. Reproduce locally with the repo's own scripts (read `package.json`, `Makefile`, `scripts/`), fix the root cause, and rerun only what the change can affect.
5. Push, then wait on the run: `gh-run-wait <run-id>` on the new head's run (another repo's run: `GH_REPO=<owner/repo> gh-run-wait`, it takes no `-R`; after a rerun add `--attempt <n>`) (`gh run list --commit <sha>`), in the background past 10 minutes. Never `gh pr checks --watch` (denied: gh-workflows) and never a sleep loop. Landing waits on the checks itself (`agent-land`).
6. Two fix attempts at most. Still red: file a board row with the run URL and what you tried, and stop.

## A Forgejo repo (home-config, bnb-game-servers, .dotfiles-private)

A checkout is Forgejo-canonical when `fleet-forge canonical <checkout>` exits 0; its PR numbers are Forgejo's. `gh` cannot see these repos (`gh pr checks` and `gh run view` fail), and on one with a GitHub mirror (`.dotfiles-private`) `gh pr view -R` reads an unrelated PR under the same number (ar-11678). So steps 1, 2 and 5 use the Forgejo API; the token, `$API` (the repo-scoped form from its "Pull requests" block) and the PR routes are in `forgejo-ops`. Steps 3, 4 and 6 are unchanged.

- Checks: `curl -s -H "Authorization: token $(forgejo-token)" "$API/commits/<head sha>/statuses" | jq '.[] | {context, status, target_url}'` (one row per check; take the newest per `context`). The PR's head sha is `.head.sha` from `$API/pulls/<N>`.
- Runs: `$API/actions/runs?page=1&limit=20` gives `.workflow_runs[] | {index_in_repo, status, conclusion}`; `$API/actions/tasks?page=1&limit=20` lists recent jobs (status, head sha) and its ids identify tasks; use `index_in_repo` for run numbers. There is no `gh run list`.
- Step logs: `schedules-sync job-log <owner/repo> --run N --job K` (N is `index_in_repo`, K the 0-based job index) reads a public repo's. It cannot read a private repo's: it prints one sentence and exits 0, so read the text before parsing it. For a private repo use the server's log store, recipe in `forgejo-ops` "Actions / Workflows".
- Wait on the event: there is no `--watch`. Poll the statuses route above in one bounded loop until none is `pending`. `kblab land merge <N> --item <slug>` is the landing, not a watcher: it merges on green, so never run it mid-fix.

## A red on main

The repo's runbook owns the steps only it has: reading the run, naming the merge whose gate missed it, quarantine and the close (unity-core-playground: `docs/operations/nightly-red.md`). This skill owns the loop around them.

1. **Own it, once.** Grep the board for an open "fix(nightly)" row and the queue for a `nightly-` item (`kblab item list --state active | grep nightly-`). A live owner gets your findings and you stop. Else take the row (`kblab board start <project> --owner agent <id>`) and `kblab item add --running --priority urgent --from board:<project>:<id> --slug nightly-green-<id> "<task>"`.
2. **One row per cause** (content, code, multiplayer, host; row naming and `#urgent` per the runbook, never `#urgent` on the owner row): grep the board for the class or host and fold into the open row. One fix item per cause, pulled from its row by dispatch (`nightly-fix-<id>`; never a board-origin `kblab item add` of it, which writes no item).
3. **Prove each fix on its affected tests**, as the runbook says. The full proof is the next scheduled run on main: start no full run by hand (`Tests (all)`, `agentctl-playground-night`). On main, the runbook's quarantine deadline replaces step 6's "file and stop": a cause not fixed by it is quarantined with an owner and an expiry.
4. **Close the owner row** on the close item the owner files held for the next nightly (the runbook's last step), never on a merge: `kblab board done <project> --owner agent <owner row> --proof run:<id>`, then `agent-queue move nightly-green-<id> done --status ok --why "nightly green, no PR to land"`. A bare `kblab land merge <N>` closes only its own item, so the owner session lands each PR on an item of its own.

## Stuck merge queue

Nothing merges into a GitHub `main` that has a merge queue, or the human says "unjam the queue": follow the runbook, dotfiles `docs/operations/merge-queue.md`, in its order. One session leads (item `queue-unjam`) and the rest report to it; `kblab land unjam --repo <owner>/<repo>` reads what holds the queue; an agent forces one PR with `kblab land unjam <pr>` on the human's yes on its force ask, never a hand-written `gh api` call.

## Do NOT, to get green

- Rerun a test failure. A rerun is only for an infra fault the log names (runner lost, registry 5xx, rate limit), once per PR tip. A red of jobs cancelled at their timeout, or of failed jobs that ran no step (a runner lost before the job began), and nothing else is one. When the item's `rerun_tries:` names this head, dispatch already reran it (`own_parked_pr`), so a second cut is the code's, a hang; otherwise rerun it once yourself.
- Raise a timeout, add a retry, add a skip, or silence logged errors.
- Treat a red check as optional.

A test that is truly flaky goes into the repo's quarantine (owner plus expiry) per its CI doc, or gets fixed. Nothing else.

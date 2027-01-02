# A stuck merge queue

To see the queue: Flow > on a PR, on agent-web and the hub, lists each PR in merge order with its state, wait and GitHub's estimate (synced every 10 minutes, its age on the line). GitHub's own page is live.

What to do when PRs stop merging into `main` of a GitHub repo with a merge queue (here, dotfiles). One command does both halves: `kblab land unjam` reads what holds the queue, and with PR numbers it force-merges them on the human's yes: the y/N at their own terminal, or, for an agent naming one PR, their approve on that PR's force ask at its head.

## Steps

1. Settle which session leads. Look for a running `queue-unjam` item: `kblab item list --state active | grep queue-unjam`. If one runs, send its session what you know and stop there. Else take the lead: `kblab item add --running --priority urgent --project agent-runtime --slug queue-unjam "Unjam the dotfiles merge queue"`. Only the lead asks the human for a yes. Why: on 2026-12-22 about eight sessions each gave the human a different list.
2. `kblab land unjam --repo BlackNBrownStudios/.dotfiles` prints the queue's length, the last merge, the front build's jobs by what they wait on, and whether the bypass is on. Any session may run it.
3. Name the cause from the table below. Most causes are fixed without a forced merge, so take the third column first.
4. Pick the fewest PRs that clear it, usually the one that fixes the cause. Every forced merge moves `main`, so the queue starts its builds again. Force each with `kblab land unjam <pr>`, one PR a run. With no yes it posts the PR's force ask, saying what the PR lacks, and merges nothing; tell the human what the PR fixes. Once they approve it (phone, hub, or words in the chat relayed with `kblab ask answer <id> answer=approve by=human quote=<their words>`), run it again and it merges. A new push asks again.
5. Confirm it is over: a PR that nobody forced has merged through the queue, and the read says `bypass: off`. Until both hold, it is not fixed.
6. Close out: each forced PR's own session runs `kblab land merge <pr>`, which records the merge on its item. File the cause as a row if its fix has not landed, then close `queue-unjam`.

## Causes

| The read shows | Cause | Fix |
| --- | --- | --- |
| jobs waiting for a machine, none running | no free runner | find what holds the runners (home-config `apps/actions-runner-controller/README.md`); PRs that are not urgent can wait. A forced merge helps only when the PR itself gives runners back |
| the front build has failed jobs | the front PR is red on the combined tree | GitHub removes that PR and builds the rest again; dispatch starts a `fix-ci` session on its item at the next pass |
| the same job fails for one front PR after another | `main` is broken | land the fix or the revert; this is the case a forced merge is for |
| no job has been created | GitHub has not started the run | check for a GitHub Actions incident; with one open, `kblab land merge <pr> --outage` is the path |
| `bypass: ON` with nobody merging | a forced run was killed before it could close it | the human runs `kblab land unjam --close --repo BlackNBrownStudios/.dotfiles` |

## First in line

An urgent item's PR goes to the front of the queue and is still tested there. Nothing is asked and there is no flag: `kblab land merge` reads the item's `priority:`, and [priority.md](../../.local/src/docs/priority.md) says what may be urgent. The landing prints `merge: queued first (urgent)` and the item keeps `queued_first: <head>`.

- A PR that is queued already when its item turns urgent: run `kblab land merge <pr> --item <slug>` again. It takes the PR out and puts it back first. Another run moves nothing.
- It keeps its place when it is first already, when GitHub will not let it go (it is being merged), or while `main` reads red on a test the PR does not fix: at the front it would fail on that test.
- When GitHub refuses the jump, as it does while a required check is pending, the landing says so and queues the PR as any other.
- Each jump restarts the builds in flight, up to 5 PRs at about 15 minutes each. Why urgent stays rare: if most PRs jump, none is first.
- Two urgent PRs close together: GitHub does not document which goes first, and it is not measured yet.

## Who waits on a queued PR

Nobody. `kblab land merge` puts the PR in the queue and ends at exit 6 with its item in review. Dispatch's pass reads where the PR stands (`.local/src/fleet/src/dispatch/parked.rs`):

| The PR is | Dispatch does |
| --- | --- |
| in the queue | nothing |
| held, main is red on a test it does not fix | asks each pass whether main is still red, and lands it with no session once it is green; a fix pushed to the PR lands without the wait |
| merged | records it with no session: After deploy steps, item, board row, plan phase |
| dropped on failed checks | starts a `fix-ci` session once the window that landed it has closed; this head is never queued again |
| taken out by a person | leaves it parked, with a note, until a person runs `kblab land merge` |

A queued PR whose item does not close after it merged: `kblab item show <slug>` names the ask or the hold.

## Merge window

For when the human sits down to force-merge a batch (`/fix merge`). Steps 1, 5 and 6 above still apply: one session leads, it is over only when a PR nobody forced has merged, and then each forced PR is recorded and `queue-unjam` closed.

1. Sort **every** open PR; deletions are one group of six. List them with one `gh pr list --state open --limit 200 --json number,title,isDraft,mergeable,headRefOid` call and the queue's order with one `gh api graphql` call on `repository.mergeQueue(branch:"main").entries`; read their files with git (`git fetch origin pull/<pr>/head`). Never one `gh` call per PR: the budget is shared. Groups: ready in the queue, front first; ready but not queued; deletions; needs `--anyway`, with the reason; blocked by a conflict (`CONFLICTING` in the list, `UNMERGEABLE` in the queue); leave to the tests (large rewrites). A list that could not be read is said so, never shown as empty.
2. Preview the batch with `kblab land unjam <prs> --repo <owner>/<repo>`, which reads each PR and changes nothing when an agent runs it.
3. Trial-merge the batch in order, since the preview checks each PR alone and calls two that collide both `ready`. From a fresh `origin/main`, set `base` to it, then for each PR: fetch its head, `tree=$(git merge-tree --write-tree "$base" FETCH_HEAD)` (drop the PR when either command fails; exit 1 from `merge-tree` is a conflict), and `base=$(git commit-tree "$tree" -p "$base" -m trial)`.
4. Force the batch in that order, one PR a run as step 4 of Steps says, or the human runs it whole from their own terminal. Each forced merge restarts the queue's builds, so stop once the queue moves.
5. After it: confirm what merged, that the read says `bypass: off`, and that a PR nobody forced goes through.
6. Name the tests that failed the most queue runs (`~/.claude/skills/ci-cleanup/ci-failures.py`) as deletion candidates, each with what still covers it. The human decides.

## What the forced merge does

`kblab land unjam <pr>... --repo <owner>/<repo>` shows each PR and asks y/N once at the human's terminal. An agent's run names one PR and has no y/N: its yes is the human's approve on the force ask (an approval ask of its own, so a yes to the lander's merge ask, which merges in turn, never counts) of the queue item the PR's `Item:` line names, at the PR's current head, which also lets past what `--anyway` would. A judge's or another agent's answer is no yes. On a yes it opens the ruleset's bypass, takes each PR out of the queue (GitHub refuses to merge a queued PR), squash merges it at the head it showed, and closes the bypass. It closes it after a failure, Ctrl-C or a closed terminal too, and reads it back. It exits 0 only when every PR named was merged.

- A PR is skipped unless it is named as `--anyway <pr>` when its checks are red or unfinished, a check `main` requires has not passed, or its review failed. The same goes for a PR with no review status that is not in the queue: a landing queues a PR only after it has settled whether the PR needs a review.
- A PR that changes `.github/workflows`, `.github/actions` or `tests/` is always skipped, `--anyway` or not, until its own `tests.yml` run has passed the required check; a run by hand never counts for or against that. When CI itself is broken, revert the change that broke it: the revert runs the old CI, so its own check can pass. Why: #7129 was merged red on 2026-12-28 and no PR could merge for 96 minutes.
- Critical work (a changed path that matches a `Judge authority` name in the ask policy, such as `judge.rs`) whose head has no passed `review` status is skipped unless named as `--anyway <pr>` or approved by the human on its force ask, and either way the line before the yes names it. `kblab land merge <pr>` queues the review. When the policy cannot be read the run says so and holds nothing on it. Why: #7544 was forced on 2026-12-31 with only "no review status" shown, and the review then found a bug; a hard refusal (#8283) then blocked the human's own yes on #7915 the next day.
- Every PR needs a green full run on its exact head, or `--anyway`, whatever it changes: the merge skips the queue, where a PR otherwise gets the full suite. Start one with `gh workflow run tests.yml -R <owner>/<repo> --ref <branch>`; since 2026-12-17 a green one took 17 minutes at the median and 56 at p90. Use `--anyway` when that cannot pass or cannot wait: `main` has a second break, or the home runners are down. A PR's own run tests a small fixed set. Why: #7656 passed it, was merged past the queue on 2026-12-30 and broke the full suite, and almost nothing merged for three hours.
- A PR is also skipped unless named as `--anyway <pr>` when `main` took a commit after the PR's head was committed that changes a file the PR changes too: the two merge clean but were never built together, so merge `main` into its branch and let its checks run. Re-running its checks does not help: a re-run builds the same old base, which is why the head's commit time is the mark and not when the checks started. Each forced merge moves `main`, so this is asked again just before each merge of a batch. The moves come from GitHub's activity API, by when they landed. Why: #7645 went green at 11:47 on 2026-12-31, #7589 changed `planfile.rs` at 12:15, and the forced merge at 12:43 left `main` unable to compile for 28 minutes, so fleet-bench on the lease holder refused the newer bash with exit 3 (ar-13043).
- A draft, a conflict, a closed PR or a head that moved after it was shown is always skipped. So is a PR that merges a history from outside `main`, since a squash would drop that history: only `kblab land merge <pr>` lands it.
- It does not start while a bypass is already on, and `--close` asks before it removes a bypass this command did not add. Only the human's terminal runs `--close` or a batch.
- The bypass it opens covers pull request merges only (`bypass_mode: pull_request`), so while it is on nobody pushes straight to `main`.
- Before the y/N, and in an agent's output and the force ask it posts, one line says whether the queue is moving, what the forced merge throws away, and that it skips the test against the latest `main`. Only a merge the queue made itself counts as moving, within the last hour, and a queue whose front PR came in within the hour is not stuck. In both cases leave it alone: the forced merge restarts every build in flight. Why: on 2026-12-31 forcing #8017 restarted a front build with 44 jobs passed and 1 running, 2 minutes after the queue had merged a PR.

Why a yes for each PR at its head: every session uses the human's GitHub login, so an open bypass lets any of them merge past the tests. The yes names one PR at one commit, the bypass is open for seconds, and `unjam.rs` is a protected file (`.config/agent-ask/protected-files.md`).

## Troubleshooting

| Line | Meaning |
| --- | --- |
| `THE BYPASS MAY STILL BE ON` | GitHub refused the close or the read of it; run the `--close` line it prints |
| `NOT merged ... it is out of the queue now` | the PR left the queue and its merge failed; its session runs `kblab land merge <pr>` to put it back |
| `the bypass is already on` | another forced merge is running, or one was killed; if none is running, run the `--close` line it prints and start again |
| `waits on the human's yes on ask <id>` | the force ask is posted and unanswered; run it again once the human approves it |
| `names no queue item` | the PR's body has no `Item:` line, so no force ask can hold the yes; give it one, or the human runs it from their own terminal |
| `bypass: not read` | GitHub's answer left out who may bypass the ruleset, so look at the repo's Settings, Rules |
| watch `dotfiles-bypass-open` is red | the ruleset has had a bypass on two probes running: run the `--close` line unless someone is merging now |

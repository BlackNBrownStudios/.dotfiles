# A stuck merge queue

What to do when PRs stop merging into `main` of a GitHub repo with a merge queue (here, dotfiles). One command does both halves: `kblab land unjam` reads what holds the queue, and with PR numbers it force-merges them, from the human's own terminal only.

## Steps

1. Settle which session leads. Look for a running `queue-unjam` item: `kblab item list --state active | grep queue-unjam`. If one runs, send its session what you know and stop there. Else take the lead: `kblab item add --running --priority urgent --project agent-runtime --slug queue-unjam "Unjam the dotfiles merge queue"`. Only the lead sends the human anything to run. Why: on 2026-12-22 about eight sessions each gave the human a different list.
2. `kblab land unjam --repo BlackNBrownStudios/.dotfiles` prints the queue's length, the last merge, the front build's jobs by what they wait on, and whether the bypass is on. Any session may run it.
3. Name the cause from the table below. Most causes are fixed without a forced merge, so take the third column first.
4. Pick the fewest PRs that clear it, usually the one that fixes the cause. Every forced merge moves `main`, so the queue starts its builds again. Check them first: `kblab land unjam <pr> <pr>` shows an agent what is ready and what would be skipped, changes nothing, and prints the line to hand over.
5. Send the human that one line, with what each PR fixes and what is wrong with any named by `--anyway`. File the same as an ask (`fleet-asks`).
6. Confirm it is over: a PR that nobody forced has merged through the queue, and the read says `bypass: off`. Until both hold, it is not fixed.
7. Close out: each forced PR's own session runs `kblab land merge <pr>`, which records the merge on its item. File the cause as a row if its fix has not landed, then close `queue-unjam`.

## Causes

| The read shows | Cause | Fix |
| --- | --- | --- |
| jobs waiting for a machine, none running | no free runner | find what holds the runners (home-config `apps/actions-runner-controller/README.md`); PRs that are not urgent can wait. A forced merge helps only when the PR itself gives runners back |
| the front build has failed jobs | the front PR is red on the combined tree | GitHub removes that PR and builds the rest again; its session fixes it (`fix-ci`) |
| the same job fails for one front PR after another | `main` is broken | land the fix or the revert; this is the case a forced merge is for |
| no job has been created | GitHub has not started the run | check for a GitHub Actions incident; with one open, `kblab land merge <pr> --outage` is the path |
| `bypass: ON` with nobody merging | a forced run was killed before it could close it | the human runs `kblab land unjam --close --repo BlackNBrownStudios/.dotfiles` |

## What the forced merge does

`kblab land unjam <pr>... --repo <owner>/<repo>` shows each PR and asks y/N once. On a yes it opens the ruleset's bypass, takes each PR out of the queue (GitHub refuses to merge a queued PR), squash merges it at the head it showed, and closes the bypass. It closes it after a failure, Ctrl-C or a closed terminal too, and reads it back. It exits 0 only when every PR named was merged.

- A PR is skipped unless it is named as `--anyway <pr>` when its checks are red or unfinished, a check `main` requires has not passed, or its review failed. The same goes for a PR with no review status that is not in the queue: a landing queues a PR only after it has settled whether the PR needs a review.
- A PR that changes `.github/workflows`, `.github/actions` or `tests/` is always skipped, `--anyway` or not, until its required check has passed. When CI itself is broken, revert the change that broke it: the revert runs the old CI, so its own check can pass. Why: #7129 was merged red on 2026-12-28 and no PR could merge for 96 minutes.
- A draft, a conflict, a closed PR or a head that moved after it was shown is always skipped. So is a PR that merges a history from outside `main`, since a squash would drop that history: only `kblab land merge <pr>` lands it.
- It does not start while a bypass is already on, and `--close` asks before it removes a bypass this command did not add.
- The merge skips the test against the latest `main`. A bad one breaks `main` for every PR behind it.

Why the human's alone: every session uses the human's GitHub login, so an open bypass lets any of them merge past the tests.

## Troubleshooting

| Line | Meaning |
| --- | --- |
| `THE BYPASS MAY STILL BE ON` | GitHub refused the close or the read of it; run the `--close` line it prints |
| `NOT merged ... it is out of the queue now` | the PR left the queue and its merge failed; its session runs `kblab land merge <pr>` to put it back |
| `the bypass is already on` | another forced merge is running, or one was killed; if none is running, run the `--close` line it prints and start again |
| `bypass: not read` | GitHub's answer left out who may bypass the ruleset, so look at the repo's Settings, Rules |
| watch `dotfiles-bypass-open` is red | the ruleset has had a bypass on two probes running: run the `--close` line unless someone is merging now |

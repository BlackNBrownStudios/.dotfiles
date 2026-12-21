---
name: env-test
description: >-
  Put all my clean PRs on my personal test env: review and fix each, load, deploy, smoke, exercise, build a physical copy if hardware needs one. Use for "get my PRs on my env", "everything ready on <env>", "card for me to flash". No questions.
metadata:
  category: workstreams
  tags: [pull-requests, environments, testing, hardware]
  system: [any]
  reviewed: "2026-12-15"
---

# env-test

Take every open PR of mine from "pushed" to "running on my env, proven, with a physical copy in hand when hardware needs one". The repo already has a tool for each step. This skill chains those tools; it carries none of their commands.

## Scope and triggers

- "get all my PRs onto my env", "everything ready on kendev with latest develop", "have a card for me to flash", "full test pass on my env".
- Any repo, any machine: read the repo's own rules for the names.
- Not for landing PRs (the repo's merge rules own that) and not for prod.

## Rule zero: decide, do not ask

Every input comes from the work itself: the repo rules, the PRs, the env branch and the last artifact built for it. Do not ask which env, which PRs or which card profile. Pick, then say in the hand-off what you picked and why. Ask only when two readings would ship different things to hardware and nothing in the work separates them.

## Step 1 - resolve the repo's vocabulary

Read `AGENTS.md`, `AGENTS.local.md`, `CLAUDE.md` and the runbooks they link. Write down these six things, each with the file:line it came from:

| Name | Example (one repo) |
|---|---|
| base branch | `develop` |
| my env branch | `<handle>dev` |
| env loader (develop + PRs -> env branch) | a rebuild script and its runbook |
| deploy signal | the CI deploy workflow run for the pushed SHA |
| deployed-env smoke check | a smoke command that takes `--env` |
| physical artifact build (if any) | an SD card / image build runbook, its profiles, where builds must run |

If the repo has no env loader, rebuild the env by hand: check out the existing env branch, merge the base into it, then merge each PR head, and push (a fast-forward of the env tip). When the old env history must go, cut a new env branch name instead. Never force push. Never merge an old PR copy that is already on the env (that uses a stale base).

## Step 2 - scope

`git fetch`, then list my open PRs against the base (`gh pr list --author @me --base <base> --state open`), plus any PR the user named. Note each PR's draft state, head SHA, CI and whether it touches device/hardware paths. Fetch first: a stale ref is the most common wrong answer here.

## Step 3 - clean every PR (parallel, one subagent per PR)

Each PR gets the full loop. A PR is clean when all of these hold:

1. Synced with the base: merge, never rebase a pushed branch, never force.
2. Reviewed: run `/code-review` on the diff and pull every existing thread (`gh api repos/<o>/<r>/pulls/<n>/comments` plus the reviews). Merge both into one deduped list. Mark each item CONFIRMED, PLAUSIBLE or REFUTED with the reason.
3. Fixed: commit each CONFIRMED and PLAUSIBLE item. A REFUTED item gets a reply saying why. Reply in the item's own thread, never top-level.
4. Re-reviewed: review the final diff, not just the threads. A fix introduces the bug this misses.
5. CI green. It is never waived.

Drafts stay drafts unless the user asked for ready. Never merge. A PR that cannot be made clean is left out of the env and named in the hand-off with the reason.

## Step 4 - load the env

Run the env loader as a dry run first. Read its output: what each PR contributes, conflicts, duplicate migration numbers, and work that would leave the env. Fix a conflict on the PR (step 3), never on the env branch. Rescue env-only work onto a branch before you drop it. Then push.

## Step 5 - deploy

Find the deploy run for the pushed SHA and wait on it: `gh-run-wait <id>`, or on a work machine (`machine-role` prints `work`), which does not have it, `gh run watch` with that id and `--exit-status`. That is the signal. Never use a sleep. If it goes red, read the failed run's logs (`gh run view <id> --log-failed`), fix the root cause on the PR that caused it (step 3), then go back to step 4.

## Step 6 - prove it on the env

1. Run the repo's deployed-env smoke check against the env. An in-process or local smoke check proves nothing about a deployed env.
2. Exercise each PR's own change on the env through its real surface: API calls, the admin UI, the live check its PR body promises. Look for creds before asking: env vars, the repo's secret files, the cloud CLI session, the password manager CLI.
3. Add to each PR body the env, the SHA, what you hit and what you saw.

## Step 7 - physical copy (when any PR touches hardware)

1. Profile: choose from what the PRs need tested on hardware. When nothing narrows it, use the most recent build for this env in the build output dir.
2. Build exactly as the repo's build runbook says: the directory it must run in (often the main checkout on the env branch, never a worktree), the toolchain version, required flags (display mode, debug), and the target env. Never copy secrets or profiles into another place to make a build work.
3. Verify the artifact before you hand it over: the env it points at, the build's own verifier, the runtime sha inside it. Put the main checkout back on the branch it was on.
4. Give the flash steps from the runbook. After the flash, offer a screen watch (for example `provision-watch`) if this machine has one.

## Step 8 - hand-off

Reply with one table and no essay:

| PR | head | review | CI | on env | exercised |
|---|---|---|---|---|---|

Then add these lines: the env SHA and deploy run, the smoke result, the artifact path + sha + what it targets, PRs left out and why, and the hardware checks left for the human. Say plainly what was verified and what was not.

## Guardrails

- No prod writes, no merges, no un-drafting unless the user asked. The repo's human-approval tier still applies.
- Never force push, on any branch.
- The env branch is a merge target only. Nothing on it flows back into the base.
- Do not report done until the deploy is green and the smoke check has passed on the env.

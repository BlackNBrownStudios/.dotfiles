---
name: one-shot
description: >-
  Take one task to landed with no check-ins: worktree, final-pass, gate, PR, merge, queue record, wind-down. Use for "one shot this", "/one-shot <task>", "just ship this end to end". --pr-only stops at the PR.
metadata:
  category: workstreams
  tags: [delivery, landing, autonomy, session]
  system: [dispatch]
  reviewed: "2026-11-22"
  replaces:
    - writes: '~/.agent/plans/*.md'
      use: ~/.claude/plans/<slug>.md for a plan (a project's plan goes in ~/.agent/plans/<project>/); a PR body or a note is scratch, under /tmp
      why: the top of the plan store holds project folders only, so a file there trips chain-doctor_fail (ar-9974)
---

# one-shot

Carries one task the whole way: work, validation, PR, merge, queue record, wind-down, in a single run with no questions. It owns no procedure of its own. Each step points at the rule or skill that already owns it, so when that source changes this skill does not drift.

## Scope and triggers

Takes one task from description to landed and wound down with no check-ins; `--pr-only` stops once the PR is open. It stops only at the `go` hard gates (destructive, release, money, secrets, external sends) or after two failed fix attempts on a red gate. Differs from `/go all` (decision posture only, no delivery steps) and wind-down (only the session note and teardown).

- The user hands over one well-scoped task and wants it landed without being asked anything.
- The user wants the session to close itself once the work is merged.

Not for a pile of tasks (`fleet-queue`), a release (the system cuts it; `release` fixes and re-sends one), or landing a tree that is already dirty (`ingest-prs`, "Dirty working tree").

## Steps

On a work machine (`machine-role` prints `work`), the steps that use the fleet run as `references/job-mode.md` says; read it first.

1. **Posture.** Follow the `go` skill (`~/.claude/skills/go/SKILL.md`) in standing mode for the whole run: decide every reversible fork yourself, log each non-obvious one as `assumed: <X> because <Y>`, and stop only at its hard-stop boundary. Do not enter plan mode and wait: only a row held for review (a plan item `agentctl-inbox-plan` started) waits on approval, then keeps its approved plan file. Otherwise write a short plan to `~/.claude/plans/<slug>.md`, however small the task, ending in a `## Phases` checklist (one `- [ ] <task>` line for a one-step task), and proceed. Why: `fleet-sessions` and wind-down's step 0 read that file; with none the row reads CHAT and the session can never close itself.

   1a. **A plan with phases is a chain.** When the task is a whole plan with more than one open `- [ ]` phase, build none of it: file it with `agent-queue add --plan <plan> --dry-run`, then again without `--dry-run` (the `fleet-queue` skill, step 3), close this session's own item with `agent-queue move <slug> done --status ok --why "chain queued from <plan>, each phase its own item"`, and go to step 7. Each phase then starts in its own session, a later one filed as its own board row gated `#after/` the one before; a plan queued from another file turns this session's plan into a pointer at it, so the session reads finished. A brief that names one phase of a plan ("Phase 2 of the plan ...") is that one phase: do it from step 2 on.

2. **Preflight.** Read the project CLAUDE.md, especially any "working alongside other agents" and merge-gate sections. Then:
   - `git fetch`, `schedules-sync prs <owner/repo> --state open` (the PR store, up to 10 minutes behind: a PR opened minutes ago may be missing, and exit 1 or 3 means in-flight unknown), `git worktree list`. If another session already has this work in flight, build on it or stop and report. Do not start a second copy. If another item's merged PR already did the whole task (`agent-queue drop-evidence <slug>` leads, `gh pr list --state merged --search <words>` finds; read its diff, since `drop` checks only that it merged), close the item, once the bullet below gives you one, with `kblab item drop <slug> --done-by <owner>/<repo>#<N> --why "<what it did>"` and go to step 7; `agent-land` is for the item's own PR.
   - Cut a worktree off the remote tip per `~/.claude/CLAUDE.md` (`wt new`, or `git worktree add ~/.worktrees/<repo>-<slug> -b <branch> origin/<base>`). If the session already sits in a clean, current agent worktree, branch there instead.
   - The task's record is its agent-queue item, and only that. A session fleet-dispatch started already has one: `$AGENT_QUEUE_ITEM`. Otherwise add it as running, `kblab item add --running --project <project> --slug <slug> "<task>"` (it records this tmux session on any world, unless a manifest declares it, like `hub:dotfiles`; then it records none, and `--item` carries the landing); `<slug>` below is that item. When the task is a row already on the agent board, name it with `--row <id>`; otherwise `add` files the row. Either way the item closes it when it lands, so never write or close one by hand.

3. **Implement.** Build the right fix by `rigor` step 2, Design (`~/.claude/skills/rigor/SKILL.md`), whatever its size, matching the surrounding code, with nothing in the diff the task does not need. Send broad exploration to Explore subagents. Update the docs the project CLAUDE.md says a change of this kind must touch, and, in a repo with a `.github/doc-map`, the doc each changed path maps to: gate-guard's docs check fails the PR otherwise, unless its body has a line `Docs: none, <why>`. A task that is a bug (a `fix:` row, "X is broken"; a red goes by `fix-red` or `fix-ci`) runs `debug` steps 1 to 7 (`~/.claude/skills/debug/SKILL.md`) as this step. Its step 8 is steps 4 to 6 here, plus an `After deploy:` line (step 5) when the surface the bug showed on is live only after merge, and where it says to ask the human, step 7's blocked mode applies.

   3a. **Final pass.** Run `final-pass` on the diff (`~/.claude/skills/final-pass/SKILL.md`). It skips small or docs-only diffs on its own. It goes here, before Validate, so the gate checks its edits too.

4. **Validate.** A project with a gate script (its CLAUDE.md names it; unity-core-playground: `docs/operations/ci.md`, One change, start to finish, driven by `playground-headless-test`) runs it in step 6, once the PR is open. A repo with no gate script runs its lint, typecheck and tests now, before the PR. A red result goes back to step 3. If it is still red after two fix attempts, or the red also fails on a clean `origin/<base>`, do not land: send it with `notes ptask --owner agent add` (the outbox, then a board row) and go to step 7 in blocked mode.

5. **PR.** Re-fetch. On a GitHub base, being behind `origin/<base>` is not a reason to merge it: the PR run already tests the head merged with the base tip, and `agent-land` handles a moved base itself (on a base with a merge queue, the queue tests the merged tree and nothing is merged up). Merge `origin/<base>` only on a conflict: `gh pr view <N> --json mergeable --jq .mergeable` reads `CONFLICTING` (`UNKNOWN` right after a push: ask again), or `agent-land` said "merging it conflicts" (the signal on Forgejo, where `gh` does not apply). A pushed branch is never rebased, never force-pushed. Resolve it and re-run the affected part of step 4. A project whose gate-and-land command names its own catch-up rule (unity-core-playground's strict checks) keeps it. Stage by path, never `git add -A`. Push and `gh pr create` with: summary, the `assumed:` lines, the classes/checks run with their counts, the line `Item: <slug>` naming its queue item (without it, `agent-land` needs `--item <slug>`), and for an item promoted from a board row the `Task: <id>` line its brief names. Every body carries one `Removed:` line (Subtract First): in backticks, the functions, files or verbs this diff deletes, or `Removed: none, <why nothing could go>`; `kblab land merge` refuses a body without it, or one naming something the diff does not delete (`subtract gate`). `Removed: none` on a diff that adds a code file (not a test) also needs a `Cleanup:` line: `Cleanup: <row id> <old use>...`, an open `#high` row, not this PR's own, that names each old use left behind, or `Cleanup: none, <why there is no old path>`. A step that can run only once the change is live (a migration of live data, a restart) goes on its own `After deploy: <command>` line, never in a sentence: each line is one shell command (`agent-land`'s deploy-cmd gate refuses prose before the checks, naming the word; quote a word like `check` an argument needs), added when the PR merges as a `deploy-step` job that runs it in the repo's checkout on the tools host with no session as soon as that checkout holds the merge, the merge's after-merge items and the steps above it closed ok (it must exit non-zero on failure, which opens a session, and wait in its own command for a rollout it needs: `flux reconcile ... --with-source`, `kubectl rollout status`); one that also waits for a time or a day of data leads with its hold, `After deploy: at:<YYYY-MM-DDTHH:MM> <command>`. A step every merge to some paths needs goes in the repo's `.agent-land/after-merge` instead (`references/landing.md` "After-merge steps"). A tier-3 item (`fleet-dispatch item-tier <slug>` prints 3: harness projects and `tier3` items) also needs the `Review:` line of fix-red step 5, after `/code-review high`; `agent-land` refuses it without one. Follow the writing-style rules (ASCII, `de-ai-writing`). A project whose gate-and-land command opens the PR itself (unity-core-playground) gets the body file that command names instead.

6. **Gate and land.** `~/.claude/CLAUDE.md` gives standing authorization; do not ask. Run ONE command and act only on its result. It usually takes under 10 minutes (dotfiles checks: 2 to 7, 2026-11-22), so run it in the foreground with `timeout: 600000`; past the timeout the harness backgrounds it, so a slow landing still ends in one completion notice, never a second run. Start it in the background when the gate is unknown or runs past about 5 minutes (unity-core-playground's `gate-and-land.sh`).
   ```bash
   <the project's gate command> && kblab land merge <N> --item <slug> --plan ~/.claude/plans/<slug>.md --phase "<task>"
   ```
   `agent-land` waits for the PR's checks, merges the validated head, records the PR on the item and moves it to done, closes the board row when the item came from the board, and ticks the plan phase. With no gate script the command is `agent-land` alone. A project doc that gives its own gate-and-land command wins; add `--item --plan --phase` to its `agent-land`.
   - `landed #N`: go to step 7.
   - A red gate: back to step 3, commit, push, and start the same command. A call that ran past its timeout is not a red: it is in the background, so wait for its notice.
   - Exit 3: the base conflicts with the head (a base with a merge queue: the only exit 3, checked before the checks, again after them, and while the PR waits in the queue), or it moved during the checks. A clean move `agent-land` handles itself (it lands behind a base with no strict checks, or merges up, pushes, and lands once that head's checks are green when the move changes lines near the head's own), so exit 3 means a conflict or a hot file. On a conflict (see step 5), merge `origin/<base>` (unity-core-playground: `scripts/git/merge-main.sh`), resolve and push. On a hot file (its message says the base changed lines near the head's own and to merge and re-run once it settles) the merge is the one `agent-land` asks for. Then start the same command.
   - Exit 1 names the failed step. Fix it and re-run; a PR already merged skips straight to recording. "validate failed" is a second agent's fail verdict on a PR that waited on one (exit 5): the item is back in the queue with its findings, so wind down without `auto` and leave the fix to its next run.
   - Exit 5 (waits on a second agent's review, as every `.github/workflows` change does), 6 (handed off past the cache lifetime): nothing to wait on or re-run; wind down without `auto`. Each case's detail, one item with two PRs (the dotfiles split), and a Forgejo repo: `references/landing.md` "Landing exits and multi-PR items"; read it before acting on any of them.
   - A sheet row the human wrote for this work: also `kblab board done <project> "<row>" --proof pr:<N>`.
   - Work that can only run after a set time, a day of data or a night's log: land what is done and queue the rest, never `sleep`; read `references/landing.md` "Work that can only run later".
   - Work blocked on another queue item (one that fixes its red, or a PR that must land first): do not wait in this session; read `references/landing.md` "Blocked on another queue item".
   - Then do any post-land step the project's CLAUDE.md names (unity-core-playground has none). Wind-down releases the worktree.
   - **`--pr-only`**: drop the `agent-land` part and stop at the gate's result. Record the open PR on the item: `kblab item set <slug> pr=<owner>/<repo>#<N>; agent-queue move <slug> review` (`done --status ok` refuses an item whose PR has not merged). The item and any board row wait for the human's merge; `fleet-dispatch reap` then closes both on merge proof (a Forgejo PR: whoever merges it runs `kblab land merge <N> --item <slug>`, which merges and records it).

7. **Wind down.** Invoke the `wind-down` skill in its `auto` mode, so step 0's checks run. The note lists: the PR and merge commit, what was validated with counts, the `assumed:` tally, and anything left on the board.
   - **`--pr-only`**: the open PR is the end the human asked for, so invoke it without `auto`; step 0's finished check would read the open PR as unlanded and refuse.
   - **Blocked on another queue item**: invoke it without `auto`, as `--pr-only` does (`references/landing.md` "Blocked on another queue item").
   - **Blocked mode** (a red gate you cannot fix and no queue item fixes, or a hard gate with nothing else left to build): file it with `kblab ask add` first, then, when the item came from a board row, invoke it in `auto` mode as above; with no row, do not arm the teardown; read `references/landing.md` "Blocked mode".

## Do NOT

- Land on a red gate, a 0/0 count, or a branch `CONFLICTING` with its base. The gate is often the only check a PR gets.
- Run a repo's full slow suite when its CLAUDE.md says to run only the affected classes.
- Force-push, rebase a pushed branch, or `reset --soft` onto a moved base.
- Cross the `go` hard-stop boundary: no release tags or cuts (`release-guard.py` denies them; the system cuts), deploys, secrets or external sends, even though the rest of the run is autonomous.
- Wind down a blocked run before its ask is filed, or at all when its item has no board row. The ask is what shows the human the blocker and reopens this conversation on the answer.

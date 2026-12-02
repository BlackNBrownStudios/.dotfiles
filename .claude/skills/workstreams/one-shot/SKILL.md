---
name: one-shot
description: >-
  Take one task to landed with no check-ins: worktree, final-pass, gate, PR, merge, queue record, wind-down. Use for "one shot this", "/one-shot <task>", "just ship this end to end". --pr-only stops at the PR.
metadata:
  category: workstreams
  tags: [delivery, landing, autonomy, session]
  system: [dispatch]
  reviewed: "2026-11-22"
---

# one-shot

Carries one task the whole way: work, validation, PR, merge, queue record, wind-down, in a single run with no questions. It owns no procedure of its own. Each step points at the rule or skill that already owns it, so when that source changes this skill does not drift.

## Scope and triggers

Takes one task from description to landed and wound down with no check-ins; `--pr-only` stops once the PR is open. It stops only at the `go` hard gates (destructive, release, money, secrets, external sends) or after two failed fix attempts on a red gate. Differs from `/go all` (decision posture only, no delivery steps) and wind-down (only the session note and teardown).

- The user hands over one well-scoped task and wants it landed without being asked anything.
- The user wants the session to close itself once the work is merged.

Not for a pile of tasks (`fleet-queue`), a release (the system cuts it; `release` fixes and re-sends one), or landing a tree that is already dirty (`ingest-prs`, "Dirty working tree").

## Steps

1. **Posture.** Follow the `go` skill (`~/.claude/skills/go/SKILL.md`) in standing mode for the whole run: decide every reversible fork yourself, log each non-obvious one as `assumed: <X> because <Y>`, and stop only at its hard-stop boundary. Do not enter plan mode and wait: a dispatched one-shot of an unreviewed row writes its own short plan and never waits, and only a row held for review (a plan item `agentctl-inbox-plan` started) waits on approval; that session follows these steps once approved, keeping its approved plan file as the plan. Write a short plan to `~/.claude/plans/<slug>.md`, however small the task, ending in a `## Phases` checklist (one `- [ ] <task>` line when the task is one step), and proceed. That file is how `fleet-sessions` and wind-down's step 0 tell a finished run from an unfinished one: with no plan file the row reads CHAT, `finished` stays false, and the session can never close itself.

   1a. **A plan with phases is a chain.** When the task is a whole plan with more than one open `- [ ]` phase, build none of it: file it with `agent-queue add --plan <plan> --dry-run`, then again without `--dry-run` (the `fleet-queue` skill, step 3), close this session's own item with `agent-queue move <slug> done`, and go to step 7. A plan queued from another file turns this session's own plan into a pointer at it, so the session reads finished. Each phase then starts in its own session. A brief that names one phase of a plan ("Phase 2 of the plan ...") is that one phase: do it from step 2 on. From a dispatched session the add queues each open phase as its own item, every later one held on the one before by item `after:`, and dispatch starts each once the one before lands.

2. **Preflight.** Read the project CLAUDE.md, especially any "working alongside other agents" and merge-gate sections. Then:
   - `git fetch`, `schedules-sync prs <owner/repo> --state open` (the PR store, up to 10 minutes behind: a PR opened minutes ago may be missing, and exit 1 or 3 means in-flight unknown), `git worktree list`. If another session already has this work in flight, build on it or stop and report. Do not start a second copy.
   - Cut a worktree off the remote tip per `~/.claude/CLAUDE.md` (`wt new`, or `git worktree add ~/.worktrees/<repo>-<slug> -b <branch> origin/<base>`). If the session already sits in a clean, current agent worktree, branch there instead.
   - The task's record is its agent-queue item, and only that. A session fleet-dispatch started already has one: `$AGENT_QUEUE_ITEM`. Otherwise add it as running, `agent-queue add --running --project <project> --slug <slug> "<task>"` (it records this tmux session on any world, unless a manifest declares it, like `hub:dotfiles`; then it records none, and `--item` carries the landing); `<slug>` below is that item. When the task is a row already on the agent board, name it with `--row <id>`; otherwise `add` files the row. Either way the item closes it when it lands, so never write or close one by hand.

3. **Implement.** Make the smallest change that fully solves the task, matching the surrounding code. Send broad exploration to Explore subagents. Update the docs the project CLAUDE.md says a change of this kind must touch. A task that is a bug (a `fix:` row, a red, "X is broken") runs `debug` steps 1 to 8 (`~/.claude/skills/debug/SKILL.md`) as this step.

   3a. **Final pass.** Run `final-pass` on the diff (`~/.claude/skills/final-pass/SKILL.md`). It skips small or docs-only diffs on its own. It goes here, before Validate, so the gate checks its edits too.

4. **Validate.** A project with a gate script (its CLAUDE.md names it; unity-core-playground: `docs/operations/ci.md`, One change, start to finish, driven by `playground-headless-test`) runs it in step 6, once the PR is open. A repo with no gate script runs its lint, typecheck and tests now, before the PR. A red result goes back to step 3. If it is still red after two fix attempts, or the red also fails on a clean `origin/<base>`, do not land: send it with `notes ptask --agent add` (the outbox, then a board row) and go to step 7 in blocked mode.

5. **PR.** Re-fetch. If the branch is behind, `git merge origin/<base>` (a pushed branch is never rebased, never force-pushed) and re-run the affected part of step 4. Stage by path, never `git add -A`. Push and `gh pr create` with: summary, the `assumed:` lines, the classes/checks run with their counts, the line `Item: <slug>` naming its queue item (without it, `agent-land` takes the PR only with `--item <slug>`, since an item it finds on its own takes only a PR whose body names it or that it records), and for an item promoted from a board row the `Task: <id>` line its brief names. A step that can run only once the change is live (a migration of live data, a restart) goes on its own `After deploy: <command>` line, never in a sentence: `agent-land` adds each as an item when the PR merges. A step every merge to some paths needs (home-config: apply ansible) lives in the repo's own `.agent-land/after-merge` instead, one `<path>[,<path>...] <step>` a line, a path ending in `/` a directory: `agent-land` adds the step for a merge that changes one, unless that project already has it queued. A step with `{role}` adds one item per role directory the merge changed under a `roles/` path, carrying the command the repo's `.agent-land/role-targets` prints for that role (home-config: its hosts and tags), or one `all` item when it changed any other listed path, and an item still queued covers only the roles on its `Roles:` line. A tier-3 item (`fleet-dispatch item-tier <slug>` prints 3: harness projects and `tier3` items) also needs the `Review:` line of fix-red step 5, after `/code-review high`; `agent-land` refuses it without one. Follow the writing-style rules (ASCII, `de-ai-writing`). A project whose gate-and-land command opens the PR itself (unity-core-playground: its Checks reads the gate line from the body) gets the body file that command names instead.

6. **Gate and land.** `~/.claude/CLAUDE.md` gives standing authorization; do not ask. Run ONE command and act only on its result. Gate time plus checks plus a catch-up wait is usually under 10 minutes (dotfiles checks: 2 to 7 minutes over the last 40 merged PRs, 2026-11-22), so run it in the foreground with `timeout: 600000`: a start ack and a wake cost more than the wait, and past the timeout the harness moves the call to the background without stopping it, so a slow landing still ends in one completion notice, never a second run. Start it in the background from the first when the gate is unknown or runs past about 5 minutes (unity-core-playground's `gate-and-land.sh`).
   ```bash
   <the project's gate command> && agent-land <N> --item <slug> --plan ~/.claude/plans/<slug>.md --phase "<task>"
   ```
   `agent-land` waits for the PR's checks, merges the validated head, records the PR on the item and moves it to done, closes the board row when the item came from the board, and ticks the plan phase. With no gate script the command is `agent-land` alone. A project doc that gives its own gate-and-land command wins; add `--item --plan --phase` to its `agent-land`.
   - One item, two PRs (the dotfiles public and private split): one worktree per repo (step 2), both PR bodies carry `Item: <slug>`, and the ONE command (two waits can pass 10 minutes: start it in the background) lands either first with `--partial` (it refuses `--plan`/`--phase`) and the other with the full flags, each from its own checkout: `cd <wt-A> && agent-land <A> --repo <owner>/<repo-A> --item <slug> --partial && cd <wt-B> && agent-land <B> --repo <owner>/<repo-B> --item <slug> --plan <plan> --phase "<task>"`. Pipe it to `tail` only under `set -o pipefail`, or a refused first landing still runs the second. On a red, start the same command: a merged partial PR skips to recording.
   - A Forgejo repo (home-config, bnb-game-servers): `gh` cannot see its PRs, so open the PR through the `forgejo-ops` PR API; `agent-land` lands it the same way, through that API.
   - `landed #N`: go to step 7.
   - A red gate: back to step 3, commit, push, and start the same command. A call that ran past its timeout is not a red: it is in the background, so wait for its notice.
   - Exit 3: the branch was behind before the checks, or a base that moved during them does not merge cleanly (a clean one `agent-land` lands behind it on a base with no strict checks, or merges up, pushes, and lands once that head's checks are green when the move changes lines near the head's own). Merge `origin/<base>` (unity-core-playground: `scripts/git/merge-main.sh`), resolve, push, and start the same command. A Forgejo base still moving after its merged-up runs also exits 3, with nothing to resolve: start the same command again.
   - Exit 1 names the failed step. Fix it and re-run; a PR already merged skips straight to recording. "validate failed" is a second agent's fail verdict on a PR that waited on one (see exit 5): the item is back in the queue with its findings, so wind down without `auto` and leave the fix to its next run.
   - Exit 4: the item is stacked on an `after:` item's open PR that has not closed ok, so this PR does not merge before it. This is "Blocked on another queue item": its PR is open and gated, so queue the landing `--after` that item and wind down without `auto`.
   - Exit 5: the PR waits on a second agent's review, because its work is critical (its diff touches a policy.md "Judge authority" name, or it carries out a human-only ask), the human applied gate-guard's `gate-change` label, or it is the one tier-3 item in ten sampled for a fresh review. `agent-land` queued a validate item whose session reviews the PR, posts its verdict as the `review` commit status, and lands it on a pass. This is "Blocked on another queue item" with nothing to queue: wind down without `auto`.
   - Exit 6: `agent-land` waited on the PR's checks past the prompt cache's lifetime (`AGENT_LAND_HANDOFF_AFTER`, 40 minutes) and handed the item off to `review` awaiting that PR (`agent-queue handoff --await`), so this session does not wake after the cache lapsed. Wind down without `auto`: dispatch starts a lander or a fix-ci session when the checks finish, and it re-runs the landing from the note.
   - Exit 5 on a workflow PR: a routine `.github/workflows` change waits on a second agent's review, like critical work. Exit 7: the PR's workflow change touches `gate-guard.yml`, or a changed line names secrets, permissions, a write grant, the token or a privileged trigger (`WORKFLOW_HUMAN` in agent-land `lib/gates.sh`), which the human merges (`capabilities.md` `workflow-merge`): nothing merged, and `agent-land` parked the item in review with `pr_owner: human` (a `--partial`, done or multi-PR item it leaves as it is, naming the run that records the merge). File the merge as an ask (`agent-ask post`, a `capability: workflow-merge` line in `--context`, the PR named) and wind down without `auto`; once it merges, `agent-land <N>` or reap records it.
   - A sheet row the human wrote for this work: also `notes ptask <project> done "<row>" --proof pr:<N>`.
   - Work that can only run after a set time, a day of data or a night's log: land what is done and queue the rest, never `sleep`; read `references/landing.md` "Work that can only run later".
   - Work blocked on another queue item (one that fixes its red, or a PR that must land first): do not wait in this session; read `references/landing.md` "Blocked on another queue item".
   - Then do any post-land step the project's CLAUDE.md names (unity-core-playground has none). Wind-down releases the worktree.
   - **`--pr-only`**: drop the `agent-land` part and stop at the gate's result. Record the open PR on the item: `agent-queue set <slug> pr=<owner>/<repo>#<N>; agent-queue move <slug> review` (`done --status ok` refuses an item whose PR has not merged). The item and any board row wait for the human's merge; `fleet-dispatch reap` then closes both on merge proof (a Forgejo PR: whoever merges it runs `agent-land <N> --item <slug>`, which merges and records it).

7. **Wind down.** Invoke the `wind-down` skill in its `auto` mode, so step 0's checks run. The note lists: the PR and merge commit, what was validated with counts, the `assumed:` tally, and anything left on the board.
   - **`--pr-only`**: the open PR is the end the human asked for, so invoke it without `auto`; step 0's finished check would read the open PR as unlanded and refuse.
   - **Blocked on another queue item**: invoke it without `auto`, as `--pr-only` does (`references/landing.md` "Blocked on another queue item").
   - **Blocked mode** (a red gate you cannot fix and no queue item fixes, or a hard gate with nothing else left to build): file it with `agent-ask post` first, then, when the item came from a board row, invoke it in `auto` mode as above; with no row, do not arm the teardown; read `references/landing.md` "Blocked mode".

## Do NOT

- Land on a red gate, a 0/0 count, or a branch behind its base. The gate is often the only check a PR gets.
- Run a repo's full slow suite when its CLAUDE.md says to run only the affected classes.
- Force-push, rebase a pushed branch, or `reset --soft` onto a moved base.
- Cross the `go` hard-stop boundary: no release tags or cuts (`release-guard.py` denies them; the system cuts), deploys, secrets or external sends, even though the rest of the run is autonomous.
- Wind down a blocked run before its ask is filed, or at all when its item has no board row. The ask is what shows the human the blocker and reopens this conversation on the answer.

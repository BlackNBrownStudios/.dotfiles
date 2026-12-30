---
name: to-lab
description: >-
  Hand this session's work to dispatch: a fresh lab session carries on from the plan and a note, and this window closes. Use for "/to-lab", "move this to lab", "send this to dispatch". Later work: fleet-queue.
argument-hint: "[what the lab session does next]"
metadata:
  category: workstreams
  tags: [session, handoff, dispatch, lab]
  system: [sessions, dispatch]
  reviewed: "2026-12-30"
---

# to-lab

Moves the work of a session the human opened to dispatch, which starts it in its own worktree on the lab tmux server. The work moves and the chat does not: the new session reads the plan and the note you write here, so whatever is only in this chat is lost to it.

## Scope and triggers

- The human typed `/to-lab`, or said to move or send this session's work to lab or to dispatch. Their words are the go-ahead for every step, the close included.
- Typical moment: a plan is agreed here and the build should run in lab. After a chain approval, the phase this session kept is the one that moves; the others are queued already.

Not for work to start later while this session goes on: that is `fleet-queue`. Not for closing with nothing to hand on: that is `wind-down`. Not for changing account: that is `kblab session move`.

## Steps

1. **Item.** `agent-queue mine` prints the item this session records. With several, take the one this conversation is about. With none, add it: `agent-queue add --running --want human --priority high --project <p> [--row <id>] "<the task, naming the plan file>"`, with `--row` when an open board row is this work. An item at normal or low priority waits its turn; leave it so unless the human asked for it now.
2. **Work.** Commit this session's changes on a branch (never the trunk) and push it. A clean checkout whose head the trunk holds needs nothing. Dirty files this session did not write are not yours to commit: name them to the human and stop.
3. **Note.** Add a `## Handoff` section to this session's plan file, or write a plan file in `~/.agent/plans/_live/` when it has none:
   - Next: the first thing to do, from the human's argument when they gave one.
   - Decided: each decision made in this chat and why, in the human's words where they matter.
   - Done: what exists, with its branch, PR or commit.
   - Ruled out: what was tried or rejected, so it is not tried again.
4. **Hand off.** `agent-queue handoff <slug> --note <plan file> --dir <checkout>`. On a refusal, fix what it names if that is this session's own work and run it again; otherwise tell the human its reason and stop with the window open. An item hands off at most twice: past that, finish it here.
5. **Close.** Tell the human the item's slug and what the handoff printed about its start: asked to start now, or what it waits on. Then run `wind-down` as "the human asked". The queued item already holds the work, so file no board row for its open phases.

## Do NOT

- Do not wind down before step 4 has printed `handed off`. Why: the window would close on work nobody holds.
- Do not keep working on the item after it. Why: the lab session is on it, and two sessions would write one branch.
- Do not run `fleet-dispatch start --resume` to carry the chat over. Why: it brings the whole planning context and this directory, often the shared main checkout.

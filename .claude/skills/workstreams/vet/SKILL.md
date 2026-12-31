---
name: vet
description: >-
  Check a plan with a fresh reader against seven checks, each with evidence, and start it only when it passes. Use for "/vet", "double check this plan", "is this proper before you start", "confirm it is best practice". Designing the work: rigor.
argument-hint: "[plan file]"
disable-model-invocation: true
allowed-tools: [Bash, Read, Write, Edit, Glob, Grep, Agent, Skill, ExitPlanMode]
metadata:
  category: workstreams
  tags: [plans, review, autonomy, session]
  system: [any]
  reviewed: "2026-12-31"
---

# vet

The human is unsure about a plan and wants it checked properly before any work starts. The session that wrote a plan tends to agree with itself, so `/vet` hands the plan to one fresh reader, answers seven fixed checks with evidence, fixes what it can in the plan, and starts the work only on a pass. The human grants the start by typing `/vet`; the model never loads this skill on its own.

## Scope and triggers

- `/vet`: the plan this conversation is on.
- `/vet <plan file>`: that file.

Not for shaping work while it is built (`rigor`), a rival plan from someone who never saw this one (`blind-review`), explaining without starting (`discuss`), or a finished diff (`code-review`, `final-pass`).

## Steps

1. **Find the plan and the ask.** Use the named file, else the plan file this conversation is on, else write the proposal in the conversation to a plan file first. Quote the human's original ask in their words. Run `git fetch` in each repo the plan touches: every check reads `origin/<base>`, since a stale checkout misleads. Edit nothing but the plan until the verdict.
2. **Get one fresh reader.** Start one read-only `Plan` agent, never a `fork` (a fork inherits the author's view). Give it the ask in the human's words, the plan path, the repos and the seven checks below, and no opinion of the author's. Tell it to find what is wrong and to give evidence for every check.
3. **Seven checks, each with evidence** (file:line, PR number, command output). A check with no evidence is a fail.
   - Right problem: it does what the human asked, no more and no less.
   - True: every claim the plan rests on holds at `origin/<base>`.
   - Fits: nothing already does this; it matches how neighbouring code and recent merged PRs do it; no open PR, board row or live session is on the same thing.
   - Best design: `rigor` step 2 (Design). It fixes the root cause, and its `Rejected:` option is the real easier one.
   - Clean: it deletes what it replaces, with no wrapper, fallback or second copy.
   - Provable: it is tested on the real surface, with a check that fails if the fault returns, and a way back.
   - To standard: the sections `~/.local/src/docs/planning.md` requires, plus the docs its "Where to look" table names for the area.
4. **Settle the findings.** Confirm each of the reader's findings in the code yourself before acting on it, and say which you dropped and why. Fix real gaps in the plan file, then run the affected checks once more.
5. **Verdict first, then the table** (check, pass or fail, evidence). One of three:
   - `Good to start`: all seven pass.
   - `Fixed, good to start`: all seven pass after edits that kept the approach and scope. List the edits.
   - `Not ready`: a check still fails, or the fix would change the approach or scope. Nothing starts: say what is wrong, what you recommend and the one decision the human must make.
6. **Start only on a pass.** In plan mode, put the verdict at the top of the plan and call `ExitPlanMode`; the human's approval is the start. Outside plan mode, typing `/vet` was the approval: start at once by `one-shot` steps 1a to 6 (`~/.claude/skills/one-shot/SKILL.md`), which cover one phase, a chain of phases and landing. The hard stops in `go` still apply.

## Do NOT

- Grade the plan yourself instead of starting the fresh reader, or brief the reader with your own verdict: the author agreeing with itself is the fault this skill exists to stop.
- Pass a check on reasoning alone. No evidence is a fail.
- Start on `Not ready`, or widen the scope while fixing and still call it a pass.
- Copy rules from `rigor`, `planning.md`, `go` or `one-shot` into the plan or this file; link them.

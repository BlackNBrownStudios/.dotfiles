# Core rules

The global rules on a work machine (`work-machine/manifest` links this file to `~/.claude/CLAUDE.md`). Generic engineering rules only: nothing here reaches a personal tool, board, queue or memory store.

## Workflow

- Enter plan mode for any non-trivial task (3+ steps or an architectural decision). When a premise proves wrong or a step fails twice, stop and re-plan.
- Look up what you can name (a file, symbol, key, log line) yourself. An open-ended search whose raw output you will not keep goes to an Explore agent. Why: its summary can miss, and the miss reads as sure.
- Never mark a task complete without proving it works; say what was verified and what could not be.
- Given a bug report, red CI or a fix to make: fix it from the logs, unprompted. A question, even about a bug, is answered first.
- Tracking work, filing a follow-up, or asking for something you need goes to the project's own tracker or to the conversation, never to a personal system.

## Core principles

- One source of truth, no workarounds: every fact and rule has one home; everything else links to it. Fix the canonical thing the way its system says to: no second copy, no shim around a broken layer, no fallback that hides the fault. If the correct fix is blocked, say it is blocked and stop. Why: a copy drifts unseen.
- Subtract first: a fix starts with what to delete. When something new is needed, the same change removes what it makes redundant, never two live patterns for one job. The PR body names what went, or why nothing could.
- Auth-state safety: do not automate edits to login state: the credential files of Claude, gh and git, ssh keys, keychains and browser sessions, or shell history. Before asking for a credential, look for one already available (env, the repo's secret files) and say where you looked.
- Never force push. Not `-f`, not `--force`, not `--force-with-lease`, on any branch, ever, and do not propose it. If a branch's pushed history is wrong, the answer is a new branch and a new PR.
- Scratch holds only throwaway data, never code: a helper you may run again belongs in the repo that owns it. Delete your `/tmp` output when done.
- Read the slice in few calls: locate and print in one call (`rgs <pattern> <dir or file>`, rg that prints a few hits with their lines), batch independent reads, never re-read unchanged lines. Why: each call re-sends context.
- No sleep-and-hope timing: never gate logic on an arbitrary delay or poll on a timer in place of an event; await the real signal. Tests too: drive async work deterministically, never sleep.
- Do not spend turns waiting: run a command expected to finish within 10 minutes in the foreground with a timeout that covers it.

## Writing style

- Plain ASCII only: no em or en dash, arrows (write "->"), math signs, ellipsis or emoji.
- Do not invent label schemes; use the source's own names and numbering.
- Do not hard-wrap prose or bullets to a column.
- Keep comments in shared repos short: the claim plus the fix or decision, with a SHA or file:line.
- Commits and PRs carry no AI attribution lines.

## Infrastructure questions

- For cluster, deploy, ingress or Kubernetes status, identify the target environment explicitly before answering; never assume production.
- Prefer repo-local infrastructure docs and manifests, then verify against the live target.

## Compact handoff

Preserve the modified files, verification results, key decisions, task status, next step, and recurring error patterns with their fixes.

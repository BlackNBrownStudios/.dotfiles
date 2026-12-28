---
name: fix
description: >-
  Fix what is broken, together: check every system, show the worst first, fix and prove one at a time. Use for "/fix", "what's broken", "let's clean this up", "admin merge window", "what should I merge". One bug: debug; one alert: fix-red.
argument-hint: "[thing | merge]"
metadata:
  category: ops
  tags: [fleet, triage, ci, merge-queue]
  system: [any]
  reviewed: "2026-12-28"
---

# fix

The human is here and something is broken. Find everything that is, on every system, put the worst first, and work through it with them: one fix at a time, each proven before the next. This skill picks and proves; the fixing is done by the skill that already owns that kind of fault.

## Scope and triggers

- `/fix`, "what's broken", "let's clean this up": the whole loop.
- `/fix <thing>`: skip to that thing (steps 4 to 6).
- `/fix merge`, "admin merge window", "what should I merge": follow "Merge window" in `~/.dotfiles/docs/operations/merge-queue.md`.

Not for one bug (`debug`), one alert or `red` item (`fix-red`), one PR's red checks (`fix-ci`), or a report on sessions (`fleet-lead`).

## Steps

The human's questions come first at every step, and a new message can change the pick.

1. **Look.** Run every read in the table below at the same time, each as its own call with a time limit (`timeout 120`). A read that fails, times out, or prints `unreadable`, `not read` or `PARTIAL` is listed as "could not check", with its error, never as healthy.
2. **Show.** At most 7 lines, worst first: what is broken, what it blocks, and who already has it (`kblab item list --state active`). Reds with one cause are one line. A system that could not be checked gets a line too. End with the one you recommend.
3. **Pick.** The human chooses.
4. **Fix.** If a live item owns it, send that session the findings (`fleet-comms`) and move on. Otherwise follow the skill in the table. Before changing anything that is hard to undo, explain the cause in plain words.
5. **Prove.** Re-run the read that showed it broken and show before and after. Merged is not fixed: a fix that waits on a deploy stays open until the read is clean.
6. **Next.** One line on what changed, then the refreshed list. Stop when the human says so or the list is empty, and say what is still open.

## Where to look

| System | Read | Fixed with |
| --- | --- | --- |
| Merge queue | `kblab land unjam --repo <owner>/<repo>` (changes nothing without PR numbers) | `~/.dotfiles/docs/operations/merge-queue.md` |
| CI on PRs and main | `fleet-bench prs`; `~/.claude/skills/ci-cleanup/ci-failures.py --repo <owner>/<repo> --days 1` | `fix-ci`; across runs, `ci-cleanup` |
| CI machines | `hub --once --tab infra`; `kubectl --context home-k3s -n arc-runners get pods --field-selector=status.phase=Pending` | `ci-cleanup`, `k8s-ops` |
| Alerts | `watch-companion-loop tripped` | `fix-red` |
| Nightly jobs and runners | `kblab runners liveness --peek` (exit 1 names each fault; no output and exit 0 is healthy) | `fix-red` |
| Sessions | `kblab session list` | `shepherd` |
| Machine load | `fleet-assess` (load and the holds in force) | `fleet-pace` |
| A bug the human describes | their words | `debug` |

`<owner>/<repo>` is `BlackNBrownStudios/.dotfiles` for the merge queue and CI, plus any other repo the human names or a session is stuck on.

The GitHub reads share one API budget across sessions. List with one call and never make one call per PR.

## Do NOT

- Call a system healthy because its read failed or was skipped.
- Start a second fixer on something a live item already owns.
- Start the next fix before the last one is proven or the human has set it aside.
- Run a forced merge, or widen, pause or silence a check to clear a line. The forced merge is the human's alone.

---
name: final-pass
description: >-
  Last cleanup on a finished diff before the gate: /simplify, house checks, code-hygiene. Use for "final pass", "clean this up before the PR", "tidy the diff", or one-shot step 3a. Defects: /code-review.
metadata:
  category: workstreams
  tags: [review, hygiene, simplify]
  system: [any]
  reviewed: "2026-11-23"
---

# final-pass

A finished diff usually carries a helper that already exists one file over, a fallback that hides the real fault, a magic number that belongs in config, and the comment noise `code-hygiene` exists for. The built-in `/simplify` catches the generic half and knows nothing about this fleet's rules or its lessons, including the ones that say a weird-looking thing is load-bearing. This skill runs the built-in, adds the house checks, and protects what the lessons protect. It produces a cleaner diff plus a short report, and it must run BEFORE the merge gate so the gate validates every edit it made.

## Scope and triggers

- At the end of implementation, before the merge gate (one-shot step 3a).
- When the user asks for a final pass or a cleanup of the current change.

Not for finding defects - that is `/code-review`. Not for a repo-wide sweep - that is `stack-review`.

## Steps

1. **Scope.** BASE is the given commit, else the repo's default branch (`origin/main`; Gigantic repos use `origin/develop`, check the repo CLAUDE.md). Fetch first.
   ```bash
   MB=$(git merge-base HEAD "$BASE")
   git diff --name-only "$MB"...HEAD; git status --porcelain -z   # -z: renames and spaces stay intact
   git diff --shortstat "$MB"
   ```
   Edits stay in these files. A pre-existing copy of a pattern outside the diff's hunks goes in the report and stays as it is. Stop and say "skipped: <reason>" when the diff is under about 20 changed lines or touches only docs.

2. **Load-bearing guard.** Before editing anything, find what must not be simplified:
   ```bash
   . ~/.config/shared-hooks/project-name.sh
   TOP=$(git rev-parse --show-toplevel); P=$(resolve_project_name "$TOP")
   for f in <scoped files>; do
     k=$(basename "$f")
     case $k in SKILL.md|README.md|index.*|main.*|mod.rs|__init__.py) k=$(basename "$(dirname "$f")");; esac
     rg -n -C3 -F -e "$f" -e "$k" ~/.agent/lessons/$P.md "$TOP"/CLAUDE.md "$TOP"/AGENTS.md ~/.claude/CLAUDE.md
   done
   rg -n -i 'load-bearing|do not simplify|on purpose|deliberately' <scoped files>
   ```
   A missing CLAUDE.md or AGENTS.md shows as an rg error; that is fine, but do not hide it with `2>/dev/null`, or a typo in a path turns the guard off silently. Read each lessons hit's whole paragraph: the relevant rule is often headed "Rule:" and uses none of the keywords. Anything a lesson or comment calls deliberate is off limits for this pass; list it under "skipped as load-bearing".

3. **Baseline, then built-in `/simplify`.** Note the base's gate result now, so a later red can be blamed on this pass or not: for a repo whose gate is its CI (dotfiles) that is the gate workflow's run on the merge base (`gh run list -w tests.yml --commit "$MB" -L 1`; none finished there, then the newest completed one on main before it), never a local run; a repo with a local gate script runs it once. Then invoke `/simplify` with the step-1 range and file list and the step-2 do-not-touch list as its argument; left alone it picks its own range (`@{upstream}...HEAD`), which is wrong in a detached worktree. Re-read what it changed and revert any hunk that touches a step-2 item or changes behavior.

4. **House checks.** For each, the rule lives where the pointer says (Duplication's lives here); apply it, do not restate it.
   - **Duplication.** This bullet is the duplication rule's one home; other skills and agents link here. Read the gate's copy output: `shape-grow $(git merge-base HEAD origin/<base>) HEAD`, the command CI's lint job and pre-push run, lists each function name, function body under another name, constant and block of 6 or more lines the diff copies in a repo whose base has `.config/shape-grow/copy.conf`. For each, use or extend the one it names instead of adding a second, rename a namesake that does another job, or, when the fold cannot happen in this diff, put `Dup: <row id> <name or path>` in the PR body for an open board row that names it. The gate sees only the same text (names of the function and its parameters aside, bodies of 40 characters up), so for a new helper that redoes a known job in other words (a one-line idiom, a fact recomputed), grep the siblings too (`rg -n '<verb>_<noun>|<noun>'`). A copy is folded into one only when the copies must change together: look-alikes that change for different reasons stay apart, and code with one use gets no abstraction. Leave a copy someone kept on purpose. Copies already on main that this diff does not touch go to a `code-cleanup` pass. (memory `reference_adjacent_fix_pattern`)
   - **One source of truth.** A second copy of a config value, a shim around a broken layer, or a fallback that quietly papers over a fault: fold it into the canonical place, or list it if the canonical fix is out of scope. (CLAUDE.md, Core Principles)
   - **Content is data.** Text, numbers, tuning or rosters hardcoded where the system already reads a config: move them there. (CLAUDE.md, Standards)
   - **No sleep-and-hope.** A fixed delay or timer poll standing in for an event, promise or signal, in code or tests. (CLAUDE.md, Core Principles)
   - **Hunks you did not read.** Read every hunk in `git diff "$MB"`, a sed or regex rewrite match by match, and list any you could not read under "Left for a human". List there too, as flags rather than defects, each branch that matches only one literal input or a hard-coded value and each change to an existing test assertion.
   - **Shell.** Any path or arbitrary value interpolated into a command string goes through `printf %q` (lessons `dotfiles.md`, printf %q rule). A pipeline's exit status is its last command's, so `! cmd | grep -q` passes when `cmd` dies (memory `reference_self_watch_blindspot`).
   - **Shape.** The same run lists each function and file the diff makes longer that is over its `.config/shape-grow/size.conf` cap (60 lines and 1,500 on the fleet paths): extract the new logic as a pure function and call it, or put it in a new file. There is no escape line for either (ar-6688 P11). (the rule: `shape-grow`'s header)
   - **Easy fix.** Does the diff fix the cause in the module that owns it, or special-case where it surfaced? Redo a shortcut, or name it in the PR body with the board row that replaces it. (CLAUDE.md, Core Principles)
   - **Subtract first.** If the diff adds a mechanism (flag, env knob, retry, fallback, special case, rule, script, a second way to do something) and removes nothing, find what it supersedes or works around and remove it in this diff. When the old uses are out of scope, file one row on the project's agent board listing them (`kblab board add <lane> --owner agent`; dotfiles work goes on `agent-runtime` or `notes-cockpit`). Otherwise the PR body says in one line why nothing could go. (CLAUDE.md, Core Principles)

5. **`code-hygiene clean`** on the same scope. It owns comments, debug residue, dead code and ASCII; do not repeat those checks here.

6. **Commit by concern.** Simplification and house-check fixes are separate `refactor:` commits; hygiene commits split the way code-hygiene step 5 splits them. Skip any concern with nothing in it.

7. **Gate.** Run the repo's merge gate as its CLAUDE.md defines it (one-shot step 4). For dotfiles that is the PR's CI run (shell-test-harness, "CI is the gate"), so this pass's commits go in before the push and nothing runs on the host. If the gate goes red and the step-3 baseline was green, revert the hunk that broke it before trying anything else.

8. **Report.**
   ```
   final-pass: <N files>, <+a/-b> lines from <base>
   | File:line | Check | Action |
   |---|---|---|
   | lib/x.sh:40 | duplication | reused fmt_age from lib/rows.sh |
   | lib/x.sh:12 | load-bearing (lessons dotfiles.md) | skipped |
   | lib/y.sh:88 | subtract first | removed the retry the new guard replaces |
   Left for a human: <item, why>
   ```

## Do NOT

- Run after the gate. Edits made after validation ship untested.
- Touch a file outside the step-1 list, or a pre-existing pattern outside the diff's hunks. Note it in the report instead.
- Simplify a construct a lesson or comment calls deliberate. Lessons record two cases where "simplifying" would have broken things: a hostile-looking test fixture that pinned a real bug, and networking in a playground that exists to exercise it.
- Count this as review. It does not look for bugs; `/code-review` does.
- Run it on a one-line fix or a docs change. The pass costs more than it can find there.

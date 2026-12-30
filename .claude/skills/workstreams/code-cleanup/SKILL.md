---
name: code-cleanup
description: >-
  Shrink code already on main in one measured pass: dead code, copies, guards, settings, unused features; a keep-or-cut list first. Use for "clean up the code", "DRY this up", "refactor this", "cut the bloat", "what can we delete". Report only: stack-review; one diff: final-pass.
metadata:
  category: workstreams
  tags: [cleanup, refactor, dead-code, duplication, guards]
  system: [any]
  reviewed: "2026-12-28"
---

# code-cleanup

Takes code that is already on main from "found" to "deleted", and proves the repo got smaller with nothing in use lost. Reviews stop at a report and diff passes only see the change in hand, so without this skill each large removal is planned from scratch, and "clean up" gets read as "delete whole tools".

The pass procedure is `~/.local/src/docs/analysis-streams.md`, read first. This file holds only what is specific to code.

## Scope and triggers

- "clean up the code", "DRY this up", "refactor this", "cut the bloat", "what can we delete", "are these guards worth it", "delete unused features"
- A `stack-review` report whose dead-code, duplication or structure rows should now land

| Ask | Skill |
|---|---|
| A health report, nothing changed | `stack-review` |
| The change in hand | `final-pass` |
| Comment noise in a diff | `code-hygiene` |
| Something is broken | `fix`, `debug` |
| Docs, CI, tokens, fixed context, boards | `docs-cleanup`, `ci-cleanup`, `usage-cleanup`, `context-trim`, `board-cleanup` |

## Lanes

How each lane finds candidates, and the proof it needs, is in `references/lanes.md`. Read the lanes you run.

| Lane | What it removes | Who decides |
|---|---|---|
| dead | code nothing calls and nobody can run by hand | the session |
| copies | one job written in several places | the session |
| refactor | oversized or mixed-job files and functions, same behaviour | the session |
| guards | checks that block more right work than wrong | the human |
| settings | knobs nobody turns | the session folds one to a constant; the human when it takes away a choice they use |
| features | verbs, views, flags and reports with little or no use, inside a tool | the human |

## Steps

1. **Scope.** Say in one line, before any search, which repo, which paths and which lanes. With no lane named, run all six. A whole tool is out of scope unless the human asked in words for tools to go; a tool that looks unused is one line under the step 4 list, with no pick. Why: twice (2026-12-20, 2026-12-28) a cleanup ask came back as a list of tools and features to delete.
2. **In flight, then baseline.** Active holds (`agent-hold`), open plans and PRs on the same files come first: work another session owns stays theirs. Then save the counts the report compares: lines per area (code and tests apart), `shape-grow --stock`, and the number of guards and settings.
3. **Find.** Run the lanes, using `stack-review` steps 2 to 4 (the repo's own tools, the fan-out limited to 3a to 3c, the first-hand check). Start from a report under 7 days old when there is one, and check each of its rows again at HEAD.
4. **Keep-or-cut list.** Two groups, biggest first, each row with its size and its proof:
   - **Nothing you use changes.** Dead code, copies, refactors, constants. Land these without asking. A drifted copy whose fold changes what a caller gets goes in the second group, unless the old result was plainly a bug.
   - **This takes something away.** Guards, features, choices in use. There is no use threshold: show the count and let the human decide. One row each: what it is, lines, use in the window, what is lost, your pick. File the list as one ask (`fleet-asks`), never one ask per row, and go on with the first group while it waits. No answer is not a yes.
   A row that could sit in either group goes in the second.
5. **Land.** Deletions before refactors, since a refactor of code about to go is wasted. One concern per PR, with the tests of deleted code deleted in the same PR and every caller moved in it, never an old path kept beside the new one. `final-pass` on each, then `kblab land merge`. More than one PR's worth is a plan with phases (`~/.local/src/docs/planning.md`). A split that needs a design gets a `kb-architect` spec first.
6. **Prove.** Take the step-2 counts again the same way. Report net lines per lane, what was kept and why, and the check that fails if it grows back. A lane with no such check gets one in its last PR, or a row that names it. The report is `~/.agent/plans/{project}/code-cleanup.md`, current pass only, as `docs-cleanup` keeps its own.

## Port order

A port to another language is its own ask, never a cleanup. Its order is here because it starts and ends as one.

1. **Cut.** Run steps 1 to 4 on the tool first. Delete what nobody uses before the port starts.
2. **Port the whole tool,** on one branch when it takes several sessions, never one function a PR into main. Why: in the bash port (measured 2026-12-30) 221 one-function PRs added 4.6 lines per line removed and 31 whole-file PRs added 2.5. The old code stays whole until the switch, so the branch always runs. Why: that port's shared branch deleted each function as it was ported, and the callers still in bash broke: about 590 of 1,100 cases could not be compared.
3. **Compare.** Run old and new on copies of the same states, in a container with every outside command stubbed, never on live state. Diff the output, exit code, files written and calls made. Fix each difference, or list it with its reason. Test cases that run the command judge both versions, so they stay as they are. Start with the first verb ported.
4. **Switch once.** First merge main, carry over every change made to the old code since the port began, and compare again. Then one PR moves every caller and deletes the old code, and one revert undoes it. Cases that load the old code's functions go in that PR.
5. **Drop the doubled cases.** After the switch has run live, delete the command cases that the new language's own tests cover.
6. **Simplify.** Run this skill on the new code; the PR is net negative. Judge a port by total code (`code_total` in `kblab bench kpi`): the old language's count falls even when the total grows.

## Do NOT

- Offer to cut a guard that protects logins, secrets, releases or data (files other sessions share included). It is not on the list, however rarely it fires.
- Call something unused on one signal. A key press, a page view, a timer, another host and a string-built name all escape a grep.
- Change behaviour in a refactor PR. If an existing test assertion has to change, it is not a refactor.
- Merge two pieces of code because they look alike. The rule is `final-pass` step 4, Duplication.
- Replace what you delete with a setting, a cap or a new check that does the same job. The step 6 check is different: it watches for the bloat coming back.
- Rewrite in another language as cleanup. That is a port: Port order, above.

# Stage checks

How a `Check` cell of the `stages.md` Requirements table is written and run, and how `project-stage-check --file` turns a failing row into work. The rows themselves, and when the gate runs, are in `stages.md`. Flags, exit codes and `--json` fields: `project-stage-check --help` (`.local/src/fleet/src/stage_check/usage.txt`).

## Check cells

- A backticked shell predicate runs in a subshell from `ROOT` with `NAME`, `TYPE`, `REPO`, `ROOT`, `LAB` and `STAGE` (the stage being checked) set; exit 0 is PASS. `ROOT` is the project's folder in its repo (`trackers.<name>.path`, as `apps/<app>`), else the repo; a project with no folder runs from an empty directory. Write a literal pipe as `\|`.
- Nothing is sourced: each helper below is a shell function that runs `project-stage-check --helper <name>` (`stage_check/helpers.rs`). A predicate reads local files, git and the `release-state` snapshot, never the network.
- A repo the map names but this machine has not cloned is read through the helpers from a shallow bare mirror in `~/.cache/project-stage-check/` (`stage_check/mirror.rs`); one that cannot be fetched is not judged (exit 2). <!-- skill-drift: ignore (the cache is made on first use) -->
- `human`: only the human can attest it, so the gate lists it and never fails on it. Anything else has no predicate yet, and the gate lists it as TODO with that text.

## Helpers

The helpers read the default branch of the remote the checkout lands on (`fleet-forge forge-remote`) as last fetched, so a doc on an unmerged branch is not met; a repo without that remote reads its working tree.

- `doc <path>...`, `doc_text <path>`, `doc_files` and `doc_grep <pattern> <path>...` read the docs folder: `trackers.<name>.docs` (a playground game sets it), else `ROOT`.
- `repo_files`, `repo_text <path>` and `repo_grep <ERE> <path>...` read the repo root. Never read `"$REPO"/...`, which is the working tree.
- `budget <global|repo|memory>` prints a context budget from `.config/context-budget/budget.conf`; `agent-core project release-version` and `version-owner` read versions (`.local/src/fleet/src/release_state/version.rs`).

## Evidence

A HUMAN or TODO row links each file in the lab's `docs/evidence/` with a `Stage: <stage>` line and a `Requirement: <text>` line equal to the row's Requirement cell, printed as `(evidence: <files>)` (`--json`: `evidence`). A record is a dated measurement or drill an agent wrote; the human attests from it, and it never makes a row PASS. A reworded row drops its links until the records name the new text.

## Filing gaps

`--file` puts a stage's FAIL rows on one agent-board rollup, `chore(stage): meet the <target> stage standard #size/m`, under the open `epic(stage): <target> to standard` (filed on the human sheet when missing), one brief line per gap. Each run rewrites the list, and the rollup closes with the check as proof once no gap is left (`stage_check/file/rollup.rs`). It is `#high #why/blocks-work` once the gate blocks; otherwise the triager sets its priority (`.config/inbox-triage/rules/priority.md`). A gap whose row the human closed or dropped is never filed again.

A draft project dispatches only that rollup and the agent rows filed under it by `#of/`: the gate refuses a move to dev while a FAIL stands, so a draft's gaps run before the move. fleet-dispatch's `draft_scope` (`fleet/src/dispatch/board.rs`) matches the rollup by title, so a reword in `project-stage-check` changes both.

The nightly project-index pass runs `--file` for every automated project at dev or later and writes the result to `stages.json` for the hub's Projects ladder.

---
name: shell-test-harness
description: >-
  Test a dotfiles shell or TUI surface: three-tier bats suite, a negative control, ui tier only in the container. Use for "add tests for X", "is X tested", "harness this", or before landing shell work.
paths:
  - "tests/**"
  - "**/*.bats"
  - "**/*.sh"
metadata:
  category: authoring
  tags: [testing, shell, bats, dotfiles]
  system: [tests]
  reviewed: "2026-11-30"
  # The local test-suite runs CI replaces, in any repo: hand_methods.py denies them in an agent
  # session (a human terminal never reaches the hook). Each row denies a suite and passes one named
  # test file, so a session iterates on a file here and CI runs the rest; a whole-tree lint is one
  # row, and lint of the changed files passes. The
  # rows are the guard's data list: a suite runner found in another repo (plan P7) is one more row
  # or one more name in a row's group. All rows share one command-position prefix (after a
  # separator, a shell, sudo, xargs, a loop or if keyword, or VAR=x): change them together.
  # `where` leaves out playtest-bot, which has no pre-merge CI, so its local run is the only one.
  replaces:
    # make test and every test-* target but test-files, the next row.
    - match: |-
        (?:^|[;&|(){}`\n!])\s*(?:(?:sudo(?:\s+-\S+)*|nice(?:\s+-n\s*\S+)?|time|env|exec|command|xargs(?:\s+-\S+)*|timeout\s+\S+|(?:ba|z|da)?sh(?:\s+-(?!n(?=\s))\S+)*|do|then|else|if|while|until|!|[A-Za-z_][A-Za-z0-9_]*=(?!\S*(?:\$\(|`))\S*)\s+)*(?:[^\s=]*/)?g?make(?=\s)[^;&|()`\n]{0,300}?\stest(?:-(?!files(?=[\s;&|)]|$))[\w-]+)?(?=[\s;&|)]|$)
      use: &ci "push the branch and let the PR's CI run the suite. To iterate here, name one test file, which passes, and so does the lint of what the branch changes: `bats <file>.bats`, `tests/run-bats.sh <file>.bats`, `make -C tests test-files FILES=<file>.bats` (unquoted: the guard cannot count files inside quotes), `vitest <file>.test.ts`, `pytest <file>.py`, `cargo test -p <crate> <name>` in a repo whose PR CI runs no cargo (elsewhere remote-build-guard.py leaves every compile to CI), `tests/lint.sh --changed`, and in the private repo `bash tests/<name>.sh` or `tests/ci-uncovered.sh --list`. In dotfiles the PR runs `tests/broad.txt` and the bats files it edits, the merge queue runs every file, and agent-land waits for both; `gh workflow run tests.yml --ref <branch>` runs every file on a branch. A negative control is a pushed commit that breaks the subject, read red in CI, then reverted (shell-test-harness section 3)"
      where: &has_ci '^(?!.*/playtest-bot(?:-[^/]*)?(?:/|$))'
      why: &load "agent test-suite runs held the workstation at load 40 on 28 cores, about 500% CPU of bats in dotfiles worktrees, which holds dispatch (2026-11-23, epic ar-4846); CI runs the same suites off it, and one named file takes seconds of one core"
    # test-files passes with one unquoted FILES=<file>.bats, given once.
    - match: |-
        (?:^|[;&|(){}`\n!])\s*(?:(?:sudo(?:\s+-\S+)*|nice(?:\s+-n\s*\S+)?|time|env|exec|command|xargs(?:\s+-\S+)*|timeout\s+\S+|(?:ba|z|da)?sh(?:\s+-(?!n(?=\s))\S+)*|do|then|else|if|while|until|!|[A-Za-z_][A-Za-z0-9_]*=(?!\S*(?:\$\(|`))\S*)\s+)*(?:[^\s=]*/)?g?make(?=\s)(?!(?=[^;&|()`\n]*\sFILES=[^\s;&|()`\n*?'\"]*\.bats(?=[\s;&|)]|$))(?![^;&|()`\n]*\sFILES=[^;&|()`\n]*\sFILES=))[^;&|()`\n]{0,300}?\stest-files(?=[\s;&|)]|$)
      use: *ci
      where: *has_ci
      why: *load
    # a bats or run-bats.sh run over a directory, a glob, -r or no file at all; one file named literally, through a variable, quotes or a substitution that names a .bats file passes, and so do --help and --version.
    - match: |-
        (?:^|[;&|(){}`\n!])\s*(?:(?:sudo(?:\s+-\S+)*|nice(?:\s+-n\s*\S+)?|time|env|exec|command|xargs(?:\s+-\S+)*|timeout\s+\S+|(?:ba|z|da)?sh(?:\s+-(?!n(?=\s))\S+)*|do|then|else|if|while|until|!|[A-Za-z_][A-Za-z0-9_]*=(?!\S*(?:\$\(|`))\S*)\s+)*(?:[^\s=]*/)?(?:bats|run-bats\.sh)(?=[\s;&|)]|$)(?!(?=(?:\s+(?:(?:-f|--filter|-j|--jobs|-F|--formatter|-o|--output|--report-formatter|--filter-tags|--filter-status|--gather-test-outputs-in|--setup-suite-file|--code-quote-style|--line-reference-format|--tempdir)(?:\s+|=)[^\s;&|()`\n]+|(?!(?:-f|--filter|-j|--jobs|-F|--formatter|-o|--output|--report-formatter|--filter-tags|--filter-status|--gather-test-outputs-in|--setup-suite-file|--code-quote-style|--line-reference-format|--tempdir)(?=[\s=;&|)]|$))-(?!(?:r|-recursive)(?=[\s;&|)]|$))[^\s;&|()`\n]*|\d*[<>]+(?:&\d*|\s*[^\s;&|()`\n<>]+)|(?:[^\s;&|()`\n*?<>$]*\.bats|[^\s;&|()`\n*?<>]*\$[^\s;&|()`\n*?<>]*|\$\([^()`\n*?]*\.bats[^()`\n*?]*\)|`[^`\n*?]*\.bats[^`\n*?]*`|Q)(?=[\s;&|)]|$)))*?\s+(?:(?:[^\s;&|()`\n*?<>$]*\.bats|[^\s;&|()`\n*?<>]*\$[^\s;&|()`\n*?<>]*|\$\([^()`\n*?]*\.bats[^()`\n*?]*\)|`[^`\n*?]*\.bats[^`\n*?]*`|Q)(?=[\s;&|)]|$)|(?:-h|--help|-v|--version)(?=[\s;&|)]|$)))(?:\s+(?:(?:-f|--filter|-j|--jobs|-F|--formatter|-o|--output|--report-formatter|--filter-tags|--filter-status|--gather-test-outputs-in|--setup-suite-file|--code-quote-style|--line-reference-format|--tempdir)(?:\s+|=)[^\s;&|()`\n]+|(?!(?:-f|--filter|-j|--jobs|-F|--formatter|-o|--output|--report-formatter|--filter-tags|--filter-status|--gather-test-outputs-in|--setup-suite-file|--code-quote-style|--line-reference-format|--tempdir)(?=[\s=;&|)]|$))-(?!(?:r|-recursive)(?=[\s;&|)]|$))[^\s;&|()`\n]*|\d*[<>]+(?:&\d*|\s*[^\s;&|()`\n<>]+)|(?:[^\s;&|()`\n*?<>$]*\.bats|[^\s;&|()`\n*?<>]*\$[^\s;&|()`\n*?<>]*|\$\([^()`\n*?]*\.bats[^()`\n*?]*\)|`[^`\n*?]*\.bats[^`\n*?]*`|Q)(?=[\s;&|)]|$)))*\s*(?=[;&|)`\n]|$))
      use: *ci
      where: *has_ci
      why: *load
    # a loop over a glob or a substitution, or a while read loop, that runs bats on each file is a suite run through a variable.
    - match: |-
        (?:^|[;&|(){}`\n!])\s*(?:(?:sudo(?:\s+-\S+)*|nice(?:\s+-n\s*\S+)?|time|env|exec|command|xargs(?:\s+-\S+)*|timeout\s+\S+|(?:ba|z|da)?sh(?:\s+-(?!n(?=\s))\S+)*|do|then|else|if|while|until|!|[A-Za-z_][A-Za-z0-9_]*=(?!\S*(?:\$\(|`))\S*)\s+)*(?:for\s+\w+\s+in\s+(?:[^;&|\n]*?[*?]|[^;&\n]*?(?:\$\(|`))[^;&\n]*?|while\s+read(?=\s)[^;&|\n]*?)\s*(?:;|\n)\s*do(?=\s)(?:(?!(?:^|[;&|\s])done(?=[\s;&|)]|$)).)*?(?:^|[;&|(){}\s])(?:[^\s=;&|]*/)?(?:bats|run-bats\.sh)(?=[\s;&|)]|$)
      use: *ci
      where: *has_ci
      why: *load
    # the dotfiles harness scripts that run suites, by a tests/ path or after a cd into tests, the
    # private repo's ci-uncovered.sh included (ar-4853); ci-uncovered.sh --list passes, and docker.sh lint is the lint row's.
    - match: |-
        (?:^|[;&|(){}`\n!])\s*(?:(?:sudo(?:\s+-\S+)*|nice(?:\s+-n\s*\S+)?|time|env|exec|command|xargs(?:\s+-\S+)*|timeout\s+\S+|(?:ba|z|da)?sh(?:\s+-(?!n(?=\s))\S+)*|do|then|else|if|while|until|!|[A-Za-z_][A-Za-z0-9_]*=(?!\S*(?:\$\(|`))\S*)\s+)*(?:(?:[^\s=]*/)?tests/|cd\s+\S*tests/?\s*(?:&&|;)\s*(?:\./)?)(?:docker\.sh(?=[\s;&|)]|$)(?!\s+(?:lint|--image|--build|--shell)(?=[\s;&|)]|$))|(?:rust|rust-crates|fleet-agent-smoke)\.sh(?=[\s;&|)]|$)|ci-uncovered\.sh(?=[\s;&|)]|$)(?!\s+--list(?=[\s;&|)]|$)))
      use: *ci
      where: *has_ci
      why: *load
    - match: |-
        (?:^|[;&|(){}`\n!])\s*(?:(?:sudo(?:\s+-\S+)*|nice(?:\s+-n\s*\S+)?|time|env|exec|command|xargs(?:\s+-\S+)*|timeout\s+\S+|(?:ba|z|da)?sh(?:\s+-(?!n(?=\s))\S+)*|do|then|else|if|while|until|!|[A-Za-z_][A-Za-z0-9_]*=(?!\S*(?:\$\(|`))\S*)\s+)*(?:\./)?(?:docker\.sh(?=[\s;&|)]|$)(?!\s+(?:lint|--image|--build|--shell)(?=[\s;&|)]|$))|(?:rust|rust-crates|fleet-agent-smoke)\.sh(?=[\s;&|)]|$)|ci-uncovered\.sh(?=[\s;&|)]|$)(?!\s+--list(?=[\s;&|)]|$)))
      use: *ci
      where: '(?:^|/)tests/?$'
      why: *load
    # whole-tree lint in a dotfiles checkout: make's lint target, and lint.sh or docker.sh lint by a tests/
    # path or after a cd into tests; lint.sh --only and --changed pass.
    - match: |-
        (?:^|[;&|(){}`\n!])\s*(?:(?:sudo(?:\s+-\S+)*|nice(?:\s+-n\s*\S+)?|time|env|exec|command|xargs(?:\s+-\S+)*|timeout\s+\S+|(?:ba|z|da)?sh(?:\s+-(?!n(?=\s))\S+)*|do|then|else|if|while|until|!|[A-Za-z_][A-Za-z0-9_]*=(?!\S*(?:\$\(|`))\S*)\s+)*(?:(?:[^\s=]*/)?g?make(?=\s)[^;&|()`\n]{0,300}?\slint(?=[\s;&|)]|$)|(?:(?:[^\s=]*/)?tests/|cd\s+\S*tests/?\s*(?:&&|;)\s*(?:\./)?)(?:lint\.sh(?=[\s;&|)]|$)(?!\s+--(?:only|changed)(?=[\s;&|)]|$))|docker\.sh\s+lint(?=[\s;&|)]|$)))
      use: "lint what the branch changes: `tests/lint.sh --changed`, or `tests/lint.sh --only <file>...`. The push lints the changed shell files too (.githooks/pre-push), and the PR's lint job runs the whole tree"
      where: '(?:^|/)(?:\.dotfiles|dotfiles-(?!private-)[^/]+)(?:/|$)'
      why: &lint "a whole-tree lint is shellcheck over 630 files, 249 CPU-s on one core for 4.6 minutes (2026-12-05), and agent sessions ran it about 15 times a day while CI runs it on every PR; the changed files take seconds (ar-7708)"
    # the same lint run from inside a dotfiles tests dir. Not covered: a command aimed at a dotfiles
    # tests/ path from another repo's cwd, which `where` cannot see.
    - match: |-
        (?:^|[;&|(){}`\n!])\s*(?:(?:sudo(?:\s+-\S+)*|nice(?:\s+-n\s*\S+)?|time|env|exec|command|xargs(?:\s+-\S+)*|timeout\s+\S+|(?:ba|z|da)?sh(?:\s+-(?!n(?=\s))\S+)*|do|then|else|if|while|until|!|[A-Za-z_][A-Za-z0-9_]*=(?!\S*(?:\$\(|`))\S*)\s+)*(?:\./)?(?:lint\.sh(?=[\s;&|)]|$)(?!\s+--(?:only|changed)(?=[\s;&|)]|$))|docker\.sh\s+lint(?=[\s;&|)]|$))
      use: "lint what the branch changes: `./lint.sh --changed`, or `./lint.sh --only <file>...`. The push lints the changed shell files too (.githooks/pre-push), and the PR's lint job runs the whole tree"
      where: '(?:^|/)(?:\.dotfiles|dotfiles-(?!private-)[^/]+)/tests/?$'
      why: *lint
    # cargo test with no name filter, no --test target and no --no-run.
    - match: |-
        (?:^|[;&|(){}`\n!])\s*(?:(?:sudo(?:\s+-\S+)*|nice(?:\s+-n\s*\S+)?|time|env|exec|command|xargs(?:\s+-\S+)*|timeout\s+\S+|(?:ba|z|da)?sh(?:\s+-(?!n(?=\s))\S+)*|do|then|else|if|while|until|!|[A-Za-z_][A-Za-z0-9_]*=(?!\S*(?:\$\(|`))\S*)\s+)*(?:[^\s=]*/)?cargo(?:\s+[-+][^\s;&|()`\n]+)*\s+(?:test|nextest\s+run)(?=[\s;&|)]|$)(?!(?:\s+(?:(?:-p|--package|-F|--features|--manifest-path|--target|--target-dir|-j|--jobs|--color|--profile|--config|-Z|--bin|--example|--bench|--exclude|--message-format)(?:\s+|=)[^\s;&|()`\n]+|(?!(?:-p|--package|-F|--features|--manifest-path|--target|--target-dir|-j|--jobs|--color|--profile|--config|-Z|--bin|--example|--bench|--exclude|--message-format)(?=[\s=;&|)]|$))-[^\s;&|()`\n]*))*\s+(?:(?![-<>]|\d*[<>])[^\s;&|()`\n]+|--no-run(?=[\s;&|)]|$)))
      use: *ci
      where: *has_ci
      why: *load
    # vitest or jest passes the same way with *.test.*, *.spec.* or __tests__/ files.
    - match: |-
        (?:^|[;&|(){}`\n!])\s*(?:(?:sudo(?:\s+-\S+)*|nice(?:\s+-n\s*\S+)?|time|env|exec|command|xargs(?:\s+-\S+)*|timeout\s+\S+|(?:ba|z|da)?sh(?:\s+-(?!n(?=\s))\S+)*|do|then|else|if|while|until|!|[A-Za-z_][A-Za-z0-9_]*=(?!\S*(?:\$\(|`))\S*)\s+)*(?:(?:pnpm|npx|yarn|bunx|(?:pnpm|npm|yarn)\s+(?:exec|dlx))\s+)?(?:[^\s=]*/)?(?:vitest|jest)(?=[\s;&|)]|$)(?!(?=(?:\s+(?:(?:-c|--config|--project|--reporter|-t|--testNamePattern|--root|-r|--dir|--environment|--pool|--shard|--selectProjects)(?:\s+|=)[^\s;&|()`\n]+|(?!(?:-c|--config|--project|--reporter|-t|--testNamePattern|--root|-r|--dir|--environment|--pool|--shard|--selectProjects)(?=[\s=;&|)]|$))-(?!(?:r|-recursive)(?=[\s;&|)]|$))[^\s;&|()`\n]*|\d*[<>]+(?:&\d*|\s*[^\s;&|()`\n<>]+)|[^\s;&|()`\n*?<>]*(?:\.(?:test|spec)\.[cm]?[jt]sx?|__tests__/[^\s;&|()`\n*?<>]+)(?=[\s;&|)]|$)|run(?=[\s;&|)]|$)))*?\s+[^\s;&|()`\n*?<>]*(?:\.(?:test|spec)\.[cm]?[jt]sx?|__tests__/[^\s;&|()`\n*?<>]+)(?=[\s;&|)]|$))(?:\s+(?:(?:-c|--config|--project|--reporter|-t|--testNamePattern|--root|-r|--dir|--environment|--pool|--shard|--selectProjects)(?:\s+|=)[^\s;&|()`\n]+|(?!(?:-c|--config|--project|--reporter|-t|--testNamePattern|--root|-r|--dir|--environment|--pool|--shard|--selectProjects)(?=[\s=;&|)]|$))-(?!(?:r|-recursive)(?=[\s;&|)]|$))[^\s;&|()`\n]*|\d*[<>]+(?:&\d*|\s*[^\s;&|()`\n<>]+)|[^\s;&|()`\n*?<>]*(?:\.(?:test|spec)\.[cm]?[jt]sx?|__tests__/[^\s;&|()`\n*?<>]+)(?=[\s;&|)]|$)|run(?=[\s;&|)]|$)))*\s*(?=[;&|)`\n]|$))
      use: *ci
      where: *has_ci
      why: *load
    # pytest passes the same way with .py files.
    - match: |-
        (?:^|[;&|(){}`\n!])\s*(?:(?:sudo(?:\s+-\S+)*|nice(?:\s+-n\s*\S+)?|time|env|exec|command|xargs(?:\s+-\S+)*|timeout\s+\S+|(?:ba|z|da)?sh(?:\s+-(?!n(?=\s))\S+)*|do|then|else|if|while|until|!|[A-Za-z_][A-Za-z0-9_]*=(?!\S*(?:\$\(|`))\S*)\s+)*(?:(?:python3?(?:\.\d+)?|uv\s+run|poetry\s+run|pipenv\s+run)\s+(?:-m\s+)?)?(?:[^\s=]*/)?(?:pytest|py\.test)(?=[\s;&|)]|$)(?!(?=(?:\s+(?:(?:-k|-m|-p|-c|-o|-n|-W|--rootdir|--maxfail|--deselect|--ignore|--junitxml|--basetemp|--confcutdir)(?:\s+|=)[^\s;&|()`\n]+|(?!(?:-k|-m|-p|-c|-o|-n|-W|--rootdir|--maxfail|--deselect|--ignore|--junitxml|--basetemp|--confcutdir)(?=[\s=;&|)]|$))-(?!(?:r|-recursive)(?=[\s;&|)]|$))[^\s;&|()`\n]*|\d*[<>]+(?:&\d*|\s*[^\s;&|()`\n<>]+)|[^\s;&|()`\n*?<>]*\.py(?:::[^\s;&|()`\n*?<>]*)?(?=[\s;&|)]|$)))*?\s+[^\s;&|()`\n*?<>]*\.py(?:::[^\s;&|()`\n*?<>]*)?(?=[\s;&|)]|$))(?:\s+(?:(?:-k|-m|-p|-c|-o|-n|-W|--rootdir|--maxfail|--deselect|--ignore|--junitxml|--basetemp|--confcutdir)(?:\s+|=)[^\s;&|()`\n]+|(?!(?:-k|-m|-p|-c|-o|-n|-W|--rootdir|--maxfail|--deselect|--ignore|--junitxml|--basetemp|--confcutdir)(?=[\s=;&|)]|$))-(?!(?:r|-recursive)(?=[\s;&|)]|$))[^\s;&|()`\n]*|\d*[<>]+(?:&\d*|\s*[^\s;&|()`\n<>]+)|[^\s;&|()`\n*?<>]*\.py(?:::[^\s;&|()`\n*?<>]*)?(?=[\s;&|)]|$)))*\s*(?=[;&|)`\n]|$))
      use: *ci
      where: *has_ci
      why: *load
---

# shell-test-harness

How shell work gets tested and landed in this repo. The suite lives in `tests/`; this is the procedure around it.

The founding incident: writing the tmux UI tests destroyed every live tmux session on this machine, twice in one evening. Not because the test code was careless, but because the tests could *reach* the user's sessions at all. Everything below follows from that.

```
    pick a tier  ->  write the test  ->  push  ->  WATCH IT FAIL in CI  ->  CI green  ->  land
                          |                              |
                   host-safe or                    negative control
                   container-only?                   (not optional)
```

**CI is the gate, and the only place an agent session runs a suite.** The PR's CI run is the test run, and the merge queue runs every file before the merge. To iterate, a session may run one named test file here (`tests/run-bats.sh tests/unit/x.bats`, or `make -C tests test-files FILES=unit/x.bats`, unquoted) and the lint of what the branch changes (`tests/lint.sh --changed`, or `--only <file>...`); every suite-level form (`make -C tests test-fast`, `test-unit`, `test-integ`, `test-rust`, `test-ui`, a bats run over a directory or a glob, `tests/docker.sh`, `tests/rust.sh`, in a dotfiles checkout a whole-tree lint (`make -C tests lint`, a bare `tests/lint.sh`, `tests/docker.sh lint`), `cargo test` with no filter, a whole `vitest`, `jest` or `pytest` run) is one of this skill's `metadata.replaces` rows, which `hand_methods.py` denies in an agent session in any repo but those with no pre-merge CI; a human's own terminal never reaches the hook. Why: on 2026-11-23 agent test runs held the workstation at load 40 on 28 cores (about 500% CPU of bats), which held dispatch, while CI already ran the same files (epic ar-4846); one file takes seconds of one core. A change that can break files it does not edit: `gh workflow run tests.yml --ref <branch>` runs them all in CI before the queue does.

## Scope and triggers

Test a shell or TUI surface in this repo correctly, then land it. Covers the three-tier bats suite in `tests/` (unit = sourced functions, integ = the `$SELF --verb` contract, ui = a REAL tmux server), the hard rule that anything starting a real server/daemon runs ONLY in the disposable container, the mandatory negative control (a test that cannot fail is not a test), and the pre-flight checks that stop you clobbering a concurrent session. Use when adding or changing any script under `.local/src/tmux/`, `.local/bin/`, `.config/shared-hooks/`, or a stop-hook check; when asked to "add tests for X", "is X tested", "harness this", "make sure this is tested properly"; or before landing shell work. Do NOT run the ui tier on this machine (it starts real tmux servers and has destroyed live sessions), do NOT trust `TMUX_TMPDIR` or `command tmux` as isolation, do NOT let a gate report success on an empty input list, and do NOT claim a test works until you have watched it fail. Hands landing off to ingest-prs (its Dirty working tree section fans a dirty tree into PRs) and dotfiles-land (public/private routing).

## 0. Pre-flight: are you alone in this checkout?

Several agent sessions share `~/.dotfiles`. Skipping this has already cost a session's work.

```bash
git worktree list          # another session's worktree? a `+` marks a checked-out branch
git branch --show-current  # are you even on the branch you think?
git status --short         # is this dirt yours?
git fetch origin && git log --oneline HEAD..origin/main   # how stale are you?
```

If the shared checkout is busy, or you are about to make a multi-step change, **take a worktree** (the convention other sessions already follow):

```bash
wt new                    # cuts it under ~/.worktrees/, opens a tmux session, lands you there
```

Every worktree lives flat under `~/.worktrees/<repo>-<slug>` - never in `$SCRATCH`, never nested in the repo. If you need raw git rather than `wt`, keep the location and fetch first:

```bash
git fetch origin && git worktree add ~/.worktrees/dotfiles-<name> -b pr/<name> origin/main
```

Restore anything you touched in the shared tree **before** leaving it. Re-`fetch` immediately before each landing step, not once at the start - `origin/main` moved three times during one session, and two planned PRs turned out to be work someone else had already landed. `wt done` from inside the worktree reaps it when the work has landed.

Container caveat: inside a worktree `.git` is a *file* pointing at the main repo, so `tests/docker.sh` mounts the main `.git` read-only. That is already handled; do not fight it.

## 1. Pick a tier

| Tier | What it tests | Runs where |
|---|---|---|
| `unit` | sourced functions, no subprocess | anywhere |
| `integ` | the `$SELF --verb` contract, as a subprocess, against stub CLIs | anywhere |
| `ui` | a REAL tmux server, real keystrokes, rendered screen | **container only** |

Each tier's cost bar, the median case seconds a file stays under, is in `.config/test-tiers/cost.conf`; every run's Summary page lists the files over it (`tests/tier-cost.py`).

Choose by what the thing under test *is*:

- **Pure logic** (parse a row, map a tag to an option, classify a pane) -> `unit`. Needs a source guard in the subject: `[[ "${BASH_SOURCE[0]}" != "${0}" ]] && return 0` above the dispatch. Add it if missing. Source a `.local/bin` subject with `source_untraced` (`tests/helpers/sandbox.bash`), never bare: bats traces every command a bare source runs, about 1 s a test for fleet-dispatch (tests/lint.sh rule 9).
- **A verb's output shape** (`--list` emits 7 tab-separated fields; `--task-op done` shells out to the right command) -> `integ`, using the stubs in `tests/helpers/stubs/`.
- **A test needs its own `gh` or `tmux` answers** -> `gh_script` / `tmux_script` (`tests/helpers/sandbox.bash`): the body is sourced by the shared stub in place of its canned answers. In the unit and integ tiers never write a second `gh` or `tmux` into `$SANDBOX/bin` (the ui tier's `tmux_harness.bash` shim is the one exception).
- **A test needs the run ledger or PR store (`schedules-sync`)** -> `ss_stub` and `ss_answer <verb>.<out|rc|err> <value>`, or `ss_script` for its own body (`tests/helpers/sandbox.bash`; the stub's header lists the `ss.*` files). Never write a `schedules-sync` into `$SANDBOX/bin`; its call log is `calls.log` in the fixture dir.
- **State that IS tmux state** (a window option, a session's existence, what a keypress renders) -> `ui`. There is nothing to assert against a stub here: faking `set-option`/`show-options` only tests the fake.

Prefer the cheapest tier that can actually fail. The suite caught a real routing bug in a 40ms unit test.

## 2. THE CONTAINER RULE

**Anything that starts a real server, daemon, or long-lived process runs only inside `tests/Dockerfile`'s image. Never on this machine.**

`require_disposable_host()` enforces it: it **fails** (never skips - a skip is how a safety tier quietly stops running) unless the image's marker file `/etc/cockpit-test-image` *and* its env marker are both present. There is deliberately **no override flag**.

The suite's entry points, which CI calls and a human may run in their own terminal (an agent session pushes instead):

```bash
make -C tests test-files FILES="$(tests/pr-files.sh unit origin/main | xargs)"   # the unit files the PR CI runs for this change
make -C tests test-fast     # unit + integ, every file: the three-hourly schedule and a manual run run it
make -C tests test-ui       # delegates to docker.sh; never invokes tmux on the host
tests/docker.sh test-container   # everything, in the container
tests/docker.sh lint            # the lint gate, same one CI runs
```

Two "isolation" mechanisms that **do not work** - verified on tmux 3.7b, do not re-derive:

- `TMUX_TMPDIR=<sandbox>` is **ignored whenever `$TMUX` is set** (i.e. whenever you are inside tmux, which is exactly when you work on tmux scripts), and silently falls back to `/tmp` if the directory does not exist.
- `command tmux` still honours `PATH`, so it finds a stub instead of bypassing one.

Only an explicit `-S <path>` / `-L <name>` **flag** isolates a tmux server. That is why the harness installs a PATH shim pinning `-S` (`tmux_shim`) - it covers the *subject's* bare `tmux` calls too, which is the only way to test a script that must keep calling `tmux` plainly.

Exception, and the only one: a subject whose whole job is managing several servers (`tmx`, the Rust front) must keep calling `tmux -L` itself. Use `tmux_passthrough_shim`; isolation is then `TMUX_TMPDIR` **plus** the container, which is sound there because the container has no `$TMUX` and nothing to lose. Never on a real machine.

**Never execute a destructive command to verify the guard that prevents it.** Assert on the guard's *decision* (make it print what it would do), not the outcome of doing it. Running `tmux kill-server` to check whether it was safe to run `tmux kill-server` is what caused the second outage.

## 3. Write the negative control. Not optional.

A test that has never failed is a guess. For every behaviour you claim to cover, break the subject and confirm the test notices. CI is where it runs:

```bash
# invert a binding / transpose two verbs / drop a field / rename a constant, in the subject only
git commit -m "test: negative control, breaks <subject>" <subject> && git push
gh pr checks <N>              # it MUST go red, and the run's Summary must name the right case
git revert --no-edit HEAD && git push   # the PR's next run is green again
```

Do it before `agent-land`, never during it: a PR head that is red while you work on it is normal, and `agent-land` waits only on the head it lands, the revert's green run. A break that needs the test and the subject changed together goes in the same commit and the same revert. The PR body names the red run as the proof. A guard's own close-but-wrong inputs (a quoted phrase, a near-miss path) go in the test as allow cases beside the deny ones, so that half of the control runs in every CI run.

This is not ceremony. Real results from doing it:

- 7 direction assertions were **passing while asserting nothing** - the fixture had 2 sections, so `next` and `prev` were the same operation. Fixed by adding a third and asserting the *exact* landing element.
- Inverting `h`/`l` -> 3 ui tests fail. Transposing the section verbs -> 4 integ tests fail in 53ms. Dropping a wire-format field -> 17 tests fail. Collapsing every tmux world onto one socket -> 10 ui tests fail.

**Rule of three for anything cyclic or ordered**: a fixture needs 3 or more elements, and the assertion must name the expected element. With 2, forwards and backwards are indistinguishable.

## 4. Gate hygiene: silence is not success

Every failure mode in this repo's tooling has been *silent success*. Watch for it:

- A gate that derives its input list at runtime must treat an **empty list as failure**. `tests/lint.sh` once reported "clean" having checked zero files, because `git ls-files` failed. "Nothing to check" and "everything passed" print the same green.
- A **skip** in a safety tier is how it quietly stops running. Fail instead.
- After writing a config key, **prove something reads it** - change the value and observe different behaviour. `severity=` in `.shellcheckrc` is silently ignored (it is CLI-only), so the lint gate looked configured while every warning still failed the run.
- Any suite driving an interactive tool needs a **wall-clock cap** (`UI_TIMEOUT`). bats has no per-test timeout, and a test that reaches an attach path (`tmux attach` with no terminal) blocks *forever* rather than failing - one wedged a run for 10 minutes and reported nothing.
- Before asserting "unknown verb is rejected", read the dispatch's **default arm**. A catch-all that treats the word as *data* is not an error path: in `tmx` a bare word is a server name, so `tmx not-a-verb` is a valid request that attaches and hangs.

## 5. Run the gates

The gate is the PR's CI: push, and `agent-land` waits for the `gate` check, which is red unless every job ran and passed. Nothing runs on the host first.

Only the human runs the `gh variable` commands this section names (`ci.md`, Runners).

The lint ratchet lives in `tests/lint.sh` (`SEVERITY`, currently `error`), shared by make and CI so a local green cannot mean a CI red. Move it one notch per PR - `error -> warning -> info -> style` - and re-measure before each step; do not jump to `style`, that is a permanently red check nobody reads.

CI (`.github/workflows/tests.yml`), under the doctrine in `~/.local/src/docs/ci.md`; this repo's PR budget is a p90 of 9.5 minutes of gate work (each run's critical chain with its queue taken out, `schedules-sync work`), and each job's own `timeout-minutes` in `tests.yml` is its hang guard, never a lever. Every job but `queue-bin` (always GitHub-hosted: the fast shards download its upload; ci.md, Runners) and a merge queue run's (all GitHub-hosted) runs where the repo variable `LINUX_RUNNER_LIGHT` says, by the human's decision (2026-11-23, ar-5018, after the account sat at its hosted parallel-job cap with 105 jobs queued): set to `["self-hosted","light"]` it is the home pool, whose runners need only docker; deleted (`gh variable delete LINUX_RUNNER_LIGHT -R BlackNBrownStudios/.dotfiles`) it is GitHub-hosted `ubuntu-24.04`, free on this public repo. A fork's PR always runs hosted, since a pool runner would run a stranger's code on the LAN, and no other PR does (no label routes a run; ci.md, Runners); the `runs-on` is written once, as the YAML anchor `&pool` on the first job, and every other job is `*pool`; `fleet-agent.yml`'s image job copies that choice, and `tests/unit/ci_gate.bats` pins the copy. The exceptions are `fast`, `lint` and the `rust` job's lint part, which always run GitHub-hosted on 4 cores. Every job's tools come from the one test image (`tests/Dockerfile`, cached by `.github/actions/test-image`), so a `tests.yml` step never installs a tool on the runner or asks which runner it is on (`tests/unit/ci_gate.bats` checks the installs).
- `fast`, on GitHub's runners, in a job list written in `tests.yml` and never computed (`unit/ci_gate.bats` fails on a computed matrix). A pull request runs three jobs (two unit, one integ) over the files in `tests/broad.txt`, the bats files it edits and the files `tests/pins.txt` pins to a path it changes (tests that pin a path's exact calls without naming it: #7249 changed `forge-pr.sh` and only the merge queue ran `agent_land`, ar-11991). The merge queue, the three-hourly schedule and a dispatch run every file once, in fixed shards dealt in name order, so nothing merges without the whole suite. Why: picking tests per change took about 12,500 lines, and its misses were found in the queue anyway (ar-7175). A PR green and its queue run red is a test the PR did not run: read the queue run's log, fix it on the branch, queue it again.
- A shard near its 10 minute guard: split its heaviest file in two (`<file>_part2.bats`, its setup in a `common.bash` both load), since a file never spans shards. Off a pull request bats stops 45 s before the guard (`SHARD_DEADLINE`, `tests/Makefile` test-files), so a slow shard still uploads its JUnit and lists the files it did not reach.
- The image has four stages, `lean` (lint) -> `editors` (adds bun and nvim, 65 MB: the fast shards) -> `rust` (the notes job) -> `full` (ui, rust and every local run), and each job's env `TEST_IMAGE_KIND` in `tests.yml` names the smallest one with what it runs (`unit/ci_gate.bats` checks the list). Why: every job loads its image, and the 943 MB full one timed out every job in the restore on 2026-11-25 (ar-5632). A tool goes in the earliest stage whose jobs need it; a new job names its kind. A pool runner now pulls the image from the LAN registry (hc-1067, home-config `apps/ci-registry`, the push store with login) when the `CI_REGISTRY_PASSWORD` secret and `CI_REGISTRY` variable are set, and a pull that fails fails the job within about 6 minutes, with no cache restore or build behind it (ar-5959); hosted runners cannot reach the registry and restore from the cache or build. Once pool runs prove the pull, the cleanup row removes the stages. The `image` job runs first in every run and is the one place a pool pod builds: it asks the registry for the four stage tags (a manifest read, about 20 s with the pod) and builds and pushes what is missing, and every job that loads the image `needs` it (`unit/ci_gate.bats`). Why: when the tag changed on 2026-11-25, 34 pods missed the registry at once, 20 of them built and pushed it, and the notes job cold-built the rust stage under its 10-minute guard and was killed before it could push, so the stage stayed missing (ar-5740). A pool pod's load job never builds and no load job pushes. A run on a Dockerfile change, or the first one of an ISO week, spends the cold build in `image` once; if that passes its guard, split the build, never raise the timeout.
- `lint` runs in the lean image as its job container when the repo variable `LINUX_RUNNER_JOB_POD` is set (`["self-hosted","linux","x64","job-pod"]`, home-config `arc-repo-dotfiles-pods`) and the `image` job found the image in the registry. The node's containerd pulls it once for every job pod on that node, where each dind pod docker-loaded its own 1 GB (ar-6016: deskslim-1/2 at 31-54% iowait). `tests/docker.sh` then runs in place, and their test-image steps skip. Otherwise, as on a fork, a registry miss or with the variable deleted, they run on `&pool` as before (`&job-pod` falls back to it; `unit/ci_gate.bats`). `notes` runs the same way in the rust stage (the image job's `rust-image`), because on a dind pod each step's `docker run` waited minutes on the node's disk before its command started (ar-6999); its `NOTES_BIN` is repo-relative, since `/work` exists only in a docker run, and `tests/Makefile` resolves it. `ui`, `fail-before` and `rust` run the same way, `rust` on its own 4-core set, so no job loads the image inside its own pod (`unit/ci_gate.bats`).
  - The `image` job names both the image and the job-pod pool (its `job-pod` output), and `&job-pod` reads only those, so the pool and the container always agree. A merge queue run is all GitHub-hosted (`~/.local/src/docs/ci.md`), where both are empty. `rust` reads its set from the `rust-pod` output beside its `full-image` the same way, so what follows holds for `LINUX_RUNNER_RUST` too. A `--failed` rerun reuses the image job and its outputs, so it goes back to the job pods even after the variable is deleted: to roll a red run off them, rerun the whole run (`gh run rerun <id>`) or push a new head, so the `image` job reads the variable again. A run reads the variable when it is created, not when its `image` job starts, so a run queued before the delete still goes to the job pods: rerun it whole too (main run 45717307293, created 22:55:51Z, ran its fast shards on the job pods after the 22:57:11Z delete). Why: on 2026-11-25 two `--failed` reruns after the rollback (45699808153, 45700315154) took the old image but read the deleted variable for their runner, ran the job container on a `&pool` runner, and lint-files found no usable git repository.
- `fail-before` on a pull request whose title type is `fix`: each new or changed case in `tests/unit` or `tests/integ` runs in a worktree of the merge base, and one must fail there, from the bug and not from a missing command, file or helper or a syntax error (`tests/fail-before.patterns`). The rule is in the header of `tests/fail-before.sh`, the verdict per case on the run's Summary. Red with "passed on base": the test does not reproduce the bug, so make it assert what the bug got wrong. Red with "a missing piece": the test calls something only the fix adds, so drive the bug through what the base already has, or the PR adds a feature and its title type is not `fix` (retitle it and rerun the whole run, `gh run rerun <id>`: the `image` job reads the title and decides whether `fail-before` runs, and a `--failed` rerun reuses that answer). A fix PR that changes no case (a flaky-test fix, a deleted test), like any PR not titled `fix`, skips the job ("nothing to check" on the Summary page), and the gate reads that skip as passed because the `image` job named it idle; a bug whose own symptom is a shell error reads as a missing piece, so assert on the output the fix changes instead. A changed file that reads `NOTES_BIN` runs against a notes built for the job (rust stage, the `notes-bin` action, `NOTES_BIN` set inside the container), not skipped; that notes is built from the PR's merge commit, so a bug fixed in `notes-cli`'s own source reads as passed on the base: give such a fix a case that drives it without `NOTES_BIN`. The base's `.local/bin` links into the workspace's build (agent-queue, claude-acct, agent-ask, fleet-bench) run the base's own build, which CI puts at `FAIL_BEFORE_BASE_BUILD` (when the fix touches their inputs, from the LAN registry, or the `queue-bin-base` job's build when the registry lacks them); a hand run of `tests/fail-before.sh` without it leaves those links dangling, so a case that runs one reads as a missing piece: build the base's fronts into `<dir>/.local/src/target/release` (a base from before the one workspace, ar-10965: `<dir>/.local/src/fleet/target/release`) and set `FAIL_BEFORE_BASE_BUILD=<dir>`.
- `ui` in the same image you used locally, `lint` likewise, plus a daily tmux-version drift sweep in the 04:17 schedule run. There is no `push` trigger (a branch gets its coverage from `pull_request`, and main's full suite is the schedule run), so a red on main shows first in the schedule run (or a fix PR's `fail-before` job, for its own tests). That run alone saves the cargo cache, and it and the merge queue save the notes binary, so a merge that changes a cache key (`Cargo.lock`, `tests/rust-toolchain`, `tests/Dockerfile`, the crate inputs) leaves PRs cold until it: `gh workflow run tests.yml -R BlackNBrownStudios/.dotfiles --ref main` warms it.

The `rust` job runs `make test-rust` on every crate, on a pull request, in the merge queue and on main. On a pull request and in the merge queue it is two jobs at once, `tests` (`cargo test`, the phone harness, the Tilecast schema) and `lint` (`clippy`, `fmt`), because one `target/` runs one cargo at a time and clippy waiting for the tests took the gate past its budget (ar-10888); main runs one part, `all`, which alone saves the cargo cache, so a save holds what both parts restore. The picked members of the `.local/src` workspace share one `cargo test` (`cargo_runs` in `tests/rust.sh`; one with default features on, `fleet`, runs alone), because a test run per member rebuilt the shared crates for each one's features (ar-11425). On a pull request `clippy` takes the same groups; in the merge queue and on main it takes each member alone, which is what fails when one uses a feature only another declares. A later cargo call in the job selects the same packages (`tests/rust.sh --packages`), or it builds them again. A crate that reads a new file outside its directory adds a line there (`unit/pick.bats` fails until it does). `fmt` and `clippy` block every run, pull requests included (clippy was main-only from #2086 to this change, and a lint then reached main red first); `shfmt` is gone. Measured 2026-11-16 from `~/.local/state/ci/jobs.jsonl` (successful jobs, started to completed), 24h windows around #2057 (test image built once per content hash), #2086 (fmt blocks, clippy main-only, shfmt deleted) and #2090 (toolchain pin; all three merged 2026-11-13 to 14, so a window cannot split them): the lint job went from p50 130 s / p90 149 s to 102 s / 126 s, all of it in the first window after #2057 (its `lint` step 122 s to 79 s, plus a 14 s image restore step); dropping shfmt moved it about 2 s. A rust job that runs the crates (Rust gate step at least 30 s) went from p50 272 s / p90 320 s to 224 s / 254 s on PRs (n=30 and 41) and from 290 s / 332 s to 270 s / 304 s on pushes (n=45 and 86), where clippy still runs. The PR figures are the clippy-free interval; with clippy back on PRs the PR job returns toward the push figure. Judge the rust job by those jobs only: most PRs skip the crates, so the all-jobs p50 follows the share that ran them (29% to 28%, 59% on 11-14).

The `notes` job (the bats cases that need a real notes binary) runs every step on every run. The built binary has its own cache, keyed on notes-cli, its path dependencies, `tests/rust-toolchain` and `tests/Dockerfile`, so a run whose sources match main's skips the shared cargo restore and the build. The time budget is in the comment above `notes:` in tests.yml, and `unit/ci_gate.bats` checks the gating and the key (ar-5836).

The break-the-code check, `.github/workflows/mutants.yml` running `tests/mutants.sh` (cargo-mutants, in the image's `rust` stage), is not a gate: nightly it breaks each Rust function merged to main that day, one change at a time, and the run summary lists every break no test noticed; it goes red only when a function had every break missed. By hand on a branch: `gh workflow run mutants.yml --ref <branch>` (its diff against main), `-f file='fleet/src/dispatch/**'` for a whole glob, `-f sample=100` for 1/100 of it. A port PR fixes or explains each miss on its diff; a break no test could see is named in `.local/src/.cargo/mutants.toml` (`exclude_re`) with its reason.

### Troubleshooting

| Symptom | Cause and fix |
|---|---|
| A run is red with `File size limit exceeded`, often with `Executed N instead of expected M tests` | A test or its child wrote one file past the 64 MiB cap in `tests/run-bats.sh`: most often it prints without end, such as a debugging `set -x`. Stop the output; a test that truly needs a bigger file raises its own soft limit (`ulimit -S -f <KiB>`) |
| A shard ends red with GNU parallel `Cannot append to buffer file ... Is the disk full?` or `run-bats.sh: FAIL: that is at or past the N% limit`, its tests all `ok` | The shard's `/tmp` is 1 GB of memory and bats keeps every test's dir until the run ends. `tests/run-bats.sh` (CI only) names the files holding the most under that line: cut what their tests or `tests/helpers/sandbox.bash` copy into each sandbox, never the limit. Every unit, integ and files run in CI also logs `/tmp (tmpfs) holds N of M MB`; the ui tier does not go through `run-bats.sh` |
| Nearly every merged PR counts red in fleet-bench (first pass near 0) while its `shell tests` run is green | A PR-only workflow ends `startup_failure` with 0 jobs on every PR. fleet-bench counts `startup_failure` red (`failed` in `.local/src/fleet/src/bench/review.rs`), the workflow is not a required check so agent-land lands past it, and no main run carries it, so the main health read (`.local/src/fleet/src/streaks.rs`) never sees it. Count each workflow's non-green PR runs per day (`gh run list -R BlackNBrownStudios/.dotfiles --created <day> -L 1000 --json workflowName,conclusion`); the run page's annotation names the cause. 2026-12-03..07: GitHub began blocking `pull_request_target` on public repos on 2026-12-02 with no commit of ours (last green gate guard run 46956745798 at 12-02 19:51 UTC, first `startup_failure` 47007236619 at 12-03 00:55 UTC), so `gate-guard.yml` started 0 jobs on every PR run and first pass by merge day fell from 42/70 (12-02) to 0/46, 0/12, 0/101, 1/85 and 14/194. #5016 (34a538dd1f, 12-08 05:30 UTC) moved it to `pull_request` (last `startup_failure` 47994540761 at 05:28 UTC, first green 47958388936), and 12-08 onward read about 0.80 (ar-9630); the `tests/unit/ci_gate.bats` case "gate guard runs on pull_request in this public repo" fails a return to `pull_request_target`. The `shell tests` reds of those days (47196197804, 47583633217, 47947959837) were the usual 6 to 36 a day, and main's red daily runs 12-03..08 were the tmux drift sweep; neither was the cause. |

## 6. Land it

One concern per PR. Hand off rather than improvising:

- **`ingest-prs`** ("Dirty working tree") - fan a mixed dirty tree into scoped PRs.
- **`dotfiles-land`** - decide public `~/.dotfiles` vs private `~/.dotfiles-private` (`git check-ignore` decides; a cross-repo change is two PRs).
- **`gh-workflows`** - PR mechanics.

Then update the durable layer, which is not optional either: a lesson in `~/.agent/lessons/{project}.md` for anything a future session would otherwise re-derive, and this SKILL.md when the procedure itself changed. A lesson records what happened; the skill is what the next run actually reads - patch the source, not just the diary.

## Coverage: aim at risk, not at line count

Coverage that ignores blast radius is theatre. Rank by what a bug *does*:

1. Scripts that **delete** things (`wind-down`, and any future reaper) and whatever they consult to decide what to spare. A detector that finds dead windows should only REPORT, printing the `kill-window` command instead of running it, because a false positive there costs a scrollback nobody can recover.
2. Scripts whose purpose **is** a safety property (`tmx` - the socket split bounds a kill's blast radius; assert it, do not leave it as a comment).
3. Everything the user touches daily.
4. The rest.

A guard that **fails open** deserves a test pinning its vocabulary to a literal. `tmux-tags protected` reads window options; `has_tag` on a missing option is simply false, so any drift between the tag a user sets and the option the guard reads means a pinned window is reaped anyway, on a timer, with no error.

## Boundaries

- Never run the `ui` tier, or any real-server test, outside the container. No override flag exists; do not add one.
- Never `git checkout-index -a -f` to "tidy up" - it overwrites the working tree from the index and destroys unstaged work. `git reset` (mixed) unstages safely. Tar the dirty tree before any multi-step git surgery.
- Never push or merge another session's branch to satisfy a hook. Report it instead.
- Never claim something is verified without the CI run that shows it. If a tier could not run, say which and why.
- Never run a test suite on the workstation from an agent session: one named file to iterate, then push and read CI.

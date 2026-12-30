# Repo layout

Where things go in a repo: code, tooling, config, tests and docs. A project's own `docs/architecture.md` holds its layout table and the stage check reads it; this doc holds the rules every repo's table is held to. `content is data` (global `CLAUDE.md`) says rosters and tuning live in config; this says where that config lives.

Each rule is one line with its why and its check. `repo-layout-check <repo>` runs the rules marked `tool`, and `systems.md` calls it from a `docs` row, so `project-stage-check <name> --systems --system docs --file` files one story under the project's `epic(docs)` when the row fails. The story names the failing row, not the gaps: run `repo-layout-check <repo>` for the list. A rule marked `review` is read by `stack-review` (3c, structure) and in code review.

## Rules

1. The top level is the stack's code roots, `scripts/` for repo tooling, `config/` for shared data, `docs/`, `tests/` when tests are not colocated, and files whose tool fixes their path (`package.json`, `Packages/manifest.json`, `.github/`, `renovate.json`). Every top-level entry has a row in the layout table. Why: platform's root has 51 entries and nothing says why each is there. Check: tool.
2. `scripts/` (or `tools/`) holds one folder per subsystem and no loose files (a `README` or a dotfile such as `.gitkeep` may sit at the top). Why: the playground's release code is five loose files beside a `release/` folder, and `build.sh` sits beside `build/`. Check: tool.
3. A subsystem folder owns its code, its own config and its tests, so moving or deleting it is one directory. Why: modular means one place to look. Check: review.
4. Config read by more than one subsystem, or by product code, lives in `config/<topic>/`, never in one reader's folder, in `docs/`, or at the root. Product code never reads a path under `scripts/`. Why: `night.json` in the playground's `scripts/`, `docs/operations/perf-budgets.json` read by Unity tests, and `scripts/build/games/*.json` read by 25 files plus `BuildGame.cs`. Check: tool for a config-shaped file (json, yaml, yml, toml, txt, conf) at the top of `scripts/` or `tools/` or anywhere under `docs/`; review for the rest.
5. A roster or set has one file, and code reads that file instead of restating it as a constant. Why: the playground's nightly workflow list lives in five places. Check: review.
6. One test layout per repo, stated in the layout table. Why: the playground has `scripts/test/tests/` plus 15 test files colocated with their code. Check: review.
7. Generated files, locks and runtime state are not tracked. Why: `.notes` tracks `.inbox.lock` and `.wrangler/cache`. Check: not yet.
8. The layout table sits in `docs/architecture.md` under `## Layout`, its first column backticked paths, one row per top-level entry and per `scripts/` or `tools/` subsystem folder. A row whose path is no longer tracked is a gap too. Why: `systems.md` already requires that doc, so this adds no file. Check: tool.

A stow repo such as dotfiles mirrors `$HOME`, so its table documents that tree. Rule 2 applies to a `scripts/` or `tools/` folder; in a stow repo the same rule is the subsystem folder: `.local/bin` holds what is on PATH, a one-file command or a link to a tool's entry point, and a tool with more than one concern is a folder `.local/src/<tool>/` (rule 3: its entry point, which sources `lib/<concern>.sh` for its own code so every function stays in one process with its locks and globals, and `docs/`), as `.local/src/agent-run/` is, with code two or more tools share in `.local/lib/`. Why: fleet-dispatch grew to 11,016 lines in one flat file while this doc allowed a flat `.local/bin`. Check: `shape-grow` holds each code file under `.local/bin`, `.local/lib` and `.local/src` to its repo's `.config/shape-grow/size.conf` caps (a file or function over its cap does not grow), so a tool grows by a new file in its folder; the fleet tools still flat in `.local/bin` move under epic ar-6688. A table path may be a shell glob (`*.md`), so one row can cover a family of root files. A project that is a folder of a monorepo is not checked on its own: the monorepo's own project entry is.

## Doc files

The docs every repo carries, as one picture. A line ending `[row: ...]` is checked by that `docs` row of `systems.md` (`project-stage-check <name> --systems --system docs`); any other bracket names the one home of its rule. `tests/unit/doc_files_picture.bats` fails when a `docs` row has no line here, or a line names a row that is not there.

```
<repo>/
  AGENTS.md            rules for this repo only, read by every CLI; under the
                       context budget; no restated global rule
                       [row: Root AGENTS.md and CLAUDE.md are each under]
                       [no restated rule: agent-core context-guard, skill-drift --dups]
  CLAUDE.md            "@AGENTS.md" plus Claude-only lines; absent when the repo
                       has nothing repo-specific
                       [row: A root AGENTS.md comes with]
  README.md            what it is, build, run, test, troubleshooting
                       [row: A README with build] [row: A troubleshooting section]
  .mcp.json            the MCP servers this repo uses          [global CLAUDE.md, Standards]
  .claude/rules/*.md   optional, path-scoped subtree rules     [tests/unit/claude_rules.bats]
  docs/
    README.md          index linking every doc and subdirectory [row: A docs index]
    architecture.md    system shape plus the ## Layout table
                       [row: docs/architecture.md] [row: The tracked tree meets layout.md]
    standards.md       at most 15 rules, one line each with a why,
                       or one line linking the shared standards.md [row: A standards file]
    operations/        usage doc for what the human operates, with troubleshooting rows
                       [row: A troubleshooting section]

per project, outside the repo (homes per the global CLAUDE.md Memory Routing table):
  ~/.agent/anchors/<p>.md          front door: URLs, decisions   [project-map-doctor]
  ~/.agent/lessons/<p>.md          corrections                   [global CLAUDE.md, Memory Routing]
  ~/.agent/plans/<p>/              plans                         [planning.md]
  ~/.notes/lab/.../<p>/summary.md  status line                   [lab-status]
  board: epic(docs) row            where a failing docs row files [project-stage-check --file]
```

The budget numbers are in `.config/context-budget/budget.conf` of the dotfiles repo, read by `agent-core context-guard` and by the `docs` rows. A folder of a monorepo is held to the rows that read its own folder; the root-file rows apply at the repo root.

## The table

```
## Layout

| Path | Holds |
| --- | --- |
| `scripts/` | Repo tooling, one folder per subsystem |
| `scripts/release/` | Release gate and publish |
| `config/` | Config read by more than one subsystem |
| `docs/` | These docs |
```

`repo-layout-check` matches a tracked top-level entry to a row by its path with the trailing `/` dropped. A row may name a path at any depth, or a shell glob, and must match something git tracks. dotfiles runs the check as a Rust test, `layout_check::tests::this_repos_tree_meets_its_layout_table`, in CI's rust job.

## Changing this doc

A new rule cites the failure it prevents in its why, names its check, and the doc stays under 15 rules. A rule a tool checks changes together with `repo-layout-check` and its test, `tests/unit/repo_layout_check.bats`.

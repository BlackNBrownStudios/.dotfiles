# Project systems

What each part of a project is, and the criteria that say it is built to standard. This is one level below `stages.md`: a stage says how far along the whole project is, and a system says how well one part of it is built.

- A system id is the area of an epic row, as in `epic(ui): live main menus`. Every feature therefore sits under a system, and a project breaks down as project -> system -> feature -> story -> work item -> PR.
- The layers: `base` applies to every project, then the overlay for its type (`game`, `app`, `infra`, from `type` in `project-map.json`, the same field `stages.md` reads). `store` is one more overlay, for a project that ships through a store as `stages.md` defines it, so a k8s-only app does not take the `store` system. A project's own parts map up to these ids where its code lives. A project whose parts fit no id here (agent-runtime's dispatch or sessions) declares its own under `systems` in its `project-map.json` entry, as `{"<id>": {"is": "<one line>", "aliases": ["<area word>"]}}`; an entry named after an id in the table that applies to the project only adds aliases to it, and naming one that does not apply is an error. An alias names one system and is never itself a system id. The list is per entry, never inherited from a parent repo's entry. `project-stage-check <name> --list [--json]` prints the vocabulary, the table's ids that apply (its type, and `store` when it has a store target) then the project's own, each with its aliases; it is the list a row's area is chosen from, and the one the triager and `notes ptask` read. `--system` and Criteria rows cover only the table's ids, since an own system has no criteria. For the games, each playground `systems` id (`match-hud`, `shop`, `world`) carries its system in the playground's `docs/authoring/adding-a-game-systems.md`, and this doc does not list them.
- `project-map doctor` FAILs each project whose list does not build, and the private repo's CI runs it on every change to the map.
- What an epic is, the standing `<system> to standard` epic every unlinked leaf falls back to, and how a system's progress is counted: `lifecycle.md`, "What an epic is".
- `project-stage-check <name> --systems` runs the Criteria rows that apply to the project. It prints one line per row and met/total per system. `--system <id>` runs one system, and `--json` prints the counts and each row. It exits 1 when a row FAILs.
- A criterion that cannot apply to one project (black-dev has no database, so `data` "Schema changes are migrations in the repo" has nothing to migrate) is marked in that project's `project-map.json` entry, never met with a placeholder file: `"not_applicable": [{"system": "<id>", "criterion": "<the Criterion text>", "why": "<why it cannot apply>", "until": "<the change that ends the mark>"}]`. The row then reads `N/A` with its why and until, counts in neither met nor total, is never filed as a gap, and `--file` closes an open agent row for it as it does for a PASS. A mark with no why or until exits 2. A mark whose check passes reads PASS with a warning to delete it, and one naming no system or no row that applies (a reworded criterion) warns on stderr and is ignored, so the row FAILs and is filed again. The list is per entry, never inherited. When the `until` change lands, the session that lands it deletes the mark.
- A stage that requires a system calls it from a `stages.md` row (`project-stage-check "$NAME" --system docs`) and does not copy its predicates. A requirement that is only about a stage, such as a CHANGELOG for beta, stays in `stages.md`.

## Systems

| System | Applies | What it is |
| --- | --- | --- |
| ci | base | Build and CI: a clean build from a fresh clone, and the checks every PR runs |
| tests | base | The automated tests and where they run |
| deploy | base | How a build reaches each target, and how it rolls back |
| telemetry | base | Logs, errors, crashes and health signals from running builds |
| docs | base | The README, the architecture doc and the standards a contributor reads first |
| security | base | Secrets, dependencies and who can reach what |
| gameplay | game | The core loop and its content: modes, rules, levels, progression |
| ui | game, app | Screens, menus and HUD: navigation, layout at every size, text |
| input | game | Controls on every supported device, and rebinding |
| netcode | game | Multiplayer: hosting, joining, state sync, authority, the dedicated server |
| save | game | What persists between sessions, and how it survives an update |
| audio | game | Music, effects, the mix and the volume settings |
| perf | game, app | Frame time, load time and memory against a budget on the target hardware |
| look | game | Art direction: style, palette, lighting and effects, one consistent look |
| onboarding | game, app | The first minutes: first-run flow and tutorial |
| store | store | Store listings, content rating and release channels |
| auth | app | Sign-in, sessions and roles |
| data | app | Schema, migrations, backups and retention |
| payments | app | Purchases and subscriptions, verified server-side |
| recovery | infra | Rebuilding the host or service from nothing: backups, restore, runbook |

## Criteria

A row's `Applies` narrows it inside its system: a `ui` row for `game` only skips apps. The `Check` cell is written and run exactly as in `stages.md` "Requirements": a backticked shell predicate run from the project's root with `NAME`, `TYPE`, `REPO`, `ROOT` and `LAB` set, `human`, or text naming what checks it today. For a game in the playground, `ROOT` is its folder (`Assets/Games/DodginBalls`), so a row that reads the game's id uses `$(basename "$ROOT" | tr '[:upper:]' '[:lower:]')`.

| System | Applies | Criterion | Check | Why |
| --- | --- | --- | --- | --- |
| ci | base | A CI workflow in the repo runs on every PR | `repo_files \| grep -Eq '^\.(github\|forgejo)/workflows/[^/]*\.ya?ml$'` | A check that only runs on a laptop is skipped on the day it matters |
| ci | base | The merge gate finishes in minutes; the full suite runs on main or nightly | not yet: needs the forge API (`ci-cleanup` measures it by hand) | A gate past an hour holds every PR behind it; the doctrine and each repo's budget are in `~/.local/src/docs/ci.md` |
| tests | base | Automated tests are in the repo | `repo_files \| grep -Eqi '(^\|/)(tests?\|__tests__\|spec)/\|\.(test\|spec)\.\|Tests?\.cs$'` | Untested code is re-broken by the next change to it |
| tests | game | A play test loads the game and plays a round headless | not yet: `EveryGameLoadsPlayTests` covers the load only | Most game breaks only show once a round is running |
| deploy | base | Deploys are a script or workflow, never hand steps | not yet | A hand step is the one that gets skipped under pressure |
| deploy | base | The deploy doc says how to roll back | `doc_grep '(^\|[^a-z])roll(ed\|ing)?[ -]?back' docs/operations \|\| repo_grep '(^\|[^a-z])roll(ed\|ing)?[ -]?back' docs/operations` | A rollback first worked out during an outage takes hours |
| telemetry | base | Errors and crashes from running builds reach a place the human reads | not yet | A fault nobody sees is found by a user |
| docs | base | A README with build, run and test | `t="$(doc_text README.md)" && grep -qi build <<<"$t" && grep -qiw run <<<"$t" && grep -qi test <<<"$t"` | It is the first thing a new contributor or agent reads |
| docs | base | `docs/architecture.md` | `doc docs/architecture.md` | Without it every session rebuilds the system's shape from the code |
| docs | base | A standards file of at most 15 rules, one per line (`standards.md` or `docs/standards.md`), or a link to the shared `standards.md` | `f="$(doc_files \| grep -Eix '(docs/)?standards\.md' \| head -1)"; if [ -n "$f" ]; then [ "$(doc_text "$f" \| grep -cE '^(- \|[0-9]+\. )')" -le 15 ]; else doc_grep '\]\([^)]*standards\.md\)' README.md AGENTS.md docs; fi` | Review has nothing to hold a change to without one, and the word "standards" in a README is not a file: 10 repos passed that way with none |
| docs | base | Root `AGENTS.md` and `CLAUDE.md` are each under the context budget in `.config/context-budget/budget.conf` | `[ "$ROOT" != "$REPO" ] \|\| ! for f in AGENTS.md CLAUDE.md; do [ "$(repo_text "$f" \| wc -c)" -le "$(budget repo)" ] \|\| echo "$f"; done \| grep -q .` | The file loads on every turn: brightsign-fleet-platform's `AGENTS.md` is 37.5 KB, three times the budget, and nothing but an edit-time warning read it |
| docs | base | A root `AGENTS.md` comes with a root `CLAUDE.md` whose line `@AGENTS.md` imports it (a repo with no `AGENTS.md` is not asked for one) | `[ "$ROOT" != "$REPO" ] \|\| ! repo_files \| grep -qx AGENTS.md \|\| repo_text CLAUDE.md \| grep -qx '@AGENTS.md'` | Claude Code reads `CLAUDE.md`, not `AGENTS.md`: dotfiles-private had the one and not the other, so Claude never loaded its rules, and binks-agent-orchestrator's `CLAUDE.md` copied its `AGENTS.md` and drifted |
| docs | base | A troubleshooting section for what the human operates: a heading in `README.md` or in a doc under `docs/` | `doc_grep '^#+ .*troubleshoot' README.md docs` | The costliest fixes are lost first: a problem solved once is a row, not a rediscovery (global `CLAUDE.md`, Standards) |
| docs | base | The tracked tree meets `layout.md`: every top-level entry has a row in the `## Layout` table of `docs/architecture.md`, every row names something tracked, `scripts/` has no loose files, and no config file sits at its top or under `docs/` (a folder of a monorepo is checked through the monorepo's own project) | `[ "$ROOT" != "$REPO" ] \|\| repo-layout-check ${DOC_REF:+--ref "$DOC_REF"} "$REPO"` | Every repo worked out its own layout: config at the root, in `scripts/`, in `docs/`, and 7 repos with no layout statement (`layout.md`) |
| docs | base | A docs index, `docs/README.md`, that links each doc in `docs/` and each subdirectory by its path | `t="$(doc_text docs/README.md)" && doc_files \| T="$t" awk 'sub(/^docs\//, "") { k = index($0, "/") ? substr($0, 1, index($0, "/")) : $0; if ((k ~ /\/$/ \|\| k ~ /\.md$/) && k != "README.md" && !index(ENVIRON["T"], k)) bad = 1 } END { exit bad }'` | A doc no index links is a doc nobody finds, and a second copy gets written beside it |
| security | base | No secret files are tracked | `git -C "$REPO" rev-parse --git-dir >/dev/null && f="$(repo_files)" && ! grep -Eq '(^\|/)\.env$\|\.pem$\|\.key$\|id_rsa' <<<"$f"` | A committed secret is leaked for good once pushed |
| security | base | A secret scan gates commits or PRs | `repo_grep 'gitleaks\|trufflehog\|secret scan' .github .forgejo .githooks .pre-commit-config.yaml` | People do not spot a token in a diff reliably |
| security | game, app | Dependencies pinned by a lockfile | `repo_files \| grep -Eq '^(pnpm-lock\.yaml\|package-lock\.json\|Packages/packages-lock\.json\|Cargo\.lock\|uv\.lock\|poetry\.lock\|([^/]+/)?requirements[^/]*\.lock)$'` | An unpinned dependency changes the build without a commit |
| gameplay | game | A design doc for the game in `docs/games/` | `repo_files \| grep -qi "^docs/games/$(basename "$ROOT")"` | The rules must be readable without opening the editor |
| gameplay | game | Tuning numbers live in config files that the code reads | human | Content changes without a code change (content is data) |
| ui | game, app | Every screen works with keyboard and gamepad or touch, no mouse needed | not yet | A screen the controller cannot reach is a dead end on a console or phone |
| ui | game, app | Layouts hold at every supported resolution and aspect | not yet: `ui-audit` checks it by hand | Most UI bugs are a size nobody tried |
| ui | game, app | Player-facing text comes from one table, ready to localise | not yet | Strings spread through code cannot be translated or proofread |
| input | game | Every action works on keyboard and mouse and on a gamepad | human | Players use whichever they have |
| input | game | Bindings can be changed in settings and are kept | not yet | Fixed bindings shut out players with other layouts or needs |
| netcode | game | The dedicated server image is named in the build profile | `repo_text "config/games/$(basename "$ROOT" \| tr '[:upper:]' '[:lower:]').json" \| jq -e '.image'` | Hosting on a player's machine does not scale past friends |
| netcode | game | Plays at 150 ms latency and 2% loss without visible rubber-banding | human | Real players are not on a LAN |
| save | game | Saved data carries a version, and an old save loads after an update | not yet | An update that wipes progress loses the player |
| save | game | A crash mid-save never corrupts the save | not yet | A corrupt save loses more than the session did |
| audio | game | Master, music and effects volumes in settings, kept between runs | not yet | Players mute a game they cannot balance |
| audio | game | Every screen and core action has sound | human | Silence reads as broken |
| perf | game, app | A budget written down per target: frame time, load time, memory | not yet | Without a number, slow is an opinion |
| perf | game, app | A test holds the build to that budget | not yet: per game today (`ApociseumSweepPlayTests`) | A budget nothing checks drifts one change at a time |
| look | game | The game's doc states its taste (aim, references, palette, light, what it must never look like) | `repo_files \| grep -i "^docs/games/$(basename "$ROOT")[^/]*\.md$" \| while read -r f; do repo_text "$f"; done \| grep -qi '^## Taste'` | Without one, every new asset pulls the style a different way and every review grades against a guess |
| look | game | Each named view graded against the taste and the repo's look review tests, from screenshots | human | Drift is visible only next to the reference (`game-eval`) |
| onboarding | game, app | A new player reaches the core loop without outside help | human | Players who are lost in the first minutes do not come back |
| store | store | The listing text and art are kept in the repo: a `store/<id>/<store>/listing.json` with its name or title for a game, a non-empty `mobile/metadata.yaml` for an app | `g="$(basename "$ROOT" \| tr '[:upper:]' '[:lower:]')"; ls_ok() { repo_files \| grep -E "$1" \| while read -r f; do repo_text "$f"; done \| jq -se 'length > 0 and all(.[]; .name // .title)'; }; ls_ok "^store/$g/[^/]+/listing\.json$" \|\| { [ "$ROOT" = "$REPO" ] && ls_ok '^store/[^/]+/[^/]+/listing\.json$'; } \|\| doc_text mobile/metadata.yaml \| grep -q .` | A listing edited only in the console cannot be reviewed or restored |
| auth | app | Sign-in uses the platform's shared auth package, never a copy | not yet | A second auth path is a second set of holes |
| data | app | Schema changes are migrations in the repo | `repo_files \| grep -qi '/migrations/'` | A schema changed by hand cannot be replayed on the next environment |
| data | app | Backups run, and a restore has been done | human | A backup that was never restored is a guess |
| payments | app | Purchases are verified server-side from the store receipt | not yet | A client-only check is free content for anyone with a proxy |
| recovery | infra | A runbook rebuilds it from nothing | not yet | The host dies when the person who built it is away |
| recovery | infra | Backups run, and a restore has been done | human | A backup that was never restored is a guess |

## Changing this doc

A new system needs a row in Systems before any criterion names it; the runner refuses a Criteria row whose system is not in that table. A new criterion cites the failure it prevents in `Why`, as `planning.md` requires, and a system stays under about 15 rows so the list is still read. A `docs` row changes together with the `## Doc files` picture in `layout.md` that names it, which `tests/unit/doc_files_picture.bats` holds. The `docs` criteria gate the `dev` stage through `stages.md`, so changing them changes that gate.

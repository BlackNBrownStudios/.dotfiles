# Project stages

How mature a project is, what it must have at each stage, and which check proves it: one ladder for every project type and playground game.

- The stage is a hashtag on the lab sheet's `Version:` line (`Version: v0.3.0 #alpha`), set by `notes projects --stage <name> --set <stage>` or by hand.
- The ladder's one definition is `STAGES` in `.local/src/notes-cli/src/projects/fields.rs`; shell reads `notes projects --stages`, never a copy.
- The type (`game`, `app`, `infra`) is `type` in `project-map.json`; its standard is its systems' criteria in `systems.md` (`project-stage-check <name> --systems`).

## The ladder

The deploy pipeline is built at dev -> alpha. A stage says what a project must have, never where it may deploy. A target's `channel` maps to a rung through `project-map.json` `channels`.

| Stage | Means | Who uses it | Where it runs | Registry channels | What the tooling does |
| --- | --- | --- | --- | --- | --- |
| `draft` | A scaffolded concept with its type standard and target load named | the human | CI only | none | Hidden behind the `drafts` filter and from pickers; dispatches only its `chore(stage)` rollup (`stage-checks.md`) |
| `dev` | Built to its type standard, CI green | the human and agents | CI artifacts | none | Dispatches its rows |
| `alpha` | Works end to end, deploys privately on every merge | the human and the team | home-k3s preview, Play internal, Steam `development`, TestFlight internal, Forgejo registry, Quest sideload | `alpha`, `preview`, `internal` | Releases on its cadence (`release-windows.md`) |
| `beta` | Versioned releases to testers, rollback proven, load tested | testers | TestFlight external, Play closed, Steam `beta`, a public preview URL | `beta` | As alpha |
| `prod` | Public, watched, with runbooks | the public | stores, Steam `default`, the prod cluster | `prod` | As alpha |

A project with no stage dispatches nothing, and `project-map-doctor` (check 6c) WARNs on it.

## Requirements

Entering a stage means meeting its rows and every row of the stages below. In `Applies`, `base` is every type and `store` is every game plus any project with a `steam`, `play` or `testflight` target. `notes projects --stage <name> --set <s>` runs the gate on a move up and refuses on a blocking FAIL (a move down is never gated); `project-map-doctor` runs it for every staged project each night.

Enforced from: 2026-11-19

A `Check` cell is a backticked shell predicate (exit 0 is PASS), `human` (the human attests it; never fails the gate), or anything else (no predicate yet, listed as TODO). Writing a predicate, evidence, and filing gaps (`--file`): `stage-checks.md`. The `Dept` cell is one id from Departments; any other word exits 2, and `--by-dept` groups a project's rows by it.

| Stage | Applies | Requirement | Check | Dept |
| --- | --- | --- | --- | --- |
| draft | base | A `project-map.json` entry with a `type`, and a lab sheet | `[ -n "$TYPE" ] && [ -f "$LAB/README.md" ]` | product |
| draft | base | A brief (`one-pager`) that names the type standard it will meet and a target load as a number: CCU, users, rows | `grep -qil 'target load' "$LAB"/docs/briefs/*.md` | product |
| draft | game | Repo or folder cut from the unity-core template on the `com.blacknbrown.*` packages | `repo_text Packages/manifest.json \| grep -q '"com.blacknbrown\.'` | engineering |
| draft | game | A pitch in the lab (`docs/idea.md`) and a design doc in the repo (`docs/games/<id>.md` at the repo root, read through `doc` with no folder); story and look docs (`<id>-story.md`, `<id>-look.md`) only when the game has one. The sheet's `Docs:` list links them | `[ -f "$LAB/docs/idea.md" ] && { [ "$ROOT" = "$REPO" ] \|\| (g="$(basename "$ROOT" \| tr '[:upper:]' '[:lower:]')"; DOC_SUB=""; cd "$REPO" && doc "docs/games/$g.md"); }` | design |
| draft | app | Repo cut from the platform generator (`pnpm create:mobile-app`, `create:package`) on `packages/ui` and the shared config | not yet | engineering |
| dev | base | CI green on the default branch | not yet: needs the forge API | engineering |
| dev | base | A committed executable `.githooks/pre-push` that runs the offline checks, per `ci.md` speed lever 3 | `if [ -n "$DOC_REF" ]; then git -C "$REPO" ls-tree "$DOC_REF" -- .githooks/pre-push \| grep -q '^100755'; else [ -x "$REPO/.githooks/pre-push" ]; fi` | engineering |
| dev | base | The `docs` system meets its `systems.md` criteria: the repo doc shape of `layout.md` "Doc files" | `project-stage-check "$NAME" --system docs` | engineering |
| dev | game | A build profile in `config/games/<id>.json` and a headless test class | `[ "$ROOT" = "$REPO" ] \|\| { g="$(basename "$ROOT")"; repo_text "config/games/$(printf %s "$g" \| tr '[:upper:]' '[:lower:]').json" >/dev/null && repo_files \| grep -qi "/$g[a-z0-9]*PlayTests\.cs$"; }` | engineering |
| dev | app | Typecheck, lint and unit tests in the shared CI config | `repo_text package.json \| jq -e '.scripts.typecheck and .scripts.lint and .scripts.test' \|\| { p="$(repo_text pyproject.toml)"; grep -qi ruff <<<"$p" && grep -qi pytest <<<"$p" && grep -qiE 'mypy\|pyright\|\[tool\.ty[].]' <<<"$p"; } \|\| { f="$(repo_files)"; b="$(grep -E '(^\|/)(build\.gradle(\.kts)?\|libs\.versions\.toml)$' <<<"$f")"; grep -qE '(^\|/)gradlew$' <<<"$f" && grep -qE '(^\|/)src/test/' <<<"$f" && [ -n "$b" ] && repo_grep 'detekt\|ktlint\|spotless\|checkstyle\|pmd\|com\.android\.' $b; }` | engineering |
| alpha | base | A deploy workflow green to the private target on every merge | not yet: needs the forge API | ops |
| alpha | base | Its secrets listed by name and synced to every destination | not yet: P4 `secrets-sync --check` | ops |
| alpha | base | A perf baseline measured on the real deploy target | not yet | engineering |
| alpha | base | `docs/overview.md` (what it is, its features, status) and `docs/operations/deploy.md` | `doc docs/overview.md docs/operations/deploy.md` | product |
| alpha | game | Plays start to finish; `game-eval` perf numbers recorded; a multiplayer smoke if networked | human | product |
| alpha | app | Critical-path e2e in CI; a preview environment that deploys itself | not yet | engineering |
| alpha | game | A title screen that starts the game on its own: `standalone` and `titleScreen.modes` in `Resources/Games/<titleGame>.json` (the one under `Assets`) when its build profile `config/games/<id>.json` sets `titleGame`, else in its own folder's `Resources/Games/<id>.json` | `{ [ -n "$REPO" ] && [ "$ROOT" = "$REPO" ]; } \|\| { g="$(basename "$ROOT" \| tr '[:upper:]' '[:lower:]')"; f="${ROOT#"$REPO"/}/Resources/Games/$g.json"; t="$(repo_text "config/games/$g.json" \| jq -r '.titleGame // empty')"; [ -z "$t" ] \|\| f="$(repo_files \| jq -R -r --arg t "$t" 'select(startswith("Assets/") and endswith("/Resources/Games/" + $t + ".json"))')"; [ -n "$f" ] && [ "$(wc -l <<<"$f")" = 1 ] && repo_text "$f" \| jq -e '.standalone == true and (.titleScreen.modes \| length > 0)' >/dev/null; }` | product |
| alpha | game | An app icon and splash: `branding.icon` and every `branding.splash` in its build profile, each file in the repo; `scripts/build/render-branding.sh` renders them | `{ [ -n "$REPO" ] && [ "$ROOT" = "$REPO" ]; } \|\| { g="$(basename "$ROOT" \| tr '[:upper:]' '[:lower:]')"; b="$(repo_text "config/games/$g.json")"; i="$(jq -r '.branding.icon // empty' <<<"$b")"; s="$(jq -r '[.branding.splash // empty] \| flatten \| map(strings) \| .[]' <<<"$b")"; fl="$(repo_files)"; [ -n "$i" ] && grep -qxF -- "$i" <<<"$fl" && [ -n "$s" ] && ! while IFS= read -r x; do grep -qxF -- "$x" <<<"$fl" \|\| echo miss; done <<<"$s" \| grep -q .; }` | design |
| alpha | game | A written taste, the look its art and UI are graded against: the `look` system in `systems.md`, a `## Taste` section in its game doc, by `game-eval` (taste) | `project-stage-check "$NAME" --system look` | design |
| alpha | app | A mobile app's icon and splash: `expo.icon` and the splash image (`expo.splash.image`, or the `expo-splash-screen` plugin's `image`) in `mobile/app.json`, both files in the repo | `{ [ -n "$REPO" ] && [ ! -d mobile ]; } \|\| { i="$(jq -r '.expo.icon // empty' mobile/app.json)"; s="$(jq -r '.expo.splash.image // ([.expo.plugins[]? \| arrays \| select(.[0] == "expo-splash-screen") \| .[1].image][0]) // empty' mobile/app.json)"; [ -n "$i" ] && [ -f "mobile/$i" ] && [ -n "$s" ] && [ -f "mobile/$s" ]; }` | design |
| alpha | app | A brand sheet, `docs/brand.md` with `## Palette` and `## Logo` sections, by `docs-write` | `doc_text docs/brand.md \| grep -qx '## Palette' && doc_text docs/brand.md \| grep -qx '## Logo'` | design |
| alpha | game, app | A private target live: a registry target on an `alpha`, `preview` or `internal` channel | `release-state show --json \| jq -e --arg n "$NAME" '.stages[$n].rungs \| index("alpha")'` | ops |
| alpha | store | Its store listing set up through the internal channel, by the procedure in `~/.notes/lab/bnb/practices/release/stores.md`; console forms go through the `store-console` skill. In the repo, the `store` system in `systems.md`: `store/<id>/<store>/listing.json` for a game, `mobile/metadata.yaml` for an app | `project-stage-check "$NAME" --system store` | marketing |
| alpha | game, app | A go-to-market entry in the marketing lab project's `docs/channels.yaml`: shape, pitch, channels and posting mode per channel | not yet: needs a `channels.yaml` validator | marketing |
| alpha | game, app | An event catalogue: each event the product sends and its properties, in one file the Analytics tab of its page reads | `event-catalogue check "$NAME"` | analytics |
| beta | base | A CHANGELOG | `doc CHANGELOG.md` | engineering |
| beta | base | The external-channel pipeline green; one rollback actually done; a load test at the brief's number | human | ops |
| beta | base | A Sentinel health watch: a live standing watch of the project (`project:` in its manifest, no expiry, a probe, not paused, not `bookkeeping: true`) in `~/.agent/watches` of the machine that runs the check; a host without the directory FAILs | `[ -n "$(sentinel-manifest standing "$NAME")" ]` | ops |
| beta | base | A STATUS line under 14 days old | `d="$(notes projects --status-date "$NAME")"; [ -n "$d" ] && [[ ! "$(date -d "$d 14 days" +%F)" < "$(date +%F)" ]]` | product |
| beta | game | Content rating done: `rating.answers` in `store/<id>/game.json`, by `content-rating` | `{ [ -n "$REPO" ] && [ "$ROOT" = "$REPO" ]; } \|\| { g="$(basename "$ROOT" \| tr '[:upper:]' '[:lower:]')"; repo_text "store/$g/game.json" \| jq -e '.rating.answers \| length > 0' >/dev/null; }` | legal |
| beta | game | A finished playtest on this version | human | product |
| beta | app | Published privacy and terms: a file named `privacy*` and one named `terms*` in the project, such as `docs/legal/PRIVACY.md`, or the app's own page as a route directory named exactly `privacy` or `terms` holding `page.*` or `index.*` | `doc_files \| grep -qiE '(^\|/)privacy([^/]*\|/(page\|index)\.[a-z]+)$' && doc_files \| grep -qiE '(^\|/)terms([^/]*\|/(page\|index)\.[a-z]+)$'` | legal |
| beta | app | A PRD and TSD, `docs/scope/<slug>/prd.md` and `tsd.md`, by `scope` | `doc_files \| grep -qE '^docs/scope/[^/]+/prd\.md$' && doc_files \| grep -qE '^docs/scope/[^/]+/tsd\.md$'` | product |
| beta | app | A privacy and compliance check when it holds regulated data; the store listing via `mobile-store-metadata` | not yet | legal |
| beta | app | A UI polish pass under 90 days old: a `docs/plans/<date>_<app>_ui_audit.md` report, by `ui-audit` | `f="$(repo_files \| grep -iE "^docs/plans/[^/]*_($(basename "$ROOT")\|${NAME})_ui_audit\.md$" \| sed 's#.*/##' \| sort \| tail -1)"; [ -n "$f" ] && [ -n "$REPO" ] && [[ ! "$(date -d "${f:0:10} 90 days" +%F)" < "$(date +%F)" ]]` | design |
| beta | store | Its external tester channel live (TestFlight external, Play closed, Steam `beta`), by the same `stores.md` procedure: a registry target on the `beta` channel | `release-state show --json \| jq -e --arg n "$NAME" '.stages[$n].rungs \| index("beta")'` | ops |
| beta | game, app | A version tag: versioned releases start here; a game whose version is its parent's (`version_parent`, "Versions") passes on the parent's tag | `[ -n "$(project_release_version "$NAME")" ] \|\| { p="$(notes projects --stats --json \| jq -r --arg n "$NAME" '[.[] \| select(.name == $n) \| .version_parent // empty] \| first // empty')"; [ "$(project_version_owner "$NAME" "" "$p")" = parent ] && [ -n "$(project_release_version "$p")" ]; }` | engineering |
| beta | game, app | A public page that collects wishlists or signups (a Steam Coming Soon page for a game), live early enough to build an audience before launch and before any Steam festival deadline | not yet: needs a store-page probe | marketing |
| beta | game, app | Each version tag gets a marketing drafts batch, and outreach has started (creators and curators for a game; launch sites, directories and partners for an app). An app with regulated data does this inside the compliance check of the beta app row | not yet: needs the marketing drafter | marketing |
| beta | game, app | A support intake: where store reviews, in-app feedback and crash reports land, and who reads them, written in `docs/support.md` by `docs-write` | `doc docs/support.md` | support |
| beta | game, app | Costs recorded per product: hosting, Edgegap, LLM and marketing spend | not yet: LLM cost per project is in `~/.agent/outcomes/`; the rest has no exporter | money |
| prod | base | A prod smoke suite; a credentials inventory with an expiry alarm | not yet | ops |
| prod | base | An incident runbook, `docs/operations/runbook.md`: how to tell it is down, who is paged, how to roll back, by `docs-write` | `t="$(doc_text docs/operations/runbook.md)" && grep -qiw down <<<"$t" && grep -qi page <<<"$t" && grep -qiE '(^\|[^a-z])roll(ed\|ing)?[ -]?back' <<<"$t"` | ops |
| prod | base | Approval of the public publish | human | product |
| prod | game, app | Live on a public channel (a store, Steam `default`, the prod cluster): a registry target on the `prod` channel | `release-state show --json \| jq -e --arg n "$NAME" '.stages[$n].rungs \| index("prod")'` | ops |
| prod | game, app | The product's rows in the marketing lab project's `docs/metrics.md` scorecard dated within the last 30 days | not yet: needs the marketing scorecard | marketing |
| prod | game, app | Revenue recorded per product, by provider (each store, Steam, Stripe) | not yet: no revenue exporter exists | money |

Infra projects (dotfiles, agent-runtime, home-config) take only the `base` rows: alpha means deployed by stow or Flux from main, beta and prod that others depend on it.

## Departments

A department's docs and gaps are its `Dept` rows; a row names the skill that writes its doc. A doc lives in the repo when code depends on it, else the lab (marketing lab for go-to-market). Infra shows only engineering and ops tabs.

| Id | Title | Question | Owns |
| --- | --- | --- | --- |
| product | Product | What is it, and is it the thing we meant? | the brief, `docs/overview.md`, the PRD, the status line, playtests |
| engineering | Engineering | Can someone build, change and test it? | README, `docs/architecture.md`, the docs index, standards, CI, CHANGELOG |
| ops | Ops | Does it deploy, stay up and come back? | the deploy doc and its rollback, the incident runbook, secrets, targets |
| design | Design | Does it look and feel like itself? | the brand sheet or taste, icons and splash, the UI pass |
| analytics | Analytics | Who uses it, and which features? | the event catalogue |
| marketing | Marketing | What did we plan and send, and how did it do? | the store listing, the go-to-market entry, the scorecard |
| legal | Legal | Can it ship at its stage? | privacy and terms, the compliance check, the content rating |
| support | Support | What are users telling us? | `docs/support.md`, the intake |
| money | Money | What does it earn and cost? | costs and revenue per product |

## Versions

Moved to `release-windows.md`.

## Release windows

Moved to `release-windows.md`.

## Project state

Each project surface leads with `state` from `hub projects --json` (`hub_core::projects::state`); the first matching row wins.

| State | Rule | Colour |
|---|---|---|
| `late` | rows are open (or no window is) past the window's due day or the target day; a fully delivered window is not late | red |
| `at risk` | an open window's net rate (closed less filed weight over 28 days, per day, times days left) is below its open weight, or the target check reads late or never | amber |
| `on track` | a window is open | green |
| `flow` | no window, but a row closed within `idle_days` or a queue item is live | none |
| `idle` | above `draft`, quiet | amber |
| `parked` | `draft`, quiet | grey |

`idle_days` is `[projects] idle_days` in the notes config (default 28). `state_words_are_the_stages_md_table` pins this table's words and order to the code.

## What stays with the human

Human-only actions, store steps included: `capabilities.md`. Each `human` row is one the human attests, as the attestation that a playtest was finished before a game enters beta: an agent plays it and writes the evidence; the human is never asked to play.

## Games: one ladder per game

A playground game's `status` (`Draft` to `Prod`) is this ladder (moving up: the playground's `docs/authoring/adding-a-game.md`). Per-game rows are judged on each game's project. `project-map-doctor` check 6d FAILs a game whose lab stage differs from its `status`.

## Changing this doc

A checked row names its check, and a new row cites the failure it prevents (`planning.md`). A ladder change updates `STAGES`, the playground's `GameStatus` and the registry admin dropdown together.

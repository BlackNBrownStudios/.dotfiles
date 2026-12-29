# release-state

`release-state` answers "what is pinned and what is live on each project's deploy channels, and what was deployed there before". It reads the declared targets from the registry, probes each one, and writes a snapshot that the hub's Releases tab reads. Plan: `~/.claude/plans/we-need-reaseleases-twinkling-frog.md`.

## Commands

| Command | What it does |
|---|---|
| `release-state refresh [project...]` | Probe every target (or only these projects, merged into the snapshot) and write `~/.agent/releases/state.json` |
| `release-state show [--json] [project]` | The snapshot, drift and unknown first |
| `release-state changelog [--json\|--list] <project> [tag]` | One tag's changelog (the newest release when no tag): that version's `CHANGELOG.md` section, else the merged PRs between it and the previous tag of the line. `--list` prints the project's tags, newest first; `--json` carries `at`, the tag date as epoch seconds |
| `release-state merged [--days N] <project>` | The user-facing PRs merged on the project's branch in the last N days (7), one `#N subject` a line; `mkt-drafts` reads it for the weekly post |
| `release-state released <project> <sha>...` | One JSON line per commit: `{sha, tag, at}`, the oldest tag of the project's line that holds it and that tag's creatordate epoch (a lightweight tag records none, so it is the tagged commit's date, a lower bound), `null` when no tag does yet, and an `error` when the checkout lacks the commit (read locally: a partial clone is never asked to fetch it). `fleet-bench`'s `request_to_live_h` reads it |
| `release-state provenance [--fetch] [--dated\|--tagged\|--line] <project> [value...]` | `--fetch` first fetches the remote's tags (a failure warns and reads the local ones). With no value, one JSON line per tag the project owns (its release family and its `buildTags`), newest first: `{tag, version, sha, at, tagger, provenance}`; with values, one `{value, provenance}` each, a value matched to its tag as a pin is; with `--dated`, the values come as `<value> <epoch>` pairs and each reads `{value, at, provenance}`, a value with no x.y.z placed by that date as a Deployment is. `--tagged` takes `<version> <tagger>` pairs, the rule read on that tagger (`{value, tagger, provenance}`), and `--line` prints the line's `{from, cutter, note}`; refresh reads both. The one door to Provenance, so the rule has no copy: refresh and `release-legacy-archive` read it |
| `release-state check [--grace 30] [--max-age 60]` | Exit 1 naming each drift older than grace minutes, each floating prod target, each channel or tag the flow did not make (`OUTSIDE`), and a snapshot older than max-age minutes or one that does not parse; a row legacy on both sides is skipped (Provenance). The `release-drift` Sentinel watch runs it; the links between stores are `hub releases check` (Relationships) |

`.local/bin/release-state` is the fleet crate's front (`src/release_state/`): every verb but `refresh` runs there, and `refresh` runs the bash entry `.local/src/release-state/release-state`, which the front execs and which calls the front back for each row's telemetry (`store telemetry`) and the stage and link facts (`store facts`). The front prints `--version` and refuses with exit 3 when it was built against other bash than the checkout's.

The agentctl runner `release-state` refreshes every 15 minutes. Clusters and stores offer no event we can subscribe to, so this is a poll. A release skill runs `release-state refresh <project>` at the end of a cut.

## Declaring a target

Targets live in `project-map.json` under `trackers.<project>.targets`, one object per line. The registry holds locators only: the pinned value stays in the manifest that owns it.

```json
{"id": "shop-web-prod", "channel": "prod", "where": "prod-cluster",
 "pinned": {"repo": "infra", "branch": "main", "path": "apps/prod/shop/helmrelease-web.yaml", "key": "tag"},
 "live": {"k8s": {"context": "prod-cluster", "namespace": "shop", "deployment": "shop-web"}},
 "telemetry": ["shop-api-health"], "deps": []}
```

| Field | Meaning |
|---|---|
| `id` | Unique across the registry, lowercase and `-`. Also the GitHub Deployments environment its deploy workflow records under |
| `channel` | A key of the registry's top-level `channels` map (`alpha`, `preview`, `internal`, `beta`, `prod`), which names the stage rung each serves (`alpha` and above; `~/.local/src/docs/stages.md`, The ladder). `project-map-doctor` 4c checks both |
| `where` | Free text for the UI: the cluster or store |
| `pinned` | `{"tag": true}` (the project's newest release tag), `{"deployed": true}` (a store channel: the newest successful GitHub Deployment under the target id, because no file pins a store, with that Deployment's `build` when it recorded one), `{"deployed": "manual", "reason": "..."}` (a channel moved by hand, such as Steam `default` set live in Steamworks: nothing records its deploys, so the pin reads `manual`, the row is `released` with live alone, and the doctor wants the reason), or `repo` (a registry key) + `path` + one of `key` (first `<key>:` line, default `tag`) or `image` (a kustomize `images:` `digest` for that name, cut to `sha256:` plus 12 hex as the k8s live probe cuts one, else its `newTag`, else `image: <name>:<tag>`); a `path` that is a submodule (git mode 160000, a tool deployed as a dotfiles submodule) pins the commit SHA its gitlink records on the branch, and its `at` and `prev` come from the commits that moved the gitlink (`key` and `image` do not apply; a path inside the submodule is not on the branch). `branch` defaults to the repo's registry `branch`, then `origin/HEAD`. A `repo` pin's answer carries `repo` and `path` as declared beside `source` (which joins them with the ref for display, so a reader joins on them, never on `source`), `at` (when the value took effect: the newest commit on that branch whose diff of the file adds or removes the value, the gitops PR's merge) and `prev` (the value the file held before that commit) |
| `live` | `{"k8s": {context, namespace, deployment, container?}}` (the running image tag, plus `ready`, the Deployment's ready replicas, `null` when unreadable; only the `stages` rungs read it, so a row scaled to 0 still shows its image and status), `{"health": {url, field?}}` (a served commit SHA, default field `commit`), `{"steam": {app, branch}}` (the default branch is `public` here), `{"play": {package, track}}`, `{"testflight": {app}}` (the numeric Apple ID), or absent |
| `telemetry` | Sentinel watch names that watch the target; `hub releases check` fails one with no `~/.agent/watches/<name>.yaml`; one set aside as `<name>.yaml.paused` reads `paused`, not missing |
| `deps` | Registry projects this one depends on |

A shipping app (`type: app`) with no targets gets one implicit `release` row: its newest release tag. Games get their rows from their store targets. `project-map-doctor` check 4c validates every target.

`deployWorkflows` (on the tracker of the app repo, `trackers.<repo>.deployWorkflows`) maps each deploy workflow file to what it deploys: a full path (`.github/workflows/deploy-production.yml`, `.forgejo/workflows/<f>.yml`) to a list of target ids, or to a string giving the reason it deploys none (`"seeds the preview DB"`). `refresh` flags a file as a deploy by a word in its name (`DEPLOY_NAMES` in the fleet crate's `src/release_state/links.rs`: deploy, release, publish, promote, submit, steam, upload, rollout) or a deploy step in its code (`DEPLOY_MARKERS`; comments are not read, a trailing one included); `hub releases check` fails a flagged file the map does not name, a mapped path that is not a workflow on the default branch, and an id that is no target. So the row cannot land before its workflow, and the check is red from the workflow's merge until the row lands: the session that merges a new deploy workflow opens the `deployWorkflows` PR in the private repo right after, in the same run; the release-links watch is the backstop when it does not. Why: a workflow merged with no row keeps release-links red until a fix-red session maps it.

`deployJobs` (`trackers.<repo>.deployJobs`) names, for a mapped workflow that can run and deploy nothing (a dispatch input that skips its submit jobs), the jobs whose success is the deploy: the workflow's path to a list of job names as the job archive (`jobs.jsonl`) records them (`{".github/workflows/mobile-local-release.yml": ["submit-android", "submit-ios"]}`). The deploy-runs check below then drops a run of it only when its complete job record holds every named job (a skipped job is recorded too) and none of them succeeded; a missing or partial record, or a named job the record lacks (a typo, a matrix job recorded as `name (leg)`), keeps the run counted. `hub releases check` fails an entry whose path `deployWorkflows` does not map to targets, and one that is not a list of names.

## Deploy history

The release workflow that deploys a target is the only writer of its GitHub Deployment (its run, as `github-actions`; a Deployment a person wrote with `gh api` reads `outside`, never `flow`). It records one: `environment` is the target id, `description` the version, and its status carries the run as `log_url`. `release-state` reads the newest 10 per target from the project's repo (`trackers.<p>.repo`, its checkout's `origin` on github.com), into the row's `deploys`:

| Field | Meaning |
|---|---|
| `history` | The newest deployments, each `{version, state, at, url, sha, build, creator, provenance}`; `state` is `ok`, `fail` or GitHub's word for one not finished, `sha` the Deployment's commit (the recorder's `ref`, the tag it shipped), `build` the store build number its payload carried (`{"build": "..."}`), else null, `creator` the login that recorded it, `provenance` as in Provenance |
| `last` | The newest that finished, success or not: the LAST DEPLOY column. A failure makes the row amber |
| `prev` | The version that succeeded before the newest success: the PREV column |
| `error` | Why the read failed; PREV and LAST DEPLOY then say `not read` |

A target nothing records under, or a project whose repo is not on GitHub, has an empty history, and PREV and LAST DEPLOY say why: `none declared` when the project has no GitHub repo to record in, `not recorded` when its repo holds no Deployment under the target, `manual` for a channel moved by hand (see Blank cells). The target ids are stable before their row exists: a store target's workflow records under `<game>-steam-<branch>`, `<game>-play-<track>`, `<game>-testflight`, `pmp-android-<track>` (`prod` for production), `pmp-ios-testflight` or `pmp-ios-prod`, so a registry row added later reads its whole history. The platform records `pmp-api-prod` and `pmp-web-prod`: a success from `verify-flux-rollout.yml` once the pods are Ready, a failure from `deploy-production.yml`. Recording is one `record-deployment` action, in unity-core-playground, which the platform pins by commit; it never gates a deploy, and it uses `auto_inactive: false` because GitHub's default rewrites each earlier success to `inactive`, which would erase PREV.

## Release history

`refresh` also writes a top-level `releases` map, one entry per project with a target row, read straight from git and joined to nothing:

| Field | Meaning |
|---|---|
| `line` | `release` (the project's own release family: its `tagGlob`, else the monorepo `name-v*` ladder or `v*`), `build` (the registry's `buildTags` globs, read only while the project has no release tag), or `none` |
| `glob` | The glob or globs the tags were listed with |
| `repo` | The checkout's origin as the PR store names it: `owner/repo`, a non-GitHub host as `host/owner/repo`; null with no checkout or origin |
| `tags` | The newest `HISTORY_TAGS` (20) tags, each `{tag, version, sha, at, tagger, provenance, prev, prs}`: `sha` is the commit the tag points at, `tagger` an annotated tag's tagger name (null for a lightweight tag), `provenance` as in Provenance, `at` git's creatordate (the tagger date, or a lightweight tag's commit date), `prev` the tag before it by ancestry, the changelog's range start, `prs` the PRs in `prev..tag` by `git_tag_prs`: the `(#N)` subjects (the changelog's own read, at most `HISTORY_PRS`, 500) plus the merge train's members and the train itself, whose `Merge ` subjects the changelog drops |
| `error` | Why the read failed: `no checkout` |
| `from` | The `releaseFrom` the tags were placed against (Provenance), null when the project has none |
| `note` | Why a tag may read wrong, `; `-joined: `tags not fetched` when this refresh could not fetch the checkout's tags, so a tag cut since the last fetch may be absent; `no cut_workflow for <repo> in <file>` when the line has started but the release-cut registry names no cut workflow for its repo, so every tag past the start but its own reads `outside` |
| `ahead` | What the next cut ships, on a `release` line: `{ref, head, commits, cut_workflow, version}`, the commits on the project's release branch (registry `branch`, else the checkout's default) past its newest tag, under its `path` in a monorepo and merges left out; `cut_workflow` is the release-cut lane's for the project (`~/.config/release-cut/projects.json`), null when no lane cuts it, and `version` the lab's open version, the one the cut tags. `{ref, error}` when the branch was not fetched, the newest tag is not on it (a hotfix line), the checkout is a shallow clone whose graft hides the tag (`<dir> is a shallow clone`), or git could not count. The Releases tab's RELEASED cell ends with it: `v1.1.2 waiting to cut (14 commits)`, `26 commits not cut, no cut workflow`, or `next cut not counted: <error>`; a running build hides it, since that build is the cut (tests: `released_says_what_waits_to_be_cut_past_the_newest_tag`, `released_drops_the_waiting_count_while_the_cut_builds`, release_state.bats "history: ahead counts ..."). Why: bnb-studios and the portfolio had merged work past their tags while the tab said only `v1.1.1 prod ok` (2026-12-07) |

`refresh` fetches each checkout's tags once, before it reads history or provenance: `git fetch --no-tags <remote> 'refs/tags/*:refs/tags/*'` from the branch's remote, bounded by the probe timeout and never forced, so a local tag is never moved. A failed fetch leaves the local tags and sets `note`. It fetches each project's release branch once too (`fetch_heads`), so `ahead` counts against the remote's tip; a failed fetch leaves `ahead` an error, never an old count.

`buildTags` (`trackers.<p>.buildTags`, a list of globs such as `["v*-shapecity*", "v*-barrage*"]`) names the per-build tags of a project with no release family, a game built from the playground. They feed only this history and the changelog, so a build tag never becomes a version: declaring them makes the game a `parent`-owned project (`project_version_owner`), versioned by the playground's tag with no number of its own (`stages.md`, "Versions"; see "A game shows no row"). `project-map-doctor` check 4c names a `buildTags` that is not a list of single globs.

## Provenance

Every tag, Deployment, pin, live value and row carries one `provenance`, so a release the flow made reads apart from one made by hand and from history before the flow existed:

| Value | When |
|---|---|
| `flow` | At or after the project's `releaseFrom`, and either tagged by its cut workflow (the tagger is the repo's `cut_workflow` in the release-cut registry, `~/.config/release-cut/projects.json`) or of the `releaseFrom` version's own x.y.z, which keeps the line's first release and its builds (`v0.5.3`, `v0.5.3-dodginballs5`) |
| `legacy` | Before `releaseFrom`, or on a project with none. Grey (`Level::Neutral`): never red, never trips a check |
| `outside` | After the line starts and not made by the flow: a hand tag, or a value with no x.y.z (a sha, `latest`), unless it is a Deployment recorded before the line starts (below). At least amber |

`releaseFrom` (`trackers.<p>.releaseFrom`, a bare `vX.Y.Z`) is where a project's line starts; `project-map-doctor` names one that is not. A Deployment is `flow` only when its version is and the release workflow's bot (`github-actions`) recorded it; a person recording a flow version makes it `outside`. A Deployment whose version has no x.y.z (a sha, `latest`) has no place on the line, so it is placed by the day it was recorded: `legacy` before the line starts, the date of the project's oldest `flow` tag (or while it has none), `outside` after; with no checkout to read the tags from, it stays `outside`. A value (a pin, an image, a store build) is matched by version to the line's own tag, release or build, so `1.4.0` is held to the tagger of `web-v1.4.0`; a value no tag of the line matches is read as a tag name, a bare build value (`x.y.z-suffix`) with its `v` put back, so the playground-server's image `0.5.4-dodginballs1` (a sibling game's build) is held to `v0.5.4-dodginballs1`. A store pin (`deployed: true`) takes its Deployment's provenance, a tag or gitops pin its value's. Live takes its own value's when that is legacy; otherwise a live that equals its pin (`ok`) takes the pin's, and a store channel serving anything else is `outside`, a branch moved by hand. A manual pin takes live's. The row is the stronger side (`outside`, then `flow`, then `legacy`), so a flow pin that live has not reached still pages its drift.

`release-state check` skips a row legacy on both sides and names each `outside` one, which is how a hand release pages through the `release-drift` watch: a settled row (`ok` or `released`, not the implicit release row) whose provenance is `outside` and whose pin is a version, and a hand tag listed before the line's newest flow tag. A drifting row has its `DRIFT` line (its live may only lag a fresh upload), a sha or `latest` pin names no release, and the implicit release row is its newest tag, which the tag line names. A flow cut after a hand tag makes it history: the tag stays `outside` on the Releases tab and stops paging, since the ruleset forbids moving it. A person's Deployment and a hand tag page this way, and a store branch moved by hand drifts from its pin, so there is no quiet way to ship beside the flow. `hub releases check` skips a legacy tag and a lab version below `releaseFrom` (every lab version, on a project with none). A tripped telemetry watch on a legacy channel still counts: the fault is in what runs, whoever released it. On the Releases tab a legacy channel is grey and counts under the card's `Legacy` part, never under a look.

### Legacy archive

`release-legacy-archive [--dry-run] [--no-logs] <project>` keeps the history that is `legacy`, deleting nothing from GitHub or git. It covers the project and the projects whose `repo` is it (the playground and its games); given one of those games it refuses and names the repo project, so a repo keeps one ledger. A repo project with no lab has no ledger home, so each of its projects is archived alone in its own lab (an app in a monorepo): it reads the repo's checkout, the runs of the workflows mapped to its own store targets, and only its own tags and Deployments. It fetches the remote's tags first (`release-state provenance --fetch`), and writes, whole each run, the lab project's `versions/legacy.md`: every legacy tag (project, tagger, date), every legacy release run (workflow, result, log) and every legacy Deployment (creator, state, store build such as a Steam BuildID). It copies each legacy run's log zip once to `$RELEASE_ARCHIVE_DIR/<project>/<run-id>.zip` (default `/mnt/nas/private/releases/legacy`), since GitHub keeps run logs 90 days; a log already gone reads `expired`.

- Provenance comes from `release-state provenance`, per owning project: a run takes its tag's (its head branch, when one of the projects owns it), a run with no tag is legacy when it started before the repo project's oldest `flow` tag, and a Deployment is held to the project whose target it records, else the project owning its version's tag, else the repo project, and read with `provenance --dated` at the time it was recorded, so a sha recorded before the line starts is legacy.
- Release runs are the runs of the repo's `buildWorkflows` and of each `deployWorkflows` file mapped to a `deployed: true` target (a store upload); the gallery's screenshots and the test runs are not releases.
- Rerun it after `releaseFrom` moves: the ledger is rewritten from the rule. A zip already on the NAS is kept, so one copied while its run was legacy stays there. It exits 1 when a log failed for a reason other than expiry or a Deployment status could not be read; a rerun copies only what is missing.

## Stage facts

`refresh` also writes a top-level `stages` map: for each registry project visible on this machine, what its lab stage (`notes projects --stats --json`) asks of its deploys. It is computed from the merged rows, so a refresh of one project still judges every project on all its channels:

| Field | Meaning |
|---|---|
| `stage` | The lab stage, `null` when the sheet names none on the ladder (then `needs` is empty) |
| `rungs` | The rungs its live (read, non-implicit, and for k8s at least one ready replica) targets serve, low to high, through the `channels` map; a channel the map does not name serves none |
| `needs` | The rungs from `alpha` up to the stage that no live target serves; empty for `infra`, which deploys by stow or Flux |

When `notes` cannot answer, `stages` is `{}` and `stages_error` says why; the Releases tab shows that as an error, never as every app having no stage. The stage gate's deploy rows in `stages.md` read `rungs` against the stage being checked, so a project setting its first stage is judged too, and the Releases tab shows each app's stage with `needs` (`draft: no deploy needed`, `alpha: no alpha target deployed`). A target above the stage is never flagged: a deploy is not the app being live.

## Relationships

The collector writes raw facts only, and every link between two of them is computed in one place, `hub_core::release_graph`, which both surfaces read. A link is never stored, so it cannot drift from the facts it joins.

| Fact | Its one store | Read by `refresh` from |
|---|---|---|
| Release: tag, sha, date, the tag before it | the git tag | `git_tags`, `git_prev_tag` in `git-release.sh` |
| Deploy on a channel | a GitHub Deployment under the target id | the project's repo (Deploy history) |
| CI run: workflow, run name, status, start and end | the run ledger `~/.local/state/ci/runs.jsonl` | `schedules-sync` (the graph reads it, never `refresh`) |
| The tag a run's log named, for runs whose name carries none | `~/.local/state/ci/run-tags.jsonl` (`SCHEDULES_RUN_TAGS`) | each `schedules-sync` pass, for the release workflows of each repo's tracker (`buildWorkflows`, and `deployWorkflows` files mapped to targets); `schedules-sync run-tags <repo> <workflow path>...` by hand (the ledger is never rewritten) <!-- skill-drift: ignore --> |
| Gitops pin, when it moved, what it held before | the manifest in the gitops repo | `git log -S` on the pinned file |
| PRs a release carried | the merge subjects in `prev..tag` | `changelog` |

PRs have one store of their own, read by the graph (never by `refresh`): `~/.agent/prs/<owner>__<repo>.jsonl` (a Forgejo repo `<host>__<owner>__<repo>`), one row per PR with its canonical repo (`owner/repo`, Forgejo `host/owner/repo`), number, head branch, base, state, `merged_at` (UTC), merge sha, title and author. `schedules-sync` writes it on every pass for each repo `schedules-sync repos` lists, where a `prs-only` repo (a project-map tracker with `prsOnly`) is a work or client repo read for its PRs alone (GitHub's first page ETag-conditional, Forgejo paged by update), and `agent-land` refreshes the landed repo with `schedules-sync sync-prs` after a merge; a repo in no list (exit 3) is said and filed on the agent-runtime outbox, since the run ledger never reads it and the cleanup hold reads its main as unread (ar-5402). Every PR list is read with `schedules-sync prs <repo|all>` (exit 1 when the store is older than 30 minutes, 3 for a repo it does not list or a bare name two stored repos share; a bare name only one stored repo has, as a `landing:` line names a project, reads that repo), never a script's own `gh pr list`; a single PR checked at land time (`agent-land`, `agent-queue` `pr_state`, `fleet-dispatch reap`) stays a live read. A run's PRs are not stored on the run: that link is a join against this store. A missing store is an error line on the runs tables (Infra, CI, Runs and Releases, Release runs), never a blank.

| Link | Join | Computed in |
|---|---|---|
| release -> previous release | tag ancestry | `git-release.sh` (`git_prev_tag`) |
| release -> PRs | `(#N)` subjects in `prev..tag`, plus merge-train member and train merges | `git-release.sh` (`git_tag_prs`), written as each tag's `prs` |
| release -> channels it reached | a successful Deployment or the current pin whose version is the tag, or its version with or without `v`; then a Deployment whose version names no tag of the line, by its commit; the earliest successful deploy per channel; else a channel whose live reading names the tag, shown as `(live)` with no time | `hub_core::release_graph::reached` |
| run -> PRs | the PR whose merge sha is the run's commit; else, off a shared branch (`main`, `master`, `develop`), the PRs on the run's head branch in its repo not closed before the run started | `Graph::run_prs` |
| run -> release | the Deployment whose URL names the run (`.../actions/runs/<id>`); else a run on a tag of the line; else the tag its run name carries (`Release builds of <tag>`, `Phone release of <tag>`) or its log named; else, for a Steam upload (`Steam (<game> of <run id>)`), the release of the run it uploads | `Graph::release` |
| run -> owner | the live session on the run's branch; else the session of the queue item that names one of the run's PRs | `Graph::owner` |
| PR -> queue item -> row | an item's `pr:` refs (`owner/repo#N`, a bare `N` read in the item's project's one repo), the item that merged it first; its `row:` | `Graph::new` |
| release -> rows | each of its PRs' items' rows | `Graph::history` |
| dependency -> pinned version | the dependency's prod channel pin, else another channel's | `release_graph::deps_text` |

`hub releases --json` prints the Releases read with every join, the graph's one output for shell tools (fleet-bench's lead time reads each tag's first deploy from it). `hub releases check` prints one line per place the stores disagree inside the ledger's 30 days: a PR an item or a tag names that the PR store lacks (in a repo the store holds), a bare `pr:N` on a project with no single repo, a Deployment naming a run of a ledger repo that the ledger lacks (a run older than the oldest its repo's ledger holds has aged out of the 30 days, however late its Deployment was recorded, while that oldest run is within a day of the window's edge), a tag in two projects' lines, a `deployed: true` target with no Deployment recorded, a `deployed: "manual"` with no reason, a telemetry watch that does not exist, and a PR store repo that failed or has not synced in 30 minutes. From the enforcement date on it also checks the links below. It exits 1 when it prints a line or a store could not be read; the `release-links` Sentinel watch runs it, and its trip routes to an agent (`fix-red`). `agent-land` closes a row with proof `pr:<owner>/<repo>#N`, so the join needs no project lookup.

An opened app on the Releases tab lists its releases newest first with when each was released, the one before it, where each reached (`not recorded` when no channel says so), its PRs (`none merged`) and their board rows (`not recorded`, or `before 2026-11-11`); a release opens its changelog. Below them are its build runs, newest first: the builds read's runs the graph tied to one of its tags (the same rows Release runs lists, `Releases::with_builds`), each with tag, workflow, state (queued or in progress with the time so far, success, failed, cancelled), started and finished, and a link to the run. The RELEASED column is the newest tag and its date, plus `building <tag>` while a run is in progress. Every history cell carries its date, today's too.

### Link facts

`refresh` writes `links` into the snapshot, the raw facts the link checks read: per app repo the GitHub environments that hold a recorded Deployment and each workflow file on the default branch with its deploy flag, per lab project its versions (the roll stamp of each `versions/<v>.md`, its `uncut` stamp, the PRs of its frozen rows and its provenance (Provenance); a project whose profile has `automation = false` has no roll and carries none), the stage ladder, and `since`, the enforcement date (`RELEASE_NOTES_SINCE`, 2026-11-11). A part that could not be read carries `error`, which the check prints as a store it could not read.

| Check | Fails on |
|---|---|
| environments | an environment holding recorded Deployments that no target is named |
| deploy workflows | an unmapped deploy file, a mapped path that is not a file, an unknown target id (`deployWorkflows` above) |
| deploy runs | a successful run since the date, of a workflow mapped to a `deployed: true` target, that resolves to no release; a run on the cut workflow's proof tag (version 0.0.0, `v0.0.0-test`) that recorded no Deployment built nothing and is skipped, and so is a run of a workflow with `deployJobs` whose complete job record holds each of them and none succeeded |
| tag globs | a `tagGlob` that matches no tag while the lab has shipped versions |
| tags | a release tag since the date that is flow or outside (Provenance) with no lab version of its number, and a PR in it (not a bot's, merged since the date, or a train member closed since it) with no board row, read from the queue items done since the date: the item that names the PR, else the one its body's `Item:` line names (a train or hand merge records none); an item with no row of its own that another queued (`from: item:<slug>`, a perf round or an after-deploy step) takes that item's rows |
| versions | a version rolled since the date, at or above `releaseFrom`, with no tag of the line, and a row whose PR shipped in a later tag or in none (a PR in an earlier tag is in this version too: the row closed late). A version closed with no cut is recorded by hand: the line `<!-- uncut: v0.6.1 -->` in its note (the version its rows moved to). It needs no tag, and its rows may ship in that version or an earlier one; a stamp on a version the line did cut is ignored, and every other untagged roll is still named |

A gap older than the date is history nobody recorded: it is never a red, and the Releases tab says `before 2026-11-11` where its rows would be.

### Blank cells

A cell with nothing to show names why, in one of these words (`hub_core::releases::BLANKS`), so a blank never reads as a broken read:

| Word | Means |
|---|---|
| `none declared` | The registry declares nothing to read: no live probe, no telemetry, no channel past the implicit release row |
| `not recorded` | It should be there and nothing wrote it: a `deployed: true` target with no Deployment, a release whose channels and items name nothing |
| `manual` | A channel moved by hand (`deployed: "manual"`) |
| `not read` | The read failed; the row's `error` says why |
| `none merged` | A tag with no merged PRs since the one before it |
| `no check` | CHECKS only: no Gatus group of the app reported in a week (project-map-doctor warns for an app with a prod web target) |

History cells also say `first tag` for a release with none before it, and `before 2026-11-11` (above). Each app, and the Apps head, carries counted coverage per column (`prev 2/2, deployed 0/1 (1 none declared), reached 1/2`): how many of its channels or releases hold a value, with the causes of the rest counted.


## Project identity

Every fact above is filed under a project key, and each source spells the project its own way: a checkout basename (`.dotfiles`), a forge slug (`BlackNBrownStudios/.dotfiles`), a name the project had before a rename. One name index in the registry maps every spelling to its key, and every reader joins through it, so no reader keeps its own alias table.

| Registry field | What it adds to the index |
|---|---|
| `trackers.<key>` and each `paths` value | the key itself |
| `trackers.<key>.names` | other spellings: retired names, the repo's name where it differs from the key |
| `trackers.<key>.github`, `.forgejo` | the `owner/repo` slug, and each `/`-suffix of it (`.dotfiles`, `dotfiles`) |
| each `paths` key (a checkout) | its basename |

The index is lowercased and built in that order, trackers sorted by key and paths by path, and the first entry for a spelling wins; `default` and the `_comment` strings are not projects. A lookup tries the spelling's `/`-suffixes, longest first, each also without a leading dot. A spelling the index does not hold keeps its last path segment, leading dot stripped, case kept.

The shell lookup is `project_canonical` (and `project_lookup`, `project_of_repos_json`, `project_index_json`) in `.config/shared-hooks/project-name.sh`; the Rust one is the `project-map` crate (`project_map::canonical`, `Registry`), which notes-cli, hub-core and through it hub-tui and agent-web use. `tests/fixtures/project-names.tsv` is read by `tests/unit/project_names.bats` and by the crate's cargo test, so the two cannot drift.

`project-map-doctor` check 4 fails on a `names` that is not a list of names, a slug that is not `owner/repo`, and a spelling two keys claim (the loser would silently lose its rows). Check 4d reads the spellings the runtime has already written (the queue's `project:`, CI's `runs.jsonl` `repo`, each outcome's PR `repo`) and names each one the index does not resolve, with where it was seen: add it to its project's `names`, or its forge slug to the tracker.

## Store channels

| Store | Live value | Compared with the pin |
|---|---|---|
| Steam | The tag in the description of the build the branch is on (`<build> <tag> <sha>`, written by the upload), with the BuildID in `live.build`. A build with no tag shows its BuildID | Exactly |
| Play | The name of the published release with the highest version code, from the edit-free `tracks.releases.list`, with the code in `live.build`. Never `edits.insert`: an open edit can invalidate an upload running at the same time | The build when the upload recorded one, else exactly; a release named only `x.y.z` compares as TestFlight does |
| TestFlight | `<marketing version> (<build>)` of the newest processed iOS build | The build number when the upload recorded one; else the pin's first `x.y.z` against the marketing version, so two tags that share a version compare equal |

### Store credentials

Each store has its own read-only credential in rbw, read once per refresh and only when a target needs it. Never point these at the release keys the upload workflows use. A locked vault is not unlocked: every store row says `rbw is locked`.

| rbw entry (password field, one line) | Contents | Scope |
|---|---|---|
| `release_state_steam` | The publisher Web API key | Key of a Steamworks group with no edit or publish rights |
| `release_state_play` | The service-account JSON, minified | Play Console "View app information", no release rights |
| `release_state_asc` | `{"key_id", "issuer_id", "p8"}`, with `p8` the `.p8` file in base64 | App Store Connect Developer role |

## Statuses

| Status | Meaning |
|---|---|
| `drift` | Pinned and live differ. `drift_since` carries across refreshes, so `check` waits out a rollout in progress |
| `unknown` | A probe failed (fetch, kubectl, health); the row says which in `pinned.error` or `live.error`. The Releases tab draws it `not read` and counts it in the app's CHANNELS and the gap line, but it never sets the app's word |
| `floating` | Pinned or live is `latest`, so no version can be named |
| `ok` | Live equals pinned, the served SHA is the pinned tag's commit, or the store's build is the build the upload recorded |
| `released` | Nothing to compare: a tag-only row (the newest tag, no live source), a store channel with no recorded upload (the store's value, pin `not recorded`), or a channel moved by hand (pin `manual`) |
| `unreleased` | An app with no release tag yet |

The platform repo has a second drift reader by design: `release-drift.yml` and `mobile-release-drift.yml` post drift to the team's ntfy `ship` feed, which teammates outside the fleet read, and the mobile one also opens GitHub issues. They stay as the team's view; `release-state` and the `release-drift` Sentinel watch are the fleet's.

## Changelog for a version

`changelog` takes any tag of the project's own line (its `tagGlob`, the monorepo `name-v*` ladder or `v*`, or, for a project with no release tag, its `buildTags`; a name that is not one of its tags is refused). The previous tag is the highest tag of the line that is an ancestor of the tag, skipping prereleases when the tag is a stable release. The source is the first `CHANGELOG.md` found at the tag, then at `origin/<branch>`, under the registry `path`, and the repo root too when the project is its repo or has no `path` (a monorepo product never reads a root file that may be another product's), holding a heading with the version (`## [1.1.0] - date`; `1.1.0` does not match `1.1.01`). With none, the text is the merged PRs in `prev..tag` that touch the registry `path`, the newest 100, with a last line saying older ones are not shown; a product in a monorepo then lists the range's other merged PRs, counted, under `<N> merged PRs elsewhere in the repo, touching nothing under <path>`, so a release built from repo-wide changes never reads as empty. The Releases tab shows it in an opened app: agent-web has a tag picker, the TUI has `[` (older) and `]` (newer).

## Troubleshooting

| Symptom | Cause and fix |
|---|---|
| Any `release-state` command exits 3 naming its bash, or `refresh` dies with "the front cannot answer provenance" and leaves the snapshot as it was | The front at `.local/bin/release-state` was built against other bash than the checkout's (autopull rebuilds it; a failed build leaves the old one). Rebuild with `cargo build --release --manifest-path .local/src/fleet/Cargo.toml` and refresh again |
| A row is `unknown` with `fetch failed` | The checkout's `origin` is unreachable (VPN, ssh agent). Fix the remote; the snapshot never reuses an older ref. When `origin` fetches by hand, check the row's source: a target with no `branch` reads `origin/HEAD`, and only the branch name after the remote is used, so a clone whose `origin/HEAD` points at `forgejo/master` still fetches `origin master` |
| `agentctl@release-state` exits 2 with `jq: Argument list too long` and the snapshot stops moving | A JSON value passed to jq as `--argjson` grew past the kernel's 128 KB per-argument cap. Pass it through a file (`--slurpfile`) or stdin, never an argument |
| A row is `unknown` with `kubectl get failed` | The context is missing from `kubectl config get-contexts`, or the deployment name is wrong |
| A prod row is `floating` and `release-drift` trips | Its manifest names `:latest` and no kustomization `images[]` entry pins a tag, so its deploy is a `rollout restart`. Find the tag that is live (the pod's `imageID` digest against the registry's tag digests), pin that tag in home-config, and make the deploy workflow bump the pin. Merging the pin rolls prod pods, so it is the human's call: binks-chat (2026-11-11, home-config#856, platform#1506) |
| `release-drift` trips with `OUTSIDE <project> <id>` or `OUTSIDE <project> tag <tag>` | Something after the line start was not made by the flow: a Deployment a person wrote, a store branch moved by hand, a hand tag. Nothing is rolled back and no tag is moved. Find who made it (`release-state show --json`, `.provenance` and `.tagger`), and the next cut through the cut workflow clears it: a flow release reaches the channel, or a flow tag follows the hand one. A page that stays after a flow cut is a bug in the marks, not a release to redo |
| PREV and LAST DEPLOY say `not read` | `gh` is not logged in where the runner runs, or the API was down; the row's `deploys.error` says which call failed |
| PREV and LAST DEPLOY say `not recorded` on a target that deployed | Its workflow has not recorded under the target id yet: check `gh api "repos/<owner>/<repo>/deployments?environment=<id>"` and that the id matches the registry exactly. A release that shipped before its workflow recorded gets one Deployment backfilled by hand, with the body the record step posts (ref = the shipped tag, description = version, payload.build, a success status whose log_url is the run that shipped it), only for a version before `releaseFrom` (it reads legacy); a backfill on the line reads `outside` and pages until the next flow cut, so there the record step reruns through the workflow instead; never pin the target `manual` when a pipeline records |
| `hub releases check` names `<repo> run <id> (<workflow>) deployed and resolves to no release` for a dispatch that only built (submit=false, every submit job skipped; platform run 50408300939, 2026-12-18) | The workflow has no `deployJobs`, so every successful run of it reads as a deploy. Name its deploy jobs in `deployJobs` (private `project-map.json`); a run whose record shows one of them succeeded and recorded no Deployment stays red |
| `hub releases check` names `<project> lab <v>: no tag of the line` for a version the roll closed with no cut (the cut could not run, so its rows shipped in the next tag) | Record it where the check reads it: add the line `<!-- uncut: <next version> -->` to the lab's `versions/<v>.md`, next to its `<!-- rolled: -->` stamp. The check then skips the missing tag and holds the rows to the next version; a prose note ("Not tagged") is not read, and no check is widened for it |
| A store row is `unknown` with `rbw is locked` | The vault locked; run `rbw unlock`. The collector never unlocks it or raises pinentry |
| A store row is `unknown` with `no rbw entry <name>` | The read-only credential is not made yet: see Store credentials |
| A Steam row is `unknown` with `build <id> is not in the last 50 builds` | The branch has not moved in longer than `STEAM_BUILDS` covers. Raise that constant in `release-state` |
| A Steam row is `unknown` with `no branch <name> on the app` | The branch does not exist on that app yet, or the registry says `default` where Steam says `public` |
| RELEASED ends `next cut not counted: <dir> is a shallow clone` | That checkout on the tools lease holder (`fleet-lease holder --lease tools`) has history cut at a graft newer than the newest tag, so the tag reads as off the release branch. Run `git -C <dir> fetch --unshallow` there; the next refresh counts. bnb-studios read only `v1.1.1 prod ok` this way until 2026-12-18 (cachyos-x8664-main's `~/dev/bnb/platform`, grafted 2026-11-18) |
| A row is `unknown` with `no checkout for repo` | The repo key has no `paths` entry in the registry on this machine |
| `hub releases check` says `<k> workflows: no checkout` for a work project | Its tracker names no `client`, so every machine lists it and only the work machine has its checkout. Set `trackers.<k>.client` to its engagement in `clients` (project-map.json); the client's notes profile then lists it on that machine alone |
| A TestFlight or Play row is `drift` while the versions match | The store's newest build is not the build the upload recorded: a second build of that version was uploaded by hand or by another workflow. `release-state show --json \| jq '.rows[] \| select(.id == "<id>") \| [.pinned.build, .live.build]'` shows both |
| An app's build runs miss an older Release builds or Steam run | Its run name carries no tag (runs before the playground's `run-name:`), and the pass has not read its log yet: each pass reads the logs of the tracker's release workflows within its budget, so a backlog clears over a few passes. `journalctl --user -u schedules-sync` names each read (`<repo> run tags: <run>: tag <t>`). A workflow missing from `buildWorkflows` or `deployWorkflows` is never read: add it there, or run `schedules-sync run-tags <owner>/<game repo> <workflow path>...` once |
| The doctor says `tag <t> in <repo> is listed by <a> and <b>` | Two projects' release lines (`tagGlob`, or the bare `v*` fallback of a key with no `tagGlob`) or `buildTags` match one real tag, so both histories and version rolls would claim it. Narrow one glob; a repo-only key (no `lab`, no `targets`) is not counted |
| A game shows no row | It has no store target in the registry. Playground tags (`v0.5.0-barrage5`) number playground builds; a game has no version of its own (its version is the playground's tag), and a playground tag glob on a game would claim the playground's tags. Its build tags belong in `buildTags`, which feed its history and changelog only |
| An app's release history says `no tags read` | The project has no release tag and no `buildTags`, or the checkout has not fetched its tags. `release-state show --json \| jq '.releases["<p>"]'` gives the glob and any error |
| `changelog` says `<tag> is not a release tag of <project>` | The tag is not on the project's line (a candidate of another product, or not fetched). `release-state changelog --list <project>` shows the ones it offers; fetch the checkout if a new tag is missing |
| A version shows the merged PRs list | The tag has no `CHANGELOG.md` section for it. Add one under a heading holding the version and it is used from the next tag on (the file is read at the tag, then at the branch tip) |
| A release's ROWS says `not recorded` while PRS lists PRs | No queue item names those PRs: the work predates the queue, or its item recorded a bare `pr:N` in a project with several repos. `hub releases check` names the second |
| `release-links` trips with `PR store: <repo> last synced Nm ago` for most repos while the lease holder's `schedules-sync` passes run | A merge of `~/.agent` dropped the holder's pass: the holder rewrites every repo's entry in `prs/sync.json`, and `agent-land`'s `sync-prs` on another machine rewrites one. `store-sync` merges the file with the `lease` driver, so the holder's copy wins on both sides once a machine is known to hold the lease (`fleet-lease held` exits 0 or 1; with no holder known no pass runs, and the next holder's pass rewrites every entry); a clone whose `.git/info/attributes` lacks `prs/sync.json merge=lease` runs an older store-sync, which keeps its local copy whole: update its dotfiles. `git -C ~/.agent log --full-history -- prs/sync.json` shows which merge kept the stale copy. ar-5591 |
| A run's OWNER is `-` | No session sits on its branch and no item names its PR, or the PR store does not hold the PR yet (`schedules-sync` polls every 10 minutes; `hub releases check` names an item PR the store lacks) |
| An app's stage says `no alpha target deployed` | Its stage needs a rung nothing serves: no target on that channel, or the target's probe failed (`unknown` serves no rung). Declare the target, or fix the probe |
| `release-links` trips with `lab vN.N.N: row PR #N is in no tag of the line` (or `shipped in <later tag>`) | A row froze under a tag that does not hold its PR. The roll sorts each closed row by the first tag containing its `commit:`, or its PRs' merges from the PR store, across the board, the sheet and the version's agent note (`stages.md`, "Versions"). A store that could not answer at the roll (`roll: no PR store answer`) leaves pr-only rows with the tag. Move each flagged row to `agent/versions/<next>.md` under the same section; a `land train #N` row whose train PR closed unmerged gets its member PRs as `pr:` tokens. ar-5591 |
| `release-links` trips with `deploy <tag> names run <repo>#<id> the runs ledger lacks` for runs that exist on GitHub | This machine's `schedules-sync` did not run while the exporter feed's 24h window passed those runs: this one was off, or the pass failed (before ar-7618 a machine another held the fleet lease from skipped it; now it runs `sync --local`), and the feed serves only what moved in its window. A pass whose repo was last read before the window now reads the gap from `actions/runs?created=` itself, `SCHEDULES_GAP_CALLS` a pass, and the repo's `gap_since` in sync.json says where the next pass starts. A gap a pass already stepped over, or one from before that change: `schedules-sync sync --fill-since <YYYY-MM-DDTHH:MM:SSZ>` from before the gap, while `agentctl@schedules-sync` is not running, in the environment `schedules-sync.service` runs with (`systemctl --user cat schedules-sync.service`: a fleet worker sets `KUBECONFIG` there, and without it kubectl falls back to localhost:8080 and the feed read is refused), then plain `sync` passes until no repo in sync.json has a `gap_since`. The ledger is per machine and Sentinel probes on the fleet-lease holder, so fill each machine that can hold the lease (`fleet-lease status`); off the holder add `--local`, so the pass leaves the PR store alone |
| `schedules-sync runs <repo>` lacks a run that `schedules-sync jobs <repo> --run <id>` has (its job record reads `class: unclassed`), so `ci-failures.py` never counts its red; whole batches of a repo's runs at one `fetched_at` | Before ar-10373 the pass wrote the feed's runs only when its loop reached their repo, but saved the cursor past them once it finished the first repo: a repo the pass budget left, or one whose `stale_open`/`gap_runs` GitHub read failed first, lost those runs and the feed never served them again. The pass now writes them with the feed's jobs, before any repo. Runs lost before that: on each machine, while `agentctl@schedules-sync` is not running, `KUBECONFIG=~/.config/schedules-sync/kubeconfig schedules-sync sync --local --fill-since <the oldest lost run's created_at>`, then plain passes until no repo in sync.json has a `gap_since` |
| `release-links` trips with `<repo>#<N> has no board row` on a PR an `auto:adopt` item landed | The PR body's `Task:` row was closed (done or dropped) before the PR landed, and `agent-land` linked only open rows. It records a done or dropped row on the item and leaves it closed. An item landed before that: `agent-queue set <slug> row=<project>:<id> owner=agent profile=<profile>` with the row `notes board --json --id <id>` names |
| `release-links` trips with `<repo>#<N> has no board row` on a PR a session, hand-queued or runner item landed | The item had no row (none recorded, no `from: board:`, no `takes:`, no `Task:` line, and none on the item a `from: item:` names), so nothing named the PR. `kblab land merge` now files a row on the project's agent board from the item's title, records it as the item's `row:` and closes it with the PR as proof (`landed_row` in `.local/src/fleet/src/land/run/record.rs`, `item-row: added ...`), while admission row `notes-admit-landed` is on. Canary, trainee and job items own no row and get none. When the title twins an open row, nothing is added and the `item-row:` line names that row: if it is this work, record it on the item and re-run `kblab land merge <N> --item <slug>`. The row is off until ask TpTOeh is answered on. With it off the add exits 1 and the line `item-row: no row added` gives the hand commands (a session's `kblab board add` goes to the outbox, so triage files the row open: close it then with the proof): `kblab board add <board> --owner agent -- "<title> #<prio> #size/s"`, `kblab item set <slug> row=<board>:<id>`, `kblab board done <board> <id> --proof pr:<repo>#<N>` |

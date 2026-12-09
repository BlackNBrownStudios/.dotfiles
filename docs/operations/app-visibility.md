# App visibility

Where each app shows on each surface, and what a surface lacks. Read from the code on 2026-12-09 (ar-8634); no behavior changed. The public repo's leak scan (`.githooks/sensitive-tokens.txt`) bans one app's name and the home domain, so this page writes the app as `<pmp>` (its project-map code is `pmp`; the key is the app's full lower-case name) and names no host. Paths without a repo name are under `.local/src/` in this repo (the waybar files under `.config/waybar/`); `apps/` and `scripts/ingress/` paths are in home-config. The counts below are a 2026-12-09 snapshot; re-read them with `hub alerts` and `release-state show --json`, and the Gatus group sizes from home-config `apps/gatus/config.yaml`. Per-app build counts are not measured here: `hub releases --json` could not read the cluster from the workstation that day, so a cell says which view shows builds, never how many.

The short answer: no, the apps do not share one view set. Every app with a project-map entry gets the same release views, but its status checks, flags and alerts depend on three things the project-map and home-config set per app: a Gatus group named for its tracker key, a channel pin on a flag directory, and a channel `telemetry` list. The phone and the waybar show no app at all.

## The facts a cell speaks of

- S, status: the Gatus checks of the app's group, read by the app page. The group is the tracker key, plus `<key>-<channel>` for each non-prod channel (`groups` in `hub-core/src/app_status.rs`). The match is exact.
- R, releases: the app's rows from `release-state` (channels, pins, live versions).
- B, builds: the app's tag and build lines on its page (`build_lines`).
- F, flags: the flag directory whose channel pin names the app (`of_app` and `counts` in `hub-core/src/app_flags.rs`).
- A, alerts: two sources that do not agree. On the app page, the watches named in a channel's `telemetry` (`context` in `hub-core/src/app_status.rs`). On the project head and the Alerts tab, the watches whose `project:` is the app (`project_badge` in `hub-core/src/alerts.rs`).

## The views, by surface

| Surface | Per-app views | What it holds |
|---|---|---|
| hub TUI | Releases tab, apps table (layout id `apps`, its `CHECKS` column in `hub-tui/src/releases.rs`) | R, S as a one-word badge |
| hub TUI | App page: `detail` in `hub-tui/src/releases.rs`, with `status`, `build_lines` and `app_flags_line` | S, R, B and A by telemetry; F is a line pointing at agent-web, no flag data |
| hub TUI | Releases > Flags (layout id `flags`, `flags_lines`) | a pointer to agent-web only, no flag directory |
| hub TUI | Project page, Releases section `p-apps` (`open_lines` in `hub-tui/src/projtab.rs`) and the head badges in `hub-core/src/page.rs` | R and S in the `p-apps` table (no flags column); R, S and A as head lines |
| agent-web | App page: `appDetail`, `appStatus`, `appFlags` in `agent-web/static/releases.js` (route `releases_app` in `agent-web/src/main.rs`) | S, R, B, F, A by telemetry |
| agent-web | Project page, Releases section `p-apps` (`pReleases`, `pFlagCell` in `agent-web/static/projects.js`) | R, F, S and A badges |
| agent-web | Alerts tab (`agent-web/static/alerts.js`, layout id `alerts`) | A by watch |
| phone | `cards::releases` and `cards::alerts` in `hub-core/src/cards.rs`, `projects` in `hub-core/src/phone.rs` | one Releases card row per app that is not calm, a Projects row per project in flight, an alert count |
| waybar | `custom/health` (`.config/waybar/health.sh`), `custom/projects` (`.config/waybar/projects.sh`) | tripped watches by system, projects in flight |

The phone and the waybar are card and chip surfaces. They list an app only when its release level is not calm (phone), or not at all (waybar), and they never show S, B or F. Per-app Gatus results reach neither (the waybar's fleet and host dots poll the Gatus statuses API, which is not per app): no `cc:` rule in home-config `apps/monitoring/prometheus-rules-command-center.yaml` reads `gatus_results`, so a Down check shows on agent-web and the hub TUI only.

## Per-app table

Hub TUI and agent-web carry the same set per app, except F, which only agent-web draws (the hub TUI has a pointer, `app_flags_line` in `hub-tui/src/releases.rs`), so a letter in one is a letter in the other for R, S, B and A (both read `hub_core::app_status`, `hub_core::app_flags` and `hub_core::releases`). A letter is shown on the app page; a project-head cell repeats R and the badges. "none" is the surface lacking the fact. The phone and waybar columns are the same for every app, so each cell says which view could name it.

| App (project-map key) | Hub TUI | agent-web | Phone | Waybar |
|---|---|---|---|---|
| <pmp> | R B; S: groups `<pmp>` (2 checks), `<pmp>-preview` (3); F (agent-web only): `<pmp>-preview`; A: telemetry 5 watches, project 6 | same, and F is drawn in full | R only while not calm; A as a count; S, B, F none | A by system; the rest none |
| binks | R B; S: group `binks` (3); `binks-preview` has no check; F (agent-web only): `binks-api`, `binks-preview`; A: telemetry 2, project 6 | same, and F is drawn in full | as above | as above |
| black-dev | R B; S: groups `black-dev` (2), `black-dev-preview` (1); F none; A: telemetry 2, project 2 | same | as above | as above |
| kenneth-black-portfolio | R B; S: groups `kenneth-black-portfolio` (2), `kenneth-black-portfolio-preview` (1); F none; A: telemetry 0, project 1 | same | as above | as above |
| bnb-studios | R B; S: group `bnb-studios` (2), the preview Ingress carries the same group and no check of its own; F none; A none | same | as above | as above |
| unity-core-playground (game) | R B; S none (no group); F (agent-web only): `playground-server`; A: telemetry 0, project 13 | same, and F is drawn in full | as above | as above |
| trader | R (implicit row); S none: trader's host on the home domain is in group `ingress`; F none; A: project 1 | same | as above | as above |
| dodginballs (game) | R B; S none; F none; A none | same | as above | as above |
| apociseum (game) | R B; S none; F none; A: project 1 | same | as above | as above |
| shape-city (game) | R B; S none; F none; A: project 1 | same | as above | as above |
| tilecast | R (one alpha channel); S none; F none; A none | same | as above | as above |
| time-tangle, office-cup, ndt-calculator, pick-a-number, gungan, freelance | R (implicit row from the tag glob); S none; F none; A none | same | as above | as above |

Watch counts are one measurement on 2026-12-09: `project:` lines under `~/.agent/watches`. Telemetry counts are the watch ids in each channel's `telemetry` list in the release-state snapshot of that day.

## Gatus groups and flag directories with no app

| Name | Where it comes from | Where it shows |
|---|---|---|
| Gatus groups `ingress` (44 checks), `home-k3s` (15), `apps` (6), `standalone` (5), `monitoring` (4), `game-servers` (1) | home-config `apps/gatus/config.yaml`; none is a tracker key | no app page reads them: `groups` only builds an app's own names. Gatus's own page is their view |
| flag directory `mem0` | home-config `apps/mem0/flags.properties`; no channel pins `apps/mem0/...` | agent-web Releases > Flags only (layout id `flags`); `of_app` never cuts it to an app |
| flag directories `binks-api`, `binks-preview`, `<pmp>-preview`, `playground-server` | each is pinned by a channel of binks, binks, <pmp>, unity-core-playground | that app's agent-web page and project head, and agent-web Releases > Flags |

## Why two apps differ

- A missing Gatus group. Status comes from a group named exactly the tracker key. `project-map-doctor` checks that a prod-web app has a group and skips games. The gaps are hosts it does not tie to an app: trader's host is generated into `ingress` because its Ingress (home-config `apps/freqtrade/ingress.yaml`) has no annotation naming its Gatus group, and the three <pmp> preview hosts sit in `ingress` for the same reason (home-config `scripts/ingress/gen-gatus-ingress-checks.py` defaults the group to `ingress`). The app page of each reads fewer checks than the app has. A game with no HTTP host has nothing to probe.
- A missing channel pin. A flag directory shows on an app only when one of that app's channels pins `apps/<dir>/...`. `mem0` has no tracker key, so it has no app.
- A missing project-map key. An app with tags but no targets gets one implicit release row: no channel, so no `<key>-<channel>` group, no flag pin and no telemetry. Seven apps are in that state (the six above and trader).
- Two alert sources. The app page counts watches named in a channel's `telemetry`; the project head counts watches by `project:`. unity-core-playground reads 0 on its app page and 13 on its project head; kenneth-black-portfolio 0 and 1. Only <pmp>, binks and black-dev declare telemetry.
- Surface kind. The phone and the waybar have no per-app view by design; the two lack S, B and F for every app.

## Gaps filed

Each gap is a fix row in the agent-runtime outbox, filed 2026-12-09 from ar-8634. The outbox gives a row no id until inbox triage, so the rows are named by title; find one with `notes ptask agent-runtime --agent list` and the tag `#from/ar-8634`.

- fix(gatus): trader's probe sits in the ingress group, so its status page reads no check
- fix(gatus): the three <pmp> preview hosts sit in the ingress group and not in <pmp>-preview
- fix(app-flags): the mem0 flag directory has no app to show on, only agent-web Releases > Flags
- fix(views): an app page counts channel telemetry watches while the project head counts watches by project, so the two disagree
- fix(project-map): six apps have no target, so no channel, no Gatus group and no flags (time-tangle, office-cup, ndt-calculator, pick-a-number, gungan, freelance; trader is the seventh and has its own row)
- fix(views): the phone and the waybar show no per-app status, and no Health rule reads Gatus results, so a Down app reaches only agent-web and the hub TUI
- docs(gatus): home-config `apps/gatus/config.yaml` names the status page the agents host's `#apps/<key>`, which is `#releases/apps/<key>` now

## Verdict

No. Three sets exist. Six apps (<pmp>, binks, black-dev, kenneth-black-portfolio, bnb-studios, unity-core-playground) show release rows plus some of status checks, flags and alerts, and no two have the same mix. The games and tilecast show releases, plus a project alert for apociseum and shape-city. Of the seven apps with no target, trader has a host and a project alert, and the other six show one implicit release row and nothing else. The views are the same code for every app; what differs is what the project-map and home-config feed them, so each gap above is a missing declaration and no view is missing.

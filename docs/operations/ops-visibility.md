# Ops visibility

Every fact the ops site gathers, and the view that draws it. Read from the code at `84bbb14cc5` on 2026-12-09 (ar-8633); no behavior changed, and a `file:line` here is that commit's, so find a symbol by the name in its cell if the line has moved. The ops site is `layout::SITES` id `ops` in `.local/src/hub-core/src/layout.rs`, and its tabs are Infra, Alerts, Ops, Releases and Schedules. The public repo's leak scan (`.githooks/sensitive-tokens.txt`) bans one app's name and the home domain, so this page names no app and no host. For what each app shows, see [app-visibility.md](app-visibility.md).

A fact counts as shown only when a view reads it and draws it. A struct field that is gathered, searched or sorted on but never drawn is not shown. Each "Not shown" item below was checked with `rg -nw <field>` over `hub-tui/src`, `agent-web/static` and `agent-web/src`.

## How to read the tables

- Paths are under `.local/src/`. The hub-core column is a full path. `tui/` is `hub-tui/src/`, `web/` is `agent-web/static/`, `webrs/` is `agent-web/src/`. The two surfaces read the same hub-core data: the hub TUI is ratatui, agent-web is `webrs/` plus the `web/*.js` pages.
- The layout column is `<tab>/<section>`, the ids in `hub-core/src/layout.rs`. A section id shared by two tabs (`table`, `detail`) needs its tab. The Ops tab has `sections: &[]` (`layout.rs:545`): it is drawn by headline cards, so its id is the tab id `ops`. `infra` alone is the tab, for a fact drawn above its sections.
- Shown: `both`, `TUI only` or `web only`. A dash in a surface column means that surface draws nothing of it.
- Shared tables use `hub_core::table::Row` and its `COLUMNS`. The web draws only the keys in `COLUMNS` that have both a label and a cell (`web/table.js`), so a column can exist in the hub-core table and not show on the web.
- Phone, waybar and briefing readers of these facts are out of scope. App-level status is in app-visibility.md.

## Infra

Layout tab `infra` (`layout.rs:444`): sections machines, pools, ci, waiting, local, runs, pipelines, tests, quarantine, jobs, providers.

| Fact | hub-core source | Layout | hub TUI | agent-web | Shown |
|---|---|---|---|---|---|
| Machine row: host, state, cpu, 6h cpu, load, mem, temp, disk, running, next, up | `hub-core/src/machines.rs:57-101` | `infra/machines` | `tui/infratables.rs:493`, `:519` | `web/infra.js:133-149` | both |
| Machine rebooted and where it runs | `hub-core/src/machines.rs:105`, `:60` | `infra/machines` | `tui/infratables.rs:519` | `web/infra.js:133` | both |
| Booked bar and "+N off" | `hub-core/src/machines.rs:92`, `:206` | `infra/machines` | `tui/infratables.rs:501` | `web/infra.js:100` | both |
| Machine page: parts, slots in use, running jobs | `hub-core/src/machine_page.rs:394`, `:39` | `infra/machines` | `tui/machinetab.rs` | `web/infra.js:512` | both |
| Machine split of booked units (tooltip) | `hub-core/src/machines.rs:99` | `infra/machines` | - | `web/infra.js:100` | web only |
| Machine core_busy strip | `hub-core/src/machines.rs:88` | `infra/machines` | - | `web/infra.js:133-149` | web only |
| Space: head line (TUI only), table, notes, other's share past its bound on the web | `hub-core/src/workload.rs:173`, `:415` | `infra/machines` | `tui/board.rs:42`, `:76`; `tui/infratables.rs:440` | `web/infra.js:55` | both |
| KPI tiles NODES, HEARTBEATS, AGENT RUNNERS (name, value) | `hub-core/src/infra.rs:135`, `:351` | `infra/machines` | `tui/board.rs:111-131` | `web/infra.js:46` | both |
| KPI sub-line and tone, the CI RUNNING tile; the CORES, MEM and DISK tiles (the TUI's Space head line) | `hub-core/src/infra.rs:135`, `:351` | `infra/machines` | - | `web/infra.js:46` | web only |
| Units head, line and rows (the pool block); pending-jobs line | `hub-core/src/jobpods.rs:267-285`, `:419`; `hub-core/src/infra/page/ci.rs` `pool` | `infra/ci` | `tui/pagedraw.rs` | `web/page.js` | both |
| Overall status pill (`cc:overall_status`) | `hub-core/src/infra.rs:284` | `infra` | `tui/app/draw.rs:124-133` (top bar, every tab) | `web/infra.js:599` (Infra tab only) | both |
| Pool row: running, waiting, oldest, done 1h, 5h and 24h, usual, pass | `hub-core/src/machines.rs:214-241` | `infra/pools` | `tui/infratables.rs:574`, `:581` | `web/infra.js:153-168` | both |
| Pool machines list and the off flag | `hub-core/src/machines.rs:246`, `:267` | `infra/pools` | `tui/infratables.rs:581`; the `off_line` text only here | `web/infra.js:153-168` | both |
| Pool machine links | `hub-core/src/machines.rs:246` | `infra/pools` | - | `web/infra.js:153-168` | web only |
| Pool page parts | `hub-core/src/pool_page.rs:57`, `:96`, `:143` | `infra/pools` | `tui/pooltab.rs` | `web/infra.js:545` | both |
| CI machines table: units, taken, real, mem, jobs, running | `hub-core/src/jobpods.rs:164-171`, `:252`; `hub-core/src/infra/page/ci.rs` `machines_table` | `infra/ci` | `tui/pagedraw.rs` | `web/page.js` | both |
| Machine slots and busy slots | `hub-core/src/machines.rs:69`, `:71` | `infra/ci` | `tui/pagedraw.rs` (CI machines only) | `web/page.js` (CI machines only) | both |
| Runners head (`Glance.head`) | `hub-core/src/ci/glance.rs:83-149`; `hub-core/src/infra/page/ci.rs` `ci_head` | `infra/ci` | `tui/pagedraw.rs` | `web/page.js` | both |
| Failed in 24h | `hub-core/src/builds.rs:340`; `hub-core/src/infra/page/ci.rs` `parts` | `infra/ci` | `tui/pagedraw.rs` | `web/page.js` | both |
| Runners table: host, slot, state, pool, ran, usual, job, ref | `hub-core/src/ci.rs:71`; `hub-core/src/infra/page/ci.rs` `runners_table` | `infra/ci` | `tui/pagedraw.rs` (the `e` fold) | `web/page.js` (a fold, shut) | both |
| CI day tiles (runs, pass, failed, cancelled, local) | `hub-core/src/ci/day.rs:9` | `infra/ci` | - | `web/infra.js:239`, `:257` | web only |
| Waiting jobs: job, pool, ref, n, wait, needs, can | `hub-core/src/ci.rs:115-154`; `hub-core/src/ci/rows.rs:89` | `infra/waiting` | `tui/infratables.rs:672`, `:685` | `web/infra.js:185-197`, `:279` | both |
| Waiting STARTS column | `hub-core/src/ci.rs:115-154` | `infra/waiting` | `tui/infratables.rs:680` | - (`QUEUED_CELLS.starts`, `web/infra.js:195`, is never drawn) | TUI only |
| Local Unity gate failures | `hub-core/src/infra/page.rs` | `infra/local` | `tui/pagedraw.rs` | `web/page.js` | both |
| Run row: started, state, repo, workflow, class, branch, took, owner, usual, p90, ETA, tag | `hub-core/src/builds.rs:100`, `:154`, `:159` | `infra/runs` | `tui/builds.rs:607` | `web/ci.js:48` | both |
| 30-day run counts line | `hub-core/src/builds.rs:334`, `:362` | `infra/runs` | `tui/builds.rs:70` | - | TUI only |
| Class totals (minutes and cost by class) | `hub-core/src/builds/totals.rs:21`, `:71` | `infra/runs` | `tui/builds.rs:101` | `web/ci.js:39` | both |
| Run detail: header, jobs, attempts, cost | `hub-core/src/run_detail.rs:138`, `:234` | `infra/runs` | `tui/builds.rs:210`, `:273` | `web/ci.js:177`, `:167` | both |
| Run forge, event, title, PRs and per-job steps | `hub-core/src/builds.rs:100`; `hub-core/src/run_detail.rs:138` | `infra/runs` | - | `web/ci.js:184-188`, `:334` | web only |
| Run page: changes, tests, stages, artifacts, chain | `hub-core/src/run_page.rs:102` | `infra/runs` | `tui/builds.rs:332`, `:403`, `:432`, `:463` | `web/ci.js:203-243` | both |
| Pipelines table | `hub-core/src/pipelines.rs:34` | `infra/pipelines` | `tui/pipetab.rs:64` | `web/ci.js:387` | both |
| Pipeline running count | `hub-core/src/pipelines.rs:65` | `infra/pipelines` | - | `web/ci.js:387` | web only |
| Pipelines summary line | `hub-core/src/pipelines.rs:189` | `infra/pipelines` | `tui/pipetab.rs:73` | - | TUI only |
| Pipeline detail: why, file, purpose, crons, jobs | `hub-core/src/pipelines.rs:198` | `infra/pipelines` | `tui/pipetab.rs` | `web/ci.js:459`, `:433` | both |
| Tests: suites, lanes, picker, totals | `hub-core/src/junit/pick.rs:178`, `hub-core/src/junit.rs:91`, `:270` | `infra/tests` | - (`tui/builds.rs:509` is a note) | `web/ci.js:569-628` | web only |
| Flake table | `hub-core/src/flake_read.rs:34`, `:153`, `:309` | `infra/tests` | - | `web/ci.js:688-710` | web only |
| Quarantine lane and table | `hub-core/src/quarantine.rs:31`, `:43`, `:233` | `infra/quarantine` | `tui/builds.rs:526` | `web/ci.js:648-667` | both |
| Failed-suites flag on the section strip | `hub-core/src/junit.rs:270` | `infra` | - (`tui/app/draw.rs:415` has no tests flag) | `web/infra.js:626` | web only |
| Jobs ledger table | `hub-core/src/jobs/mod.rs:119`, `:259` | `infra/jobs` | `tui/app/draw.rs:389`, `:1277` (8-row preview) | `web/jobs.js`; `webrs/jobs.rs:82` | both |
| Jobs CI count line | `hub-core/src/jobs/mod.rs:259` | `infra/jobs` | - | `web/jobs.js:56` | web only |
| Providers: name, state, incidents | `hub-core/src/providers.rs:37`, `:135` | `infra/providers` | `tui/board.rs:244`, `:273` | `web/infra.js:401`; `webrs/infra.rs:66` | both |
| Provider incident and status-page links | `hub-core/src/providers.rs:26` | `infra/providers` | - | `web/infra.js:401` | web only |

## Alerts

Layout tab `alerts` (`layout.rs:507`): sections health, firing, fixes, watches, history. Alertmanager is read for active, unsilenced, uninhibited alerts only (`hub-core/src/alertmanager.rs:17`). Since ar-12048 the page is described once, `page.rs` (`hub-core/src/alerts/page.rs`), and both hubs draw that description (`tui/pagedraw.rs`, `web/page.js`); the surface columns name its builder, and `web/alerts.js` wires only the controls it marks.

| Fact | hub-core source | Layout | hub TUI | agent-web | Shown |
|---|---|---|---|---|---|
| Alertmanager alert: name, severity, since, summary, description, runbook, labels, receivers | `hub-core/src/alertmanager.rs:26-37`; `hub-core/src/alerts.rs:663` | `alerts/firing` | `page.rs` `firing_cells`, `pages` | `page.rs` `firing_cells`, `pages` | both |
| Alert counts (rules and alerts) | `hub-core/src/alerts.rs:289` | `alerts/firing` | `page.rs` `firing` | `page.rs` `firing` | both |
| Health chips (`cc:domain_status`) | `hub-core/src/infra.rs:657`; `hub-core/src/alerts.rs:971` | `alerts/health` | `page.rs` `health` | `page.rs` `health` | both |
| `cc:red_now` rows | `hub-core/src/alerts.rs:559`, `:895` | `alerts/firing` | `page.rs` `firing_cells` | `page.rs` `firing_cells` | both |
| Machinery reds: down runners, stuck runs, a metrics gap | `hub-core/src/alerts.rs:748`; `hub-core/src/infra.rs:525`, `:584` | `alerts/firing` | `page.rs` `firing_cells` | `page.rs` `firing_cells` | both |
| Tripped or errored watch in Firing, with its probe output | `hub-core/src/alerts.rs:621-628` | `alerts/firing` | `page.rs` `opened` | `page.rs` `opened` | both |
| Fix owner join: owner, state, slug, PR | `hub-core/src/alerts.rs:597` | `alerts/firing` | `page.rs` `firing_cells`, `opened` | `page.rs` `firing_cells`, `opened` | both |
| Standing holds | `hub-core/src/alerts.rs:767` | `alerts/firing` | `page.rs` `firing_cells` | `page.rs` `firing_cells` | both |
| Hold Release button | `hub-core/src/alerts.rs:767` | `alerts/firing` | - | `page.rs` `opened` (`hold-release`), `web/alerts.js` `holdRelease` | web only |
| Watches table | `hub-core/src/alerts.rs:222` | `alerts/watches` | `page.rs` `watches`, `watch_cells` | `page.rs` `watches`, `watch_cells` | both |
| Watch counts: watches, needing a look, paused, quarantined (the ok and new counts are no longer shown) | `hub-core/src/alerts.rs:289` | `alerts/watches` | `page.rs` `watches` (head count and says line) | `page.rs` `watches` (head count and says line) | both |
| Fixes list: outcome, red, project, ticket, queued age | `hub-core/src/reds.rs:51`, `:177` | `alerts/fixes` | `page.rs` `fix_cells` | `page.rs` `fix_cells` | both |
| Fix item, session and CI links | `hub-core/src/reds.rs:51` | `alerts/fixes` | `page.rs` `fix_cells` (text) | `page.rs` `fix_cells` | both |
| History: Sentinel pages of the last 7 days | `hub-core/src/alerts.rs:931` | `alerts/history` | `page.rs` `history` | `page.rs` `history` | both |
| Spooled pages ntfy has not taken, with Resend | `hub-core/src/alerts.rs:348`, `:415` | `alerts/history` | - | `page.rs` `history` (`flush`), `web/alerts.js` | web only |
| Alerts that name a machine, on the machine page | `hub-core/src/alerts.rs:425` | `infra/machines` | `tui/machinetab.rs:633` | `web/infra.js` (machine page) | both |

## Ops

Layout tab `ops` (`layout.rs:540`): no sections; `hub_core::cards::overview` draws, as its Ops section, the cards of `cards::SECTION` that map to `ops` (`hub-core/src/cards.rs:1332`), red first. The hub TUI draws them in `tui/overviewtab.rs:28` and the web in `web/overview.js:114`.

| Fact | hub-core source | Layout | hub TUI | agent-web | Shown |
|---|---|---|---|---|---|
| Main red: repos whose nightly on main is red | `hub-core/src/cards.rs:1282` | `ops` | `tui/overviewtab.rs:28` | `web/overview.js:114` | both |
| Health card: domain counts | `hub-core/src/cards/health.rs:8`; `hub-core/src/infra.rs:680` | `ops` | `tui/overviewtab.rs:28` | `web/cards.js:15` | both |
| CI card | `hub-core/src/cards.rs:801` | `ops` | `tui/overviewtab.rs:28` | `web/cards.js:11` | both |
| Alerts card: unfixed, being fixed, no owner, fixes open, firing, red now, watches tripped | `hub-core/src/cards.rs:620` | `ops` | `tui/hometab.rs:244` | `web/overview.js:116`; `web/cards.js:11` | both |
| Releases card | `hub-core/src/cards.rs:988` | `ops` | `tui/overviewtab.rs:28` | `web/cards.js:11` | both |
| Schedules card | `hub-core/src/cards.rs:1033` | `ops` | `tui/overviewtab.rs:28` | `web/cards.js:11` | both |
| Card "counted" tooltip and "+N more" link | `hub-core/src/cards.rs:1400` | `ops` | - (one look-first row, `tui/hometab.rs:303-307`) | `web/cards.js:19`, `:24` | web only |

## Releases

Layout tab `releases` (`layout.rs:552`): sections table, detail, swimlanes, flags. An app page is the `detail` section of one row. Since ar-12167 the Apps table is described once, `page.rs` (`hub-core/src/releases/page.rs`), and both hubs draw that description (`tui/pagedraw.rs`, `web/page.js`); since ar-12301 an app's page (`page::app`: stage, channels, history, builds), the release page and the version page are too (`page::release`, `page::version`); an app's status, changelog and flags are still drawn by each hub.

| Fact | hub-core source | Layout | hub TUI | agent-web | Shown |
|---|---|---|---|---|---|
| App row: level, stage, released text, coverage, gaps | `hub-core/src/releases.rs:244`, `:390`, `:432`, `:703`, `:794` | `releases/table` | `page.rs` `row`, `page` | `page.rs` `row`, `page` | both |
| Apps summary and question line | `hub-core/src/releases.rs:792`, `:353` | `releases/table` | `page.rs` `page` | `page.rs` `page` | both |
| Other-releases fold | `hub-core/src/releases.rs:359` | `releases/table` | `tui/releases.rs:640` | - | TUI only |
| Release runs count | `hub-core/src/builds.rs:474` | `releases/table` | `page.rs` `page` | `page.rs` `page` | both |
| Channels: pin, live version, drift, tag, deps, deploy history and error, watches; each side's source, image, build, reason and error | `hub-core/src/releases.rs` `Release`, `Side` | `releases/detail` | `page.rs` `app` (`channel_row`, `channel`) | `page.rs` `app` | both |
| Tag history | `hub-core/src/release_graph.rs` `Shipment` | `releases/detail` | `page.rs` `app` | `page.rs` `app` | both |
| Builds tied to a tag | `hub-core/src/releases.rs` `AppBuild` | `releases/detail` | `page.rs` `app` | `page.rs` `app` | both |
| Changelog | `hub-core/src/releases.rs:1371` | `releases/detail` | `tui/releases.rs:690-723` | `web/releases.js:259` | both |
| Release page and version page | `hub-core/src/release_page.rs`, `hub-core/src/version_page.rs`; described in `hub-core/src/releases/page.rs` `release`, `version` | `releases/detail` | `page.rs` `release`, `version` | `page.rs` `release`, `version` | both |
| A release in numbers, and an app's versions table | `hub-core/src/release_page/report.rs` | - | `hub releases page`, `hub releases versions` (`hub-tui/src/releasecmd.rs`) | - | CLI only |
| Flow lanes | `hub-core/src/lanes.rs:304`, `:375`, `:484` | `releases/swimlanes` | `tui/releases.rs:898` | `web/releases.js:437-455` | both |
| Flags: files, items, rollout, switch | `hub-core/src/app_flags.rs:83`, `:146`, `:159-171`, `:260-327` | `releases/flags` | - (a pointer to agent-web only, `tui/releases.rs:750`, `:867`) | `web/releases.js:467-520`, `:526` | web only |
| Flag counts on a project page | `hub-core/src/app_flags.rs:311-327` | `releases/flags` | - | `web/projects.js:396-402` | web only |
| Gatus app status: banner, uptime, latency text, 90-day marks, unchecked, context | `hub-core/src/app_status.rs:57`, `:79-116`, `:314` | `releases/detail` | `tui/releases.rs:795-827` | `web/releases.js:683-713` | both |
| Gatus incidents | `hub-core/src/app_status.rs:47`, `:67` | `releases/detail` | `tui/releases.rs:839-842` (5 lines) | `web/releases.js:692` (paged) | both |
| Gatus 24h latency bars, check group, monitor link, read time | `hub-core/src/app_status.rs:81`, `:90`, `:114`, `:116` | `releases/detail` | - | `web/releases.js:672`, `:685`, `:705`, `:707` | web only |

## Schedules

Layout tab `schedules` (`layout.rs:582`): sections table, detail. Four kinds are read: CI scheduled workflows (the `schedules-sync` state file, `hub-core/src/schedules.rs:656`), agentctl runners (`:750`), `systemctl --user` timers (`:1333`) and k8s CronJobs from kube-state-metrics through one Prometheus (`:1218`). The hub TUI file is `tui/schedules.rs`, the web page `web/schedules.js`.

| Fact | hub-core source | Layout | hub TUI | agent-web | Shown |
|---|---|---|---|---|---|
| Kind, name, state, schedule in words, next start, last run, took, last pass, last fail, streak, triage | `hub-core/src/schedules.rs:61-102` | `schedules/table` | `tui/schedules.rs:130-159` | `web/schedules.js:21-38` | both |
| Why a row has its state | `hub-core/src/schedules.rs:71` | `schedules/detail` | `tui/schedules.rs:167` | `web/schedules.js:21`, `:56` | both |
| Purpose, inside, before, after, open triage | `hub-core/src/schedules.rs:77`, `:96`, `:98`, `:100`, `:102` | `schedules/detail` | `tui/schedules.rs:178-184` | `web/schedules.js:57-58` | both |
| Run history: time, result, took, failed jobs | `hub-core/src/schedules.rs:45-55`, `:103` | `schedules/detail` | `tui/schedules.rs:187-200` | `web/schedules.js:42-51` | both |
| Run URL | `hub-core/src/schedules.rs:52` | `schedules/detail` | `tui/app/keys.rs:1165` (key `o`) | `web/schedules.js:45` | both |
| Runner page link on an agentctl row | `hub-core/src/schedules.rs:105` | `schedules/table` | `tui/app/keys.rs:1152` | `web/schedules.js:82` | both |
| Sources that could not be read | `hub-core/src/schedules.rs:294` | `schedules/table` | `tui/schedules.rs:66` | `web/schedules.js:72` | both |
| Summary line: counts and CI read age | `hub-core/src/schedules.rs:1163` | `schedules/table` | `tui/schedules.rs:63` | - | TUI only |
| Repo facet | `hub-core/src/schedules.rs:73` | `schedules/table` | - | `web/table.js:72` | web only |

## Not shown

Facts the code gathers or could gather that no view draws. Each has a fix row in the agent-runtime outbox, filed 2026-12-09 from ar-8633: `notes ptask agent-runtime --owner agent list`, tag `#from/ar-8633`, by title ([app-visibility.md](app-visibility.md#gaps-filed) says why).

| Fact | hub-core source | Why no view draws it | Fix row title (outbox) |
|---|---|---|---|
| Silenced and inhibited Alertmanager alerts | `hub-core/src/alertmanager.rs:17` | filtered at the query; no `/api/v2/silences` read | fix(views): no ops view shows the Alertmanager alerts that are silenced or inhibited, so a muted alert is invisible |
| Alertmanager Watchdog and InfoInhibitor (severity none) | `hub-core/src/alertmanager.rs:58` | dropped by design | fix(views): no ops view shows the Alertmanager Watchdog and InfoInhibitor alerts, so the alert pipeline's own liveness is invisible |
| Prometheus alert rules, pending and inactive alerts | `hub-core/src/infra.rs:101` | the only `ALERTS{}` query is HostOwnerRunaway; no rules or alerts API call | fix(views): no ops view lists Prometheus alert rules or pending and inactive alerts, only firing ones that reach Alertmanager |
| Alertmanager generatorURL, endsAt, fingerprint, status | `hub-core/src/alertmanager.rs:59` | never parsed | fix(views): the Alertmanager generatorURL, endsAt, fingerprint and status are never parsed, so a firing row has no link back to its rule |
| Pool 1h and 5h pass rate | `hub-core/src/machines.rs:230` | feeds the glance text only | fix(views): no ops view shows a runner pool's 1h and 5h pass rate, only the 24h one |
| Pool slot count | `hub-core/src/machines.rs:221` | only `off()` (`:267`) reads it | fix(views): no ops view shows a runner pool's slot count, only whether the pool is off |
| Watch last trip time | `hub-core/src/fleet/runner.rs:129` | no view reads `lasttrip` | fix(views): no ops view shows a watch's last trip time |
| Why a watch tripped (`Alert.reason`) | `hub-core/src/alerts.rs:99` | only the `hub alerts --reasons` CLI reads it | fix(views): no ops view shows why a watch tripped (Alert.reason); only the hub alerts --reasons CLI does |
| A red's cause | `hub-core/src/reds.rs:61` | search text only | fix(views): no ops view shows a red's cause, only search reads it |
| Release provenance and telemetry tally | `hub-core/src/releases.rs:240`, `:268` | provenance feeds `level` (`:915`); the tally is never read | fix(views): no ops view shows a release's provenance or its telemetry tally |
| Deploy commit sha | `hub-core/src/releases.rs:123` | no view reads `Deploy.sha` | fix(views): no ops view shows the commit sha of a deploy |
| Gatus checks in groups that are no app's | `hub-core/src/app_status.rs:122` | `groups` builds only an app's own names; see app-visibility.md | fix(views): Gatus checks in groups that are no app's (ingress, home-k3s, apps, standalone, monitoring, game-servers) show on no ops view |
| Schedule interval and stale grace | `hub-core/src/schedules.rs:91`, `:117` | feed `judge` (`:155`) only | fix(views): no ops view shows a schedule's interval or its stale grace, so the bar a row is judged against is hidden |
| Schedule kinds that are never read: system systemd timers, cron and at jobs, launchd agents, Forgejo `on.schedule` triggers | `hub-core/src/schedules.rs:1278` | every timer query is `--user`; `schedules-sync` lists scheduled workflows in its GitHub branch only | fix(views): the Schedules tab reads no system systemd timers, cron or at jobs, launchd agents or Forgejo on.schedule triggers |

The last row's unread kinds are unread by the code; whether any such schedule exists on a machine was not checked.

## Shown on one surface only

The Shown column marks them. By section:

- Infra, TUI only: the Waiting STARTS column, the 30-day run counts line (`tui/builds.rs:70`), the pipelines summary line. Web only: the machine split tooltip and core_busy strip, KPI sub-lines and tones, CI day tiles, the run forge, event, title, PRs and per-job steps, the pipeline running count, the whole Tests suites block and the Flake table, the Jobs CI count line, provider links.
- Alerts, TUI only: the ok and new watch counts. Web only: the hold Release button, fix links, spooled pages with Resend, and the watch and fix chips and search.
- Ops, web only: the card "counted" tooltip and "+N more" link.
- Releases, TUI only: the release summary, question line and others fold. Web only: all flag data, the last deploy line, deploy and side build detail, Gatus latency bars, check group and monitor link.
- Schedules, TUI only: the summary line. Web only: the repo facet.

Two web reads that never draw: `QUEUED_CELLS.starts` (`web/infra.js:195`) has no column to draw, and `web/ci.js:544-558` reads `r.history` and `r.flake` on a suite row, which `hub-core/src/junit.rs:91` `Suite` has no field for.

## Corrections to app-visibility.md

The audit read the hub TUI flag and p-apps code that app-visibility.md describes, and found four claims that do not hold. They are fixed in the same change.

- F, flags, is not on the hub TUI app page or Releases > Flags. The TUI draws only a pointer to agent-web (`tui/releases.rs:750` `app_flags_line`, `:867` `flags_lines`). Only agent-web reads the Forgejo and cluster flag files.
- The hub TUI `p-apps` table has no flags column (`tui/projtab/overview.rs` has APP, STATUS, DEPLOYED, RELEASED, LINE).
- The R, S and A badges are project-head lines on both surfaces (`tui/projtab.rs:924-942`, `web/projects.js:262-274`) and sit outside the `p-apps` columns.
- Gatus reaches the waybar by another module: `fleet_pulse.sh` and `config.base` poll the Gatus statuses API for the fleet and host dots. No per-app Gatus status reaches the phone or the waybar.

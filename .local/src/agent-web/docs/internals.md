# agent-web internals

How agent-web is built, for someone changing it: where each tab's code is, how reads are kept, how the page reads and writes, and how to test a change. Using and running it: [../README.md](../README.md). The Flow tab: [flow.md](flow.md). Each file's own header comment holds the detail this map leaves out.

## Pieces

A tab's server half is the route and its `src/` module, usually a thin wrapper over the hub-core reader the hub TUI draws too; its page half is a `static/` script. Tabs, inner tabs, groups and sites are `hub_core::layout`.

| Piece | Source |
|---|---|
| Site openings (Overview, Work, Agents, Ops) | `/api/opening?site=<id>`, `hub_core::opening::page`, drawn by `static/opening.js`; the nine-number strip is `cards::strip`, the widget Bar's values |
| Home | `/api/home` (`home.rs` `home_board`) is `hub_core::home::build` over `state.json`, agent-queue and Infra's Prometheus read; `static/home.js` draws it as Work's lead and tail in the opening frame (`opening.js` `openingHtml`) |
| Asks and answer cards | Home's Needs you rows open an answer card (`static/waiting.js`) read from the end of the transcript (`agent_core::transcript::open_question_at`); answers go through the `ask-answer` action. Parked asks: `/api/asks/parked` (`boards::ask_list`) |
| Daily | `/api/focus?t=<target>` (`src/focus.rs`), `hub_core::focus::read` over `notes show --json`; `static/focus.js` |
| Daily's outbox | `/api/outbox` (`src/outbox.rs`), hub-core `outbox` over `notes outbox show --json`; `static/outbox.js`, its Intake panel `static/triage.js` |
| Reports | `/api/reports` (`src/reports.rs`), `hub_core::reports::read_lists`; `static/reports.js` |
| Projects | `/api/projects`, `/api/board`, `/api/sprints`, `/api/deliverables`, `/api/stages` (their `src/` modules); `static/projects.js`, `board.js`, `sprints.js`, `ladder.js` and `departments.js` (Ladder and Coverage draw `hub_core::stages::page` and `hub_core::departments::page` through `page.js`). The Focus strip is `hub_core::projects::focus_json` |
| Tasks | `/api/tasks`, `hub_core::tasks::all` (`src/tasks.rs`) over the inbox, board rows and queue items; `static/tasks.js` |
| Flow | [flow.md](flow.md), element by element. The rail is `GET /api/flow`; the stage tables are `GET /api/tasks/<stage>` and the item history `/api/queue/history` (`src/queue.rs`, the one cache that runs agent-queue), drawn by `static/flow.js` and `queue.js`. The dispatch panel's head is `/api/dispatch/now` (`src/dispatch_now.rs`, `hub_core::dispatch_now`), drawn by `static/dispatch.js` |
| Sidebar and Sessions table | `/api/agents` and `/api/sessions/table` over one read, `hub_core::session_table::Live`, plus the worker panel's rows (`session_table::worker_rows`); `static/sessions.js` |
| Session and Task pages | `#sessions/sessions/<id>` and `#projects/rows/<id>`: [record-pages.md](record-pages.md) |
| Sessions header | `/api/sessions/capacity` (`src/sessions.rs`, `hub_core::capacity`) |
| Sessions overview | fleet-state's `state.json` through `/api/watch`; `static/watch.js` |
| Transcript | `/api/transcript`, `hub_core::transcript` paged by byte offset from the end; an ended session reads its harness's record (`hub_core::conversation`); `static/convo.js` |
| Live screen, typing, keys | `/api/screen` is `tmux capture-pane` on the agent's pane id. `/api/send` is `load-buffer` plus `paste-buffer -p` (bracketed), then Enter once the paste is drawn. Keys are a fixed list: Enter, Escape, arrows, Tab, Shift-Tab, Space, 1-9 |
| Session actions | the action table's session rows, mapped to their commands by hub-core `session_actions` |
| Action table | `POST /api/action/<name>` (`src/action.rs`) runs one row of `hub_core::action_table`, the typed table of controls the hub TUI and `kblab <noun> <verb>` run too; `GET` lists them for `static/actbar.js`, the one place a page asks before an action (`tests/agent-web/text.test.mjs` refuses any other). Every write is audited (`src/audit.rs`) |
| Runners, Shepherd, Lanes | `/api/fleet` and `/api/fleet/runner` (`src/fleet.rs`): the list and a runner's page are `hub_core::fleet::page` sections, drawn by `static/page.js` as the hub's `pagedraw.rs` draws them; `static/fleet.js` keeps routing, the run log pane and clicks; `/api/shepherd` (`src/shepherd.rs`, `static/shepherd.js`); `/api/lanes` (`src/agent_lanes.rs`, `hub_core::agent_lanes`, `static/lanes.js`) |
| Log | inner tabs Work (`src/worklog.rs`, `static/work.js`), Day (`/api/log`), Actions (`/api/actions`, `src/feed.rs`, `hub_core::actions::gather`, `static/actions.js`) and Changes (`/api/log/changes`); `static/log.js` |
| Costs | `/api/costs` (`src/costs.rs`); `static/costs.js` |
| Scorecard | `/api/scorecard` (`src/scorecard.rs`), `hub_core::scorecard::page`; `static/scorecard.js` through `page.js` |
| Settings | `/api/settings` (`src/settings.rs`), `hub_core::settings_page::read` over `settings --json`; `SECTIONS` maps a key's group to its section. `static/settings.js`; each key is a `static/setrow.js` row whose edits run the `setting-set` and `setting-end` actions |
| Alerts | `/api/alerts` (`src/alerts.rs`), `hub_core::alerts::read`; the page is `hub_core::alerts::page`, drawn by `static/page.js`, wired by `static/alerts.js` |
| Infra | `/api/infra` (`src/infra.rs`, `static/infra.js`); Jobs `/api/jobs` (`static/jobs.js`); Runs `/api/builds` (`src/builds.rs`, `static/ci.js`); Pipelines `/api/pipelines`, `hub_core::pipelines::page`; Tests `/api/tests` |
| Releases | `/api/releases` and its `app`, `release`, `version` routes (`src/releases.rs`, `hub_core::releases::page`); Queue build is `releases::build::form`; `static/releases.js` |
| Schedules | `/api/schedules` (`src/schedules.rs`), `hub_core::schedules::page`; `static/schedules.js` |
| Widget | `/widget.json` (`src/widget.rs`, `hub_core::widget_doc` over `src/cards.rs`), push (`src/push.rs`), setup (`src/setup.rs`). A new card is a `hub_core::cards::ORDER` row plus a `SECTION` or `WIDGET_ONLY` row, then a `WIDGETS` row |
| Phone list | `/api/phone*` (`src/phone.rs`), HA's bearer from the LAN; `/healthz/phone` says how the token fared |
| Restarts | `/healthz/restarts` (`src/restarts.rs`, `hub_core::unit_exits`) over `~/.agent/unit-exits/agent-web.service.jsonl` and the cgroup's `memory.events` |
| Tab opens | `/api/tab-hit` (`src/tab_hits.rs`), sent by `tabHit` in `static/app.js` |
| Live updates | `/api/events` (SSE) from the inotify watcher in `src/watcher.rs` |
| Sidebar and phone width | `src/assets.rs` renders the nav from `hub_core::layout` into web-kit's `<kb-shell>`; under 900px it folds behind the menu button |

## The page

`src/index.html` is markup only. Every other file is under `static/`, compiled in with `include_bytes!` and served at `/static/<name>` with no sign-in (`src/assets.rs`): they are public code and carry no data. The scripts share one global scope and load in order without `defer`: `ui.js` (shared helpers and `mutate`), `query.js` (reads), `md.js` (markdown: escapes first, http(s) links only), `charts.js`, `app.js` (tab switch and event stream), `waiting.js`, then one file per tab. Each tab registers `TABS.<name> = { show(), onEvent(ev) }`; a tab opens by its name as the hash.

Assets are linked as `?v=<hash of every asset>` and cached `immutable`; the page is `no-cache`. A CSP allows no inline script and nothing from another origin. Fonts and the shared shell come from `.local/src/web-kit/`. Responses but SSE, images and fonts are compressed (`routes.rs` `compression`). While the tab is hidden, events only mark the page behind, and it reads once when it comes back.

## Server reads

Every slow source (agent-queue, fleet-bench, Prometheus, the board feed, the session gather) goes through `src/cache.rs`, so a request is answered from memory. A kept read goes stale on its TTL or on one of its event kinds; a stale read is answered at once and one refresh runs behind it, after which the server sends `{"kind":"ready","of":"<cache>"}` and the open tab reads again. A write through this server outdates the caches it changes (`access.rs` `wrote`), so no read waits on a write. File events arrive once per burst (`watcher.rs` `Burst`).

- Not kept, on purpose: `/api/focus` and `/api/outbox` are an editor's base hash, and a stale copy would merge back as a deletion.
- Kept across restarts: the caches `warm.rs` `kept` lists write `~/.cache/agent-web/kept/<cache>.json` and load it at start (`src/cache/kept.rs`: `RESTART_GAP`, `LOADED_FOR`, `MAX_AGE`). A file that does not read back as this build's type is deleted. A type is listed only when it reads back the same (hub-core `assert_reads_back`).
- Warmed at start, one at a time (`warm.rs` `rest`). `src/tests/warm_list.rs` fails a cache that is neither warmed nor says why its first open may wait, and a kept one that is not warmed.
- Floors: an event-driven cache refreshes at most every `EVENT_FLOOR`, or its module's `at_most_every`.
- One source is read once: agent-queue runs only in `queue.rs` (its test `only_this_cache_runs_agent_queue_reads`), and the sidebar and Sessions table share `session_table::Live`.
- Bounds: at most `REFRESH_SLOTS` refreshes at once; the widget reads every card at most every `cards.rs` `READ_EVERY`; at most `CHILDREN_MAX` commands alive at once (hub-core `limit_children`). A command past `RUN_MAX` answers timed out and keeps its place; one still running after `CHILD_HOLD` gives it back. A refresh over 2 s logs `refresh slow`.

## Reads and writes in the page

`static/query.js` is the one read layer, a plain-JS TanStack Query. A key is a path less its query string, holding one answer, its time, the read in flight and the last error; a `#name` suffix names a second key for the same route.

- `query(path, {stale, keep})`: one fetch per key at a time; an answer younger than `stale` (`QUERY_STALE_MS`) comes from memory, and `keep` saves it in localStorage, so a tab draws its last read at once.
- `queryPeek`, `querySet`, `queryStale` and `queryReady` (marks the keys of a server cache's `ready`).
- `queryPatch(path, fn)` pins `fn` on the key, so every answer that lands while it holds shows with `fn` applied; it returns `{settle, undo}`.
- `queryTab(tab, {reads, draw, kinds, ms})` is a tab's `TABS` entry.

A failed read keeps the last answer and puts the reason in `err`, drawn with `errPanel`.

`mutate` in `static/ui.js` is the one write layer: every POST, PUT and DELETE goes through it, and `tests/agent-web/text.test.mjs` refuses one anywhere else.

- `pending` names the control's write; `pendingAttrs(id)` draws it busy while it runs, and a second write under the same id sends nothing unless `repeat`. `lock` disables a group while any of its writes runs. This is the only busy state (`text.test.mjs`, `busy.test.mjs`).
- `after` runs on success before the control is freed, so a decided row never offers its button twice.
- `patch` changes a key at once and undoes it on failure; `into` writes the record the route answered into a key; `invalidates` marks keys stale. Records come from `POST /api/action/<name>` (`record`, `item`), the `PUT` of `/api/focus` and `/api/outbox` (`base`; a 409 answers the doc as it is now) and `board-write` (`record.row`).

## Several hosts

One agent-web serves every site in `hub_core::layout::SITES`: the `Host` header picks the site and the site its tabs (`Tab::site`, mirrored in `static/app.js` `TAB_SITE` by `the_mirrored_declarations`). Hostnames are not in this source: `src/sites.rs` fetches the site list, keeps the copy and holds the Host allowlist (`hub_core::sites` parses it).

- With a list, an unlisted host gets a 404. Only the machine routes (`/healthz*`, `/widget.json`, `/widget/push-*`, `/api/phone*`) and the `AGENT_WEB_BASE_URL` host pass. With a URL set but no list read yet, the allowlist is closed.
- Only the front runs the Forgejo flow. Another host sets a nonce cookie and goes to the front's `/handoff`, which mints a one-time code (`auth::Handoffs`) that the host redeems at `/oauth/handoff`. Cookies are host-only `__Host-` cookies. A handed-out session ends with the front session it came from.
- A tab of another site, typed or linked, goes to its host with the same fragment.

## Input at the boundary

- `same_origin` (`src/hosts.rs`) refuses a write whose `Origin` is not the request's host, or that carries the session cookie with no `Origin`. A write with neither (Tilecast, `agent-mqtt-publish`) goes on to its route's key check.
- A JSON body is a `deny_unknown_fields` struct, so a mistyped field is a 422.
- Free text that reaches a pane, an ask or a note goes through `cli::plain_text` with a size cap (a pane send's is `MAX_SEND` in `panes.rs`, an answer's `MAX_ANSWER` in hub-core's `action_table/ask_rows.rs`). Ids and names are checked against an allowlist or live state, and commands get argv, never a shell; free text goes after `--`.
- A new field goes through the hub-core argv builder's validator for its CLI (`tasks::argv`, `queue::add_argv`).
- The Forgejo calls run through `curl` with the secret on stdin, so no HTTP client library is linked.

## Test

CI runs these; an agent session leaves them to the PR.

```sh
cargo test && cargo clippy --all-targets -- -D warnings
node --test ../../../tests/agent-web/*.test.mjs    # bats tests/unit/agent_web_queue.bats and agent_web_md.bats run them
node ../../../tests/agent-web/phone/render.mjs      # every tab at phone and desktop width from fixtures, the one-row caption rule
```

A dev instance against a throwaway config, opened at `http://127.0.0.1:8799/#sessions` with the cookie `__Host-agent_web=dev`:

```sh
d=$(mktemp -d); mkdir -p $d/agent-web
echo '{"client_id":"x","client_secret":"x"}' > $d/agent-web/oauth.json
echo '{"dev":{"user":"me","expires":4102444800}}' > $d/agent-web/sessions.json
XDG_CONFIG_HOME=$d AGENT_WEB_VIEWERS=me AGENT_WEB_ADDR=127.0.0.1:8799 AGENT_WEB_FORGEJO_URL=http://x AGENT_WEB_BASE_URL=http://127.0.0.1:8799 ./target/debug/agent-web
```

Set `HOME=$d` and put a file at `$d/.local/state/fleet/state.json` to render Sessions from it. The static files are compiled in, so restart after editing one. For several hosts, add `AGENT_WEB_SITES_URL=file://$d/sites.json` with a copy of the live list moved onto `*.localhost`: `jq '.sites |= map(.host = (.id + ".localhost"))' ~/.config/agent-web/sites.json > $d/sites.json`.

`agent-web-shot` saves pages as PNGs from a headless scratch Firefox: `--base <url>` (repeatable), `--every-tab`, `--width 390`, `--scheme dark`. `--login` signs in on the live lease holder with the sign-in key (minting one only when none exists, deleted after). `--time --budget <ms>` prints each tab's ms to drawn and fails one over budget; `--waterfall` adds each request. `--walk` drives the write controls signed in with a held throwaway queue item and cleans up on every exit; how each control is read is `.local/lib/agent_web_walk.py`. The deploy check and the `agent-web-seat` watch are `.local/src/fleet/src/web_check.rs`, budgeted by `deploy-check.conf`.

| Symptom | Fix |
| --- | --- |
| A tab is slow, or `agent-web-seat` trips on it | The handler runs a CLI per request: put it behind `src/cache.rs` (a `ReadCache`, or an `EventCache` its events outdate) and add it to `warm` or the warm list's `ON_OPEN`. A write that re-reads the tab goes through `mutate` with `into` or `invalidates`, never a whole refresh |
| A throwaway times a tab far faster than live | It did not run the unit's reads. Start it with the unit's environment and PATH (`systemctl --user cat agent-web`) and compare one tab's `--waterfall` with live before comparing numbers |
| A tab is still cold just after a restart | Its cache is not in `warm.rs` `kept` |
| `render.mjs` fails with `fixture columns [...] match no hub-core table` | A hub-core table's columns changed: update that fixture's `table(...)` list in `tests/agent-web/phone/fixtures.mjs`, in hub-core's COLUMNS order |
| Pipelines differ between hubs | Change `hub_core::pipelines::page`; `ci.js` only keeps selection and reads |
| `agent-web-shot --walk` stops with `refused setup: the caller is dispatch` | Only a human's add or a session's own `--running` record enters the queue: run it from your terminal or a session in tmux |
| `systemd-oomd killed N process(es)` | Commands outran their time bounds ([Server reads](#server-reads), Bounds); `journalctl --user -u agent-web \| rg 'still running after'` lists the ones that gave their place back |
| A reader is killed for memory | `journalctl -k \| rg -A1 'task_memcg=.*agent-web'` names it; fix its memory at its source. The unit's `MemoryMax` (private overlay) is the backstop, and `OOMPolicy=continue` keeps one killed child from stopping the server |

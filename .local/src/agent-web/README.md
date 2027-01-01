# agent-web

A web view of the Claude agents running in tmux on this machine. From a phone or another computer you can read any session's transcript or live screen, type into it, press the keys a permission prompt needs, and answer the headless `agent-ask` queue. The board tabs are the tabs of the tmux hub board (`hub:board`, `Prefix+i`) in the same order (`hub_core::layout`), from the same hub-core readers, with charts.

It reuses agent-panel's library (the pane x `~/.claude/sessions` join, the tmux wrappers), so the web list and the `Prefix+g` chooser agree on what an agent is. A new tab or section follows `../docs/dashboards.md`.

This README is for the person using and running it. How it is built, where each tab's code is and how to test a change: [docs/internals.md](docs/internals.md). The Flow tab, element by element: [docs/flow.md](docs/flow.md).

## Use it

Open Gallery in the sidebar footer, or `/static/gallery.html`, to check the shared card head, facts, status pills, folds and tables with fixed sample data. The page follows the browser light or dark theme. Use the browser rendering controls to check both themes at 390px and 1280px. It reads no live records and sends no actions. If the page is missing after an update, rebuild agent-web: its static assets are embedded in the binary.

Compose a wave: open a project's Sprint tab, open its current version, and choose Compose wave. The Board opens for that project and version with New row's Release filled in. Add typed tasks (`feat(ui): add the menu`) to reach the Board directly; plain requests go through intake first. Tick the tasks, then Dispatch to AI: each runs its Board row's Start action (`fleet-dispatch promote`). A refused task stops the dispatch, keeps the rest of the selection, and shows why. Compose wave is offered for the open sprint only.

To AI lane: on the Board, an open human-owned row with an id offers To AI lane, which runs `notes ptask <project> owner -- <id> agent`. It retags the row `#owner/agent` in place without queuing it; Start also queues it.

Wire to task: on the Flow tab, an opened item with no board row offers Wire to task (action row `item-link`). Give it the row as `<project>:<id>` and it runs `agent-queue link <item> <row>`.

Only a live agent accepts input. A fleet worker's sessions are listed too, tagged `@<host>`; their screen and typing go over ssh (`fleet-host-run`), and the other session actions stay local-only.

## What the figures and switches mean

A caption on a page is one row at most, so this section says what a figure counts and what a switch does. Where the hub TUI prints the same words, the constant named is their home.

Alerts:

- "N need a look" counts watches that are tripped, failing or new, as the tab's badge does.
- Recheck and Resolve are `kblab watch recheck` and `kblab watch resolve`; Run a pass probes every watch that is due.
- A paused watch (`kblab watch hold`) is skipped until resumed and keeps the state it stopped at, so a tripped one shows red again on resume if it still trips.
- A quarantine parks a red its owner has taken on: it counts as a warning until it ends or the watch reads OK, and covers only the reds it was taken on.

Settings:

- Precedence: a window in force, then the standing override, then the registry's default. The `settings` command is the same store.
- A hold set here ends on its own and is the file `agent-hold` writes. A claim belongs to one session and only that session releases it.
- Machine mode is `kblab setting mode-set`: it paces how fast work starts, and auto returns to the clock.
- The fleet lease holder runs the singleton lanes (agent-web, Sentinel, inbox-triage). Renew does what `kblab lease renew` does: keeps the lease when held, takes it when free, and starts or stops the singletons to match.

Sessions: a project's Shepherd lease is set when fleet-shepherd starts a pass on it. In Runners, each kind comes from `~/.config/agentctl/lanes.tsv`, and `~` on a cost means part is estimated (`fleet_cost::FLEET_LEGEND`). A judge's tiles count since its prompt last changed; its 7d rates are a separate window.

Costs:

- Budget: what counts as cash is `budget::FOOT`. Spend: the day table's percent and "est." are `fleet_cost::FOOT`, the period rows `spend_history::NOTE`. "Tokens estimated" counts sessions with no cost telemetry.
- The cut table: each cut's source is `costs::source`. Tool and skill dollars are allocated by each session's tokens, never metered. Landed, redo, rev and $/PR are `fleet-bench models` per model family, over queue items only, for the days the line under the table names.
- Windows: 7d and 30d are whole nightly days, the cut table's 24h is the live file, and LAZER DIRECT is `costs::DIRECT_NOTE`. A day whose total passes its session rows by $0.50 or more spent the rest outside any session (helper calls, the gateway), shown once as `+$N not in a session row` (`spend_history::outside_note`): why FLEET 24H and the total row differ.
- Sections: `sections::COUNTS`. Service CPU: `service_cpu::COUNTS`. Burn: `burn::LEGEND`. Consumers: `gateway::LEGEND`.
- Tokens: `claude-recall tool-output` counts them nightly; a call's time is wall clock from call to result, a permission wait included.
- Langfuse: `agent-usage langfuse` reads it nightly; the watch `gateway-errors` trips after two bad nights.

Infra: the CI runners tiles count from midnight and CI is read every 10 minutes; the says line is `Glance::head`, which carries when the queue drains. A suite's runs leave out cancelled and skipped ones. In Jobs, a runner or timer that ran more than once shows its latest run and every failure, and its RUNS count opens them all.

Flow: a switch is a tag on the project's page (`#dispatch/off`, `#prio/focus`, `#intake/paused`, `#inbox/off`); `notes projects --switches` lists them. The intake hours count each line once per column, in the hour it first did that.

Projects: a deliverable's percent is `deliverables::LEGEND`. The Ladder's filer line is the nightly stage filer's last run.

Releases: a flag's flip commits `NAME=value` to the repo and ref the page names and Flux rolls the app; revert the commit to undo it (`app-flags` is the same writer).

## Run

```sh
cargo build --release      # the dotfiles installer does this (build_local_rust_tools)
systemctl --user enable --now agent-web   # unit lives in the private overlay
```

It runs only on the fleet lease holder (`fleet-lease holder`). `AGENT_WEB_ADDR` sets the listen address (default `0.0.0.0:8790`); the cluster ingress in front of it is home-config `apps/agents`. A stop (SIGTERM) answers requests in flight for up to 30 s. The journal gets one `agent-web: <METHOD> <path> ua=...` line per request that failed, took over 2 s (`slow`), or was dropped before it answered.

After a rebuild, `dotfiles-autopull` runs `agent-web-deploy-check`, which times every tab against `deploy-check.conf`; the hourly watch `agent-web-seat` does the same between deploys and trips on a web command whose audit outcome is not ok.

## Auth

The page can type into live sessions, so a network allowlist is not enough. A signed-out visit shows Sign in with Forgejo, plus a key form when `login.key` exists. The button runs the OAuth2 authorization-code flow against Forgejo, which shows its own login form if the browser has no Forgejo session.

On return agent-web checks the Forgejo login against `AGENT_WEB_ALLOWED_USERS` or the read-only `AGENT_WEB_VIEWERS`. A match gets a 90-day session in an HttpOnly `__Host-agent_web` cookie, stored in `~/.config/agent-web/sessions.json` (0600) so a restart signs nobody out, and returns to the page it came from (`?next=`, checked by `auth::next_path`). `POST /logout` ends the session. `/healthz*` and `/static/` need no session; `/widget.json` and the push routes also open with the widget key, and `/api/phone*` with the HA token from the LAN.

The sign-in key is the way in while Forgejo is down: it starts the same session for the first name in `AGENT_WEB_ALLOWED_USERS`, so keep that order. There is no lockout: a 32-character key cannot be guessed, and a lock any visitor could trip would shut the owner out during the outage the key exists for.

| Setting | Where | Default |
|---|---|---|
| Sign-in key | `~/.config/agent-web/login.key` (0600), also in the Bitwarden vault. Read on each request: rewrite to rotate, delete to turn the form off. Mint: `(umask 077; openssl rand -hex 24 > ~/.config/agent-web/login.key)`. Under 32 characters counts as none | none |
| OAuth client id and secret | `~/.config/agent-web/oauth.json` (0600), written from home-config's SOPS vault by its fleet-worker play on every host that can hold the fleet lease. Rotation: home-config `docs/credentials.md`, row "agent-web Forgejo OAuth client" (one redirect URI, `<front host>/oauth/callback`). Never write the file by hand | none; agent-web will not start |
| `AGENT_WEB_FORGEJO_URL` | env, Forgejo base URL | required |
| `AGENT_WEB_BASE_URL` | env, the URL agent-web is served at and the widget's address. The unit reads it from `~/.config/agent-web/env`, which agent-notify also reads to link here | required |
| `AGENT_WEB_SITES_URL` | env, the list of kblab sites (home-config `config/sites.yaml`, as generated). Read at start and every 10 minutes; the last good copy is `~/.config/agent-web/sites.json`. Unset: every host serves every tab | optional |
| `AGENT_WEB_ALLOWED_USERS` | env, comma separated Forgejo logins | `kblack0610` |
| `AGENT_WEB_VIEWERS` | env, logins that sign in read-only: any request but a GET, a HEAD, `POST /logout` or the key form gets a 403 (`main.rs` `reads_only`). They read everything, pane screens and transcripts included, except `/widget/setup`. Read on every request; a login on both lists is full | none |
| Widget key | `~/.config/agent-web/widget.token` (0600), read on each request. home-config's ansible writes the same key on every lease-capable host; rotation is its `docs/credentials.md` row "agent-web widget key". Never rewrite it on one host, or the widgets stop when the lease moves. It opens `/widget.json` and the push routes only, as `?t=` or a bearer; rotate it if a log leaks it | none |
| `AGENT_WEB_CHILD_MEM_MB` | env, the heap in MB each command run through `System` may take (soft `RLIMIT_DATA` in the child). A command over it fails with `Cannot allocate memory` instead of the kernel's OOM choosing victims. Under 256 is ignored | `4096` |
| `AGENT_WEB_HA_TOKEN` | env, the HA bearer for `/api/phone*`, from the LAN or cluster only. Read once at start from `~/.config/agent-web/env`, so restart after a change. Mint with `openssl rand -hex 24`, apart from the widget key. Under 32 characters counts as none | none |

One agent-web serves every kblab site, and one sign-in at the front host covers them all ([internals](docs/internals.md#several-hosts)); `POST /logout` on any host ends that browser's sessions everywhere. Adding a host: home-config `docs/public-sites.md`, "Add a kblab site".

## Home-screen widget

The phone's home-screen widget is the Tilecast app, which reads `/widget.json`; the HA Companion Template widget (`../docs/dashboards.md`, Phone widget) is the second option. No key is copied by hand: open `<base>` on the phone, sign in, tap Phone widget in the menu (`/widget/setup`), then Add to Tilecast; from a computer, scan its QR. The page offers one widget per view, listed in `src/setup.rs` `WIDGETS`. Lost a phone: rotate the widget key, then Add to Tilecast again on each phone you keep.

Each key hit rewrites `~/.local/state/agent-web/widget.json` and appends a line to `widget-hits.jsonl` beside it; a signed-in browser and a `figures=true` read are not recorded, so neither hides a dead widget. The watch `agent-web-widget-fresh` trips when the file is over 2 hours old, and `agent-web-widget-foreign` when a hit from a public address carries a user agent not starting `Tilecast/` (LAN hits never trip it, and a key holder can fake both).

Push: the app registers itself when a UnifiedPush distributor (ntfy) is on the phone. Endpoints live in the synced `~/.agent/agent-web/push-endpoints.json`, so the next lease holder pushes too; each send rewrites `~/.local/state/agent-web/push.json`. The app's 15-minute refresh covers a missed push.

## Tab opens

Each tab or inner tab a person opens appends one line (`at`, `tab`, `inner`) to `~/.local/state/agent-web/tab-hits.jsonl` on the host that served it (`src/tab_hits.rs`). An automated browser sends nothing. Lines before 2026-12-23 include scripted visits, so count from then, most opened first:

```sh
jq -r 'select(.at >= 1797984000) | [.tab, .inner] | map(select(. != "")) | join("/")' ~/.local/state/agent-web/tab-hits.jsonl | sort | uniq -c | sort -rn
```

Add `select(.at > now - 30*86400) |` before the `[` for the last 30 days. There is no logrotate rule: rotating would drop the counts the file exists for. A failed write logs `tab hit not recorded`.

## Troubleshooting

| Symptom | Fix |
| --- | --- |
| `agents.<domain>` answers 404, or "is not served on this host" | The host is plural, and agent-web runs only on the lease holder. Read it with `agent-web-shot --login` from any LAN machine |
| Every save fails with `cross-origin request refused: this page's origin is X, writes are accepted only from Y` (403) | The page was opened at a URL other than the one the server builds for its host (a LAN address, http, a frame, a proxy rewriting `Origin`). Open it at Y, or set `AGENT_WEB_BASE_URL` to the served URL and restart. The audit log has it as `write.refused` |
| A host answers 404 | It is not in the site list, or agent-web read an older list (`journalctl --user -u agent-web \| grep 'site list'`). Add it to `config/sites.yaml`; the next read (10 minutes, or a restart) picks it up |
| Sign-in fails at Forgejo with a redirect-URI error | Add `https://<front host>/oauth/callback` to the Forgejo OAuth app. With no list read yet, the base host signs in alone: fix the list read (`could not read the site list`) |
| `This browser did not keep this site's sign-in cookie` | Allow cookies for the host and serve it over https (`__Host-`) |
| `That sign-in link was used or has expired` | Open the host again: the front mints a new code |
| Sign-in lands on Home instead of the page you came from | The link had no `?next=`, `auth::next_path` refused it, or the next cookie expired before Forgejo returned |
| The sign-in page has no key form | `login.key` is missing or under 32 characters: mint it as in the Auth table |
| Wave dispatch stops on a changed task | Read the error, refresh the Board, clear the selection and select the remaining open tasks again |
| A tab says `agent-web did not answer /api/...` | `journalctl --user -u agent-web -n 200 \| grep 'agent-web: '`: `dropped before it answered` is a cut request, `failed` carries the error, `slow` the time; no line means it never arrived (home-config `apps/agents` ingress logs) |
| A tab sits on "Loading...", `slow` lines in the journal, `agent-web-seat` trips, or `autopull.log` says `agent-web deploy check failed` | A handler runs a CLI per request, or a new build reads or draws more: [internals](docs/internals.md#test). Raise a `deploy-check.conf` budget only for a measured, accepted cost |
| Old rows for a few seconds after a restart | Expected (a kept read). To start cold, delete `~/.cache/agent-web/kept/` and restart |
| Action bars say "Actions not read: ..." | `GET /api/action` failed: press Retry |
| Header says "offline since HH:MM" | `systemctl --user status agent-web`, then Retry |
| Header says "live updates off"; `OS file watch limit reached` | Another program holds the inotify watches. Count the `inotify` lines in `/proc/<pid>/fdinfo/<fd>` of each `anon_inode:inotify` fd and free them at the source; raising the limit does not help. agent-web retries by itself |
| Header says "live updates off"; `Too many open files` | The inotify instances are used up: `find /proc/*/fd -lname anon_inode:inotify 2>/dev/null \| cut -d/ -f3 \| sort \| uniq -c \| sort -rn \| head`, then stop the holder |
| agent-web restarted, or a reader died, and nobody knows why | `curl http://<holder>:8790/healthz/restarts`: `last_stop.reason` set is planned (autopull, lease move); null with `signal` or `oom-kill` is not; `oom_kill` above 0 is a child killed at `MemoryMax` ([internals](docs/internals.md#test)). Every host: `tail -n 6 ~/.agent/unit-exits/agent-web.service.jsonl` |
| Reads answer `not run: 8 commands were still running` | Commands hold their places: `ps --ppid $(systemctl --user show agent-web -p MainPID --value) -o etimes,args`; fix the oldest at its source |
| The Needs you card errors and `needs_*` on `/widget.json?figures=true` read null | Home did not build: `journalctl --user -u agent-web \| grep 'Home not built'` names the read that failed. Read it the same day; the journal rotates by size |
| `? need you` while the card error says `fleet state stopped reporting` | Check `generated_epoch` in `~/.local/state/fleet/state.json` and `systemctl --user status fleet-state` on the lease holder |
| The widget shows `Widget key refused` | The app holds an old key: Add to Tilecast again on `/widget/setup` |
| The widget shows `Server has no widget key` | The lease holder has no `widget.token`: apply home-config's ansible to it, `--tags fleet-worker`. The phones need nothing |
| `agent-web-widget-fresh` tripped | Tap the widget: a new `at` in `~/.local/state/agent-web/widget.json` means the app's timer stopped (battery optimization). Otherwise `journalctl --user -u agent-web \| grep 'widget refused'`: `key does not match` (Add to Tilecast again), `no key in the URL`, `no key set on the server` (the row above); no line means the app cannot reach the base URL |
| `agent-web-widget-foreign` tripped | `jq -c 'select(.ua \| test("^Tilecast/") \| not)' ~/.local/state/agent-web/widget-hits.jsonl` lists the hits. An address or app you do not know: rotate the key. To trust another app, widen the `test()` in `~/.agent/watches/agent-web-widget-foreign.yaml` |
| The widget waits for its 15-minute refresh | `jq . ~/.agent/agent-web/push-endpoints.json`: none means the app never registered (`adb logcat -s TilecastPush`). An old `push.json` means no poke came: `curl -X POST -H "Authorization: Bearer $(cat ~/.config/agent-web/widget.token)" localhost:8790/widget/push-send` answers 202. A `failed` count has the distributor's answer in `error` |
| A card says NO DATA | Its reader failed; the error is on the card |
| `/api/phone` answers 401 | `curl http://<host>:8790/healthz/phone` shows `last_401_secs` (a wrong bearer) and `last_ok_secs`. Restart after changing `AGENT_WEB_HA_TOKEN`; `grep 'AGENT_WEB_HA_TOKEN is too short'` in the journal means it was ignored |
| `/api/phone` answers 403 with the right token | `journalctl --user -u agent-web \| grep 'phone token refused'` names why (the tunnel: use the LAN address). `cross-origin request refused`: drop `Origin` |
| `/api/phone/done` answers 409 | The item changed: `GET /api/phone` again |

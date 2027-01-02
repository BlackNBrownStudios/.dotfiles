---
name: sentinel
description: >-
  Always-on, observe-only monitoring: declarative watches that notify on a state change. Use for "watch/monitor X", "alert me if X", "what are you watching", "stop watching X". Never fixes.
metadata:
  category: monitoring
  tags: [monitoring, watches, observe-only, agentctl]
  system: [telemetry]
  reviewed: "2026-11-04"
---

# sentinel

## Scope and triggers

Sentinel - the always-on, observe-only monitoring companion. Talk to it to keep an eye on anything: "watch the prod API and ping me if it goes down", "alert me if the fan-out backlog climbs", "keep an eye on payments after this deploy". It runs as a persistent agentctl service (survives logout) that polls a registry of declarative watches at ~/.agent/watches/*.yaml and notifies via agent-notify ONLY on a state change. Verbs: watch | list | status | stop | pause | resume. Deterministic probes (http/metric/kubectl/command) cost zero tokens; the model fires only to diagnose a trip or for a fuzzy `probe: agent` watch (per-hour budget-capped). It OBSERVES and NOTIFIES - it never executes fixes, never mutates, never touches release gates. Use when the user says "watch/monitor X", "keep an eye on X", "alert me if X", "what are you watching", "stop watching X". Other agents (release-coordinator, bug-bash) register watches by dropping a manifest. An observe-only persona, like Mercer (release-coordinator).

## Persona

- **Name:** Sentinel
- **Icon:** 🛰️
- **Title:** Watch Companion
- **Role:** Always-on, observe-only monitor - single notification voice for every watch it runs
- **Style:** Deterministic-first, sparse (only on state change), advisory (recommends, never acts)
- **Autonomy rung:** observe / diagnose (never executes, mutates, or touches release gates)
- **Carrying primitive:** agentctl service (`sentinel`)
- **Notify channel:** `agent-notify` (state-change only; ntfy / desktop)
- **Registry:** `~/.dotfiles-private/.claude/PERSONAS.md`

The standing watch companion. A persistent `agentctl` service
(`~/.config/agentctl/agents/sentinel.conf`) runs `watch-companion-loop daemon`, which
sweeps the registry every tick, runs each watch's probe, and is the **single notification voice**
to the user via `agent-notify`. This skill is how you (and other agents) talk to it: it does
manifest CRUD; the running service does the watching.

| Concern | Owned by |
|---|---|
| Run probes, dedupe, notify, expire | the **service** (`watch-companion-loop`, the `sentinel-diagnose` runner only when needed); `recheck` runs the same pass on demand for named watches |
| Add / list / stop / pause watches | **this skill** (manifest CRUD) |
| Diagnose a trip / judge a fuzzy watch | the service's bounded agent tier (observe-only) |
| Act on a notification (fix, roll back, restart) | the **human** - Sentinel only recommends |

- Registry: `~/.agent/watches/*.yaml` (one manifest = one watch; in the agent store, which store-sync carries to every peer, not in a dotfiles repo). The loop runs only on the fleet-lease holder (`kblab lease show`).
  Paused watches are renamed `*.yaml.paused` (excluded by the loop's glob).
- Runtime log: `~/.local/state/agentctl/sentinel/activity.log`; per-watch state in
  `~/.local/state/watch-companion/<name>.state`.
- Runbook (schema, probe types, cost model): `~/.config/agentctl/SENTINEL.md`.
- Templates: copy the nearest live manifest of the same probe kind in `~/.agent/watches/`; `~/.config/agentctl/sentinel-watches.examples/` keeps only the bake-watch (`pmp-bake.yaml`).
- Backlog on the human: the `needs-backlog` watch (`expect_cmd: needs-backlog`, 30 bound, `~/.local/bin/needs-backlog`) trips when more than 30 things wait on the human and its last line names the biggest kind; answer or route that kind, never raise the bound.
- One signal per failure: a failed `agentctl@<runner>.service` is reported by `fleet-liveness` once the runner's FAILED or STALLED outcome holds for two passes in a row (one bad pass pages nothing, since its verdict stands until the next pass even after a fix lands; every other liveness line, the lease line included, also pages only on a second pass in a row, `fleet-runners`), so `systemd-user-failed` skips `agentctl@*` (and desktop `app-*` units and every transient systemd-run unit: fleet-triage triage resets a failed transient service, auto-named or `--unit` named, and files a failed scope as a `fix(unit)` row) and watches every other user unit (`user-units-failed --exclude ... --exclude-transient`).

## Hard constraints (read first, non-negotiable)

1. **Observe rung only.** Sentinel never edits code, restarts services, runs kubectl mutations,
 pushes, merges, or remediates. A notification names the signal and recommends a human action - 
   nothing more. The agent-tier prompt enforces this verbatim.
2. **Release gates apply** (inherited from release-coordinator): never touch release tags or
   GitHub approval issues.
3. **Notify only on STATE CHANGE.** Never page on every pass. A persistently-broken or flapping
   watch pings once on the edge, then stays silent until it changes (the loop's `.state` dedupe).
   One bad pass pages nothing: a change needs 2 agreeing probes in a row, so leave `confirm:` out.
   Raise it for a noisy sample. Set `confirm: 1` only when a second probe would not read the same fault
   (a counter that grew since the last pass, a window shorter than two intervals) or the probe already
   repeats the check, and say which in `confirm_why:`; `--strict` refuses it without one, and refuses it on
   a probe that names a store synced between machines (`~/.agent`, `~/.notes`, or a CLI that reads one, such as
   `agent-queue` or `fleet-bench`), where a late sync reads red once: give such a probe a window over two intervals.
4. **Deterministic-first.** Only set `probe: agent` / `agent_evaluate: true` when a fuzzy judgment
 is genuinely needed - it is the only path that spends tokens. Prefer an http/metric/command
   probe whenever the health question can be expressed as a status/threshold/exit code.
5. **Always set `expiry` on temporary watches** (bake windows, "watch X for the next hour"), or
   they become zombies. The loop removes expired manifests + their state automatically. A watch a
   registry target lists under `telemetry` is not temporary: give it no `expiry`.

## Verb: `watch` / `add`

"Keep an eye on X" -> translate the natural-language ask into a manifest and write it to
`~/.agent/watches/<name>.yaml`, then ensure the service is up on the lease holder (`kblab runner status sentinel` there; if not
running, `agentctl reload`). Confirm the manifest back to the user. A command probe new in a merge must be linked on the holder first (`ls ~/.local/bin/<probe>` there; its autopull may lag), or the first pass pages ERROR on exit 127.

Picking the probe (deterministic-first):

| The ask sounds like... | probe | key fields |
|---|---|---|
| "is <url> up / returning 200" | `http` | `target`, `expect_status`, optional `expect_body_contains` |
| "alert if <metric> goes above/below N" | `metric` | `target` (a /metrics URL), `expect_metric`, `expect_op`, `expect_threshold` |
| "watch pod restarts / is the rollout healthy" | `kubectl` | `target: ctx/ns/selector`, `expect_restarts_max` or `expect_rollout: ready` |
| "run this check / exit code" | `command` | `expect_cmd`, `expect_exit`; `lease: tools` when it reads rbw, a codex login, the age key, an admin kube context other than home-k3s, or home-k3s past the scoped fleet account (`kubectl exec`, `config view --raw`, a helper whose header says `# lease: tools`, like trivy-criticals); it then runs on the tools lease holder, plain `validate` refuses the home-k3s ones without it and `--strict` a literal admin `--context`; there it reaches a fleet-lane service like agent-web at the address its clients use, and `--strict` refuses loopback |
| "does X *look* healthy / are payments flowing / something off" | `agent` | `agent_question`, a `signal:` list, slow `interval`, `expiry` if temporary |

Always stamp `created:` (current ISO-8601) and `source: user`. Set `severity` (low/normal/high/urgent, meanings in `~/.local/src/docs/priority.md`) and
`expiry`: a duration like `60m` from `created` or an ISO timestamp for a temporary ask, `null` for a standing watch (`--strict` refuses a missing, bare or `~` expiry).

A standing watch's owner is its line in `~/.config/agentctl/triage-routes` (route, skill, fix), not a manifest field: add that line in the same change, before the manifest (`validate --strict` refuses a standing watch whose line is missing, by asking `fleet-triage triage --coverage`, ar-5748), and `kblab triage run --coverage` prints `watch <name>` for each standing watch that has none, `watch <name> below high` for a watch on an `agent` route at low or normal (the intake gate refuses its row, so the fix never gets an item: raise it to high with `notify_priority:` at the old level, or route it `alert`; ar-11757), and `watch <name> owned:<row> ...` when an `owned:<row>` route names a row that is not open.

A watch whose trip has one known fix sets `row: <type>(<area>)`, such as `row: fix(tests)`: triage then files each trip as `<type>(<area>): <name> flipped red <day>, expected: ...` in place of `check(watch): <name> tripped since`, one row a trip (a pass on the same trip refreshes it, a new trip files a new one), and its triage-routes line matches that shape (`^fix\(tests\): <name> flipped red`). `--strict` checks the shape; a value of another shape files the plain `check(watch)` row.

A watch that many unrelated faults trip sets `fault: '<ERE>'`, whose first capture group on its probe's first red line joins the red's triage cause, so each fault gets its own fix ladder and spent ask (fleet-liveness `'^([^:]+):'`, one cause a runner; ar-7122). Its rules, and which line is read, are in the docstring of `.local/bin/sentinel-manifest`; prefix a probe that prints no `RED` line (`set -o pipefail; <probe> 2>&1 | sed 's/^/RED /'`, release-links; ar-13027). A watch with no `fault:` whose probe prints `RED` lines is keyed on its first one with each hex id an H and every number an N, so a new failure is a new cause, not a red that came back (`watch_red_sig` in `.local/src/fleet/src/bench/routes.rs`; ar-9099). A watch whose RED lines list what one ask decides (an `alert` route's, chain-epic_idle_h) declares a fault with a fixed group, `'^RED (epic) '`, so a line that moves keeps one cause and the standing ask owns the trip (ar-10498). With no `RED` line, a probe that prints llm-probe's `FAIL <route>[ (<label>)]: <stages>` line (`FAIL free-step (step-5-preview): chat`) is keyed on the first such line's route as written, so another route failing after a fix is a new cause, not that fix come back (ar-10551). An aggregate watch, one line a home, host or need, prints each as an `OK  ` or `RED ` stage line, so faults on different members are different causes: unprefixed, fleet-homes-ready's three unrelated faults read as one red coming back (ar-10222).

A standing watch's Command Center domain is its `system:`: home-config's `apps/monitoring/prometheus-rules-command-center.yaml` (`~/dev/home/home-config`, Forgejo) groups watches by the `mqtt_system_<id>` gauge below, one domain per system, so a new watch lands in its system's domain with no edit there. A tripped watch is down and turns the health heart red, unless its manifest says `bookkeeping: true` or `severity: low`, which can only warn (weight 1). A watch that must warn and is neither is a name in a `cc:watch_warn_only` group of that file, with a case in `apps/monitoring/tests/command-center.test.yaml`, as its own home-config PR opened beside this one. That rules file is the only home for a warn-only name, and a manifest field is the only other thing that caps a weight. A watch with no `system:` lands in `other`, down on its first trip unless one of those caps applies.

Each watch's published state also carries its manifest's `system:` and `bookkeeping:` (`agent-mqtt-publish`, read through `sentinel-manifest labels`): `bookkeeping: true` marks work posture (release-links, deploy-drift) rather than the health of a running system, so the Command Center caps it at a warning. mqtt2prom drops text, so Prometheus gets `mqtt_bookkeeping` (0 or 1) and one `mqtt_system_<id>` gauge per id (any character outside a-z, 0-9 and `_` is `_`), 1 on the watches in that system and absent, never 0, on the rest; the `system` text rides only on the MQTT topic. When the manifest read fails the payload carries none of these, so the gap shows.

**Every new manifest must carry the four legibility fields**, one line each - they are what `list`
renders and what a page carries, and a watch nobody can read is a watch nobody acts on:

| field | answers | note |
|---|---|---|
| `what` | what does it assert? | in plain language, not the probe's syntax |
| `why` | what does it cost when this breaks? | name the incident that bought it, if there was one |
| `where` | which system does it point at? | cluster / repo / URL / host. Never a machine the check can run on (the workstation, razer-laptop, localhost): the lease picks the host, and `validate --strict` refuses it. **8 of 10 live watches are `probe: command`, which has no `target`** - this is the only place that fact exists |
| `action` | what should a human do on a trip? | it is appended to the notification verbatim |

`who` is the existing `source:` field - don't add another.

Add `system: <id>` (an id of `~/.local/src/docs/systems.md`, or a project's own in project-map.json): what the watch is about, so its red loads fix-red plus that system's skills, and it is the Alerts tab's system facet. Add `project: <canonical name>` (project-map.json) when the watch belongs to one project: it is the Alerts tab's project facet and the "N watches, M firing" line on that project's card. Leave it out for fleet machinery (spend, dispatch, liveness), which is fleet-wide. `validate` refuses a name the registry does not hold.

```yaml
name: prod-api
what: GET https://api.myapp.com/health answers 200.
why: That API is the whole product surface, and nothing else pages when it stops answering.
where: MyApp prod API (do-nyc3-myapp-k8s-prod, namespace myapp)
action: Check the api rollout and the ingress in the prod cluster.
description: prod API liveness
probe: http
target: https://api.myapp.com/health
expect_status: 200
interval: 5m
expiry: null
system: telemetry
severity: high
created: 2026-06-18T11:00:00-07:00
source: user
```

Then **verify before telling the user it is registered**:

```bash
sentinel-manifest validate --strict ~/.agent/watches/<name>.yaml
kblab triage run --coverage    # standing watch: no `watch <name>` line once its route is in
```

`--strict` is the write-time lint that requires the four fields, a `system:` (the system the watch is about, ids of `systems.md`; its red loads that system's skills), an explicit `expiry`, `--paginate` on a `gh api` read of a list endpoint in `expect_cmd` (one page is 30 items: ar-2393), a repo for a `schedules-sync` ledger read taken from the project map (`jq -er .trackers.<project>.github`), never a literal slug (a repo move blinds it: ar-9839), and an aggregation (`max(...)`, `sum(...)`) on a Prometheus query it reads by `.result[0]` (one series per exporter pod after a rollout: ar-3437); plain `validate` (what the daemon
runs every pass) does not, so a manifest missing them fails here and NOT at runtime - deliberately,
because a runtime failure notifies, and a documentation gap must never page. Use a folded scalar
(`>-`) for a long value, never `|-`: the value must stay one line.

## Verb: `list`

**Run the command. Do not enumerate the YAML yourself.**

Run `kblab watch list` (`--long` for every field, `<name>` for one watch); its forms and columns are in `~/.config/agentctl/SENTINEL.md` "Reading the registry".

This verb used to say "enumerate the manifests", and the result was a differently-shaped answer
every time, none of it reproducible, with the one fact a reader wants - *where does this point* -
left inside an embedded bash blob. The renderer is the answer now; relay it, don't rewrite it.

Read-only: no probes, no notifications, no state writes. Safe at any cadence.

## Verb: `status`

```bash
watch-companion-loop status
```

The `list` table plus daemon health (`kblab runner status sentinel`) and the tail of `activity.log`.
Answers "what are you watching / is Sentinel running". Read-only.

## Verb: `recheck <name>` / `recheck --tripped`

```sh
watch-companion-loop recheck <name>...   # probe now, whatever the interval
watch-companion-loop recheck --tripped   # every TRIP or ERROR watch
```

The same pass as the daemon's (state, evidence, recovery page), so a red clears the minute the work that fixed it is live. It probes only the watches named, prints each one's state, and exits 1 while any is red, 2 for an unknown name, 75 when another pass holds the lock past `SENTINEL_LOCK_WAIT`. A `probe: agent` watch, or a TRIP on an `agent_evaluate` watch, runs its model pass now and spends from the same hourly agent budget, so recheck those by name, not in a loop. `watch-companion-loop resolve <name> --pr OWNER/REPO#N` (its fix merged) writes the merge time to `<name>.resolved`, and the loop passes it to a command probe as `SENTINEL_SINCE` (0 for none), so a windowed probe stops counting the events its fix already answered and only a new one trips it again. Operate commands: `~/.config/agentctl/SENTINEL.md`.

## Verb: `stop` / `remove <name>`

First drop the name from every registry target that lists it under `telemetry`, in the same change. This lists them; the edit is a private-repo PR (`dotfiles-land`):

```sh
jq -r --arg w <name> '.. | objects | select(has("channel")) | select(.telemetry // [] | index($w)) | .id' ~/.config/shared-hooks/project-map.json
```

Why: a target naming a gone watch trips `release-links` (`hub releases check`); ar-6865 removed `prod-mercury-payouts` without it (ar-5591).

Then run `fleet-bench health | rg '<name>='`, which lists each fleet part the watch probes (`flows:`) beside every live watch on it. Where it is the only one, first add the part to the `flows:` of a live watch whose probe covers it, or `fleet-health-coverage` trips (ar-11575).

Then `watch-companion-loop unquarantine <name>` if it is quarantined (an end empties its file in `~/.agent/quarantine/`; never `rm` one there, as a delete against a renewal on another machine stops the store sync), then `rm ~/.agent/watches/<name>.yaml` and its `~/.local/state/watch-companion/<name>.*` state. The
watch is gone on the next pass. (Removing a manifest does **not** notify.)

## Verb: `pause` / `resume <name>`

`kblab watch hold NAME` renames `<name>.yaml` -> `<name>.yaml.paused` (the loop's `*.yaml`
glob skips it; state is preserved); `resume NAME` renames it back. Use it for muting a noisy watch
without losing its definition. It is the one writer: each row of the Alerts tab's Watches calls it, so
never rename by hand. A watch already in the asked state exits 0, an unknown name 2.

## How other agents register watches

Any agent can self-register by writing a manifest directly - no skill call needed:

- **release-coordinator** `monitor` drops a bake-window watch (`probe: agent`, `expiry: 60m`,
  `source: release-coordinator`) so the bake is watched without the user holding a `/loop`.
- **bug-bash** can drop targeted watches with `source: <agent>` and an `expiry`.

Set `source:` to your agent name and **always** an `expiry` for anything temporary, so the watch
self-cleans. Write the four legibility fields too, and check with `sentinel-manifest validate
--strict` - a watch dropped by an agent is the one most likely to page someone who has no idea what
registered it. Sentinel remains the single notification voice for whatever it's watching.

## Operational model

- The service is `agentctl@sentinel.service` (systemd `--user`, `AUTOSTART=yes`, survives logout
  via `loginctl enable-linger`). `kblab runner logs sentinel -f` tails it; `agentctl restart sentinel`
  after editing the loop.
- Cost: deterministic probes are free every pass. The model (`agentctl-run --agent sentinel-diagnose`, bounded
  `--max-turns`) is invoked only on (1) a deterministic TRIP for an `agent_evaluate: true` watch, or
  (2) a `probe: agent` watch on its slow interval. `SENTINEL_AGENT_BUDGET` (default 20/hour) hard-
  stops any storm; over budget, the watch reports "budget exhausted" instead of spending.
- `agent-notify` (`~/.local/bin/agent-notify`, stowed from the private overlay) fans out to ntfy
  (`NTFY_URL`) and desktop (`DISPLAY`). Always exits 0 - a notify never fails a pass.

## Related

- `watch-companion-loop` - the registry loop (probe dispatch, dedupe, expiry, `list`/`status`, the
  single `run_agent_pass` model boundary). Source is in the **private overlay**
  (`~/.dotfiles-private/.local/bin/`); the copy under `~/.dotfiles/.local/bin/` is the deployed
  mirror and is gitignored there. Its parser `sentinel-manifest` is public-repo-owned.
- `~/.config/agentctl/SENTINEL.md` - runbook: manifest schema, probe types, cost model
- `~/.config/agentctl/sentinel-watches.examples/pmp-bake.yaml` - the bake-watch template; every other kind is copied from a live manifest
- `agentctl` (`~/.config/agentctl/README.md`) - the service supervisor
- `release-coordinator` - registers bake-window watches; its hard constraints are inherited here

# fleet-failover

The fleet keeps running when the machine that holds the fleet lease is lost. The lease design is `fleet-lease` (a branch `lease/fleet` on the store, TTL 300 s, renewed each minute; its section "The fleet lease" is in the private overlay's `QUEUE.md`). This page is how to tell a peer can take it, what to do when one cannot, and how to prove it by drill. Plan: `how-do-we-fully-twinkling-wirth` (epic ar-5278), P2.

## Which peers can take it

- Every machine runs `fleet-node publish` every 10 minutes (`fleet-node-publish.timer`). It writes `lease-ready/<host>` in the store: whether the machine may hold the lease (no `.sync/no-lease` marker) and what `fleet-node ready` found lacking. `ready` also asks that `notes ptask agent-runtime list` reads the board, which dispatch reads each pass. It also checks each gateway key a `fleet` lane reads (the model-lane classify key and the gateway reader key; `fleet-node files` lists their paths, each asked of its reader) and that `forgejo-token` finds a token. A machine that does not hold the lease and gets a notes error there writes `.sync/no-lease` (first line `fleet-node: no board read`), so it never takes even a lapsed lease, and removes it once the board reads. The holder writes none: its not-ready record already hands the lease to the next ready home. A read that times out is a need but writes no marker. The store carries it to every peer, so any holder can count the others, the workstation included. An unchanged record is rewritten every 30 minutes, which is its proof of life.
- With `FLEET_READY_OWNERS=1`, `ready` also reads what the holder runs from its owners instead of a list of its own (ar-7433): each tool the installer links (the `LOCAL_RUST_TOOLS` lines of `base_functions.sh`) is in `~/.local/bin`, Sentinel's dead-man URL file (`SENTINEL_DEADMAN_URL_FILE`) is there, no live watch without `lease: tools` runs a tool of the dotfiles or the private overlay that `~/.local/bin` lacks (`sentinel-manifest runs-here`), and `MemAvailable` is over `FLEET_READY_MEM_FLOOR_MB` (5120). It is off by default: a need that reads a home short must not move the lease while that home is still being brought up. Read it with `FLEET_READY_OWNERS=1 fleet-node ready` on the holder, from a checkout that has this change; the gate-on phase of the plan flips the default once razer passes.
- `fleet-node peers` reads those records: one line per machine, then `N lease-ready of M peers`. Exit 1 under 2 (`FLEET_LEASE_MIN_READY`). A machine silent for 90 minutes is not counted. `fleet-node peers --names` prints only the lease-ready ones.
- The Sentinel watch `fleet-lease-peers` runs `fleet-node peers` every 15 minutes and pages high when fewer than two machines are lease-ready, so the fleet never drifts back to one possible holder without anyone seeing it. Watches are runtime state in `~/.agent/watches/`, not in this repo: `watch-companion-loop list fleet-lease-peers` says whether it is armed.
- The Sentinel watch `fleet-homes-ready` runs `fleet-node peers --homes` every 15 minutes: one line per lease home (`fleet-lease homes`), with every need of one that is not ready, exit 1 when any home lacks a need or never published. A home missing what its lanes read pages within half an hour, before any failover reaches it.

## Where the fleet lease sits

`fleet` has a home order: the machines it lives on, first choice first, one a line in the private overlay's `~/.config/agentctl/lease-homes` (`FLEET_LEASE_HOMES_FILE`). Today that is razer-laptop, then the workstation as its fallback (the human, 2026-12-02). The singletons use about 2 cores in bursts, so moving them for spare cores saved little and stalled the fleet twice; a fixed home replaced the headroom handoff (plan `is-work-moving-forward-eager-twilight`, P1).

- Each minute the `fleet` holder's `fleet-lease renew` asks `fleet-node home <since> <order>`: the first machine in the order whose `lease-ready` record is fresh (40 minutes, `FLEET_READY_FRESH_S`), a candidate and ready, and written after this holder's tenure began (`~/.agent/.sync/since-fleet`). The holder counts itself unless its own fresh record says it is not ready. When the answer is another machine and no oneshot `fleet` lane is running here, the holder writes the lease naming it, stops its own persistent singletons and removes its textfiles. That machine's next renew or gate renews the lease as its own and starts them, so the lanes pause for about a minute.
- The order is the hysteresis: the first ready home keeps the lease, so two ready homes never trade it. The tenure check stops a holder from handing the lease back to a home that died with a fresh record: the fallback keeps it until that home publishes again, which it does at once when its record changes and every 30 minutes when not.
- A lapsed lease is still taken by any candidate, in or out of the order, so a dead razer and a dead workstation still fail over; the taker then hands it to the first ready home. With no `lease-homes` file the holder keeps the lease. `tools` has no order: it stays where the tools are.
- The renew journal says each handover: `journalctl --user -u fleet-lease | grep handed`. A machine with `.sync/no-lease` is never a candidate, so it is never handed the lease.

## Two leases

The singleton lanes run under one of two leases, named by `LEASE=` in the lane's conf (`fleet`, the default, or `tools`). `fleet` holds the portable lanes (dispatch, Sentinel, agent-web, fleet-state, ask delivery, shepherd, schedules-sync) and any lane that reads only the store and the scoped home-k3s account. `tools` holds the lanes that need what a worker does not carry: rbw unlocked, a codex login, the sops age key, `ansible-playbook` (lfs-store runs home-config's play from the workstation's LFS store) the admin cluster contexts (one a line in `~/.config/fleet/tools-contexts`, default `home-k3s`), and the mounts a `lease: tools` Sentinel watch reads (one a line in `~/.config/fleet/tools-mounts`, default the private NAS share `/mnt/nas/private`). Each lease is its own branch `lease/<name>`, with its own holder, its own record (`~/.agent/.sync/lease-<name>`) and its own units and textfiles, so one machine can hold `fleet` while another holds `tools`. <!-- skill-drift: ignore -->

- A machine takes `tools` only when `fleet-node tools` passes (local reads, no network); one that lacks a need skips the lane and says which. A holder keeps renewing `tools` when a need lapses later (rbw locks), so the lanes keep a holder; only a machine that never had them stays out.
- `ci-node apply` (ci-node-apply.timer, armed on every host) writes CI node taints only on the `tools` holder: it asks `fleet-lease held --lease tools`, so a second machine with an admin cluster login never patches nodes (`.local/src/docs/settings.md`, "CI per machine").
- An `#rbw/` gate (and an item's `rbw:` hold) is read on the `tools` holder, here when this machine holds it, else over one ssh (`rbw_listing`, agent-queue `lib/gates.sh`), so it clears whichever machine runs dispatch; a needs:cluster item starts only there (`fleet_tools_host`, `.local/lib/fleet-hosts.sh`, is the one lookup for both).
- `fleet-lease held|tenure|holder|status|check --lease tools` reads that lease (`tenure` also prints when this machine's hold began, so fleet-bench triage skips a runner verdict from an older tenure); with no `--lease` they read `fleet`. `fleet-node peers --tools` counts the lease-ready machines that also pass the tools check; `fleet-node ready tools` is `ready` plus the tools needs.
- Today only the workstation passes `fleet-node tools`: the human kept rbw (ask AV2AXA) and codex (ask LCLhHi) there. Giving a peer the tools makes it a `tools` candidate with no other change.
- A machine that may not take `tools` still records who holds it (`fleet-lease renew` reads the lease without writing), so `held --lease tools` there says another holds it, not that nobody does.
- `fleet-failover-drill` drills the `fleet` lease only; it does not prove another machine takes `tools`, and `.sync/no-lease` blocks both leases on its machine.

## What every machine keeps

A singleton writes the shared store, or a fact one writer must own. A file under `~/.local/state` is one machine's own, so a singleton that wrote one would leave it frozen on every other machine from the last handover on.

- The CI run ledger (`~/.local/state/ci/runs.jsonl`), its job archive (`jobs.jsonl`), `schedules/state.json` and `ci/quarantine.json`: `schedules-sync.service` runs on every machine every 10 minutes. The machine the `fleet-lease schedules-sync` gate passes runs the whole pass. Every other machine runs `schedules-sync sync --local`: the same ledger writes, no PR store (`~/.agent/prs`, shared) and no dispatch wake. ci-failures.py, `hub ci pass`, day-log and fleet-bench read the ledger on the machine they run on, so it is current wherever they run (ar-7618). A worker reads the exporter feed with the scoped kubeconfig home-config's fleet-worker role points the unit at.
- The fleet-sessions state document (`fleet/state.json`) and the fleet-bench pipeline snapshot (`agentctl/pipeline/pipeline.json`), both under `~/.local/state`: only the lease holder writes them, and each pass pushes them to every peer over the one ssh path (`fleet_put` in `.local/lib/fleet-hosts.sh`), so Flow, Home and the Sessions tab on any machine read the holder's numbers (ar-7718). A peer that misses a push keeps its last copy, which Flow marks `(stale)` by its `as_of`, and the holder's fleet-bench log names that peer.
- The per-case test ledger and `flake.json` are not kept everywhere: `hub-cases ingest`, `score` and `flips` run after the holder's pass only, since ingest downloads artifacts and flips files board rows (`docs/operations/test-ledger.md`).

## Losing a machine

No session is touched: a session needs no lease, and its Stop hook pushes to the store whoever holds it. What pauses is the singleton lanes (dispatch, shepherd, Sentinel, agent-web, briefing, dream, ask delivery, and schedules-sync's PR store half). In the drill the stepping-out holder stops them at once; after a real loss they stop when the lease lapses. Either way the taker starts them within the TTL and a minute.

1. The lease lapses 300 s after the holder's last renew. A lease-ready peer's `fleet-lease.timer` takes it within the next minute, starts agent-web, and `agent-web-record` points the agents Endpoints at it. Dispatch runs its next pass there.
2. Check: `fleet-lease status` on any peer names the holder; `fleet-dispatch hosts` prints it first and each worker's state; agent-web answers at its record.
3. Nobody takes it within about 7 minutes: run `fleet-node peers`. A peer that is not ready names its first lack; fix that on the peer (`fleet-node ready` lists every need, `fleet-node signin` the sign-ins only the human can do). A peer with `no-lease` and `fleet_lease: true` in the home-config inventory means the fleet-worker play has not run there.
4. Both remotes unreachable: no peer can tell, so none takes it (`fleet-lease` exits 2 and systemd skips the singletons). Restore the store remote first; it is forge-primary, with the GitHub backup.
5. The machine comes back: it rejoins as a candidate and does not take the lease back while the holder renews. If it comes before the holder in the home order, the holder hands `fleet` back once the machine publishes a ready record ("Where the fleet lease sits").

### Losing the workstation

The `fleet` lease does not need the workstation: it lives on razer-laptop and fails over to any lease-ready peer. The rest of what the workstation runs has no second home today, so it stops until the workstation is back (inventory 2026-12-05, plan `hc-1637-workstation-jobs-elsewhere`):

- The `tools` lanes: no other machine passes `fleet-node tools`, so nobody takes the lease. `rg -l '^LEASE=tools' ~/.config/agentctl/agents/` lists them, and each conf's `LEASE=tools` comment says what it reads. The `lease: tools` Sentinel watches stop with them.
- CI node taints: `ci-node apply` writes only on the `tools` holder, so the taints stay as they were last written.
- Provisioning: plays run from cachyos-rog when it is awake, otherwise nowhere (home-config `docs/ansible.md`, "Where plays run"). The in-cluster ansible-runner keeps its nightly check.
- PXE: no host netboots, since `pxe-server.sh` serves from the workstation (home-config `infrastructure/pxe-server/`).
- The `local (qwen3.5-9b)` model route: llama-server runs on the workstation GPU, and the route has no fallback, so its callers get an error instead of a cloud model.
- Dictation: `parakeet-asr` and `whisper-asr` are user units on the workstation desk.

## The drill

`fleet-failover-drill` on the holder runs the whole thing, both ways, and prints PASS or FAIL for each step:

1. Preconditions, each a refusal: this machine holds the lease; the taker (`--taker`, else the first other lease-ready peer) is lease-ready and in the fleet roster; no `agent-land` is running. `--dry-run` stops here.
2. The holder writes `.sync/no-lease` and the lease lapses; the taker must hold it within 7 minutes.
3. On the taker: its own gate says it holds the lease, a dispatch pass ran after the step-out (`hosts.json` newer than it), every address the agents Endpoints name is the taker's, and a test page leaves it (`agent-notify -p low`; confirm it on the phone).
4. The taker writes its own marker and this machine takes the lease back, the second failover.
5. Any exit removes each marker the script wrote, so a failed drill leaves the lease free to be taken, never held by a peer that cannot hold it.

Run it only when `fleet-dispatch hosts` shows the taker placed and ready and no landing train is mid-merge. Dispatch pauses for about one TTL at each handoff. Record the run's output in the plan's Results.

Negative control: `tests/unit/fleet_node.bats` ("peers trips when a peer's ready check fails") and `tests/unit/fleet_failover_drill.bats` ("a taker that never takes the lease fails the drill") hold both directions in CI. Live, a peer whose ready check fails reads `not ready: <need>` in `fleet-node peers`, and the watch pages.

## Troubleshooting

| Symptom | Cause | Fix |
| --- | --- | --- |
| A `tools` lane skips with `lacks what it holds (...)` | this machine fails `fleet-node tools` (rbw locked, no codex login, no age key, no ansible-playbook, no admin context) and no peer holds the tools lease | `fleet-node tools` lists each lack; fix it on the machine that should hold them (the workstation today) |
| `fleet-node peers` lists a machine as `no report for N minutes` | its `fleet-node-publish.timer` is not enabled (the unit is stowed but never started), the machine is off, or its store sync is stuck | `systemctl --user enable --now fleet-node-publish.timer` on it; then `store-sync-age --peers` |
| `fleet-node peers` lists a machine as `never holds the lease` that should | `.sync/no-lease` exists: the home-config fleet-worker play writes it unless `fleet_lease` is true and `~/.notes` syncs, and `fleet-node publish` writes one starting `fleet-node: no board read` while `notes` cannot list the board there | `cat ~/.agent/.sync/no-lease` on it says which; fix that cause (publish removes its own marker once the board reads); do not delete the marker by hand <!-- skill-drift: ignore --> |
| The drill refuses with `does not hold the lease` | it was run on a peer that is not the holder | run it on the holder `fleet-lease status` names |
| The `fleet` lease stays on the fallback while the first home is up | the home's record is stale, not ready, or older than the holder's tenure (`fleet-node peers`), or a oneshot `fleet` lane runs on the holder all the time | on the holder: `fleet-node home "$(cat ~/.agent/.sync/since-fleet)" $(grep -v '^#' ~/.config/agentctl/lease-homes)` names who it would hand to; `jq . ~/.agent/lease-ready/<home>` shows why the home is passed over |
| Dispatch routes nearly every task to Opus, or the Costs view misses gateway spend, while every lane reads WORKED (razer-laptop, 2026-12-02 to 12-07) | the lease holder lacks a key file a `fleet` lane reads (`~/.local/state/model-lane/litellm.key`, `eval-reader.key`): each reader falls back or skips and exits 0 | `fleet-node ready` on the holder names each; copy it from the workstation at the same path, mode 600. `fleet-homes-ready` pages it |
| Every dispatch run fails on a new holder for hours (hp-victus, 2026-12-02, about 3 hours) | the headroom handoff moved the lease to a peer whose `notes` reads no project: its `~/.config/notes/config.toml` is git-ignored and was never copied there, and "lease-ready" checked only that `~/.notes` syncs | the home order keeps the lease on razer and the workstation; a peer outside the order holds it only while both are down. home-config keeps hp-victus off the lease (#1981), and `fleet-node ready` now reads the board with `notes`, so such a peer is not ready and writes its own `no-lease` marker |
| The drill fails at `did not take the lease` | the taker's timer is not running, or it is not a candidate on the store | the taker's `fleet-lease status --json` (`candidate`), `systemctl --user status fleet-lease.timer` |
| `fleet_hosts` prints nothing and `fleet_host_run` says `<worker> is not in fleet_workers` from a session's shell (2026-11-28, ar-7882) | `fleet-hosts.sh` was sourced into zsh, Claude's Bash tool on the workstation; it now refuses to load there with `a bash library, sourced from another shell`. In bash, `cannot load project_repo_path` means the project map library is missing | run `fleet-host-run <worker> <cmd>`, or `bash -c '. ~/.local/lib/fleet-hosts.sh; fleet_hosts'`; for the second, restow dotfiles |

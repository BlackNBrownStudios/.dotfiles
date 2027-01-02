# The fleet lease

How the fleet picks the one machine that runs each singleton lane: `fleet-lease` (`.local/src/fleet/src/lease/`, linked from `.local/bin/fleet-lease`), tested by `tests/unit/fleet_lease.bats`. Which peers could hold it, losing the holder and the drill are in [fleet-failover.md](../../../../docs/operations/fleet-failover.md).

## Two leases

- `fleet` holds the portable lanes. It is pinned (`FLEET_LEASE_PINNED`, default `fleet`): it stays on its holder, lapsed or not, until the human runs `fleet-lease pin <host>`. A pin by an agent session, or by a caller the process tree does not show, is refused. No code moves it. The private overlay's `agentctl/lease-homes` lists the hosts the human pins to; nothing reads it to move the lease.
- `tools` holds the lanes that need what only some machines have. `fleet-node tools` lists what a machine lacks: rbw installed and unlocked, a codex login, ansible-playbook, the sops age key, each kubeconfig context in the overlay's `fleet/tools-contexts`, and each mount in `fleet/tools-mounts`. It has no pin: a free or lapsed `tools` lease goes to any machine `fleet-node tools` passes.
- A lane picks its lease with `LEASE=fleet|tools` in its conf; no conf, no `SCOPE` or no `LEASE` is a singleton on `fleet`. The `tools` lanes are comms, fleet-budget, knowledge-engine, lfs-store, nightly-sync, product-metrics and release-state. lfs-store also needs the workstation's LFS store, which `fleet-node tools` does not check, so it works only while `tools` sits on the workstation.
- comms keeps its dedup ledger per machine (`~/.local/state/notes-comms`), so its first run after `tools` moves may surface messages it already surfaced.
- Each lease has its own branch, holder, record and units, so one machine may hold `fleet` and another `tools`. Below, "the lease" means either; `fleet-lease held|status|check --lease <name>` reads one, and no flag means `fleet`.

## Scope and the gate

- Scope is content: each `agents/*.conf` says `SCOPE=singleton` (one machine runs it) or `SCOPE=every-node` (each machine runs its own, as the reapers and every `KIND=call` lane do). A lane with no conf (agent-ask-deliver, agent-ask-due, agent-mqtt-publish, agent-web, fleet-shepherd-close, fleet-state, hub-needs-page, journal-daily-summarize, journal-index-rebuild, journal-monthly-archive, schedules-sync) is named by the unit gating on it and is a singleton.
- `agentctl@.service` and each of those units carry `ExecCondition=%h/.local/bin/fleet-lease <lane>`. schedules-sync gates in its ExecStart instead: the machine the gate passes runs the whole pass, any other runs `schedules-sync sync --local`.
- The gate exits 0 run, 1 another machine holds the lease, 2 it cannot tell (no remote answered, or the store is no peer clone). systemd skips the start on 1 and 2, which reads `Result=exec-condition`; `agentctl report` records it as a skip, which counts neither as a fault nor as a run.
- `fleet-dispatch run`, `kick`, `reap`, `start`, `fill`, `promote`, `pull-after`, `route`, `adopt-prs` and `record` check the same lease (`kblab dispatch run` is the same `run`). `run` and `kick` pass the gate, so they may take a free lease. The rest only read `fleet-lease held`, so a hand start never moves the lease. Off the holder `record` still writes its own machine's pane record and `restore` still reopens its own machine's sessions; neither reaches the workers.

## The record

- Each lease is the branch `lease/<name>` on the store's remotes: one file `lease` with `holder=` and `expires=`. A take or a pin is a commit on the fetched tip pushed without force, so of two machines that take a free lease at once exactly one push lands.
- Only the named holder takes a pinned lease on its own (renewing it, or taking up its own lapsed lease). Any machine takes one the store does not have yet.
- origin decides while it answers. backup decides only while origin is unreachable, and origin's holder writes over backup. A machine saves what origin took before it writes backup, and a backup read older than its own record never replaces it, since backup is written best effort and may lag.

## Renewal

- TTL 300 s. `fleet-lease.timer` runs `fleet-lease renew` (`kblab lease renew` by hand) every minute on every machine.
- The holder writes a new expiry once half the TTL is gone and reads origin, so a pin made elsewhere stops it within a minute. A holder keeps renewing after a tool lapses (a locked rbw); only a machine that does not hold the lease and lacks what it needs stays off it.
- Renew starts the persistent singletons (agent-web, inbox-triage, sentinel) on the holder and stops them on a machine that lost it. It also removes the singleton lanes' textfiles from a machine another holds the lease from, so no frozen gauge is left behind.
- A holder more than 60 s from expiry passes the gate with no network call.
- agent-web follows the lease: once up, `agent-web-record` points the Endpoints `agents/agents` at this machine's address.
- When the holder of a pinned lease stops renewing, every other machine's renew pages urgent once the lease is `LAPSE_PAGE_S` past its expiry, and clears the page when a holder renews. No machine takes the lease: the singletons stay down until the holder is back or the human pins another.

## Reading it

- `kblab lease show [--json]` names the holder on each remote; `fleet-dispatch hosts` prints it first. `kblab lease log` lists each change of holder and each pin in the last `FLEET_LEASE_LOG_DAYS` (14).
- `fleet-lease held` reads only the last lease this machine saw (`~/.agent/.sync/lease-<name>`, no network): exit 0 it holds the lease, 1 another machine does, 2 no live holder is known. A machine that may not take a lease still records its holder on each renew.
- `kblab runners liveness` uses `held`: off the holder it does not hold a singleton lane to its schedule, and with no holder known for a lease a lane names it reports one fault, `<lease>: no machine is known to hold the <lease> lease`.
- `fleet-lease check` is the probe of the `fleet-lease-live` Sentinel watch, which runs on the holder, since Sentinel does. It reads the first remote that answers and trips when that remote names another holder or none, this machine's record disagrees with it, the lease lapsed, or the expiry is under `MARGIN_S` away (the renewer stopped). With no remote answering it prints `unreadable:` and the watch reads UNKNOWN.
- Only `fleet` has a watch. `fleet-lease check --lease tools` works, but no watch runs it, so a `tools` holder whose renewer stopped shows only as each `tools` lane's liveness fault.

## A peer that never holds it

A peer that must never hold the lease (a sleeping or non-Arch worker) carries `~/.agent/.sync/no-lease`, which home-config writes from its `fleet_lease` var. Its gate skips every singleton, its renew stops the holder's units and records who holds the lease (so `fleet-lease holder` names it there), `kblab lease show` shows `candidate: false`, and `fleet-lease pin` refuses it. <!-- skill-drift: ignore: the marker exists only while a peer is set to never hold the lease (home-config fleet_lease, or a failover drill) -->

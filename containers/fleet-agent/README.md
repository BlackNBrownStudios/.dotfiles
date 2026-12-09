# fleet-agent

The whole agent runtime in one image, so a fleet worker runs on any Linux box with docker. The image is `fleet-node install` (the same definition a native host runs) under systemd, behind sshd. systemd is PID 1 and the user lingers, so the user units a native host runs (the fleet lease, the singleton lanes, store-sync) run here too, and a container can be a lease peer. CI publishes `ghcr.io/<repo owner>/fleet-agent:<sha>` and `:latest` (the owner's namespace is the only one its token can push to) on every main merge that touches it, and once a day with the rest of main, on its `schedule` trigger (`.github/workflows/fleet-agent.yml`). One tag pins the whole runtime. The package is public, so a box pulls it with no login; a package a push creates in a new namespace starts private, and its owner makes it public once in the package's settings.

## Run a worker

```bash
fleet-agent up          # pull and start; docker restarts it after a reboot. A changed image or setting replaces it, ending its tmux sessions
fleet-agent status      # container, image, and what is left to sign in
fleet-agent shell       # sign in here: gh auth login, then clone the private overlay
fleet-agent down        # remove the container; volumes and logins stay
```

Each Claude account signs in with its setup token, pushed from a machine with rbw unlocked: `claude-acct token push ssh://kblack0610@<box>:2223` (the home-config play runs it once the container's key is in the inventory). No `/login` runs in the container.

Then add the box to `fleet_workers` in home-config's inventory with `fleet_agent: true`, `fleet_ssh_user: kblack0610` and `fleet_ssh_port: 2223`, so dispatch dials the container and Ansible still manages the box on its own sshd (home-config `docs/runbooks/fleet-worker.md`, "Run a worker anywhere": the play installs docker and a `fleet-agent` unit at the pinned image). The entrypoint writes `~/.agent/.sync/no-lease` in a container that never joined the store, so a hand `store-sync join` makes a worker, never a lease holder. The play removes the marker only for a box with `fleet_lease: true`, once `fleet-node ready` passes inside, the notes vault synced in the last hour and it is a peer store; that box also gets the scoped kubeconfig the singleton lanes read. `fleet-node ready` asks for agent-web, which a container does not run yet, and for a `notes` that lists the agent-runtime board (its `~/.config/notes/config.toml`), so for now the marker stays. `fleet-dispatch hosts` reads it ready once `wt` is on PATH and `~/.agent` is a peer store (`store-sync join`) and `~/.notes` is a clone (`notes-sync-bootstrap.sh`), and lists `claude` in its kit once `fleet-node ready claude` passes inside.

## Build and test it

```bash
docker build -f containers/fleet-agent/Containerfile -t fleet-agent:dev .   # from the repo root, about 5 min
tests/fleet-agent-smoke.sh fleet-agent:dev                                 # what CI runs; throwaway volumes only
```

`~/.dotfiles` inside is a snapshot of one commit's files with no git history (`~/.fleet-agent-rev` names the commit and the build time), so the installer skips submodules and git hooks there, and nothing pulls it. `fleet-node ready` reads such a snapshot as behind once the image is older than 10 days (`FLEET_IMAGE_MAX_AGE_S`): the image pin's weekly Renovate bump, plus the build's day and two for the merge and the play.

## What lives where

| Path | Owner | Survives a new image |
| --- | --- | --- |
| `/home/kblack0610` | volume `fleet-agent-home` | yes: account tokens (`~/.config/claude-acct/tokens`), `~/.claude*`, `~/.claude.json`, gh, repo clones, `~/.agent` |
| `~/.dotfiles`, `~/.local/{bin,lib,share/claude}`, `~/.cargo/bin`, `~/.rustup` | the image (`/opt/fleet/home`) | replaced by the entrypoint when the image changes |
| `/etc/ssh/keys` | volume `fleet-agent-hostkeys` | yes, so known_hosts keeps matching |
| `/run`, `/run/lock` | tmpfs, as systemd expects | no |
| `~/.ssh` | the home volume, writable (known_hosts, a deploy key) | yes |
| `/etc/ssh/authorized_keys/kblack0610` | the host's `~/.ssh/authorized_keys` (`FLEET_AGENT_KEYS`), mounted read-only and copied root-owned at each start | it is the host's; no private key enters the container |

HOME is one volume because Claude rewrites `~/.claude.json` by rename, so a mount of that one file would break. The entrypoint syncs the image seed into HOME only when the image changed: the dotfiles tree mirrors exactly, the tools refresh, everything else only fills gaps, so a login is never overwritten.

## Troubleshooting

| Symptom | Cause | Fix |
| --- | --- | --- |
| `fleet-dispatch hosts --live` lists no claude in the worker's kit | an account has no token in the container | `fleet-agent status` names it; re-run the home-config play, or `claude-acct token push ssh://kblack0610@<box>:2223` from a machine with rbw |
| `fleet-dispatch hosts --live` reads the worker not ready | no peer store (`~/.agent/.sync/peer`) | `fleet-agent shell`, then `store-sync join` |
| `fleet-dispatch hosts --live` says the worker has no `~/.notes` clone | the vault was never cloned there | run `.local/src/git/notes-sync-bootstrap.sh` in the container |
| Every account signed out after a `docker volume rm` | the logins were in that volume | sign in again; `fleet-agent down` never removes volumes |
| `nproc` inside reads the whole box | started without `fleet-agent` | `fleet-agent down && fleet-agent up`; it sets a cpuset |
| `fleet-agent up` says it could not pull and there is no local copy | this box cannot reach ghcr.io, or the package was made private | check `curl -sI https://ghcr.io/v2/` from the box; a private package needs `docker login ghcr.io` with a token that can read packages |
| ssh is refused after the host's authorized_keys changed | the entrypoint copies it at start | `docker restart fleet-agent` |
| `docker logs fleet-agent` shows `the sync failed` | a stow conflict or rsync error in the home volume; the box still booted | ssh in, clear the conflicting file, `docker restart fleet-agent`; the sync reruns until it completes |
| The container exits at once, or `docker logs` shows systemd failing to mount cgroups | started without `fleet-agent`, so with no `--cgroupns host`, cgroup mount or tmpfs `/run` | `fleet-agent down && fleet-agent up`; on a cgroup v1 host systemd in docker needs other flags, so use a cgroup v2 host |
| `fleet-agent status` says the user units are not running | the user manager (`user@1000.service`) did not start: no linger file, or a unit it waits on hangs | `docker exec fleet-agent systemctl status user@1000.service`, then `fleet-agent shell` and `systemctl --user --failed` |
| `systemctl --user` in the container says it cannot connect to the bus | the shell has no `XDG_RUNTIME_DIR` (a bare `docker exec` sets none) | use `fleet-agent shell` or ssh, which set it; with `docker exec`, pass `-e XDG_RUNTIME_DIR=/run/user/1000` |
| A worker container took the fleet lease | its `no-lease` marker is gone (deleted by hand, or removed by the play for a `fleet_lease: true` entry), and its `fleet-lease.timer` runs | `touch ~/.agent/.sync/no-lease` in it, then `fleet-lease renew` there: it stops the singletons and the lease lapses to another peer (`fleet-lease status`). Re-run the home-config play so the marker is its record |

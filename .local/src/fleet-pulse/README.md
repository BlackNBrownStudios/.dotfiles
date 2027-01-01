# fleet-pulse

One shared "my whole setup is healthy" glyph across every machine's status bar:
Linux (Waybar), Mac (SketchyBar), Windows (GlazeWM/Zebar).

## How it works

Each machine PUSHES a liveness heartbeat every 60s to gatus (a token-authed
external-endpoint per host, all in the `fleet` group). Each machine's status bar
then POLLS the gatus statuses API and renders ONE glyph, judging freshness itself:

- green  = every ROSTER host reported success AND within FLEET_STALE_AFTER seconds (default 180, `STALE_AFTER_DEFAULT` in the fleet crate's `src/figure/pulse.rs`)
- amber  = >=1 host never-reported/stale/failing (API still reachable)
- red    = statuses API unreachable

Staleness is computed bar-side (not by gatus), so a pusher that dies leaves a
stale last-result and correctly shows amber. No machine depends on another being
awake - an off machine just goes amber on the others.

### The roster is load-bearing

The roster is the list of machines that SHOULD be reporting. It has one home, the
`fleet_pulse` group in home-config `ansible/inventory.yml`: `scripts/hosts/render-fleet-pulse.py`
renders it, with the bar's display tokens, to `apps/fleet-exporter/roster.json`, which
fleet-exporter serves at `$GATUS_BASE/roster`. The bars fetch it through
`hub-figure fleet_pulse` (the fleet crate's `src/figure/pulse.rs`; at most every `FLEET_ROSTER_TTL_MIN`, default 10
minutes, keeping the last good copy in `~/.cache/fleet-pulse/roster.json`). Adding or
retiring a machine is that one inventory edit plus a render. The bars count against the
roster rather than against the API's own rows, and that distinction is the whole ballgame:

**Gatus only materializes an external-endpoint when it receives that host's FIRST
push.** A machine that is configured server-side but has never enrolled is not
"stale" and not "failing" - it is absent from `/api/v1/endpoints/statuses`
entirely. Deriving the roster from the API therefore drew the denominator from the
same set as the numerator: every host present was a host that had pushed, so
`healthy == total` held trivially and the glyph went GREEN while four of five
machines had never been heard from once. The bug hid itself.

So: absent from the API + present in the roster = `NEVER REPORTED` = amber.

If no roster was ever fetched the bars fall back to the API-derived list and say so in
the tooltip - it cannot see an unenrolled host, so treat it as a degraded mode, not a
default.

```
[Linux]      --push--\
[Mac]        --push---\
[Windows]    --push----> gatus external-endpoints (fleet group)
[work-laptop]--push---/            |
[vdi]        --push--/             v
       each machine's bar --poll /api/v1/endpoints/statuses--> one glyph
                                   ^
                 counted against $GATUS_BASE/roster, not against this list
```

## Components

| Piece | Path | Repo |
|-------|------|------|
| Roster, endpoints and display tokens | `ansible/inventory.yml` group `fleet_pulse`, rendered by `scripts/hosts/render-fleet-pulse.py` | home-config |
| Cluster: fleet endpoints (rendered) | `apps/gatus-fleet/config.yaml` | home-config |
| Cluster: roster at `$GATUS_BASE/roster` (rendered) | `apps/fleet-exporter/roster.json` | home-config |
| Cluster: shared token secret | `apps/gatus-fleet/fleet-token-secret.sops.yaml` -> deployment env `FLEET_TOKEN` | home-config |
| Roster fetch and settings for the bars | `hub-figure fleet_pulse` (`.local/src/fleet/src/figure/pulse.rs`) | dotfiles |
| Per-machine config (endpoint) | `~/.config/fleet-pulse/env` (`GATUS_BASE`) | dotfiles-private |
| Check-in (every OS) | `curl -K ~/.config/fleet-pulse/curl.conf`, written by `agent-core fleet-pulse enroll` | dotfiles (verb), per machine (config) |
| Linux timer | `~/.config/systemd/user/fleet-pulse.{service,timer}` | dotfiles |
| Linux widget | `~/.config/waybar/fleet_pulse.sh` + `custom/fleet` in `config.{base,desktop,laptop}` | dotfiles |
| Mac check-in (launchd) | `~/.dotfiles-private/.config/launchd/com.kblack.fleet-pulse.plist` (runs the same `curl -K`) | dotfiles-private |
| Mac widget | `sketchybar/items/fleet.sh` + `plugins/fleet.sh` (+ `sketchybarrc` source) | dotfiles |
| Windows pusher (native only) | `.config/windows/scripts/fleet-push.ps1` + `installation_scripts/windows/setup_fleet_pulse.ps1` | dotfiles |
| Windows-via-WSL check-in | the systemd user timer, enrolled INSIDE WSL (see below) | dotfiles |
| Windows widget | BLOCKED - zebar pack `kblack-minimal` sources not in repo | dotfiles |

The shared bearer token is one value: encrypted in the cluster secret, and stored
per-machine in `~/.config/fleet-pulse/token` (enroll reads it, or `--token-file F`, or `-` for
stdin) - never in the public repo. `enroll` bakes it, the URL and the key into
`~/.config/fleet-pulse/curl.conf` (mode 600), the one file a check-in reads.

`GATUS_BASE` and `FLEET_GROUP` live beside it in
`~/.config/fleet-pulse/env` and are read by `enroll`, the waybar module, and
the sketchybar plugin (the two bars through `hub-figure fleet_pulse`, which reads it as sourcing it would) - so re-pointing the fleet is ONE edit per machine, not one
per module. The env file uses `${VAR:=default}` so an explicit override from the
caller's environment still wins (plain assignment clobbered it and made the
modules untestable). Windows has no shell env file; it uses `setx GATUS_BASE` /
`setx FLEET_NAME` / `setx FLEET_GROUP` instead.

### FLEET_NAME: the hostname, unless told otherwise

`enroll` names a host by its short, lower-cased hostname (`_` becomes `-`), so two Linux
hosts never share a key. `--name` or `FLEET_NAME` wins when set; it is baked into `curl.conf`, so a
rename means running `enroll` again. `FLEET_NAME_MAP` in the env file (`<hostname>=<key> ...`) renames a host whose key predates hostname naming: the workstation's `cachyos-x8664-main` maps to its
older key `linux-cachyos`. A host with no declared key gets HTTP 404 from the probe and `enroll` writes nothing; a host gatus polls (`razer-laptop`, `hp-victus`, `asus-laptop`) is declared under
`k3s` and needs no check-in, so that 404 is expected there. It used to push as
`linux-cachyos`, which kept the workstation's dot green while it was down.
Test: the `fleet_pulse` module's unit tests in `.local/src/fleet`.

### FLEET_GROUP: gatus keys are `<group>_<name>`

A host's key is its group AND its name, so `FLEET_GROUP` must match the group the
host is declared under server-side (`homelab` for personal computers, `workplace`
for the work laptop / VDI). **A wrong group is a silent HTTP 404, not an auth
error** - the check-in just quietly does nothing, and a timer never fails its host. This bit once already: the prefix was hardcoded `fleet_`, so every push 404'd
the moment the fleet grew groups. That is why `enroll` probes first and prints the reply's code
and the full key: no 200, no config. Each check-in's own line (`fleet-pulse: <key> HTTP <code>`) is in the
journal (`journalctl --user -u fleet-pulse`) or `/tmp/fleet-pulse.out.log` on a Mac.

## Deploy (do these in order)

### 1. Cluster (home-config) - REQUIRED FIRST; nothing pushes 200 until this lands

LANDED. `apps/gatus-fleet/config.yaml` carries the `external-endpoints` block and
the SOPS `FLEET_TOKEN` secret is deployed; `homelab_linux-cachyos` reports today.
(`apps/gatus` is the separate APPS dashboard - machines live on the `gatus-fleet`
instance at your fleet endpoint. They are two different gatus instances; don't edit
the wrong one.)

Verify (reads the endpoint from your env file rather than hardcoding it):
```bash
. ~/.config/fleet-pulse/env
curl -s "$GATUS_BASE/api/v1/endpoints/statuses" | jq -r '.[].key' | sort
#   homelab_linux-cachyos, workplace_lazer-machine, k3s_pi5-master, android_h0001, ...
```

The single `fleet` group is gone - keys are now `<group>_<name>` across `homelab`,
`workplace`, `k3s`, and `android`. Filtering on `.group=="fleet"` returns nothing.

Note that only hosts which have pushed at least once appear there - that is the
behaviour the roster exists to compensate for.

### 2. Linux (this machine) - already applied + verified

Pusher, timer, and waybar module are live.

Manual checks:
```bash
curl -K ~/.config/fleet-pulse/curl.conf     # expect HTTP 200
systemctl --user list-timers fleet-pulse.timer
~/.config/waybar/fleet_pulse.sh             # amber until every roster host enrolls
```

### 3. Mac

The dotfiles (incl. sketchybar items, plist) sync via the normal
dotfiles path; the token arrives via the private overlay. Then:
A Mac without the dotfiles gets the plist and the `launchctl` line from
`agent-core fleet-pulse enroll --os macos --name <name> --group <group> --out mac-curl.conf` (run on the workstation: it probes, writes that Mac's config to the file, which you copy to the Mac as it says, and prints the lines). Without `--out` it refuses, so a host never checks in as another.
```bash
launchctl load -w ~/Library/LaunchAgents/com.kblack.fleet-pulse.plist   # or your load path
sketchybar --reload
```
Expect that Mac's key (`homelab_mac-mini`, or
`workplace_gp-mac`) to green on the dashboard and the sketchybar dot to go green.

### 4. Windows

**If you use the box through WSL, enroll INSIDE WSL and stop reading here.** That
covers the VDI, and it is strictly better on it:

```bash
# in WSL (needs [boot] systemd=true in /etc/wsl.conf - install_wsl.sh already writes it)
agent-core fleet-pulse enroll --name lazer-machine --group workplace --gatus <url> --token-file <file>   # on a host with the dotfiles; elsewhere run it on the workstation with --out and paste the lines
```

Why not the PowerShell path there:

- **It flashes a console window every 60 seconds and you cannot stop it.** The task
  runs `powershell.exe -WindowStyle Hidden`, but `conhost.exe` allocates and paints
  the console *before* PowerShell parses its own arguments and hides itself. Hidden
  loses the race, 1440 times a day. The real fix is `-LogonType S4U` (session 0, no
  desktop), but that needs `SeBatchLogonRight`, which a locked-down corporate image
  may deny - and a non-persistent VDI may not keep the task across a reboot anyway.
- **WSL needs no Windows admin and no Windows scheduler at all**, so it sidesteps
  both of those. You have root inside WSL, which is all systemd wants.
- It is the same `curl -K` + timer Linux and Mac already run - no Windows-only code
  path to maintain.

The usual objection - *WSL's uptime is not Windows' uptime, so this measures the
wrong thing* - is real on a laptop and void on a VDI: the VDI only exists while you
are logged into it, so "am I in the VDI" IS the liveness question. If you ever use
the machine WITHOUT WSL, that objection comes back and you want the native path.

Two WSL-specific gotchas:

- **linger** (the printed lines run `loginctl enable-linger`). Without it, systemd tears the user manager down
  with your last shell, so the heartbeat stops when you close your final terminal
  even though the distro is still up.
- **the proxy.** `.wslconfig`'s `autoProxy=true` exports proxy vars into *login
  shells only*. A systemd unit is started by PID 1 and inherits none of it, so the
  enroll probe (your shell) can pass while every scheduled check-in (the service)
  fails, and the unit never says so (the `-` before its `curl`). After enrolling,
  read `journalctl --user -u fleet-pulse` for an `HTTP 200` line; if it is missing,
  put the proxy in `~/.config/environment.d/`, which the systemd user manager *does* read.

#### Native Windows (no WSL)

```powershell
# set the shared token once (same value as the cluster secret):
setx FLEET_TOKEN "<the-token>"
# the endpoint has no usable default in the public repo - REQUIRED.
# use the same value as GATUS_BASE in ~/.config/fleet-pulse/env on Linux/Mac:
setx GATUS_BASE "https://fleet.your.lan"
# only if this host is not the plain 'windows' key (e.g. a work laptop or VDI):
setx FLEET_NAME "work-laptop"
# the group this host is declared under server-side. workplace for work boxes,
# homelab for a personal desktop. Wrong group = silent 404.
setx FLEET_GROUP "workplace"
# re-open the shell so the env vars land, then register the 1-min Scheduled Task:
powershell -ExecutionPolicy Bypass -File $env:USERPROFILE\.dotfiles\.local\src\installation_scripts\windows\setup_fleet_pulse.ps1
Start-ScheduledTask -TaskName fleet-pulse
```
Expect that host to green on the dashboard.

### Managed / corporate hosts: you do NOT need the dotfiles

`fleet-push.ps1` is self-contained - four env vars and one HTTPS POST. Nothing else
in this repo is involved at run time, so a work laptop or VDI does not need a
personal dotfiles checkout just to send a heartbeat (and having one on a monitored
machine is clutter you would rather not have to explain). Drop that single file
anywhere and point the installer at it:

```powershell
setx FLEET_TOKEN "<the-token>" ; setx GATUS_BASE "https://fleet.your.lan"
setx FLEET_NAME "work-laptop"  ; setx FLEET_GROUP "workplace"
# re-open the shell, then PROBE FIRST - never register a task that pushes into the void:
powershell -ExecutionPolicy Bypass -File C:\path\to\fleet-push.ps1
#   expect: fleet-pulse: pushed workplace_work-laptop success=true
powershell -ExecutionPolicy Bypass -File .\setup_fleet_pulse.ps1 -PushScript C:\path\to\fleet-push.ps1
Start-ScheduledTask -TaskName fleet-pulse
```

The task registers at `RunLevel Limited` / `LogonType Interactive` - a user-level
task needing no admin rights, which is what makes it viable on a managed corporate
machine. **The cost of `Interactive` is the 60s console flash** (see above); it buys
no-admin, and on a box you drive through WSL that trade is not worth making. Probe a
managed host in this order before assuming it works: push once by hand and confirm
HTTP 200, then confirm the task registers, then reboot and confirm
`Get-ScheduledTask fleet-pulse` survives (a non-persistent VDI may not keep it).

Zebar widget: still blocked. The `kblack-minimal` pack referenced by
`.config/windows/zebar/settings.json` isn't in the repo. To finish the Windows
GLYPH: locate the pack under `%USERPROFILE%\.glzr\zebar\`, add its sources to the
repo, then inject a small element that fetches `/api/v1/endpoints/statuses`,
filters the `fleet` group, and colors a dot (green/amber/red) with the same
freshness rule. The pusher above works regardless.

## Reading the token / rotating it

The token lives encrypted at `apps/gatus-fleet/fleet-token-secret.sops.yaml`. To read
it (e.g. to set `FLEET_TOKEN` on Windows):
```bash
sops -d ~/dev/home/home-config/apps/gatus-fleet/fleet-token-secret.sops.yaml | grep FLEET_TOKEN
```
To rotate: regenerate, re-encrypt the secret, and update the per-machine token files.

One shared token currently authenticates every machine, which means any holder can
forge a heartbeat for any host in the fleet. That is tolerable while the holders
are all machines you own; it stops being tolerable once the token sits on a
corporate-managed laptop and a VDI. Per-device tokens are the planned follow-up -
gatus supports a distinct `token:` per external-endpoint, so the change is
server-side config plus a different value in each machine's token file.

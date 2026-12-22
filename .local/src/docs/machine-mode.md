# Machine mode

How much of this workstation background work may use. Four modes on one scale, named for who gets the machine rather than where you are, because `fleet-presence` already reports `here` and `away` on its own and a mode is what you want, which can differ from where you are.

| | reserved | shared | open (default) | full |
|---|---|---|---|---|
| New agent sessions from fleet-dispatch | as today, at the low level | as today | as today | as today |
| Level | low | mid | mid | mid |

"As today" means board rows wait for you to be away and queued items do not. No mode stops dispatch: reserved slows it with the low level, and `agent-hold set dispatch` is the full stop. A session started by hand (`fleet-dispatch start`) works in every mode. The numbers live in `.config/machine-mode/modes`.

## Level

The level says how fast the fleet starts work. `mid` is the confs' own numbers, and every mode but reserved runs it: the human, 2026-12-08, "it should be on high at all times and other caps should be there", so the confs took the old `high` level's slack and reserve, and that level is gone. The load line stayed at 0.9, because the human asked not to overload machines (2026-12-08). So open, shared and full start work at the same rate; full still differs in that the clock sets it for the night part. Each level multiplies three limits where they are read, by the factors in `.config/machine-mode/levels`:

| Limit | Read by | low | mid |
|---|---|---|---|
| `DISPATCH_MAX_LOAD`, a core | fleet-dispatch | 0.54 | 0.9 |
| `CLAUDE_ACCT_PACE_SLACK_PCT`, points past pace | claude-acct room | 1 | 10 |
| `CLAUDE_ACCT_RESERVE_PCT`, kept for you | claude-acct room | 13 | 7 |

The numbers here are today's conf values. The scaled load limit is what bounds a pass (the two claude-acct rows come from `.config/claude-acct/pace.conf`; their names are the levels file's column keys, not env vars, so exporting one changes nothing). The conf is the baseline: change it there and every level follows. Nothing is written when you switch, so the next dispatch pass and the next `kblab acct room` read the new level. `cl`, `kblab acct pick` and hand starts are never refused by it: pick's rank ignores the level, and only its stderr hint about an automatic start follows it. The pace target, budgets, and the thermal, memory and GitHub gates are not scaled. fleet-dispatch reads the modes and levels files each pass; claude-acct has them built in (`agent_core::machine_mode`), so an edit to either reaches its room once autopull rebuilds it. `fleet-dispatch headroom` prints the level next to the limits it is applying now.

## Use

```bash
machine-mode            # the mode, and what each part reads right now
kblab setting mode reserved   # switch
kblab setting mode next       # the next mode, wrapping
kblab setting mode hours      # the day's parts and which one is now
kblab setting mode auto       # give the mode back to the clock
kblab setting mode undo       # put back the state before the last hand switch
kblab setting mode --json     # the status as one JSON document: mode, level, by, part, window, clock_mode, dispatch_held_by, undo_at, modes
```

`--json` is the Settings tab's one read of the machine mode (`hub_core::settings_live`); the tab switches it with `machine-mode <mode>` or `machine-mode auto` and nothing else, so a hold or a claim is never set from there. `tests/unit/machine_mode.bats` pins the document's fields.

The waybar chip shows in every mode, `open` included, as the mode's initial (F, R, S or O) with the rest in its hover, right of the disk chip on the desktop bar. A click on it runs `.config/waybar/machine_mode_click.sh`: `machine-mode next`, then one popup (was, now, who set the one it replaced) with Undo, Infra and CI, which open the hub on those tabs. The popup lasts 10 seconds, and a second click replaces it. The chip is neutral: a mode is your choice, not a health state.

`Super+A m` opens the mode menu, then one key picks the mode:

| Keys | Mode |
|---|---|
| `Super+A m r` | reserved |
| `Super+A m s` | shared |
| `Super+A m o` | open |
| `Super+A m f` | full |

The leaves call `machine-mode <mode>`, the only writer, as the command line does (`.config/hypr/conf/leader.lua`, submap `pinbar-mode`).

## Undo

A hand switch (`next`, a mode name, `auto`) keeps the state before it in `~/.agent/machine-mode.env.undo`, with what it wrote. `machine-mode undo [AT]` puts the old state back (`--json` names the switch it can take back as `undo_at`; an Undo that passes the `AT` it was shown for is refused once a newer switch was made), and refuses with "the mode changed since that switch" once the state file is not what that switch wrote (the clock applied a part, or another switch ran), so an old Undo never reverts a newer change. A clock tick keeps nothing to undo. The waybar popup's Undo and the Settings tab's toast (a mode, hold or Resume click shows was and now with an Undo) both run it, the Settings one as the action table's machine mode row (`POST /api/action/machine-mode {"mode":"undo","at":"<undo_at>"}`). <!-- skill-drift: ignore -->

## Clock hours

The system's clock hours live in one file, `.config/machine-mode/hours`: each row is a part of the day, its window in local time, the mode it runs in, and what it is for. The parts cover the day with no gap and no overlap, which `tests/unit/machine_mode.bats` checks.

| Part | Window | Mode | For |
|---|---|---|---|
| day | 06:00-01:00 | open | your hours: board rows wait until you are away, queued items start |
| night | 01:00-06:00 | full | unattended: nightly builds and tests |

- The systemd timer `machine-clock.timer` runs `machine-mode clock` at 01:00 and 06:00, the start of each part (`Persistent=true`, so a boundary missed while the machine was off applies at the next boot). It switches to that part's mode once; inside a part nothing runs, so a mode you set by hand stands until the next part begins.
- A mode you set by hand holds past a boundary while `fleet-presence` says you are here, so going to `reserved` at 00:30 to play a build is not undone at 01:00. The tick then exits 75 and the unit retries every 15 minutes, so the part's mode applies at the first retry after you are away, as the old runner's tick did. If you are still here at the next boundary, that boundary's own tick takes over. A clock on another machine that ticks before your switch reaches it does not undo it either: `store-sync merge-mode` keeps the hand-set side of the two.
- `kblab setting mode auto` gives the mode back to the clock at once, whether you are here or not.
- Nightly work belongs in the `night` row: a runner's `SCHEDULE=`, a CI cron, an `at:` item. The hub Schedules tab lists what runs when.
- The two times in `machine-clock.timer` copy the part starts of the hours file; `tests/unit/machine_mode.bats` fails when they differ, so change both together. It was a 15-minute agentctl runner (`machine-clock`, 1191 NOOP to 23 WORKED) until ar-4456.
- A held hand mode exits 75 and a state file that could not be written exits 1; `Restart=on-failure` retries both every 15 minutes. An hours file that cannot be read exits 2, which is not retried.

## What a switch does

- Level: writes the mode, who set it and the part it was set in to `~/.agent/machine-mode.env`; fleet-dispatch and claude-acct read the level from there when they next start work. Nothing else on this machine or the cluster changes.
- Agent starts: no mode stops them. Reserved's `low` level is the trickle; `agent-hold set dispatch` is the one full stop, and machine-mode only reports a hold, never sets or lifts one.

## What it does not do

- It moves no CI. Every CI job runs as an ARC scale-set pod or a KEDA Forgejo pod that kube-scheduler places, this workstation is in home-config's `no_ci_hosts`, and a local Unity run here takes a host-local lock (unity-core-playground `scripts/test/slots.sh`, one run at a time). The runner pin, the Unity slot count and the release lane went with the ci-runner-governor (hc-955).
- Other builds agents start are not capped. They already run at a low priority.

Timed values: `kblab setting set <KEY> <value> --until <time>` lays a window over a setting, and it ends by itself with no timer ([settings.md](settings.md)).

## Troubleshooting

| What you see | Why | What to do |
|---|---|---|
| `paused by machine-mode` | A hold left by a machine-mode older than this doc; no mode sets one now | `agent-hold release dispatch` |
| `paused by <name>` | Someone holds `dispatch`; machine-mode never sets or lifts that hold | `kblab hold show dispatch`, then ask the holder |
| `level <word> is not in .../levels, so nothing is scaled` | A mode row names a level the levels file does not list | Fix the row in `modes` or add the level to `levels`; until then the confs' own numbers apply |
| The mode did not change at a part's start | You set the mode by hand and were here at the boundary | `machine-mode` shows `set by hand`; it applies at the first 15-minute retry after you are away, or run `kblab setting mode auto` to hand it back now |
| `no part of .../hours holds the time now` | A hand edit left a gap in the hours file | Fix the windows so they cover the day; `machine_mode.bats` checks the shipped file |
| `systemctl --user status machine-clock` reads failed or auto-restart | The tick could not write `~/.agent/machine-mode.env`, or a hand mode is held; `journalctl --user -u machine-clock` names it | Fix the state directory's permissions; a held mode applies at the first retry after you are away |

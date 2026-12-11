# Monitor on/off in Hyprland - findings (why there's no software toggle)

**Status:** Abandoned 2026-06-29 in favor of a **physical monitor switch/power button**.
This doc captures *why*, so the wheel isn't reinvented.

## Goal
A keybind to turn a secondary monitor (DP-4) off/on on demand, with the primary
(HDMI-A-2) always protected.

## The two primitives, and the tradeoff

| Method | How | Layout count changes | Windows reflow | Stays off reliably? |
|---|---|---|---|---|
| **DPMS off** | `hyprctl dispatch 'hl.dsp.dpms({ monitor = "<name>", action = "off" })'` | no - stays in layout | no | **YES** |
| **disable** | `hyprctl eval 'hl.monitor({ output = "<name>", disabled = true })'` | yes - drops out | yes | **NO** (see below) |

- DPMS and "disabled" are **independent** states. A monitor can be `disabled=false`
  (in layout) yet `dpmsStatus=false` (panel powered off -> black). Check **both** fields
  when reasoning about "is this screen actually showing content."
- Re-enabling a disabled output does **not** power its panel back up - you must also
  `hyprctl dispatch 'hl.dsp.dpms({ monitor = "<name>", action = "on" })'`.
- A live `hl.monitor({ output = "<name>", ... })` can **disable** an output but cannot **wake** a
  disabled one; only `hyprctl reload` re-applies the catch-all and brings it back.

## The blocker that killed the `disable` approach

DP-4 is a **DisplayPort** monitor. When disabled it loses signal -> enters standby ->
**re-announces itself over DP** (Hyprland sees a hotplug "monitor added" event).
Our `conf/monitors.lua` has a catch-all:

```lua
hl.monitor({ output = "", mode = "preferred", position = "auto", scale = 1 })  -- auto-enable ANY connected monitor
```

So the moment DP-4 re-handshakes, the catch-all **auto-re-enables it**. Result: disabling
DP-4 is **intermittent** - sometimes it sticks (no re-handshake during the window),
sometimes it pops back on ~4s later. Observed live, both outcomes, same command. That
unpredictable "I turned it off and it came right back on" is the dealbreaker.

`misc:disable_autoreload = 0` (autoreload is on), but that's not the trigger - the trigger
is the DP re-announce + catch-all.

## Options that *would* have worked (not implemented)

1. **DPMS + move windows** - move DP-4's workspaces to the primary, then `dpms off DP-4`.
   Reliable dark + windows on primary. Monitor count stays 2.
2. **DPMS only** - `dpms off`/`on`. Reliable, but windows stay assigned to the dark screen.
3. **disable + hotplug daemon** - a `socat` listener on `$XDG_RUNTIME_DIR/hypr/$HIS/.socket2.sock`
   that re-asserts `monitor=DP-4,disable` whenever DP-4 re-announces. Works but **fights the
   hardware** -> visible flicker. Needs `socat` (not installed).
4. **Pin explicit per-output rules** - drop the `monitor=,preferred,auto,1` catch-all and
   list each output explicitly, so a re-announced DP-4 isn't auto-enabled. More brittle on
   a portable config that should "just work" on any connector.

## Decision

Removed the `Super+B` keybind and `scripts/monitor-toggle.sh`. A physical switch is simpler
and 100% reliable. If revisiting, start from option 1 above.

## If you just want a quick one-off from a terminal
```bash
hyprctl dispatch 'hl.dsp.dpms({ monitor = "DP-4", action = "off" })'   # go dark (reliable)
hyprctl dispatch 'hl.dsp.dpms({ monitor = "DP-4", action = "on" })'    # wake
```

## Now (2026-12-09)
`scripts/display-mode.sh` (Super+P) saves the picked mode to `~/.local/state/hypr/display-mode`, one line `<only|mirror> <keep> <other>`, and reloads. `conf/monitors.lua` turns that line into named-output rules on every config load, so a reload (each pull into the main checkout, the theme timers) or a re-announce keeps the screen off: a named `disabled = true` beats the catch-all. Extend deletes the file.

The saved mode applies only while its `<keep>` output is connected (`hl.get_monitors({ all = true })`). If that screen is unplugged, or absent at login, every screen comes on, and the mode comes back when it returns. The file survives reboots.

| Problem | Fix |
|---|---|
| A screen stays off after a reboot or a desk change | Super+P, Extend; or `rm ~/.local/state/hypr/display-mode` and `hyprctl reload` |
| Super+P picked a mode but a reload undid it | `cat ~/.local/state/hypr/display-mode`: no file means nothing was saved; a bad line shows a warning at reload |

## History
- `bcb60ef` added monitor toggle
- `1aef052` hardened it (guards, single-monitor rescue, wake-panel-on-enable)
- removal commit - this doc + keybind/script removed

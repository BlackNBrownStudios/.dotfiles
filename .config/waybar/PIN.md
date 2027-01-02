# Mini pin - floating overlay status bar

A second Waybar instance that floats **over** fullscreen windows (RustDesk remote,
games) because it lives on Hyprland's `overlay` layer. It gives an at-a-glance view
of the local machine fleet, AI agents, and timebox, plus one-tap action buttons -
without leaving whatever is fullscreen.

It is separate from the main bar (the `waybar.service` systemd user unit, which
`desk.service` starts at login: docs/desk.md). The pin is toggle-on-demand and never autostarts.

The pin covers the window under it. To see the full main bar over a fullscreen window
without covering anything, press `Ctrl+Alt+Shift+B` (`hypr/scripts/fullscreen-bar.sh`):
the window drops to fullscreen under the bar (Hyprland maximizes it, so it ends below
waybar, while the app still thinks it is fullscreen); press again for true fullscreen.
It fires while RustDesk grabs the keyboard, like the Ctrl+Alt+Shift escape keys.

## Use

- `Super+Shift+M`  - toggle the pin on/off (restores the last size)
- `Super+Shift+,`  - swap minimal <-> bigger view (also the on-bar chevron / )
- Left-click the machines dots - ssh host picker
- Right-click the machines dots - force a re-probe
- Bigger view buttons:  restow dotfiles,  git pull (dotfiles + notes),
   agent-panel,  ssh picker

## Leader menu (tmux-style prefix)

`Super+A` opens a which-key popup; single keys fire actions; submaps nest 3 deep.
`esc` = up one level, `q` = exit. Defined in `hypr/conf/leader.lua`.

The agents leaves act in the terminal you typed in last, never a new window: a popup on it (`tmx popup`), or a hop of it (`o` and `h` land through `tmx goto`). With no tmux client attached anywhere, one floating kitty opens instead.

```
Super+A                L1 pinbar          space control menu | a agents> | i inputs> | m machine mode> | k keys> | t timebox> | p toggle the pin | u utils> | s settings> | d desk parts> | g guitar> | l kblab panel> | b bar panels> | esc/q exit
  a agents             L2 pinbar-agents   a agent panel | w all sessions | c scratch claude | n pick a page | o open newest page | h triage newest page | esc back
  k keys               L2 pinbar-keys     a all | h hyprland | t tmux | n nvim | esc back
  t timebox            L2 pinbar-timebox  t queue panel | a add task | d done | l load preset | s start | w switch | m sound | b flash | p pause | r resume | x stop | o status | esc back
  i inputs             L2 pinbar-input    m mic direct | g guitar | b guitar+mic | w guitar+webcam | esc back
  m machine mode       L2 pinbar-mode     r reserved | s shared | o open | f full | esc back
  u utils              L2 pinbar-utils    h ssh | r reload | y sync> | g git> | esc back
    y sync             L3 pinbar-sync     d restow dotfiles | n pull notes | esc back | q exit
    g git              L3 pinbar-git      p pull dot+notes | s git status | esc back | q exit
  s settings           L2 pinbar-settings a sessions | f fleet | t timebox | m machines | l list> | s size | esc back
  d desk parts         L2 pinbar-desk     c bar classic | m bar modern | n noctalia | d dunst | s swaync | esc back
  g guitar             L2 pinbar-guitar   k katana | a amp sim | esc back (empty with no guitar-mode link)
  l kblab panel        L2 pinbar-kblab    k overview | w work | a agents | o ops | s side | e wide | f full | esc back
  b bar panels         L2 pinbar-panels   one key per chip, shown on the chip while open (`PANELS` in leader.lua) | esc back
```

Views: **min** = the main bar's status cluster: the fleet switch (ON, PARTLY or PAUSED), the heart and the work chain (In | Board | Q | sessions | CI | Done), then the fleet dots; **big** = +
machines, timebox, cpu+load/mem, action buttons. Swap with the on-bar chevron, `Super+Shift+,`, or leader `s`.

**Control menu** (leader `space`, `~/.local/bin/control-menu`): every chip in `modules.registry` in an fzf list, its bar text on the line and its hover in the preview beside it, so no chip needs the mouse. j/k or the arrows move and the preview follows, ctrl-d/ctrl-u scroll it half a page; Enter runs the chip's `on-click`, alt-Enter its `on-click-right`, ctrl-r re-reads, Esc closes. While the bar texts load the prompt reads `control loading>`; an Enter then shows as `control loading, then enter>` and runs once they land, unless the cursor moves or the query changes first. A click that opens a terminal (`kitty --class C -e CMD`, which is every dropdown) runs CMD in the menu's own window, and its Esc or q comes back to the list; any other click (a GUI app, a URL, a toggle) launches and closes the menu. A chip hidden with `modules.sh` still lists, marked "(hidden on bar)". It reads the exec and clicks from `config.base`/`config.pin-full` and holds no list of its own, so a new chip is a registry row plus its config entry, as for a toggle. Below the chips, one "hub" row per hub tab (`hub tabs`, from hub-core's layout): the preview is that tab's `hub --once` page and Enter opens that hub page in place. Then one "window" row per described exec bind (`hypr/conf/keybindings.lua` and `leader.lua`, read from the `hypr-binds` registry) with the chord that reaches it (`Super+D`, `Super+A t s`); Enter runs it through `hyprctl dispatch 'hl.dsp.exec_cmd(...)'`. A launcher bind without a description does not list. Its window floats at 1400x820 (`control-menu` class, `hypr/conf/rules.lua`).

**Swap the leader key:** in `leader.lua`, change the key of the `SUPER + A` entry bind
(Super+A is the default - all left-hand, low accidental-hit risk; Super+;
is right-hand/tmux-ish; Super+Space is comfiest but easiest to fat-finger).

**Add a leaf:** in the target submap's `k.submap(...)` block in `leader.lua` add one line, `leaf("<key>", "<description>", "<cmd>")`; the helper also closes the hint and leaves the tree.
The description is the leaf's legend entry and its control-menu row; `pin-hint.sh` builds each level's popup from the described binds via `hyprctl binds -j`, so there is no legend to edit. A branch (`branch(...)`), Esc and q carry their own description. `tests/integ/pin_hint.bats` fails a leader key with no described bind.

## Views

- **Minimal** (`config.pin-min`): `group/status`, the same cluster and dividers as the main bar, + the fleet dots + chevron.
- **Bigger** (`config.pin-full`): machines + `group/status` + fleet + timebox + cpu+load/mem + action buttons.

Both are single-row (a Waybar bar is one horizontal row). A multi-row card would
need eww; intentionally out of scope.

## Pin handoff

While the pin is up, the main bar hides every module the pin is showing, so nothing
is on screen twice; closing the pin hands them back. `pin.sh` launches the pin with
`WAYBAR_PIN=1` (its gated execs inherit it, which is how the gate tells the bars
apart) and runs `modules.sh pin-up <pid> <config>`, which records the pin's pid and
the `custom/*` ids from that config's `modules-*` lists in
`$XDG_RUNTIME_DIR/waybar-pin.shown`. The pid doubles as the liveness check: if the
pin dies without `pin.sh`, the main bar takes its modules back on their next tick.
A group in a pin's module list is expanded to its members (looked up in the pin config, then `config.base`), one level deep.

`pin.sh` finds the pin by that same pid (still a `waybar` in `/proc/<pid>/comm`) and stops it with `kill <pid>`, so no other process can match it.

## Status cluster

The fleet switch, the heart, the work chain chips and the CI runners chip sit in `group/status` (`config.base`), on the main bar and both pin views; timebox, fleet and printer sit beside it in `config.desktop` and `config.laptop`.
Each chain chip is `chain.sh <state>`, one node of `hub bar --json` `.chain` from the retained `summary/bar` topic. The chain chips share one broker read per tick (a cache under `$XDG_RUNTIME_DIR`, taken under `flock`), and a missing or stale document reads `<word> ?` in amber, never a 0.
`layout.css` draws a divider between each visible member, so a module added to that
group's `modules` list gets its line with no CSS change, and a hidden one (toggled off
or handed to the pin) takes its line with it. `layout.css` is theme-neutral and every
theme template `@import`s it; waybar only watches `style.css`, so `touch style.css`
after editing it.

## Module toggles

`Super+A` -> `s settings` hides or shows a module on **both** bars at once, with no
restart. Also a plain CLI:

```
modules.sh list                 every module and whether it is on
modules.sh toggle session       flip one (on / off take the same keys)
modules.sh menu                 fzf picker (leader `s l`)
```

How it works: Waybar disables a custom module whose `exec` prints nothing (see
`hide-empty-text` in `man waybar-custom`). Each module's `exec` in `config.base` /
`config.pin-full` is wrapped in `modules.sh gate <id>`, which prints nothing while
the module is off, so the bar drops it. The toggle then fires `SIGRTMIN+10` and
every gated module re-runs, so the change lands instantly instead of waiting out
that module's `interval`. Nothing is generated and no config is rewritten.

Disabled ids live in `~/.local/state/waybar/modules.off` (absent or empty = all on).
That is machine-local - the desktop and the laptop want different answers - and it
survives a reboot, unlike `pin.sh`'s `/tmp` state.

**Add a toggle:** add a row to `modules.registry` (`key|label|module-id ...`, one key
may own several ids), wrap that module's `exec` in `modules.sh gate <id>` and give it
`"signal": 10` (or a number of its own) plus `"hide-empty-text": true`, then add a leaf to `pinbar-settings` in
`leader.lua` with a description (it is the legend entry).

Only **custom** modules can be toggled. Built-ins (memory, clock, tray...) have
no `exec` to gate; hiding those would mean generating the config and restarting the
bar on every toggle, which is why they are out of scope.

`SIGRTMIN+10` is the shared contract: every gated module listens on it. An unhandled
RT signal is a harmless no-op to Waybar, so signalling a bar that predates this is
safe. `RTMIN+9` belongs to `custom/gungan` (the red mic while a voice take runs), fired by
`gungan` on every start and stop. (`RTMIN+8` was fired by `hypr/scripts/voice_to_text.sh`, now
removed, but stay off 8 too until the old bars are gone.) `RTMIN+11` belongs to
`custom/passthrough` (`passthrough.sh`), fired by the Hyprland passthrough toggles.
`RTMIN+12` belongs to `custom/caffeine`, fired by `caffeine.sh toggle` so a click redraws that chip alone on Noctalia. `modules.sh` signals each registry chip by its own number, so a chip that owns one still hides at once.
`custom/webcam` (`webcam.sh`) needs no signal: it stays running on inotify and prints a line
whenever a `/dev/video*` node gains or loses its holders.

## Input chip

`custom/audio-input` (`audio_input.sh`) shows the input apps hear: PipeWire's default source. It is not on the waybar, whose right side has no width left at 1920px (`tests/integ/waybar_width.bats` sums the desktop bar at every chip's widest text); Noctalia shows it (click for the next input, right-click for the one before). Switch with `Super+A i` and a key. The inputs and their keys are `~/.config/audio/inputs.conf`, which the audio repo (`~/dev/home/audio`) owns and its `install.sh` links in; how to use them in a call is its `docs/working-in-reaper.md`. With no list (the laptop) the chip prints nothing. On the desktop the `pulseaudio` chip shows the output only.

Only the default moves. An app set to Default follows it mid-call (WirePlumber `linking.follow-default-target`). Streams are never moved by hand: WirePlumber remembers a moved target per app (`node.stream.restore-target`), so the next call would open on a stale input. gungan names its own mic (`GUNGAN_SOURCE` in `~/.config/gungan/config`), so dictation stays on the mic. Amber means a rig input with REAPER closed, which is silent.

## Files

- `modules.sh`       - module toggles (`gate|list|menu|on|off|toggle`)
- `modules.registry` - which modules are toggleable (`key|label|ids`), and the control menu's chips
- `pango.sh`         - the chips' markup helpers (the control menu's Pango-to-terminal reading is `fleet/src/control_menu/pango.rs`)
- `retained.sh`      - `retained_newest`, the newest retained `agents/+/summary/<kind>` document for `projects.sh`, and `retained_bar`, the one shared read of `summary/bar` for `chain.sh`, `fleet_switch.sh` and `health.sh`; `?` with the reason when none, stale or no broker
- `machines.sh`      - fleet probe module (`min|full`) + `pick` ssh chooser
- `config.pin-min`   - minimal bar
- `config.pin-full`  - bigger bar
- `pin.sh`           - toggle / resize state machine (`/tmp/waybar-pin.state`)
- `ci_runners.sh`    - `custom/ci`, the CI runners: `hub ci --json` `.glance`, jobs running and runs waiting on the bar, per machine, pool and kind in the hover
- `chain.sh`         - `custom/chain-<state>`, one stage of the work chain (inbox, Q, sessions, Done; the board is on `projects.sh`, CI on `ci_runners.sh`): its node of `hub bar --json` `.chain`, `?` when unread or stale
- `fleet_switch.sh`  - `custom/fleet-switch`, is the fleet on: `ON` green, `PAUSED [until HH:MM]` or `PARTLY` blue (held on purpose, `kblab hold list`), `?` amber when unread or stale; hub-core's `.fleet` of `hub bar --json`. A stage count under such a hold is the same blue
- `projects.sh`      - `custom/projects`, Projects: the agent rows not started, as N: next, P: planned (behind other agent work), S: scheduled, then H: what the human has to do (Home's Needs you count), plus xN stuck when there are any (hub's `board`), the open total, how many are worked on now, why rows wait, the next dates, the human's own rows and the open rows per org and per project in the hover, from the retained `agents/+/summary/projects` (the lease holder's `hub projects --json`) and, for H, `agents/+/summary/overview`; `?` when unread or stale
- `providers.sh`     - `custom/providers`, Providers: the count of third-party services with an open incident or a feed not read, red or amber by hub-core's level, from `hub providers --json`; hidden while all are ok, `?` when unread
- `trader.sh`        - `custom/trader`, the trader dry-run league from the exporter's `trader_*` series on Prometheus: open trades and bots in profit over bots, red while a bot trades for real, amber on a breach, a stopped bankroll or an ingest past 2h, `?` when unread
- `webcam.sh`        - `custom/webcam`, the red CAM pill while a process holds the webcam
- `audio_input.sh`   - `custom/audio-input`, the input apps hear and the switch between them (Noctalia only)
- `printer.sh`       - `custom/printer`, `N 21% B`: N is the Neptune (heat, err, a check when done; ? wrong address, ! Klipper not ready), B the A1 while on; an idle or off printer is hidden
- `caffeine.sh`      - `custom/caffeine`, the keep-awake eye: a click holds idle off with `systemd-inhibit --what=idle` in its own user unit (`waybar-caffeine`), a second lets it go
- `style.css`        - `window#waybar.pin` + `#custom-machines` + button styles
- `layout.css`       - theme-neutral layout (`#status` dividers), imported by every theme
- `hypr/conf/keybindings.lua` - the `Super+Shift+M` / `Super+Shift+,` binds
- `hypr/conf/rules.lua`        - floats the `floating-term` popup terminals and the `control-menu` window

## Add a machine

Edit the `FLEET` array at the top of `machines.sh`:

```
FLEET=(
    "ssh-alias|shortlabel|longlabel"
    ...
)
```

The alias must exist in `~/.ssh/config`; the host:port is resolved live via
`ssh -G <alias>` and probed with bash `/dev/tcp` behind `timeout 1` (nc-free).

## Add an action button

In `config.pin-full`, add a `custom/act-*` module (static `format` icon + an
`on-click` exec), then list it in `modules-center` and add a matching CSS rule in
`style.css`.

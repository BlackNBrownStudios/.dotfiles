# Battle.net and World of Warcraft (umu + Proton)

The Battle.net launcher and World of Warcraft on the workstation, through umu-launcher and the CachyOS Proton build (`proton-cachyos-slr`) in one Wine prefix, `~/Games/battlenet`. One command checks, installs and starts it: `battlenet` (`.local/bin/battlenet`). The host side is the opt-in installer module `battlenet`; signing in to Battle.net is always done by hand in the launcher window.

## Quick Setup

```bash
# Packages (umu-launcher, proton-cachyos-slr, gamemode, vulkan-tools, 32-bit Vulkan), gamemode group, then doctor
~/.dotfiles/.local/src/installation_scripts/install.sh --only battlenet
# Log out and back in once so the gamemode group applies.

battlenet doctor        # every line PASS or WARN, exit 0
battlenet install       # downloads Blizzard's installer, installs into the prefix, opens the launcher
battlenet run --wow     # sign in, install WoW from the launcher, then this starts it directly
```

## Commands

| Command | What it does |
| --- | --- |
| `battlenet doctor` | One PASS, WARN or FAIL line per check, with the fix command under each WARN or FAIL; exit 1 on any FAIL. Checks umu-run, the Proton build, that exactly one Vulkan device matches `GPU_FILTER`, the 32-bit Vulkan driver, ntsync, the open files limit, `vm.max_map_count`, free disk, gamemode, the prefix and `Battle.net.exe` |
| `battlenet install` | Downloads `Battle.net-Setup.exe` from `downloader.battle.net` into a temp dir under `~/.cache/battlenet/`, checks it is a Windows program, runs it in the prefix and deletes the download. A no-op when Battle.net is already installed |
| `battlenet run` | Starts the launcher under gamemode. `--wow` starts World of Warcraft from it |
| `battlenet logs` | The last lines of `~/.local/state/battlenet/run.log` and of the launcher's newest log in the prefix |

## Configuration

Defaults live in the script. To change one, put a shell assignment in `~/.config/battlenet/battlenet.conf`: <!-- skill-drift: ignore (optional file, absent until a default is changed) -->

| Setting | Default | Why |
| --- | --- | --- |
| `PREFIX` | `~/Games/battlenet` | The Wine prefix; WoW installs inside it, so put it on a disk with room |
| `PROTONPATH` | `/usr/share/steam/compatibilitytools.d/proton-cachyos-slr` | The Proton build umu runs. `GE-Proton` makes umu download and use the latest GE-Proton instead |
| `GPU_FILTER` | `7700 XT` | Part of the Vulkan device name the game renders on |
| `MIN_FREE_GB` | `120` | doctor fails below this much free space at the prefix |

### Why the GPU is pinned

The workstation has three GPUs: the RX 7700 XT drives the display, the RTX 4060 Ti serves `llama-server` ([local-llm.md](local-llm.md)) and the iGPU in the Ryzen 9 9950X3D (Vulkan names it after the CPU) is idle. Without a filter, DXVK (DirectX 11) or VKD3D-Proton (DirectX 12, WoW's default) can pick the NVIDIA card, which slows the game and takes VRAM from the local model. `battlenet` sets `DXVK_FILTER_DEVICE_NAME` and `VKD3D_FILTER_DEVICE_NAME` to `GPU_FILTER`. doctor fails if the filter matches no device or more than one.

## Troubleshooting

| Symptom | Fix |
| --- | --- |
| doctor: `no Vulkan device matches GPU_FILTER` | `vulkaninfo --summary \| grep deviceName` and set `GPU_FILTER` to part of the 7700 XT's name |
| The game runs on the NVIDIA card (`nvidia-smi` lists `Wow.exe`) | Start it with `battlenet run` so the filter env is set, then check with `battlenet doctor` |
| The launcher window is black or blank | In the launcher, Settings -> App -> turn off "Use browser hardware acceleration", then restart it with `battlenet run` |
| The game opens over the other window on workspace 10 | Games open as tabs of one stack there: Super+Shift+H and Super+Shift+L switch tabs, Super+F is fullscreen, Super+Shift+T takes the game out of the stack. The rules `steam-game-stack` and `wow-stack` in `.config/hypr/conf/rules.lua` ignore the game's own maximize and fullscreen requests. Hyprland applies them when a window opens, so restart the game once after they change |
| WoW will not pin in a corner, or does not come back | Focus it and press Super+Shift+P (right) or Super+Shift+O (left). Either chord again, from any workspace and with any window focused, puts it back in its stack on the workspace it came from and takes you there; one window is pinned at a time (`.config/hypr/conf/pip.lua`). To check it with no game and no screen, run `~/.config/hypr/scripts/pip-headless-check.sh` on the workstation: it starts a hidden Hyprland on the GPU with no display (the RTX 4060 Ti) with no access to the keyboard or mouse, opens X11 stand-ins for the launcher and the game, and prints PASS when the game opens as a tab, pins alone and comes back at full size. It does not show how the game redraws or a real key press reaching the bind |
| A pinned WoW fills the screen when the pointer moves onto it | WoW asks X11 for its old full size each time it gains focus, and Hyprland grants that to a floating X11 window. The rule `wow-stack` suppresses the request for the game window only |
| WoW comes back from the pin with a small picture in a full-size tile | Compare the size X11 holds, `xdotool search --name '^World of Warcraft$' getwindowgeometry`, with `hyprctl clients`. Each time the chord puts an X11 window back, `pip-measure.sh` logs that comparison to `~/.local/state/hypr/pip-measure.jsonl`: `agree`, and `fullscreen_toggled` when the window went fullscreen and back in the next 60 s. If both show the full size, the game did not redraw: close it, set `SET GxMaximize "0"` in `WTF/Config.wtf` in the game's folder (windowed, so it follows the window's size), and start it again. Leave the rule as it is |
| The screen jumps to WoW's workspace (10) on its own | Run `hypr-trace -o ~/wow-pull.trace` and play until it happens, then Ctrl-C. Each `workspace>>` line has a third column naming what fired it: a bind (with its chords), a script Hyprland started, a dispatch with no named caller (a daemon or bar started before the trace), or a window event such as `openwindow`. It records key press times only, never which key. If it is killed, `hypr-trace off` takes its hooks out of Hyprland. Background and the open question: hc-2377 <!-- skill-drift: ignore (the trace exists only after the command writes it) --> |
| Where WoW is installed | Inside the prefix: `~/Games/battlenet/drive_c/Program Files (x86)/World of Warcraft` |
| `battlenet install` fails or Battle.net crashes on start | `battlenet logs`; the Wine or Proton error is in `run.log` |

## Installation Script

`setup_battlenet()` in `.local/src/installation_scripts/linux/install_arch.sh`, the opt-in module `battlenet` (`INSTALL_OPTIONAL_MODULES` in `packages.conf`). It installs the packages, adds the user to the `gamemode` group and runs `battlenet doctor`. It does not create the prefix or install the launcher: that is `battlenet install`, which opens a window.

# Slippi: Super Smash Bros. Melee online

Slippi Launcher on the workstation, with a GameCube controller. Slippi plays Melee only, and only version NTSC 1.02. The launcher is the official AppImage; it updates itself and downloads its own Dolphin, so no other emulator is needed.

## What you need

- Your own copy of Melee NTSC 1.02, ripped from your disc ([Dolphin's guide](https://wiki.dolphin-emu.org/index.php?title=Ripping_Games)). Slippi does not supply it.
- A free Slippi account, made or signed in to from the launcher.
- A GameCube controller and a USB adapter with a Wii U/Switch mode, such as Nintendo's or the Mayflash 4-port.

## Setup

```bash
# The adapter rule (asks for sudo), the launcher and its app menu entry
~/.dotfiles/.local/src/installation_scripts/install.sh --only slippi
```

1. Open Slippi Launcher from the app menu, sign in and pick your Melee file.
2. Set the adapter's switch, if it has one, to Wii U/Switch. Plug in both USB plugs: black carries the controller data, grey powers rumble.
3. In the launcher, open Settings > Netplay > Configure Dolphin > Controllers, set Port 1 to "GameCube Adapter for Wii U" and press Configure. It shows the poll rate, which should be about 125 Hz.
4. Press Play.

## Where things are

| What | Where |
| --- | --- |
| Launcher | `~/Applications/Slippi-Launcher.AppImage` |
| Launcher settings and its Dolphin | `~/.config/Slippi Launcher` |
| Replays | `~/Slippi` |
| Adapter rule | `/etc/udev/rules.d/51-gcadapter.rules`, from `etc/udev/rules.d/` in this repo |

To remove Slippi, delete the launcher, its settings, the adapter rule and `~/.local/share/applications/slippi-launcher.desktop`.

## Troubleshooting

| Problem | Fix |
| --- | --- |
| Dolphin does not see the adapter | `lsusb -d 057e:0337` must list it. If it does not, the switch is on PC or the black plug is out. If it does, unplug it, plug it back in and restart Dolphin |
| Some inputs are missed | Try each USB port until the poll rate shows about 125 Hz |
| The launcher rejects the Melee file | It is not NTSC 1.02; Slippi supports no other version |

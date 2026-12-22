# Slippi (Melee online)

[Slippi](https://slippi.gg) runs Super Smash Bros. Melee online on the workstation. The opt-in installer module `slippi` puts the official launcher in place; the launcher then downloads its own Dolphin and updates itself.

## Quick Setup

```bash
~/.dotfiles/.local/src/installation_scripts/install.sh --only slippi
```

Then, by hand:

1. Open Slippi Launcher from the app menu.
2. Sign in, or make a Slippi account.
3. Pick your Melee disc image. Slippi supports only the NTSC 1.02 version and does not supply one: make it from your own disc.
4. Press Play.

## GameCube controller

You need a GameCube controller adapter with a Wii U mode (Nintendo's own, or one with a Wii U/Switch and PC switch).

1. Set the adapter's switch to Wii U/Switch, if it has one.
2. Plug in both USB plugs, then the controller in port 1 of the adapter.
3. In the launcher: Settings > Netplay > Configure Dolphin > Controllers, and set Port 1 to "GameCube Adapter for Wii U".

Check that Linux sees the adapter and that you may open it:

```bash
lsusb -d 057e:0337
getfacl "$(lsusb -d 057e:0337 | awk '{sub(":", "", $4); print "/dev/bus/usb/" $2 "/" $4}')"   # a line user:<you>:rw-
```

## Troubleshooting

| Symptom | Fix |
| --- | --- |
| Slippi Launcher is not in the app menu | The entry is hidden while `~/Applications/Slippi-Launcher.AppImage` is missing: run the module. If the file is there, link the entry with `dotfiles-deploy --apply --missing` |
| The module stops on a checksum mismatch | The download was damaged or changed. Run it again; if it repeats, compare `SLIPPI_SHA256` in `install_arch.sh` with the digest on the release page |
| The launcher does not start | Run `~/Applications/Slippi-Launcher.AppImage` in a terminal and read the error |
| `lsusb` does not list the adapter | It is in PC mode, or the black USB plug is out |
| `getfacl` has no line for your user | `pacman -Q steam-devices`, which carries the rule (`/usr/lib/udev/rules.d/60-steam-input.rules`), then unplug the adapter and plug it in again |
| Inputs feel late or drop | Some USB ports poll the adapter badly: try other ports until Dolphin's controller window shows about 125 Hz |
| Replays do not play | Slippi launcher issue 614, open for Linux on 2026-12-22 |

## Remove it

Delete `~/Applications/Slippi-Launcher.AppImage`, `~/.local/share/icons/hicolor/512x512/apps/slippi-launcher.png` and `~/.config/Slippi Launcher`.

## Installation Script

`setup_slippi()` in `.local/src/installation_scripts/linux/install_arch.sh`, with its packages in `PACKAGES_SLIPPI_ARCH` (`packages.conf`). It downloads the pinned release only when the AppImage is missing, so a second run never replaces a newer version the launcher installed. The menu entry is `.local/share/applications/slippi-launcher.desktop`.

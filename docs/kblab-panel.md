# kblab panel: the home-lab sites in their own windows

`kblab-app` (`.local/bin/kblab-app`) opens each home-lab site as a Chromium app window, with no tabs and no URL bar. The windows sit in a drop-down panel, the Hyprland special workspace `kblab`, stacked in one group. All of them share one Chromium profile (`~/.local/share/kblab-app`, profile `kblab`), so you sign in to a site once, and Firefox is not involved. <!-- skill-drift: ignore -->

## Keys

| Key | What it does |
|---|---|
| Super+O | Show or hide the panel. An empty panel opens the front door. |
| Super+Alt+O | The next view: side (right 45%), wide (right 70%), full. |
| Super+K | Pick a site (the sections first). An open site's window is focused; otherwise a new window opens in the panel. |
| Super+A, then l | Sections: `k` overview, `w` work, `a` agents, `o` ops. Views: `s` side, `e` wide, `f` full. |
| Super+T, Super+Shift+H/L | Unstack two sites side by side; flip through the stack. |

## Config

- `~/.config/kblab-app/views.conf` (this repo): each view's distance from each monitor edge in percent, a pad in pixels, and the Chromium flags. The first view is the default.
- `~/.config/kblab-app/sites.conf` (the private overlay, because the hosts are private): the front door and one `section <name> <url>` line for each section. A leader key opens a section by its name.
- `.config/hypr/conf/rules.lua` sends every window whose app id matches `^chrome-.+-kblab$` to the panel. Chromium names an app window `chrome-<host>_<path with / as _>-<profile>`, for example `chrome-example.org__a_b-kblab`.

A view is a workspace rule on the panel's outer gaps, set at runtime with `hyprctl eval`. The last view used is kept in `~/.local/state/kblab-app/view`, and showing the panel applies it again after a Hyprland reload. <!-- skill-drift: ignore -->

## Links from anywhere

`kblab-open.desktop` is a link handler that runs `kblab-app route <url>`. A link whose host is the front door's host, or a host under it, opens in the panel like Super+K does. Any other link opens in the `browser` command of `views.conf`, which names a browser and never an opener such as `xdg-open` (the router refuses one, since it would hand the link back to itself). A kblab link the panel cannot open, say with no Hyprland session, opens in that browser after the note. It routes only while it is the default browser:

```sh
for s in http https; do gio mime x-scheme-handler/$s kblab-open.desktop; done   # on
for s in http https; do gio mime x-scheme-handler/$s firefox.desktop; done      # off
```

`gio mime` writes the default to `~/.config/mimeapps.list`; it is used because `xdg-settings` (xdg-utils) is not installed here. That covers a link any app hands to the default browser through GIO, the desktop portal or `xdg-open`. A link clicked inside Firefox stays in Firefox, and a link to another site clicked inside a panel window opens a normal window of the panel's Chromium profile.

## Troubleshooting

| Symptom | Cause and fix |
|---|---|
| A note says `views.conf missing` | The public repo is not stowed. Run `stow .` in `~/.dotfiles`. |
| A note says `sites.conf missing` | The private overlay is not stowed. Run `stow .` in `~/.dotfiles-private`. Until then the router sends every link to the browser, since it cannot tell a kblab host. |
| A note says `<section> is not served yet` | The section's host is not in `gen-ha-launcher.py --list-sites`. It goes live when home-config serves it. |
| A site opens a second window | The site was opened at another address (another path, or a hop through its site switcher), so its app id differs. Close the extra window. |
| A site's window opens outside the panel | Check its app id with `hyprctl clients -j`. It has to end in `-kblab`. |
| A kblab link opens in Firefox | `gio mime x-scheme-handler/https` does not name `kblab-open.desktop` as the default. Set it as in Links from anywhere. |
| A deep link opens a new panel window each time | Its path gives it its own app id (see the row on second windows). |

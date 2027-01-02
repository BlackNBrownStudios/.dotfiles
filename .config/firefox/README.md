# Firefox dotfiles

Firefox / Floorp profile customizations + system-level autoconfig that fixes the
Simple Tab Groups (STG) vs WebExtension new-tab race condition.

## Layout

`<install dir>` is `/usr/lib/firefox` on Linux and `/Applications/Firefox.app/Contents/Resources` on macOS. `FIREFOX_DIR` overrides it.

| File | Lives at runtime | Purpose |
|---|---|---|
| `user.js` | `<profile>/user.js` | Per-profile prefs |
| `chrome/userChrome.css` | `<profile>/chrome/userChrome.css` | Catppuccin Mocha theme |
| `containers.json` | `<profile>/containers.json` | Multi-account containers |
| `policies.json` | `<install dir>/distribution/policies.json`: on Linux a link to `~/.local/state/firefox/policies.json`, which `build-policies.sh` writes; on macOS a copy | Enterprise policies, extension auto-install |
| `~/.dotfiles-private/.config/firefox/policies.local.json` | merged into the above by `build-policies.sh` | Personal overlay (Karakeep `@k` search engine + extension). Private because it names LAN hosts; merged on Linux and macOS, skipped on the Windows work machines |
| `mozilla.cfg` | `<install dir>/mozilla.cfg` | Sets new-tab URL natively (bypasses WebExt API) |
| `autoconfig.js` | `<install dir>/defaults/pref/autoconfig.js` | Bootstraps Firefox to read `mozilla.cfg` |
| `firefox-autoconfig.hook` | `/etc/pacman.d/hooks/firefox-autoconfig.hook` | Restores `mozilla.cfg` + `autoconfig.js` after `pacman -Syu firefox` |
| `tab-keeper/` | signed xpi, installed by policy | Extension: one tab per chosen site, home tabs pinned, idle tabs unloaded, old tabs saved to Karakeep then closed |
| `~/.dotfiles-private/.config/firefox/work.user.js` | appended to the work profile's `user.js` by `install.sh` | The work profile's home tabs (`browser.startup.homepage`). Private because it names work URLs |
| `install.sh` | - | One-shot installer, Linux and macOS |
| `build-policies.sh` | - | Builds the policy from the two files above. `install.sh` runs it, and on Linux so does `firefox-policies.path` whenever either file changes |

The new-tab URL is hardcoded in `mozilla.cfg` (`AboutNewTab.newTabURL = ...`).
Edit that one line to swap targets: local file (`file://...`),
hosted Bonjourr (`https://online.bonjourr.fr/`), `about:home`, or a real site.

If using a `file://` URL, the HTML lives at
`~/.local/share/firefox-newtab/index.html` (user content, not in this repo).

## Install / re-install

`bash install.sh` works on a stowed profile and leaves an existing `containers.json` alone, since Firefox owns that file once it has run.

Then fully restart Firefox (autoconfig only loads at startup):

```sh
pkill -f /usr/lib/firefox/firefox; sleep 1; setsid firefox >/dev/null 2>&1 < /dev/null &
```

After install, `pacman -Syu firefox` upgrades will trigger the hook to restore
`mozilla.cfg` + `autoconfig.js` automatically. The hook reads from this dotfiles
path, so a `git pull` of an updated `mozilla.cfg` is picked up on the next
Firefox upgrade (or by re-running `install.sh`).

### macOS

`install_mac.sh` runs `install.sh` in its `setup_firefox` step. On a new Mac, Firefox has no profile until its first launch, so that step warns; open Firefox once, quit it, then run `bash ~/.dotfiles/.config/firefox/install.sh`. Profiles are found under `~/Library/Application Support/Firefox/Profiles`, and the policies and autoconfig go inside the app bundle. Both need `~/.dotfiles-private` cloned first, since it holds the Tab Keeper policy and xpi.

If the script stops with "macOS refused the write", give the terminal App Management (System Settings, Privacy & Security, App Management) and rerun it. Reinstalling Firefox, or a `brew reinstall --cask firefox`, replaces the bundle and drops the policies, so rerun `install.sh` after one. `about:policies` shows whether they loaded.

## Why autoconfig

WebExtension new-tab pages (Tabliss, New Tab Override, etc.) intercept tab
creation through `chrome.tabs.onCreated`, which races with STG's tab-grouping
logic. Setting `AboutNewTab.newTabURL` from `mozilla.cfg` happens at the
browser engine level before any extension hooks fire, so STG wins the race
and assigns the new tab to the active group cleanly.

## Tab Keeper

A small extension that keeps the tab strip short. It starts in dry run: it logs what it would do and touches nothing until `dryRun` is off.

| Rule | What happens |
|---|---|
| Single-tab site (`singleTabHosts`) | A new tab on that host lands in the open tab, in any container. A deep link navigates it |
| Any other site | A new tab with the exact URL of an open tab in the same container lands in that tab |
| Idle `discardHours` (2) | The tab stays in the strip and its process is freed, unless the host is in `neverDiscardHosts` |
| Idle `sweepDays` (7) | Saved to Karakeep with the `tab-sweep` tag, then closed. Hosts in `closeWithoutSaving` close without saving |
| Home set (a profile whose home page lists web pages) | Each home page stays open and pinned, and other tabs are saved and closed after `homeSetSweepHours` (4) idle instead of `sweepDays` |

Only newly opened tabs are deduped, never navigation inside a tab, and a tab opened from its own site (Duplicate Tab, a link that opens a new tab) stays. Pinned, audible, active and non-web tabs are left alone. Hidden tabs (Simple Tab Groups) and `neverCloseContainers` are discarded but never closed, and a hidden tab is never the one a new tab lands in. A tab closes only after Karakeep has confirmed both the bookmark and the tag. A tick closes at most `maxSweepPerTick` tabs, oldest first.

The home set is read from the profile's own home page (`browser.startup.homepage`, through `browserSettings.homepageOverride`), so the personal profile, whose home page is `about:home`, has none. Every wake pins open home pages; the hourly tick also opens missing ones, pinned, since at startup the extension can run before session restore brings the pinned tabs back. A pinned tab that moved within its site (a calendar week, a device page) still counts for that site, and a home page is never swept even unpinned. On a new profile Firefox opens the home pages itself, and a home page closed by hand comes back within the hour.

Ctrl+Alt+D or the toolbar button pauses dedupe. The badge shows `off` when paused, `!` when something is wrong (its tooltip says what), and `dry` in dry run.

Settings and the Karakeep key come from the Firefox policy, so every machine that runs `install.sh` gets the same ones. The settings are `policies["3rdparty"].Extensions["tab-keeper@dotfiles.local"].config` in the private `policies.local.json`, which the extension reads through `browser.storage.managed`. Its `karakeepKey` is `@KARAKEEP_KEY@`, which `build-policies.sh` fills from `rbw get karakeep_api_key` when rbw is unlocked, and otherwise keeps the key it wrote last time. On Linux, `install.sh` runs once per machine (it needs sudo to link the install dir's `policies.json`); after that, `firefox-policies.path` rebuilds the policy whenever a pull changes either file, so changing a setting is: edit the overlay, land it, pull, restart Firefox. On macOS, rerun `install.sh` after a change. The options page (`about:addons`, Tab Keeper, Preferences) shows the settings read only, the log, and a Grant Karakeep access button, which is the one click a new machine needs: Firefox has no policy that grants a host permission. On Linux the built policy is mode 0600; the macOS copy can be read by any local user. A leaked key is rotated in Karakeep and rbw, then `install.sh` is rerun. `tab-sweep` is listed as `reserved` in home-config's Karakeep taxonomy, so the AI tagger cannot apply it and `retag --prune` keeps it.

Release Firefox only loads signed add-ons. After a change, bump `version` in `manifest.json`, then sign it unlisted and copy the xpi to the private repo:

```sh
WEB_EXT_API_KEY=$(rbw get amo_jwt_issuer) WEB_EXT_API_SECRET=$(rbw get amo_jwt_secret) \
  npx web-ext sign --channel unlisted -s ~/.dotfiles/.config/firefox/tab-keeper -a ~/.cache/tab-keeper
cp ~/.cache/tab-keeper/*.xpi ~/.dotfiles-private/.config/firefox/tab-keeper.xpi
```

The private `policies.local.json` installs it from `file://@HOME@/.dotfiles-private/.config/firefox/tab-keeper.xpi`; `install.sh` fills in `@HOME@`. Firefox reinstalls a `file://` policy add-on on every start, so a new xpi lands at the next restart.

`dryRun` holds back everything: dedupe, discard and the sweep only write to the log. Turning it off does not close tabs that are already duplicates, because only newly opened tabs are deduped, so close the existing extras by hand once.

| Problem | Fix |
|---|---|
| Duplicates still open after turning `dryRun` off | They were open before; only new tabs are deduped. Close them by hand |
| `!`, "no settings in the Firefox policy" | `install.sh` has not run on this machine since the overlay gained the settings, or Firefox has not restarted. `about:policies` should list 3rdparty |
| A setting change did not apply after a pull and restart | `systemctl --user status firefox-policies.service` says why the rebuild failed (a JSON error in the overlay leaves the last policy in place). `ls -l /usr/lib/firefox/distribution/policies.json` should be a link; if it is a plain file, run `install.sh` once |
| `!`, "policy settings: unknown setting" | A typo in the overlay's `config`. Tab Keeper runs in dry run until it is fixed, the policy rebuilds and Firefox restarts |
| `!`, "no Karakeep key" | rbw was locked at the first build. `rbw unlock`, then on Linux `systemctl --user start firefox-policies.service` (on macOS rerun `install.sh`), restart Firefox |
| `!`, "Karakeep access not granted" | Click Grant Karakeep access in the options page, once per machine |
| `!`, "last save failed" | A Karakeep save failed and the tab stayed open. The log in the options page says why; check that Karakeep is reachable |

## Work profile

`install.sh` creates a `work` profile next to the default one when the private `work.user.js` exists, and writes its `user.js` as the shared `user.js` plus `work.user.js`. That file is generated, so after editing either one rerun `install.sh` and restart the work profile. `firefox-work` opens it (`open -na Firefox --args -P work` on macOS). It shares the policies and Tab Keeper with the personal profile; only the home set differs. The profile starts signed out of everything, so sign in once per site.

| Problem | Fix |
|---|---|
| A tab list edit did not apply | The work `user.js` is generated: rerun `install.sh`, then restart the work profile |
| A home tab keeps coming back | That is the home set. Remove it from `work.user.js` and rerun `install.sh` |
| "could not create the work profile" | Firefox was not found. On Linux `firefox` must be on PATH; `FIREFOX_BIN` overrides it |

Tests: `tests/unit/tab_keeper.bats` runs the rule tests in `tests/tab-keeper/`, and `tests/unit/firefox_install.bats` covers `install.sh`.

## Hardware acceleration (VA-API)

Five locked prefs in `policies.json` (`Preferences`) enable GPU video decode + zero-copy compositing:

| Pref | Effect |
|---|---|
| `media.ffmpeg.vaapi.enabled` | Route ffmpeg video decode through VA-API (the load-bearing one) |
| `media.hardware-video-decoding.force-enabled` | Bypass Firefox's HW-decode blocklist/probe |
| `gfx.webrender.all` | Force WebRender GPU compositor on all surfaces |
| `gfx.webrender.compositor` | Let WebRender use the native compositor |
| `widget.dmabuf.force-enabled` | Force DMA-BUF zero-copy buffer sharing (Wayland) |

### Required system packages

| Distro | VA-API driver | Verifier | Notes |
|---|---|---|---|
| Arch / CachyOS | bundled in `mesa` (provides `libva-mesa-driver`) | `libva-utils` | Both handled by `installation_scripts/packages.conf` |
| Debian / Ubuntu | `mesa-va-drivers` (AMD/Intel) | `libva-utils` | Same — covered by packages.conf |
| NVIDIA proprietary (any distro) | `libva-nvidia-driver` (AUR on Arch) | `libva-utils` | Install manually; not in packages.conf |

### Verify

```sh
vainfo                        # should list VAProfile* decode entrypoints
```

Then in Firefox, open `about:support` → **Graphics** and confirm:

- **Compositing**: `WebRender`
- **HARDWARE_VIDEO_DECODING** decision log: shows `user force_enabled — Force enabled by pref` *in addition to* `default available`
- **H264_HW_DECODE / HEVC_HW_DECODE / AV1_HW_DECODE / VP9_HW_DECODE**: `available`

While playing video, `radeontop` (AMD) or `nvtop` (NVIDIA) should show the
video-decode engine active and CPU usage on the Firefox content process low.

### Multi-GPU

If `vainfo` picks the wrong card (e.g. NVDEC when you want radeonsi), pin it
by exporting `LIBVA_DRIVER_NAME` in Firefox's environment:

```sh
# ~/.config/environment.d/firefox.conf
LIBVA_DRIVER_NAME=radeonsi   # or: nvidia, iHD, i965
```

Firefox itself picks the active GPU independently (see `about:support` → GPU
#1 vs #2); `LIBVA_DRIVER_NAME` only controls which VA-API backend libva loads.

## Caveats

- The pacman hook hardcodes `/home/kblack0610/.dotfiles/...`. Different
  user/machine ⇒ edit the path in `firefox-autoconfig.hook`.
- Firefox 138+ removed `.jsm` modules; `mozilla.cfg` uses the
  `ChromeUtils.importESModule` form. If a future Firefox renames
  `AboutNewTab.sys.mjs`, the script silently no-ops (wrapped in try/catch)
  and new tabs fall back to `about:newtab`.
- `policies.json` is *also* wiped on Firefox upgrades but the pacman hook
  doesn't restore it today — re-run `install.sh` or add a line to the hook
  if that becomes annoying.

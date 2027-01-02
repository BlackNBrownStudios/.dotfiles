# Notes Sync Bootstrap

`~/.notes` is a git repo that stays in sync across every device — desktop
Linux, macOS, Windows, Android (Termux + ntfy app) — within a few seconds
typical, ≤5 min worst case.

## Architecture

```
   GitHub  (off-site backup, push only from master)
                ▲
                │
   ┌────────────┴───────────────┐
   │ cachyos-x8664-main         │   ◄── only device with `backup` remote
   │ (MASTER)                   │
   └──────────▲─────────────────┘
              │
   ┌──────────┴─────────────────────────────────────────┐
   │ Forgejo @ git.example.internal  (primary git, in-cluster)  │
   │ post-receive webhook ──┐                           │
   └────────────────────────┼───────────────────────────┘
                            ▼
              ┌──── notes-sync-bridge ────────────────┐
              │  HMAC-verifies, fans out to:          │
              │   • mosquitto: notes/sync/needed      │
              │   • ntfy:     notes-sync              │
              └────┬─────────────────────────┬────────┘
                   │                         │
        ┌──────────┴──┐                ┌─────┴─────┐
        │ mosquitto   │                │   ntfy    │
        └─────┬───────┘                └────┬──────┘
              │                              │
        Linux / macOS / Windows         Android (ntfy app)
        notes-mqtt subscriber           phone push channel
              │                              │
              ▼                              ▼
        notes-sync                      notes-sync (Termux)

   Every device also runs a 5-min fallback timer for resilience.
   Every notes-sync is store-sync --store notes (see "The sync engine").
```

## Required inputs

You provision two things outside git:

- An identity that can push to Forgejo (HTTPS token in `~/.git-credentials` is fine)
- The Forgejo URL: `https://git.example.internal/kblack0610/.notes.git`

The master device additionally has `backup` → `git@github.com:Kblack0610/.notes.git`. Other devices skip this.

## Desktop bootstrap (Linux + macOS)

On a new machine, the private overlay's `restore-private-state` clones `~/.notes` and runs this for you (installer README, "Private state"). By hand:

```bash
NOTES_PRIMARY_REMOTE_URL=https://git.example.internal/kblack0610/.notes.git \
~/.local/bin/notes-bootstrap
```

`notes-bootstrap` auto-detects Linux vs macOS and does the right thing:

- **Linux** — installs the systemd user units (`git-sync-notes.timer` 5-min fallback, `notes-watch` for inotify push, `notes-mqtt` + `notes-ntfy` for the pull subscribers).
- **macOS** — installs the launchd plists (`com.kblack.git-sync-notes`, `com.kblack.notes-watch` using `WatchPaths`, `com.kblack.notes-mqtt`) into `~/Library/LaunchAgents/`.

Two pull transports, one bridge fan-out: `notes-mqtt` subscribes to the LAN mosquitto broker (`notes/sync/needed`), `notes-ntfy` holds an HTTPS stream on the public ntfy topic (`notes-sync`). On-LAN devices get the lower-latency mosquitto path; off-LAN devices (e.g. a corp VDI that cannot resolve `mosquitto.example.internal`) fall through to `notes-ntfy` over the Cloudflare-fronted `ntfy.example.internal`, which is reachable anywhere. Both just trigger `notes-sync`, whose `flock` de-dupes overlapping runs, so running both is safe.

Required system packages (`packages.conf` covers them on a fresh install):

| Tool | Linux | macOS | Windows | Termux |
|---|---|---|---|---|
| git | yes | yes | yes | yes |
| inotify-tools | yes | — (launchd `WatchPaths` is native) | — (FileSystemWatcher) | yes |
| mosquitto-clients | yes | yes (`brew install mosquitto`) | `winget install Eclipse.Mosquitto` | yes |

`notes-watch.service` and `notes-mqtt.service` skip themselves via `ConditionFileIsExecutable` until their underlying binaries are installed; the 5-min fallback timer keeps things flowing in the meantime.

## Windows bootstrap

The full chain is `sync_dotfiles.ps1 → install_packages.ps1 → apply_configs.ps1`. The notes setup runs as part of `apply_configs.ps1`, gated on `$env:NOTES_PRIMARY_REMOTE_URL`:

```powershell
$env:NOTES_PRIMARY_REMOTE_URL = 'https://git.example.internal/kblack0610/.notes.git'
~\.dotfiles\.local\src\installation_scripts\windows\setup_notes_sync.ps1
```

Registers three Scheduled Tasks, and a fourth, `notes-ntfy` (at logon, restart on failure), when `NOTES_NTFY_URL` is set:

- `notes-sync-fallback` — every 5 minutes
- `notes-watch` — at logon, restart on failure (FileSystemWatcher with 3s debounce)
- `notes-mqtt` — at logon, restart on failure (`mosquitto_sub` subscriber)

Run a task manually: `Start-ScheduledTask -TaskName notes-sync-fallback`.

## Termux (Android) bootstrap

**Fast path (one command, no private repo, no Rust build).** Proved end to end on a Galaxy S21 (Android 15, Termux 0.119.0-beta.3, 2026-11-17) and a Galaxy S25 (Android 17, same builds, 2026-11-18). Steps, in order:

1. Install three apps from one source, F-Droid or the Termux GitHub releases: **Termux**, **Termux:Widget** (the home-screen icon) and **Termux:Boot** (sync after a reboot). Termux:Widget is its own add-on app. Android only lets add-ons signed with the same key as Termux talk to it, so never mix sources, and never use the Play Store Termux: it has no shared user id, so no add-on can run its scripts. Replace it first (`adb uninstall com.termux` wipes its home). The S21 and S25 run the GitHub builds (Termux 0.119.0-beta.3, Widget 0.15.0, Boot 0.8.1).
2. Open **Termux:Boot** once, so Android lets it run at boot.
3. Make a Forgejo access token with the `write:repository` scope (Settings -> Applications -> Generate new token).
4. In Termux, run:

   ```bash
   pkg install -y git \
     && git clone --depth 1 https://github.com/BlackNBrownStudios/.dotfiles ~/.dotfiles \
     && ~/.dotfiles/.local/bin/notes-phone-setup
   ```

5. When Android opens **All files access**, turn on "Allow permission", go back to Termux and press Enter.
6. When Android opens **Display over other apps** (Samsung calls it **Appear on top** and shows the app list), turn on Termux, go back and press Enter.
7. Paste the notes URL (`https://git.example.internal/kblack0610/.notes.git`) and the token. The URL must be reachable from the phone: a LAN-only host works on the home Wi-Fi only, so use the public hostname if the phone should sync away from home.
8. Add the icon: long-press the home screen -> Widgets -> Termux:Widget -> "Termux shortcut" (1x1) -> Add -> pick `notes` -> Add.
9. Name the PC whose hub the icon opens, as ssh reaches it (`user@<LAN address>` or an ssh alias); setup saves it to `~/.config/notes-mobile/host`. If the PC refuses the phone's key, setup prints the phone's public key: add that line to `~/.ssh/authorized_keys` on the PC. Re-running setup offers the saved PC to keep or change; `-` clears it, and the icon opens the phone copy.

Tap `notes` with a hub PC named: it opens that PC's hub on today's daily note (`tmx root hub`, the same as Prefix+C-n there), so the phone edits the one note the desktop has open and nothing syncs. The phone holds it in its own `notes-hub` tmux session with the prefix off, so every key reaches the PC's tmux; the next tap replaces that session and closes the previous Termux session. If the PC does not answer within 4 s, it says `hub unreachable (<host>): opening the phone copy` and opens the phone copy below.

The phone copy (no hub PC, or none reachable): it pulls, opens today's daily note in neovim inside the persistent `notes` tmux session, and on `:wq` commits, pushes and refreshes the `/sdcard/notes` mirror. Reopening reattaches to the same editor, switched to today's note once the day has turned, and the previous tap's Termux session closes, so taps never pile up sessions. Without the Rust `notes` CLI the launcher falls back to `~/.notes/journal/daily/<date>.md`. Set `NOTES_REMOTE=` and `NOTES_TOKEN=` to skip the prompts.

What the setup installs: `git openssh neovim tmux cronie termux-services`; wrappers in `~/.local/bin` (`notes-mobile`, `notes-sync`, `notes-mirror-shared`) that run the dotfiles scripts with Termux's bash; `~/.shortcuts/notes`; an hourly crontab line (`0 * * * *` sync plus mirror) run by the `crond` termux-service; and `~/.termux/boot/notes-sync.sh`, which starts termux-services and syncs once, retrying while the network comes up. The hourly sync only runs while Termux is alive: opening the Termux app (or a reboot, through Termux:Boot) starts `crond` again after Android kills it.

| Symptom | Cause | Fix |
|---|---|---|
| No Termux:Widget in the widget list | It is its own app; Termux does not include it | Install Termux:Widget from the same source as Termux |
| "Unsafe app blocked" by Play Protect, with only "Got it" | Play Protect flags F-Droid's Termux:Boot build (old target SDK) | Install it from the F-Droid app, or turn off Play Protect's app scan for that one install, then back on |
| Tapping the `notes` icon flashes a toast and nothing opens | Termux lacks "Display over other apps" | Settings -> Apps -> Termux -> Display over other apps (Samsung: Appear on top) -> on |
| Widget tap shows `notes-mobile: cannot execute: required file not found` | Shortcut pointed at a `#!/usr/bin/env bash` script, which only works where termux-exec is preloaded, and widget launches have none | Re-run `notes-phone-setup`, which installs wrappers that call Termux's bash |
| A tap opens yesterday's note, or every tap leaves another Termux session | The phone's `~/.dotfiles` clone is behind the launcher that switches to today and closes the previous session | In Termux run `git -C ~/.dotfiles pull`, then tap `notes`; the wrappers run the clone's scripts, so nothing else changes |
| The icon opens the phone copy when a hub PC is named | `~/.config/notes-mobile/host` is missing, or ssh to it fails (PC off, away from the LAN, or the phone's key not in the PC's `authorized_keys`) | In Termux run `ssh -o BatchMode=yes "$(cat ~/.config/notes-mobile/host)" true`; its error names which. Re-run `notes-phone-setup` to change the host; it names the cause and prints the key only when the PC refused it |
| Lines, check marks and other non-ASCII characters show as `_` after a tap | A widget tap and the ssh command to the hub PC can start with no UTF-8 locale, and tmux then draws non-ASCII as `_` | Update the phone's `~/.dotfiles` clone: `notes-mobile` starts every tmux client as UTF-8 (`tmux -u` on the phone, `LC_CTYPE=C.UTF-8` for the hub, ar-7513) |
| Storage step finishes but `/sdcard/notes` never appears | "All files access" was not turned on in time | Turn it on (Settings -> Apps -> Termux -> Files and media / All files access), then re-run the setup |
| No hourly sync; `sv status crond` says down | `sv-enable crond` failed because termux-services was not running in the setup shell | Re-run the setup; it removes `$PREFIX/var/service/crond/down` and starts runsvdir |
| Clone fails away from home | The URL is a LAN-only hostname; Tailscale does not route it | Use the public hostname for the notes remote |
| `pkg install failed` | No working Termux mirror | Run `termux-change-repo`, pick a mirror, re-run |
| Setup stops with `has changes not pushed yet` while moving to `NOTES_VAULT` | The old clone in Termux private storage has edits or commits the remote lacks, and setup will not move them | Run `notes-sync`, then re-run the setup |
| git in `~/.notes` says `detected dubious ownership` | The clone is in shared storage, which another user owns, and `safe.directory` does not list it | Re-run the setup with the same `NOTES_VAULT`; it adds the clone's real path to `safe.directory` |
| Obsidian edits never reach the PC | Sync runs hourly while Termux runs; a `notes` tap syncs the phone copy only when no hub PC is set | Run `notes-sync` in Termux; check `sv status crond` is up |

**Full path (builds the Rust CLI + all services).** Uses the private-overlay `notes-bootstrap`:

```bash
~/.dotfiles/.local/bin/notes-termux-bootstrap \
  --primary-url https://git.example.internal/kblack0610/.notes.git
```

Plus install the official **ntfy Android app** and subscribe to:

```
https://ntfy.example.internal/notes-sync
```

(A LAN-only `ntfy` host is reachable on the home Wi-Fi only; Tailscale does not route it, so away from home subscribe through a public hostname.)

The ntfy notifications use the OS push channel: near-zero battery cost. The Termux side keeps the hourly cron and the `~/.termux/boot/notes-sync.sh` hook as fallback.

### One-tap into today's note

`notes-termux-bootstrap` also installs `neovim`, `tmux`, and `rust` (to build the `notes` CLI) and writes a Termux:Widget shortcut at `~/.shortcuts/notes` that runs `notes-mobile`: pull, open today's daily note in neovim inside a persistent `notes` tmux session, push on exit. The tmux session means reopening the phone reattaches where you left off.

To get the home-screen icon: install **Termux:Widget** from the same source as Termux, then long-press the home screen -> Widgets -> Termux:Widget -> "Termux shortcut" -> pick `notes`. Tapping it lands you straight in today's daily note. `notes-mobile` also runs on desktop/macOS for testing.

### Glance widget: today's note on the home screen

Other apps cannot read `~/.notes` while it is in Termux private storage (the default; see [Obsidian on the phone](#obsidian-on-the-phone)), so `notes-mobile` and the phone's sync cron mirror today's note into shared storage via `notes-mirror-shared`:

- `/sdcard/notes/today.md`: the full note (for a content widget)
- `/sdcard/notes/tasks.txt`: checkbox lines as todo.txt (for a read-only task widget)

`notes-phone-setup` runs `termux-setup-storage` (Android's "All files access" page) and wires the mirror into boot + hourly sync. Then:

- **Task list (recommended, least fuss):** install **Simpletask** (FOSS) pointed at `/sdcard/notes/tasks.txt`. Renders a clean checklist widget, no formulas. Read-only for now (checking off does not sync back yet).
- **Full note text:** install **KWGT**, add its widget, add one Text layer, and in the text field enter (wrapped in `$...$` so Kustom evaluates it rather than showing it literally): `$wg("/sdcard/notes/today.md", raw)$`. Grant KWGT storage access; if it comes up blank try `$wg("file:///sdcard/notes/today.md", raw)$`. KWGT shows plain text: markdown is not rendered. (`wg(path, raw)` reads a local file; `fl()` is for evaluating formulas, not file reads.)

The mirror is one-way; nothing writes back into the vault. A checkable widget that folds check-offs back into the note is a separate, deliberately-scoped feature.

### Obsidian on the phone

To open the notes in Obsidian, keep the clone itself in shared storage. Set `NOTES_VAULT` and re-run the setup:

```bash
NOTES_VAULT=~/storage/shared/Documents/notes ~/.dotfiles/.local/bin/notes-phone-setup
```

Setup clones into that folder and makes `~/.notes` a symlink to it, so `notes-sync`, the hourly cron and the `notes` icon run as before on the same files. Shared storage has no exec bits or symlinks and a different owner, so the clone gets `core.fileMode false`, `core.symlinks false` and a `safe.directory` entry. An earlier clone in Termux private storage moves to `~/.notes.app-private` only when everything in it is pushed; delete it once Obsidian shows the notes. In Obsidian, pick "Open folder as vault" and choose `Documents/notes`. Edits reach the PC on the next sync. The old Obsidian config is in the notes repo at `_archive/obsidian/dot-obsidian/`; copy it to `.obsidian/` in the vault to bring the old settings back.

## Webhook fan-out (cluster side)

If you ever need to redeploy the bridge or rotate the HMAC, the manifests live in `home-config/apps/`:

- `notes-sync-bridge/` — Python webhook receiver, fans out to mosquitto + ntfy
- `ntfy/` — phone push broker
- `mosquitto/` — desktop pub/sub broker
- `forgejo/configmap.yaml` — `[webhook] ALLOWED_HOST_LIST = private,external` permits the LAN bridge

Rotate HMAC:

```bash
NEW=$(head -c 32 /dev/urandom | xxd -p -c 64)
cd ~/dev/home/home-config
sops apps/notes-sync-bridge/secret.yaml         # replace value with $NEW
git add apps/notes-sync-bridge/secret.yaml && git commit -m 'chore: rotate notes-sync HMAC' && git push forgejo master
# update Forgejo webhook to match
TOKEN=$(kubectl --context home-k3s exec -n forgejo deploy/forgejo -- \
    su-exec git forgejo admin user generate-access-token -u kblack0610 -t notes-rotate --raw --scopes "write:repository" | tail -1)
curl -u "kblack0610:$TOKEN" -X PATCH \
  -H 'Content-Type: application/json' \
  -d "{\"config\":{\"secret\":\"$NEW\"}}" \
  https://git.example.internal/api/v1/repos/kblack0610/.notes/hooks/<id>
```

## The sync engine

Every trigger above (notes-watch, notes-mqtt, notes-ntfy, the fallback timer, the Termux cron and boot hook) runs `notes-sync`, which is `store-sync --store notes`: the same engine that syncs `~/.agent` (`~/.local/bin/store-sync`). One run commits every change in `~/.notes`, fetches origin and merges it (merge, never rebase, so the note open in the editor is not rewritten), pushes origin, then, when the clone has a backup remote, pushes it a snapshot: a commit of HEAD's tree, less any file over GitHub's 100 MB limit, on backup's own `snapshot` branch. Nothing is fetched or merged from backup, and its `master` is no longer written (ar-10056). Windows is the exception: `notes-sync.ps1` is its own port, still on `git pull --rebase`, and it still reads the `NOTES_SYNC_PRIMARY_REMOTE`, `NOTES_SYNC_BACKUP_REMOTE`, `NOTES_SYNC_MIRROR_REMOTE` and `NOTES_SYNC_BRANCH` environment overrides that the other platforms dropped (board row ar-2741 moves it onto the same rules).

- Log, lock and state: `~/.local/state/notes-sync/` (`sync.log`, which `notes doctor` reads; `conflict`; `merge-refused-<remote>`; `backup-failures`; `backup-left-out`, the files the last snapshot skipped).
- `COMPLETE: origin at <sha>, backup at <sha>` means origin holds HEAD. The backup half reads `backup none` with no backup remote, `backup failed: <why>`, or `backup left to the timer` for a `--no-backup` sync (`store-sync fresh`, fleet-dispatch's read of origin), which leaves backup to the next bulk sync. `backup at <sha>` means backup's snapshot holds HEAD's tree. `BACKUP:` means origin was unreachable and the write went to backup's snapshot. `SKIP:` means no remote answered and the commits wait for the next sync.
- A merge conflict aborts the merge, keeps every local commit, logs `ERROR: merging origin conflicts in <files>`, and pages once. The same pair is not retried until one side moves.
- The board files merge by driver, set in the clone's `info/attributes` by every sync (`store-sync merge-board`, `merge-ids`, ar-6829): a project's sheet (`lab/projects/*/*/README.md`) and `outbox.md` merge as `board`, its `.ids` as `ids`. Two hosts that each filed rows inside one sync window took the same ids (ar-6819 to ar-6823: razer's sync stopped 72 minutes). A row both hosts added under one id is renumbered on the syncing host: its row takes the next id past every id of that code in either side's file and in the project at HEAD and each remote tip, and its `#after/`, `#of/` and `#from/` mentions on lines it added follow. A conflict in the text merge falls back to both sides' lines, and a row edited on both sides stays once, the copy that differs from the base; when both differ, the one whose checkbox moved off the base's, and of two moves the close (ar-6521: razer's merged close of ar-5917 lost to this host's start on 2026-11-30, and the row stood open with its PR merged). A reopen of a closed row beats an edit of it. `.ids` takes the higher number per code. The old id is logged (`merge-board: ... was taken on both hosts`), and once the merge is committed (by a sync or by hand) the next sync points the agent-queue item that worked that row, active or done since the two hosts parted, at the new id (`agent-queue rehome --to`, ar-6517, ar-13375): it reads each merge since `renumber-seen` in the state dir, and an item whose words fit the other host's row as well stays on the old id. A renumbered `epic(` row's plans follow it too: each plan its `#plan/<slug>` tags name (`<slug>.md` in the plan store, the tag `plan_epic_propose` files) whose `epic:` line names the old id names the new one (`queue::planfollow`, ar-10171), and another plan on the old id stays. A phase line follows its renumbered row in its mark, `<!-- row:<id> -->`, in whichever plan holds it. When lines on the old id could be either host's row, the rows' briefs (`Phase N of the plan <path>`) place them, then the words they share, as for a row a phase took, which has no such brief; a line neither settles is left as it was. A `renumber: ... rehome failed`, `... no item followed`, `... could be either row's`, `... so write <id> by hand`, `... could not be rewritten` or `... no plan line that means this row still names` line names the `agent-queue rehome` to run or the id to write in the plan by hand. A `Task:` line in an item's brief is not rewritten. `.ids` may sit below a renumbered row until the next mint, which reads the rows too.
- The rest of what two hosts write merges by driver too, set the same way (ar-6890): an org profile's tree (`lab/<org>/projects/*/*/`) and a job profile's (`employment/jobs/<job>/projects/*/*/`) have the same `board` sheets and `ids`, and a job profile's refs and continuous log merge as the personal ones do; a version sheet (`versions/*.md`, `agent/versions/*.md`) merges as `board` without renumbering, since its rows were moved from a sheet; a project's `summary.md` and a profile's `projects/index.md` merge as `derived` (this host's AUTO and STATUS blocks, or the other's when only it has one, and the lines around them as text); `board.md`, `agent-board.md` and a refs `_index.md` carry `generated: true`, so `derived` keeps this host's copy whole until the next regen; a project's `improvements.md` merges as `lesson` (both hosts' new bullets stay, a removed one stays removed, and one both hosts edited stays as two copies); the continuous log (`journal/summaries/continuous/*.md`) merges as `note`, keeping this side's file and appending each `### <day>` block the other side added. Before this, razer-laptop's sync stopped on the same files for 1,143 runs in ten days (2026-11-20 to 11-30) and the fleet home's for 02:09-06:48 on 2026-11-30, each until a person merged it by hand.
- A backup that has taken no write for an hour while origin answers pages once, and pages again when it recovers.
- The engine needs bash 4 or later; on macOS it runs Homebrew bash (`brew install bash`), since /bin/bash is 3.2.
- A clone checked out on a branch other than `master` syncs nothing and logs `ERROR: ... is on <branch>, not master`.

| Symptom | Cause | Fix |
|---|---|---|
| `ERROR: merging origin conflicts in <file>` and a page | Two devices changed the same lines before either synced | In `~/.notes`: `git merge origin/master`, resolve, commit; the next sync pushes it |
| `ERROR: a merge is in progress in <store>` on every sync | A merge (or a rebase, cherry-pick or stash pop) left open with unmerged files; the sync stays out of it, so it never commits conflict markers | Finish it: resolve and commit, or `git merge --abort`; the next sync pushes |
| Page: the notes store's backup has not taken a write for an hour | GitHub refuses the push (auth or a non-fast-forward) | `tail ~/.local/state/notes-sync/sync.log`; `backup failed: <why>` names it |
| A phone stops syncing after its dotfiles clone was updated | Its `notes-sync` wrapper still names the deleted `git-sync-notes.sh` | Re-run `notes-phone-setup` |

## Runtime overrides

`~/.config/notes-sync.env` is read by the units, not by the engine:

```text
NOTES_DIR=$HOME/.notes                    # the vault, read by store-sync and notes-watch
NOTES_MQTT_HOST=mosquitto.example.internal
NOTES_MQTT_PORT=31883
NOTES_MQTT_TOPIC=notes/sync/needed
NOTES_NTFY_URL=https://ntfy.example.internal/notes-sync/raw
```

The remotes are the clone's own (`notes-sync-bootstrap.sh` sets them), and the branch is `master`.

## Validation

```bash
# Remotes look right
git -C ~/.notes remote -v

# Master device:
#   origin  https://git.example.internal/kblack0610/.notes.git
#   backup  git@github.com:Kblack0610/.notes.git
#
# Other devices:
#   origin  https://git.example.internal/kblack0610/.notes.git

# Push side: edit a file, watch the sync log
date >> ~/.notes/captures/_test.md
tail -f ~/.local/state/notes-sync/sync.log  # Linux, macOS, Termux
Get-Content $env:LOCALAPPDATA\notes-sync\watch.log -Wait         # Windows

# Pull side: push from another device, watch this device fire
journalctl --user -u notes-mqtt -f          # Linux
```

# phone: Termux on the Android phone

The phone is a thin client: Termux, ssh over the tailnet into the workstation's tmux. Stow never runs on the phone, so the repo's scripts are not on its PATH: run them from the clone by full path, `~/.dotfiles/.local/bin/<name>`. Onboarding itself drops a few helpers (`notes-bootstrap`, `notes-termux-bootstrap`) in `~/.local/bin`, which is why some names resolve and `termux-style` does not.

## Set up a phone from nothing

Install Termux, Termux:Boot and Termux:Widget from one source (F-Droid or the Termux GitHub releases; they must share a signing key), and connect Tailscale. Then in Termux:

```
pkg install -y git
git clone --depth 1 https://github.com/BlackNBrownStudios/.dotfiles ~/.dotfiles
~/.dotfiles/.local/bin/termux-fleet-onboard
```

`termux-fleet-onboard` first runs `pkg upgrade` and enrolls the fleet heartbeat, which is not optional: have the fleet board URL (or set `FLEET_GATUS`), a kebab-case phone name matching the gatus-fleet config, and the shared fleet token ready, or it stops. Then it asks y/N for each of: sshd on port 8022 (paste the workstation's `~/.ssh/id_ed25519.pub` when asked), notes on the phone (`notes-phone-setup`, troubleshooting in `.local/src/git/NOTES_SYNC_SETUP.md`), the terminal profile (`termux-style`), and the fleet lease shortcuts (`termux-bins termux-lease`, then `~/.local/bin/termux-lease install`, [below](#the-fleet-lease-from-the-phone)). <!-- skill-drift: ignore (paths on the phone only) -->

## Update the phone

```
git -C ~/.dotfiles pull
~/.dotfiles/.local/bin/termux-style
pkg upgrade
~/.dotfiles/.local/bin/termux-bins
~/.local/bin/termux-lease install   # on the phone (skill-drift: ignore)
```

The last line rewrites the lease shortcuts. A phone whose shortcuts predate the Rust `termux-lease` (ar-12236) needs it once: its old shortcuts run the deleted clone script.

`termux-style` copies `.termux/termux.properties` and `colors.properties` into `~/.termux` and reloads Termux. It copies because Termux 0.119 and later ignores a `termux.properties` that is a symlink, so after every `git pull` re-run `termux-style`; a file there that is not the copy it last installed (a hand-rolled file, an edit in place, someone else's link) is kept as `<name>.bak.<stamp>`. <!-- skill-drift: ignore -->

## The extra-keys row

The keys and what each sends are in `.termux/termux.properties`, with a comment per custom key. A key with a second action takes it on a swipe up: press the key, slide the finger up, let go; the second label (`SES` on C-b, `C-u` on UP, `C-d` on DOWN) shows only while sliding. CPY opens tmux copy mode, where those two swipes scroll half a page. NTS opens today's daily note on the workstation's hub (Prefix+C-n); the notes icon on the home screen resumes the hub as you left it. There is no `-` or `/` key; type them on the soft keyboard. Volume-Up + Q hides the row when a hardware keyboard is attached.

Before landing an edit to the profile, `tests/unit/termux_profile.bats` loads it the way Termux does: a property Termux does not read, a value out of range, an unknown key name or an extra-keys row that does not parse fails it. On the phone each of those is silent: Termux skips the property or shows the stock row.

## The fleet lease from the phone

Two Termux:Widget shortcuts reach the fleet lease when no desk is at hand. `lease-status` shows who holds it (`fleet-lease status`). `lease-pin` moves it (`fleet-lease pin <host>`), and it is meant for emergencies: the lease stays where it is pinned until the human moves it (`docs/operations/fleet-failover.md`). The phone has no store, so each shortcut sshes to the first host on its list that answers and runs `fleet-lease` there. A host that does not answer within 6 s is skipped, and the output names the host that answered. A connection that dies midway drops within about 12 s, and a remote `fleet-lease` run is stopped after 120 s, so a shortcut never hangs.

`termux-lease` is a Rust binary (the fleet crate's `termux_lease`) that `termux-bins` builds for the phone. `termux-fleet-onboard` offers the shortcuts. To install them later:

```
~/.dotfiles/.local/bin/termux-bins termux-lease
~/.local/bin/termux-lease install   # on the phone (skill-drift: ignore)
```

`termux-bins` asks for the ssh destinations to try, in order, when it has none: the workstation, then razer-laptop. They are kept in `~/.config/termux-lease/hosts`, one a line; `termux-bins --hosts` changes them. Each host must accept this phone's key (`~/.ssh/id_ed25519.pub` in its `authorized_keys`). `install` writes `~/.shortcuts/lease-status` and `~/.shortcuts/lease-pin`, each running `~/.local/bin/termux-lease`, so a `termux-bins` fetch updates them. <!-- skill-drift: ignore (paths on the phone only) -->

`lease-pin` lists the hosts from `fleet-lease homes`, plus `o` to type another name. After a y/N it runs `fleet-lease pin`, then shows the new status. `fleet-lease pin` applies its own refusals (a host with no lease-ready record, or one that never holds the lease) and says which one. The agent-session refusal does not apply here, because the phone is the human's.

## Rust binaries on the phone

The phone builds no Rust. `~/.dotfiles/.local/bin/termux-bins` asks a fleet machine to build each binary in `.config/termux-bins/bins` for it and installs it into `~/.local/bin` (run `~/.local/bin/notes`, or add that directory to PATH). The hosts are the ones in `~/.config/termux-lease/hosts` (it asks for them on its first run, or with `--hosts`), tried in order over ssh on the tailnet; the first that answers builds. Nothing is published and the work machine gets none (ask YkJmXd, 2026-12-29). `termux-bins notes` fetches one. Notes sync needs `agent-core`: the notes store's merge drivers (`store-sync --store notes merge-board`, `merge-note` and the rest) run in it, and `store-sync` uses `~/.local/bin/agent-core` on the phone, so run `termux-bins agent-core` after a pull that changes them. <!-- skill-drift: ignore (paths on the phone only) -->

The host builds a static `aarch64-unknown-linux-musl` binary in its own `~/.dotfiles` (main), linked by `rust-lld`, so it needs only rustup, which adds the target on first use. The phone runs the binary's `--version` before it replaces the old one, so a build that does not run on Android never lands. A cold build took 1m27s on the workstation (2026-12-29); an unchanged tree rebuilds nothing. To put another binary on the phone, add its `<crate dir> <bin>` line to `.config/termux-bins/bins`.

## Reach the phone from the workstation

`ssh -p 8022 <phone tailnet IP>` (`tailscale status` lists it). The phone must run `sshd` (Termux:Boot starts it at boot through `~/.termux/boot/start-sshd.sh`) and hold the workstation key in `~/.ssh/authorized_keys`. <!-- skill-drift: ignore -->

## Troubleshooting

| Symptom | Cause | Fix |
|---|---|---|
| `termux-style: command not found`, `pkg` cannot find it | It is a script in this repo that stow never puts on the phone PATH | Clone the repo, then run `~/.dotfiles/.local/bin/termux-style` |
| The row still shows HOME, END, PGUP, PGDN | Stock Termux keys: `termux-style` never ran on this install | Run the update steps above |
| No C-b or CPY key, nothing on swipe up | Same: the repo row is not loaded | Run the update steps above |
| `termux-style` ran but the row is stock; `ls -l ~/.termux` shows `termux.properties ->` a link | Termux 0.119 and later reads `termux.properties` only as a regular file and silently ignores a symlink; `termux-style` linked it before ar-7771 | Pull, then run `~/.dotfiles/.local/bin/termux-style`: it replaces the link with a copy <!-- skill-drift: ignore --> |
| A notes sync never merges or never commits, `sync.log` says `ERROR: no agent-core at ...`, `not merged` or `ERROR: could not commit` | The notes merge drivers and the commit's staging (`store-sync stage`, ar-13009) run in the Rust `agent-core`, and this phone never fetched it or has one older than the verb | `git -C ~/.dotfiles pull && ~/.dotfiles/.local/bin/termux-bins agent-core`, then sync again |
| ssh to port 8022 refused | `sshd` not running (Termux killed, or Termux:Boot missing) | `sshd` on the phone; install Termux:Boot from the same source as Termux |
| ssh says `Permission denied (publickey...)` | The workstation key is not in `~/.ssh/authorized_keys`, usually after a reinstall (Tailscale then lists the phone again with a `-1` suffix and the old name goes offline) | On the phone, add only the workstation key, once: `mkdir -p ~/.ssh && ssh <workstation> cat .ssh/id_ed25519.pub >> ~/.ssh/authorized_keys && chmod 600 ~/.ssh/authorized_keys` (the same ssh you use to reach tmux) |
| `lease-status` says `no host answered (...)` | The phone is off the tailnet, or every host on the list is asleep or off | Connect Tailscale. Then check `ssh <host> true` for each host on it, and add a host that is up with `~/.dotfiles/.local/bin/termux-bins --hosts` |
| `lease-status` skips a host that is up | That host refuses the phone's key: the shortcut uses BatchMode, so it never asks for a password | Add the phone's `~/.ssh/id_ed25519.pub` to `~/.ssh/authorized_keys` on that host |
| No `lease-status` in the Termux:Widget list | The shortcuts were never installed on this Termux, or the widget has not reloaded | `git -C ~/.dotfiles pull && ~/.dotfiles/.local/bin/termux-bins termux-lease && ~/.local/bin/termux-lease install`, then refresh the widget <!-- skill-drift: ignore (paths on the phone only) --> |
| `lease-status` says `No such file or directory` | The shortcuts predate the Rust `termux-lease` (ar-12236) and still run the deleted clone script | `git -C ~/.dotfiles pull && ~/.dotfiles/.local/bin/termux-bins termux-lease && ~/.local/bin/termux-lease install` <!-- skill-drift: ignore (paths on the phone only) --> |
| `lease-status` or `termux-bins` says `no host list` | No host list on this phone yet, and `termux-bins` ran with no terminal to ask on | `~/.dotfiles/.local/bin/termux-bins --hosts` from a Termux shell |
| `termux-bins` says `building notes on <host> exited 1` | The host's build failed: no rustup there, or its `~/.dotfiles` does not build | On the host, run the command from the ssh log by hand: `cd ~/.dotfiles/.local/src/notes-cli && cargo build --release --target aarch64-unknown-linux-musl --bin notes` (with `CARGO_TARGET_AARCH64_UNKNOWN_LINUX_MUSL_LINKER=rust-lld`) |
| `termux-bins` says `did not run here; the old one stays` | The binary built but Android would not run it | Report it with the host and the binary; the old `~/.local/bin/<bin>` is unchanged |
| `notes: command not found` after `termux-bins` | Termux's PATH has no `~/.local/bin` | Run `~/.local/bin/notes`, or add `export PATH="$HOME/.local/bin:$PATH"` to `~/.bashrc` |

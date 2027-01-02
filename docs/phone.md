# phone: Termux on the Android phone

The phone is a thin client: Termux, ssh over the tailnet into the workstation's tmux. Stow never runs on the phone, so the repo's scripts are not on its PATH: run them from the clone by full path, `~/.dotfiles/.local/bin/<name>`. Its Rust tools (`phone-setup`, `notes`, `termux-lease`, `store-sync`) are built for it by a fleet host and sit in `~/.local/bin`; onboarding also drops a few helpers there (`notes-bootstrap`, `notes-termux-bootstrap`), which is why some names resolve and `termux-style` does not.

## Set up a phone from nothing

Install Termux, Termux:Boot and Termux:Widget from one source (F-Droid or the Termux GitHub releases; they must share a signing key), and connect Tailscale. The host you ssh to needs a clone at `~/.dotfiles` with rustup. In Termux, make this phone's key:

```
pkg install -y openssh
ssh-keygen -t ed25519 -N '' -f ~/.ssh/id_ed25519   # answer n if it asks to overwrite
cat ~/.ssh/id_ed25519.pub
```

Add the line it prints to `~/.ssh/authorized_keys` on the host, from a machine that already reaches it. The key has no passphrase because the lease shortcuts cannot ask for one. Then [fetch the binaries](#rust-binaries-on-the-phone) and run `~/.local/bin/phone-setup`. <!-- skill-drift: ignore (paths on the phone only) -->

`phone-setup` runs `pkg upgrade`, installs git, curl, openssh, cronie and termux-services, and prints the fleet check-in lines, which are not optional: the workstation's `agent-core fleet-pulse enroll --os termux --name <phone> --group android --out phone-curl.conf` writes the phone's config (a kebab-case name matching the gatus-fleet config), and you copy it to `~/.config/fleet-pulse/curl.conf` here. Then it asks y/N for each of: sshd on port 8022 (paste the workstation's `~/.ssh/id_ed25519.pub` when asked), notes on the phone (`notes-phone-setup`, troubleshooting in `.local/src/git/NOTES_SYNC_SETUP.md`), the terminal profile (`termux-style`, which needs the clone: `git clone --depth 1 https://github.com/BlackNBrownStudios/.dotfiles ~/.dotfiles`), and the fleet lease shortcuts ([below](#the-fleet-lease-from-the-phone)). <!-- skill-drift: ignore (paths on the phone only) -->

## Update the phone

[Fetch the binaries](#rust-binaries-on-the-phone), then:

```
~/.local/bin/termux-lease install   # on the phone (skill-drift: ignore)
git -C ~/.dotfiles pull && ~/.dotfiles/.local/bin/termux-style
pkg upgrade
```

The first line rewrites the lease shortcuts. A phone whose shortcuts predate the Rust `termux-lease` (ar-12236) needs it once: its old shortcuts run the deleted clone script. The last two lines need the clone.

`termux-style` copies `.termux/termux.properties` and `colors.properties` into `~/.termux` and reloads Termux. It copies because Termux 0.119 and later ignores a `termux.properties` that is a symlink, so after every `git pull` re-run `termux-style`; a file there that is not the copy it last installed (a hand-rolled file, an edit in place, someone else's link) is kept as `<name>.bak.<stamp>`. <!-- skill-drift: ignore -->

## The extra-keys row

The keys and what each sends are in `.termux/termux.properties`, with a comment per custom key. A key with a second action takes it on a swipe up: press the key, slide the finger up, let go; the second label (`SES` on C-b, `C-u` on UP, `C-d` on DOWN) shows only while sliding. CPY opens tmux copy mode, where those two swipes scroll half a page. NTS opens today's daily note on the workstation's hub (Prefix+C-n); the notes icon on the home screen resumes the hub as you left it. There is no `-` or `/` key; type them on the soft keyboard. Volume-Up + Q hides the row when a hardware keyboard is attached.

Before landing an edit to the profile, `tests/unit/termux_profile.bats` loads it the way Termux does: a property Termux does not read, a value out of range, an unknown key name or an extra-keys row that does not parse fails it. On the phone each of those is silent: Termux skips the property or shows the stock row.

## The fleet lease from the phone

Two Termux:Widget shortcuts reach the fleet lease when no desk is at hand. `lease-status` shows who holds it (`fleet-lease status`). `lease-pin` moves it (`fleet-lease pin <host>`), and it is meant for emergencies: the lease stays where it is pinned until the human moves it (`docs/operations/fleet-failover.md`). The phone has no store, so each shortcut sshes to the first host on its list that answers and runs `fleet-lease` there. A host that does not answer within 6 s is skipped, and the output names the host that answered. A connection that dies midway drops within about 12 s, and a remote `fleet-lease` run is stopped after 120 s, so a shortcut never hangs.

`termux-lease` is a Rust binary (the fleet crate's `termux_lease`) that `phone-bins` builds for the phone. `phone-setup` offers the shortcuts. To install them later, with the binaries fetched as above:

```
~/.local/bin/phone-setup            # answer n to all but the lease shortcuts
~/.local/bin/termux-lease install   # on the phone (skill-drift: ignore)
```

`phone-setup` asks for the ssh destinations to try, in order, when there is no list: the workstation, then razer-laptop. They are kept in `~/.config/termux-lease/hosts`, one a line; edit the file to change them. Each host must accept this phone's key (`~/.ssh/id_ed25519.pub` in its `authorized_keys`). `install` writes `~/.shortcuts/lease-status` and `~/.shortcuts/lease-pin`, each running `~/.local/bin/termux-lease`, so a `phone-bins` fetch updates them. <!-- skill-drift: ignore (paths on the phone only) -->

`lease-pin` lists the hosts from `fleet-lease homes`, plus `o` to type another name. After a y/N it runs `fleet-lease pin`, then shows the new status. `fleet-lease pin` applies its own refusals (a host with no lease-ready record, or one that never holds the lease) and says which one. The agent-session refusal does not apply here, because the phone is the human's.

## Rust binaries on the phone

The phone builds no Rust. `phone-bins [<bin>...]` runs on a fleet host and writes the phone's binaries as a tar on stdout, with cargo's output on stderr. To fetch them, on the phone:

```
new=~/.local/bin/.new; rm -rf $new; mkdir -p $new
ssh <host> '~/.local/bin/phone-bins' | tar -x -C $new &&
  for b in $new/*; do $b --version && mv -f $b ~/.local/bin/; done
```

A stream that breaks off moves nothing, and a binary that does not run here stays in `.new`, so the working one is kept.

- It builds each binary in `.config/phone-bins/bins` (`<crate dir under .local/src> <bin>` a line; all of them by default) as a static `aarch64-unknown-linux-musl` binary in the host's `~/.dotfiles`, whatever that clone has checked out. `rust-lld` links it, so the host needs only rustup, which adds the target on first use.
- Name bins after `phone-bins`, inside the quotes, to fetch only those. The host is any fleet machine the phone's key opens (try the workstation, then razer-laptop).
- Nothing is published and the work machine gets none (ask YkJmXd, 2026-12-29). A cold build took 1m27s on the workstation (2026-12-29); an unchanged tree rebuilds nothing.
- To put another binary on the phone, add its line to the bins file. Notes sync needs `store-sync` (listed) and `agent-core`, whose merge drivers the notes store runs: add `fleet agent-core` to the list if a phone lacks it. <!-- skill-drift: ignore (paths on the phone only) -->

## Reach the phone from the workstation

`ssh -p 8022 <phone tailnet IP>` (`tailscale status` lists it). The phone must run `sshd` (Termux:Boot starts it at boot through `~/.termux/boot/sshd`) and hold the workstation key in `~/.ssh/authorized_keys`. <!-- skill-drift: ignore -->

## Troubleshooting

| Symptom | Cause | Fix |
|---|---|---|
| `termux-style: command not found`, `pkg` cannot find it | It is a script in this repo that stow never puts on the phone PATH | Clone the repo, then run `~/.dotfiles/.local/bin/termux-style` |
| The row still shows HOME, END, PGUP, PGDN | Stock Termux keys: `termux-style` never ran on this install | Run the update steps above |
| No C-b or CPY key, nothing on swipe up | Same: the repo row is not loaded | Run the update steps above |
| `termux-style` ran but the row is stock; `ls -l ~/.termux` shows `termux.properties ->` a link | Termux 0.119 and later reads `termux.properties` only as a regular file and silently ignores a symlink; `termux-style` linked it before ar-7771 | Pull, then run `~/.dotfiles/.local/bin/termux-style`: it replaces the link with a copy <!-- skill-drift: ignore --> |
| `notes-sync` fails with `store-sync: No such file or directory` or `store-sync: not found` | notes-sync is the Rust `store-sync` (ar-11855), and this phone was set up before it: its `notes-sync` still runs the deleted bash script | `git -C ~/.dotfiles pull && ~/.dotfiles/.local/bin/notes-phone-setup`, which rewrites `notes-sync` (then fetch `store-sync` with `phone-bins` if it says so), then sync again |
| ssh to port 8022 refused | `sshd` not running (Termux killed, or Termux:Boot missing) | `sshd` on the phone; install Termux:Boot from the same source as Termux |
| ssh says `Permission denied (publickey...)` | The workstation key is not in `~/.ssh/authorized_keys`, usually after a reinstall (Tailscale then lists the phone again with a `-1` suffix and the old name goes offline) | On the phone, add only the workstation key, once: `mkdir -p ~/.ssh && ssh <workstation> cat .ssh/id_ed25519.pub >> ~/.ssh/authorized_keys && chmod 600 ~/.ssh/authorized_keys` (the same ssh you use to reach tmux) |
| `lease-status` says `no host answered (...)` | The phone is off the tailnet, or every host on the list is asleep or off | Connect Tailscale. Then check `ssh <host> true` for each host on it, and add a host that is up to `~/.config/termux-lease/hosts` |
| `lease-status` skips a host that is up | That host refuses the phone's key: the shortcut uses BatchMode, so it never asks for a password | Add the phone's `~/.ssh/id_ed25519.pub` to `~/.ssh/authorized_keys` on that host |
| No `lease-status` in the Termux:Widget list | The shortcuts were never installed on this Termux, or the widget has not reloaded | [Fetch](#rust-binaries-on-the-phone) `termux-lease`, then run `~/.local/bin/termux-lease install`, then refresh the widget <!-- skill-drift: ignore (paths on the phone only) --> |
| `lease-status` says `No such file or directory` | The shortcuts predate the Rust `termux-lease` (ar-12236) and still run the deleted clone script | [Fetch](#rust-binaries-on-the-phone) `termux-lease`, then run `~/.local/bin/termux-lease install` <!-- skill-drift: ignore (paths on the phone only) --> |
| `lease-status` says `no host list` | No host list on this phone yet | Run `~/.local/bin/phone-setup` and take the lease shortcuts, or write `~/.config/termux-lease/hosts` by hand, one ssh destination a line |
| `phone-bins` says `building notes exited 1` | The host's build failed: no rustup there, or its `~/.dotfiles` does not build | On the host, run by hand: `cd ~/.dotfiles/.local/src/notes-cli && cargo build --release --target aarch64-unknown-linux-musl --bin notes` (with `CARGO_TARGET_AARCH64_UNKNOWN_LINUX_MUSL_LINKER=rust-lld`) |
| `termux-lease` or another fetched binary says `Exec format error` or will not start | The binary built but Android would not run it | The fetch leaves it in `~/.local/bin/.new` and keeps the old one. Report it with the host and the binary |
| `notes: command not found` after `phone-bins` | Termux's PATH has no `~/.local/bin` | Run `~/.local/bin/notes`, or add `export PATH="$HOME/.local/bin:$PATH"` to `~/.bashrc` |

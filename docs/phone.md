# phone: Termux on the Android phone

The phone is a thin client: Termux, ssh over the tailnet into the workstation's tmux. Nothing from this repo reaches it by stow (`.stow-local-ignore` holds `.termux` back), so every script here runs on the phone by its full path, `~/.dotfiles/.local/bin/<name>`.

## Set up a phone from nothing

Install Termux, Termux:Boot and Termux:Widget from one source (F-Droid or the Termux GitHub releases; they must share a signing key), and connect Tailscale. Then in Termux:

```
pkg install -y git
git clone --depth 1 https://github.com/Kblack0610/.dotfiles ~/.dotfiles
~/.dotfiles/.local/bin/termux-fleet-onboard
```

`termux-fleet-onboard` asks before each of its four parts: the fleet heartbeat, sshd on port 8022, notes on the phone (`notes-phone-setup`, troubleshooting in `.local/src/git/NOTES_SYNC_SETUP.md`), and the terminal profile (`termux-style`).

## Update the phone

```
git -C ~/.dotfiles pull
~/.dotfiles/.local/bin/termux-style
termux-reload-settings
pkg upgrade
```

`termux-style` links `.termux/termux.properties` and `colors.properties` into `~/.termux`, so after the first run a pull plus `termux-reload-settings` is enough.

## The extra-keys row

Defined in `.termux/termux.properties`. A swipe up means: press the key, slide the finger up, let go; the second label shows only while sliding.

| Key | Tap | Swipe up |
|---|---|---|
| SES | Ctrl-b g, the agent panel | Ctrl-b G, the next session that needs you |

The rest are plain keys (ESC, CTRL, ALT, TAB, `-`, `/`, the arrows). Volume-Up + Q hides the row when a hardware keyboard is attached.

## Reach the phone from the workstation

`ssh -p 8022 <phone tailnet IP>` (`tailscale status` lists it). The phone must run `sshd` (Termux:Boot starts it at boot through `~/.termux/boot/start-sshd.sh`) and hold the workstation key in `~/.ssh/authorized_keys`.

## Troubleshooting

| Symptom | Cause | Fix |
|---|---|---|
| `termux-style: command not found`, `pkg` cannot find it | It is a script in this repo that stow never puts on the phone PATH | Clone the repo, then run `~/.dotfiles/.local/bin/termux-style` |
| The row still shows HOME, END, PGUP, PGDN | Stock Termux keys: `termux-style` never ran on this install | Run the update steps above |
| No SES key, nothing on swipe up | Same: the repo row is not loaded | Run the update steps above |
| ssh to port 8022 refused | `sshd` not running (Termux killed, or Termux:Boot missing) | `sshd` on the phone; install Termux:Boot from the same source as Termux |
| ssh says `Permission denied (publickey...)` | The workstation key is not in `~/.ssh/authorized_keys`, usually after a reinstall (Tailscale then lists the phone again with a `-1` suffix and the old name goes offline) | On the phone: `mkdir -p ~/.ssh && curl -fsSL https://github.com/Kblack0610.keys >> ~/.ssh/authorized_keys && chmod 600 ~/.ssh/authorized_keys` |

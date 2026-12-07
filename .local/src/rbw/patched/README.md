# rbw 1.15.0, patched

Vaultwarden 1.37.4 and later reject a new or changed cipher that has no `encryptedFor` field, and rbw 1.15.0 does not send it. So `rbw add`, `rbw edit` and `rbw generate <name>` fail with HTTP 422 ("missing field encryptedFor" in the Vaultwarden log) since home-config #2078 moved our Vaultwarden to 1.37.5 on 2026-12-05. Reads (`rbw get`, `rbw sync`) are unaffected. Upstream issue: https://github.com/doy/rbw/issues/385.

`encrypted-for.patch` is upstream PR https://github.com/doy/rbw/pull/386 (commit d65cba5c03) unchanged. The agent stores the account's user id at sync and the CLI sends it as `encryptedFor` on create and update.

## Install

```bash
cd ~/.dotfiles/.local/src/rbw/patched
mkdir -p ~/.cache/rbw-pkg/{build,src,pkg}
BUILDDIR=~/.cache/rbw-pkg/build PKGDEST=~/.cache/rbw-pkg/pkg SRCDEST=~/.cache/rbw-pkg/src makepkg -fs
sudo pacman -U ~/.cache/rbw-pkg/pkg/rbw-1.15.0-2.2-x86_64.pkg.tar.zst
rbw stop-agent && rbw unlock && rbw sync
```

`install_arch.sh` (`setup_rbw`) runs the build and install. A running `rbw-agent` keeps the old binary and drops the user id from the db on its next sync, so stop it once after installing (the installer does); the next `rbw unlock` starts the patched one. The installer skips the build when `pacman -Q rbw` is already 1.15.0-2.2 or newer (`vercmp`).

## Troubleshooting

| Symptom | Cause | Fix |
|---|---|---|
| `rbw add` or `rbw edit` fails with 422, or exits 0 and the entry is missing after `rbw sync` | the unpatched 1.15.0 (`pacman -Q rbw` is not `1.15.0-2.2`), or the old agent still running | install as above, then `rbw stop-agent && rbw unlock` |
| `user id is missing from the db, please run rbw sync first` | the old agent synced last | `rbw stop-agent && rbw unlock && rbw sync` |

## Delete this directory when

A tagged rbw release contains PR #386 (1.15.1 or later). Then drop `install_rbw_patched` from `install_arch.sh`. Until then a repo package newer than 1.15.0-2.2 that is still 1.15.0 replaces this one on `pacman -Syu` and does not carry the fix: check `pacman -Q rbw` after an upgrade.

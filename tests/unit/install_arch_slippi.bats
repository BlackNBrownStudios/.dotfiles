#!/usr/bin/env bats
# install_arch.sh: setup_slippi keeps only a download that matches its pinned digest, leaves an
# AppImage already there alone (the launcher updates itself), and stops when a package is missing.
# pacman, sudo and curl are stubs: nothing is installed or downloaded.

setup() {
  load '../vendor/bats-support/load'
  load '../vendor/bats-assert/load'
  load '../helpers/sandbox'
  sandbox_init
  [ "$HOME" != "$(getent passwd "$(id -u)" | cut -d: -f6)" ]
  source "$REPO_ROOT/.local/src/installation_scripts/linux/install_arch.sh"
  unset INSTALL_ONLY INSTALL_WITH INSTALL_WITHOUT INSTALL_MODE INSTALL_SKIP_STEPS
  CALLS="$BATS_TEST_TMPDIR/calls"
  APP="$HOME/Applications/Slippi-Launcher.AppImage"
  ICON="$HOME/.local/share/icons/hicolor/512x512/apps/slippi-launcher.png"
  # The release: a script that extracts one icon, as --appimage-extract does.
  cat >"$BATS_TEST_TMPDIR/release" <<'SH'
#!/bin/sh
[ "$1" = --appimage-extract ] || exit 9
d=squashfs-root/usr/share/icons/hicolor/512x512/apps
mkdir -p "$d" && echo icon >"$d/slippi-launcher.png"
SH
  SLIPPI_SHA256=$(sha256sum "$BATS_TEST_TMPDIR/release" | cut -d' ' -f1)
  cat >"$SANDBOX/bin/curl" <<SH
#!/bin/sh
echo "curl \$*" >>"$CALLS"
while [ \$# -gt 0 ]; do [ "\$1" = -o ] && cp "$BATS_TEST_TMPDIR/release" "\$2"; shift; done
SH
  # pacman: every package is there, except the one named in no-package.
  cat >"$SANDBOX/bin/pacman" <<SH
#!/bin/sh
echo "pacman \$*" >>"$CALLS"
[ "\$1" = -Q ] || exit 1
shift
for p; do ! grep -qxs "\$p" "$BATS_TEST_TMPDIR/no-package" || exit 1; done
SH
  printf '#!/bin/sh\nexec "$@"\n' >"$SANDBOX/bin/sudo"
  chmod +x "$SANDBOX/bin/"{curl,pacman,sudo}
  PATH="$SANDBOX/bin:$PATH"
}

@test "setup_slippi installs a runnable AppImage and its menu icon" {
  run setup_slippi
  assert_success
  assert_output --partial "Slippi ready"
  [ -x "$APP" ]
  [ -f "$ICON" ]
}

@test "a download that does not match the pinned digest is removed and fails" {
  SLIPPI_SHA256=$(printf '0%.0s' {1..64})
  run setup_slippi
  assert_failure
  assert_output --partial "Checksum mismatch"
  refute_output --partial "Slippi ready"
  [ ! -e "$APP" ]
  [ ! -e "$APP.part" ]
}

@test "an AppImage already there is kept, whatever its version" {
  mkdir -p "${APP%/*}"
  { cat "$BATS_TEST_TMPDIR/release"; echo '# updated by the launcher'; } >"$APP"
  run setup_slippi
  assert_success
  grep -q 'updated by the launcher' "$APP"
  run grep '^curl' "$CALLS"
  assert_failure
}

@test "a missing adapter rule package stops the setup before any download" {
  echo steam-devices >"$BATS_TEST_TMPDIR/no-package"
  run setup_slippi
  assert_failure
  assert_output --partial "Slippi not set up"
  [ ! -e "$APP" ]
}

@test "slippi is opt-in on Arch" {
  INSTALL_MODE=dry-run run run_install
  assert_success
  refute_output --partial setup_slippi
  INSTALL_MODE=dry-run INSTALL_ONLY=slippi run run_install
  assert_success
  assert_line --regexp '^ +slippi +setup_slippi$'
}

@test "the menu entry starts the AppImage the module installs, and hides without it" {
  local entry="$REPO_ROOT/.local/share/applications/slippi-launcher.desktop"
  grep -qx "TryExec=/home/kblack0610${APP#"$HOME"}" "$entry"
  grep -qx "Exec=/home/kblack0610${APP#"$HOME"} %U" "$entry"
}

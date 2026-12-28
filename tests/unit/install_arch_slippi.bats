#!/usr/bin/env bats
# install_arch.sh: setup_slippi installs the GameCube adapter rule and the Slippi AppImage,
# and refuses a download whose digest is wrong. sudo, pacman and curl are stubs, and the
# AppImage is a script that "extracts" a menu entry: nothing on the machine is touched.

setup() {
  load '../vendor/bats-support/load'
  load '../vendor/bats-assert/load'
  load '../helpers/sandbox'
  sandbox_init
  source "$REPO_ROOT/.local/src/installation_scripts/linux/install_arch.sh"
  unset INSTALL_ONLY INSTALL_WITH INSTALL_WITHOUT INSTALL_MODE
  export HOME="$BATS_TEST_TMPDIR/home" CALLS="$BATS_TEST_TMPDIR/calls" FAKE="$BATS_TEST_TMPDIR/fake"
  mkdir -p "$HOME" "$FAKE"
  : >"$CALLS"
  APP="$HOME/Applications/Slippi-Launcher.AppImage"
  ENTRY="$HOME/.local/share/applications/slippi-launcher.desktop"

  cat >"$FAKE/app" <<'APP'
#!/bin/sh
icons=squashfs-root/usr/share/icons/hicolor/256x256/apps
mkdir -p "$icons" && echo png >"$icons/slippi-launcher.png"
printf '[Desktop Entry]\nExec=AppRun --no-sandbox %%U\n' >squashfs-root/slippi-launcher.desktop
APP
  release "$(sha256sum "$FAKE/app" | cut -d' ' -f1)"

  # Every package is installed, except the one a test names in $FAKE/missing.
  printf '#!/bin/sh\n[ ! -e "$FAKE/missing" ] || [ "$2" != "$(cat "$FAKE/missing")" ]\n' >"$SANDBOX/bin/pacman"
  printf '#!/bin/sh\necho "sudo $*" >>"$CALLS"\n' >"$SANDBOX/bin/sudo"
  cat >"$SANDBOX/bin/curl" <<'CURL'
#!/bin/sh
echo "curl $*" >>"$CALLS"
case "$*" in
  *api.github.com*) cat "$FAKE/release.json" ;;
  *) cp "$FAKE/app" "$3" ;;
esac
CURL
  chmod +x "$SANDBOX/bin/pacman" "$SANDBOX/bin/sudo" "$SANDBOX/bin/curl"
  PATH="$SANDBOX/bin:$PATH"
}

# The latest release as GitHub's API answers it, with the AppImage's digest set to $1.
release() {
  printf '{"assets":[{"name":"S.dmg","browser_download_url":"https://x/S.dmg","digest":"sha256:0"},{"name":"S-x86_64.AppImage","browser_download_url":"https://x/S.AppImage","digest":"sha256:%s"}]}' "$1" >"$FAKE/release.json"
}

@test "setup_slippi installs the adapter rule, then the launcher and a menu entry that starts it" {
  run setup_slippi
  assert_success
  run cat "$CALLS"
  assert_line --regexp '^sudo install -Dm644 .*/etc/udev/rules.d/51-gcadapter.rules /etc/udev/rules.d/51-gcadapter.rules$'
  assert_line "sudo udevadm control --reload-rules"
  [ -x "$APP" ]
  run cat "$ENTRY"
  assert_line "Exec=$APP %U"
  [ -f "$HOME/.local/share/icons/hicolor/256x256/apps/slippi-launcher.png" ]
}

@test "a download that does not match the published digest is not installed" {
  release "$(printf 'other' | sha256sum | cut -d' ' -f1)"
  run setup_slippi
  assert_failure
  [ ! -e "$APP" ]
  [ ! -e "$ENTRY" ]
}

@test "an installed launcher is left alone" {
  mkdir -p "${APP%/*}"
  printf 'mine' >"$APP"
  chmod +x "$APP"
  run setup_slippi
  assert_success
  [ "$(cat "$APP")" = mine ]
  run cat "$CALLS"
  refute_line --partial "curl"
}

@test "the rule file the installer copies names the adapter and the uaccess tag" {
  run cat "$REPO_ROOT/etc/udev/rules.d/51-gcadapter.rules"
  assert_line --regexp '^SUBSYSTEM=="usb".*idVendor\}=="057e".*idProduct\}=="0337".*TAG\+="uaccess"$'
}

@test "a package that did not install stops the setup and is named" {
  echo fuse2 >"$FAKE/missing"
  run setup_slippi
  assert_failure
  assert_output --partial "missing: fuse2"
  [ ! -e "$APP" ]
}

@test "slippi is the last step, so its failed download ends no other step" {
  INSTALL_WITH=slippi INSTALL_MODE=dry-run run install_all
  assert_success
  assert_line --index -1 --regexp '^ +slippi +setup_slippi$'
}

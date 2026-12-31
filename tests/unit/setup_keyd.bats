#!/usr/bin/env bats
# base_functions.sh: setup_keyd installs the keyd config and the drop-in that restarts keyd after a
# crash, since the packaged unit has none (hc-2492). sudo and keyd are stubs that record their calls.

setup() {
  load '../vendor/bats-support/load'
  load '../vendor/bats-assert/load'
  load '../helpers/sandbox'
  sandbox_init
  source "$REPO_ROOT/.local/src/installation_scripts/base_functions.sh"
  ln -s "$REPO_ROOT" "$HOME/.dotfiles"
  printf '#!/bin/sh\necho "$*" >>"%s/sudo-calls"\n' "$BATS_TEST_TMPDIR" >"$SANDBOX/bin/sudo"
  printf '#!/bin/sh\nexit 0\n' >"$SANDBOX/bin/keyd"
  chmod +x "$SANDBOX/bin/sudo" "$SANDBOX/bin/keyd"
  PATH="$SANDBOX/bin:$PATH"
  PKG_INSTALL=
}

@test "setup_keyd installs the restart drop-in and reloads systemd before enabling keyd" {
  run setup_keyd
  assert_success
  run cat "$BATS_TEST_TMPDIR/sudo-calls"
  assert_line --index 1 "install -Dm644 $HOME/.dotfiles/.config/keyd/restart.conf /etc/systemd/system/keyd.service.d/restart.conf"
  assert_line --index 2 "systemctl daemon-reload"
  assert_line --index 3 "systemctl enable --now keyd"
}

@test "the drop-in restarts keyd when it fails" {
  run grep -x 'Restart=on-failure' "$REPO_ROOT/.config/keyd/restart.conf"
  assert_success
}

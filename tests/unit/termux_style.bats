#!/usr/bin/env bats
# termux-style copies the profile into ~/.termux, never links it: Termux 0.119 and later ignores a
# termux.properties that is a symlink (ar-7771).

setup() {
  load '../vendor/bats-support/load'
  load '../vendor/bats-assert/load'
  ROOT="$(cd "$BATS_TEST_DIRNAME/../.." && pwd)"
  STUB="$BATS_TEST_TMPDIR/bin"
  mkdir -p "$STUB"
  printf '#!/bin/sh\nexit 0\n' > "$STUB/pkg"
  chmod +x "$STUB/pkg"
  export PATH="$STUB:$PATH" DOTFILES="$ROOT" TERMUX_CONFIG_DIR="$BATS_TEST_TMPDIR/termux"
}

style() { run bash "$ROOT/.local/bin/termux-style"; }

@test "a fresh phone gets regular files equal to the repo copies" {
  style
  assert_success
  for name in termux.properties colors.properties; do
    [ -f "$TERMUX_CONFIG_DIR/$name" ] && [ ! -L "$TERMUX_CONFIG_DIR/$name" ]
    cmp -s "$ROOT/.termux/$name" "$TERMUX_CONFIG_DIR/$name"
  done
}

@test "a link from an earlier run is replaced by a copy, with no backup" {
  mkdir -p "$TERMUX_CONFIG_DIR"
  ln -s "$ROOT/.termux/termux.properties" "$TERMUX_CONFIG_DIR/termux.properties"
  style
  assert_success
  [ ! -L "$TERMUX_CONFIG_DIR/termux.properties" ]
  cmp -s "$ROOT/.termux/termux.properties" "$TERMUX_CONFIG_DIR/termux.properties"
  run compgen -G "$TERMUX_CONFIG_DIR/*.bak.*"
  assert_failure
}

@test "a hand-rolled file is kept as a backup; an older copy is replaced without one" {
  mkdir -p "$TERMUX_CONFIG_DIR"
  echo 'extra-keys = []' > "$TERMUX_CONFIG_DIR/termux.properties"
  { head -n1 "$ROOT/.termux/colors.properties"; echo 'color0=#000000'; } > "$TERMUX_CONFIG_DIR/colors.properties"
  style
  assert_success
  run cat "$TERMUX_CONFIG_DIR"/termux.properties.bak.*
  assert_output 'extra-keys = []'
  run compgen -G "$TERMUX_CONFIG_DIR/colors.properties.bak.*"
  assert_failure
  cmp -s "$ROOT/.termux/colors.properties" "$TERMUX_CONFIG_DIR/colors.properties"
}

@test "a second run changes nothing" {
  style
  style
  assert_success
  assert_output --partial 'termux.properties: already current'
  run compgen -G "$TERMUX_CONFIG_DIR/*.bak.*"
  assert_failure
}

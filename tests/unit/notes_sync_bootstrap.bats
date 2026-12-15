#!/usr/bin/env bats
# notes-sync-bootstrap.sh (.local/src/git): points a notes clone's origin at the NAS, keeps any older
# origin as `backup`, and gives an https origin the file-based credential helper (ar-8996).

setup() {
  load '../vendor/bats-support/load'
  load '../vendor/bats-assert/load'
  NSB="$(cd "$BATS_TEST_DIRNAME/../.." && pwd -P)/.local/src/git/notes-sync-bootstrap.sh"
  export HOME="$BATS_TEST_TMPDIR/home"
  export GIT_CONFIG_NOSYSTEM=1
  export NOTES_DIR="$BATS_TEST_TMPDIR/notes"
  mkdir -p "$HOME"
  git init -q "$NOTES_DIR"
  NAS=ssh://u@nas.lan:2222/mnt/nas/notes.git
}

remote() { git -C "$NOTES_DIR" remote get-url "$1"; }

@test "no argument prints the usage and exits 1" {
  run "$NSB"
  assert_failure 1
  assert_output --partial 'notes-sync-bootstrap.sh <nas-remote-url> [github-backup-url]'
}

@test "a directory that is not a git repo is refused" {
  rm -rf "$NOTES_DIR/.git"
  run "$NSB" "$NAS"
  assert_failure 1
  assert_output --partial "ERROR: $NOTES_DIR is not a git repository"
}

@test "a fresh clone gets origin on the NAS and, when given, backup on the second url" {
  run "$NSB" "$NAS" git@github.com:me/notes.git
  assert_success
  assert_output --partial 'Configured notes remotes:'
  assert [ "$(remote origin)" = "$NAS" ]
  assert [ "$(remote backup)" = git@github.com:me/notes.git ]
}

@test "an older origin on another url is kept as backup when there is none" {
  git -C "$NOTES_DIR" remote add origin git@github.com:me/notes.git
  run "$NSB" "$NAS"
  assert_success
  assert_output --partial 'Renamed existing origin remote to backup'
  assert [ "$(remote origin)" = "$NAS" ]
  assert [ "$(remote backup)" = git@github.com:me/notes.git ]
}

@test "a second run with the same urls changes nothing" {
  "$NSB" "$NAS" git@github.com:me/notes.git
  run "$NSB" "$NAS" git@github.com:me/notes.git
  assert_success
  refute_output --partial 'Renamed'
  assert [ "$(git -C "$NOTES_DIR" remote | sort | tr '\n' ' ')" = 'backup origin ' ]
}

@test "an https origin gets the store credential helper on Linux, once" {
  [ "$(uname)" != Darwin ] || skip "macOS keeps the keychain helper"
  run "$NSB" https://forge.example/me/notes.git
  assert_success
  assert_output --partial "Enabled the file-based 'store' credential helper"
  run git -C "$NOTES_DIR" config --local --get-all credential.helper
  assert_output $'\nstore'
  run "$NSB" https://forge.example/me/notes.git
  refute_output --partial 'Enabled the file-based'
}

@test "an ssh origin leaves the credential helper alone" {
  run "$NSB" "$NAS"
  assert_success
  run git -C "$NOTES_DIR" config --local --get-all credential.helper
  assert_failure
}

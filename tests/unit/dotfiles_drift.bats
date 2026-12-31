#!/usr/bin/env bats
# dotfiles-drift LINK check: a tracked file must BE the repo file in $HOME, not just exist.

load '../vendor/bats-support/load'
load '../vendor/bats-assert/load'

DRIFT="$BATS_TEST_DIRNAME/../../.local/bin/dotfiles-drift"

setup() {
  export HOME="$BATS_TEST_TMPDIR/home"
  export DOTFILES="$HOME/pub" DOTFILES_PRIVATE="$HOME/priv"
  mkdir -p "$DOTFILES/.claude/fleet" "$DOTFILES/.local/bin" "$DOTFILES_PRIVATE" "$HOME/.claude" "$HOME/.local/bin"
  echo '{}' > "$DOTFILES/.claude/fleet/settings.json"
  echo '.claude/settings.json -> .claude/fleet/settings.json' > "$DOTFILES/.stow-local-links"
  echo tool > "$DOTFILES/.local/bin/tool"
  git -C "$DOTFILES" init -q -b main
  git -C "$DOTFILES" add -A
  git -C "$DOTFILES" -c user.name=t -c user.email=t@t commit -q -m init
  git -C "$DOTFILES" update-ref refs/remotes/origin/main HEAD
  ln -s "$DOTFILES/.claude/fleet/settings.json" "$HOME/.claude/settings.json"
  ln -s "$DOTFILES/.local/bin/tool" "$HOME/.local/bin/tool"
}

@test "linked files are clean" {
  run "$DRIFT"
  assert_success
  assert_output --partial 'clean'
}

@test "a plain copy of settings.json is reported" {
  rm "$HOME/.claude/settings.json"
  cp "$DOTFILES/.claude/fleet/settings.json" "$HOME/.claude/settings.json"
  run "$DRIFT"
  assert_failure
  assert_output --partial '.claude/settings.json'
  assert_output --partial 'served by a copy'
}

@test "settings.json linked to the repo's project file, not its link row's source, is reported" {
  echo '{}' > "$DOTFILES/.claude/settings.json"
  ln -sfn "$DOTFILES/.claude/settings.json" "$HOME/.claude/settings.json"
  run "$DRIFT"
  assert_failure
  assert_output --partial 'served by a copy'
}

@test "a plain copy of a bin file is reported" {
  rm "$HOME/.local/bin/tool"
  cp "$DOTFILES/.local/bin/tool" "$HOME/.local/bin/tool"
  run "$DRIFT" --quiet
  assert_failure
}

@test "a missing link is still reported as not linked" {
  rm "$HOME/.local/bin/tool"
  run "$DRIFT"
  assert_failure
  assert_output --partial 'not linked'
}

@test "a link through a folded parent directory is clean" {
  rm -r "$HOME/.local/bin"
  ln -s "$DOTFILES/.local/bin" "$HOME/.local/bin"
  run "$DRIFT"
  assert_success
}

@test "a folded .claude serves the repo's project file, not the link row's source, and is reported" {
  rm -r "$HOME/.claude"
  ln -s "$DOTFILES/.claude" "$HOME/.claude"
  run "$DRIFT"
  assert_failure
  assert_output --partial '.claude/settings.json'
}

@test "LINK advice attaches a new script despite existing absolute links and lets stow run" {
  echo new > "$DOTFILES/.local/bin/new-tool"
  git -C "$DOTFILES" add .local/bin/new-tool
  git -C "$DOTFILES" -c user.name=t -c user.email=t@t commit -q -m new
  git -C "$DOTFILES" update-ref refs/remotes/origin/main HEAD

  run stow --dir="$DOTFILES" --target="$HOME" --no-folding .
  assert_failure
  [ ! -e "$HOME/.local/bin/new-tool" ]

  run "$DRIFT"
  assert_failure
  assert_output --partial 'LINK   -> run `dotfiles-deploy --apply`'
  refute_output --partial 'stow --simulate'
  local remedy
  local -a command
  remedy="$(sed -n 's/.*LINK   -> run `\([^`]*\)`.*/\1/p' <<< "$output")"
  read -r -a command <<< "$remedy"
  run env PATH="$(dirname "$DRIFT"):$PATH" "${command[@]}"
  assert_success
  [ "$HOME/.local/bin/new-tool" -ef "$DOTFILES/.local/bin/new-tool" ]
  [[ "$(readlink "$HOME/.local/bin/tool")" != /* ]]

  run stow --dir="$DOTFILES" --target="$HOME" --no-folding .
  assert_success
  run "$DRIFT"
  assert_success
}

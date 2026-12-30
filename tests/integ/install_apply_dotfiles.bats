#!/usr/bin/env bats
# base_functions.sh::apply_dotfiles deploys each submodule as ONE directory link before stow
# runs. `stow --no-folding .` lays a submodule out file by file and its .git link then reads the
# gitfile from the wrong place: the fleet-node ansible apply did that to ~/.local/src/gungan,
# muxpoon and android-suite (ar-6981). stow and the submodule update are stubs; dotfiles-deploy is
# the real one, run against a sandbox $HOME/.dotfiles.

setup() {
  load '../vendor/bats-support/load'
  load '../vendor/bats-assert/load'
  load '../helpers/sandbox'
  sandbox_init
  unset DOTFILES DOTFILES_PRIVATE
  source "$REPO_ROOT/.local/src/installation_scripts/base_functions.sh"
  printf '#!/bin/sh\necho "stow $*" >>"%s/calls"\n' "$BATS_TEST_TMPDIR" >"$SANDBOX/bin/stow"
  chmod +x "$SANDBOX/bin/stow"
  PATH="$SANDBOX/bin:$PATH"
  timeout() { return 0; }
  deploy_skills() { :; }
  PUB="$HOME/.dotfiles"
  mkdir -p "$PUB/.local/bin" "$PUB/.local/src/sub"
  git -C "$PUB" init -q
  printf '%s\n' '^/\.git$' '^/\.gitmodules$' >"$PUB/.stow-local-ignore"
  ln -s "$REPO_ROOT/.local/bin/dotfiles-deploy" "$PUB/.local/bin/dotfiles-deploy"
  printf '[submodule "sub"]\n\tpath = .local/src/sub\n\turl = ./sub\n' >"$PUB/.gitmodules"
  git -C "$PUB/.local/src/sub" init -q
  printf 'x\n' >"$PUB/.local/src/sub/x"
  git -C "$PUB/.local/src/sub" add x
  git -C "$PUB/.local/src/sub" -c user.email=t@example.com -c user.name=tester commit -qm sub
  git -C "$PUB" add .stow-local-ignore .gitmodules .local 2>/dev/null
}

@test "a submodule stow laid out per file ends one directory link, and stow runs after" {
  mkdir -p "$HOME/.local/src/sub"
  ln -s ../../../.dotfiles/.local/src/sub/x "$HOME/.local/src/sub/x"
  ln -s ../../../.dotfiles/.local/src/sub/.git "$HOME/.local/src/sub/.git"
  run apply_dotfiles
  assert_success
  assert_equal "$(readlink "$HOME/.local/src/sub")" '../../.dotfiles/.local/src/sub'
  assert_equal "$(cat "$BATS_TEST_TMPDIR/calls")" 'stow --no-folding .'
}

@test "a submodule under a folded parent is left alone: an unfold is a hand step" {
  printf 'runtime\n' >"$PUB/.local/src/untracked"
  ln -s ../.dotfiles/.local/src "$HOME/.local/src" 2>/dev/null \
    || { mkdir -p "$HOME/.local" && ln -s ../.dotfiles/.local/src "$HOME/.local/src"; }
  run apply_dotfiles
  assert_success
  [ -L "$HOME/.local/src" ] || fail 'the folded parent was unfolded'
  [ -e "$PUB/.local/src/untracked" ] || fail 'a runtime entry moved out of the checkout'
}

@test "before the fleet crate is built, first-link.sh links a missing submodule as one directory and stow runs after" {
  mkdir -p "$PUB/.local/lib" "$PUB/.local/src/installation_scripts/lib"
  cp "$REPO_ROOT/.local/lib/stow-link.sh" "$REPO_ROOT/.local/lib/machine-role.sh" "$PUB/.local/lib/"
  cp "$REPO_ROOT/.local/src/installation_scripts/lib/first-link.sh" "$PUB/.local/src/installation_scripts/lib/"
  ln -sfn ../src/target/release/dotfiles-deploy "$PUB/.local/bin/dotfiles-deploy"
  run apply_dotfiles
  assert_success
  assert_equal "$(readlink "$HOME/.local/src/sub")" '../../.dotfiles/.local/src/sub'
  assert_equal "$(cat "$BATS_TEST_TMPDIR/calls")" 'stow --no-folding .'
}

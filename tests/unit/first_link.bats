#!/usr/bin/env bats
# first-link.sh: the installer's links before the fleet crate is built. It adds a link where nothing
# is and touches nothing else; the Rust dotfiles-deploy and skill-deploy own every repair.

load '../vendor/bats-support/load'
load '../vendor/bats-assert/load'

LIB="$BATS_TEST_DIRNAME/../../.local/src/installation_scripts/lib/first-link.sh"

setup() {
  export HOME="$BATS_TEST_TMPDIR/home" CLAUDE_SKILLS="$BATS_TEST_TMPDIR/home/.claude/skills"
  PUB="$HOME/.dotfiles" PRIV="$HOME/.dotfiles-private"
  mkdir -p "$PUB/.local/src/sub/x" "$PUB/.claude/skills/cat/alpha" "$PUB/.claude/skills/beta" \
    "$PRIV/.claude/skills/ops/gamma" "$PUB/.claude/skills/cat/nomanifest"
  for s in "$PUB/.claude/skills/cat/alpha" "$PUB/.claude/skills/beta" "$PRIV/.claude/skills/ops/gamma"; do
    echo "# $s" >"$s/SKILL.md"
  done
  . "$LIB"
}

@test "a submodule with nothing in HOME is one relative directory link" {
  run first_link_submodules "$PUB" .local/src/sub
  assert_success
  assert_equal "$(readlink "$HOME/.local/src/sub")" '../../.dotfiles/.local/src/sub'
  [ -d "$HOME/.local/src/sub/x" ]
}

@test "a submodule path already in HOME is left as it is" {
  mkdir -p "$HOME/.local/src/sub"
  run first_link_submodules "$PUB" .local/src/sub
  assert_success
  [ ! -L "$HOME/.local/src/sub" ]
}

@test "each skill of both repos is linked flat by name, and one already there is kept" {
  mkdir -p "$CLAUDE_SKILLS"
  ln -s /elsewhere "$CLAUDE_SKILLS/beta"
  run first_link_skills "$PUB" "$PRIV"
  assert_success
  assert_equal "$(readlink -f "$CLAUDE_SKILLS/alpha")" "$(readlink -f "$PUB/.claude/skills/cat/alpha")"
  assert_equal "$(readlink -f "$CLAUDE_SKILLS/gamma")" "$(readlink -f "$PRIV/.claude/skills/ops/gamma")"
  assert_equal "$(readlink "$CLAUDE_SKILLS/beta")" /elsewhere
  [ ! -e "$CLAUDE_SKILLS/nomanifest" ]
}

@test "a repo that is not there is skipped" {
  run first_link_skills "$BATS_TEST_TMPDIR/none" "$PUB"
  assert_success
  [ -L "$CLAUDE_SKILLS/alpha" ]
}

@test "a work machine gets no first link: work-deploy owns its links" {
  mkdir -p "$HOME/.config/dotfiles" && echo DOTFILES_ROLE=work >"$HOME/.config/dotfiles/machine.env"
  run first_link_skills "$PUB" "$PRIV"
  assert_success
  assert_output --partial 'work-deploy deploys skills'
  [ ! -e "$CLAUDE_SKILLS/alpha" ]
  run first_link_submodules "$PUB" .local/src/sub
  assert_success
  [ ! -e "$HOME/.local/src/sub" ]
}

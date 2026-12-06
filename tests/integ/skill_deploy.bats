#!/usr/bin/env bats
# skill-deploy's contract, exercised as a real subprocess against a fake two-repo world
# built inside the sandbox $HOME.
#
# skill-deploy is the ONLY thing that puts a skill where the agent can see it: stow now
# ignores .claude/skills in both repos (see .stow-local-ignore), because stow mirrors the
# source path and Claude Code reads personal skills one level down only, at
# ~/.claude/skills/<name>/SKILL.md. A categorised source tree therefore has to be
# FLATTENED while linking, and this file is where that is pinned.
#
# Three properties matter more than the rest:
#
#   FLATTENS            .claude/skills/<category>/<name>/ must deploy to <name>, not to
#                       <category>/<name>. Get this wrong and every skill silently
#                       disappears from the agent - no error, just an empty menu.
#   REFUSES, NOT GUESSES  a name in BOTH repos, and a real directory in the way, exit 1.
#                       Silently preferring one copy is the second-source-of-truth failure
#                       the public/private split exists to prevent.
#   IDEMPOTENT          it runs from provisioning on every install; a second run must be
#                       a no-op, not a re-link.

setup() {
  load '../vendor/bats-support/load'
  load '../vendor/bats-assert/load'
  load '../helpers/sandbox'
  sandbox_init basic
  SKILL_DEPLOY="$REPO_ROOT/.local/bin/skill-deploy"
  PUB="$HOME/.dotfiles"
  PRIV="$HOME/.dotfiles-private"
  SKILLS="$HOME/.claude/skills"
  mkdir -p "$PUB/.claude/skills" "$PRIV/.claude/skills" "$SKILLS"
  export SKILL_DEPLOY PUB PRIV SKILLS
  export CLAUDE_SKILLS="$SKILLS" DOTFILES="$PUB" DOTFILES_PRIVATE="$PRIV"
}

# ── fixture builders ─────────────────────────────────────────────────────────

# mkskill <repo> <relpath> — a skill directory with a minimal SKILL.md.
# <relpath> is either "<name>" (flat) or "<category>/<name>" (categorised).
mkskill() {
  local dir="$1/.claude/skills/$2"
  mkdir -p "$dir"
  printf -- '---\nname: %s\ndescription: test skill\n---\n\n## When to Use\n' "$(basename "$2")" > "$dir/SKILL.md"
}

# ── flattening: the property the whole restructure depends on ────────────────

@test "a flat <name>/ skill deploys under its own name" {
  mkskill "$PUB" flat-one
  run "$SKILL_DEPLOY"
  assert_success
  assert [ -L "$SKILLS/flat-one" ]
  assert [ -f "$SKILLS/flat-one/SKILL.md" ]
}

@test "a categorised <category>/<name>/ skill deploys FLAT, not nested" {
  mkskill "$PUB" ops/nested-one
  run "$SKILL_DEPLOY"
  assert_success
  assert [ -L "$SKILLS/nested-one" ]
  assert [ -f "$SKILLS/nested-one/SKILL.md" ]
  # The failure this guards: a nested deploy the agent cannot read.
  assert [ ! -e "$SKILLS/ops" ]
}

@test "both layouts and both repos land side by side in one flat tree" {
  mkskill "$PUB"  flat-one
  mkskill "$PUB"  ops/nested-one
  mkskill "$PRIV" memory/priv-one
  run "$SKILL_DEPLOY"
  assert_success
  assert [ -L "$SKILLS/flat-one" ]
  assert [ -L "$SKILLS/nested-one" ]
  assert [ -L "$SKILLS/priv-one" ]
  # Exactly three entries: nothing else was invented.
  run bash -c "ls -1 '$SKILLS' | wc -l"
  assert_output 3
}

@test "a non-skill sibling is not mistaken for a skill" {
  mkskill "$PUB" ops/nested-one
  # Discovery is by SKILL.md, so neither of these is a skill.
  printf -- '---\nname: <skill-name>\n---\n' > "$PUB/.claude/skills/SKILL-TEMPLATE.md"
  printf 'category readme\n' > "$PUB/.claude/skills/ops/README.md"
  run "$SKILL_DEPLOY"
  assert_success
  assert [ ! -e "$SKILLS/SKILL-TEMPLATE.md" ]
  assert [ ! -e "$SKILLS/ops" ]
  run bash -c "ls -1 '$SKILLS' | wc -l"
  assert_output 1
}

# ── refuses rather than guesses ──────────────────────────────────────────────

@test "a name defined in BOTH repos is a conflict, not a silent preference" {
  mkskill "$PUB"  ops/twice
  mkskill "$PRIV" memory/twice
  run "$SKILL_DEPLOY"
  assert_failure
  assert_output --partial "CONFLICT"
  assert_output --partial "twice"
  assert [ ! -e "$SKILLS/twice" ]
}

@test "a DANGLING link pointing outside the repos is left alone" {
  mkskill "$PUB" ops/nested-one
  ln -s /nowhere/at/all "$SKILLS/nested-one"
  run "$SKILL_DEPLOY"
  assert_failure
  assert_output --partial "CONFLICT"
  assert_equal "$(readlink "$SKILLS/nested-one")" /nowhere/at/all
}

# ── stale links from a skill whose source moved ──────────────────────────────
#
# The category migration created exactly this on every machine: 29 links into
# .dotfiles-private/.claude/skills/<name>/ that no longer existed, because the
# skill was now at <category>/<name>/. skill-deploy refused all of them.

@test "a dangling link is repointed when its whole category was renamed" {
  mkskill "$PUB" infra/renamed
  ln -s ../../.dotfiles/.claude/skills/ops/renamed "$SKILLS/renamed"
  run "$SKILL_DEPLOY"
  assert_success
  assert_output --partial "RELINKED"
  assert [ -f "$SKILLS/renamed/SKILL.md" ]
}

@test "a dangling link into a repo is repointed when the source moved" {
  mkskill "$PUB" ops/moved
  ln -s "$PUB/.claude/skills/moved" "$SKILLS/moved"   # the old flat path
  assert [ ! -e "$SKILLS/moved" ]                                   # dangling

  run "$SKILL_DEPLOY"
  assert_success
  assert_output --partial "RELINKED"
  assert [ -f "$SKILLS/moved/SKILL.md" ]
}

@test "a dangling link into a repo for a DELETED skill is removed" {
  mkskill "$PUB" ops/kept
  ln -s "$PUB/.claude/skills/ops/gone" "$SKILLS/gone"     # its source was deleted
  run "$SKILL_DEPLOY"
  assert_success
  assert_output --partial "REMOVED   gone"
  assert [ ! -L "$SKILLS/gone" ]
  assert [ -f "$SKILLS/kept/SKILL.md" ]
}

@test "--dry-run reports a removal without performing it" {
  ln -s "$PRIV/.claude/skills/ops/gone" "$SKILLS/gone"
  run "$SKILL_DEPLOY" --dry-run
  assert_success
  assert_output --partial "WOULD REMOVE gone"
  assert [ -L "$SKILLS/gone" ]
}

@test "a dangling link outside the repos, with no skill of that name, is left alone" {
  ln -s /nowhere/at/all "$SKILLS/stranger"
  run "$SKILL_DEPLOY"
  assert_success
  assert_equal "$(readlink "$SKILLS/stranger")" /nowhere/at/all
}

@test "relinking works across a hop from one repo to the other" {
  # A skill that was public and is now private. The old link points into $PUB.
  mkskill "$PRIV" ops/hopped
  ln -s "$PUB/.claude/skills/hopped" "$SKILLS/hopped"
  assert [ ! -e "$SKILLS/hopped" ]

  run "$SKILL_DEPLOY"
  assert_success
  assert [ -f "$SKILLS/hopped/SKILL.md" ]
  assert_equal "$(readlink -f "$SKILLS/hopped")" "$(readlink -f "$PRIV/.claude/skills/ops/hopped")"
}

# NEGATIVE CONTROL. The auto-repair is only for a link pointing at NOTHING. A
# link that still RESOLVES, but to somewhere unexpected, is two real things
# disagreeing - only a human knows which is meant, so it stays a CONFLICT.
@test "a link that RESOLVES elsewhere is still refused, not repointed" {
  mkskill "$PUB" ops/contested
  mkdir -p "$HOME/other/contested"
  printf -- '---\nname: contested\n---\n' > "$HOME/other/contested/SKILL.md"
  ln -s "$HOME/other/contested" "$SKILLS/contested"

  run "$SKILL_DEPLOY"
  assert_failure
  assert_output --partial "CONFLICT"
  assert_equal "$(readlink -f "$SKILLS/contested")" "$(readlink -f "$HOME/other/contested")"
}

@test "--dry-run reports a relink without performing it" {
  mkskill "$PUB" ops/moved
  ln -s "$PUB/.claude/skills/moved" "$SKILLS/moved"
  run "$SKILL_DEPLOY" --dry-run
  assert_success
  assert_output --partial "WOULD RELINK"
  assert [ ! -e "$SKILLS/moved" ]
}

# ── a real directory in the way is never replaced ────────────────────────────

# NEGATIVE CONTROL. A directory holding a real file has content of its own to lose, so it
# is a CONFLICT and stays as it is.
@test "a hand-made directory holding real files is a conflict, left alone" {
  mkskill "$PUB" ops/handmade
  mkdir -p "$SKILLS/handmade"
  printf 'irreplaceable\n' > "$SKILLS/handmade/SKILL.md"

  run "$SKILL_DEPLOY"
  assert_failure
  assert_output --partial "CONFLICT  handmade  exists as a real path"
  assert [ ! -L "$SKILLS/handmade" ]
  assert_equal "$(cat "$SKILLS/handmade/SKILL.md")" irreplaceable
}

# The shape `stow --no-folding` left before stow ignored .claude/skills (2026-08): a real
# directory of per-file links. No host has one left (checked 2026-12-05, ar-7712), so it is
# a conflict like any real directory, removed by hand.
@test "a stow link farm is a conflict, left alone" {
  mkskill "$PUB" ops/nested-one
  mkdir -p "$SKILLS/nested-one"
  ln -s "$PUB/.claude/skills/ops/nested-one/SKILL.md" "$SKILLS/nested-one/SKILL.md"
  run "$SKILL_DEPLOY"
  assert_failure
  assert_output --partial "CONFLICT  nested-one  exists as a real path"
  assert [ ! -L "$SKILLS/nested-one" ]
}

# ── non-destructive default, and convergence ─────────────────────────────────

@test "--dry-run touches nothing" {
  mkskill "$PUB" ops/nested-one
  run "$SKILL_DEPLOY" --dry-run
  assert_success
  assert_output --partial "WOULD LINK"
  assert [ ! -e "$SKILLS/nested-one" ]
}

@test "a second run is a no-op, not a re-link" {
  mkskill "$PUB"  ops/nested-one
  mkskill "$PRIV" memory/priv-one
  run "$SKILL_DEPLOY"; assert_success
  before=$(readlink "$SKILLS/nested-one")

  run "$SKILL_DEPLOY"
  assert_success
  assert_output --partial "0 linked"
  assert_output --partial "2 already correct"
  assert_equal "$(readlink "$SKILLS/nested-one")" "$before"
}

@test "an unknown option is rejected rather than ignored" {
  run "$SKILL_DEPLOY" --clobber-everything
  assert_failure
  assert_output --partial "unknown option"
}

@test "a missing private overlay is fine, not fatal" {
  rm -rf "$PRIV"
  mkskill "$PUB" ops/nested-one
  run "$SKILL_DEPLOY"
  assert_success
  assert [ -L "$SKILLS/nested-one" ]
}

#!/usr/bin/env bats
# work-deploy and the work-machine role (docs/operations/work-machine.md): on a machine whose
# ~/.config/dotfiles/machine.env says DOTFILES_ROLE=work, only work-machine/manifest is linked, every
# other link into either checkout goes, the fleet deployers refuse, and claude/cl start only on the
# CLAUDE_ORG login. With no role file nothing changes (the negative controls).

setup() {
  load '../vendor/bats-support/load'
  load '../vendor/bats-assert/load'
  REPO_ROOT="$(cd "$BATS_TEST_DIRNAME/../.." && pwd)"
  WD="$REPO_ROOT/.local/bin/work-deploy"
  export HOME="$BATS_TEST_TMPDIR/h ome"
  unset DOTFILES DOTFILES_PRIVATE DOTFILES_MACHINE_ENV
  PUB="$HOME/.dotfiles" PRIV="$HOME/.dotfiles-private"
  mkrepo "$PUB" .zshrc .config/nvim/init.lua .config/nvim/lua/a.lua work-machine/CLAUDE.md \
    .claude/skills/ops/debug/SKILL.md .local/bin/fleet-tool
  mkdir -p "$PUB/work-machine"
  printf '%s\n' '# rows' .zshrc .config/nvim/ 'work-machine/CLAUDE.md -> .claude/CLAUDE.md' \
    '.claude/skills/ops/debug -> .claude/skills/debug' >"$PUB/work-machine/manifest"
  mkrepo "$PRIV" .claude/settings-extra.json
  # What a personal deploy left behind: a fleet tool, a private file, a private skill, and a link
  # that is not ours.
  mkdir -p "$HOME/.local/bin" "$HOME/.claude/skills"
  ln -s "../../.dotfiles/.local/bin/fleet-tool" "$HOME/.local/bin/fleet-tool"
  ln -s "../.dotfiles-private/.claude/settings-extra.json" "$HOME/.claude/settings-extra.json"
  ln -s "../../.dotfiles-private/.claude/skills/ops/secret-skill" "$HOME/.claude/skills/secret-skill"
  ln -s /usr/bin/true "$HOME/.local/bin/mine"
}

mkrepo() {
  local r="$1" f
  shift
  mkdir -p "$r"
  for f in "$@"; do mkdir -p "$r/$(dirname "$f")" && echo x >"$r/$f"; done
  git -C "$r" init -q && git -C "$r" add -A && git -C "$r" -c user.name=t -c user.email=t@t commit -qm init
}

work_role() {
  mkdir -p "$HOME/.config/dotfiles"
  printf 'DOTFILES_ROLE=work\nCLAUDE_ORG="Work Org"\n' >"$HOME/.config/dotfiles/machine.env"
}

@test "no role file: work-deploy refuses and touches nothing (negative control)" {
  run "$WD" --apply
  assert_failure 2
  assert_output --partial 'not a work machine'
  [ -L "$HOME/.local/bin/fleet-tool" ]
  [ ! -e "$HOME/.zshrc" ]
}

@test "the default run only reports, and exits 1 while anything is pending" {
  work_role
  run "$WD"
  assert_failure 1
  assert_output --partial 'would link ~/.zshrc'
  assert_output --partial 'would remove ~/.local/bin/fleet-tool'
  [ -L "$HOME/.local/bin/fleet-tool" ]
  [ ! -e "$HOME/.zshrc" ]
}

@test "--apply links the manifest and removes every other dotfiles link" {
  work_role
  run "$WD" --apply
  assert_success
  [ "$(readlink "$HOME/.zshrc")" = "$PUB/.zshrc" ]
  [ "$(readlink "$HOME/.config/nvim/lua/a.lua")" = "$PUB/.config/nvim/lua/a.lua" ]
  [ "$(readlink "$HOME/.claude/CLAUDE.md")" = "$PUB/work-machine/CLAUDE.md" ]
  [ "$(readlink "$HOME/.claude/skills/debug")" = "$PUB/.claude/skills/ops/debug" ]
  [ ! -L "$HOME/.local/bin/fleet-tool" ]
  [ ! -L "$HOME/.claude/settings-extra.json" ]
  [ ! -L "$HOME/.claude/skills/secret-skill" ]
  [ -L "$HOME/.local/bin/mine" ] # not a dotfiles link: left alone
  [ -f "$PUB/.local/bin/fleet-tool" ] # the checkout itself is untouched
}

@test "--apply removes a private link no tracked path names and a dangling link, and keeps a theme render" {
  work_role
  mkdir -p "$PRIV/.local/src/tool/target" "$HOME/.local/src/tool/target" "$HOME/.claude/commands" "$HOME/.config"
  echo bin >"$PRIV/.local/src/tool/target/out" # untracked build output of the private repo
  echo theme >"$PUB/.config/starship.toml"     # an ignored theme-switch render
  ln -s ../../../../.dotfiles-private/.local/src/tool/target/out "$HOME/.local/src/tool/target/out"
  ln -s ../../.dotfiles-private/.claude/commands/gone.md "$HOME/.claude/commands/gone.md" # deleted there
  ln -s .dotfiles/.gone-rc "$HOME/.gone-rc"                                               # dangling
  ln -s ../.dotfiles/.config/starship.toml "$HOME/.config/starship.toml"
  run "$WD" --apply
  assert_success
  assert_output --partial 'removed ~/.local/src/tool/target/out'
  assert_output --partial 'removed ~/.claude/commands/gone.md'
  assert_output --partial 'removed ~/.gone-rc'
  refute_output --partial 'starship.toml'
  [ ! -L "$HOME/.local/src/tool/target/out" ] && [ ! -L "$HOME/.claude/commands/gone.md" ] && [ ! -L "$HOME/.gone-rc" ]
  [ -f "$PRIV/.local/src/tool/target/out" ] # the checkout keeps the file
  [ -L "$HOME/.config/starship.toml" ]      # a live link to a public render stays
  [ -L "$HOME/.local/bin/mine" ]            # not a dotfiles link: left alone
}

@test "a second --apply --quiet is silent and clean" {
  work_role
  "$WD" --apply >/dev/null
  run "$WD" --apply --quiet
  assert_success
  assert_output ''
}

@test "a wrong link the manifest owns is relinked to the manifest source" {
  work_role
  mkdir -p "$HOME/.claude"
  ln -s "../.dotfiles-private/.claude/settings-extra.json" "$HOME/.claude/CLAUDE.md"
  run "$WD" --apply
  assert_success
  assert_output --partial 'relinked ~/.claude/CLAUDE.md'
  [ "$(readlink "$HOME/.claude/CLAUDE.md")" = "$PUB/work-machine/CLAUDE.md" ]
}

@test "a real file where the manifest wants a link is a CONFLICT and is kept" {
  work_role
  echo mine >"$HOME/.zshrc"
  run "$WD" --apply
  assert_failure 1
  assert_output --partial 'CONFLICT ~/.zshrc'
  [ "$(cat "$HOME/.zshrc")" = mine ]
}

@test "a plain copy with the source's bytes becomes the link; a stow-style relative link is kept" {
  work_role
  cp "$PUB/.zshrc" "$HOME/.zshrc"
  mkdir -p "$HOME/.config/nvim"
  ln -s ../../.dotfiles/.config/nvim/init.lua "$HOME/.config/nvim/init.lua"
  run "$WD" --apply
  assert_success
  assert_output --partial 'relinked ~/.zshrc'
  refute_output --partial 'nvim/init.lua'
  [ "$(readlink "$HOME/.zshrc")" = "$PUB/.zshrc" ]
  [ "$(readlink "$HOME/.config/nvim/init.lua")" = ../../.dotfiles/.config/nvim/init.lua ]
}

@test "dotfiles-deploy and skill-deploy refuse on a work machine" {
  work_role
  run "$REPO_ROOT/.local/bin/dotfiles-deploy" --check
  assert_failure 2
  assert_output --partial 'work-deploy deploys it'
  run "$REPO_ROOT/.local/bin/skill-deploy"
  assert_failure 2
  assert_output --partial 'work-deploy deploys it'
}

@test "a deploy binary that cannot read the machine role refuses rather than deploy" {
  # Copied out of its checkout it finds no machine-role, so it cannot rule out a work machine.
  load '../helpers/sandbox'
  sandbox_share_built "$REPO_ROOT/.local/bin/skill-deploy" "$BATS_TEST_TMPDIR/skill-deploy"
  run "$BATS_TEST_TMPDIR/skill-deploy" --dry-run
  assert_failure 2
  assert_output --partial 'cannot tell whether this is a work machine'
}

# org_check <org in ~/.claude.json> [claude args] -> _claude_org_ok's exit and message, from .ai-rc
org_check() {
  local org="$1"
  shift
  [ -z "$org" ] || printf '{"oauthAccount":{"organizationName":"%s"}}\n' "$org" >"$HOME/.claude.json"
  bash -c '. "$1/.ai-rc" >/dev/null 2>&1; shift; _claude_org_ok "$@"' _ "$REPO_ROOT" "$@"
}

@test "claude starts only on the work org's login on a work machine" {
  work_role
  run org_check 'Personal Org'
  assert_failure 1
  assert_output --partial "logged in to 'Personal Org'"
  assert_output --partial "runs only 'Work Org'"
  run org_check 'Work Org'
  assert_success
  run org_check 'Personal Org' auth login
  assert_success
}

@test "no role file: claude starts on any login (negative control)" {
  run org_check 'Personal Org'
  assert_success
}

@test "a dir/ row less a :!<path> pathspec links the rest, a file or a sub dir/ left out" {
  work_role
  mkdir -p "$PUB/.claude/hooks/stop-post.d"
  echo x >"$PUB/.claude/hooks/a.py" && echo x >"$PUB/.claude/hooks/stop-post.d/95.sh" && echo x >"$PUB/.claude/hooks/stop-post.d/80.sh"
  git -C "$PUB" add -A && git -C "$PUB" -c user.name=t -c user.email=t@t commit -qm hooks
  echo '.claude/hooks/ :!.claude/hooks/stop-post.d/95.sh' >>"$PUB/work-machine/manifest"
  run "$WD" --apply
  assert_success
  [ -L "$HOME/.claude/hooks/a.py" ] && [ -L "$HOME/.claude/hooks/stop-post.d/80.sh" ]
  [ ! -e "$HOME/.claude/hooks/stop-post.d/95.sh" ]
  sed -i '$d' "$PUB/work-machine/manifest" && echo '.claude/hooks/ :!.claude/hooks/stop-post.d/' >>"$PUB/work-machine/manifest"
  run "$WD" --apply
  assert_success
  [ ! -e "$HOME/.claude/hooks/stop-post.d/80.sh" ] && [ -L "$HOME/.claude/hooks/a.py" ]
}

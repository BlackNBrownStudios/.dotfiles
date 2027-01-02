#!/usr/bin/env bats
# work-deploy and the work-machine role (docs/operations/work-machine.md): on a machine whose
# ~/.config/dotfiles/machine.env says DOTFILES_ROLE=work, work-deploy pulls the checkout, links
# work-machine/manifest and removes the links it recorded for rows since dropped, the fleet deployers
# refuse, and claude/cl start only on the CLAUDE_ORG login. With no role file nothing changes (the
# negative controls).

setup() {
  load '../vendor/bats-support/load'
  load '../vendor/bats-assert/load'
  REPO_ROOT="$(cd "$BATS_TEST_DIRNAME/../.." && pwd)"
  WD="$REPO_ROOT/.local/bin/work-deploy"
  export HOME="$BATS_TEST_TMPDIR/h ome"
  unset DOTFILES DOTFILES_PRIVATE DOTFILES_MACHINE_ENV
  PUB="$HOME/.dotfiles" PRIV="$HOME/.dotfiles-private" UP="$BATS_TEST_TMPDIR/upstream"
  mkdir -p "$UP/work-machine"
  printf '%s\n' '# rows' .zshrc '.config/nvim/  # a comment after a row' 'work-machine/CLAUDE.md -> .claude/CLAUDE.md' \
    '.claude/skills/ops/debug -> .claude/skills/debug' >"$UP/work-machine/manifest"
  mkrepo "$UP" .zshrc .config/nvim/init.lua .config/nvim/lua/a.lua work-machine/CLAUDE.md \
    .claude/skills/ops/debug/SKILL.md .local/bin/fleet-tool
  git clone -q "$UP" "$PUB"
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
  git -C "$r" init -q && commit "$r"
}

commit() { git -C "$1" add -A && git -C "$1" -c user.name=t -c user.email=t@t commit -qm change; }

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
  ln -s "$PUB/.local/bin/fleet-tool" "$HOME/.local/bin/fleet-tool2"
  echo .local/bin/fleet-tool2 >"$HOME/.config/dotfiles/work-links"
  run "$WD"
  assert_failure 1
  assert_output --partial 'would link ~/.zshrc'
  assert_output --partial 'would remove ~/.local/bin/fleet-tool2'
  assert_output --partial 'pending'
  [ -L "$HOME/.local/bin/fleet-tool2" ]
  [ ! -e "$HOME/.zshrc" ]
}

@test "--apply links each row form and records the links; a link it did not make is left alone" {
  work_role
  run "$WD" --apply
  assert_success
  [ "$(readlink "$HOME/.zshrc")" = "$PUB/.zshrc" ]
  [ "$(readlink "$HOME/.config/nvim/lua/a.lua")" = "$PUB/.config/nvim/lua/a.lua" ]
  [ "$(readlink "$HOME/.claude/CLAUDE.md")" = "$PUB/work-machine/CLAUDE.md" ]
  [ "$(readlink "$HOME/.claude/skills/debug")" = "$PUB/.claude/skills/ops/debug" ]
  assert_equal "$(sort "$HOME/.config/dotfiles/work-links")" "$(printf '%s\n' .claude/CLAUDE.md .claude/skills/debug .config/nvim/init.lua .config/nvim/lua/a.lua .zshrc)"
  # Links no record names: work-deploy never scans $HOME for them.
  [ -L "$HOME/.local/bin/fleet-tool" ] && [ -L "$HOME/.claude/settings-extra.json" ] && [ -L "$HOME/.local/bin/mine" ]
}

@test "a dropped row's recorded link goes on the next run, and a dir/ row less a :!<path> pathspec leaves it out" {
  work_role
  mkdir -p "$UP/.claude/hooks/stop-post.d"
  echo x >"$UP/.claude/hooks/a.py" && echo x >"$UP/.claude/hooks/stop-post.d/95.sh" && echo x >"$UP/.claude/hooks/stop-post.d/80.sh"
  echo '.claude/hooks/ :!.claude/hooks/stop-post.d/95.sh' >>"$UP/work-machine/manifest" && commit "$UP"
  run "$WD" --apply
  assert_success
  [ -L "$HOME/.claude/hooks/a.py" ] && [ -L "$HOME/.claude/hooks/stop-post.d/80.sh" ]
  [ ! -e "$HOME/.claude/hooks/stop-post.d/95.sh" ]
  sed -i '$d' "$UP/work-machine/manifest" && echo '.claude/hooks/ :!.claude/hooks/stop-post.d/' >>"$UP/work-machine/manifest" && commit "$UP"
  run "$WD" --apply
  assert_success
  assert_output --partial 'removed ~/.claude/hooks/stop-post.d/80.sh'
  [ ! -e "$HOME/.claude/hooks/stop-post.d" ] && [ -L "$HOME/.claude/hooks/a.py" ]
  [ -f "$PUB/.claude/hooks/stop-post.d/80.sh" ] # the checkout itself is untouched
}

@test "the first run, with no record, takes the absolute links into the checkout as the record" {
  work_role
  ln -s "$PUB/.local/bin/fleet-tool" "$HOME/.local/bin/old-row" # an earlier work-deploy's link, its row since dropped
  run "$WD" --apply
  assert_success
  assert_output --partial 'removed ~/.local/bin/old-row'
  [ ! -L "$HOME/.local/bin/old-row" ]
  [ -L "$HOME/.local/bin/fleet-tool" ] # relative, so no earlier work-deploy made it: left alone
}

@test "--apply pulls; under --quiet it pulls at most every 6h" {
  work_role
  "$WD" --apply >/dev/null
  echo .local/bin/fleet-tool >>"$UP/work-machine/manifest" && commit "$UP"
  run "$WD" --apply --quiet
  assert_success
  [ "$(git -C "$PUB" rev-parse HEAD)" != "$(git -C "$UP" rev-parse HEAD)" ] # pulled under 6h ago: no pull
  rm "$HOME/.local/bin/fleet-tool"                                              # setup's stow-style link, so the row links anew
  run "$WD" --apply
  assert_success
  assert_output --partial 'linked ~/.local/bin/fleet-tool'
  [ "$(git -C "$PUB" rev-parse HEAD)" = "$(git -C "$UP" rev-parse HEAD)" ]
}

@test "a pull that cannot fast-forward is reported, and the checkout as it is still deploys" {
  work_role
  git -C "$PUB" remote set-url origin "$BATS_TEST_TMPDIR/no-such-remote"
  run "$WD" --apply
  assert_success
  assert_output --partial 'pull failed, deploying the checkout as it is'
  [ -L "$HOME/.zshrc" ]
}

@test "a manifest that cannot be read changes no link and keeps the record" {
  work_role
  "$WD" --apply >/dev/null
  rm "$PUB/work-machine/manifest"
  run "$WD" --apply --quiet
  assert_failure 2
  assert_output --partial 'no rows read'
  [ -L "$HOME/.zshrc" ] && grep -qx .zshrc "$HOME/.config/dotfiles/work-links"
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

# work-deploy does not check its rows at run time; this does, on the real manifest.
@test "a folded parent link into the checkout: no tracked file is replaced or removed" {
  work_role
  # The row's own directory is folded, and so is one a dropped row's recorded link sits in.
  mkdir -p "$PUB/.config/old" "$HOME/.config/dotfiles"
  ln -s "$PUB/.zshrc" "$PUB/.config/old/tracked-link" && commit "$PUB"
  ln -s "$PUB/.config/nvim" "$HOME/.config/nvim"
  ln -s "$PUB/.config/old" "$HOME/.config/old"
  echo .config/old/tracked-link >"$HOME/.config/dotfiles/work-links"
  run "$WD" --apply
  # BSD ln -sfn on a mac replaces the file with a link to itself where GNU ln refuses, so the attempt is the failure.
  refute_output --partial '.config/nvim'
  refute_output --partial '.config/old'
  [ -L "$PUB/.config/old/tracked-link" ]
  [ -z "$(git -C "$PUB" status --porcelain)" ] || fail "the checkout changed: $(git -C "$PUB" status --short)"
}

@test "a folded parent link into the private checkout is left alone too" {
  work_role
  mkrepo "$PRIV" .config/nvim/init.lua && ln -s "$PUB/.zshrc" "$PRIV/.config/nvim/tracked-link" && commit "$PRIV"
  mkdir -p "$HOME/.config" && ln -s "$PRIV/.config/nvim" "$HOME/.config/nvim"
  run "$WD" --apply
  assert_failure 1
  assert_output --partial 'CONFLICT ~/.config/nvim/init.lua'
  [ -z "$(git -C "$PRIV" status --porcelain)" ] || fail "the private checkout changed: $(git -C "$PRIV" status --short)"
}

@test "the first run leaves a link of the user's own outside the tracked directories" {
  work_role
  mkdir -p "$HOME/work/r" && ln -s "$PUB/.zshrc" "$HOME/work/r/rc"
  run "$WD" --apply
  [ -L "$HOME/work/r/rc" ]
}

@test "a run whose output cannot be written changes nothing without --apply" {
  [ -e /dev/full ] || skip "no /dev/full on this system"
  work_role
  "$WD" >/dev/full 2>/dev/null || true
  [ ! -e "$HOME/.zshrc" ] && [ ! -L "$HOME/.zshrc" ]
}

@test "a link that cannot be made is reported as failed, and the run exits 1" {
  work_role
  mkdir -p "$HOME/.config" && echo mine >"$HOME/.config/nvim"
  run "$WD" --apply
  assert_failure 1
  assert_output --partial 'FAILED to link ~/.config/nvim/init.lua'
  refute_output --partial ' linked ~/.config/nvim'
}

@test "a dropped link whose removal fails stays in the record, and the next --apply removes it" {
  work_role
  local rec="$HOME/.config/dotfiles/work-links" bin="$BATS_TEST_TMPDIR/bin"
  "$WD" --apply >/dev/null
  sed -i '/^\.zshrc$/d' "$UP/work-machine/manifest" && commit "$UP"
  mkdir -p "$bin" && printf '#!/bin/sh\nexit 1\n' >"$bin/rm" && chmod +x "$bin/rm" # fails for root too, as a read-only directory would not
  run env PATH="$bin:$PATH" "$WD" --apply
  assert_failure 1
  assert_output --partial 'FAILED to remove ~/.zshrc'
  [ -L "$HOME/.zshrc" ]
  assert_equal "$(sort "$rec")" "$(printf '%s\n' .claude/CLAUDE.md .claude/skills/debug .config/nvim/init.lua .config/nvim/lua/a.lua .zshrc)"
  run "$WD" --apply
  assert_success
  assert_output --partial 'removed ~/.zshrc'
  [ ! -L "$HOME/.zshrc" ]
  assert_equal "$(sort "$rec")" "$(printf '%s\n' .claude/CLAUDE.md .claude/skills/debug .config/nvim/init.lua .config/nvim/lua/a.lua)"
}

@test "git variables of another repo do not reach the pull or the row list" {
  work_role
  mkrepo "$HOME/job" a.txt
  "$WD" --apply
  echo y >"$UP/.zshrc" && commit "$UP"
  GIT_INDEX_FILE="$HOME/job/.git/index" GIT_DIR="$HOME/job/.git" run "$WD" --apply
  assert_success
  [ -L "$HOME/.config/nvim/init.lua" ]
  [ -z "$(git -C "$HOME/job" status --porcelain)" ] || fail "the other repo changed"
  [ -z "$(git -C "$PUB" status --porcelain)" ] || fail "the checkout changed"
}

@test "every row of the real work-machine/manifest names a path in the checkout" {
  local line src bad=''
  while read -r line || [ -n "$line" ]; do
    line="${line%%#*}" && line="${line%"${line##*[! ]}"}"
    [ -n "$line" ] || continue
    src="${line%% -> *}" && src="${src%% :!*}"
    [ -e "$REPO_ROOT/$src" ] || bad+="$line"$'\n'
  done <"$REPO_ROOT/work-machine/manifest"
  assert_equal "$bad" ''
}

@test "dotfiles-autopull on a work machine hands over to work-deploy" {
  work_role
  printf '#!/bin/sh\necho "handed over: $*"\n' >"$PUB/.local/bin/work-deploy" && chmod +x "$PUB/.local/bin/work-deploy"
  run "$REPO_ROOT/.local/bin/dotfiles-autopull"
  assert_success
  assert_output 'handed over: --apply --quiet'
  printf '#!/bin/sh\necho conflict; exit 1\n' >"$PUB/.local/bin/work-deploy"
  run "$REPO_ROOT/.local/bin/dotfiles-autopull"
  assert_success # fail-soft: the report shows, the exit stays 0
  assert_output conflict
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
  # A role file that is there but cannot be read (here a directory) does not rule out a work machine.
  DOTFILES_MACHINE_ENV="$BATS_TEST_TMPDIR" run "$REPO_ROOT/.local/bin/skill-deploy" --dry-run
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

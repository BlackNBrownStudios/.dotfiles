#!/usr/bin/env bats
# dotfiles-deploy's `$SELF --verb` contract, exercised as a real subprocess against a fake
# two-repo world built inside the sandbox $HOME.
#
# This tier is where the blast radius is. dotfiles-deploy DELETES a file and puts a symlink
# where it stood, which by the repo's own coverage ranking is tier 1 (see the
# shell-test-harness skill: "scripts that delete things, and whatever they consult to decide
# what to spare"). Three properties matter more than the rest, and each has a test below:
#
#   NON-DESTRUCTIVE DEFAULT  a bare invocation, and --check, must leave the disk exactly as
#                            they found it. A repair tool that acts by default is one nobody
#                            can safely run to look.
#   CONVERGENCE              --apply then --check must be clean. This is the entire reason
#                            the tool exists: a repair that only reports what it attached can
#                            say "in sync" forever while a mirror keeps serving the wrong file.
#   REFUSES RATHER THAN GUESSES  dual ownership, an empty manifest, a repo that enumerated
#                            nothing, and a deployed copy that turns out to be tracked
#                            source, all exit 2 or skip loudly. Every failure mode in this
#                            repo's tooling has been a silent success.

setup() {
  load '../vendor/bats-support/load'
  load '../vendor/bats-assert/load'
  load '../helpers/sandbox'
  sandbox_init basic
  DEPLOY="$REPO_ROOT/.local/bin/dotfiles-deploy"
  PUB="$HOME/.dotfiles"
  PRIV="$HOME/.dotfiles-private"
  export DEPLOY PUB PRIV
}

# ── fixture builders ─────────────────────────────────────────────────────────

# stow_link <link-path> <source> — the link stow itself writes, its text relative from the link's physical parent.
stow_link() {
  local at to
  at="$(cd -P -- "$(dirname -- "$1")" && pwd -P)" || return 1
  to="$(cd -P -- "$(dirname -- "$2")" && pwd -P)/$(basename -- "$2")" || return 1
  ln -sfn -- "$(realpath -sm --relative-to="$at" "$to")" "$1"
}

# mkrepo <dir> <ignore-line>... — a git repo with an index and a .stow-local-ignore.
# `git add` is enough; nothing here reads a commit, because stow deploys the WORKING TREE
# and so does dotfiles-deploy.
mkrepo() {
  local dir="$1"; shift
  mkdir -p "$dir"
  git -C "$dir" init -q
  printf '%s\n' "$@" > "$dir/.stow-local-ignore"
  git -C "$dir" add -- .stow-local-ignore
}

# mkrepo_worktree <dir> <ignore-line>... — the same thing, but <dir> is a git WORKTREE.
#
# Worktrees are the working convention in these repos, so the tool has to accept one: a
# worktree is exactly where you point it to preview a change before landing it. In a
# worktree `.git` is a regular FILE holding `gitdir: <main>/.git/worktrees/<name>`, so any
# `[ -d "$dir/.git" ]` test is false and the repo silently drops out of the run.
#
# The base repo lives beside the worktree INSIDE $BATS_TEST_TMPDIR, so nothing is registered
# against the real checkout and there is nothing to prune in teardown - bats deletes the
# whole thing. Never build this fixture off $REPO_ROOT.
WT_N=0
mkrepo_worktree() {
  local dir="$1"; shift
  local base="$dir.base"
  WT_N=$((WT_N + 1))
  mkdir -p "$base"
  git -C "$base" init -q
  printf '%s\n' "$@" > "$base/.stow-local-ignore"
  git -C "$base" add -- .stow-local-ignore
  git -C "$base" -c user.email=t@example.com -c user.name=tester commit -qm base
  git -C "$base" worktree add -q "$dir" -b "wt$WT_N"
  # The fixture must actually BE a worktree, or every assertion below passes for the wrong
  # reason. A plain checkout would satisfy them all.
  [ -f "$dir/.git" ] || fail "fixture is not a worktree: $dir/.git is not a regular file"
  [ ! -d "$dir/.git" ] || fail "fixture is not a worktree: $dir/.git is a directory"
}

# radd <repo> <path> <content> — track a file in a repo.
radd() {
  local repo="$1" path="$2" content="$3"
  mkdir -p "$repo/$(dirname "$path")"
  printf '%s\n' "$content" > "$repo/$path"
  git -C "$repo" add -- "$path"
}

# link <path> <repo> - deploy a path correctly, the way stow would: a RELATIVE link.
link() {
  local path="$1" repo="$2"
  mkdir -p "$HOME/$(dirname "$path")"
  stow_link "$HOME/$path" "$repo/$path"
}

# copy <path> <repo> [content] — the BUG: a physical copy in the public tree of a path the
# private repo owns, with $HOME resolving to it. Content defaults to the tracked content,
# which is the latent case; pass a third argument for the already-drifted case.
mirror_into_public() {
  local path="$1" content="${2:-}"
  mkdir -p "$PUB/$(dirname "$path")"
  if [ -n "$content" ]; then printf '%s\n' "$content" > "$PUB/$path"
  else cp -- "$PRIV/$path" "$PUB/$path"; fi
  mkdir -p "$HOME/$(dirname "$path")"
  stow_link "$HOME/$path" "$PUB/$path"
}

# world — the baseline: two repos, both correctly deployed, nothing wrong.
# Both track README.md, .gitignore and .stow-local-ignore, exactly as the real pair does.
world() {
  mkrepo "$PUB"  '^/\.git$' '^/\.gitignore$' '^/README\.md$'
  mkrepo "$PRIV" '^/\.git$' '^/\.gitignore$' '^/\.stow-local-ignore$' '^/README\.md$'
  radd "$PUB"  README.md            'public readme'
  radd "$PUB"  .gitignore           'ignored-by-public'
  radd "$PUB"  .local/bin/pubtool   'public tool v1'
  radd "$PRIV" README.md            'private readme'
  radd "$PRIV" .gitignore           'ignored-by-private'
  radd "$PRIV" .local/bin/privtool  'private tool v2'
  link .local/bin/pubtool  "$PUB"
  link .local/bin/privtool "$PRIV"
}

# fold_local_src - ~/.local/src is one folded link into the public tree.
fold_local_src() {
  radd "$PUB" .local/src/pubthing/a 'a'
  mkdir -p "$HOME/.local"
  stow_link "$HOME/.local/src" "$PUB/.local/src"
}

# track_symlink <repo> <path> <target> - a mode-120000 entry in that repo's index.
track_symlink() {
  ln -sfn "$3" "$1/$2"
  git -C "$1" add -- "$2"
}

# aq_crate - the public checkout's workspace has one member, fleet, whose [[bin]] is aq.
aq_crate() {
  mkdir -p "$PUB/.local/src/fleet" && printf '[[bin]]\nname = "aq"\n' >"$PUB/.local/src/fleet/Cargo.toml" && printf '[workspace]\nmembers = [\n    "fleet",\n]\n' >"$PUB/.local/src/Cargo.toml"
}

# world_wt_private — the same world, but the PRIVATE repo is a git worktree.
world_wt_private() {
  mkrepo          "$PUB"  '^/\.git$' '^/\.gitignore$' '^/README\.md$'
  mkrepo_worktree "$PRIV" '^/\.git$' '^/\.gitignore$' '^/\.stow-local-ignore$' '^/README\.md$'
  radd "$PUB"  README.md            'public readme'
  radd "$PUB"  .local/bin/pubtool   'public tool v1'
  radd "$PRIV" README.md            'private readme'
  radd "$PRIV" .local/bin/privtool  'private tool v2'
  link .local/bin/pubtool  "$PUB"
  link .local/bin/privtool "$PRIV"
}

# ── the clean baseline ───────────────────────────────────────────────────────

@test "a correctly deployed world is clean and exits 0" {
  world
  run "$DEPLOY" --check
  assert_success
  assert_output --partial 'clean'
}

@test "the clean report names a NON-ZERO deploy-path count" {
  # "nothing to check" and "everything passed" must not print the same thing. A manifest
  # that silently came back empty would otherwise render as a clean run.
  world
  run "$DEPLOY" --check
  assert_success
  refute_output --partial 'all 0 deploy path(s)'
  assert_output --regexp 'all [1-9][0-9]* deploy path\(s\)'
}

@test "the three paths tracked by BOTH repos are not deploy paths and not a conflict" {
  # README.md, .gitignore and .stow-local-ignore are tracked in both repos. None of them is
  # linked into $HOME here, so if any counted as a deploy path this run would report it
  # MISSING -- or refuse with a CONFLICT.
  world
  run "$DEPLOY" --check
  assert_success
  refute_output --partial 'README.md'
  refute_output --partial '.gitignore'
  refute_output --partial '.stow-local-ignore'
}

@test "stow's anchoring is honoured end to end: a nested README IS a deploy path" {
  # `^/README\.md$` excludes only the top-level file. Getting this wrong shrinks the
  # manifest silently, which is the one failure this tool cannot report on itself.
  world
  radd "$PUB" .local/bin/README.md 'docs for the bin dir'
  run "$DEPLOY" --check
  assert_failure
  assert_output --partial '.local/bin/README.md'
}

# -- MIRROR: a physical copy serving a tracked path --

@test "a physical copy in the public tree serving a private path is reported MIRROR" {
  world
  radd "$PRIV" .local/bin/agentctl-dream 'tracked v2'
  mirror_into_public .local/bin/agentctl-dream 'stale v1'
  run "$DEPLOY" --check
  assert_failure
  assert_output --partial 'MIRROR'
  assert_output --partial '.local/bin/agentctl-dream'
  assert_output --partial 'CONTENT DIFFERS'
}

@test "a mirror whose content still matches is reported too, as latent" {
  # dotfiles-drift only fires once the content has ALREADY diverged. On this machine that
  # is 5 of 53 paths; the other 48 are one edit away and nothing reports them.
  world
  radd "$PRIV" .local/bin/agent-notify 'same on both sides'
  mirror_into_public .local/bin/agent-notify
  run "$DEPLOY" --check
  assert_failure
  assert_output --partial 'MIRROR'
  assert_output --partial 'will drift on the next edit'
}

@test "the report shows the diff between what is tracked and what is running" {
  world
  radd "$PRIV" .local/bin/svc 'line-from-the-tracked-source'
  mirror_into_public .local/bin/svc 'line-from-the-stale-copy'
  run "$DEPLOY" --check
  assert_failure
  assert_output --partial 'tracked   private/.local/bin/svc'
  assert_output --partial 'deployed'
  assert_output --partial '-line-from-the-tracked-source'
  assert_output --partial '+line-from-the-stale-copy'
}

# ── the non-destructive default ──────────────────────────────────────────────

@test "--check does not touch the disk" {
  world
  radd "$PRIV" .local/bin/svc 'tracked'
  mirror_into_public .local/bin/svc 'running'
  run "$DEPLOY" --check
  assert_failure
  [ -f "$PUB/.local/bin/svc" ] && [ ! -L "$PUB/.local/bin/svc" ] || fail 'the copy was modified by a read-only run'
  assert_equal "$(cat "$PUB/.local/bin/svc")" 'running'
}

@test "a bare invocation with no flags is --check, not --apply" {
  # The one property that decides whether this tool is safe to type. If the default ever
  # became destructive, every hook and every curious human would rewrite the tree.
  world
  radd "$PRIV" .local/bin/svc 'tracked'
  mirror_into_public .local/bin/svc 'running'
  run "$DEPLOY"
  assert_failure
  [ ! -L "$PUB/.local/bin/svc" ] || fail 'a bare invocation converted a file'
  assert_equal "$(cat "$PUB/.local/bin/svc")" 'running'
}

# ── --apply: convert, and converge ───────────────────────────────────────────

@test "--apply replaces the physical copy with a symlink to the tracked source" {
  world
  radd "$PRIV" .local/bin/svc 'tracked'
  mirror_into_public .local/bin/svc 'running'
  run "$DEPLOY" --apply
  assert_success
  [ -L "$PUB/.local/bin/svc" ] || fail 'the copy is still a real file'
  assert_equal "$(readlink -f "$PUB/.local/bin/svc")" "$(readlink -f "$PRIV/.local/bin/svc")"
  # and what $HOME serves is now the tracked content, which is the whole point
  assert_equal "$(cat "$HOME/.local/bin/svc")" 'tracked'
}

@test "--apply CONVERGES: a re-check straight afterwards is clean" {
  world
  radd "$PRIV" .local/bin/svc  'tracked'
  radd "$PRIV" .local/bin/svc2 'tracked too'
  mirror_into_public .local/bin/svc  'running'
  mirror_into_public .local/bin/svc2
  "$DEPLOY" --apply
  run "$DEPLOY" --check
  assert_success
  assert_output --partial 'clean'
}

@test "--apply says it converged, and says how many it repaired" {
  world
  radd "$PRIV" .local/bin/svc 'tracked'
  mirror_into_public .local/bin/svc 'running'
  run "$DEPLOY" --apply
  assert_success
  assert_output --partial 'converged'
  assert_output --partial '1 path(s) repaired'
}

@test "--apply on an already-clean world does nothing and says so" {
  world
  run "$DEPLOY" --apply
  assert_success
  assert_output --partial 'nothing to do'
}

# ── backups: the running copy exists in no repo's history ────────────────────

@test "--apply backs up a copy whose content differs, before overwriting it" {
  world
  radd "$PRIV" .local/bin/svc 'tracked'
  mirror_into_public .local/bin/svc 'the version that was actually running'
  run "$DEPLOY" --apply
  assert_success
  assert_output --partial 'backed up'
  run bash -c 'cat "$HOME/.local/state/dotfiles-deploy/backup"/*/.local/bin/svc'
  assert_output 'the version that was actually running'
}

@test "--apply does NOT back up a copy that matches: no litter for nothing lost" {
  world
  radd "$PRIV" .local/bin/svc 'identical'
  mirror_into_public .local/bin/svc
  run "$DEPLOY" --apply
  assert_success
  refute_output --partial 'backed up'
  [ ! -d "$HOME/.local/state/dotfiles-deploy/backup" ] || fail 'backed up a file with nothing to lose'
}

# -- MISSING: nothing resolves at the path --

@test "a tracked path with no counterpart in \$HOME is MISSING, and --apply links it" {
  world
  radd "$PRIV" .local/bin/never-stowed 'v1'
  run "$DEPLOY" --check
  assert_failure
  assert_output --partial 'MISSING'
  assert_output --partial 'never-stowed'
  run "$DEPLOY" --apply
  assert_success
  assert_equal "$(readlink -f "$HOME/.local/bin/never-stowed")" "$(readlink -f "$PRIV/.local/bin/never-stowed")"
}

@test "a dangling symlink is MISSING and says so, rather than reading as deployed" {
  world
  radd "$PRIV" AGENTS.md 'the real one'
  ln -sfn "$PUB/AGENTS.md" "$HOME/AGENTS.md"     # public no longer has it
  run "$DEPLOY" --check
  assert_failure
  assert_output --partial 'AGENTS.md'
  assert_output --partial 'dangles'
}

@test "--apply writes the RELATIVE link stow writes, not an absolute one" {
  world
  radd "$PUB" .local/bin/never-stowed 'v1'
  run "$DEPLOY" --apply
  assert_success
  assert_equal "$(readlink "$HOME/.local/bin/never-stowed")" '../../.dotfiles/.local/bin/never-stowed'
}

# -- ABSLINK: the right file, by a link stow does not own --

@test "an absolute link to the tracked source is ABSLINK, and --apply rewrites it relative" {
  world
  ln -sfn "$PUB/.local/bin/pubtool" "$HOME/.local/bin/pubtool"
  run "$DEPLOY" --check
  assert_failure
  assert_output --partial 'ABSLINK'
  assert_output --partial '.local/bin/pubtool'
  run "$DEPLOY" --apply
  assert_success
  assert_equal "$(readlink "$HOME/.local/bin/pubtool")" '../../.dotfiles/.local/bin/pubtool'
  run "$DEPLOY" --check
  assert_success
}

@test "an absolute FOLDED directory link is one ABSLINK, not one per file" {
  world
  radd "$PUB" .config/tool/a 'a'
  radd "$PUB" .config/tool/b 'b'
  ln -sfn "$PUB/.config/tool" "$HOME/.config/tool"
  run "$DEPLOY" --check
  assert_failure
  assert_equal "$(grep -c 'ABSLINK' <<< "$output")" 2   # the finding plus the legend line
  run "$DEPLOY" --apply
  assert_success
  assert_equal "$(readlink "$HOME/.config/tool")" '../.dotfiles/.config/tool'
}

@test "an absolute link to some OTHER file is not ABSLINK: only a link to the same path is rewritten" {
  world
  radd "$PRIV" .local/bin/shared 'private copy'
  mkdir -p "$HOME/elsewhere"; cp "$PRIV/.local/bin/shared" "$HOME/elsewhere/shared"
  ln -sfn "$HOME/elsewhere/shared" "$HOME/.local/bin/shared"
  run "$DEPLOY" --check
  assert_failure
  assert_output --partial 'MIRROR'
  refute_output --regexp 'ABSLINK +private'
}

# The ground truth is stow itself. Before --apply an absolute link aborts the whole run, so a
# new file never deploys; after it, stow owns every link and the next new file deploys.
@test "after --apply, stow no longer aborts and a new file deploys" {
  command -v stow >/dev/null || skip 'stow not installed'
  world
  ln -sfn "$PUB/.local/bin/pubtool" "$HOME/.local/bin/pubtool"
  run stow -d "$PUB" -t "$HOME" --no-folding -n -v .
  assert_failure
  assert_output --partial 'not owned by stow'
  run "$DEPLOY" --apply
  assert_success
  radd "$PUB" .local/bin/brand-new 'v1'
  run stow -d "$PUB" -t "$HOME" --no-folding -v .
  assert_success
  assert_equal "$(readlink -f "$HOME/.local/bin/brand-new")" "$(readlink -f "$PUB/.local/bin/brand-new")"
}

# The real tree, not a fixture: one tracked absolute symlink anywhere (a systemd enablement link)
# aborts the whole `stow --no-folding .` apply_dotfiles runs, so stow deploys nothing at all.
# Only TRACKED files are copied, so a clone's untracked runtime links cannot fail it. A sparse
# checkout's skipped files (S in ls-files -t: CI's fast job leaves the binaries out) are not there.
@test "stow deploys the real tracked tree with no conflict, .config/hypr included" {
  command -v stow >/dev/null || skip 'stow not installed'
  local src="$BATS_TEST_TMPDIR/tree" dst="$BATS_TEST_TMPDIR/target"
  mkdir -p "$src" "$dst"
  ( set -o pipefail
    git -C "$REPO_ROOT" ls-files -z -t | sed -z -n 's/^[^S] //p' \
      | tar -C "$REPO_ROOT" --null --no-recursion -T - -cf - \
      | tar -xf - -C "$src" ) || fail 'copying the tracked tree failed'
  run stow --no-folding -n -v -d "$src" -t "$dst" .
  assert_success
  # stow's own line: the output also names every path, and one may hold the word.
  refute_output --partial 'would cause conflicts'
  local p
  while IFS= read -r p; do
    assert_output --partial "LINK: $p "
  done < <(git -C "$REPO_ROOT" ls-files -t -- .config/hypr | sed -n 's/^[^S] //p')
}

@test "a MISLINKED settings.json relinked by --apply --missing leaves every account home on the new file (ar-12446)" {
  world
  printf '%s\n' '^/\.claude/settings\.json$' '^/\.claude/fleet$' >>"$PUB/.stow-local-ignore"
  radd "$PUB" .claude/settings.json 'core'
  radd "$PUB" .claude/fleet/settings.json 'fleet'
  echo '.claude/settings.json -> .claude/fleet/settings.json' >"$PUB/.stow-local-links"
  link .claude/settings.json "$PUB"
  # claude-acct link shared it one hop to the file main resolved to then
  mkdir -p "$HOME/.claude-alt" "$XDG_CONFIG_HOME/claude-acct"
  printf 'main -\nalt %s\n' "$HOME/.claude-alt" >"$XDG_CONFIG_HOME/claude-acct/accounts"
  ln -s "$(readlink -f "$PUB/.claude/settings.json")" "$HOME/.claude-alt/settings.json"
  run "$DEPLOY" --apply --missing
  assert_success
  assert_output --partial 'relinked  ~/.claude/settings.json'
  assert_output --partial 'shared    ~/.claude again with every account home'
  local fleet; fleet=$(readlink -f "$PUB/.claude/fleet/settings.json")
  assert_equal "$(readlink -f "$HOME/.claude/settings.json")" "$fleet"
  assert_equal "$(readlink "$HOME/.claude-alt/settings.json")" "$fleet"
  run "$DEPLOY" --apply --missing
  assert_success
  refute_output --partial 'shared    ~/.claude'
}

@test "a relinked settings.json wakes the sessions watching the file it left: new inode, same bytes (ar-12459)" {
  # e7eeffde9e's layout: ~/.claude/settings.json still points at the repo's settings.json, which
  # the pull already turned into the hook-less core. Claude Code watches that file, not the link.
  world
  printf '%s\n' '^/\.claude/settings\.json$' '^/\.claude/fleet$' >>"$PUB/.stow-local-ignore"
  radd "$PUB" .claude/settings.json 'core'
  radd "$PUB" .claude/fleet/settings.json 'fleet'
  echo '.claude/settings.json -> .claude/fleet/settings.json' >"$PUB/.stow-local-links"
  link .claude/settings.json "$PUB"
  local core ino
  core=$(readlink -f "$PUB/.claude/settings.json")
  ino=$(stat -c %i "$core")
  run "$DEPLOY" --apply --missing
  assert_success
  assert_output --partial "woke      the sessions watching $core"
  [ "$(stat -c %i "$core")" != "$ino" ] || fail 'the old settings file kept its inode: no running session re-reads its hooks'
  assert_equal "$(cat "$core")" 'core'
  assert_equal "$(readlink -f "$HOME/.claude/settings.json")" "$(readlink -f "$PUB/.claude/fleet/settings.json")"
  run git -C "$PUB" diff --stat -- .claude/settings.json
  assert_output ''
}

@test "--missing: --check sees only MISSING, --apply links it and leaves a physical copy alone" {
  world
  radd "$PUB"  .local/bin/new-tool 'v1'
  radd "$PRIV" .local/bin/svc 'tracked'
  mirror_into_public .local/bin/svc 'running'
  run "$DEPLOY" --check --missing
  assert_failure
  assert_output --partial 'new-tool'
  refute_output --partial '.local/bin/svc'
  run "$DEPLOY" --apply --missing
  assert_success
  assert_output --partial '1 path(s) linked or pruned, none missing now (copies not checked'
  assert_equal "$(readlink -f "$HOME/.local/bin/new-tool")" "$(readlink -f "$PUB/.local/bin/new-tool")"
  [ ! -L "$PUB/.local/bin/svc" ] || fail '--missing converted a physical copy'
  assert_equal "$(cat "$PUB/.local/bin/svc")" 'running'
  run "$DEPLOY" --check --missing
  assert_success
  assert_output --partial 'none of'
  run "$DEPLOY" --check
  assert_failure
  assert_output --regexp 'MIRROR +private +\.local/bin/svc'
}

@test "--missing --apply with nothing missing does nothing and says so" {
  world
  run "$DEPLOY" --apply --missing
  assert_success
  assert_output --partial 'nothing to attach'
}

# -- --missing: one directory link where a link per file would land in the other repo's tree --

@test "a new private directory under a folded public dir gets one dir link, not links inside the public tree" {
  world
  fold_local_src
  radd "$PRIV" .local/src/newtool/run 'run'
  radd "$PRIV" .local/src/newtool/lib/util 'util'
  track_symlink "$PRIV" .local/src/newtool/run-link run
  run "$DEPLOY" --check --missing
  assert_failure
  assert_output --partial '1 of 6 deploy path(s)'
  assert_output --regexp 'MISSING +private +\.local/src/newtool +directory'
  run "$DEPLOY" --apply --missing
  assert_success
  assert_output --partial '1 path(s) linked'
  [ -L "$PUB/.local/src/newtool" ] || fail 'the public tree got a physical directory'
  assert_equal "$(readlink "$PUB/.local/src/newtool")" '../../../.dotfiles-private/.local/src/newtool'
  assert_equal "$(cat "$HOME/.local/src/newtool/lib/util")" 'util'
  run "$DEPLOY" --check --missing
  assert_success
  # The dir link sits in the public checkout, so a full check reports the fold it went through.
  run "$DEPLOY" --check
  assert_failure
  assert_output --regexp 'FOLDED +public +\.local/src '
}

@test "a new private file in a directory the public tree already has is one file link" {
  world
  fold_local_src
  radd "$PRIV" .local/src/pubthing/b 'b'
  run "$DEPLOY" --apply --missing
  assert_success
  [ ! -L "$PUB/.local/src/pubthing" ] || fail 'the public directory was replaced'
  assert_equal "$(readlink "$PUB/.local/src/pubthing/b")" '../../../../.dotfiles-private/.local/src/pubthing/b'
}

@test "a new directory under a real \$HOME directory stays per file, as stow --no-folding writes it" {
  world
  radd "$PRIV" .config/newapp/a 'a'
  radd "$PRIV" .config/newapp/sub/b 'b'
  run "$DEPLOY" --apply --missing
  assert_success
  assert_output --partial '2 path(s) linked'
  [ -d "$HOME/.config/newapp" ] && [ ! -L "$HOME/.config/newapp" ] || fail 'a real parent got a directory link'
  assert_equal "$(readlink "$HOME/.config/newapp/sub/b")" '../../../.dotfiles-private/.config/newapp/sub/b'
}

# hypr_world - the public repo ships the LIVE .stow-local-ignore and tracks every live
# .config/hypr and .config/waybar path. $HOME has the two shapes these dirs hold on a real
# machine: ~/.config/waybar one folded directory link, ~/.config/hypr a real directory with
# links for conf, scripts and the top-level files and none for the rest (HYPR_UNLINKED).
HYPR_LINKED='^\.config/hypr/(conf/|scripts/|hyprland\.lua$|hypridle\.conf$|hyprpaper\.conf$)'
hypr_world() {
  world
  cp -- "$REPO_ROOT/.stow-local-ignore" "$PUB/.stow-local-ignore"
  git -C "$PUB" add -- .stow-local-ignore
  HYPR_PATHS=$(git -C "$REPO_ROOT" ls-files -- .config/hypr .config/waybar)
  HYPR_UNLINKED=$(grep '^\.config/hypr/' <<<"$HYPR_PATHS" | grep -Ev "$HYPR_LINKED" || true)
  [ -n "$HYPR_UNLINKED" ] || fail 'every live .config/hypr path is hand-linked: the fixture tests nothing'
  local p
  while IFS= read -r p; do radd "$PUB" "$p" "$p"; done <<<"$HYPR_PATHS"
  mkdir -p "$HOME/.config/hypr"
  stow_link "$HOME/.config/waybar" "$PUB/.config/waybar"
  for p in conf scripts hyprland.lua hypridle.conf hyprpaper.conf; do
    stow_link "$HOME/.config/hypr/$p" "$PUB/.config/hypr/$p"
  done
}

@test "with the live ignore list, --apply --missing makes every tracked .config/hypr and waybar entry resolve" {
  hypr_world
  run "$DEPLOY" --apply --missing
  assert_success
  local p
  while IFS= read -r p; do
    [ "$HOME/$p" -ef "$PUB/$p" ] || fail "$p does not resolve to the tracked file"
  done <<<"$HYPR_PATHS"
  [ -L "$HOME/.config/waybar" ] || fail 'the folded waybar link was unfolded'
}

@test "negative control: .config/hypr back in the ignore list leaves exactly the unlinked entries missing" {
  hypr_world
  printf '%s\n' '^/\.config/hypr$' >> "$PUB/.stow-local-ignore"
  run "$DEPLOY" --apply --missing
  assert_success
  local p
  while IFS= read -r p; do
    [ ! -e "$HOME/$p" ] || fail "$p deployed although .config/hypr is ignored"
  done <<<"$HYPR_UNLINKED"
  while IFS= read -r p; do
    grep -qxF "$p" <<<"$HYPR_UNLINKED" && continue
    [ "$HOME/$p" -ef "$PUB/$p" ] || fail "$p was hand-linked by the fixture but does not resolve"
  done <<<"$HYPR_PATHS"
}

@test "a dangling directory link left by a move to the overlay is repointed at the overlay" {
  world
  mkdir -p "$HOME/.config"; ln -s ../.dotfiles/.config/moved "$HOME/.config/moved"
  radd "$PRIV" .config/moved/a 'a'
  radd "$PRIV" .config/moved/b 'b'
  run "$DEPLOY" --apply --missing
  assert_success
  assert_output --partial '2 path(s) linked or pruned'
  assert_equal "$(readlink "$HOME/.config/moved")" '../.dotfiles-private/.config/moved'
  assert_equal "$(cat "$HOME/.config/moved/b")" 'b'
}

@test "a dangling directory link over a directory holding a stow-ignored path is pruned, then linked per file" {
  world
  printf '%s\n' '^/\.config/moved/secret$' >> "$PRIV/.stow-local-ignore"
  mkdir -p "$HOME/.config"; ln -s ../.dotfiles/.config/moved "$HOME/.config/moved"
  radd "$PRIV" .config/moved/a 'a'
  radd "$PRIV" .config/moved/secret 's'
  run "$DEPLOY" --apply --missing
  assert_success
  assert_output --partial 'pruned    ~/.config/moved'
  [ -d "$HOME/.config/moved" ] && [ ! -L "$HOME/.config/moved" ] || fail 'no real directory replaced the dangling link'
  assert_equal "$(readlink "$HOME/.config/moved/a")" '../../.dotfiles-private/.config/moved/a'
  [ ! -e "$HOME/.config/moved/secret" ] || fail 'the stow-ignored path deployed'
}

@test "a directory holding a stow-ignored path keeps per-file links: a dir link would deploy that path" {
  world
  printf '%s\n' '^/\.local/src/newtool/secret$' >> "$PRIV/.stow-local-ignore"
  fold_local_src
  radd "$PRIV" .local/src/newtool/run 'run'
  radd "$PRIV" .local/src/newtool/secret 'not deployed'
  run "$DEPLOY" --apply --missing
  assert_success
  [ ! -L "$PUB/.local/src/newtool" ] || fail 'the dir link deploys a path stow ignores'
  [ ! -e "$HOME/.local/src/newtool/secret" ] || fail 'the ignored path deployed'
  assert_equal "$(cat "$HOME/.local/src/newtool/run")" 'run'
}

# -- FOLDED: a directory link tools write through, and its unfold --

# systemd_fold - ~/.config/systemd is one folded link into the public tree, as a stow run
# without --no-folding leaves it. Through it: a wants link systemd wrote (ignored, relative),
# a private unit attached as a link inside the public tree, and a private drop-in directory
# attached as one directory link there.
systemd_fold() {
  world
  radd "$PUB"  .config/systemd/user/a.service 'a'
  radd "$PUB"  .config/systemd/user/timers.target.wants/keep.timer 'tracked wants'
  radd "$PRIV" .config/systemd/user/p.service 'p'
  radd "$PRIV" .config/systemd/user/p.service.d/override.conf 'o'
  printf '%s\n' '/.config/systemd/user/default.target.wants/' >> "$PUB/.git/info/exclude"
  mkdir -p "$HOME/.config"
  stow_link "$HOME/.config/systemd" "$PUB/.config/systemd"
  mkdir -p "$HOME/.config/systemd/user/default.target.wants"
  ln -s ../a.service "$HOME/.config/systemd/user/default.target.wants/a.service"
  stow_link "$PUB/.config/systemd/user/p.service" "$PRIV/.config/systemd/user/p.service"
  stow_link "$PUB/.config/systemd/user/p.service.d" "$PRIV/.config/systemd/user/p.service.d"
}

@test "a folded directory a tool wrote into is FOLDED, and --check moves nothing" {
  systemd_fold
  local before; before="$(cd "$HOME" && find . | sort)"
  run "$DEPLOY" --check
  assert_failure
  assert_output --regexp 'FOLDED +public +\.config/systemd +directory link: 3 untracked and 2 other-repo'
  refute_output --partial 'p.service.d/override.conf'
  assert_equal "$(cd "$HOME" && find . | sort)" "$before"
}

@test "a folded directory nothing is written through is not FOLDED" {
  world
  radd "$PUB" .config/tool/a 'a'
  mkdir -p "$HOME/.config"; stow_link "$HOME/.config/tool" "$PUB/.config/tool"
  run "$DEPLOY" --check
  assert_success
}

@test "--apply unfolds it: a link per file, runtime moved out of the checkout, twins removed, converged" {
  systemd_fold
  run "$DEPLOY" --apply
  assert_success
  assert_output --partial 'unfolded  ~/.config/systemd: 4 link(s), 1 runtime entr(ies) moved out of the checkout, 2 twin(s) removed'
  [ -d "$HOME/.config/systemd/user" ] && [ ! -L "$HOME/.config/systemd" ] || fail 'still folded'
  assert_equal "$(readlink "$HOME/.config/systemd/user/a.service")" '../../../.dotfiles/.config/systemd/user/a.service'
  assert_equal "$(readlink "$HOME/.config/systemd/user/p.service")" '../../../.dotfiles-private/.config/systemd/user/p.service'
  assert_equal "$(readlink "$HOME/.config/systemd/user/p.service.d/override.conf")" \
    '../../../../.dotfiles-private/.config/systemd/user/p.service.d/override.conf'
  assert_equal "$(cat "$HOME/.config/systemd/user/default.target.wants/a.service")" 'a'
  assert_equal "$(git -C "$PUB" ls-files --others -- .config)" ''
  run "$DEPLOY" --check
  assert_success
  # The point of it: an enable now lands in $HOME and leaves the checkout clean.
  mkdir -p "$HOME/.config/systemd/user/timers.target.wants"
  ln -s ../a.service "$HOME/.config/systemd/user/timers.target.wants/new.timer"
  assert_equal "$(git -C "$PUB" ls-files --others -- .config)" ''
}

@test "an unfold leaves a CACHEDIR.TAG build cache in the checkout, so a tool linked into it still runs" {
  world
  radd "$PUB" .local/src/tool/Cargo.toml 'crate'
  printf '%s\n' '/.local/src/tool/target/' '/.local/src/tool/__pycache__/' >> "$PUB/.git/info/exclude"
  mkdir -p "$HOME/.local/src"
  stow_link "$HOME/.local/src/tool" "$PUB/.local/src/tool"
  # cargo builds in the checkout and tags target/; install links the binary by absolute path.
  mkdir -p "$PUB/.local/src/tool/target/release" "$PUB/.local/src/tool/__pycache__"
  printf 'Signature: 8a477f597d28d172789f06886806bc55\n# cargo\n' > "$PUB/.local/src/tool/target/CACHEDIR.TAG"
  printf 'bin\n' > "$PUB/.local/src/tool/target/release/tool"
  printf 'pyc\n' > "$PUB/.local/src/tool/__pycache__/m.pyc"
  ln -s "$PUB/.local/src/tool/target/release/tool" "$HOME/.local/bin/tool"
  run "$DEPLOY" --apply
  assert_success
  assert_output --partial 'unfolded  ~/.local/src/tool: 1 link(s), 1 runtime entr(ies) moved out of the checkout, 0 twin(s) removed, 1 build cache(s) kept in the checkout'
  [ ! -L "$HOME/.local/src/tool" ] || fail 'still folded'
  assert_equal "$(cat "$HOME/.local/bin/tool")" 'bin'
  [ ! -e "$HOME/.local/src/tool/target" ] || fail 'the build cache was copied or moved into $HOME'
  assert_equal "$(cat "$HOME/.local/src/tool/__pycache__/m.pyc")" 'pyc'
  run "$DEPLOY" --check
  assert_success
}

@test "negative control: a CACHEDIR.TAG without the spec's signature is runtime, and moves" {
  world
  radd "$PUB" .local/src/tool/Cargo.toml 'crate'
  printf '%s\n' '/.local/src/tool/target/' >> "$PUB/.git/info/exclude"
  mkdir -p "$HOME/.local/src" "$PUB/.local/src/tool/target"
  stow_link "$HOME/.local/src/tool" "$PUB/.local/src/tool"
  printf 'not a cache tag\n' > "$PUB/.local/src/tool/target/CACHEDIR.TAG"
  run "$DEPLOY" --apply
  assert_success
  assert_output --partial '1 runtime entr(ies) moved out of the checkout, 0 twin(s) removed'
  refute_output --partial 'build cache'
  [ -f "$HOME/.local/src/tool/target/CACHEDIR.TAG" ] || fail 'an untagged directory stayed in the checkout'
}

@test "an unfold keeps a tracked absolute enable that stow ignores" {
  systemd_fold
  # Stow refuses an absolute link into /usr/lib, so the repo ignores it (git and stow) and force-adds it; the fold served it.
  printf '%s\n' '^/\.config/systemd/user/default\.target\.wants/ydo\.service$' >> "$PUB/.stow-local-ignore"
  mkdir -p "$PUB/.config/systemd/user/default.target.wants"
  ln -s /usr/lib/systemd/user/ydo.service "$PUB/.config/systemd/user/default.target.wants/ydo.service"
  git -C "$PUB" add -f -- .config/systemd/user/default.target.wants/ydo.service
  run "$DEPLOY" --apply
  assert_success
  assert_output --partial 'unfolded  ~/.config/systemd: 5 link(s)'
  assert_equal "$(readlink "$HOME/.config/systemd/user/default.target.wants/ydo.service")" '/usr/lib/systemd/user/ydo.service'
}

# ignored_under_fold - the systemd fold also serves two tracked paths stow ignores, a file and a directory.
ignored_under_fold() {
  systemd_fold
  printf '%s\n' '^/\.config/systemd/user/mac\.plist$' '^/\.config/systemd/wm$' >> "$PUB/.stow-local-ignore"
  radd "$PUB" .config/systemd/user/mac.plist 'mac only'
  radd "$PUB" .config/systemd/wm/wm.toml 'wm'
}

@test "an unfold keeps a tracked path stow ignores linked, and names it" {
  ignored_under_fold
  run "$DEPLOY" --apply
  assert_success
  assert_output --partial 'unfolded  ~/.config/systemd: 6 link(s)'
  assert_output --partial 'kept      ~/.config/systemd/user/mac.plist: 1 tracked path(s) stow ignores'
  assert_output --partial 'kept      ~/.config/systemd/wm: 1 tracked path(s) stow ignores'
  assert_equal "$(readlink "$HOME/.config/systemd/user/mac.plist")" '../../../.dotfiles/.config/systemd/user/mac.plist'
  assert_equal "$(cat "$HOME/.config/systemd/wm/wm.toml")" 'wm'
  assert_equal "$(git -C "$PUB" ls-files --others -- .config)" ''
  run "$DEPLOY" --check
  assert_success
}

@test "--drop is what takes a tracked path stow ignores out of HOME, and only the one it names" {
  ignored_under_fold
  run "$DEPLOY" --apply --drop .config/systemd/wm/
  assert_success
  assert_output --partial 'dropped   ~/.config/systemd/wm: 1 tracked path(s) left $HOME'
  [ ! -e "$HOME/.config/systemd/wm" ] || fail 'the dropped path is still deployed'
  assert_equal "$(cat "$PUB/.config/systemd/wm/wm.toml")" 'wm'
  assert_equal "$(cat "$HOME/.config/systemd/user/mac.plist")" 'mac only'
  # A second run finds it gone already; a path that never was one, and one still linked, fail.
  run "$DEPLOY" --apply --drop .config/systemd/wm
  assert_success
  for bad in .config/systemd/typo .config/systemd/user/a.service; do
    run "$DEPLOY" --apply --drop "$bad"
    assert_failure 1
    assert_output --partial "FAIL  --drop $bad"
  done
}

@test "--drop without --apply, without a path, or with one outside HOME is a usage error" {
  world
  run "$DEPLOY" --drop .config/x
  assert_failure 2
  assert_output --partial '--drop goes with --apply'
  run "$DEPLOY" --apply --drop
  assert_failure 2
  run "$DEPLOY" --apply --drop "$HOME/.config/x"
  assert_failure 2
  assert_output --partial 'takes a path under ~, relative'
}

@test "an unfold moves an untracked link into a build cache out, as an install and not work in progress" {
  world
  printf '%s\n' '/.local/src/target/' >> "$PUB/.git/info/exclude"
  radd "$PUB" .local/opt/tool.conf 'c'
  mkdir -p "$PUB/.local/src/target/release"
  printf 'Signature: 8a477f597d28d172789f06886806bc55\n' > "$PUB/.local/src/target/CACHEDIR.TAG"
  printf 'bin\n' > "$PUB/.local/src/target/release/hub"
  stow_link "$HOME/.local/opt" "$PUB/.local/opt"
  ln -s "$PUB/.local/src/target/release/hub" "$PUB/.local/opt/hub"
  # A build that is gone: the link still names the cache, so it moves out, and is STALE there.
  ln -s "$PUB/.local/src/target/release/unbuilt" "$PUB/.local/opt/unbuilt"
  run "$DEPLOY" --apply
  assert_failure 1
  assert_output --partial 'unfolded  ~/.local/opt: 1 link(s), 2 runtime entr(ies) moved out'
  assert_output --regexp 'STALE +public +\.local/opt/unbuilt'
  refute_output --regexp 'STALE +public +\.local/opt/hub'
  assert_equal "$(cat "$HOME/.local/opt/hub")" 'bin'
  [ -L "$HOME/.local/opt/unbuilt" ] || fail 'the link to a build that is gone was lost'
  assert_equal "$(git -C "$PUB" ls-files --others -- .local/opt)" ''
}

@test "an unfold of ~/.claude serves the link row, links the skills flat and re-shares the account homes" {
  world
  printf '%s\n' '^/\.claude/settings\.json$' '^/\.claude/fleet$' '^/\.claude/skills$' >>"$PUB/.stow-local-ignore"
  printf '%s\n' '/.claude/projects/' >> "$PUB/.git/info/exclude"
  radd "$PUB" .claude/settings.json 'core'
  radd "$PUB" .claude/fleet/settings.json 'fleet'
  radd "$PUB" .claude/commands/c.md 'command'
  radd "$PUB" .claude/skills/ops/one/SKILL.md 'skill'
  radd "$PUB" .claude/skills/two/refs/deep.md 'deep'
  radd "$PUB" .claude/skills/two/SKILL.md 'two'
  radd "$PUB" .claude/skills/cat/README.md 'about the category'
  echo '.claude/settings.json -> .claude/fleet/settings.json' >"$PUB/.stow-local-links"
  stow_link "$HOME/.claude" "$PUB/.claude"
  mkdir -p "$PUB/.claude/projects" "$HOME/.claude-alt" "$XDG_CONFIG_HOME/claude-acct"
  printf 'log\n' > "$PUB/.claude/projects/log"
  printf 'main -\nalt %s\n' "$HOME/.claude-alt" >"$XDG_CONFIG_HOME/claude-acct/accounts"
  ln -s "$PUB/.claude/settings.json" "$HOME/.claude-alt/settings.json"
  ln -s "$PUB/.claude/projects" "$HOME/.claude-alt/projects"
  run "$DEPLOY" --apply
  assert_success
  assert_equal "$(cat "$HOME/.claude/settings.json")" 'fleet'
  assert_equal "$(cat "$HOME/.claude/skills/one/SKILL.md")" 'skill'
  assert_equal "$(cat "$HOME/.claude/skills/two/refs/deep.md")" 'deep'
  assert_output --partial 'kept      ~/.claude/skills/cat/README.md: 1 tracked path(s) stow ignores'
  assert_equal "$(cat "$HOME/.claude/skills/cat/README.md")" 'about the category'
  [ ! -e "$HOME/.claude/skills/ops" ] || fail 'the repo layout of the skills was linked beside the flat links'
  assert_equal "$(cat "$HOME/.claude-alt/settings.json")" 'fleet'
  assert_equal "$(cat "$HOME/.claude-alt/projects/log")" 'log'
  assert_equal "$(git -C "$PUB" ls-files --others -- .claude)" ''
  run "$DEPLOY" --check
  assert_success
}

@test "an untracked file git does not ignore blocks the unfold, and nothing moves" {
  systemd_fold
  printf 'wip\n' > "$PUB/.config/systemd/user/wip.service"
  run "$DEPLOY" --apply
  assert_failure
  assert_output --partial 'SKIP  .config/systemd - 1 untracked path(s) git does not ignore'
  assert_output --partial '.config/systemd/user/wip.service'
  [ -L "$HOME/.config/systemd" ] || fail 'the fold was replaced despite the blocker'
  [ -L "$PUB/.config/systemd/user/default.target.wants/a.service" ] || fail 'runtime moved despite the blocker'
  [ -L "$PUB/.config/systemd/user/p.service" ] || fail 'a twin was removed despite the blocker'
}

@test "--missing never unfolds: that run is unattended" {
  systemd_fold
  run "$DEPLOY" --apply --missing
  assert_success
  [ -L "$HOME/.config/systemd" ] || fail '--missing unfolded a directory'
  [ -L "$PUB/.config/systemd/user/default.target.wants/a.service" ] || fail '--missing moved runtime'
}

@test "--only limits the repair to one directory" {
  systemd_fold
  radd "$PUB" .config/game/settings 's'
  stow_link "$HOME/.config/game" "$PUB/.config/game"
  printf 'save\n' > "$HOME/.config/game/save.dat"
  printf '%s\n' '/.config/game/*.dat' >> "$PUB/.git/info/exclude"
  run "$DEPLOY" --apply --only .config/game/
  assert_success
  [ ! -L "$HOME/.config/game" ] || fail 'the named directory was not unfolded'
  assert_equal "$(cat "$HOME/.config/game/save.dat")" 'save'
  [ -L "$HOME/.config/systemd" ] || fail 'a directory --only did not name was unfolded'
  run "$DEPLOY" --only
  assert_failure 2
}

@test "--only below a fold repairs that fold, and an absolute or dot path is refused" {
  systemd_fold
  run "$DEPLOY" --apply --only .config/systemd/user
  assert_success
  assert_output --partial 'unfolded  ~/.config/systemd'
  [ ! -L "$HOME/.config/systemd" ] || fail 'the fold above the named directory was not unfolded'
  for bad in "$HOME/.config" . ..; do
    run "$DEPLOY" --check --only "$bad"
    assert_failure 2
    assert_output --partial 'takes a path under ~, relative'
  done
}

# -- STALE: a dangling link into a checkout --

@test "a dangling link into a checkout is STALE, --apply --missing prunes it, a foreign one stays" {
  world
  ln -s ../../.dotfiles/.local/bin/gone "$HOME/.local/bin/gone"
  ln -s /nonexistent/elsewhere "$HOME/.local/bin/foreign"
  run "$DEPLOY" --check --missing
  assert_failure
  assert_output --regexp 'STALE +public +\.local/bin/gone +dangling'
  refute_output --partial 'foreign'
  run "$DEPLOY" --apply --missing
  assert_success
  assert_output --partial 'pruned    ~/.local/bin/gone'
  [ ! -L "$HOME/.local/bin/gone" ] || fail 'the stale link survived'
  [ -L "$HOME/.local/bin/foreign" ] || fail 'a link into no repo was pruned'
}

@test "a home link into a tracked crate link not built yet is kept, neither STALE nor MISSING (ar-8362)" {
  world
  track_symlink "$PUB" .local/bin/aq ../src/target/release/aq
  aq_crate
  ln -s ../../.dotfiles/.local/bin/aq "$HOME/.local/bin/aq"
  # The same name into somewhere else in the checkout is a stale link all the same.
  ln -s ../../.dotfiles/.local/old/aq2 "$HOME/.local/bin/aq2"
  track_symlink "$PUB" .local/bin/aq2 ../src/target/release/aq2
  run "$DEPLOY" --apply --missing
  assert_success
  assert_output --partial 'pruned    ~/.local/bin/aq2'
  refute_output --partial 'pruned    ~/.local/bin/aq '
  [ -L "$HOME/.local/bin/aq" ] || fail 'the home link into an unbuilt crate link was pruned'
  mkdir -p "$PUB/.local/src/target/release"
  printf 'built\n' >"$PUB/.local/src/target/release/aq"
  assert_equal "$(cat "$HOME/.local/bin/aq")" built
}

@test "--check fails on a tracked crate link with no binary, --missing leaves it, --apply cannot repair it, and its build clears it (ar-11431)" {
  world
  track_symlink "$PUB" .local/bin/aq ../src/target/release/aq
  aq_crate
  # A crate with a target/ of its own, and a link no crate in the checkout builds.
  track_symlink "$PUB" .local/bin/own ../src/own/target/release/own
  mkdir -p "$PUB/.local/src/own" && printf '[[bin]]\nname = "own"\n' >"$PUB/.local/src/own/Cargo.toml"
  track_symlink "$PUB" .local/bin/dead ../src/target/release/dead
  ln -s ../../.dotfiles/.local/bin/aq "$HOME/.local/bin/aq"
  ln -s ../../.dotfiles/.local/bin/own "$HOME/.local/bin/own"
  run "$DEPLOY" --check
  assert_failure 1
  assert_line --regexp '^  UNBUILT +public +\.local/bin/aq +the crate it links into is not built'
  assert_line --regexp '^  UNBUILT +public +\.local/bin/own +the crate it links into is not built'
  assert_line --regexp '^  UNBUILT +public +\.local/bin/dead +no crate in the checkout builds'
  run "$DEPLOY" --quiet
  assert_failure 1
  # A pass attaches links before it builds, so --missing does not count it, and keeps the home links.
  run "$DEPLOY" --apply --missing
  assert_success
  [ -L "$HOME/.local/bin/aq" ] && [ -L "$HOME/.local/bin/own" ] || fail 'a home link into an unbuilt crate link was pruned'
  run "$DEPLOY" --apply
  assert_failure 1
  assert_line --partial 'unbuilt   ~/.local/bin/aq: only a build makes it run'
  mkdir -p "$PUB/.local/src/target/release" "$PUB/.local/src/own/target/release"
  : >"$PUB/.local/src/target/release/aq" && : >"$PUB/.local/src/own/target/release/own"
  git -C "$PUB" rm -q --cached .local/bin/dead && rm "$PUB/.local/bin/dead"
  run "$DEPLOY" --check
  assert_success
}

# settling_world - the public checkout on main, three commits: base, a second file, then
# .local/bin/aq. ~/.local/bin/aq is linked, so any tree before the last commit leaves it dangling.
settling_world() {
  world
  local g=(git -C "$PUB" -c user.email=t@example.com -c user.name=tester)
  git -C "$PUB" symbolic-ref HEAD refs/heads/main
  "${g[@]}" commit -qm base
  radd "$PUB" .local/bin/second 'second'
  "${g[@]}" commit -qm second
  radd "$PUB" .local/bin/aq 'agent queue'
  "${g[@]}" commit -qm aq
  link .local/bin/second "$PUB"
  link .local/bin/aq "$PUB"
}

@test "mid-rebase, a link that dangles only because the tree is unsettled is held, not pruned" {
  settling_world
  # Stops after replaying "second": the tree lacks aq and rebase-merge/ is present.
  run git -C "$PUB" -c user.email=t@example.com -c user.name=tester rebase -q -x false HEAD~2
  assert_failure
  [ -d "$PUB/.git/rebase-merge" ] || fail 'the rebase did not stop'
  [ ! -e "$PUB/.local/bin/aq" ] || fail 'the stopped tree still has aq: the fixture tests nothing'
  run "$DEPLOY" --apply --missing
  assert_output --partial 'HELD  1 dangling link(s) into public'
  assert_output --partial 'mid-rebase'
  refute_output --partial 'pruned    ~/'
  [ -L "$HOME/.local/bin/aq" ] || fail 'the live link was pruned mid-rebase'
  git -C "$PUB" rebase --abort
  [ -e "$HOME/.local/bin/aq" ] || fail 'the link does not resolve once the rebase settles'
}

@test "on a detached HEAD or another branch, a dangling link is held; on main a removed file is pruned" {
  settling_world
  git -C "$PUB" checkout -q --detach HEAD~1
  run "$DEPLOY" --apply --missing
  assert_output --partial 'detached HEAD'
  [ -L "$HOME/.local/bin/aq" ] || fail 'the live link was pruned on a detached HEAD'
  # origin/HEAD names the default branch, as a clone records it.
  git -C "$PUB" update-ref refs/remotes/origin/main main
  git -C "$PUB" symbolic-ref refs/remotes/origin/HEAD refs/remotes/origin/main
  git -C "$PUB" checkout -q -b feature
  run "$DEPLOY" --apply --missing
  assert_output --partial 'on feature, not main'
  [ -L "$HOME/.local/bin/aq" ] || fail 'the live link was pruned on a feature branch'
  # Settled on main, with aq truly removed: the prune runs.
  git -C "$PUB" checkout -q main
  git -C "$PUB" -c user.email=t@example.com -c user.name=tester rm -q .local/bin/aq
  git -C "$PUB" -c user.email=t@example.com -c user.name=tester commit -qm 'drop aq'
  run "$DEPLOY" --apply --missing
  assert_success
  assert_output --partial 'pruned    ~/.local/bin/aq'
  refute_output --partial 'HELD'
  [ ! -L "$HOME/.local/bin/aq" ] || fail 'a file removed on the settled default branch kept its link'
}

# gcommit <repo> <message> - commit that repo's index.
gcommit() { git -C "$1" -c user.email=t@example.com -c user.name=tester commit -qm "$2"; }

@test "a dangling link in a directory whose last tracked file was retired is STALE, and pruned (ar-11203)" {
  world
  # One directory deleted whole, one moved whole to another path, a level down each.
  radd "$PUB"  .config/gone/lib/a.sh 'a'
  radd "$PRIV" .config/old/lib/b.sh  'b'
  gcommit "$PUB" base
  gcommit "$PRIV" base
  link .config/gone/lib/a.sh "$PUB"
  link .config/old/lib/b.sh  "$PRIV"
  ln -s /nonexistent/elsewhere "$HOME/.config/gone/lib/foreign"
  printf 'mine\n' > "$HOME/.config/gone/lib/notes"
  git -C "$PUB" rm -qr .config/gone
  git -C "$PRIV" mv .config/old .config/new
  gcommit "$PUB" 'retire gone'
  gcommit "$PRIV" 'move old'
  link .config/new/lib/b.sh "$PRIV"
  run "$DEPLOY" --check
  assert_failure
  assert_output --regexp 'STALE +public +\.config/gone/lib/a\.sh +dangling'
  assert_output --regexp 'STALE +private +\.config/old/lib/b\.sh +dangling'
  refute_output --partial 'foreign'
  run "$DEPLOY" --apply --missing
  assert_success
  assert_output --partial 'pruned    ~/.config/gone/lib/a.sh'
  assert_output --partial 'pruned    ~/.config/old/lib/b.sh'
  [ ! -L "$HOME/.config/gone/lib/a.sh" ] || fail 'the link in the retired directory survived'
  [ ! -L "$HOME/.config/old/lib/b.sh" ] || fail 'the link in the moved directory survived'
  [ -L "$HOME/.config/gone/lib/foreign" ] || fail 'a link into no repo was pruned'
  assert_equal "$(cat "$HOME/.config/gone/lib/notes")" 'mine'
}

@test "a history git cannot read is named, and the deploy paths are still checked (ar-11203)" {
  world
  radd "$PUB" .config/gone/a.sh 'a'
  gcommit "$PUB" base
  git -C "$PUB" rm -qr .config/gone
  gcommit "$PUB" 'retire gone'
  local parent; parent="$(git -C "$PUB" rev-parse HEAD~1)"
  rm -f "$PUB/.git/objects/${parent:0:2}/${parent:2}"
  run "$DEPLOY" --check
  assert_success
  assert_output --partial 'NOT CHECKED - the history of ~/.dotfiles cannot be read'
}

@test "--apply keeps the retired directories, and a later run reads only the commits since (ar-11203)" {
  world
  radd "$PUB" .config/one/a.sh 'a'
  radd "$PUB" .config/two/b.sh 'b'
  gcommit "$PUB" base
  git -C "$PUB" rm -qr .config/one
  gcommit "$PUB" 'retire one'
  local memo="$HOME/.local/state/dotfiles-deploy/retired/public"
  run "$DEPLOY" --check --missing
  [ ! -e "$memo" ] || fail '--check wrote the list'
  link .config/two/b.sh "$PUB"
  run "$DEPLOY" --apply --missing
  assert_success
  [ -s "$memo" ] || fail '--apply kept no list'
  git -C "$PUB" rm -qr .config/two
  gcommit "$PUB" 'retire two'
  # With the first commit gone a walk of the whole history fails: only the kept list can name one.
  local first; first="$(git -C "$PUB" rev-parse HEAD~2)"
  rm -f "$PUB/.git/objects/${first:0:2}/${first:2}"
  mkdir -p "$HOME/.config/one"
  ln -s ../../.dotfiles/.config/one/a.sh "$HOME/.config/one/a.sh"
  run "$DEPLOY" --apply --missing
  assert_success
  refute_output --partial 'NOT CHECKED'
  assert_output --partial 'pruned    ~/.config/one/a.sh'
  assert_output --partial 'pruned    ~/.config/two/b.sh'
}

@test "a kept list whose commit the repo no longer has is read again in full (ar-11203)" {
  world
  radd "$PUB" .config/gone/a.sh 'a'
  gcommit "$PUB" base
  link .config/gone/a.sh "$PUB"
  git -C "$PUB" rm -qr .config/gone
  gcommit "$PUB" 'retire gone'
  mkdir -p "$HOME/.local/state/dotfiles-deploy/retired"
  printf '%s\0' 0123456789012345678901234567890123456789 > "$HOME/.local/state/dotfiles-deploy/retired/public"
  run "$DEPLOY" --apply --missing
  assert_success
  assert_output --partial 'pruned    ~/.config/gone/a.sh'
}

# -- RUNTIME: a directory link to a checkout directory no repo tracks --

# runtime_dir - a tool's state dir that lives in the public checkout through a directory link:
# every file in it ignored, nothing in it tracked by either repo.
runtime_dir() {
  world
  mkdir -p "$PUB/.local/tooldata"
  echo 'state' > "$PUB/.local/tooldata/cache.db"
  printf '%s\n' '/.local/tooldata/' >> "$PUB/.git/info/exclude"
  ln -s ../.dotfiles/.local/tooldata "$HOME/.local/tooldata"
}

@test "a directory link to a checkout dir no repo tracks is RUNTIME, and --apply moves it out" {
  runtime_dir
  run "$DEPLOY" --check --missing
  refute_output --partial 'tooldata'
  run "$DEPLOY" --check
  assert_failure
  assert_output --regexp 'RUNTIME +public +\.local/tooldata '
  run "$DEPLOY" --apply
  assert_success
  assert_output --partial 'moved     ~/.local/tooldata out of the checkout'
  [ -d "$HOME/.local/tooldata" ] && [ ! -L "$HOME/.local/tooldata" ] || fail 'not a real dir'
  assert_equal "$(cat "$HOME/.local/tooldata/cache.db")" 'state'
  [ ! -e "$PUB/.local/tooldata" ] || fail 'the runtime dir is still in the checkout'
  run "$DEPLOY" --check
  assert_success
}

@test "a dir the other repo tracks, or a clone kept in the checkout, is not RUNTIME" {
  runtime_dir
  # The private repo tracks it, stow-ignored on this OS (the .config/launchd case).
  printf '%s\n' '^/\.local/tooldata$' >> "$PRIV/.stow-local-ignore"
  radd "$PRIV" .local/tooldata/plist 'mac only'
  mkdir -p "$PUB/.local/proj/.git"
  ln -s ../.dotfiles/.local/proj "$HOME/.local/proj"
  run "$DEPLOY" --check
  refute_output --partial 'RUNTIME'
}

@test "an untracked file git does not ignore blocks the RUNTIME move" {
  runtime_dir
  sed -i 's|^/\.local/tooldata/$||' "$PUB/.git/info/exclude"
  run "$DEPLOY" --apply
  assert_failure
  assert_output --partial 'SKIP  .local/tooldata'
  [ -L "$HOME/.local/tooldata" ] || fail 'the link was removed despite the block'
  assert_equal "$(cat "$PUB/.local/tooldata/cache.db")" 'state'
}

# ── things that must never enter the manifest ────────────────────────────────

@test "a deployed TRACKED SYMLINK is not diffed" {
  # git stores a symlink as a mode-120000 blob holding the link target, so comparing one to
  # the resolved file on disk always reports a difference. 15 false positives came from
  # systemd .wants/ entries alone the last time someone tried; dotfiles-drift skips them
  # for the same reason.
  world
  track_symlink "$PRIV" .local/bin/linky privtool
  assert_equal "$(git -C "$PRIV" ls-files -s -- .local/bin/linky | cut -d' ' -f1)" '120000'
  link .local/bin/linky "$PRIV"
  run "$DEPLOY" --check
  assert_success
  refute_output --partial 'linky'
  assert_output --partial 'all 3 deploy path(s)'
}

@test "a TRACKED SYMLINK with nothing in \$HOME is MISSING, and --missing links it" {
  world
  track_symlink "$PRIV" .local/bin/linky privtool
  run "$DEPLOY" --check
  assert_failure
  assert_output --regexp 'MISSING +private +\.local/bin/linky'
  run "$DEPLOY" --apply --missing
  assert_success
  assert_equal "$(readlink "$HOME/.local/bin/linky")" '../../.dotfiles-private/.local/bin/linky'
  assert_equal "$(cat "$HOME/.local/bin/linky")" 'private tool v2'
}

@test "a TRACKED SYMLINK that dangles in its repo, or stow ignores, is not a finding" {
  world
  track_symlink "$PRIV" .local/bin/dead not-checked-out
  printf '%s\n' '^/\.local/bin/skipped$' >> "$PRIV/.stow-local-ignore"
  track_symlink "$PRIV" .local/bin/skipped privtool
  run "$DEPLOY" --check
  assert_success
  n_with="${output##*all }"
  git -C "$PRIV" rm -q --cached .local/bin/dead
  run "$DEPLOY" --check
  assert_success
  assert_equal "${output##*all }" "$n_with"
}

# add_submodule <repo> <path> - a gitlink: a nested repo with a file and a subdirectory.
add_submodule() {
  local d="$1/$2"
  mkdir -p "$d/bin"
  git -C "$d" init -q
  printf 'readme\n' > "$d/README"
  printf 'x\n' > "$d/bin/x"
  git -C "$d" add . && git -C "$d" -c user.email=t@example.com -c user.name=tester commit -qm sub
  git -C "$1" add -- "$2" 2>/dev/null
  assert_equal "$(git -C "$1" ls-files -s -- "$2" | cut -d' ' -f1)" '160000'
}

@test "a submodule stow laid out per file is MIRROR, and --apply makes it one directory link" {
  # `stow --no-folding` lays a gitlink out file by file, and its .git link is a gitfile read from
  # the wrong place: the installer's stow did it to ~/.local/src/gungan (ar-6981).
  world
  add_submodule "$PUB" .local/src/sub
  for p in README bin/x .git; do link ".local/src/sub/$p" "$PUB"; done
  mkdir -p "$HOME/.local/src/sub/ci"
  ln -s ../../../../.dotfiles/.local/src/sub/ci/gone "$HOME/.local/src/sub/ci/gone"
  run "$DEPLOY" --check
  assert_failure
  assert_output --regexp 'MIRROR +public +\.local/src/sub +served by .*per-file links'
  run "$DEPLOY" --apply
  assert_success
  assert_equal "$(readlink "$HOME/.local/src/sub")" '../../.dotfiles/.local/src/sub'
  assert_equal "$(cat "$HOME/.local/src/sub/bin/x")" 'x'
}

@test "a directory at a submodule path holding a file or a foreign link is refused, and kept" {
  world
  add_submodule "$PUB" .local/src/sub
  link .local/src/sub/README "$PUB"
  printf 'mine\n' > "$HOME/.local/src/sub/notes"
  run "$DEPLOY" --apply
  assert_failure
  assert_output --partial 'SKIP  .local/src/sub'
  assert_equal "$(cat "$HOME/.local/src/sub/notes")" 'mine'
  rm "$HOME/.local/src/sub/notes"
  ln -s ../../../elsewhere "$HOME/.local/src/sub/other"
  run "$DEPLOY" --apply
  assert_failure
  assert_output --partial 'SKIP  .local/src/sub'
  [ -L "$HOME/.local/src/sub/other" ] || fail 'the foreign link was removed'
}

# ── refusals ─────────────────────────────────────────────────────────────────

@test "a path deployed by BOTH repos is a hard error, not a precedence rule" {
  world
  radd "$PUB"  .local/bin/contested 'public version'
  radd "$PRIV" .local/bin/contested 'private version'
  run "$DEPLOY" --check
  assert_equal "$status" 2
  assert_output --partial 'CONFLICT'
  assert_output --partial '.local/bin/contested'
  assert_output --partial 'public'
  assert_output --partial 'private'
}

@test "a TRACKED SYMLINK in one repo and a file in the other is the same hard error" {
  world
  radd "$PUB" .local/bin/real 'real'
  track_symlink "$PUB" .local/bin/contested real
  radd "$PRIV" .local/bin/contested 'private version'
  run "$DEPLOY" --check
  assert_equal "$status" 2
  assert_output --partial 'CONFLICT'
  assert_output --partial '.local/bin/contested'
}

@test "a dual-ownership refusal happens BEFORE anything is written" {
  world
  radd "$PRIV" .local/bin/svc 'tracked'
  mirror_into_public .local/bin/svc 'running'
  radd "$PUB"  .local/bin/contested 'public version'
  radd "$PRIV" .local/bin/contested 'private version'
  run "$DEPLOY" --apply
  assert_equal "$status" 2
  [ ! -L "$PUB/.local/bin/svc" ] || fail 'it repaired something while refusing to run'
  assert_equal "$(cat "$PUB/.local/bin/svc")" 'running'
}

@test "a repo that enumerates ZERO tracked files is a refusal, not a clean run" {
  world
  rm -rf "$PRIV"
  mkdir -p "$PRIV"
  git -C "$PRIV" init -q
  run "$DEPLOY" --check
  assert_equal "$status" 2
  assert_output --partial 'ZERO tracked files'
}

@test "no repos at all is a refusal, not a clean run" {
  run env DOTFILES="$HOME/nope" DOTFILES_PRIVATE="$HOME/also-nope" "$DEPLOY" --check
  assert_equal "$status" 2
  assert_output --partial 'manifest is EMPTY'
}

@test "it refuses to replace a deployed copy that is itself TRACKED source" {
  # The guard on every write. Here the public repo tracks the file but stow-ignores it, so
  # it is not a public deploy path -- yet it is what $HOME resolves to for a private path.
  # Converting it would delete real source out of a real repo.
  mkrepo "$PUB"  '^/\.git$' '^/\.config/waybar$'
  mkrepo "$PRIV" '^/\.git$' '^/\.stow-local-ignore$'
  radd "$PUB"  .local/bin/pubtool          'public tool'
  radd "$PUB"  .config/waybar/style.css    'the public tracked css'
  radd "$PRIV" .config/waybar/style.css    'the private tracked css'
  link .local/bin/pubtool "$PUB"
  # A file link, not a fold: under a fold the unfold refuses first (its blocker test).
  mkdir -p "$HOME/.config/waybar"
  stow_link "$HOME/.config/waybar/style.css" "$PUB/.config/waybar/style.css"
  run "$DEPLOY" --apply
  assert_failure
  assert_output --partial 'TRACKED'
  assert_output --partial 'DID NOT CONVERGE'
  [ -f "$PUB/.config/waybar/style.css" ] && [ ! -L "$PUB/.config/waybar/style.css" ] \
    || fail 'it deleted tracked repo source'
  assert_equal "$(cat "$PUB/.config/waybar/style.css")" 'the public tracked css'
}

@test "an unknown argument is rejected rather than treated as data" {
  world
  run "$DEPLOY" --repair-everything
  assert_equal "$status" 2
  assert_output --partial 'unknown argument'
}

# ── git WORKTREES ────────────────────────────────────────────────────────────
# The repo-detection test used to be `[ -d "$dir/.git" ]`, which is false for a worktree
# because there `.git` is a regular FILE holding a `gitdir:` pointer. Since worktrees are
# the working convention here, the tool could not be pointed at one - which is exactly when
# you want it, to preview a change before landing it. Observed before the fix:
#
#   dotfiles-deploy: NOT CHECKED - private repo at .../wt-priv is absent or not a git repo
#   dotfiles-deploy: clean - all 1 deploy path(s) resolve to their tracked source
#
# Exit 0, the word "clean", and half the world never looked at. That is the house failure
# mode again, and the reason these tests assert on the deploy-path COUNT and on the absence
# of "NOT CHECKED" rather than only on the exit code.

@test "a PRIVATE repo that is a git worktree is examined, not skipped" {
  world_wt_private
  run "$DEPLOY" --check
  assert_success
  refute_output --partial 'NOT CHECKED'
  # 2, not 1: pubtool AND privtool. The old code dropped the whole private side and still
  # printed "clean", so the count is the assertion that can actually tell them apart.
  assert_output --partial 'all 2 deploy path(s)'
}

@test "a PUBLIC repo that is a git worktree is examined, not skipped" {
  mkrepo_worktree "$PUB"  '^/\.git$' '^/\.stow-local-ignore$' '^/README\.md$'
  mkrepo          "$PRIV" '^/\.git$' '^/\.stow-local-ignore$' '^/README\.md$'
  radd "$PUB"  .local/bin/pubtool   'public tool v1'
  radd "$PRIV" .local/bin/privtool  'private tool v2'
  link .local/bin/pubtool  "$PUB"
  link .local/bin/privtool "$PRIV"
  run "$DEPLOY" --check
  assert_success
  refute_output --partial 'NOT CHECKED'
  assert_output --partial 'all 2 deploy path(s)'
}

@test "a MIRROR is still detected when the owning repo is a worktree" {
  # The finding this tool exists for, over the fixture that used to be invisible.
  world_wt_private
  radd "$PRIV" .local/bin/svc 'tracked'
  mirror_into_public .local/bin/svc 'running'
  run "$DEPLOY" --check
  assert_failure
  assert_output --partial 'MIRROR'
  assert_output --partial '.local/bin/svc'
  assert_output --partial 'CONTENT DIFFERS'
}

@test "--apply CONVERGES against a worktree, and serves the tracked content" {
  world_wt_private
  radd "$PRIV" .local/bin/svc 'tracked'
  mirror_into_public .local/bin/svc 'running'
  run "$DEPLOY" --apply
  assert_success
  assert_output --partial 'converged'
  assert_equal "$(cat "$HOME/.local/bin/svc")" 'tracked'
  run "$DEPLOY" --check
  assert_success
  assert_output --partial 'clean'
}

@test "the refuse-to-delete-tracked-source guard holds when the repo is a worktree" {
  # The blast-radius case, and the reason the fix had to reach tracked_somewhere() too and
  # not just the manifest builder. That guard also asked `[ -d "$repo/.git" ]`, so with a
  # worktree it saw no repo, answered "not tracked", and the write went ahead - deleting a
  # real file out of a real repo, which is the worst thing this tool can do.
  #
  # Here the public repo TRACKS .config/waybar/style.css but stow-ignores it, so it is not a
  # public deploy path, yet it is what $HOME resolves to for the private path of the same
  # name. Converting it would destroy public source.
  mkrepo_worktree "$PUB"  '^/\.git$' '^/\.config/waybar$'
  mkrepo          "$PRIV" '^/\.git$' '^/\.stow-local-ignore$'
  radd "$PUB"  .local/bin/pubtool          'public tool'
  radd "$PUB"  .config/waybar/style.css    'the public tracked css'
  radd "$PRIV" .config/waybar/style.css    'the private tracked css'
  link .local/bin/pubtool "$PUB"
  # A file link, not a fold: under a fold the unfold refuses first (its blocker test).
  mkdir -p "$HOME/.config/waybar"
  stow_link "$HOME/.config/waybar/style.css" "$PUB/.config/waybar/style.css"

  run "$DEPLOY" --apply
  assert_failure
  assert_output --partial 'TRACKED'
  assert_output --partial 'DID NOT CONVERGE'
  [ -f "$PUB/.config/waybar/style.css" ] && [ ! -L "$PUB/.config/waybar/style.css" ] \
    || fail 'it deleted tracked repo source out of a worktree'
  assert_equal "$(cat "$PUB/.config/waybar/style.css")" 'the public tracked css'
}

@test "a SUBDIRECTORY of a repo is still not a repo, worktree or not" {
  # The strictness the old `-d "$dir/.git"` test bought, which must survive the fix. A
  # mistyped DOTFILES_PRIVATE pointing inside some unrelated checkout must be rejected, not
  # silently adopted as a dotfiles repo - `rev-parse --git-dir` alone would accept it.
  world_wt_private
  run env DOTFILES_PRIVATE="$PRIV/.local" "$DEPLOY" --check
  assert_success
  assert_output --partial 'NOT CHECKED'
  assert_output --partial 'private'
}

# ── the machine-readable surfaces ────────────────────────────────────────────

@test "--quiet prints nothing and signals only through the exit code" {
  world
  run "$DEPLOY" --quiet
  assert_success
  assert_output ''
  radd "$PRIV" .local/bin/svc 'tracked'
  mirror_into_public .local/bin/svc 'running'
  run "$DEPLOY" --quiet
  assert_failure
  assert_output ''
}

@test "--json emits one record per finding with the documented keys" {
  world
  radd "$PRIV" .local/bin/svc 'tracked'
  mirror_into_public .local/bin/svc 'running'
  run "$DEPLOY" --json
  assert_failure
  assert_output --partial '"status":"MIRROR"'
  assert_output --partial '"repo":"private"'
  assert_output --partial '"path":".local/bin/svc"'
  assert_output --partial '"deployed_from"'
  assert_output --regexp '"deploy_paths":[0-9]+'
}

@test "--help prints the header and exits 0 without reading any repo" {
  run env DOTFILES="$HOME/nope" DOTFILES_PRIVATE="$HOME/also-nope" "$DEPLOY" --help
  assert_success
  assert_output --partial 'dotfiles-deploy'
  assert_output --partial '--apply'
}

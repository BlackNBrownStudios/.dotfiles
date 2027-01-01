#!/usr/bin/env bats
# lib/dotfiles-repos.sh is the one owner of where the two dotfiles repos are. No script under
# .local/bin or .local/src spells the default itself ($HOME/.dotfiles, $HOME/.dotfiles-private),
# and none reads a second env name for it (DOTFILES_DIR, DOTFILES_ROOT): a copy of a default drifts,
# and the stale copy is the one a worktree run reads. The files that cannot source the lib are
# listed here, each with its reason in a comment at the top of the file itself.

setup() {
  load '../vendor/bats-support/load'
  load '../vendor/bats-assert/load'
  ROOT="$(cd "$BATS_TEST_DIRNAME/../.." && pwd)"
  # The rescue for a broken host, run before the stow (or on a phone or Windows host with no clone yet), or zsh, or naming a remote host's clone: none can source the lib.
  ALLOW=(
    .local/bin/fleet-bootstrap
    .local/bin/termux-bins
    .local/bin/termux-fleet-onboard
    .local/bin/work-deploy
    .local/src/fzf/dev.sh
    .local/src/installation_scripts/bootstrap.sh
    .local/src/installation_scripts/base_functions.sh
    .local/src/installation_scripts/mac/install_mac.sh
    .local/src/installation_scripts/linux/install_wsl.sh
    .local/src/installation_scripts/linux/install_arch.sh
    .local/src/installation_scripts/windows/apply_configs.ps1
  )
}

PATTERN='\$\{?HOME\}?/\.dotfiles(-private)?\b'

# inline_defaults ROOT -> "file:line: text" for each code line (not a comment, not in a .md) under
# ROOT/.local/bin and ROOT/.local/src that spells the default, minus the lib and the allowlist.
inline_defaults() {
  local root="$1" hit file skip a
  while IFS= read -r hit; do
    file="${hit%%:*}"
    [ "$file" != ".local/lib/dotfiles-repos.sh" ] || continue
    skip=0
    for a in "${ALLOW[@]}"; do [ "$file" != "$a" ] || skip=1; done
    [ "$skip" = 0 ] || continue
    printf '%s\n' "$hit"
  done < <(cd "$root" && grep -rEn --exclude='*.md' -- "$PATTERN" .local/bin .local/src 2>/dev/null |
    sed 's#^\./##' | grep -Ev '^[^:]+:[0-9]+:[[:space:]]*(#|//)')
}

@test "no script outside the lib and the allowlist spells the repo default" {
  run inline_defaults "$ROOT"
  assert_output ""
}

@test "every allowlisted file exists, says why it cannot source the lib, and still needs the exception" {
  local f
  for f in "${ALLOW[@]}"; do
    [ -f "$ROOT/$f" ] || fail "$f is allowlisted but gone"
    grep -q 'cannot source lib/dotfiles-repos.sh' "$ROOT/$f" || fail "$f has no comment saying why it is allowlisted"
    grep -Eq "$PATTERN" "$ROOT/$f" || fail "$f no longer spells the default: drop it from the allowlist"
  done
}

@test "the lib is where the defaults are set" {
  run grep -c 'PUB_STOWED="\$HOME/.dotfiles"' "$ROOT/.local/lib/dotfiles-repos.sh"
  assert_output 1
  run grep -c 'PRIV_STOWED="\$HOME/.dotfiles-private"' "$ROOT/.local/lib/dotfiles-repos.sh"
  assert_output 1
}

@test "DOTFILES and DOTFILES_PRIVATE are the only env names: no DOTFILES_DIR or DOTFILES_ROOT" {
  run bash -c 'cd "$1" && git ls-files -z | xargs -0 grep -nE "\bDOTFILES_(DIR|ROOT)\b" -- 2>/dev/null | grep -v "^tests/unit/dotfiles_repos_owner.bats:"' _ "$ROOT"
  assert_output ""
}

# Negative control: the scan is only worth something if it fails when a copy comes back.
@test "negative control: an inline default in a .local/bin script is reported" {
  mkdir -p "$BATS_TEST_TMPDIR/t/.local/bin" "$BATS_TEST_TMPDIR/t/.local/src/x"
  printf '#!/usr/bin/env bash\nREPO="${DOTFILES:-$HOME/.dotfiles}"\n' >"$BATS_TEST_TMPDIR/t/.local/bin/newtool"
  printf '#!/usr/bin/env bash\nP="$HOME/.dotfiles-private/x"\n' >"$BATS_TEST_TMPDIR/t/.local/src/x/other.sh"
  run inline_defaults "$BATS_TEST_TMPDIR/t"
  assert_line '.local/bin/newtool:2:REPO="${DOTFILES:-$HOME/.dotfiles}"'
  assert_line '.local/src/x/other.sh:2:P="$HOME/.dotfiles-private/x"'
}

@test "negative control: a comment, a .md, the lib and an allowlisted file are not reported" {
  mkdir -p "$BATS_TEST_TMPDIR/t/.local/bin" "$BATS_TEST_TMPDIR/t/.local/lib" "$BATS_TEST_TMPDIR/t/.local/src/fzf"
  printf '#!/usr/bin/env bash\n# see $HOME/.dotfiles/x\n' >"$BATS_TEST_TMPDIR/t/.local/bin/ok"
  printf 'the literal $HOME/.dotfiles/x is banned\n' >"$BATS_TEST_TMPDIR/t/.local/src/NOTES.md"
  printf 'PUB_STOWED="$HOME/.dotfiles"\n' >"$BATS_TEST_TMPDIR/t/.local/lib/dotfiles-repos.sh"
  printf 'dirs=("$HOME/.dotfiles")\n' >"$BATS_TEST_TMPDIR/t/.local/src/fzf/dev.sh"
  run inline_defaults "$BATS_TEST_TMPDIR/t"
  assert_output ""
}

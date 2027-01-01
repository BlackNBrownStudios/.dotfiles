#!/usr/bin/env bats
# dotfiles-drift -- is what is MERGED actually what is RUNNING?
#
# This is the detector the rest of the deploy story leans on: the `deploy-drift`
# sentinel watch runs `dotfiles-drift --quiet` every 6h and is the only thing
# that reports "merged is not deployed". Until now it had no tests at all, which
# is a poor property for the one check nobody else double-checks.
#
# The tests are written around the MIRROR class, because that is the one that
# actually cost six weeks: the private overlay's watch-companion-loop had been
# merged since June while a stale gitignored physical copy in the PUBLIC tree was
# what stow linked and what the daemon executed.
#
# The load-bearing case is `duplicate that still MATCHES`. Before 2026-08-09 the
# check only fired once the two copies DIFFERED, which is one commit too late:
# a byte-identical copy is not convergence, it is drift that has not happened
# yet, and nothing runs between "copy made" and "private repo moves on" to
# notice. Every MIRROR incident on record began life as a matching copy.
#
# Everything here is throwaway git repos under $BATS_TEST_TMPDIR. No daemon, no
# server, no network, host-safe.

bats_require_minimum_version 1.5.0

setup() {
  load '../vendor/bats-support/load'
  load '../vendor/bats-assert/load'
  load '../helpers/sandbox'
  sandbox_init basic

  # No global git config under the sandbox HOME (same reason as tests/unit/worktree/*.bats).
  export GIT_AUTHOR_NAME=t GIT_AUTHOR_EMAIL=t@example.com
  export GIT_COMMITTER_NAME=t GIT_COMMITTER_EMAIL=t@example.com

  DRIFT="$REPO_ROOT/.local/bin/dotfiles-drift"

  PUB="$SANDBOX/pub"
  PRIV="$SANDBOX/priv"
  make_repo "$PUB"
  make_repo "$PRIV"

  # The subject reads both roots from the environment, which is the whole reason
  # this is testable without touching the real ~/.dotfiles.
  export DOTFILES="$PUB" DOTFILES_PRIVATE="$PRIV"
  export DRIFT PUB PRIV

  # The grace reads dotfiles-autopull's lock wait and build budget, so a test that ages a merge by a
  # fixed amount pins both: the real defaults grew past an hour (ar-10550, 6000 s) and every test
  # that aged a merge 3600 s read it as a pull in flight.
  export DOTFILES_AUTOPULL_LOCK_SECS=60 DOTFILES_AUTOPULL_BUILD_SECS=60
}

# A repo with a real origin so origin/main resolves and `rev-list HEAD..origin/main`
# behaves. Bare + clone rather than a fake ref, so BEHIND is exercised for real.
make_repo() {
  local work="$1" origin="$1.git"
  git init --quiet --bare -b main "$origin"
  git init --quiet -b main "$work"
  printf 'seed\n' > "$work/seed.txt"
  git -C "$work" add seed.txt
  git -C "$work" commit --quiet -m seed
  git -C "$work" remote add origin "$origin"
  git -C "$work" push --quiet -u origin main
}

# remake_as_worktree <dir> -- replace the repo setup() built at <dir> with a git WORKTREE of
# an equivalent repo, so the same fixtures can be pointed at one.
#
# In a worktree `.git` is a regular FILE holding `gitdir: <main>/.git/worktrees/<name>`, so
# every `[ -d "$repo/.git" ]` test is false and the check it guards simply returns. Since
# worktrees are the working convention in these repos, that was the detector declining to
# look at exactly the tree someone was working in - and saying nothing about it, so the run
# still printed "clean".
#
# Base repo and worktree both live under $BATS_TEST_TMPDIR. Nothing is registered against
# the real checkout, so there is nothing to remove or `git worktree prune` in teardown.
# The worktree is the one holding `main`, and the base is left DETACHED. That is the shape
# these repos are actually used in - the branch you work on is checked out in the worktree,
# not in the original clone - and it is load-bearing here: with the worktree on a side
# branch, `git push origin main` from it would push the base's stale `main` and origin/main
# would never move, so every MIRROR assertion would pass or fail for the wrong reason.
remake_as_worktree() {
  local dir="$1" base="$1.base"
  rm -rf "$dir" "$dir.git"
  make_repo "$base"
  git -C "$base" checkout --quiet --detach
  git -C "$base" worktree add --quiet "$dir" main
  [ -f "$dir/.git" ] && [ ! -d "$dir/.git" ] \
    || fail "fixture is not a worktree: $dir/.git must be a regular file"
  [ "$(git -C "$dir" rev-parse --abbrev-ref HEAD)" = main ] \
    || fail "fixture worktree is not on main"
}

# Track a deploy-path file in the PRIVATE repo -- the shape check_mirror scans for.
priv_tracks() {
  local rel="$1" body="$2"
  mkdir -p "$PRIV/$(dirname "$rel")"
  printf '%s\n' "$body" > "$PRIV/$rel"
  git -C "$PRIV" add "$rel"
  git -C "$PRIV" commit --quiet -m "add $rel"
  git -C "$PRIV" push --quiet origin main
}

# The deployed state in the PUBLIC tree: the wrong shape (a copy) and the right
# one (a link to the owning repo). These are the two states the whole MIRROR
# class is about, so they get a name each.
pub_copy() {
  local rel="$1" body="$2"
  mkdir -p "$PUB/$(dirname "$rel")"
  printf '%s\n' "$body" > "$PUB/$rel"
}
pub_link() {
  local rel="$1"
  mkdir -p "$PUB/$(dirname "$rel")"
  ln -sfn "$PRIV/$rel" "$PUB/$rel"
}

# Satisfy the LINK check so a test can assert on MIRROR alone. check_links wants
# every tracked .local/{bin,lib} path to resolve under $HOME.
link_into_home() {
  local rel="$1"
  mkdir -p "$HOME/$(dirname "$rel")"
  ln -sfn "$PUB/$rel" "$HOME/$rel"
}

# ---------------------------------------------------------------- clean state

@test "a symlink at the public path is CORRECT and reports no drift" {
  priv_tracks .local/bin/runner 'v2'
  pub_link .local/bin/runner
  link_into_home .local/bin/runner

  run "$DRIFT"
  assert_success
  assert_output --partial 'clean'
  refute_output --partial 'MIRROR'
}

# NEGATIVE CONTROL for the test above: same tree, same paths, the ONLY difference
# is copy-vs-link. If this did not fire, the "clean" assertion would be vacuous --
# it would be passing because the scanner saw nothing, not because the state is
# right. That failure mode (a gate reporting success on an empty input list) has
# bitten this repo before, so the pair is asserted together.
@test "...and the same tree with a COPY instead of a link does fire" {
  priv_tracks .local/bin/runner 'v2'
  pub_copy .local/bin/runner 'v2'
  link_into_home .local/bin/runner

  run "$DRIFT"
  assert_failure
  assert_output --partial 'MIRROR'
  assert_output --partial '.local/bin/runner'
}

# ---------------------------------------------------------------- MIRROR

@test "MIRROR: a deployed copy that DIFFERS from the tracked source is reported" {
  priv_tracks .local/bin/runner 'v2-merged'
  pub_copy .local/bin/runner 'v1-stale'     # the six-week outage, in miniature
  link_into_home .local/bin/runner

  run "$DRIFT"
  assert_failure
  assert_output --partial 'MIRROR'
  assert_output --partial 'differs from tracked source'
}

# THE REGRESSION TEST for 2026-08-09. This case was SILENT before: the old check
# ran a diff and only spoke when it failed, so a duplicate whose content still
# matched passed as converged. It is not converged -- it is one private commit
# away from the test above, with nothing in between to report it.
@test "MIRROR: a duplicate that still MATCHES is drift-in-waiting and is reported" {
  priv_tracks .local/bin/runner 'identical'
  pub_copy .local/bin/runner 'identical'    # byte-for-byte the tracked content
  link_into_home .local/bin/runner

  run "$DRIFT"
  assert_failure
  assert_output --partial 'MIRROR'
  assert_output --partial 'drifts on the next private commit'
}

# ...and the state it warns about really is one commit away. This asserts the
# WHY rather than the message: make the private repo move, re-run, and the same
# untouched public file is now the acute "differs" case.
@test "MIRROR: the matching duplicate becomes a real difference on the next private commit" {
  priv_tracks .local/bin/runner 'identical'
  pub_copy .local/bin/runner 'identical'
  link_into_home .local/bin/runner

  run "$DRIFT"
  assert_output --partial 'drifts on the next private commit'

  priv_tracks .local/bin/runner 'moved-on'           # nobody touched the public copy

  run "$DRIFT"
  assert_failure
  assert_output --partial 'differs from tracked source'
}

@test "MIRROR: a git-side symlink (mode 120000) is not a mirror" {
  mkdir -p "$PRIV/.local/bin"
  ln -sfn /some/where "$PRIV/.local/bin/runner"
  git -C "$PRIV" add .local/bin/runner
  git -C "$PRIV" commit --quiet -m 'add link'
  git -C "$PRIV" push --quiet origin main
  pub_copy .local/bin/runner 'anything'
  link_into_home .local/bin/runner

  run "$DRIFT"
  refute_output --partial 'MIRROR'
}

# ---------------------------------------------------------------- BEHIND

# merged_not_checked_out <arrived-secs-ago> [<committed-secs-ago>]: a commit that reached PUB's
# origin/main <arrived-secs-ago> ago (the reflog entry the push writes is stamped with
# GIT_COMMITTER_DATE) and that PUB has not checked out. Its committer date defaults to the arrival.
merged_not_checked_out() {
  local now; now="$(date +%s)"
  printf 'later\n' > "$PUB/seed.txt"
  GIT_COMMITTER_DATE="@$(( now - ${2:-$1} )) +0000" git -C "$PUB" commit --quiet -am later
  GIT_COMMITTER_DATE="@$(( now - $1 )) +0000" git -C "$PUB" push --quiet origin main
  git -C "$PUB" reset --hard --quiet HEAD~1
}

@test "BEHIND: a checkout below origin/main is reported" {
  merged_not_checked_out 3600

  run "$DRIFT"
  assert_failure
  assert_output --partial 'BEHIND'
  assert_output --partial '1 commit(s)'
}

@test "BEHIND: a merge younger than the autopull lock wait is a pull in flight, not drift" {
  # 2026-11-20: the watch tripped on a 29s-old merge that dotfiles-autopull checked out 91s later.
  # The whole origin/main reflog is younger than the grace here, so this also pins git's
  # "log only goes back to" fallback: it resolves to the seed, which HEAD has.
  merged_not_checked_out 30

  run "$DRIFT" --quiet
  assert_success
}

@test "BEHIND: the grace is dotfiles-autopull's lock wait plus its build budget, read from autopull" {
  # A merge a minute older than autopull's own --flight-secs for these two values is past the grace.
  merged_not_checked_out $(( $("$REPO_ROOT/.local/bin/dotfiles-autopull" --flight-secs) + 60 ))
  run "$DRIFT"
  assert_failure
  assert_output --partial 'BEHIND'
}

@test "BEHIND: a merge past the lock wait that a pass is still building is a pull in flight" {
  # 2026-12-18, ctl-hel1: agent-web spent the 900s build budget each pass, so a merge reached the
  # checkout up to 1889s after it was fetched, past the 1500s lock wait, and fleet-homes-ready tripped.
  merged_not_checked_out 300
  DOTFILES_AUTOPULL_LOCK_SECS=60 DOTFILES_AUTOPULL_BUILD_SECS=600 run "$DRIFT" --quiet
  assert_success
}

@test "BEHIND: a merge-queue squash dated hours before it reached main is a pull in flight" {
  # 2026-12-12: #5723's squash was dated when the queue built it, 14h before it merged; the probe
  # 2m after the merge read it as old and tripped, 4s before autopull checked it out.
  merged_not_checked_out 30 50400

  run "$DRIFT" --quiet
  assert_success
}

@test "BEHIND: the committer date does not matter, a commit dated in the future still counts" {
  merged_not_checked_out 3600 -86400

  run "$DRIFT"
  assert_failure
  assert_output --partial 'BEHIND'
}

@test "BEHIND: with no origin/main reflog, a fresh merge counts at once" {
  git -C "$PUB" config core.logAllRefUpdates false
  rm -f "$PUB/.git/logs/refs/remotes/origin/main"
  merged_not_checked_out 30

  run "$DRIFT"
  assert_failure
  assert_output --partial 'BEHIND'
}

@test "BEHIND: with no autopull to read the wait from, a fresh merge counts at once" {
  local bin="$BATS_TEST_TMPDIR/bin"
  mkdir -p "$bin" "$BATS_TEST_TMPDIR/lib" && cp "$DRIFT" "$bin/dotfiles-drift"
  cp "$(dirname "$DRIFT")/../lib/dotfiles-repos.sh" "$BATS_TEST_TMPDIR/lib/"
  merged_not_checked_out 30

  run "$bin/dotfiles-drift"
  assert_failure
  assert_output --partial 'BEHIND'
}

# ---------------------------------------------------------------- HELPER

# 2027-01-01, razer-laptop, hp-victus and mac-mini: #8108 deleted git-credential-forgejo, the overlay
# clone's config still named it, every plain fetch failed, and this tool said "clean" (ar-13440).
@test "HELPER: a git config that names a missing credential helper is reported" {
  git -C "$PRIV" config credential.https://git.example.helper "!HOSTS=git.example '$SANDBOX/gone-helper'"

  run "$DRIFT"
  assert_failure
  assert_output --partial 'HELPER'
  assert_output --partial "credential.https://git.example.helper names $SANDBOX/gone-helper, which is not there"
  assert_output --partial "$PRIV/.git/config"
}

@test "...and the same config with the helper in place is clean" {
  git -C "$PRIV" config credential.https://git.example.helper "!HOSTS=git.example '$SANDBOX/gone-helper'"
  printf '#!/bin/sh\n' > "$SANDBOX/gone-helper"
  chmod +x "$SANDBOX/gone-helper"

  run "$DRIFT"
  assert_success
  assert_output --partial 'clean'
}

@test "HELPER: a helper git has no command for is reported, one it ships is not" {
  git -C "$PUB" config credential.helper store
  run "$DRIFT" --quiet
  assert_success

  git -C "$PUB" config credential.helper no-such-helper
  run "$DRIFT"
  assert_failure
  assert_output --partial 'names git-credential-no-such-helper, which is not there'
}

@test "HELPER: a helper in ~/.local/bin is there for a caller whose PATH lacks that directory" {
  git -C "$PRIV" config credential.helper sandboxed
  run env PATH=/usr/local/bin:/usr/bin:/bin "$DRIFT"
  assert_failure
  assert_output --partial 'names git-credential-sandboxed, which is not there'

  mkdir -p "$HOME/.local/bin"
  printf '#!/bin/sh\n' > "$HOME/.local/bin/git-credential-sandboxed"
  chmod +x "$HOME/.local/bin/git-credential-sandboxed"
  run env PATH=/usr/local/bin:/usr/bin:/bin "$DRIFT" --quiet
  assert_success
}

@test "HELPER: a fault in the user's own config, which both repos read, is one finding" {
  git config --file "$SANDBOX/user.gitconfig" credential.helper /no/such/helper

  GIT_CONFIG_GLOBAL="$SANDBOX/user.gitconfig" run "$DRIFT" --json
  assert_failure
  assert_equal "$(jq -r '[.findings[] | select(.type == "HELPER") | .path] | join(" ")' <<<"$output")" "$SANDBOX/user.gitconfig"
}

# ---------------------------------------------------------------- worktrees

@test "MIRROR is still detected when the PRIVATE repo is a git worktree" {
  # Before the fix this printed "dotfiles-drift: clean - merged == deployed" and exited 0.
  # No "not checked" line, no warning: check_mirror returned at its first statement. A
  # detector that reports clean over a tree it never opened is worse than no detector, and
  # this one is what the 6-hourly `deploy-drift` sentinel watch reads.
  remake_as_worktree "$PRIV"
  priv_tracks .local/bin/runner 'v2-merged'
  pub_copy .local/bin/runner 'v1-stale'
  link_into_home .local/bin/runner

  run "$DRIFT"
  assert_failure
  assert_output --partial 'MIRROR'
  assert_output --partial '.local/bin/runner'
}

@test "BEHIND is still detected when the repo is a git worktree" {
  # check_behind carried the same guard. A worktree left behind origin/main is the single
  # most likely thing to be behind, since that is what a worktree is for.
  remake_as_worktree "$PUB"
  merged_not_checked_out 3600

  run "$DRIFT"
  assert_failure
  assert_output --partial 'BEHIND'
  assert_output --partial '1 commit(s)'
}

@test "a worktree with nothing wrong is still reported clean, not vacuously" {
  # The negative control's partner: prove the two worktree tests above are not passing
  # because the scanner now fires on everything.
  remake_as_worktree "$PRIV"
  priv_tracks .local/bin/runner 'v2'
  pub_link .local/bin/runner
  link_into_home .local/bin/runner

  run "$DRIFT"
  assert_success
  assert_output --partial 'clean'
  refute_output --partial 'MIRROR'
}

@test "a SUBDIRECTORY of a repo is still not a repo" {
  # The strictness the old `-d "$repo/.git"` test bought, which must survive the fix:
  # `rev-parse --git-dir` alone would accept any path inside any checkout.
  remake_as_worktree "$PRIV"
  priv_tracks .local/bin/runner 'v2-merged'
  pub_copy .local/bin/runner 'v1-stale'
  link_into_home .local/bin/runner

  DOTFILES_PRIVATE="$PRIV/.local" run "$DRIFT"
  refute_output --partial 'MIRROR'
}

# ---------------------------------------------------------------- modes

@test "--quiet prints nothing and exits 1 on drift" {
  priv_tracks .local/bin/runner 'v2'
  pub_copy .local/bin/runner 'v1'
  link_into_home .local/bin/runner

  run "$DRIFT" --quiet
  assert_failure
  assert_output ''
}

@test "--quiet exits 0 when clean, so the watch does not page on a healthy box" {
  priv_tracks .local/bin/runner 'v2'
  pub_link .local/bin/runner
  link_into_home .local/bin/runner

  run "$DRIFT" --quiet
  assert_success
  assert_output ''
}

@test "--json emits a parseable object whose count matches the findings" {
  priv_tracks .local/bin/runner 'v2'
  pub_copy .local/bin/runner 'v1'
  link_into_home .local/bin/runner

  run "$DRIFT" --json
  assert_failure
  # Parse it rather than grepping: the point of --json is that a consumer can.
  run bash -c "'$DRIFT' --json | jq -e '.drift >= 1 and (.findings|length) == .drift and (.findings[0].type|type) == \"string\"'"
  assert_success
}

# ---------------------------------------------------------------- remedy text

# The remedy is part of the contract. It used to say "refresh the deployed copy"
# with a `git show > file` one-liner -- which fixes the symptom and re-creates the
# duplicate, so the same finding returns on the next private commit. That advice
# is what kept this drift alive, so the test pins that it is gone.
@test "the MIRROR remedy tells you to LINK, and never to copy the file back" {
  priv_tracks .local/bin/runner 'v2'
  pub_copy .local/bin/runner 'v1'
  link_into_home .local/bin/runner

  run "$DRIFT"
  assert_output --partial 'dotfiles-deploy --apply'
  refute_output --partial 'show origin/main:<path> > '
}

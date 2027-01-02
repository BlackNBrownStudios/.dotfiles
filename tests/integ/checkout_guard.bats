#!/usr/bin/env bats
# checkout-guard.py: a checkout stow deploys stays on its default branch. The repos are fixtures
# built here; the hook only reads git state. .githooks/post-checkout (the deployed build's fleet-shepherd post-checkout, shepherd/checkout.rs) is the record of a move that
# got past it, run by a real checkout in the fixture.

setup() {
  load '../vendor/bats-support/load'
  load '../vendor/bats-assert/load'
  ROOT="$BATS_TEST_DIRNAME/../.."
  GUARD="$ROOT/.claude/hooks/checkout-guard.py"
  T="$BATS_TEST_TMPDIR"
  g() { git -c user.name=t -c user.email=t@t "$@" >/dev/null 2>&1; }
  g init -b main "$T/dots"
  g -C "$T/dots" commit --allow-empty -m init
  g -C "$T/dots" branch fix/x
  g -C "$T/dots" update-ref refs/remotes/origin/fix/x HEAD
  g -C "$T/dots" update-ref refs/remotes/origin/only-on-origin HEAD
  g -C "$T/dots" update-ref refs/remotes/origin/main HEAD
  g -C "$T/dots" symbolic-ref refs/remotes/origin/HEAD refs/remotes/origin/main
  touch "$T/dots/f"
  g -C "$T/dots" worktree add "$T/wt" -b feat/w
  g init -b main "$T/other"
  g -C "$T/other" commit --allow-empty -m init
  g -C "$T/other" branch fix/x
  export DOTFILES="$T/dots" DOTFILES_PRIVATE="$T/absent"
}

at() { jq -nc --arg c "$2" --arg d "$1" '{tool_name:"Bash", cwd:$d, tool_input:{command:$c}}' | python3 "$GUARD"; }

denied() { assert_success; assert_output --partial '"deny"'; assert_output --partial 'checkout-guard:'; }
allowed() { assert_success; assert_output ''; }

@test "the 2026-11-06 command is denied, from any cwd" {
  run at /tmp "cd $T/dots; git fetch -q origin 2>&1|tail -1; git checkout -q --detach origin/fix/x 2>&1|tail -2; git log --oneline -1"
  denied
  assert_output --partial 'git show'
}

@test "every way off the default branch is denied" {
  local c
  for c in 'git checkout fix/x' 'git checkout origin/main' 'git checkout -b new' 'git checkout -' 'git checkout --detach' \
           'git switch fix/x' 'git switch -c new' 'git switch --detach main' 'git switch -' 'gh pr checkout 1240' \
           "git -C $T/dots switch fix/x" 'bash -c "git switch fix/x"' \
           'git checkout -qb new' 'git checkout --orphan=new' 'git checkout fix/x --' 'git checkout only-on-origin' \
           'gh -R o/r pr checkout 1240' 'gh pr --repo o/r checkout 1240' 'gh pr checkout -R o/r 1240' 'gh pr -b x checkout 1240'; do
    run at "$T/dots" "$c"
    denied
  done
}

@test "going to the default branch and restoring files are allowed" {
  local c
  for c in 'git checkout main' 'git switch main' 'git checkout -- f' 'git checkout fix/x -- f' 'git checkout HEAD f' 'git checkout f' 'git checkout .' 'git checkout -q f' 'gh pr view 1240' 'gh -R o/r pr list'; do
    run at "$T/dots" "$c"
    allowed
  done
}

@test "a linked worktree and any other repo are left alone" {
  run at "$T/wt" 'git switch -c next'
  allowed
  run at "$T/other" 'git checkout fix/x'
  allowed
  run at "$T/wt" 'gh pr checkout 1240'
  allowed
}

@test "post-checkout records who moved the deployed checkout, and nothing else" {
  export FLEET_SHEPHERD_DIR="$T/ledger" CLAUDE_CODE_SESSION_ID=abcdef0123 AGENT_QUEUE_ITEM=some-item
  g -C "$T/dots" config core.hooksPath "$ROOT/.githooks"
  mkdir -p "$T/dots/.local/bin"
  ln -s "$ROOT/.local/bin/fleet-shepherd" "$T/dots/.local/bin/fleet-shepherd"
  # negative controls: a worktree's move, and a return to the default branch, leave no record
  g -C "$T/wt" switch -c elsewhere
  g -C "$T/dots" switch main
  [ ! -e "$T/ledger/checkout-moves.tsv" ]
  run git -C "$T/dots" checkout -q --detach origin/fix/x
  assert_success
  assert_output --partial "is off main"
  [ "$(wc -l < "$T/ledger/checkout-moves.tsv")" = 1 ]
  [ "$(cut -f2 "$T/ledger/checkout-moves.tsv")" = "$(git -C "$T/dots" rev-parse --show-toplevel)" ]
  [ "$(cut -f3 "$T/ledger/checkout-moves.tsv")" = "$(git -C "$T/dots" rev-parse HEAD)" ]
  run cut -f4 "$T/ledger/checkout-moves.tsv"
  assert_output --partial 'session abcdef01 item some-item'
  assert_output --partial 'git'
}

@test "a host with no binary skips the hook, and the checkout goes through" {
  export FLEET_SHEPHERD_DIR="$T/ledger"
  g -C "$T/dots" config core.hooksPath "$ROOT/.githooks"
  run git -C "$T/dots" checkout -q --detach origin/fix/x
  assert_success
  assert_output ''
  [ ! -e "$T/ledger/checkout-moves.tsv" ]
}

edit() { jq -nc --arg t "$1" --arg f "$2" '{tool_name:$t, cwd:"/tmp", tool_input:{file_path:$f}}' | python3 "$GUARD"; }

@test "an edit that lands in a deployed checkout through a link is denied (ar-13225)" {
  local t
  mkdir -p "$T/dots/skills/s"; touch "$T/dots/skills/s/SKILL.md"
  g -C "$T/dots" add skills; g -C "$T/dots" commit -m skill
  ln -s "$T/dots/skills" "$T/home-skills"
  for t in Edit Write MultiEdit; do
    run edit "$t" "$T/home-skills/s/SKILL.md"
    denied
    assert_output --partial 'skills/s/SKILL.md in '
    assert_output --partial 'worktree'
  done
  run edit Write "$T/dots/new/dir/file"
  denied
}

@test "an edit of an ignored file, a linked worktree or any other path is allowed" {
  echo 'state/' > "$T/dots/.gitignore"
  local f
  for f in "$T/dots/state/x" "$T/dots/.git/info/exclude" "$T/wt/f" "$T/other/f" "$T/dots-else/f" "$T/plain"; do
    run edit Edit "$f"
    allowed
  done
}

@test "a worktree whose own fleet-shepherd predates the verb still checks out (ar-13148)" {
  export FLEET_SHEPHERD_DIR="$T/ledger"
  # razer's relative hooksPath, like the global dispatcher, runs each worktree's own .githooks
  g -C "$T/dots" config core.hooksPath .githooks
  for d in "$T/dots" "$T/wt"; do
    mkdir -p "$d/.githooks" "$d/.local/bin"
    cp -P "$ROOT/.githooks/post-checkout" "$d/.githooks/"
  done
  ln -s "$ROOT/.local/bin/fleet-shepherd" "$T/dots/.local/bin/fleet-shepherd"
  # a build from before #8015: no post-checkout verb, so any call exits non-zero
  printf '#!/bin/sh\necho "unknown verb" >&2\nexit 2\n' > "$T/wt/.local/bin/fleet-shepherd"
  chmod +x "$T/wt/.local/bin/fleet-shepherd"
  run git -C "$T/wt" switch -q -c recycled
  assert_success
  assert_output ''
  [ ! -e "$T/ledger/checkout-moves.tsv" ]
}

@test "a deployed build without the verb prints its error, and the checkout still goes through (ar-13148)" {
  export FLEET_SHEPHERD_DIR="$T/ledger"
  g -C "$T/dots" config core.hooksPath "$ROOT/.githooks"
  mkdir -p "$T/dots/.local/bin"
  printf '#!/bin/sh\necho "unknown verb" >&2\nexit 2\n' > "$T/dots/.local/bin/fleet-shepherd"
  chmod +x "$T/dots/.local/bin/fleet-shepherd"
  run git -C "$T/dots" checkout -q --detach origin/fix/x
  assert_success
  assert_output --partial 'unknown verb'
}

@test "a branch cut before ar-13148, whose hook is a link to the build, still checks out" {
  export FLEET_SHEPHERD_DIR="$T/ledger"
  # crate_borrow gives such a tree the current build, which git then calls by the hook's name
  g -C "$T/dots" config core.hooksPath .githooks
  mkdir -p "$T/wt/.githooks" "$T/wt/.local/bin"
  ln -s "$ROOT/.local/bin/fleet-shepherd" "$T/wt/.local/bin/fleet-shepherd"
  ln -s ../.local/bin/fleet-shepherd "$T/wt/.githooks/post-checkout"
  run git -C "$T/wt" switch -q -c older
  assert_success
  assert_output ''
}

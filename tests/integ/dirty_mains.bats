#!/usr/bin/env bats
# dirty-mains: the probe behind the Sentinel watch of the same name. It must trip on a main
# checkout holding old changes or an old stash, stay quiet on fresh edits (someone mid-edit),
# clear once the checkout is cleaned, and leave a checkout a live Unity editor holds to an info line.

setup() {
  load '../vendor/bats-support/load'
  load '../vendor/bats-assert/load'
  load '../helpers/sandbox'
  sandbox_init basic
  DIRTY="$REPO_ROOT/.local/bin/dirty-mains"
  REPO="$HOME/src/proj"
  mkdir -p "$REPO"
  git -C "$REPO" init -q -b main
  git -C "$REPO" config user.email t@example.com
  git -C "$REPO" config user.name tester
  echo one > "$REPO/a.txt"
  echo 'ignored/' > "$REPO/.gitignore"
  git -C "$REPO" add a.txt .gitignore
  git -C "$REPO" commit -qm init
  MAP="$HOME/map.json"
  # Two names for one clone (the subdirectory is reported once, at the clone) and one path
  # that is not a checkout at all.
  mkdir -p "$REPO/sub"
  printf '{"paths": {"%s": "proj", "%s": "proj", "%s": "gone"}}\n' "$REPO" "$REPO/sub" "$HOME/nope" > "$MAP"
  export DIRTY_MAINS_MAP="$MAP"
}

@test "a clean checkout reports nothing and exits 0" {
  run "$DIRTY"
  assert_success
  assert_output ''
}

@test "an old tracked change trips it, a fresh one does not, and cleaning clears it" {
  echo two > "$REPO/a.txt"
  run "$DIRTY"
  assert_success
  touch -d '2 hours ago' "$REPO/a.txt"
  run "$DIRTY"
  assert_failure 1
  assert_output --regexp '^~/src/proj \(main\): tracked changes older than 60m: 1 \(a\.txt\)$'
  git -C "$REPO" checkout -q -- a.txt
  run "$DIRTY"
  assert_success
}

@test "a deleted tracked file counts, since it has no age to check" {
  rm "$REPO/a.txt"
  run "$DIRTY"
  assert_failure 1
  assert_output --partial 'tracked changes older than 60m: 1 (a.txt)'
}

@test "an old untracked file trips it; ignored files and empty-after-ignore dirs do not" {
  mkdir -p "$REPO/ignored" "$REPO/cache"
  echo x > "$REPO/ignored/blob"
  echo 'cache/*.log' >> "$REPO/.git/info/exclude"
  echo x > "$REPO/cache/run.log"
  touch -d '2 hours ago' "$REPO/ignored/blob" "$REPO/cache/run.log" "$REPO/cache"
  run "$DIRTY"
  assert_success
  echo wip > "$REPO/notes.md"
  touch -d '2 hours ago' "$REPO/notes.md"
  run "$DIRTY"
  assert_failure 1
  assert_output --partial 'untracked older than 60m: 1 (notes.md)'
  rm "$REPO/notes.md"
  run "$DIRTY"
  assert_success
}

@test "an untracked directory counts as young while anything under it is" {
  mkdir -p "$REPO/draft/deep"
  echo x > "$REPO/draft/old.md"
  echo y > "$REPO/draft/deep/new.md"
  touch -d '2 hours ago' "$REPO/draft/old.md" "$REPO/draft" "$REPO/draft/deep"
  run "$DIRTY"
  assert_success
  touch -d '2 hours ago' "$REPO/draft/deep/new.md"
  run "$DIRTY"
  assert_failure 1
  assert_output --partial 'untracked older than 60m: 1 (draft)'
}

@test "a stash older than the limit trips it, a recent one does not" {
  echo two > "$REPO/a.txt"
  git -C "$REPO" stash push -q -m recent
  run "$DIRTY"
  assert_success
  echo three > "$REPO/a.txt"
  GIT_COMMITTER_DATE="$(date -d '40 days ago' '+%s +0000')" git -C "$REPO" stash push -q -m old
  run "$DIRTY"
  assert_failure 1
  assert_output --partial '1 stash(es) older than 30d'
  git -C "$REPO" stash clear
  run "$DIRTY"
  assert_success
}

# A live Unity editor rewrites assets in the checkout it has open (the playground main is the
# human's editor checkout), so while one holds the checkout its tree changes are an info line.
# The editor check is `agent-core wt editor-open`'s: a `ps` stub stands in for the running editor, and an
# empty proc root keeps real processes out.
unity_on() {
  export WT_PROC_ROOT="$SANDBOX/proc"
  mkdir -p "$WT_PROC_ROOT"
  printf '#!/bin/sh\necho "unityhub-unity-editor-6000 x -projectpath %s"\n' "$1" > "$SANDBOX/bin/ps"
  chmod +x "$SANDBOX/bin/ps"
}

@test "a checkout a live Unity editor holds is an info line, not a trip; its stashes still count" {
  mkdir -p "$REPO/Temp"
  echo 'Temp/' >> "$REPO/.git/info/exclude"
  : > "$REPO/Temp/UnityLockfile"
  unity_on "$(cd -P "$REPO" && pwd -P)"
  echo two > "$REPO/a.txt"
  touch -d '2 hours ago' "$REPO/a.txt"
  run "$DIRTY"
  assert_success
  assert_output '~/src/proj (main): info: a live Unity editor holds it, not counted: tracked changes older than 60m: 1 (a.txt)'
  run "$DIRTY" --quiet
  assert_success
  assert_output ''
  GIT_COMMITTER_DATE="$(date -d '40 days ago' '+%s +0000')" git -C "$REPO" stash push -q -m old
  echo three > "$REPO/a.txt"
  touch -d '2 hours ago' "$REPO/a.txt"
  run "$DIRTY"
  assert_failure 1
  assert_output --partial '1 stash(es) older than 30d; info: a live Unity editor holds it'
}

@test "a held checkout names both its old tracked and untracked entries; a clean one prints nothing" {
  mkdir -p "$REPO/Temp"
  echo 'Temp/' >> "$REPO/.git/info/exclude"
  : > "$REPO/Temp/UnityLockfile"
  unity_on "$(cd -P "$REPO" && pwd -P)"
  run "$DIRTY"
  assert_success
  assert_output ''
  echo two > "$REPO/a.txt"
  echo wip > "$REPO/notes.md"
  touch -d '2 hours ago' "$REPO/a.txt" "$REPO/notes.md"
  run "$DIRTY"
  assert_success
  assert_output '~/src/proj (main): info: a live Unity editor holds it, not counted: tracked changes older than 60m: 1 (a.txt); untracked older than 60m: 1 (notes.md)'
}

@test "a lockfile no running editor holds, or an editor on another project, still trips" {
  mkdir -p "$REPO/Temp"
  echo 'Temp/' >> "$REPO/.git/info/exclude"
  : > "$REPO/Temp/UnityLockfile"
  unity_on "$HOME/src/other"
  echo two > "$REPO/a.txt"
  touch -d '2 hours ago' "$REPO/a.txt"
  run "$DIRTY"
  assert_failure 1
  assert_output --partial 'tracked changes older than 60m: 1 (a.txt)'
  refute_output --partial 'info:'
  printf '#!/bin/sh\n' > "$SANDBOX/bin/ps"
  run "$DIRTY"
  assert_failure 1
  # An editor with no lockfile is no live hold either.
  rm "$REPO/Temp/UnityLockfile"
  unity_on "$(cd -P "$REPO" && pwd -P)"
  run "$DIRTY"
  assert_failure 1
}

# HD mode links git-ignored packages into Packages/, and Unity records them in the tracked lock on
# every resolve (the playground's scripts/hd.sh); the lock is an info line while such a link exists.
@test "a Unity lock that records a git-ignored package link is an info line; anything else still trips" {
  mkdir -p "$REPO/Packages"
  echo '{}' > "$REPO/Packages/packages-lock.json"
  echo 'Packages/*-hd' >> "$REPO/.gitignore"
  git -C "$REPO" add Packages/packages-lock.json .gitignore
  git -C "$REPO" commit -qm lock
  echo '{"hd": 1}' > "$REPO/Packages/packages-lock.json"
  touch -d '2 hours ago' "$REPO/Packages/packages-lock.json"
  run "$DIRTY"
  assert_failure 1
  assert_output --partial 'tracked changes older than 60m: 1 (Packages/packages-lock.json)'
  ln -s "$HOME/hd-art" "$REPO/Packages/com.x.art-hd"
  run "$DIRTY"
  assert_failure 1
  assert_output --partial 'tracked changes older than 60m: 1 (Packages/packages-lock.json)'
  mkdir -p "$HOME/hd-art"
  run "$DIRTY"
  assert_success
  assert_output '~/src/proj (main): info: Packages/ holds 1 git-ignored package link(s) that Unity records in the lock, not counted: Packages/packages-lock.json'
  echo two > "$REPO/a.txt"
  touch -d '2 hours ago' "$REPO/a.txt"
  run "$DIRTY"
  assert_failure 1
  assert_output '~/src/proj (main): tracked changes older than 60m: 1 (a.txt); info: Packages/ holds 1 git-ignored package link(s) that Unity records in the lock, not counted: Packages/packages-lock.json'
  echo three > "$REPO/a.txt"
  GIT_COMMITTER_DATE="$(date -d '40 days ago' '+%s +0000')" git -C "$REPO" stash push -q -m old -- a.txt
  run "$DIRTY"
  assert_failure 1
  assert_output '~/src/proj (main): 1 stash(es) older than 30d; info: Packages/ holds 1 git-ignored package link(s) that Unity records in the lock, not counted: Packages/packages-lock.json'
}

@test "--quiet reports through the exit code only" {
  rm "$REPO/a.txt"
  run "$DIRTY" --quiet
  assert_failure 1
  assert_output ''
}

@test "an unreadable map exits 2, and so does an unknown argument" {
  DIRTY_MAINS_MAP="$HOME/missing.json" run "$DIRTY"
  assert_failure 2
  assert_output --partial 'cannot read the paths'
  run "$DIRTY" --bogus
  assert_failure 2
}

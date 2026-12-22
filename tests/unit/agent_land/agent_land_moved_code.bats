#!/usr/bin/env bats
# agent-land: its own code changes on disk while the PR waits (dotfiles-autopull pulled mid-run), so the record steps
# run in a fresh agent-land, never the old libs against a rebuilt notes (rerun_if_moved, ar-10322: #6158 renamed
# `notes ptask --agent` while #6163 sat in the merge queue, and its retire and board close failed on clap's usage error).
# gh, git and notes are stubbed; every call lands in calls.log in order. The setup and fixtures are in common.bash beside it.

load 'common'

# land_copy: a copy of agent-land's own tree whose code a test may change, beside the real bin and lib, so the
# repo's files stay untouched. LAND runs the copy.
land_copy() {
  mkdir -p "$SANDBOX/land/src"
  cp -r "$REPO_ROOT/.local/src/agent-land" "$SANDBOX/land/src/"
  mkdir -p "$SANDBOX/land/src/fleet/src" "$SANDBOX/land/src/fleet-base"
  cp -r "$REPO_ROOT/.local/src/fleet/src/land" "$SANDBOX/land/src/fleet/src/"
  cp -r "$REPO_ROOT/.local/src/fleet-base/src" "$SANDBOX/land/src/fleet-base/"
  ln -s "$REPO_ROOT/.local/bin" "$SANDBOX/land/bin"
  ln -s "$REPO_ROOT/.local/lib" "$SANDBOX/land/lib"
  LAND="$SANDBOX/land/src/agent-land/agent-land"
}

# moved_at_merge: `gh pr merge` also changes the copy's gates.sh, as an autopull during the merge queue would; the
# new line says when that code is sourced.
moved_at_merge() {
  mv "$NOTES_FIXTURE/gh.script" "$NOTES_FIXTURE/gh.main"
  gh_script <<EOF
[ "\$1 \$2" != 'pr merge' ] || printf '%s\n' "printf 'sourced: moved gates.sh\\\\n' >&2" >>"$SANDBOX/land/src/agent-land/lib/gates.sh"
. "\$NOTES_FIXTURE/gh.main"
EOF
}

@test "code changed during the merge: a fresh run records the merged PR once, merging nothing again" {
  land_copy
  moved_at_merge
  run "$LAND" 42 --item ship
  assert_success
  assert_line 'merge: #42 MERGED at 01234567'
  assert_line "merge: agent-land's code changed on disk during this run, so a fresh run records #42"
  assert_line 'merge: #42 already MERGED, recording it'
  run bash -c 'grep -c "^sourced: moved gates.sh$" <<<"$1"; grep -c "^landed #42$" <<<"$1"' _ "$output"
  assert_output $'1\n1'
  run grep -c 'gh pr merge 42' "$LOG"
  assert_output 1
  run grep -c '^notes ptask agent-runtime --owner agent retire --origin agent-land --within ledger:o/r:unlisted --keep$' "$LOG"
  assert_output 1
  run agent-queue show ship --json
  assert_equal "$(jq -r .state <<<"$output")" done
}

# store_moved <file under land/src>: that source of the store changes at the merge, and a fresh run records the PR.
# The file is there first: the sum hides a path that is gone, so a module that moved would go unwatched unseen.
store_moved() {
  land_copy
  [ -f "$SANDBOX/land/src/$1" ] || fail "no $1"
  mv "$NOTES_FIXTURE/gh.script" "$NOTES_FIXTURE/gh.main"
  gh_script <<EOF
[ "\$1 \$2" != 'pr merge' ] || echo '// moved' >>"$SANDBOX/land/src/$1"
. "\$NOTES_FIXTURE/gh.main"
EOF
  run "$LAND" 42 --item ship
  assert_success
  assert_line "merge: agent-land's code changed on disk during this run, so a fresh run records #42"
  assert_line 'landed #42'
}

@test "the store's source changed during the merge (src/land/): a fresh run records the merged PR, as for the bash" {
  store_moved fleet/src/land/plumb.rs
}

@test "a fleet-base module the store calls changed during the merge: a fresh run records the merged PR (ar-10968)" {
  store_moved fleet-base/src/call.rs
}

@test "code unchanged: no second run" {
  land_copy
  run "$LAND" 42 --item ship
  assert_success
  refute_output --partial 'a fresh run records'
  assert_line 'landed #42'
}

@test "a run that is already the fresh one never starts another" {
  land_copy
  moved_at_merge
  AGENT_LAND_RERUN=1 run "$LAND" 42 --item ship
  assert_success
  refute_output --partial 'a fresh run records'
  refute_output --partial 'sourced: moved gates.sh'
  assert_line 'landed #42'
}

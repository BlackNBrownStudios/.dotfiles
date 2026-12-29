#!/usr/bin/env bats
# agent-land: its own code changes on disk while the PR waits (dotfiles-autopull pulled mid-run), so the record steps
# run in a fresh agent-land, never the old code against a rebuilt notes (rerun_if_moved, ar-10322: #6158 renamed
# `notes ptask --agent` while #6163 sat in the merge queue, and its retire and board close failed on clap's usage error).
# gh, git and notes are stubbed; every call lands in calls.log in order. The setup and fixtures are in common.bash beside it.

load 'common'

# land_copy: a copy of agent-land's binary and source, which a test may change, beside the real bin and lib, so the
# repo's files stay untouched. LAND runs the copy.
land_copy() {
  mkdir -p "$SANDBOX/land/src/fleet/src/queue" "$SANDBOX/land/src/fleet-base/src" "$SANDBOX/land/src/target/release"
  cp -r "$REPO_ROOT/.local/src/fleet/src/land" "$SANDBOX/land/src/fleet/src/"
  LAND="$SANDBOX/land/src/target/release/agent-land"
  cp "$(realpath "$REPO_ROOT/.local/bin/agent-land")" "$LAND"
  ln -s "$REPO_ROOT/.local/bin" "$SANDBOX/land/bin"
  ln -s "$REPO_ROOT/.local/lib" "$SANDBOX/land/lib"
}

# moved_at_merge [file under land/src]: `gh pr merge` also changes the copy's source, as an autopull during the merge
# queue would. The file is the queue's by default: every crate the landing runs in process counts, not its own folder alone.
moved_at_merge() {
  mv "$NOTES_FIXTURE/gh.script" "$NOTES_FIXTURE/gh.main"
  gh_script <<EOF
[ "\$1 \$2" != 'pr merge' ] || echo '// moved' >>"$SANDBOX/land/src/${1:-fleet/src/queue/moved.rs}"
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
  run grep -c '^landed #42$' <<<"$output"
  assert_output 1
  run grep -c 'gh pr merge 42' "$LOG"
  assert_output 1
  run grep -c '^notes ptask agent-runtime --owner agent retire --origin agent-land --within ledger:o/r:unlisted --keep$' "$LOG"
  assert_output 1
  run agent-queue show ship --json
  assert_equal "$(jq -r .state <<<"$output")" done
}

@test "a fleet-base source changed during the merge: a fresh run records the merged PR (ar-10968)" {
  land_copy
  moved_at_merge fleet-base/src/moved.rs
  run "$LAND" 42 --item ship
  assert_success
  assert_line "merge: agent-land's code changed on disk during this run, so a fresh run records #42"
  assert_line 'landed #42'
}

# moved_at_checks: the first `gh pr checks` also changes the copy's source, as an autopull while the checks run would.
moved_at_checks() {
  mv "$NOTES_FIXTURE/gh.script" "$NOTES_FIXTURE/gh.main"
  gh_script <<EOF
if [ "\$1 \$2" = 'pr checks' ] && [ ! -e "$SANDBOX/checks.moved" ]; then
  : >"$SANDBOX/checks.moved"
  echo '// moved' >>"$SANDBOX/land/src/fleet/src/queue/moved.rs"
fi
. "\$NOTES_FIXTURE/gh.main"
EOF
}

@test "code changed before the merge: a fresh run on the new code lands it, the old run merging nothing (ar-11565)" {
  # #6798's run went on in the old code after an autopull and failed twice: 'pr-disarm: no flag --pr', and 'could not
  # read the ask policy' once #6760 moved it.
  land_copy
  moved_at_checks
  run "$LAND" 42 --item ship
  assert_success
  assert_line "land: agent-land's code changed on disk before #42 merged, so a fresh run lands it on the new code"
  refute_output --partial 'a fresh run records'
  refute_output --partial 'no flag --pr'
  refute_output --partial 'could not read the ask policy'
  run grep -c '^landed #42$' <<<"$output"
  assert_output 1
  run grep -c 'gh pr merge 42' "$LOG"
  assert_output 1
  # The fresh run read the PR again from its first step.
  run grep -c '^gh pr view 42 .*baseRefName' "$LOG"
  assert_output 2
  run agent-queue show ship --json
  assert_equal "$(jq -r .state <<<"$output")" done
}

@test "code changed before a --partial merge: the fresh run hands open_pr back to the PR that held it before" {
  # The first run already put this PR in open_pr, so the fresh one keeps the prior open_pr it was given.
  agent-queue set ship open_pr=o/r#41 >/dev/null
  land_copy
  moved_at_checks
  run "$LAND" 42 --item ship --partial
  assert_success
  assert_line "land: agent-land's code changed on disk before #42 merged, so a fresh run lands it on the new code"
  run agent-queue show ship --json
  assert_equal "$(jq -r .open_pr <<<"$output")" 'o/r#41'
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
  assert_line 'landed #42'
}

#!/usr/bin/env bats
# A part of test_pick.bats (see its header): the real agent-queue files, split off so no part of it nears the 175 s per-file ceiling (ar-9431).
# shard-seconds: 15 (one test_picked on the real repo, 7.5 s on the workstation; tests/shard.sh reads it until main's table lists this file)

setup() {
  load '../vendor/bats-support/load'
  load '../vendor/bats-assert/load'
  REPO_ROOT="$(cd "$BATS_TEST_DIRNAME/../.." && pwd)"
}

# #6143 changed a hint in move.sh, which agent-queue loaded with lazy_lib; the pick skipped the test of
# that verb and main carried its stale assertion until #6153 (ar-10305). move.sh and set.sh are gone (P163,
# P166), so the lib is settle.sh, which agent-queue still loads that way. The base is HEAD with one line added
# inside cmd_settle_after (return went native in P218), written to a scratch object dir, so the base..HEAD
# diff touches only that function; the target is a test that runs `agent-queue settle-after` by name.
@test "picker: a change inside settle.sh's cmd_settle_after picks a test that runs agent-queue settle-after (ar-10305)" {
  . "$REPO_ROOT/.local/lib/test-pick.sh"
  local mv=.local/src/agent-queue/lib/settle.sh blob tree
  export GIT_ALTERNATE_OBJECT_DIRECTORIES="$(git -C "$REPO_ROOT" rev-parse --path-format=absolute --git-common-dir)/objects"
  export GIT_OBJECT_DIRECTORY="$BATS_TEST_TMPDIR/objects"
  mkdir -p "$GIT_OBJECT_DIRECTORY"
  blob="$(git -C "$REPO_ROOT" show "HEAD:$mv" | sed '/^cmd_settle_after() {$/a\  :' | git -C "$REPO_ROOT" hash-object -w --stdin)"
  GIT_INDEX_FILE="$BATS_TEST_TMPDIR/index" git -C "$REPO_ROOT" read-tree HEAD
  GIT_INDEX_FILE="$BATS_TEST_TMPDIR/index" git -C "$REPO_ROOT" update-index --cacheinfo "100644,$blob,$mv"
  # --missing-ok: CI's partial clone leaves out the binary blobs (tests.yml's sparse-checkout), and write-tree
  # would fetch them from a remote the test has no network for.
  tree="$(GIT_INDEX_FILE="$BATS_TEST_TMPDIR/index" git -C "$REPO_ROOT" write-tree --missing-ok)"
  TEST_PICK_BASE="$(git -C "$REPO_ROOT" -c user.name=t -c user.email=t@t commit-tree -p HEAD -m base "$tree")"
  run _test_pick_touched "$mv"
  assert_success
  assert_output cmd_settle_after
  run test_picked "$mv" tests/integ/agent_queue/agent_queue_settle.bats <"$REPO_ROOT/tests/integ/agent_queue/agent_queue_settle.bats"
  assert_success
  # Negative control: a test that never runs agent-queue.
  run test_picked "$mv" tests/unit/theme_generated.bats <"$REPO_ROOT/tests/unit/theme_generated.bats"
  assert_failure
}

#!/usr/bin/env bats
# store-verbs-check's probe on the real CLIs: each store in .config/notes/stores.json lists, in its
# help, every verb the registry maps. It needs the built notes (NOTES_BIN, queue-bin's test-bin, in every fast shard) and the
# fleet fronts (agent-ask, agent-queue, restored by the queue-bin action). Its negative controls are
# unit/store_verbs.bats.

setup() {
  load '../vendor/bats-support/load'
  load '../vendor/bats-assert/load'
  REPO_ROOT="$(cd "${BATS_TEST_DIRNAME}/../.." && pwd)"
}

@test "store-verbs-check probe: the real notes and fleet fronts list every mapped verb" {
  [ -n "${NOTES_BIN:-}" ] || skip "NOTES_BIN names no built notes"
  case $NOTES_BIN in /*) ;; *) NOTES_BIN="$REPO_ROOT/$NOTES_BIN" ;; esac
  mkdir -p "$BATS_TEST_TMPDIR/bin"
  ln -sf "$NOTES_BIN" "$BATS_TEST_TMPDIR/bin/notes"
  PATH="$BATS_TEST_TMPDIR/bin:$REPO_ROOT/.local/bin:$PATH" run "$REPO_ROOT/.local/bin/store-verbs-check" check --probe
  assert_success
  assert_output --partial "ok:"
}

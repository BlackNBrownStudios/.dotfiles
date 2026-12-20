#!/usr/bin/env bats
# agent-core wake: the one budget every bulk wake draws from. Pinned with a ledger and a stubbed
# fleet-assess, never a loaded machine. The logic's own tests are agent_core::wake's; these pin the
# verb the bash callers run.

bats_require_minimum_version 1.5.0

setup() {
  load '../vendor/bats-support/load'
  load '../vendor/bats-assert/load'
  load '../helpers/sandbox'
  sandbox_init basic
  export WAKE_PACE_LEDGER="$BATS_TEST_TMPDIR/wakes"
  printf '#!/usr/bin/env bash\n[ ! -e "%s/hot" ] || { echo "HOLD load 2.1x"; exit 1; }\necho OK\n' \
    "$BATS_TEST_TMPDIR" > "$SANDBOX/bin/fleet-assess"
  chmod +x "$SANDBOX/bin/fleet-assess"
}

@test "a batch of 3 inside the settle window, the 4th refused (2026-11-17: 22 at once)" {
  run agent-core wake take restore a; assert_success
  run agent-core wake take restore b; assert_success
  run agent-core wake take unpark c; assert_success
  run agent-core wake room; assert_output 0
  run -1 agent-core wake take restore d
  [ "$(wc -l < "$WAKE_PACE_LEDGER")" = 3 ]
}

@test "a wake older than the settle window no longer counts, and the ledger drops it" {
  printf '%s\trestore\told\n' "$(( $(date +%s) - 5 * 60 - 5 ))" > "$WAKE_PACE_LEDGER"
  run agent-core wake room; assert_output 3
  run agent-core wake take restore new; assert_success
  run cat "$WAKE_PACE_LEDGER"
  refute_output --partial old
  assert_output --partial new
}

@test "HOLD leaves no room, whatever the batch has left" {
  touch "$BATS_TEST_TMPDIR/hot"
  run agent-core wake room; assert_output 0
  run -1 agent-core wake take restore a
  [ ! -s "$WAKE_PACE_LEDGER" ]
  rm "$BATS_TEST_TMPDIR/hot"
  run agent-core wake take restore a; assert_success
}

@test "the batch is data: WAKE_BUDGET in pace.conf moves it" {
  sed 's/^WAKE_BUDGET=.*/WAKE_BUDGET=1/' "$REPO_ROOT/.config/claude-acct/pace.conf" > "$BATS_TEST_TMPDIR/pace.conf"
  export CLAUDE_ACCT_PACE_CONF="$BATS_TEST_TMPDIR/pace.conf"
  run agent-core wake take restore a; assert_success
  run -1 agent-core wake take restore b
}

@test "a number missing from pace.conf is a fault (exit 2) that names the file, never a default batch or a wait" {
  sed "/^WAKE_SETTLE_MIN=/d" "$REPO_ROOT/.config/claude-acct/pace.conf" > "$BATS_TEST_TMPDIR/pace.conf"
  export CLAUDE_ACCT_PACE_CONF="$BATS_TEST_TMPDIR/pace.conf"
  run --separate-stderr agent-core wake room; assert_failure 2; assert_output ''
  [[ "$stderr" == *"pace.WAKE_SETTLE_MIN is not set to a whole number in $BATS_TEST_TMPDIR/pace.conf"* ]] || fail "$stderr"
  run -2 agent-core wake take restore c
  [ ! -s "$WAKE_PACE_LEDGER" ]
}

@test "a wake number that is not whole is a fault (exit 2) instead of breaking the arithmetic" {
  sed 's/^WAKE_BUDGET=.*/WAKE_BUDGET=1.5/' "$REPO_ROOT/.config/claude-acct/pace.conf" > "$BATS_TEST_TMPDIR/pace.conf"
  export CLAUDE_ACCT_PACE_CONF="$BATS_TEST_TMPDIR/pace.conf"
  run --separate-stderr agent-core wake room; assert_failure 2
  [[ "$stderr" == *"pace.WAKE_BUDGET is not set to a whole number in $BATS_TEST_TMPDIR/pace.conf"* ]] || fail "$stderr"
  run -2 agent-core wake take restore a
}

@test "a ledger that cannot be written is a fault (exit 2), apart from no room (exit 1)" {
  touch "$BATS_TEST_TMPDIR/file"
  WAKE_PACE_LEDGER="$BATS_TEST_TMPDIR/file/wakes" run --separate-stderr agent-core wake take restore a
  assert_failure 2
  [[ "$stderr" == *"wake ledger $BATS_TEST_TMPDIR/file/wakes"* ]] || fail "$stderr"
  touch "$BATS_TEST_TMPDIR/hot"
  run -1 agent-core wake take restore a
}

@test "fleet-dispatch's wake_take: once one take refuses, every later take of the process refuses with its words, unasked" {
  local core="$REPO_ROOT/.local/src/fleet-dispatch/lib/core.sh"
  touch "$BATS_TEST_TMPDIR/hot"
  run bash -c 'SPLIT_BIN="$1/.local/bin" . "$2"; wake_take restore a; echo "rc=$? $WAKE_REFUSED"; WAKE_PACE_LEDGER=/dev/null/x; rm "$3"; wake_take restore b; echo "rc=$?"' _ "$REPO_ROOT" "$core" "$BATS_TEST_TMPDIR/hot"
  assert_success
  assert_line 'rc=1 waits for the wake budget'
  assert_line 'rc=1'
  touch "$BATS_TEST_TMPDIR/file"
  run bash -c 'SPLIT_BIN="$1/.local/bin" . "$2"; WAKE_PACE_LEDGER="$3/file/wakes" wake_take restore a; echo "rc=$? $WAKE_REFUSED"' _ "$REPO_ROOT" "$core" "$BATS_TEST_TMPDIR"
  assert_output --partial 'rc=1 waits: the wake budget is unreadable (agent-core wake take exit 2)'
  run bash -c 'SPLIT_BIN="$1/.local/bin" . "$2"; PATH=/usr/bin:/bin; wake_take restore a; echo "rc=$? $WAKE_REFUSED"' _ "$REPO_ROOT" "$core"
  assert_output --partial 'rc=1 waits: agent-core wake take exit 127'
}

#!/usr/bin/env bats
# A part of test_pick.bats (see its header), split off so no part of it nears the 175 s per-file ceiling (ar-9431).
# shard-seconds: 30 (main run 50171901202's per-test JUnit time of the moved test; tests/shard.sh reads it until main's table lists this file)

setup() {
  load '../vendor/bats-support/load'
  load '../vendor/bats-assert/load'
  REPO_ROOT="$(cd "$BATS_TEST_DIRNAME/../.." && pwd)"
}

@test "picker: a fixture change picks the tests that name its entry, not the whole tier; basic is the harness (ar-3036)" {
  . "$REPO_ROOT/.local/lib/test-pick.sh"
  local ch=tests/fixtures/comms/lab-status/fail/new.txt t
  for t in 'for f in "$REPO_ROOT"/tests/fixtures/comms/*/*/*; do' 'ls "$REPO_ROOT/tests/fixtures/comms"' \
    'cp "$BATS_TEST_DIRNAME/../fixtures/comms/x" .' '  sandbox_init comms'; do
    run _test_pick_files "$ch" tests/x.bats <<<"$t"
    assert_success
  done
  # Negative controls: a longer entry name and a test that names no fixture.
  for t in 'ls "$REPO_ROOT/tests/fixtures/comms-old"' '  sandbox_init basic; run comms-lint'; do
    run _test_pick_files "$ch" tests/x.bats <<<"$t"
    assert_failure 1
  done
  # sandbox_init seeds every sandbox from basic by default, so it still picks every file.
  run _test_pick_files tests/fixtures/basic/notes.md tests/x.bats <<<'run true'
  assert_success
  # The real files, through tests/pick.sh: comms_lint.bats in, fleet_dispatch_candidates.bats out, and no full run.
  run env PICK_CHANGED="$ch" "$REPO_ROOT/tests/pick.sh" unit HEAD
  assert_success
  assert_line unit/comms_lint.bats
  refute_line unit/fleet_dispatch/fleet_dispatch_candidates.bats
  refute_output --partial 'full:'
}

# #6056 (d72bc04) gave kept.sh a top-level line and the fleet-bench entry a comment. kpi answers through
# kept (lib/core.sh main), yet its run picked no fleet_bench_kpi.bats: the entry read as run by no verb,
# and main went red (ar-10272). The replay is a scratch repo of fleet-bench's tracked files, copied by tar (CI's partial clone has no blobs for git archive), with the same
# two edits, each case a commit on that base. kpi.bats loads common.bash, which sources the entry and
# runs its functions, so any fleet-bench change picks the file; the negative control is kpi's own run
# line, which a change to bench_stats (only the stats arm runs it) does not pick; a cmd_ function would, since kept runs cmd_<verb>.
@test "picker: a kept.sh change beside a comment in the fleet-bench entry picks fleet_bench_kpi.bats; another verb's function does not pick kpi (ar-10272)" {
  . "$REPO_ROOT/.local/lib/test-pick.sh"
  local r=$BATS_TEST_TMPDIR/r kpi=tests/unit/fleet_bench/fleet_bench_kpi.bats ch
  mkdir "$r"
  git -C "$REPO_ROOT" ls-files -z -- "$REPO_ROOT/.local/src/fleet-bench/" "$REPO_ROOT/.local/lib/" "$REPO_ROOT/.local/bin/fleet-bench" "$REPO_ROOT/tests/unit/fleet_bench/" "$REPO_ROOT/tests/helpers/" | tar -C "$REPO_ROOT" --null -T - -cf - | tar -x -C "$r"
  git -C "$r" init -q && git -C "$r" add -A && git -C "$r" -c user.name=t -c user.email=t@t commit -qm base
  _TEST_PICK_REPO=$r TEST_PICK_BASE=$(git -C "$r" rev-parse HEAD)
  sed -i '1a # a note' "$r/.local/src/fleet-bench/fleet-bench"
  sed -i '/^: "\${BENCH_HOP_VERBS:=/a : "${BENCH_HOP_NOTE:=1}"' "$r/.local/src/fleet-bench/kept.sh"
  git -C "$r" -c user.name=t -c user.email=t@t commit -qam kept
  ch=$'.local/src/fleet-bench/fleet-bench\n.local/src/fleet-bench/kept.sh'
  run _test_pick_files "$ch" "$kpi" <"$r/$kpi"
  assert_success
  run _test_pick_files "$ch" tests/x.bats <<<'run fleet-bench kpi --json'
  assert_success
  git -C "$r" checkout -q "$TEST_PICK_BASE" -- .local/src/fleet-bench/kept.sh
  sed -i '/^bench_stats() {$/a \  : a note' "$r/.local/src/fleet-bench/lib/scorecard.sh"
  git -C "$r" -c user.name=t -c user.email=t@t commit -qam stats
  ch=$'.local/src/fleet-bench/fleet-bench\n.local/src/fleet-bench/lib/scorecard.sh'
  run _test_pick_files "$ch" tests/x.bats <<<'run fleet-bench kpi --json'
  assert_failure 1
  run _test_pick_files "$ch" tests/x.bats <<<'run fleet-bench stats --json'
  assert_success
}

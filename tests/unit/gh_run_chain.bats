#!/usr/bin/env bats
# gh-run-chain: N serial dispatches of one workflow, each after the one before finished green, a log that
# resumes. gh (workflow run) and gh-run-wait are stubs: run ids count up, and the wait's verdict for each
# id is a line of $verdicts (success when absent); sleep is a stub, so retries and backoffs run at once.

setup() {
  load '../vendor/bats-support/load'
  load '../vendor/bats-assert/load'
  load '../helpers/sandbox'
  CHAIN="$BATS_TEST_DIRNAME/../../.local/bin/gh-run-chain"
  STUB="$BATS_TEST_TMPDIR/bin"
  export NOTES_FIXTURE="$BATS_TEST_TMPDIR/fixture" GH_FIXTURE="$BATS_TEST_TMPDIR/fixture"
  mkdir -p "$STUB" "$NOTES_FIXTURE"
  cp "$TESTS_DIR/helpers/stubs/gh" "$STUB/gh"
  # Each `gh workflow run` prints the next run's URL, as gh 2.106 does; a "fail" file fails that many first.
  gh_script <<'SH'
echo "$*" >> "$BATS_TEST_TMPDIR/gh.log"
f="$BATS_TEST_TMPDIR/fail"
if [ -s "$f" ] && [ "$(cat "$f")" -gt 0 ]; then echo $(( $(cat "$f") - 1 )) > "$f"; echo "HTTP 502" >&2; exit 1; fi
n=$(( $(cat "$BATS_TEST_TMPDIR/id" 2>/dev/null || echo 100) + 1 )); echo "$n" > "$BATS_TEST_TMPDIR/id"
[ -f "$BATS_TEST_TMPDIR/nourl" ] && exit 0
echo "https://github.com/o/r/actions/runs/$n"
SH
  # gh-run-wait's own output shape; its exit is the verdict file's line for the id.
  cat > "$STUB/gh-run-wait" <<'SH'
#!/usr/bin/env bash
echo "$1" >> "$BATS_TEST_TMPDIR/wait.log"
v=$(awk -v id="$1" '$1 == id { print $2 }' "$BATS_TEST_TMPDIR/verdicts" 2>/dev/null | head -n 1)
d=$(grep -c "^$1 defer" "$BATS_TEST_TMPDIR/wait.log.defer" 2>/dev/null)
if [ "$v" = defer ] && [ "${d:-0}" -lt 1 ]; then echo "$1 defer" >> "$BATS_TEST_TMPDIR/wait.log.defer"; exit 75; fi
[ "$v" = defer ] && v=success
[ "$v" = unreadable ] && exit 3
echo "$2: waiting on run $1, one read every 60s"
echo "$2: run $1 ${v:-success} https://github.com/o/r/actions/runs/$1"
case "${v:-success}" in success | neutral | skipped) exit 0 ;; *) exit 1 ;; esac
SH
  printf '#!/bin/sh\necho "$1" >> "$BATS_TEST_TMPDIR/sleep.log"\n' > "$STUB/sleep"
  chmod +x "$STUB/gh" "$STUB/gh-run-wait" "$STUB/sleep"
  export PATH="$STUB:$PATH" BATS_TEST_TMPDIR GH_RUN_WAIT="$STUB/gh-run-wait"
  LOG="$BATS_TEST_TMPDIR/state/chain.log"
  cd "$BATS_TEST_TMPDIR" || return 1
}

verdicts() { printf '%s\n' "$@" > "$BATS_TEST_TMPDIR/verdicts"; }

@test "three green runs go one after another on the pinned inputs, and the log ends all green" {
  run "$CHAIN" slim-tour.yml --ref proof-branch --runs 3 --log "$LOG" -f target_sha=abc
  assert_success
  assert_equal "$(cat "$BATS_TEST_TMPDIR/wait.log")" $'101\n102\n103'
  assert_equal "$(grep -c 'workflow run slim-tour.yml --ref proof-branch -f target_sha=abc' "$BATS_TEST_TMPDIR/gh.log")" 3
  assert_equal "$(cat "$LOG")" "1 started 101 https://github.com/o/r/actions/runs/101
1 success 101 https://github.com/o/r/actions/runs/101
2 started 102 https://github.com/o/r/actions/runs/102
2 success 102 https://github.com/o/r/actions/runs/102
3 started 103 https://github.com/o/r/actions/runs/103
3 success 103 https://github.com/o/r/actions/runs/103
all 3 green"
}

@test "a red run stops the chain: nothing more is dispatched, exit 1, and the log refuses a restart" {
  verdicts '102 failure'
  run "$CHAIN" slim-tour.yml --ref b --runs 5 --log "$LOG"
  assert_failure 1
  assert_equal "$(wc -l < "$BATS_TEST_TMPDIR/gh.log")" 2
  assert_equal "$(tail -n 2 "$LOG")" $'2 failure 102 https://github.com/o/r/actions/runs/102\nred at run 2'
  run "$CHAIN" slim-tour.yml --ref b --runs 5 --log "$LOG"
  assert_failure 2
  assert_output --partial 'already ended: red at run 2'
  assert_equal "$(wc -l < "$BATS_TEST_TMPDIR/gh.log")" 2
}

@test "a run that ends skipped is no green: gh-run-wait passes it, the chain ends red" {
  verdicts '101 skipped'
  run "$CHAIN" w.yml --ref b --runs 3 --log "$LOG"
  assert_failure 1
  assert_equal "$(tail -n 2 "$LOG")" $'1 skipped 101 https://github.com/o/r/actions/runs/101\nred at run 1'
  assert_equal "$(wc -l < "$BATS_TEST_TMPDIR/gh.log")" 1
}

@test "a dispatch that went through with no run URL is never sent again: exit 3" {
  touch "$BATS_TEST_TMPDIR/nourl"
  run "$CHAIN" w.yml --ref b --runs 2 --log "$LOG"
  assert_failure 3
  assert_output --partial 'printed no run URL'
  assert_equal "$(wc -l < "$BATS_TEST_TMPDIR/gh.log")" 1
  [ ! -s "$BATS_TEST_TMPDIR/sleep.log" ]
}

@test "a second chain on a log another holds exits 2 and dispatches nothing" {
  mkdir -p "$(dirname "$LOG")"
  exec 8>"$LOG.lock"; flock -n 8
  run "$CHAIN" w.yml --ref b --runs 1 --log "$LOG"
  exec 8>&-
  assert_failure 2
  assert_output --partial 'another chain holds'
  [ ! -f "$BATS_TEST_TMPDIR/gh.log" ]
}

@test "a restart waits on the run left started, then goes on from the next" {
  mkdir -p "$(dirname "$LOG")"
  printf '%s\n' '1 started 90 https://x/runs/90' '1 success 90 https://x/runs/90' '2 started 91 https://x/runs/91' > "$LOG"
  run "$CHAIN" slim-tour.yml --ref b --runs 3 --log "$LOG"
  assert_success
  assert_equal "$(cat "$BATS_TEST_TMPDIR/wait.log")" $'91\n101'
  assert_equal "$(wc -l < "$BATS_TEST_TMPDIR/gh.log")" 1
  assert_equal "$(tail -n 4 "$LOG")" "2 success 91 https://x/runs/91
3 started 101 https://github.com/o/r/actions/runs/101
3 success 101 https://github.com/o/r/actions/runs/101
all 3 green"
}

@test "a log with a finished non-green run and no end line is refused" {
  mkdir -p "$(dirname "$LOG")"
  printf '%s\n' '1 started 90 u' '1 cancelled 90 u' > "$LOG"
  run "$CHAIN" slim-tour.yml --ref b --runs 3 --log "$LOG"
  assert_failure 2
  assert_output --partial 'did not end green (1 cancelled 90 u)'
}

@test "a dispatch that fails is retried; one that fails every try exits 3 with gh's error" {
  echo 1 > "$BATS_TEST_TMPDIR/fail"
  run "$CHAIN" w.yml --ref b --runs 1 --log "$LOG"
  assert_success
  assert_equal "$(cat "$BATS_TEST_TMPDIR/sleep.log")" 60
  rm -f "$LOG"; echo 3 > "$BATS_TEST_TMPDIR/fail"
  run "$CHAIN" w.yml --ref b --runs 1 --log "$LOG"
  assert_failure 3
  assert_output --partial 'could not start run 1 of w.yml on b: HTTP 502'
}

@test "a deferred read backs off and reads again; an unreadable run exits 3 and stays resumable" {
  verdicts '101 defer'
  run "$CHAIN" w.yml --ref b --runs 1 --log "$LOG"
  assert_success
  assert_equal "$(cat "$BATS_TEST_TMPDIR/sleep.log")" 600
  rm -f "$LOG" "$BATS_TEST_TMPDIR/wait.log"; verdicts '102 unreadable'
  run "$CHAIN" w.yml --ref b --runs 1 --log "$LOG"
  assert_failure 3
  assert_output --partial 'start the chain again'
  assert_equal "$(cat "$LOG")" '1 started 102 https://github.com/o/r/actions/runs/102'
}

@test "usage: a missing ref, log or run count exits 2" {
  run "$CHAIN" w.yml --runs 2 --log "$LOG"
  assert_failure 2
  run "$CHAIN" w.yml --ref b --runs 0 --log "$LOG"
  assert_failure 2
  run "$CHAIN" w.yml --ref b --runs 2
  assert_failure 2
}

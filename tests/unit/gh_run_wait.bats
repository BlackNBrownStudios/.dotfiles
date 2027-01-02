#!/usr/bin/env bats
# gh-run-wait: the shared CI-run waiter that time-use.conf counts as a gate. gh is a stub on PATH and sleep a stub
# named by GH_SLEEP, so a wait of many reads runs at once and the cadence is read from the sleep log.

setup() {
  load '../vendor/bats-support/load'
  load '../vendor/bats-assert/load'
  load '../helpers/sandbox'
  WAIT="$BATS_TEST_DIRNAME/../../.local/bin/gh-run-wait"
  STUB="$BATS_TEST_TMPDIR/bin"
  # No sandbox_init: only the shared gh stub, with its fixture dir, on PATH.
  export NOTES_FIXTURE="$BATS_TEST_TMPDIR/fixture" GH_FIXTURE="$BATS_TEST_TMPDIR/fixture"
  mkdir -p "$STUB" "$NOTES_FIXTURE"
  cp "$TESTS_DIR/helpers/stubs/gh" "$STUB/gh"
  # gh answers each call with the next line of $replies (the last line repeats), run through the
  # caller's --jq as gh does; a line "fail" exits 1 instead.
  gh_script <<'SH'
echo "$*" >> "$BATS_TEST_TMPDIR/gh.log"
n=$(( $(cat "$BATS_TEST_TMPDIR/n" 2>/dev/null || echo 0) + 1 )); echo "$n" > "$BATS_TEST_TMPDIR/n"
line=$(sed -n "${n}p" "$BATS_TEST_TMPDIR/replies"); [ -n "$line" ] || line=$(tail -n 1 "$BATS_TEST_TMPDIR/replies")
[ "$line" = fail ] && { echo "HTTP 502" >&2; exit 1; }
[ "$line" = defer ] && { echo "gh: the GitHub App's budget for acme is spent until 08:43" >&2; exit 75; }
while [ $# -gt 0 ] && [ "$1" != --jq ]; do shift; done
jq -r "$2" <<<"$line"
SH
  printf '#!/bin/sh\necho "$1" >> "$BATS_TEST_TMPDIR/sleep.log"\n' > "$STUB/sleep"
  chmod +x "$STUB/gh" "$STUB/sleep"
  export GH_SLEEP="$STUB/sleep"
  # Forgejo's API is a curl stub (SO_CURL) answering from the same $replies; no token is read.
  cat > "$STUB/curl" <<'SH'
#!/usr/bin/env bash
for a in "$@"; do case "$a" in https://*) echo "$a" >> "$BATS_TEST_TMPDIR/curl.log" ;; esac; done
n=$(( $(cat "$BATS_TEST_TMPDIR/n" 2>/dev/null || echo 0) + 1 )); echo "$n" > "$BATS_TEST_TMPDIR/n"
line=$(sed -n "${n}p" "$BATS_TEST_TMPDIR/replies"); [ -n "$line" ] || line=$(tail -n 1 "$BATS_TEST_TMPDIR/replies")
[ "$line" = fail ] && { echo "curl: (22) The requested URL returned error: 502" >&2; exit 22; }
printf '%s' "$line"
SH
  chmod +x "$STUB/curl"
  # A cwd outside any checkout, so the forge comes from GH_REPO alone.
  cd "$BATS_TEST_TMPDIR" || return 1
  export PATH="$STUB:$PATH" BATS_TEST_TMPDIR SO_FORGEJO_HOSTS=git.example FORGEJO_TOKEN=t SO_CURL="$STUB/curl"
}

replies() { rm -f "$BATS_TEST_TMPDIR/n" "$BATS_TEST_TMPDIR/sleep.log"; printf '%s\n' "$@" > "$BATS_TEST_TMPDIR/replies"; }
# The runs API's shape: an open run's conclusion is null.
run_json() {
  local conclusion=null
  [ -z "${2:-}" ] || conclusion="\"$2\""
  printf '{"status":"%s","conclusion":%s,"html_url":"https://x/runs/42"}' "$1" "$conclusion"
}
# Forgejo's runs list filtered to one run number: its status is the result once the run is done.
fj_json() { printf '{"workflow_runs":[{"id":900,"index_in_repo":42,"status":"%s","html_url":"https://git.example/o/r/actions/runs/42"}],"total_count":1}' "$1"; }

@test "it waits through queued and in_progress at the one cadence, then exits 0 on success" {
  replies "$(run_json queued)" "$(run_json in_progress)" "$(run_json completed success)"
  run "$WAIT" 42 'Release builds'
  assert_success
  assert_output --partial 'Release builds: run 42 success https://x/runs/42'
  assert_equal "$(cat "$BATS_TEST_TMPDIR/sleep.log")" $'60\n60'
  assert_equal "$(grep -c 'api repos/{owner}/{repo}/actions/runs/42 ' "$BATS_TEST_TMPDIR/gh.log")" 3
}

@test "a failed or cancelled run exits 1; skipped exits 0" {
  replies "$(run_json completed failure)"
  run "$WAIT" 7
  assert_failure 1
  assert_output --partial 'run 7: run 7 failure https://x/runs/42'
  replies "$(run_json completed cancelled)"
  run "$WAIT" 7
  assert_failure 1
  replies "$(run_json completed skipped)"
  run "$WAIT" 7
  assert_success
}

@test "a run that 404s just after its dispatch is waited on, not given up" {
  replies fail "$(run_json queued)" "$(run_json completed success)"
  run "$WAIT" 9
  assert_success
}

@test "three failed reads before a good one exit 3 and name GH_REPO" {
  replies fail
  run "$WAIT" 9
  assert_failure 3
  assert_output --partial 'HTTP 502'
  assert_output --partial 'GH_REPO'
  assert_equal "$(grep -c . "$BATS_TEST_TMPDIR/sleep.log")" 2
}

@test "after a good read, failed reads are retried, and fifteen in a row give up with exit 3" {
  replies "$(run_json in_progress)" fail fail "$(run_json completed success)"
  run "$WAIT" 9
  assert_success
  replies "$(run_json in_progress)" fail
  run "$WAIT" 9
  assert_failure 3
  assert_output --partial 'reads of run 9 failed in a row'
  assert_equal "$(grep -c . "$BATS_TEST_TMPDIR/sleep.log")" 15
}

@test "a read gh deferred (exit 75, the App's budget spent) exits 75 at once, with no more reads (ar-7445)" {
  replies "$(run_json in_progress)" defer "$(run_json completed success)"
  run "$WAIT" 9
  assert_failure 75
  assert_output --partial 'gh deferred the read of run 9'
  assert_equal "$(grep -c . "$BATS_TEST_TMPDIR/gh.log")" 2
}

@test "a run still open at the guard exits 4; one that completes on that read does not" {
  replies "$(run_json in_progress)"
  SECONDS=$((12 * 3600)) run "$WAIT" 5
  assert_failure 4
  assert_output --partial 'run 5 still in_progress after 12h'
  replies "$(run_json completed success)"
  SECONDS=$((12 * 3600)) run "$WAIT" 5
  assert_success
}

@test "--started exits 0 once the run leaves the queue, done or not, and reads no further (ar-8613)" {
  replies "$(run_json queued)" "$(run_json in_progress)" "$(run_json completed success)"
  run "$WAIT" --started 42 cut
  assert_success
  assert_output --partial 'cut: run 42 started (in_progress) https://x/runs/42'
  assert_equal "$(grep -c 'api repos/{owner}/{repo}/actions/runs/42 ' "$BATS_TEST_TMPDIR/gh.log")" 2
  # A run already done has started too, failed or not: its result is the full wait's to report.
  replies "$(run_json completed failure)"
  run "$WAIT" --started 42
  assert_success
  # A status outside the queued set counts as started, so the caller's budget bounds it.
  replies "$(run_json pending)" "$(run_json action_required)"
  run "$WAIT" --started 42
  assert_success
  assert_output --partial 'started (action_required)'
  # Forgejo's running is started; its waiting is still queued.
  replies "$(fj_json waiting)" "$(fj_json running)"
  GH_REPO=git.example/o/r run "$WAIT" --started 42
  assert_success
  assert_output --partial 'run 42 started (running)'
  # NEGATIVE CONTROL: still queued at the guard is exit 4, as a full wait is.
  replies "$(run_json queued)"
  SECONDS=$((12 * 3600)) run "$WAIT" --started 5
  assert_failure 4
  assert_output --partial 'run 5 still queued after 12h'
}

# try_json <attempt> <status> [conclusion]: run_json of that attempt.
try_json() { run_json "$2" "${3:-}" | sed "s/^{/{\"run_attempt\":$1,/"; }

@test "--attempt waits past the old attempt's failure for the new attempt's result (ar-11432, run 51139315297)" {
  replies "$(try_json 1 completed failure)" "$(try_json 2 queued)" "$(try_json 2 completed success)"
  run "$WAIT" --attempt 2 42 checks
  assert_success
  assert_output --partial 'waiting on run 42 attempt 2,'
  assert_output --partial 'checks: run 42 success https://x/runs/42'
  refute_output --partial failure
  assert_equal "$(cat "$BATS_TEST_TMPDIR/sleep.log")" $'60\n60'
  # The new attempt's own failure is the result.
  replies "$(try_json 1 completed success)" "$(try_json 2 completed failure)"
  run "$WAIT" --attempt 2 42
  assert_failure 1
  # A later attempt answers too: someone reran it again.
  replies "$(try_json 3 completed success)"
  run "$WAIT" --attempt 2 42
  assert_success
  # NEGATIVE CONTROL: with no --attempt the attempt read first is the result.
  replies "$(try_json 1 completed failure)" "$(try_json 2 completed success)"
  run "$WAIT" 42
  assert_failure 1
}

@test "--attempt keeps polling while only the old attempt is there, and prints no conclusion (ar-11432)" {
  replies "$(try_json 1 completed failure)" "$(try_json 1 completed failure)" "$(try_json 1 completed failure)" "$(try_json 2 completed success)"
  run "$WAIT" --attempt 2 42
  assert_success
  refute_output --partial failure
  assert_equal "$(grep -c . "$BATS_TEST_TMPDIR/sleep.log")" 3
  assert_equal "$(grep -c 'run 42 is still at attempt 1, completed; waiting for attempt 2' <<<"$output")" 1
  # An attempt that never comes ends at the guard, naming it.
  replies "$(try_json 1 completed failure)"
  SECONDS=$((12 * 3600)) run "$WAIT" --attempt 2 42
  assert_failure 4
  assert_output --partial 'run 42 attempt 2 still requested after 12h (the run is at attempt 1, completed)'
  refute_output --partial failure
  # --started, in either order: the old attempt is not the new one's start.
  replies "$(try_json 1 completed failure)" "$(try_json 2 in_progress)"
  run "$WAIT" --attempt 2 --started 42
  assert_success
  assert_output --partial 'run 42 started (in_progress)'
  assert_equal "$(grep -c . "$BATS_TEST_TMPDIR/sleep.log")" 1
}

@test "flags after the run id count as before it, and an unknown one is a usage error (ar-11432)" {
  replies "$(try_json 1 completed failure)" "$(try_json 2 completed success)"
  run "$WAIT" 42 --attempt 2 checks
  assert_success
  assert_output --partial 'checks: run 42 success'
  replies "$(run_json in_progress)"
  run "$WAIT" 42 --started
  assert_success
  rm "$BATS_TEST_TMPDIR/gh.log"
  run "$WAIT" 42 --atempt 2
  assert_failure 2
  assert_output --partial "unknown option '--atempt'"
  assert [ ! -e "$BATS_TEST_TMPDIR/gh.log" ]
}

@test "--attempt with no number, or on a Forgejo repo, is a usage error before any read (ar-11432)" {
  local bad
  for bad in '' 0 x; do
    run "$WAIT" --attempt "$bad" 42
    assert_failure 2
    assert_output --partial "--attempt takes the attempt's number"
  done
  GH_REPO=git.example/o/r run "$WAIT" --attempt 2 42
  assert_failure 2
  assert_output --partial 'is on Forgejo'
  assert [ ! -e "$BATS_TEST_TMPDIR/gh.log" ]
  assert [ ! -e "$BATS_TEST_TMPDIR/curl.log" ]
}

@test "no id or a non-numeric id is a usage error, and gh is never called" {
  run "$WAIT"
  assert_failure 2
  assert_output --partial 'GH_REPO'
  run "$WAIT" abc
  assert_failure 2
  assert [ ! -e "$BATS_TEST_TMPDIR/gh.log" ]
}

@test "a Forgejo repo (GH_REPO as HOST/OWNER/REPO) is read from its API by run number, never gh" {
  replies "$(fj_json waiting)" "$(fj_json running)" "$(fj_json success)"
  GH_REPO=git.example/o/r run "$WAIT" 42
  assert_success
  assert_output --partial 'run 42: run 42 success https://git.example/o/r/actions/runs/42'
  assert_equal "$(cat "$BATS_TEST_TMPDIR/sleep.log")" $'60\n60'
  assert_equal "$(grep -c 'api/v1/repos/o/r/actions/runs?run_number=42&limit=1&page=1$' "$BATS_TEST_TMPDIR/curl.log")" 3
  assert [ ! -e "$BATS_TEST_TMPDIR/gh.log" ]
  replies "$(fj_json failure)"
  GH_REPO=git.example/o/r run "$WAIT" 42
  assert_failure 1
  replies "$(fj_json cancelled)"
  GH_REPO=git.example/o/r run "$WAIT" 42
  assert_failure 1
}

@test "a Forgejo run not listed yet, or a reply for another run, is a failed read" {
  replies '{"workflow_runs":[],"total_count":0}' "$(fj_json success)"
  GH_REPO=git.example/o/r run "$WAIT" 42
  assert_success
  assert_equal "$(grep -c . "$BATS_TEST_TMPDIR/sleep.log")" 1
  # A server that ignored run_number would answer with its newest run: 42 is never read as 57's result.
  rm -f "$BATS_TEST_TMPDIR/n"
  replies "$(fj_json success | sed 's/"index_in_repo":42/"index_in_repo":57/')"
  GH_REPO=git.example/o/r run "$WAIT" 42
  assert_failure 3
  refute_output --partial success
}

# The same run read by its own id: Forgejo's by-id endpoint answers one run, not a list.
fj_id_json() { printf '{"id":26766,"index_in_repo":389,"status":"%s","html_url":"https://git.example/o/r/actions/runs/389"}' "$1"; }

@test "a Forgejo run named by its own id, not its page number, is read by id and pinned there (ar-9859)" {
  replies '{"workflow_runs":[],"total_count":0}' "$(fj_id_json running)" "$(fj_id_json failure)"
  GH_REPO=git.example/o/r run "$WAIT" 26766
  assert_failure 1
  assert_output --partial 'run 26766 failure https://git.example/o/r/actions/runs/389'
  # One list read found nothing; after that the wait stays on the by-id endpoint.
  assert_equal "$(grep -c 'runs?run_number=26766' "$BATS_TEST_TMPDIR/curl.log")" 1
  assert_equal "$(grep -c 'runs/26766$' "$BATS_TEST_TMPDIR/curl.log")" 2
  assert [ ! -e "$BATS_TEST_TMPDIR/gh.log" ]
}

@test "a failed list read is retried by list, never read as an id; an empty list then answered by id is (ar-9859)" {
  replies fail '{"workflow_runs":[],"total_count":0}' "$(fj_id_json success)"
  GH_REPO=git.example/o/r run "$WAIT" 26766
  assert_success
  assert_output --partial 'read as the run'"'"'s API id (its page is 389)'
  # Poll 1: the list read failed and went no further. Poll 2: an empty list, so one by-id read.
  assert_equal "$(grep -c 'runs/26766$' "$BATS_TEST_TMPDIR/curl.log")" 1
  assert_equal "$(grep -c 'runs?run_number=26766' "$BATS_TEST_TMPDIR/curl.log")" 2
}

@test "a by-id reply for another run is a failed read, and a page number wins over an id" {
  replies '{"workflow_runs":[],"total_count":0}' "$(fj_id_json success | sed 's/"id":26766/"id":26767/')"
  GH_REPO=git.example/o/r run "$WAIT" 26766
  assert_failure 3
  refute_output --partial success
  replies "$(printf '{"workflow_runs":[{"id":900,"index_in_repo":42,"status":"success","html_url":"https://git.example/o/r/actions/runs/42"}]}')"
  GH_REPO=git.example/o/r run "$WAIT" 42
  assert_success
  assert [ "$(grep -c 'runs/42$' "$BATS_TEST_TMPDIR/curl.log")" = 0 ]
}

@test "a HOST/OWNER/REPO on a host SO_FORGEJO_HOSTS does not list is gh's, and no Forgejo token goes there" {
  replies '{"status":"completed","conclusion":"success","html_url":"https://github.com/o/r/actions/runs/7"}'
  GH_REPO=github.com/o/r run "$WAIT" 7
  assert_success
  assert_output --partial 'run 7 success https://github.com/o/r/actions/runs/7'
  assert [ ! -e "$BATS_TEST_TMPDIR/curl.log" ]
  grep -q 'actions/runs/7 ' "$BATS_TEST_TMPDIR/gh.log"
}

@test "with no GH_REPO, a checkout that lands on Forgejo is read there" {
  git init -q "$BATS_TEST_TMPDIR/co" && git -C "$BATS_TEST_TMPDIR/co" remote add origin https://git.example/o/r.git
  cd "$BATS_TEST_TMPDIR/co"
  replies "$(fj_json success)"
  run "$WAIT" 42
  assert_success
  assert_output --partial 'https://git.example/o/r/actions/runs/42'
  assert [ ! -e "$BATS_TEST_TMPDIR/gh.log" ]
}

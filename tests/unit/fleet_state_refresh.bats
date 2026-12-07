#!/usr/bin/env bats
# state_refresh (.local/lib/fleet-state-doc.sh): a reader has the one writer refresh the state document
# (a start of fleet-state.service, which joins a running tick) and then checks it: fresh, and with a
# since epoch, generated at or after it, starting the unit at most twice (ar-7540).

setup() {
  load '../vendor/bats-support/load'
  load '../vendor/bats-assert/load'
  REPO_ROOT="$(cd "${BATS_TEST_DIRNAME}/../.." && pwd)"
  # shellcheck source=../../.local/lib/fleet-state-doc.sh
  . "$REPO_ROOT/.local/lib/fleet-state-doc.sh"
  F="$BATS_TEST_TMPDIR/state.json"
  # The start: it logs itself, then stamps the document with the next epoch in $BATS_TEST_TMPDIR/epochs
  # (one a line, consumed in order); none left is a tick that wrote nothing.
  START="$BATS_TEST_TMPDIR/a start"   # a path with a space, as the ui sandbox has: the override is taken whole
  printf '%s\n' '#!/usr/bin/env bash' 'd=${BATS_TEST_TMPDIR}; echo start >> "$d/starts"' \
    'e=$(head -n 1 "$d/epochs" 2>/dev/null); sed -i 1d "$d/epochs" 2>/dev/null' \
    '[ -n "$e" ] || exit 0' 'jq -n --argjson e "$e" "{generated_epoch: \$e, sessions: []}" > "$F"' > "$START"
  chmod +x "$START"
  export BATS_TEST_TMPDIR F FLEET_STATE_REFRESH="$START"
}

starts() { wc -l < "$BATS_TEST_TMPDIR/starts"; }

@test "state_refresh: one start that leaves a fresh document succeeds" {
  date +%s > "$BATS_TEST_TMPDIR/epochs"
  run state_refresh "$F"
  assert_success
  assert_equal "$(starts)" 1
}

@test "state_refresh: a joined tick that began before since gets one more start, and a second one still before it fails" {
  now=$(date +%s)
  printf '%s\n' $((now - 30)) "$now" > "$BATS_TEST_TMPDIR/epochs"
  run state_refresh "$F" "$now"
  assert_success
  assert_equal "$(starts)" 2
  # Negative control: both ticks predate since, so it fails after two starts, never a third.
  rm -f "$BATS_TEST_TMPDIR/starts"
  printf '%s\n' $((now - 30)) $((now - 20)) "$now" > "$BATS_TEST_TMPDIR/epochs"
  run state_refresh "$F" "$now"
  assert_failure
  assert_output --partial 'still predates'
  assert_equal "$(starts)" 2
}

@test "state_refresh: a start that leaves no document, or a stale one, fails and names fleet-state.service" {
  run state_refresh "$F"
  assert_failure
  assert_output --partial 'no state document'
  assert_output --partial 'fleet-state.service'
  echo $(( $(date +%s) - $(state_stale_secs) - 60 )) > "$BATS_TEST_TMPDIR/epochs"
  run state_refresh "$F"
  assert_failure
  assert_output --partial 'm old: check fleet-state.service'
}

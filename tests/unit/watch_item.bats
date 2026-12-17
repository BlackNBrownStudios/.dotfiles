#!/usr/bin/env bats
# lib/watch-item.sh: watch_quarantine reads `watch-companion-loop quarantined` (stubbed here) the way its callers run it, under pipefail, so a quarantine anywhere in a long list is found (ar-7557).

setup() {
  load '../vendor/bats-support/load'
  load '../vendor/bats-assert/load'
  ROOT="$(cd "${BATS_TEST_DIRNAME}/../.." && pwd)"
  LIB="$ROOT/.local/lib/watch-item.sh"
  mkdir -p "$BATS_TEST_TMPDIR/bin"
  cat >"$BATS_TEST_TMPDIR/bin/watch-companion-loop" <<'EOF'
#!/usr/bin/env bash
[ "$1" = quarantined ] || exit 2
[ "${QUARANTINED_RC:-0}" = 0 ] || { cat "$QUARANTINED"; exit "$QUARANTINED_RC"; }
# exec, so a reader that stops early SIGPIPEs the stub itself, as it does the real loop, and pipefail sees the 141
exec cat "$QUARANTINED"
EOF
  chmod +x "$BATS_TEST_TMPDIR/bin/watch-companion-loop"
  export PATH="$BATS_TEST_TMPDIR/bin:$PATH" QUARANTINED="$BATS_TEST_TMPDIR/quarantined"
}

# quarantine_of <watch> -> watch_quarantine's line and status, under the callers' shell options
quarantine_of() {
  bash -c 'set -euo pipefail; . "$0"; watch_quarantine "$1" && echo "rc=0" || echo "rc=$?"' "$LIB" "$1"
}

@test "watch_quarantine finds a quarantine above a list longer than a pipe buffer, under pipefail (ar-7557)" {
  printf 'playground-release-runs\t2026-12-07T01:00:00-08:00\tucp-3998\tv0.5.8 legs age out\n' >"$QUARANTINED"
  # Past 64 KB, so a reader that stopped at the first line leaves the stub blocked on the pipe and SIGPIPEd.
  awk 'BEGIN { for (i = 1; i <= 3000; i++) printf "other-%04d\t2026-12-08T00:00:00-08:00\task:abc\tpadding to fill the pipe\n", i }' >>"$QUARANTINED"
  [ "$(wc -c <"$QUARANTINED")" -gt 65536 ]
  run quarantine_of playground-release-runs
  assert_output $'ucp-3998 2026-12-07T01:00:00-08:00\nrc=0'
}

@test "watch_quarantine: no quarantine, an owner of -, and a loop that fails are all 1" {
  printf 'spend\t2026-12-02T00:00:00-08:00\t-\tno owner\n' >"$QUARANTINED"
  run quarantine_of spend
  assert_output 'rc=1'
  run quarantine_of release-links
  assert_output 'rc=1'
  printf 'spend\t2026-12-02T00:00:00-08:00\task:aRMp2v\tthe cap\n' >"$QUARANTINED"
  QUARANTINED_RC=1 run quarantine_of spend
  assert_output 'rc=1'
}

# held_of <watch> [<epoch>] -> watch_close_held's status against the state dir here, no route owner and no quarantine
held_of() {
  printf '#!/usr/bin/env bash\nexit 1\n' >"$BATS_TEST_TMPDIR/bin/fleet-triage"
  chmod +x "$BATS_TEST_TMPDIR/bin/fleet-triage"
  : >"$QUARANTINED"
  SENTINEL_STATE="$BATS_TEST_TMPDIR/state" bash -c 'set -uo pipefail; . "$0"; watch_close_held "$@" && echo "rc=0" || echo "rc=$?"' "$LIB" "$@"
}

@test "watch_close_held with an epoch holds only on a red reading taken at or after it (ar-9334)" {
  mkdir -p "$BATS_TEST_TMPDIR/state"
  echo TRIP >"$BATS_TEST_TMPDIR/state/w.state"
  echo 2000 >"$BATS_TEST_TMPDIR/state/w.lastrun"
  run held_of w
  assert_output 'rc=0'
  run held_of w 1500
  assert_output 'rc=0'
  run held_of w 2000
  assert_output 'rc=0'
  # A reading older than the epoch, an unreadable lastrun and an OK reading decide nothing.
  run held_of w 2500
  assert_output 'rc=1'
  echo soon >"$BATS_TEST_TMPDIR/state/w.lastrun"
  run held_of w 1500
  assert_output 'rc=1'
  echo 2000 >"$BATS_TEST_TMPDIR/state/w.lastrun"
  echo OK >"$BATS_TEST_TMPDIR/state/w.state"
  run held_of w 1500
  assert_output 'rc=1'
}

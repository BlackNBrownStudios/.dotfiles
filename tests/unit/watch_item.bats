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

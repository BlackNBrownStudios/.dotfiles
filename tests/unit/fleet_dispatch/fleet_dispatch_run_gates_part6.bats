#!/usr/bin/env bats
# A part of fleet_dispatch_run_gates.bats (see its header), split so each part fits one pool shard, under tests/shard.sh's SHARD_POOL_SECONDS (ar-8486).
# shard-seconds: 149 (main run 48349454627's per-test JUnit times for these tests; tests/shard.sh reads it until main's table lists this file)

load 'common'


# 2026-12-04: every pass asked for canaries no lane could queue (no source, a spent quota, the week queued), about 20s a pass for nothing (ar-7459).
@test "canary top-up: a top-up that queued nothing is not asked again in its week for DISPATCH_CANARY_IDLE_MIN; a new week or the time passing asks again" {
  project game beta "$SANDBOX/repos/game"
  export ACCT_FLEET_CAP=6 DISPATCH_CANARY_IDLE_MIN=60
  fleet_state 8
  stub fleet-triage "[ \"\$1\" = canary ] || exit 0; echo \"\$*\" >> '$SANDBOX/bench.calls'; echo 'canary: codex/sol not queued, no source'"
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  assert_success
  assert_equal "$(cat "$SANDBOX/bench.calls")" 'canary queue --max 5'
  rm "$SANDBOX/bench.calls"
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  assert_success
  [ ! -e "$SANDBOX/bench.calls" ] || fail "an idle top-up asked again within the hour: $(cat "$SANDBOX/bench.calls")"
  # Positive controls: the idle stamp of an earlier week, or one older than the cadence, asks again.
  echo "2000w01 $(date +%s)" > "$FLEET_DISPATCH_DIR/canary-idle"
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  assert_equal "$(cat "$SANDBOX/bench.calls")" 'canary queue --max 5'
  rm "$SANDBOX/bench.calls"
  echo "$(date +%Gw%V) $(( $(date +%s) - 3601 ))" > "$FLEET_DISPATCH_DIR/canary-idle"
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  assert_equal "$(cat "$SANDBOX/bench.calls")" 'canary queue --max 5'
  # A top-up that queued one clears the stamp, so the next pass asks again.
  rm "$SANDBOX/bench.calls"
  stub fleet-triage "[ \"\$1\" = canary ] || exit 0; echo \"\$*\" >> '$SANDBOX/bench.calls'; echo 'canary: 1 queued for 2026w47'"
  echo "2000w01 0" > "$FLEET_DISPATCH_DIR/canary-idle"
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  [ ! -e "$FLEET_DISPATCH_DIR/canary-idle" ] || fail "a top-up that queued kept the idle stamp"
  # A top-up that failed is not stamped: the next pass asks again.
  stub fleet-triage "[ \"\$1\" = canary ] || exit 0; echo \"\$*\" >> '$SANDBOX/bench.calls'; echo 'canary: the queue is unreadable, so no lane is topped up'; exit 1"
  # This pass has no stamp to read, and reads none quietly: the open error went to the runner log every pass (ar-10208).
  # Its stderr goes to a file and only its count is shown, so a failure prints no shell error that fail-before.sh reads as structural.
  "$REPO_ROOT/.local/bin/fleet-dispatch" run >/dev/null 2>"$SANDBOX/dispatch.err" || true
  [ ! -e "$FLEET_DISPATCH_DIR/canary-idle" ] || fail "a failed top-up wrote the idle stamp: $(cat "$FLEET_DISPATCH_DIR/canary-idle")"
  n=$(grep -c 'canary-idle' "$SANDBOX/dispatch.err" || true)
  [ "$n" = 0 ] || fail "a pass with no idle stamp logged $n stderr line(s) about reading it"
}

# 2026-12-28: five week-52 canaries filled DISPATCH_CANARY_KEEP=5, so the top-up wanted 0, never asked the queue verb, and the
# 12 due pair runs (canary-pair-due, which only that verb reads) never queued (ar-11649).
@test "canary top-up: a keep full of an earlier week's canaries is retired and topped up, so the queue verb (and its pair runs) is asked" {
  project game beta "$SANDBOX/repos/game"
  export ACCT_FLEET_CAP=6
  fleet_state 8
  for t in a b c d e; do agent-queue add --project game --slug "old-$t" --priority low --from canary --tags canary "check(canary): $t 2026w52" >/dev/null; done
  # The stub retires the way canary-retire does: it drops every queued canary and says the count.
  stub fleet-triage "[ \"\$1\" = canary ] || exit 0; echo \"\$*\" >> '$SANDBOX/bench.calls'
    if [ \"\$2\" = retire ]; then for s in a b c d e; do agent-queue drop old-\$s --why superseded >/dev/null; done; echo 'fleet-bench: canary: retired 5 queued item(s) of an earlier week than 2026w53'
    else echo 'canary: 12 queued for 2026w53 (claude/pair)'; fi"
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  assert_success
  assert_equal "$(cat "$SANDBOX/bench.calls")" $'canary retire\ncanary queue --max 5'
  assert_output --partial 'canary top-up: fleet-bench: canary: retired 5 queued item(s)'
  assert_output --partial 'canary top-up (keep 5, 0 queued, 5 wanted)'
  # Negative control: a keep full of canaries the retire leaves (this week's) asks for none.
  rm "$SANDBOX/bench.calls"
  for t in a b c d e; do agent-queue add --project game --slug "now-$t" --priority low --from canary --tags canary "check(canary): $t 2026w53" >/dev/null; done
  stub fleet-triage "[ \"\$1\" = canary ] || exit 0; echo \"\$*\" >> '$SANDBOX/bench.calls'"
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  assert_success
  assert_equal "$(cat "$SANDBOX/bench.calls")" 'canary retire'
}

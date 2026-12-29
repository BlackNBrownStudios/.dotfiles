#!/usr/bin/env bats
# A part of fleet_dispatch_run_gates.bats (see its header), split so each part fits one pool shard, under tests/shard.sh's SHARD_POOL_SECONDS (ar-8486).
# shard-seconds: 149 (main run 48349454627's per-test JUnit times for these tests; tests/shard.sh reads it until main's table lists this file)

load 'common'


# 2026-12-04: every pass asked for canaries no lane could queue (no source, a spent quota, the week queued), about 20s a pass for nothing (ar-7459).
@test "canary top-up: a top-up that queued nothing is not asked again in its week for DISPATCH_CANARY_IDLE_MIN; a new week or the time passing asks again" {
  project game beta "$SANDBOX/repos/game"
  run_room 0
  export DISPATCH_CANARY_IDLE_MIN=60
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

# 2026-12-24: the runners hold skipped every fleet-dispatch fire, the reap with it, so the sessions the pause ended read
# Running for 12 hours. fleet-dispatch now runs under it (HOLD_SELF=yes) and only settles them (ar-11644).
@test "a pass under a runners hold settles ended sessions and starts nothing: no promote, judge or start (ar-11644)" {
  game_ready
  started_item gone lab:game-agent-1
  stub agent-hold '[ "$2" = runners ] || exit 0; echo "held: runners since 2026-12-24T08:00:00-0800 by human: pause"; exit 1'
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  assert_success
  assert_output --partial 'paused (held: runners): settled ended sessions, starting nothing'
  assert_equal "$(outcome)" NOOP
  assert_not_called 'wt new'
  assert_not_called 'judge called'
  [ -n "$(qitem queued gone)" ] || fail "the ended session's item did not go back to the queue: $(ls -R "$AGENT_QUEUE_DIR")"
  assert_equal "$(find "$AGENT_QUEUE_DIR/queued" -name '*.md' | wc -l)" 1
  # Its early return clears its stop work (stop_work), so a paused pass is no stopped one (ar-11638 review).
  refute_output --partial 'pass stopped after '
  [ ! -s "$FLEET_DISPATCH_DIR/pass-steps.jsonl" ] || assert_equal "$(jq -r .stopped "$FLEET_DISPATCH_DIR/pass-steps.jsonl" | sort -u)" false
  # Negative control: released, the same pass promotes and starts.
  stub agent-hold 'exit 0'
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  assert_success
  assert_called 'wt new'
}

# 2026-12-28: five week-52 canaries filled DISPATCH_CANARY_KEEP=5 into week 53, so the top-up wanted 0 and never asked the
# queue verb, which alone retires them and reads canary-pair-due; the 12 due pair runs never queued (ar-11649).
@test "canary top-up: an earlier week's queued canaries hold no keep slot, so the queue verb (its retire and pair runs) is asked" {
  project game beta "$SANDBOX/repos/game"
  run_room 0
  old=$(date -d '-7 days' +%Gw%V) week=$(date +%Gw%V)
  for t in a b c d e; do agent-queue add --project game --slug "old-$t" --priority low --from canary --tags canary "check(canary): $t $old" >/dev/null; done
  stub fleet-triage "[ \"\$1\" = canary ] || exit 0; echo \"\$*\" >> '$SANDBOX/bench.calls'; echo 'canary: 5 queued for $week'"
  : > "$SANDBOX/bench.calls"   # an empty log, so a pass that asks nothing fails the assert, not a cat of no file
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  assert_success
  assert_equal "$(cat "$SANDBOX/bench.calls")" 'canary queue --max 5'
  assert_output --partial 'canary top-up (keep 5, 0 queued, 5 wanted)'
  # Negative control: five of this week's canaries fill the keep, and nothing is asked.
  : > "$SANDBOX/bench.calls"
  for t in a b c d e; do agent-queue drop "old-$t" --why test >/dev/null; agent-queue add --project game --slug "now-$t" --priority low --from canary --tags canary "check(canary): $t $week" >/dev/null; done
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  assert_success
  [ ! -s "$SANDBOX/bench.calls" ] || fail "a keep of this week's canaries asked: $(cat "$SANDBOX/bench.calls")"
}

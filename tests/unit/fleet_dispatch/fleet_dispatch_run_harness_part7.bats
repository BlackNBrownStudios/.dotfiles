#!/usr/bin/env bats
# A part of fleet_dispatch_run_harness.bats (see its header), split so each part fits one pool shard, under tests/shard.sh's SHARD_POOL_SECONDS (ar-8486).

load 'fleet_dispatch_run_harness'
load 'fleet_dispatch_run_harness_part2'


# ar-4971: the hub bar's Machines line reads each worker's slots from the pass's snapshot, never over ssh itself.
@test "a real pass stores hosts --json as one array beside the candidates; a dry pass writes none; it runs no ssh for stuck" {
  route_ready
  acct main:ok
  WORKER_MEM=$(mem_slots 1) worker '2.0 16 1 50'
  snap="$HOME/.local/state/agentctl/dispatch/hosts.json"
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run --dry-run
  [ ! -e "$snap" ] || fail "a dry pass wrote the hosts snapshot"
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  [ -e "$snap" ] || fail "a real pass wrote no hosts snapshot: $output"
  assert_equal "$(jq -c '[.[] | select(.holder | not) | {name, max_live}]' "$snap")" '[{"name":"razer-laptop","max_live":1}]'
  jq -e '.[0].free | type == "number"' "$snap" >/dev/null || fail "the worker's free slots are not a number: $(cat "$snap")"
  # The same rows `hosts --json` prints, so a reader of the file and of the verb agree.
  run "$REPO_ROOT/.local/bin/fleet-dispatch" hosts --json
  assert_equal "$(jq -c '[.name, .max_live]' <<<"$output")" "$(jq -c '.[0] | [.name, .max_live]' "$snap")"
  # stuck_on is one ssh per worker and the bar reads no stuck, so the snapshot leaves it null.
  jq -e '.[0].stuck == null' "$snap" >/dev/null || fail "the snapshot counted stuck items: $(cat "$snap")"
  [ -z "$(ls "${snap%/*}" | grep '^hosts\.json\.')" ] || fail "a temp file was left behind: $(ls "${snap%/*}")"
}


# ar-7915: a pass wrote hosts.json only at its end, so a cleared store conflict stayed on the bar for a 23-minute pass.
@test "a kick that probed the workers rewrites the hosts snapshot, each row with a numeric probed epoch, beside a pass too; one held by the start phase leaves it" {
  route_ready
  acct main:ok
  # The probe's ninth field is the worker's clock when it answered (`date +%s` after btime).
  worker '2.0 16 1 50 0 1 - 1764640000 1764650000'
  fleet_state 0
  export FLEET_HOST=state
  snap="$HOME/.local/state/agentctl/dispatch/hosts.json"
  # A pass first, for the headroom and failure rates the kick's rows reuse; then a snapshot no probe wrote.
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  [ -e "$snap" ] || fail "a real pass wrote no hosts snapshot: $output"
  echo '[]' > "$snap"
  run "$REPO_ROOT/.local/bin/fleet-dispatch" kick
  assert_success
  assert_equal "$(jq -c '[.[] | .name]' "$snap")" '["razer-laptop","state"]'
  assert_equal "$(jq -c '.[0].probed' "$snap")" 1764650000
  jq -e 'all(.[]; .probed | type == "number")' "$snap" >/dev/null || fail "a row has no numeric probed: $(cat "$snap")"
  # The kick read no queue for the rates: they are the last snapshot's, here the [] it replaced.
  assert_equal "$(jq -c 'map(.fails)' "$snap")" '[null,null]'
  # ar-8793: a kick beside a pass outside its start phase (the mark names the kick itself, exec'd under the held lock)
  # writes its probe too: the pass's own write may be half an hour off, past the bar's stale mark.
  mkdir -p "$FLEET_DISPATCH_DIR"
  echo '[]' > "$snap"
  run flock "$FLEET_DISPATCH_DIR/.lock" bash -c 'echo $$ > "$1/.beside-open"; exec "$2" kick' _ "$FLEET_DISPATCH_DIR" "$REPO_ROOT/.local/bin/fleet-dispatch"
  refute_output --partial 'a pass is in its start phase'
  assert_equal "$(jq -c '[.[] | .name]' "$snap")" '["razer-laptop","state"]'
  assert_equal "$(jq -c '.[0].probed' "$snap")" 1764650000
  # Negative control: a kick held by a pass in its start phase (no .beside-open) probes nothing and leaves it.
  echo '[]' > "$snap"
  rm -f "$FLEET_DISPATCH_DIR/.beside-open"
  run flock "$FLEET_DISPATCH_DIR/.lock" "$REPO_ROOT/.local/bin/fleet-dispatch" kick
  assert_output --partial 'a pass is in its start phase'
  assert_equal "$(cat "$snap")" '[]'
}


# ar-8793: a pass wrote hosts.json only at its end, so a pass the unit killed at RuntimeMaxSec, or still in its judge,
# wrote none: on 2026-12-10 the bar dropped every worker's slot for an hour while dispatch kept starting work.
@test "a pass writes the hosts snapshot right after its probe, a dead worker's row naming it unreachable" {
  route_ready
  acct main:ok
  worker '2.0 16 1 50 0 1 - 1764640000 1764650000'
  echo 255 > "$NOTES_FIXTURE/ssh.rc"
  snap="$HOME/.local/state/agentctl/dispatch/hosts.json"
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  [ -e "$snap" ] || fail "a real pass wrote no hosts snapshot: $output"
  assert_equal "$(jq -r '.[0].why' "$snap")" 'razer-laptop did not answer over ssh'
  # The write follows the probe (room), ahead of the starts and the judge, so a pass that never reaches its end wrote it.
  local steps; steps=$(grep -o 'pass steps: .*' <<<"$output") || fail "no pass steps line: $output"
  [[ $steps == *", room "*"s, hosts "*"s, "*"rest ("*", judge "* ]] || fail "the hosts snapshot was not written after the probe: $steps"
  # Negative control: no hosts step ahead of the probe.
  [[ $steps != *", hosts "*", room "* ]] || fail "the hosts snapshot was written before the probe: $steps"
}


@test "a pass's end write reuses its probe write's failure rates, and leaves a snapshot a kick wrote since" {
  hosts_write() { echo "hosts_write $*" >> "$BATS_TEST_TMPDIR/writes"; }
  mkdir -p "${HOSTS_SNAP%/*}"
  echo '[]' > "$HOSTS_SNAP"
  stat -c %.9Y "$HOSTS_SNAP" > "$HOSTS_SNAP.pass"
  hosts_end_write
  assert_equal "$(cat "$BATS_TEST_TMPDIR/writes")" 'hosts_write --kick'
  [ ! -e "$HOSTS_SNAP.pass" ] || fail "the end write left the probe write's mark for the next pass"
  # A kick beside the pass wrote since: its probe is newer, so the end write leaves it.
  : > "$BATS_TEST_TMPDIR/writes"
  stat -c %.9Y "$HOSTS_SNAP" > "$HOSTS_SNAP.pass"
  touch -d '+1 second' "$HOSTS_SNAP"
  hosts_end_write
  assert_equal "$(cat "$BATS_TEST_TMPDIR/writes")" ''
  # Negative control: a pass whose write after the probe did not land (no mark) writes it whole, fresh rates and all.
  hosts_end_write
  assert_equal "$(cat "$BATS_TEST_TMPDIR/writes")" 'hosts_write '
}


@test "the hosts snapshot carries each worker's boot, firing alerts and 7-day failure rate; an OK watch or an older probe says none" {
  route_ready
  acct main:ok
  worker '2.0 16 1 50 0 1 - 1764640000'
  # Two failed and one landed on the worker, a cancelled one and a workstation one (no host) are left out of the rate.
  done_on f1 razer-laptop failed; done_on f2 razer-laptop failed; done_on l1 razer-laptop landed
  done_on c1 razer-laptop cancelled; done_on w1 '' failed
  # An item that finished before the window is no part of it.
  done_on old razer-laptop failed "$(date -u -d '9 days ago' +%FT%TZ)"
  local w="$HOME/.local/state/watch-companion"
  mkdir -p "$w"
  printf 'TRIP\n' > "$w/alertmanager-fleet.state"
  printf 'HostDownUnexplained razer-laptop\nNodeQuarantined asus-laptop\n' > "$w/alertmanager-fleet.out"
  export TRIAGE_WATCH_STATE="$w"
  snap="$HOME/.local/state/agentctl/dispatch/hosts.json"
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  [ -e "$snap" ] || fail "a real pass wrote no hosts snapshot: $output"
  assert_equal "$(jq -c '.[0] | [.boot, .alerts, .fails]' "$snap")" '[1764640000,["HostDownUnexplained"],{"failed":2,"total":3}]'
  # Negative control: an alertmanager-fleet watch that reads OK has no firing alert, whatever its last evidence holds.
  printf 'OK\n' > "$w/alertmanager-fleet.state"
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  assert_equal "$(jq -c '.[0].alerts' "$snap")" '[]'
  # A probe from a worker's older fleet-dispatch (no boot field) reads null, not a wrong number.
  worker '2.0 16 1 50 0 1 -'
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  assert_equal "$(jq -c '.[0].boot' "$snap")" null
}

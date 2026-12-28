# shellcheck shell=bash
# The setup and fixtures tests/unit/fleet_dispatch/fleet_dispatch_run_trainee*.bats (five files) all load, so CI shards can spread them.

load 'common'
bats_require_minimum_version 1.5.0

# over_pace_here -- this machine's 1-minute load is twice its cores, over any MAX_LOAD pace.
over_pace_here() { echo "$(( $(nproc) * 2 )).00 1 1 1/1 1" > "$DISPATCH_LOADAVG"; }

# floor_once_a_day <words> -- the store holds a line whose cause has <words>, and never two on one UTC day. Counted by
# day, so a run that crosses midnight UTC still passes (PR 6924 run 51199531001, 23:59:55 to 00:00:23, counted 2).
floor_once_a_day() {
  run jq -sr --arg w "$1" 'map(select(.why | contains($w)) | .ts[0:10]) | length > 0 and length == (unique | length)' "$FLEET_DISPATCH_DIR/trainee-floor.jsonl"
  assert_output true
}

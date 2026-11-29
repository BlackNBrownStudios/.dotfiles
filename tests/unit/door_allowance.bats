#!/usr/bin/env bats
# door-allowance.sh: a door's daily allowance follows its 7-day ship count, with a floor (ar-6540).

setup() {
  load '../vendor/bats-support/load'
  load '../vendor/bats-assert/load'
  load '../helpers/sandbox'
  sandbox_init basic
  # shellcheck source=/dev/null
  . "$REPO_ROOT/.local/lib/door-allowance.sh"
  REC="$SANDBOX/ingest.jsonl"; : >"$REC"
  TODAY="$(date +%F)"; OLD="$(date -d '10 days ago' +%F)"
}

# ev <date> <action> <by> <id> [lane]: one record line.
ev() { printf '{"ts":"%sT10:00:00-08:00","action":"%s","from":"zz","to":"","lane":"%s","text":"x","id":"%s","by":"%s"}\n' "$1" "$2" "${5:-agent}" "$4" "$3" >>"$REC"; }

@test "no shipped row leaves the floor, and the rows filed today count as taken" {
  for i in 1 2 3; do ev "$TODAY" filed inbox-triage "zz-$i"; done
  door_load inbox-triage "$REC"
  assert_equal "$DOOR_ALLOWANCE" 6
  assert_equal "$DOOR_TAKEN" 3
  assert_equal "$(door_room)" 3
}

@test "the allowance is ceil(shipped / 7 x headroom): 70 shipped at 150% is 15" {
  for i in $(seq 1 70); do ev "$OLD" added inbox-plan "zz-$i"; ev "$TODAY" merged s1 "zz-$i" ""; done
  DOOR_HEADROOM_PCT=150 door_load inbox-plan "$REC"
  assert_equal "$DOOR_SHIPPED" 70
  assert_equal "$DOOR_ALLOWANCE" 15
  assert_equal "$DOOR_TAKEN" 0
}

@test "a spent day has no room, and only the door's own agent rows count (negative control)" {
  for i in 1 2 3 4 5 6; do ev "$TODAY" added inbox-plan "zz-$i"; done
  ev "$TODAY" added inbox-triage zz-90
  ev "$TODAY" added inbox-plan zz-91 human
  door_load inbox-plan "$REC"
  assert_equal "$DOOR_TAKEN" 6
  assert_equal "$(door_room)" 0
  run door_reason
  assert_output 'inbox-plan allowance 6 a day (0 shipped in 7 days x 150%, floor 6), 6 taken today'
}

@test "a merge older than 7 days is no ship, and a merge of another door's row is not this door's" {
  ev "$OLD" added inbox-plan zz-1; ev "$(date -d '8 days ago' +%F)" merged s1 zz-1 ""
  ev "$OLD" added inbox-triage zz-2; ev "$TODAY" merged s1 zz-2 ""
  door_load inbox-plan "$REC"
  assert_equal "$DOOR_SHIPPED" 0
}

@test "an unreadable record sets no limit: no allowance, no room line" {
  run door_load inbox-plan "$SANDBOX/missing.jsonl"
  assert_failure
  door_load inbox-plan "$SANDBOX/missing.jsonl" || true
  assert_equal "$DOOR_ALLOWANCE" ""
  assert_equal "$(door_room)" ""
}

@test "the never-held reasons are the urgent ones in the reasons file and a firing alert" {
  printf '# slug\tpriority\tmeaning\noutage\turgent\tx\nred-main\thigh\ty\n' >"$SANDBOX/reasons.tsv"
  re="$(door_urgent_re "$SANDBOX/reasons.tsv")"
  [[ "fix(ci): a red #why/outage #x" =~ $re ]]
  [[ "fix(ci): a red #why/firing-alert" =~ $re ]]
  [[ ! "fix(ci): a red #why/red-main #x" =~ $re ]]
}

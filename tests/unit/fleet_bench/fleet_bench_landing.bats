#!/usr/bin/env bats
# fleet-bench landing score: nightly-measure's landing-score step and the outcome it declares.
# One of the tests/unit/fleet_bench/*.bats files; the setup and fixtures they share are in common.bash.

load 'common'
bats_require_minimum_version 1.5.0

@test "landing score declares its outcome under its step name: WORKED with items, NOOP with none, FAILED on an unreadable queue (ar-12973)" {
  printf '#!/usr/bin/env bash\ncat "%s"\n' "$SANDBOX/items.json" > "$SANDBOX/bin/items-stub"
  chmod +x "$SANDBOX/bin/items-stub"
  jq -cn --arg q "$(date -ud "@$((T0 - 2 * 86400))" +%FT%TZ)" --arg f "$(date -ud "@$((T0 - 86400))" +%FT%TZ)" '
    {slug: "a", project: "home-config", state: "done", outcome: "landed", queued: $q, finished: $f}' > "$SANDBOX/items.json"
  export BENCH_ALL_ITEMS_CMD=items-stub   # on PATH: the sandbox path has a space
  AGENTCTL_NAME=landing-score BENCH_NOW=$T0 run "$SUBJECT" landing score
  assert_success
  assert_output --partial 'landing: 1 projects scored'
  [ "$(head -c 6 "$AGENTCTL_STATE_DIR/landing-score/last-outcome")" = WORKED ]
  [ "$(wc -l < "$FLEET_BENCH_DIR/landing.jsonl")" -eq 1 ]   # the bench dir did not exist: the score made it

  : > "$SANDBOX/items.json"
  AGENTCTL_NAME=landing-score BENCH_NOW=$T0 run "$SUBJECT" landing score
  assert_success
  [ "$(head -c 4 "$AGENTCTL_STATE_DIR/landing-score/last-outcome")" = NOOP ]

  # the control: an unreadable queue fails the step and says why, instead of reading STALLED
  export BENCH_ALL_ITEMS_CMD=false
  AGENTCTL_NAME=landing-score BENCH_NOW=$T0 run "$SUBJECT" landing score
  assert_failure 1
  assert_output --partial 'the agent queue is unreadable'
  [ "$(head -c 6 "$AGENTCTL_STATE_DIR/landing-score/last-outcome")" = FAILED ]
}

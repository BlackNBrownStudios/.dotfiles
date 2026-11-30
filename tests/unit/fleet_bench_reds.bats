#!/usr/bin/env bats
# fleet-bench reds: which merged red fixes reds_unfixed counts. Split from fleet_bench.bats, which is
# past its size; the setup and fixtures both use are in fleet_bench/common.bash.

load 'fleet_bench/common'

# 2026-11-30 (ar-6977): mkt-costs-stale, routed owned:mkt-27, and playground-nightly, under a quarantine,
# counted in reds_unfixed though triage reads both as owned elsewhere and no merge clears them.
@test "reds: a merged fix whose red an owned: route or a live quarantine holds reads owned and is not unfixed" {
  log_triage_setup
  : > "$AGENTCTL_STATE_DIR/runs.jsonl"
  printf '^check.watch.: kept tripped\towned:mk-1\t-\tthe row owns it\t-\n' > "$TRIAGE_ROUTES"
  watch kept TRIP -90000 normal; watch waits TRIP -90000 normal; watch stuck TRIP -90000 normal
  printf 'TRIP exit 1\nRED soak has no runner\n' > "$TRIAGE_WATCH_STATE/waits.out"
  # taken after the fix merged (T0 - 3600), as the human's Unity pause was
  printf '%s ask:a1 %s Unity is off\n' $(( $(date +%s) + 3600 )) $((T0 - 60)) > "$TRIAGE_WATCH_STATE/waits.quarantine"
  printf 'TRIP exit 1\nRED soak has no runner\n' > "$TRIAGE_WATCH_STATE/waits.quarantine.covers"
  red_item a done 'check(watch): kept tripped since 2026-11-01, expected: kept' -7200 -3600 r#1 sha1
  red_item b done 'check(watch): waits tripped since 2026-11-01, expected: waits' -7200 -3600 r#2 sha2
  red_item c done 'check(watch): stuck tripped since 2026-11-01, expected: stuck' -7200 -3600 r#3 sha3
  for w in kept waits stuck; do parses "check(watch): $w tripped since 2026-11-01, expected: $w" check watch "$w tripped since 2026-11-01, expected: $w"; done
  run "$SUBJECT" reds --json
  assert_success
  run jq -rs 'map("\(.slug) \(.outcome)") | .[]' <<<"$output"
  assert_output "$(printf '%s\n' 'a owned' 'b owned' 'c still red')"
  run "$SUBJECT" chain --json
  assert_equal "$(jq -r '.reds_unfixed["7d"]' <<<"$output")" 1
  # a fix that merged after the quarantine was taken and did not hold is no owner's: it counts
  printf '%s ask:a1 %s Unity is off\n' $(( $(date +%s) + 3600 )) $((T0 - 7000)) > "$TRIAGE_WATCH_STATE/waits.quarantine"
  run "$SUBJECT" chain --json
  assert_equal "$(jq -r '.reds_unfixed["7d"]' <<<"$output")" 2
  printf '%s ask:a1 %s Unity is off\n' $(( $(date +%s) + 3600 )) $((T0 - 60)) > "$TRIAGE_WATCH_STATE/waits.quarantine"
  # NEGATIVE CONTROL: a red line the quarantine was not taken on, and no owned: line, count again
  printf 'TRIP exit 1\nRED soak has no runner\nRED tests failed\n' > "$TRIAGE_WATCH_STATE/waits.out"
  : > "$TRIAGE_ROUTES"
  run "$SUBJECT" chain --json
  assert_equal "$(jq -r '.reds_unfixed["7d"]' <<<"$output")" 3
}

#!/usr/bin/env bats
# queue-baseline: the CPU, call-count and latency numbers the agent-queue Rust port is measured
# against (plan plesa-wlak-me-through-expressive-hamster P2). Fixtures stand in for the journal,
# the transcripts and the agent-queue binary; QB_NOW pins the window.

setup() {
  load '../vendor/bats-support/load'
  load '../vendor/bats-assert/load'
  load '../helpers/sandbox'
  sandbox_init basic
  QB="$REPO_ROOT/.local/bin/queue-baseline"
  export QB_NOW="2026-12-07T12:00:00"
  cat > "$SANDBOX/journal.txt" <<'J'
fleet-state.service: Consumed 1min 6.5s CPU time over 1min 17s wall clock time, 641.2M memory peak.
fleet-state.service: Consumed 3.5s CPU time over 4s wall clock time, 100M memory peak.
agent-web.service: Consumed 1h 2min 500ms CPU time over 2h wall clock time, 2G memory peak.
agent-x-1.scope: Consumed 10s CPU time over 20s wall clock time, 1M memory peak.
agent-x-2.scope: Consumed 5s CPU time over 20s wall clock time, 1M memory peak.
not a consumed line
J
  mkdir -p "$SANDBOX/proj/p1"
  cat > "$SANDBOX/proj/p1/s.jsonl" <<'J'
{"timestamp":"2026-12-07T10:00:00","message":{"content":[{"type":"tool_use","name":"Bash","input":{"command":"agent-queue show foo && AQ_X=1 agent-queue move foo done"}}]}}
{"timestamp":"2026-12-07T10:05:00","message":{"content":[{"type":"tool_use","name":"Bash","input":{"command":"echo 'agent-queue lib is bash'"}}]}}
{"timestamp":"2026-12-05T10:00:00","message":{"content":[{"type":"tool_use","name":"Bash","input":{"command":"agent-queue list"}}]}}
{"timestamp":"2026-12-07T11:00:00","message":{"content":[{"type":"tool_use","name":"Read","input":{"command":"agent-queue set x"}}]}}
J
  printf '#!/usr/bin/env bash\nexit 0\n' > "$SANDBOX/bin/fake-aq"
  chmod +x "$SANDBOX/bin/fake-aq"
}

@test "cpu sums Consumed lines per unit, folds scopes, ranks by CPU" {
  QB_JOURNAL="$SANDBOX/journal.txt" run "$QB" cpu --json
  assert_success
  jq -e '.stopped["fleet-state.service"].cpu_s == 70' <<<"$output"
  [ "$(jq -r '.stopped["fleet-state.service"].runs' <<<"$output")" = 2 ]
  jq -e '.stopped["agent-web.service"].cpu_s == 3720.5' <<<"$output"
  jq -e '.stopped["(session scopes)"].cpu_s == 15' <<<"$output"
  jq -e '.stopped["agent-web.service"].mem_peak_b == 2147483648' <<<"$output"
}

@test "cpu negative control: a unit absent from the journal is absent from the table" {
  QB_JOURNAL="$SANDBOX/journal.txt" run "$QB" cpu --json
  assert_success
  [ "$(jq -r '.stopped | has("sentinel.service")' <<<"$output")" = false ]
}

@test "calls counts command-position calls inside the window only" {
  QB_PROJECTS="$SANDBOX/proj" run "$QB" calls --hours 24 --json
  assert_success
  [ "$(jq -r '.calls' <<<"$output")" = 2 ]
  [ "$(jq -r '.verbs.show' <<<"$output")" = 1 ]
  [ "$(jq -r '.verbs.move' <<<"$output")" = 1 ]
}

@test "calls negative control: prose, a non-Bash tool and an old call are not counted" {
  QB_PROJECTS="$SANDBOX/proj" run "$QB" calls --hours 24 --json
  assert_success
  [ "$(jq -r '.verbs | has("lib") or has("list") or has("set")' <<<"$output")" = false ]
}

@test "latency times each hot read verb" {
  QB_AQ="$SANDBOX/bin/fake-aq" run "$QB" latency --runs 3 --json
  assert_success
  [ "$(jq -r 'keys | length' <<<"$output")" = 4 ]
  [ "$(jq -r '."list --json".runs' <<<"$output")" = 3 ]
}

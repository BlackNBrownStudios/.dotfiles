#!/usr/bin/env bats
# queue-baseline: the CPU, call-count and latency numbers the agent-queue Rust port is measured
# against (epic ar-8003, P2). Fixtures stand in for the journal,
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
{"timestamp":"2026-12-07T10:00:00","sessionId":"s1","message":{"content":[{"type":"tool_use","id":"t1","name":"Bash","input":{"command":"agent-queue show foo && AQ_X=1 agent-queue move foo done"}}]}}
{"timestamp":"2026-12-07T10:00:00","sessionId":"s2","message":{"content":[{"type":"tool_use","id":"t1","name":"Bash","input":{"command":"agent-queue show foo && AQ_X=1 agent-queue move foo done"}}]}}
{"timestamp":"2026-12-07T10:10:00","sessionId":"s1","message":{"content":[{"type":"tool_use","id":"t2","name":"Bash","input":{"command":"if timeout 5 agent-queue claim a; then ~/.local/bin/agent-queue next; fi"}}]}}
{"timestamp":"2026-12-07T10:20:00","sessionId":"s1","message":{"content":[{"type":"tool_use","id":"t3","name":"Bash","input":{"command":"cat <<'X'\nagent-queue add inside a heredoc\nX\nagent-queue requeue z"}}]}}
{"timestamp":null,"message":{"content":[]}}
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

@test "calls counts command-position calls inside the window, once per tool_use id" {
  QB_PROJECTS="$SANDBOX/proj" run "$QB" calls --hours 24 --json
  assert_success
  jq -e '.calls == 5 and .sessions == 1 and .verbs.show == 1 and .verbs.move == 1' <<<"$output"
  jq -e '.verbs.claim == 1 and .verbs.next == 1 and .verbs.requeue == 1' <<<"$output"
}

@test "calls negative control: prose, a non-Bash tool and an old call are not counted" {
  QB_PROJECTS="$SANDBOX/proj" run "$QB" calls --hours 24 --json
  assert_success
  [ "$(jq -r '.verbs | has("lib") or has("list") or has("set") or has("add")' <<<"$output")" = false ]
}

@test "latency times each hot read verb" {
  QB_AQ="$SANDBOX/bin/fake-aq" run "$QB" latency --runs 3 --json
  assert_success
  [ "$(jq -r 'keys | length' <<<"$output")" = 4 ]
  [ "$(jq -r '."list --json".runs' <<<"$output")" = 3 ]
}

@test "latency leaves a failing verb out and says so" {
  printf '#!/usr/bin/env bash\n[ "$1" = mine ] && exit 2\nexit 0\n' > "$SANDBOX/bin/half-aq"
  chmod +x "$SANDBOX/bin/half-aq"
  QB_AQ="$SANDBOX/bin/half-aq" run "$QB" latency --runs 2 --json
  assert_success
  jq -e '.mine.runs == 0 and .mine.failed == 2 and (.mine | has("p50_ms") | not) and .["list --json"].runs == 2' <<<"$output"
}

@test "latency exits non-zero when the binary is missing" {
  QB_AQ="$SANDBOX/bin/nope" run "$QB" latency --runs 1
  assert_failure
  assert_output --partial 'cannot run'
}

@test "cpu refuses an empty window instead of printing a zero baseline" {
  : > "$SANDBOX/empty.txt"
  QB_JOURNAL="$SANDBOX/empty.txt" run "$QB" cpu
  assert_failure
  assert_output --partial 'no Consumed lines'
}

@test "cpu reads weeks and months in a systemd timespan" {
  echo 'long.service: Consumed 1w 1d CPU time over 2month wall clock time, 1M memory peak.' > "$SANDBOX/long.txt"
  QB_JOURNAL="$SANDBOX/long.txt" run "$QB" cpu --json
  assert_success
  jq -e '.stopped["long.service"] | .cpu_s == 691200 and .wall_s == 5259600' <<<"$output"
}

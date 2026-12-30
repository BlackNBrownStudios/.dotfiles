#!/usr/bin/env bats
# agent-usage tokens check --cost: a reply and a small landed task against clean days, on hand-written snapshots.
# The clean week is the negative control of every trip here.

setup() {
  load '../vendor/bats-support/load'
  load '../vendor/bats-assert/load'
  load '../helpers/sandbox'
  sandbox_init basic
  export SENTINEL_SINCE=0 TZ=UTC TOKENS_TODAY=2026-01-02 TOKENS_DIR="$HOME/.agent/token-usage"
  AU="$REPO_ROOT/.local/bin/agent-usage"
  mkdir -p "$TOKENS_DIR"
}

# cost_day <date> <model> <cents a reply> <percent rewritten> <small task usd> [replies] [tasks]: opus main at 1000
# replies a day, its rewritten share in prefix_change and the rest in tail.
cost_day() {
  jq -n --arg d "$1" --arg m "$2" --argjson c "$3" --argjson p "$4" --argjson t "$5" --argjson n "${6:-1000}" --argjson k "${7:-20}" \
    '($c * $n / 100) as $usd | {date: $d, line: "tokens \($d)",
      fleet_cost: {rates: {($m): {input: 5, output: 25, cache_write: 10, cache_read: 0.5}}, total: {usd: $usd, sessions: 40}},
      lanes: [{model: $m, version: "2.1.340", thread: "main", replies: $n, input: 0, output: 0, cache_read: 0, usd: $usd,
        cache_write_by_cause: {prefix_change: {usd: ($usd * $p / 100)}, tail: {usd: ($usd * (100 - $p) / 100)}}}],
      landed_tasks: [{model: $m, size: "s", tasks: $k, median_usd: $t}, {model: $m, size: "m", tasks: 40, median_usd: ($t * $t)}],
      work: [{project: "agent-runtime", work: "fix", usd: ($usd / 2)}, {project: "lab", work: "feat", usd: 1}]}' > "$TOKENS_DIR/$1.json"
}
clean_week() { local d; for d in 25 26 27 28 29 30 31; do cost_day "2025-12-$d" claude-opus-5-5 5 0 2.5; done; }

@test "check --cost: a reply and a task inside the band are quiet, and a dearer medium task is not judged (negative control)" {
  clean_week; cost_day 2026-01-01 claude-opus-5-5 6 5 3.4
  run "$AU" tokens check --cost
  assert_success
  assert_output '2026-01-01: opus main reply 6.0 cents against 5.0 cents on clean days (+20%); opus size s landed task $3.40 against $2.50 on clean days (+36%)'
}

@test "check --cost: a new model is compared with the one it replaced on its first day" {
  clean_week; cost_day 2026-01-01 claude-opus-5-6 10 0 5
  run "$AU" tokens check --cost
  assert_failure 1
  assert_output --partial 'opus main reply 10.0 cents against 5.0 cents on clean days (+100%), the largest part new text added to the context, up 5.0 cents, on claude-opus-5-6 2.1.340, which replaced claude-opus-5-5 2.1.340'
  assert_output --partial 'opus size s landed task $5.00 against $2.50 on clean days (+100%), 20 landed'
  assert_output --partial 'the day: $100 over 40 sessions, the largest rise agent-runtime fix, up $25'
}

@test "check --cost: cache rewritten with no pause trips on its own, before a reply is dearer" {
  clean_week; cost_day 2026-01-01 claude-opus-5-5 5 14 2.5
  run "$AU" tokens check --cost
  assert_failure 1
  assert_output --partial 'opus main: 14% of its cost is cache rewritten with no pause to explain it (limit 10%), most on claude-opus-5-5 2.1.340'
  refute_output --partial 'against'
}

@test "check --cost: a dear week does not become the baseline" {
  local d
  for d in 18 19 20 21; do cost_day "2025-12-$d" claude-opus-5-5 5 0 2.5; done
  for d in 22 23 24 25 26 27 28 29 30 31; do cost_day "2025-12-$d" claude-opus-5-5 9 30 5; done
  cost_day 2026-01-01 claude-opus-5-5 9 0 2.5
  run "$AU" tokens check --cost
  assert_failure 1
  assert_output --partial 'opus main reply 9.0 cents against 5.0 cents on clean days (+80%)'
}

@test "check --cost: with no clean day left it says so, and TOKENS_BASELINE_FROM accepts the new cost" {
  local d
  for d in 26 27 28 29 30 31; do cost_day "2025-12-$d" claude-opus-5-5 9 30 5; done
  cost_day 2026-01-01 claude-opus-5-5 9 0 5
  run "$AU" tokens check --cost
  assert_failure 1
  assert_output --partial 'opus main reply: no clean baseline to compare with, 6 tripped'
  TOKENS_BASELINE_FROM=2026-01-01 run "$AU" tokens check --cost
  assert_success
  assert_output --partial 'opus main reply 9.0 cents (baseline 0 days)'
}

@test "check --cost: a day one lane trips stays a clean day for the family's other lanes (ar-11819)" {
  local d
  for d in 23 24 25; do cost_day "2025-12-$d" claude-opus-5-5 5 0 2.5 200; done
  for d in 26 27 28 29 30 31; do cost_day "2025-12-$d" claude-opus-5-5 5 0 5; done
  cost_day 2026-01-01 claude-opus-5-5 5 0 2.5
  run "$AU" tokens check --cost
  assert_success
  assert_output --partial 'opus main reply 5.0 cents against 5.0 cents on clean days (+0%)'
}

@test "check --cost: one dear task of a model the family rarely ran does not move its median (ar-11819)" {
  clean_week; cost_day 2026-01-01 claude-opus-5-5 5 0 2.5
  jq '.landed_tasks += [{model: "claude-opus-5-6", size: "s", tasks: 1, median_usd: 30}]' "$TOKENS_DIR/2026-01-01.json" > "$HOME/t" && mv "$HOME/t" "$TOKENS_DIR/2026-01-01.json"
  run "$AU" tokens check --cost
  assert_success
  assert_output --partial 'opus size s landed task $2.50 against $2.50 on clean days (+0%)'
}

@test "check --cost: too few replies or tasks are not compared, and the tasks say so" {
  clean_week; cost_day 2026-01-01 claude-opus-5-5 50 90 50 299 14
  run "$AU" tokens check --cost
  assert_success
  assert_output '2026-01-01: opus size s landed task: 14 landed, not compared under 15'
}

@test "check --cost: a rise nobody fixed still trips after five weeks" {
  local i
  for i in 1 2 3; do cost_day "2025-11-0$i" claude-opus-5-5 5 0 2.5; done
  for i in $(seq 0 34); do cost_day "$(date -d "2025-11-27 +$i day" +%F)" claude-opus-5-5 9 0 2.5; done
  cost_day 2026-01-01 claude-opus-5-5 9 0 2.5
  run "$AU" tokens check --cost
  assert_failure 1
  assert_output --partial 'opus main reply 9.0 cents against 5.0 cents on clean days (+80%)'
}

# unprice: the newest day's lanes lose their price, as when Prometheus or the rate fit fails.
unprice() { jq '.lanes[].usd = null' "$TOKENS_DIR/2026-01-01.json" > "$HOME/u" && mv "$HOME/u" "$TOKENS_DIR/2026-01-01.json"; }

@test "check --cost: replies with no price cannot be assessed, and a few of them are ignored" {
  clean_week; cost_day 2026-01-01 claude-opus-5-6 10 0 2.5; unprice
  run "$AU" tokens check --cost
  assert_failure 2
  assert_output --partial 'no price for claude-opus-5-6 (1000 replies), so not compared'
  cost_day 2026-01-01 claude-opus-5-6 10 0 2.5 200; unprice
  run "$AU" tokens check --cost
  assert_success
}

@test "check --cost: a snapshot that lost the breakdown cannot be assessed" {
  clean_week; echo '{"date":"2026-01-01","line":"tokens","lanes":null}' > "$TOKENS_DIR/2026-01-01.json"
  run "$AU" tokens check --cost
  assert_failure 2
}

@test "check --cost: a day with no session billed is idle, and one with sessions but no breakdown is not" {
  clean_week; echo '{"date":"2026-01-01","line":"tokens","lanes":[],"fleet_cost":{"total":{"sessions":0}}}' > "$TOKENS_DIR/2026-01-01.json"
  run "$AU" tokens check --cost
  assert_success
  assert_output '2026-01-01: no session that day, nothing to compare'
  echo '{"date":"2026-01-01","line":"tokens","lanes":[],"fleet_cost":{"total":{"sessions":4}}}' > "$TOKENS_DIR/2026-01-01.json"
  run "$AU" tokens check --cost
  assert_failure 2
  assert_output '2026-01-01: no cost by model in this snapshot'
  echo '{"date":"2026-01-01","line":"tokens","lanes":[],"errors":["burn: peer h unread"],"fleet_cost":{"total":{"sessions":0}}}' > "$TOKENS_DIR/2026-01-01.json"
  run "$AU" tokens check --cost
  assert_failure 2
}

@test "check --cost: a snapshot from before the breakdown is quiet" {
  echo '{"date":"2026-01-01","line":"tokens"}' > "$TOKENS_DIR/2026-01-01.json"
  run "$AU" tokens check --cost
  assert_success
  assert_output '2026-01-01: no cost by model in this snapshot'
}

@test "check --cost: a day that began before the fix waits, and the first whole day after it is judged" {
  clean_week; cost_day 2026-01-01 claude-opus-5-6 10 0 5
  SENTINEL_SINCE=1767268800 run "$AU" tokens check --cost
  assert_success
  assert_output --partial 'no whole day since the fix at 2026-01-01 12:00 yet; before it, 2026-01-01: opus main reply 10.0 cents'
  SENTINEL_SINCE=1767182400 run "$AU" tokens check --cost
  assert_failure 1
  cost_day 2026-01-01 claude-opus-5-6 5 0 2.5; unprice
  SENTINEL_SINCE=1767268800 run "$AU" tokens check --cost
  assert_failure 2
}

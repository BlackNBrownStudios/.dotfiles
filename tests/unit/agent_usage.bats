#!/usr/bin/env bats
# agent-usage: the transcript rollup and the registry-backed TSV the cockpit reads.
#
# Two invariants carry this file:
#
#   1. DEDUPE BY requestId, or message.id when a record has no requestId (a gateway
#      session, which wrote zero tokens before). A streamed response writes one transcript record per
#      chunk and every chunk repeats the SAME cumulative usage object. Summing rows
#      instead of requests roughly doubles every number. Measured against a real
#      session: 542 assistant records, 272 distinct requestIds.
#   2. NO FABRICATED COST. A session that predates telemetry reports cost `null`.
#      A price table was tried and was 2.4x off ($164.66 against a true $68.49), so
#      a wrong dollar figure must never reach a release changelog.
#
# CC_PROM_URL points at a closed port throughout: these tests assert the local/offline
# path and must give the same answer off-LAN as next to the cluster.

setup() {
  load '../vendor/bats-support/load'
  load '../vendor/bats-assert/load'
  load '../helpers/sandbox'
  sandbox_init basic
  export BURN_PEERS=true

  AU="$REPO_ROOT/.local/bin/agent-usage"
  export AU CC_PROM_URL='http://127.0.0.1:1' PROM_TIMEOUT=1

  TX="$HOME/.claude/projects/-x/dedupe.jsonl"
  mkdir -p "$(dirname "$TX")"
  {
    # one request, three chunk records, each repeating the same usage
    for _ in 1 2 3; do
      echo '{"type":"assistant","timestamp":"2026-01-01T00:00:00.000Z","requestId":"reqA","message":{"model":"m1","usage":{"input_tokens":100,"output_tokens":200,"cache_creation_input_tokens":300,"cache_read_input_tokens":400}}}'
    done
    echo '{"type":"assistant","timestamp":"2026-01-01T01:00:00.000Z","requestId":"reqB","message":{"model":"m1","usage":{"input_tokens":1,"output_tokens":2,"cache_creation_input_tokens":3,"cache_read_input_tokens":4}}}'
    echo '{"type":"user","message":{"content":"not an assistant turn"}}'
  } > "$TX"

  REG="$HOME/.agent/sessions/demo"
  mkdir -p "$REG"
  cat > "$REG/sessions.jsonl" <<'EOF'
{"session_id":"s1","project":"demo","edits":5,"title":"has models","updated":2000,"cost_usd":1.5,"tokens":{"total":100},"models":["m1"],"duration_s":60}
{"session_id":"s2","project":"demo","edits":6,"title":"no models","updated":3000,"cost_usd":null,"tokens":{"total":200},"models":[],"duration_s":0}
{"session_id":"s3","project":"demo","edits":7,"title":"previous version","updated":10,"cost_usd":2.5,"tokens":{"total":300},"models":["m2"],"duration_s":10}
EOF
}

usage_field() { "$AU" session dedupe --json | jq -r "$1"; }

# ── dedupe ───────────────────────────────────────────────────────────────────

@test "session totals count each requestId once, not each record" {
  assert_equal "$(usage_field .tokens.input)" '101'
  assert_equal "$(usage_field .tokens.output)" '202'
  assert_equal "$(usage_field .tokens.cacheCreation)" '303'
  assert_equal "$(usage_field .tokens.cacheRead)" '404'
}

@test "summing records instead of requests would give 301 - assert it does not" {
  # Without the dedupe reqA counts 3x. Naming the wrong answer keeps the test
  # honest: the assertions above would also pass on a subtly different bug.
  refute [ "$(usage_field .tokens.input)" = '301' ]
  assert_equal "$(usage_field .requests)" '2'
}

@test "a gateway transcript with no requestId is counted once per message.id" {
  # claude-lazer and opencode sessions write no requestId; before this they read as zero tokens.
  GW="$HOME/.claude/projects/-x/gateway.jsonl"
  {
    for _ in 1 2; do
      echo '{"type":"assistant","timestamp":"2026-01-01T00:00:00.000Z","message":{"id":"msgA","model":"g1","usage":{"input_tokens":10,"output_tokens":20,"cache_creation_input_tokens":30,"cache_read_input_tokens":40}}}'
    done
    echo '{"type":"assistant","timestamp":"2026-01-01T00:01:00.000Z","message":{"id":"msgB","model":"g1","usage":{"input_tokens":1,"output_tokens":2,"cache_creation_input_tokens":3,"cache_read_input_tokens":4}}}'
    echo '{"type":"assistant","timestamp":"2026-01-01T00:02:00.000Z","message":{"model":"g1","usage":{"input_tokens":999}}}'
    # an empty requestId falls back to message.id, not one shared "" key
    echo '{"type":"assistant","timestamp":"2026-01-01T00:03:00.000Z","requestId":"","message":{"id":"msgC","model":"g1","usage":{"input_tokens":100,"output_tokens":200,"cache_creation_input_tokens":0,"cache_read_input_tokens":0}}}'
    # an interrupt stub is not a response
    echo '{"type":"assistant","timestamp":"2026-01-01T00:04:00.000Z","message":{"id":"stub","model":"<synthetic>","usage":{"input_tokens":0,"output_tokens":0}}}'
    # chunks of one response that split the usage: the fold keeps the largest of each field
    echo '{"type":"assistant","timestamp":"2026-01-01T00:05:00.000Z","message":{"id":"msgD","model":"g1","usage":{"input_tokens":5,"output_tokens":0}}}'
    echo '{"type":"assistant","timestamp":"2026-01-01T00:05:01.000Z","message":{"id":"msgD","model":"g1","usage":{"input_tokens":0,"output_tokens":7}}}'
  } > "$GW"
  run "$AU" session gateway --json
  assert_success
  assert_equal "$(jq -r .requests <<<"$output")" '4'
  refute_output --partial 'synthetic'
  assert_equal "$(jq -r .tokens.input <<<"$output")" '116'
  assert_equal "$(jq -r .tokens.output <<<"$output")" '229'
}

@test "non-assistant records are ignored" {
  assert_equal "$(usage_field .requests)" '2'
}

@test "wall duration comes from the first and last timestamp" {
  assert_equal "$(usage_field .duration_s)" '3600'
}

# ── no telemetry: absent, never invented ─────────────────────────────────────

@test "a session without telemetry reports null cost, not an estimate" {
  assert_equal "$(usage_field .cost_usd)" 'null'
}

@test "a transcript-sourced rollup is flagged partial (main thread only)" {
  assert_equal "$(usage_field .usage_source)" 'transcript'
  assert_equal "$(usage_field .usage_partial)" 'true'
}

@test "the human-readable form says cost is untracked rather than \$0.00" {
  run "$AU" session dedupe
  assert_success
  refute_output --partial '$0.00'
  assert_output --partial 'no telemetry'
}

@test "with telemetry, cost is split by model, rounded to 1/100 cent" {
  # A curl stub stands in for Prometheus: it answers by which sum the query asks for.
  cat > "$SANDBOX/bin/curl" <<'STUB'
#!/usr/bin/env bash
q="$*"
case "$q" in
  *"by (type)"*) echo '{"status":"success","data":{"result":[{"metric":{"type":"input"},"value":[0,"10"]},{"metric":{"type":"output"},"value":[0,"5"]}]}}' ;;
  *"by (model)"*"claude_code_cost"*) echo '{"status":"success","data":{"result":[{"metric":{"model":"m1"},"value":[0,"1.23456"]},{"metric":{"model":"m2"},"value":[0,"0.5"]}]}}' ;;
  *"by (model)"*) echo '{"status":"success","data":{"result":[{"metric":{"model":"m1"},"value":[0,"10"]},{"metric":{"model":"m2"},"value":[0,"5"]}]}}' ;;
  *) echo '{"status":"success","data":{"result":[]}}' ;;
esac
STUB
  chmod +x "$SANDBOX/bin/curl"
  assert_equal "$(usage_field .usage_source)" 'otel'
  assert_equal "$(usage_field '.cost_by_model | tojson')" '{"m1":1.2346,"m2":0.5}'
  assert_equal "$(usage_field .cost_usd)" '1.73456'
}

@test "a session reads each counter's peak over the week, not its instant value" {
  # An ended session's series are stale, so an instant sum reads 0; increase() drops the first sample.
  printf '#!/usr/bin/env bash\necho "$*" >> "$SANDBOX/q"; echo %q\n' '{"status":"success","data":{"result":[{"metric":{"type":"input","model":"m1"},"value":[0,"1"]}]}}' > "$SANDBOX/bin/curl"
  chmod +x "$SANDBOX/bin/curl"
  SANDBOX="$SANDBOX" usage_field .usage_source >/dev/null
  run grep -c 'max_over_time(claude_code_[a-zA-Z_]*{session_id="dedupe"}\[7d\])' "$SANDBOX/q"
  assert_output 3
  run grep -c 'increase(' "$SANDBOX/q"
  assert_output 0
}

@test "without telemetry there is no per-model cost" {
  assert_equal "$(usage_field .cost_by_model)" 'null'
}

# ── rows: the TSV the cockpit consumes ───────────────────────────────────────

@test "every row carries 9 fields" {
  run bash -c '"$AU" rows demo --since 0 | awk -F"\t" "{print NF}" | sort -u'
  assert_output '9'
}

@test "an empty middle field is sentinelled so read cannot shift the columns" {
  # This MUST be asserted through bash `read`, the way the cockpit consumes these
  # rows. TAB is IFS whitespace, so `read` collapses runs of it and one empty
  # middle field pushes every later value one variable to the left. `awk -F'\t'`
  # does NOT collapse, so asserting with awk passes happily against the bug and
  # proves nothing - which is exactly what an earlier version of this test did.
  #
  # s2 has an empty models list precisely to exercise it.
  local id _u ed cost nocost tok models dur label found=''
  while IFS=$'\t' read -r id _u ed cost nocost tok models dur label; do
    [ "$id" = 's2' ] && found="$label"
  done < <("$AU" rows demo --since 0)
  assert_equal "$found" 'no models'
}

@test "rows into a reader that leaves early exits 0 with nothing on stderr" {
  # More than a pipe holds (64 KiB), so the write meets the closed pipe.
  local i; for i in $(seq 1500); do printf '{"session_id":"p%s","updated":%s,"title":"%060d"}\n' "$i" "$i" 0; done > "$REG/sessions.jsonl"
  run bash -c '{ "$AU" rows demo; echo "rc $?" >&2; } 2>"$0" | head -1 >/dev/null; cat "$0"' "$SANDBOX/err"
  assert_output 'rc 0'
}

@test "backfill: a row with no figures is filled from its transcript, one nobody recorded is left as it is" {
  printf '%s\n' '{"session_id":"dedupe","n":1}' '{"session_id":"gone","n":2}' > "$REG/sessions.jsonl"
  run "$AU" backfill demo
  assert_success
  assert_output 'agent-usage: backfilled 1 session(s)'
  assert_equal "$(jq -c '[.session_id, .n, .cost_usd, .usage_partial, .tokens.total, .models]' "$REG/sessions.jsonl")" \
    "$(printf '%s\n' '["dedupe",1,null,true,1010,["m1"]]' '["gone",2,null,null,null,null]')"
}

@test "a null cost is flagged so a caller can render it as unknown" {
  assert_equal "$("$AU" rows demo --since 0 | awk -F'\t' '$1=="s2"{print $5}')" '1'
  assert_equal "$("$AU" rows demo --since 0 | awk -F'\t' '$1=="s1"{print $5}')" '0'
}

@test "--since excludes sessions from before the version boundary" {
  assert_equal "$("$AU" rows demo --since 0 | wc -l)" '3'
  assert_equal "$("$AU" rows demo --since 1000 | wc -l)" '2'
}

# ── changelog ────────────────────────────────────────────────────────────────

@test "changelog rolls up only the sessions inside the window" {
  run "$AU" changelog demo --since 1000
  assert_success
  assert_output --partial '## Agent work'
  assert_output --partial '2 sessions - 11 edits'
  refute_output --partial 'previous version'
}

@test "changelog renders a known cost and words for an unknown one" {
  run "$AU" changelog demo --since 1000
  assert_output --partial '$1.50'
  assert_output --partial 'cost not tracked'
  refute_output --partial '$0.00'
}

@test "an untracked session is excluded from the headline total" {
  # s1 is 1.50 and s2 is unknown; the total must be 1.50, not 1.50 + 0.
  run "$AU" changelog demo --since 1000
  assert_output --partial '$1.50'
  assert_output --partial '1 session ran before telemetry'
}

@test "--until closes the far side of the window" {
  run "$AU" changelog demo --since 1000 --until 1500
  assert_output ''
}

# -- wakes: API calls per wake-up --
#
# The fixture holds two background wakes (pass with 2 calls, fail with 3), one peer wake (1 call)
# and one human wake (2 calls), plus a tool_result, two <system-reminder> entries and a skill
# injection that must NOT start a wake. The pass wake's first call is streamed as two records
# with one message id, and every call reads 1M tokens from the cache.

wakes_fixture() {
  mkdir -p "$HOME/.claude/projects"
  cp -r "$REPO_ROOT/tests/fixtures/wakes/-home-demo-proj" "$HOME/.claude/projects/"
}

wakes_row() { "$AU" wakes --since 3650d --project demo-proj --json | jq -r --arg t "$1" --arg v "${2:-}" \
  ".rows[] | select(.trigger == \$t and (.verdict // \"\") == \$v) | $3"; }

@test "wakes: one row per trigger and verdict, with wakes, calls, median and p90" {
  wakes_fixture
  assert_equal "$(wakes_row background-task pass '[.wakes, .calls, .median, .p90] | @tsv')" "$(printf '1\t2\t2\t2')"
  assert_equal "$(wakes_row background-task fail '[.wakes, .calls, .median, .p90] | @tsv')" "$(printf '1\t3\t3\t3')"
  assert_equal "$(wakes_row peer-message '' '[.wakes, .calls] | @tsv')" "$(printf '1\t1')"
  assert_equal "$(wakes_row human '' '[.wakes, .calls] | @tsv')" "$(printf '1\t2')"
}

@test "wakes: tool results, system reminders and skill injections start no wake; streamed chunks are one call" {
  wakes_fixture
  run bash -c '"$AU" wakes --since 3650d --project demo-proj --json | jq -c "[.all.wakes, .all.calls, (.rows | length)]"'
  assert_output '[4,8,4]'
}

@test "wakes: cache_read is summed once per message id, in millions" {
  wakes_fixture
  assert_equal "$(wakes_row background-task pass '.cache_read_m')" '2'
  assert_equal "$("$AU" wakes --since 3650d --project demo-proj --json | jq .all.cache_read_m)" '8'
}

@test "wakes: the table prints a row per trigger and an all row" {
  wakes_fixture
  run "$AU" wakes --since 3650d --project demo-proj
  assert_success
  assert_output --partial 'background-task  pass'
  assert_output --regexp 'all +- +4 +8 +2 +3'
}

@test "wakes: only wakes stamped inside the window count, and old transcripts are not read" {
  mkdir -p "$HOME/.claude/projects/-new" "$HOME/.claude/projects/-old"
  local now; now="$(date -u +%Y-%m-%dT%H:%M:%S.000Z)"
  {
    echo '{"type":"assistant","timestamp":"2020-01-01T00:00:00.000Z","message":{"id":"stale","usage":{}}}'
    echo '{"type":"user","timestamp":"2020-01-01T00:00:01.000Z","message":{"content":"old question"}}'
    echo '{"type":"assistant","timestamp":"2020-01-01T00:00:02.000Z","message":{"id":"older","usage":{}}}'
    echo "{\"type\":\"user\",\"timestamp\":\"$now\",\"message\":{\"content\":\"new question\"}}"
    echo "{\"type\":\"assistant\",\"timestamp\":\"$now\",\"message\":{\"id\":\"fresh\",\"usage\":{}}}"
  } > "$HOME/.claude/projects/-new/a.jsonl"
  cp "$HOME/.claude/projects/-new/a.jsonl" "$HOME/.claude/projects/-old/b.jsonl"
  touch -d '3 days ago' "$HOME/.claude/projects/-old/b.jsonl"
  run bash -c '"$AU" wakes --since 24h --project -new --json | jq -c "[.files, .all.wakes, .all.calls]"'
  assert_output '[1,1,1]'
  assert_equal "$("$AU" wakes --since 24h --project -old --json | jq .files)" '0'
}

@test "wakes: no transcripts is an empty table, not an error" {
  run "$AU" wakes --since 1h --project nothing-matches --json
  assert_success
  assert_equal "$(jq -c '[.all.wakes, .all.calls, .rows]' <<<"$output")" '[0,0,[]]'
}

@test "wakes: a bad --since is refused" {
  run "$AU" wakes --since soon
  assert_failure 2
}

# -- burn: where a window's tokens went (usage-cleanup) --
#
# The fixture (tests/fixtures/burn/home) is one worktree session of four calls (m1 is streamed as
# two records, its wait-style Bash call on the second; m3 follows a 2h gap and a peer message;
# m4 follows a compaction; m1's and m2's requests are recorded as one api-request-shape, two blobs and
# an api-request each, m2's on m1's as its base), one subagent call (its request recorded, with Bash
# only), one headless call (no recorded request), a registry with a superseded
# row, outcomes naming PR o/r#1 twice, a dream log with one real and one dry run, and two queue
# items that used s1's worktree (demo-task while s1 ran, old-task a day before). VictoriaMetrics is
# tests/fixtures/burn/prom-stub.sh: s1 billed $4 and h1 $1, so the fleet cost is $5, none estimated.

burn_home() {
  rm -rf "$HOME/.claude/projects/-x"; cp -r "$REPO_ROOT/tests/fixtures/burn/home/." "$HOME/"
  export PROM_LIB="$REPO_ROOT/tests/fixtures/burn/prom-stub.sh"
}

burn() {
  burn_home
  TZ=UTC "$AU" burn --days 2 --before 2026-01-02T00:00:00+00:00 --json | jq -c "$1"
}

@test "burn: a streamed message is one call, and its wait is counted with its context once" {
  assert_equal "$(burn '.by_kind.worktree | [.turns, .output, .cache_write]')" '[4,130,122000]'
  assert_equal "$(burn '.waits | [.calls, .context]')" '[1,50010]'
}

@test "burn: summing records instead of messages would give 230 output - assert it does not" {
  refute [ "$(burn '.by_kind.worktree.output')" = '230' ]
}

@test "burn: kinds split worktree, subagent and headless threads" {
  assert_equal "$(burn '.by_kind | keys')" '["headless","subagent","worktree"]'
}

@test "burn: each kind counts its sessions, a transcript once however many turns it has" {
  assert_equal "$(burn '[.by_kind.worktree.sessions, .by_kind.worktree.turns > .by_kind.worktree.sessions]')" '[1,true]'
}

@test "burn: cache writes are attributed to first turn, idle gap, compaction or flow" {
  assert_equal "$(burn '.cache_write_by_cause | map_values(.cache_write)')" \
    '{"first-turn":54000,"idle-over-1h":51000,"after-compaction":20000,"in-flow":4000}'
  assert_equal "$(burn '.idle_wakes_by_trigger')" '{"peer-message":{"wakes":1,"cache_write":51000}}'
  assert_equal "$(burn '.compactions')" '1'
}

@test "burn: the registry keeps a session's last row and splits by account" {
  assert_equal "$(burn '[.registry.sessions, .registry.cost_usd, .by_account["claude-personal"].cost_usd, .by_account.claude.cost_usd] == [2, 5, 4, 1]')" 'true'
}

@test "burn: by account and by project dollars are the fleet cost, the registry's billed sum beside them" {
  burn_home
  reg="$HOME/.agent/sessions/demo/sessions.jsonl"
  sed -i 's/"cost_usd":4.0/"cost_usd":40.0/' "$reg"   # the registry now disagrees with the billed counter
  out=$(TZ=UTC "$AU" burn --days 2 --before 2026-01-02T00:00:00+00:00 --json)
  assert_equal "$(jq -c '.by_account["claude-personal"] | [.cost_usd, .measured, .estimated, .billed_usd, .sessions]' <<<"$out")" '[4.0,4.0,0.0,40.0,1]'
  assert_equal "$(jq -c '.by_project.demo | [.cost_usd, .billed_usd, .sessions, .cache_read]' <<<"$out")" '[5.0,41.0,2,50000]'
  # negative control: with no fleet cost the dollars are null, never the registry's
  { cat "$PROM_LIB"; echo 'vm_q() { return 7; }'; } > "$HOME/prom-down.sh"
  out=$(PROM_LIB="$HOME/prom-down.sh" TZ=UTC "$AU" burn --days 2 --before 2026-01-02T00:00:00+00:00 --json)
  assert_equal "$(jq -c '.by_project.demo | [.cost_usd, .billed_usd, .sessions]' <<<"$out")" '[null,41.0,2]'
}

@test "burn: a PR merged in the window counts once however many sessions name it" {
  assert_equal "$(burn '[.merged_prs, .per_merged_pr.cost_usd]')" '[2,2.5]'
}

@test "burn: a PR agent-land merged is credited to the session that ran it, once under any owner (ar-9101)" {
  burn_home
  q="$HOME/.agent/queue/done"
  # h1's outcome names only o/r#1; its landing of o/r#3 is on the item, and old/r#1 is o/r#1 before a rename.
  printf 'slug: land\nproject: demo\nlanded_by: h1=o/r#3 h1=old/r#1\nfinished: 2026-01-01T12:00:00Z\n---\nland it\n' > "$q/land.md"
  # negative control: an item that landed before the window credits nothing
  printf 'slug: early\nproject: demo\nlanded_by: h1=o/r#9\nfinished: 2025-12-30T12:00:00Z\n---\nearlier\n' > "$q/early.md"
  out=$(TZ=UTC "$AU" burn --days 2 --before 2026-01-02T00:00:00+00:00 --json)
  assert_equal "$(jq -c '[.merged_prs, .by_session.h1.merged_prs, .by_session.s1.merged_prs]' <<<"$out")" \
    '[3,["o/r#1","o/r#3"],["o/r#1","o/r#2"]]'
}

@test "burn: with VictoriaMetrics down every dollar figure is unknown and says why, never the billed-only sum" {
  burn_home
  { cat "$PROM_LIB"; echo 'vm_q() { return 7; }'; } > "$HOME/prom-down.sh"
  export PROM_LIB="$HOME/prom-down.sh"
  run sh -c "TZ=UTC '$AU' burn --days 2 --before 2026-01-02T00:00:00+00:00 --json | jq -c '[.cost, .per_merged_pr.cost_usd, .by_session.s1.cost_usd, .by_origin.run.cost_usd, .by_origin.run.sessions_unpriced, (.cost_error | test(\"VictoriaMetrics\")), .registry.cost_usd + 0]'"
  assert_success
  assert_output '[null,null,null,null,1,true,5]'
}

@test "burn: a window older than Prometheus's history reads VictoriaMetrics, a newer one Prometheus" {
  burn_home
  { cat "$PROM_LIB"; echo 'vm_q() { return 1; }'; } > "$HOME/vm-down.sh"
  { cat "$PROM_LIB"; echo 'prom_q() { return 1; }'; } > "$HOME/prom-down.sh"
  w() { TZ=UTC "$AU" burn --days 2 --before 2026-01-02T00:00:00+00:00 --json | jq -c '[.cost.measured, (.cost_error | if . then split(":")[0] else . end)]'; }
  # the 2026-01-01 window is past the stub's week of Prometheus history: VictoriaMetrics alone prices it
  assert_equal "$(PROM_LIB="$HOME/vm-down.sh" w)" '[null,"VictoriaMetrics did not answer"]'
  # Prometheus holding it (history from 2025), VictoriaMetrics down still prices it
  assert_equal "$(PROM_FROM=1735689600 PROM_LIB="$HOME/vm-down.sh" w)" '[5.0,null]'
  # negative control: Prometheus down says so, never a VictoriaMetrics figure in its place
  assert_equal "$(PROM_LIB="$HOME/prom-down.sh" w)" '[null,"Prometheus did not answer"]'
}

@test "burn: dream runs count real runs only, by night" {
  assert_equal "$(burn '.dream_runs_by_night')" '{"2026-01-01":1}'
}

# h2 is an unregistered headless session with the most turns and the most context but no cost, so
# sorting by cost puts it last and sorting by turns or context puts it first.
burn_sorted() {
  burn_home
  local d="$HOME/.claude/projects/-home-demo-cli" i
  { echo '{"type":"user","timestamp":"2026-01-01T04:00:00.000Z","cwd":"/home/demo","entrypoint":"sdk-cli","message":{"content":"long sweep"}}'
    for i in 1 2 3 4 5 6; do
      echo "{\"type\":\"assistant\",\"timestamp\":\"2026-01-01T04:00:0$i.000Z\",\"message\":{\"id\":\"h2m$i\",\"model\":\"claude-opus-5-5\",\"content\":[{\"type\":\"text\",\"text\":\"x\"}],\"usage\":{\"input_tokens\":1,\"output_tokens\":1,\"cache_creation_input_tokens\":0,\"cache_read_input_tokens\":900000}}}"
    done; } > "$d/h2.jsonl"
  TZ=UTC "$AU" burn --days 2 --before 2026-01-02T00:00:00+00:00 --json "$@" | jq -c '.by_session | keys_unsorted | map(.[0:2])'
}

@test "burn --sort: cost is the default order, turns and context put the long session first" {
  assert_equal "$(burn_sorted)" '["s1","h1","h2"]'
  assert_equal "$(burn_sorted --sort cost)" '["s1","h1","h2"]'
  assert_equal "$(burn_sorted --sort turns | jq -r '.[0]')" 'h2'
  assert_equal "$(burn_sorted --sort context | jq -r '.[0]')" 'h2'
}

@test "burn --sort: a value that is not cost, turns or context is a usage error" {
  run "$AU" burn --sort bytes
  assert_failure 2
}

@test "burn: the table form prints every section" {
  burn_home
  run env TZ=UTC "$AU" burn --days 2 --before 2026-01-02T00:00:00+00:00
  assert_success
  assert_output --partial 'by account (fleet cost; billed_usd is the registry)'
  assert_output --partial 'wakes after an idle gap over 1h, by trigger'
  assert_output --partial 'dream runs by night: 2026-01-01 1'
}

@test "burn: a bad --before is refused" {
  run "$AU" burn --before soon
  assert_failure 2
}

@test "burn: start context is a session's real first response, not its first one inside the window" {
  burn_home
  # From 02:00 the worktree session's first response in the window is m3, 2h into it: only the
  # headless call (03:00, its session's first) counts.
  run bash -c "TZ=UTC '$AU' burn --days 0.9166667 --before 2026-01-02T00:00:00+00:00 --json | jq -c '[.first_turn_context.sessions, .cache_write_by_cause[\"first-turn\"].cache_write]'"
  assert_output '[1,4000]'
  # Negative control: the whole day sees the session start, so it counts.
  assert_equal "$(burn '.first_turn_context.sessions')" '2'
}

@test "burn: turn mix classes each response once: write over wait over investigate, no tool is a reply" {
  # m1 sleeps (wait), m2 commits (write), m3 edits (write), m4 runs git status (investigate),
  # sa1 and h1 call no tool (reply).
  assert_equal "$(burn '.turn_mix | map_values(.turns)')" '{"investigate":1,"wait":1,"write":2,"reply":2}'
  # Negative control: a read-only git command is not a write.
  refute [ "$(burn '.turn_mix.write.turns')" = '3' ]
}

@test "burn: by session joins subagent turns, registry cost and merged PRs to their session" {
  assert_equal "$(burn '.by_session.s1 | [.turns, .mix, .compactions, .first_turn_context, .cost_usd, .merged_prs, .cost_per_merged_pr]
    == [5, {"investigate":1,"wait":1,"write":2,"reply":1}, 1, 50010, 4, ["o/r#1","o/r#2"], 2]')" 'true'
  assert_equal "$(burn '.by_session.s1.wait_share')" '0.286'
  assert_equal "$(burn '.by_session | keys')" '["h1","s1"]'
  # Ranked by cost: the $4 session comes first.
  assert_equal "$(burn '.by_session | keys_unsorted[0]')" '"s1"'
}

# hand_rec <role> <id or prompt> [extra json]: one transcript line on 2026-01-01 at 05:00; an
# assistant line with id <id> has 100 context unless the extra fields replace its message.
hand_rec() {
  local x=${3:-}
  if [ "$1" = user ]; then
    jq -nc --arg p "$2" "{type: \"user\", timestamp: \"2026-01-01T05:00:00.000Z\", cwd: \"/home/demo\", entrypoint: \"cli\", message: {content: \$p}}${x:+ + $x}"
  else
    jq -nc --arg m "$2" "{type: \"assistant\", timestamp: \"2026-01-01T05:00:01.000Z\", message: {id: \$m, model: \"claude-opus-5-5\", content: [],
      usage: {input_tokens: 1, output_tokens: 1, cache_creation_input_tokens: 0, cache_read_input_tokens: 99}}}${x:+ * $x}"
  fi
}
hand_compact() { echo '{"type":"system","subtype":"compact_boundary","timestamp":"2026-01-01T06:00:00.000Z"}'; }

@test "burn: hand sessions count the human prompts and responses before their first compaction" {
  burn_home
  local d="$HOME/.claude/projects/-home-demo-hand"; mkdir -p "$d"
  # hA: 3 typed prompts (one a text block beside an image) and 3 responses before the boundary. Not
  # counted: a meta string, a command, a task notification, a peer message, a ! command, an interrupt, a tool result, a streamed repeat, a synthetic and a
  # zero-context response, a sidechain prompt and response, and everything after the boundary.
  { hand_rec user 'fix the thing'
    hand_rec user '<local-command-caveat>x</local-command-caveat>' '{isMeta: true}'
    hand_rec assistant a1; hand_rec assistant a1
    hand_rec user '<command-message>rigor</command-message>'
    hand_rec user '<task-notification>done</task-notification>'
    hand_rec user 'Another Claude session sent a message: hi'
    hand_rec user '<bash-input>git status</bash-input>'; hand_rec user '[Request interrupted by user]'
    hand_rec user x '{message: {content: [{type: "text", text: "see this"}, {type: "image"}]}}'
    hand_rec user x '{message: {content: [{type: "tool_result", tool_use_id: "t", content: "ok"}]}}'
    hand_rec assistant a2
    hand_rec assistant a3 '{message: {model: "<synthetic>"}}'
    hand_rec assistant a4 '{message: {usage: {input_tokens: 0, cache_read_input_tokens: 0}}}'
    hand_rec user 'side prompt' '{isSidechain: true}'
    hand_rec assistant a5 '{isSidechain: true}'
    hand_rec user 'and this'
    hand_rec assistant a6
    hand_compact; hand_compact
    hand_rec user 'This session is being continued from a previous conversation.'
    hand_rec user 'after the compaction'
    hand_rec assistant a7; } > "$d/hA.jsonl"
  # hB: a continuation (it opens with a compaction summary), so it is left out however it compacts.
  { hand_rec user 'This session is being continued from a previous conversation.'
    hand_rec user 'go on'
    hand_rec assistant b1; hand_compact; hand_rec assistant b2; } > "$d/hB.jsonl"
  # hC: a hand session that never compacted: in sessions, not in compacted.
  { hand_rec user 'quick question'; hand_rec assistant c1; } > "$d/hC.jsonl"
  # dD: a /one-shot run is dispatched (claude-recall session_kind), not hand, though it compacts.
  { hand_rec user '<command-message>one-shot</command-message> <command-name>/one-shot</command-name>'
    hand_rec user 'one more'; hand_rec assistant d1; hand_compact; hand_rec assistant d2; } > "$d/dD.jsonl"
  # dE and dF: a fleet brief as the first prompt, a rescue brief and a canary's (typed-prefixes.conf task
  # lines), are dispatched too; read as hand, each would add a compacted entry of 2 prompts.
  { hand_rec user 'This is agent-queue item x. Its PR o/r#1 is red and the session that opened it has ended.'
    hand_rec user 'go on'; hand_rec assistant e1; hand_rec assistant e2; hand_compact; } > "$d/dE.jsonl"
  { hand_rec user 'Canary eval c-1: a fixed task from o/r#2, run each week to score the fleet.'
    hand_rec user 'go on'; hand_rec assistant f1; hand_compact; } > "$d/dF.jsonl"
  # hG: a pasted terminal dump whose wrapped lines start, indented, with task lines stays hand.
  { hand_rec user $'see this:\n  This is agent-queue item x, and that item is its record.\n    /wind-down auto, then held the window.'
    hand_rec assistant g1; } > "$d/hG.jsonl"
  out=$(TZ=UTC "$AU" burn --days 2 --before 2026-01-02T00:00:00+00:00 --json)
  # s1 (the fixture's worktree session) is hand too: 1 prompt, 3 responses; its peer message is no
  # prompt. hA is the 3 prompts and 3 responses; hB, hC, dD, dE, dF and hG add no list entry, and hG,
  # a hand session that never compacted, is the 4th session.
  assert_equal "$(jq -c '.hand_to_compact' <<<"$out")" \
    '{"sessions":4,"compacted":2,"continued":1,"prompts_median":2.0,"responses_median":3.0,"prompts":[1,3],"responses":[3,3]}'
  # The session card (claude-recall cards, kind column) reads the same kind; hC, which opens on a typed prompt, and hG stay hand.
  assert_equal "$(CLAUDE_TRANSCRIPTS="$d" "$REPO_ROOT/.local/bin/claude-recall" cards | cut -f1,13 | grep -E '^(hC|dD|dE|dF|hG)'$'\t' | sort | tr '\t\n' ': ')" \
    'dD:dispatched dE:dispatched dF:dispatched hC:hand hG:hand '
  # Negative control: with hA's first boundary before the window, its first compaction is not in it.
  sed -i 's/"2026-01-01T06:00:00.000Z"/"2025-12-30T06:00:00.000Z"/' "$d/hA.jsonl"
  assert_equal "$(TZ=UTC "$AU" burn --days 2 --before 2026-01-02T00:00:00+00:00 --json | jq -c '.hand_to_compact | [.sessions, .compacted, .prompts]')" '[4,1,[1]]'
}

@test "burn: origin joins a session to the queue item that ran in its worktree, with model and size" {
  # s1 ran in demo-agent-1 while demo-task (origin run, size: s) did; old-task used the same
  # tmux name a day earlier and does not claim it. h1 is headless and no item names it.
  assert_equal "$(burn '.by_session.s1 | [.origin, .item, .size, .models, .subagent_turns]')" \
    '["run","demo-task","s",{"claude-opus-5-5":4,"claude-sonnet-5-5":1},1]'
  assert_equal "$(burn '.by_session.h1 | [.origin, .item, .kind]')" '["runner",null,"headless"]'
  # The subagent row is the subagent thread's turns only; its parent's row keeps the cost.
  assert_equal "$(burn '.by_origin | map_values([.sessions, .cost_usd, .turns, .opus_turns])
    == {"run":[1,4,4,4],"runner":[1,1,1,1],"subagent":[1,null,1,0]}')" 'true'
}

@test "burn: a session id an item lists wins, mode plan is plan; no item is interactive" {
  burn_home
  printf 'slug: p\nmode: plan\norigin: hand\nsessions: h1\n---\nplan it\n' > "$HOME/.agent/queue/done/p.md"
  run bash -c "TZ=UTC '$AU' burn --days 2 --before 2026-01-02T00:00:00+00:00 --json | jq -c '[.by_session.h1.origin, .by_session.h1.item]'"
  assert_output '["plan","p"]'
  # Negative control: with no queue, the worktree session is the human's, not a run.
  rm -rf "$HOME/.agent/queue"
  run bash -c "TZ=UTC '$AU' burn --days 2 --before 2026-01-02T00:00:00+00:00 --json | jq -c '[.by_session.s1.origin, .by_session.s1.item]'"
  assert_output '["interactive",null]'
}

@test "burn: --since sets the window start and wins over --days" {
  burn_home
  run bash -c "TZ=UTC '$AU' burn --days 30 --since 2026-01-01T02:00:00+00:00 --before 2026-01-02T00:00:00+00:00 --json | jq -c '[.window.start, .by_session.s1.turns, .by_session.s1.first_turn_context]'"
  assert_output '["2026-01-01T02:00",2,null]'
}

@test "burn: a bad or inverted --since is refused" {
  run "$AU" burn --since soon
  assert_failure 2
  run "$AU" burn --since 2026-01-03 --before 2026-01-02
  assert_failure 2
}

@test "burn: the table form prints the turn mix and the by-session table" {
  burn_home
  run env TZ=UTC "$AU" burn --days 2 --before 2026-01-02T00:00:00+00:00 --top 1
  assert_success
  assert_output --partial 'turn mix: investigate 1'
  assert_output --partial 'by session (top 1 of 2'
  refute_output --partial $'\n  h1\t'
}

@test "burn: the first request splits into its parts, in chars, from the recorded request" {
  assert_equal "$(burn '.first_request_parts.parts | map_values(.median_chars)')" \
    '{"skill_listing":200,"preflight":100,"system_prompt":100,"memory_md":90,"global_claude_md":80,"repo_claude_md":60,"tools_builtin":38,"tools_mcp":21,"instructions_other":18,"prompt":14}'
  assert_equal "$(burn '.first_request_parts.tools_mean_chars')" '{"Bash":38,"mcp__x__y":21}'
  # Negative control: only the worktree session recorded its request, so the headless one,
  # which still counts toward first_turn_context, adds no parts.
  assert_equal "$(burn '[.first_request_parts.requests, .first_turn_context.sessions]')" '[1,2]'
}

@test "session: the first recorded request is read back in parts and tools; a transcript that recorded none prints no line" {
  burn_home
  assert_equal "$("$AU" session s1 --json | jq -c .first_request)" \
    '{"parts":{"skill_listing":200,"system_prompt":100,"preflight":100,"memory_md":90,"global_claude_md":80,"repo_claude_md":60,"tools_builtin":38,"tools_mcp":21,"instructions_other":18,"prompt":14},"tools":2}'
  run "$AU" session s1
  assert_success
  assert_output --partial 'first req skill_listing 200, system_prompt 100, preflight 100, memory_md 90,'
  assert_output --partial 'prompt 14 chars; 2 tools'
  # Negative control: the headless session recorded no request.
  assert_equal "$("$AU" session h1 --json | jq -c .first_request)" null
  run "$AU" session h1
  assert_success
  refute_output --partial 'first req'
}

@test "burn: every recorded request is measured, subagents too; a later request carries its base's parts" {
  assert_equal "$(burn '.every_request_parts | [.requests, .by_kind, .unrecorded]')" '[3,{"worktree":2,"subagent":1},3]'
  # m2's request is m1's two blobs plus two conversation messages the transcript holds, so both
  # carry the same 200-char skill listing; the subagent's request has none.
  assert_equal "$(burn '.every_request_parts.parts.skill_listing | [.mean_chars, .median_chars]')" '[133,200]'
  assert_equal "$(burn '.every_request_parts.parts.system_prompt.mean_chars')" '83'
}

@test "burn: a tool's mean is over the requests that carry it, not every request" {
  # Bash is in all 3 requests, the MCP tool only in the worktree session's 2: over all 3 it would read 14.
  assert_equal "$(burn '.every_request_parts | [.tools_mean_chars, .tool_requests]')" '[{"Bash":38,"mcp__x__y":21},{"Bash":3,"mcp__x__y":2}]'
}

@test "burn: a context share is a part's chars at the first requests' chars a token, over every request's context" {
  # first request: 721 chars over 50,010 tokens; every request: 400 listing chars over 50,010 + 51,001 + 3,005 tokens of context
  assert_equal "$(burn '[.first_request_parts.chars_per_token, (.every_request_parts | has("chars_per_token")), .every_request_parts.parts.skill_listing.context_share]')" '[0.01,false,0.2667]'
}

@test "burn: a fleet-shepherd pass gets origin shepherd, scored (passes.tsv) or running (.pass)" {
  burn_home
  mkdir -p "$HOME/.agent/shepherd"
  printf '2026-01-01 03:00\th1\tWORKED\tpass h1: 1 due, 15m\n' > "$HOME/.agent/shepherd/passes.tsv"
  run bash -c "TZ=UTC '$AU' burn --days 2 --before 2026-01-02T00:00:00+00:00 --json | jq -c '[.by_session.h1.origin, .by_session.s1.origin, .by_origin.shepherd.sessions]'"
  assert_output '["shepherd","run",1]'
  rm "$HOME/.agent/shepherd/passes.tsv"
  printf 's1\t1767225600\t1\t%%5\n' > "$HOME/.agent/shepherd/.pass"
  run bash -c "TZ=UTC '$AU' burn --days 2 --before 2026-01-02T00:00:00+00:00 --json | jq -c '[.by_session.s1.origin, .by_session.s1.item, .by_session.h1.origin]'"
  assert_output '["shepherd",null,"runner"]'
}

# peer_burn <peers> <jq>: burn with BURN_PEERS listing <peers> and a BURN_PEER_RUN stub standing in for
# fleet-host-run: host gone answers 255 as ssh does, host bad sends a shard cut short, host self scans this machine's own transcripts,
# any other host scans $BATS_TEST_TMPDIR/peers/<host>, each through the real burn --transcripts-json.
peer_burn() {
  cat > "$BATS_TEST_TMPDIR/peer-run" <<EOF
#!/usr/bin/env bash
host=\$1; shift 5   # host timeout N agent-usage burn -> --transcripts-json ...
# the native scan honors PROJECTS_ROOT and never asks its peers
case \$host in
  gone) echo "ssh: connect to host gone: No route to host" >&2; exit 255 ;;
  bad) echo '{"schema": 1, "meta": {}, "kind": {"main": {"input": 999}}}'; exit 0 ;;   # merges kind, then lacks model
  self) exec "$AU" burn "\$@" ;;
  *) PROJECTS_ROOT="$BATS_TEST_TMPDIR/peers/\$host" exec "$AU" burn "\$@" ;;
esac
EOF
  chmod +x "$BATS_TEST_TMPDIR/peer-run"
  BURN_PEERS="echo $1" BURN_PEER_RUN="$(printf %q "$BATS_TEST_TMPDIR/peer-run")" TZ=UTC \
    "$AU" burn --days 2 --before 2026-01-02T00:00:00+00:00 --json | jq -c "$2"
}

@test "burn: a session whose transcript stayed on a fleet peer counts through that peer's scan" {
  burn_home
  mkdir -p "$BATS_TEST_TMPDIR/peers/w"
  mv "$HOME/.claude/projects/-home-demo-cli" "$BATS_TEST_TMPDIR/peers/w/"
  # h1 billed $1, but its transcript is on peer w: without it, h1 is a bill with no tokens
  assert_equal "$(peer_burn '' '[.window.transcripts, .by_kind.headless, .fleet_cost.coverage.sessions_billed_no_transcript, .peers]')" \
    '[2,null,1,{"read":[],"unread":{}}]'
  assert_equal "$(peer_burn w '[.window.transcripts, .by_kind.headless.sessions, .by_session.h1.turns, .fleet_cost.coverage.sessions_billed_no_transcript, .peers]')" \
    '[3,1,1,0,{"read":["w"],"unread":{}}]'
  BURN_PEERS='echo w' BURN_PEER_RUN="$(printf %q "$BATS_TEST_TMPDIR/peer-run")" TZ=UTC run "$AU" fleet-cost --days 2 --before 2026-01-02T00:00:00+00:00
  assert_line '0 of 2 billed sessions have no transcript here or on a peer read'
  assert_line 'peers read: w'
}

@test "burn: a peer that does not answer, sends a shard that does not merge, or is this machine under another name, is named unread and adds nothing" {
  burn_home
  assert_equal "$(peer_burn 'gone bad self' '[.window.transcripts, .by_kind.headless.sessions, .peers.read, (.peers.unread | keys)]')" \
    '[3,1,[],["bad","gone","self"]]'
  assert_equal "$(peer_burn 'gone bad self' '.peers.unread | [(.gone | startswith("rc 255: ssh: connect")), (.self | test("^shares 2 sessions")), .bad]')" \
    '[true,true,"'"'"'model'"'"'"]'
  assert_equal "$(peer_burn bad '.by_kind')" "$(peer_burn '' '.by_kind')"
}

# -- spend check: the one check behind claude-spend-hourly and claude-spend-daily --

# spend_curl <body> [<baseline body>]: a curl that logs each call to $SANDBOX/q, answers the
# cost baseline query (cost series in the window, unless one has _spent's baseline) with
# <baseline body>, default empty (a baseline exists), and every other query with <body>.
spend_curl() {
  local base='{"status":"success","data":{"result":[]}}'
  [ $# -lt 2 ] || base=$2
  printf '#!/usr/bin/env bash\necho "$*" >> %q\ncase "$*" in *") unless count("*) echo %q ;; *) echo %q ;; esac\n' \
    "$SANDBOX/q" "$base" "$1" > "$SANDBOX/bin/curl"
  chmod +x "$SANDBOX/bin/curl"
}

@test "spend check: under the ceiling exits 0 and names the window and the ceiling" {
  spend_curl '{"status":"success","data":{"result":[{"metric":{},"value":[0,"88.4"]}]}}'
  run "$AU" spend check 1h 150
  assert_success
  assert_output 'last 1h: $88.4 (alert at $150)'
}

@test "spend check: over the ceiling exits 1" {
  spend_curl '{"status":"success","data":{"result":[{"metric":{},"value":[0,"1376.2"]}]}}'
  run "$AU" spend check 24h 900
  assert_failure 1
  assert_output 'last 24h: $1376.2 (alert at $900)'
}

@test "spend check: the query carries the window it was given" {
  spend_curl '{"status":"success","data":{"result":[]}}'
  run "$AU" spend check 24h 900
  assert_success
  assert_output 'last 24h: $0.0 (alert at $900)'
  run grep -c 'max_over_time(claude_code_cost_usage_USD_total\[24h\])' "$SANDBOX/q"
  assert_output 2
}

@test "spend check: Prometheus unreadable exits 2 with an unreadable line, so the watch reads UNKNOWN, never over budget" {
  printf '#!/usr/bin/env bash\nexit 7\n' > "$SANDBOX/bin/curl"
  chmod +x "$SANDBOX/bin/curl"
  run "$AU" spend check 1h 150
  assert_failure 2
  assert_line --regexp '^unreadable: Prometheus'
}

@test "spend check: a bad window or ceiling is a usage error, not a silent pass" {
  run "$AU" spend check hour 150
  assert_failure 64
  run "$AU" spend check 1h lots
  assert_failure 64
}

@test "spend check: an answer that is not a vector of numbers exits 2, never a silent zero" {
  for body in '{}' '{"status":"error"}' '{"status":"success","data":{"result":"x"}}' 'not json' '{"status":"success","data":{"result":[{"metric":{},"value":[0,"NaN"]}]}}'; do
    spend_curl "$body"
    run "$AU" spend check 1h 150
    assert_failure 2
    assert_line 'unreadable: Prometheus spend (no answer, or not a number)'
  done
}

@test "spend check: no CC_PROM_URL exits 2 with an unreadable line" {
  CC_PROM_URL='' run "$AU" spend check 1h 150
  assert_failure 2
  assert_line --regexp '^unreadable: no CC_PROM_URL'
}

@test "spend check: the endpoint is CC_PROM_URL from the command-center env file, a stray PROM_URL is ignored" {
  mkdir -p "$HOME/.config/command-center"
  echo 'CC_PROM_URL=http://from-env.test' > "$HOME/.config/command-center/env"
  spend_curl '{"status":"success","data":{"result":[]}}'
  CC_PROM_URL='' PROM_URL=http://stale.test run "$AU" spend check 1h 150
  assert_success
  run grep -c 'http://from-env.test/api/v1/query' "$SANDBOX/q"
  assert_output 2
  run grep -c 'stale.test' "$SANDBOX/q"
  assert_output 0
}

@test "spend check: the cost metric with no sample at now-<win> exits 2, never a lifetime total read as window spend" {
  # 2026-12-18: the cost metric had no series from 23:00 to 04:16 while the TSDB held 3.5h of
  # history, and at 04:21 the hourly check read $282 for an hour that cost $21.77.
  spend_curl '{"status":"success","data":{"result":[{"metric":{},"value":[0,"282.0"]}]}}' \
    '{"status":"success","data":{"result":[{"metric":{},"value":[0,"187"]}]}}'
  run "$AU" spend check 1h 250
  assert_failure 2
  assert_output 'unreadable: claude_code_cost_usage_USD_total ran in the last 1h but no series has a sample in the day before it, so no baseline for a 1h window (a Prometheus gap or a fresh TSDB)'
  run "$AU" spend check 24h 900
  assert_failure 2
  assert_output --partial 'no baseline for a 24h window'
  run grep -c 'max_over_time' "$SANDBOX/q"
  assert_output 2
}

@test "spend check: the guard asks for _spent's own baseline, so a series dead before the window is no baseline" {
  spend_curl '{"status":"success","data":{"result":[{"metric":{},"value":[0,"21.77"]}]}}'
  run "$AU" spend check 1h 250
  assert_success
  assert_output 'last 1h: $21.8 (alert at $250)'
  local base='last_over_time(claude_code_cost_usage_USD_total[1d] offset 1h) and max_over_time(claude_code_cost_usage_USD_total[1h])'
  run grep -cF "count(max_over_time(claude_code_cost_usage_USD_total[1h])) unless count($base)" "$SANDBOX/q"
  assert_output 1
  run grep -cF "sum(max_over_time(claude_code_cost_usage_USD_total[1h])) - (sum($base) or vector(0))" "$SANDBOX/q"
  assert_output 1
}

@test "spend check: a zero-padded window is decimal, not an octal error" {
  spend_curl '{"status":"success","data":{"result":[{"metric":{},"value":[0,"88.4"]}]}}'
  run "$AU" spend check 08h 150
  assert_success
  assert_output 'last 08h: $88.4 (alert at $150)'
}

@test "spend check: a cost baseline Prometheus cannot answer exits 2" {
  for base in '{}' '{"status":"success","data":{"result":"x"}}' 'not json'; do
    spend_curl '{"status":"success","data":{"result":[{"metric":{},"value":[0,"88.4"]}]}}' "$base"
    run "$AU" spend check 1h 150
    assert_failure 2
    assert_line 'unreadable: Prometheus cost baseline (no answer, or not a vector)'
  done
}

@test "spend check: just over the ceiling prints a figure that shows it" {
  spend_curl '{"status":"success","data":{"result":[{"metric":{},"value":[0,"150.4"]}]}}'
  run "$AU" spend check 1h 150
  assert_failure 1
  assert_output 'last 1h: $150.4 (alert at $150)'
}

# -- export check: the one check behind the queue-cost-export watch --

# qproc <pid> <session id> <age s> [item] [procStart]: a live claude with its sessions/<pid>.json, in a fake /proc;
# an age or procStart of - leaves that field out of the json.
qproc() {
  local d="$SANDBOX/proc/$1" now; now=$(date +%s)
  mkdir -p "$d" "$HOME/.claude/sessions"
  printf '%s (claude) S %s777\n' "$1" "$(printf '0 %.0s' $(seq 18))" > "$d/stat"
  printf 'PATH=/bin\0%s' "${4:+AGENT_QUEUE_ITEM=$4}" > "$d/environ"
  jq -nc --argjson pid "$1" --arg sid "$2" --arg ps "${5:-777}" --arg age "$3" --argjson now "$now" \
    '{pid:$pid, sessionId:$sid, procStart:$ps, startedAt:(($now - ($age | tonumber? // 0)) * 1000)}
     | if $ps == "-" then del(.procStart) else . end | if $age == "-" then del(.startedAt) else . end' \
    > "$HOME/.claude/sessions/$1.json"
}
# export_curl <session ids exporting cost> <runners the by_runner rule holds, '' for none> [session ids
# with only the session_count heartbeat] [fleet-dispatch series the rule held within the age, default 1]:
# Prometheus, answering by query. A cost session has the heartbeat too.
export_curl() {
  local res run_res
  res=$(jq -nc --arg cost "$1" --arg beat "$1 ${3:-}" '
    def s($n; $ids): $ids | split(" ") | map(select(. != "") | {metric:{__name__:$n, session_id:.}, value:[0,"1"]});
    s("claude_code_cost_usage_USD_total"; $cost) + s("claude_code_session_count_total"; $beat)')
  run_res=$(jq -nc --arg r "$2" '$r | split(" ") | map(select(. != "") | {metric:{agentctl_runner:.}, value:[0,"1"]})')
  cat > "$SANDBOX/bin/curl" <<STUB
#!/usr/bin/env bash
case "\$*" in
  *last_over_time\(cc:*) [ "${4:-1}" -gt 0 ] && echo '{"status":"success","data":{"result":[{"metric":{},"value":[0,"${4:-1}"]}]}}' || echo '{"status":"success","data":{"result":[]}}' ;;
  *by_runner*) echo '{"status":"success","data":{"result":$run_res}}' ;;
  *) echo '{"status":"success","data":{"result":$res}}' ;;
esac
STUB
  chmod +x "$SANDBOX/bin/curl"
}

@test "export check: every queue session past 1h exporting, and a fleet-dispatch series, exits 0" {
  qproc 101 aaa-1 7200 ar-1; qproc 102 bbb-2 4000 ar-2
  export_curl 'aaa-1 bbb-2' 'fleet-dispatch hand'
  AGENT_USAGE_PROC="$SANDBOX/proc" run "$AU" export check
  assert_success
  assert_output '2 queue sessions past 1h, each exporting (2 with cost, 0 not spent yet); the by_runner rule has a fleet-dispatch series'
}

@test "export check: a queue session past 1h with no cost and no heartbeat exits 1 and names it" {
  qproc 101 aaa-1 7200 ar-1; qproc 102 bbb-2 7200 ar-2
  export_curl 'aaa-1' fleet-dispatch
  AGENT_USAGE_PROC="$SANDBOX/proc" run "$AU" export check
  assert_failure 1
  assert_output 'no telemetry exported in the last 1h: ar-2 (session bbb-2, pid 102)'
}

# turn <session id> <seconds ago>: an assistant turn in that session's transcript, that long ago.
turn() {
  mkdir -p "$HOME/.claude/projects/p"
  jq -nc --arg ts "$(date -u -d "@$(( $(date +%s) - $2 ))" +%Y-%m-%dT%H:%M:%S.123Z)" \
    '{type:"assistant", timestamp:$ts}' >> "$HOME/.claude/projects/p/$1.jsonl"
}

@test "export check: a session with the session_count heartbeat but no cost has spent nothing yet, listed not failed" {
  qproc 101 aaa-1 7200 ar-1; qproc 102 bbb-2 7200 ar-2; qproc 103 ccc-3 7200 ar-3
  turn bbb-2 9000   # its last turn is from before this process started: a resume left waiting
  export_curl 'aaa-1' fleet-dispatch 'bbb-2'
  AGENT_USAGE_PROC="$SANDBOX/proc" run "$AU" export check
  assert_failure 1
  assert_output "$(printf '%s\n' 'exporting, no spend yet (no API call since it started): ar-2 (session bbb-2, pid 102)' \
    'no telemetry exported in the last 1h: ar-3 (session ccc-3, pid 103)')"
  rm -r "$SANDBOX/proc/103"
  AGENT_USAGE_PROC="$SANDBOX/proc" run "$AU" export check
  assert_success
  assert_output "$(printf '%s\n' 'exporting, no spend yet (no API call since it started): ar-2 (session bbb-2, pid 102)' \
    '2 queue sessions past 1h, each exporting (1 with cost, 1 not spent yet); the by_runner rule has a fleet-dispatch series')"
}

@test "export check: a heartbeat with an API call since start and no cost series is spend the export lost, so it fails" {
  qproc 101 aaa-1 7200 ar-1
  turn aaa-1 9000; turn aaa-1 600
  export_curl '' fleet-dispatch 'aaa-1'
  AGENT_USAGE_PROC="$SANDBOX/proc" run "$AU" export check
  assert_failure 1
  assert_output 'no cost exported in the last 1h though it made an API call since it started: ar-1 (session aaa-1, pid 101)'
}

@test "export check: queue sessions live but no fleet-dispatch series in the by_runner rule exits 1" {
  qproc 101 aaa-1 7200 ar-1
  export_curl 'aaa-1' hand
  AGENT_USAGE_PROC="$SANDBOX/proc" run "$AU" export check
  assert_failure 1
  assert_output 'no agentctl_runner="fleet-dispatch" series in cc:claude_code_cost_24h_usd:by_runner'
}

@test "export check: an empty by_runner rule that held fleet-dispatch within the age missed its evaluations, so it exits 2 unreadable" {
  qproc 101 aaa-1 7200 ar-1; qproc 102 bbb-2 7200 ar-2
  export_curl 'aaa-1' '' 'bbb-2'
  AGENT_USAGE_PROC="$SANDBOX/proc" run "$AU" export check
  assert_failure 2
  assert_line 'exporting, no spend yet (no API call since it started): ar-2 (session bbb-2, pid 102)'
  assert_line 'unreadable: Prometheus by_runner rule (no series now, a fleet-dispatch one within 1h: its evaluations missed)'
}

@test "export check: an empty by_runner rule with no fleet-dispatch series within the age is a gone rule or label, so it exits 1" {
  qproc 101 aaa-1 7200 ar-1
  export_curl 'aaa-1' '' '' 0
  AGENT_USAGE_PROC="$SANDBOX/proc" run "$AU" export check
  assert_failure 1
  assert_output 'no agentctl_runner="fleet-dispatch" series in cc:claude_code_cost_24h_usd:by_runner'
}

@test "export check: an empty by_runner rule does not hide a dark session, which still exits 1" {
  qproc 101 aaa-1 7200 ar-1; qproc 102 bbb-2 7200 ar-2
  export_curl 'aaa-1' ''
  AGENT_USAGE_PROC="$SANDBOX/proc" run "$AU" export check
  assert_failure 1
  assert_output 'no telemetry exported in the last 1h: ar-2 (session bbb-2, pid 102)'
}

@test "export check: young, non-queue, dead, zombie and reused-pid sessions are not asked about" {
  qproc 101 a-0001 600 ar-1          # under 1h
  qproc 102 a-0002 7200              # no AGENT_QUEUE_ITEM
  qproc 103 a-0003 7200 ar-3 999    # procStart is not this process's
  qproc 104 a-0004 7200 ar-4; sed -i 's/(claude) S/(claude) Z/' "$SANDBOX/proc/104/stat"
  qproc 105 a-0005 7200 ar-5; rm -r "$SANDBOX/proc/105"
  qproc 106 a-0006 7200 ar-6       # the control: the one that is asked about
  qproc 107 a-0007 - ar-7          # no startedAt: its age is unknown, not 56 years
  qproc 108 a-0008 7200 ar-8 -     # no procStart: still asked about, its fields do not shift
  export_curl '' fleet-dispatch
  AGENT_USAGE_PROC="$SANDBOX/proc" run "$AU" export check
  assert_failure 1
  assert_output "$(printf '%s\n' 'no telemetry exported in the last 1h: ar-6 (session a-0006, pid 106)' \
    'no telemetry exported in the last 1h: ar-8 (session a-0008, pid 108)')"
}

@test "export check: the age is a parameter, and one sessions/ seen through two account dirs counts once" {
  qproc 101 aaa-1 1000 ar-1
  mkdir -p "$HOME/.claude-alt" && ln -s "$HOME/.claude/sessions" "$HOME/.claude-alt/sessions"
  export_curl 'aaa-1' fleet-dispatch
  AGENT_USAGE_PROC="$SANDBOX/proc" run "$AU" export check 15m
  assert_success
  assert_output '1 queue sessions past 15m, each exporting (1 with cost, 0 not spent yet); the by_runner rule has a fleet-dispatch series'
}

@test "export check: Prometheus unreadable or not a vector exits 2 with an unreadable line, so the watch reads UNKNOWN" {
  qproc 101 aaa-1 7200 ar-1
  printf '#!/usr/bin/env bash\nexit 7\n' > "$SANDBOX/bin/curl"; chmod +x "$SANDBOX/bin/curl"
  AGENT_USAGE_PROC="$SANDBOX/proc" run "$AU" export check
  assert_failure 2
  assert_line 'unreadable: Prometheus session series (no answer, or not a vector)'
  spend_curl '{"status":"success","data":{"result":"x"}}'
  AGENT_USAGE_PROC="$SANDBOX/proc" run "$AU" export check
  assert_failure 2
  assert_line 'unreadable: Prometheus session series (no answer, or not a vector)'
  CC_PROM_URL='' AGENT_USAGE_PROC="$SANDBOX/proc" run "$AU" export check
  assert_failure 2
  assert_line --regexp '^unreadable: no CC_PROM_URL'
}

@test "export check: a failed live read (agent-core missing its live verbs) exits 2 unreadable, never 'no queue session'" {
  qproc 101 aaa-1 7200 ar-1
  # A copy of agent-usage's bash entry beside an agent-core that predates the live verbs (it exits 64 on an unknown group).
  mkdir -p "$SANDBOX/old/bin" "$SANDBOX/old/src/agent-usage"
  cp "$REPO_ROOT/.local/src/agent-usage/agent-usage" "$SANDBOX/old/src/agent-usage/agent-usage"; ln -s "$REPO_ROOT/.local/lib" "$SANDBOX/old/lib"
  printf '#!/usr/bin/env bash\necho "unknown group live" >&2; exit 64\n' > "$SANDBOX/old/bin/agent-core"; chmod +x "$SANDBOX/old/bin/agent-core"
  AGENT_USAGE_PROC="$SANDBOX/proc" run "$SANDBOX/old/src/agent-usage/agent-usage" export check
  assert_failure 2
  assert_line 'unreadable: agent-core live files failed (rc 64), so the running sessions are unknown'
  refute_output --partial 'no queue session'
}

@test "export check: a bad verb or age is a usage error" {
  run "$AU" export check hour
  assert_failure 64
  run "$AU" export list
  assert_failure 64
}

@test "burn: the native report matches the recorded Python report and a changed token count does not" {
  burn_home
  local golden="$REPO_ROOT/tests/fixtures/burn/report.json" out
  out=$(TZ=UTC "$AU" burn --days 2 --before 2026-01-02T00:00:00+00:00 --json)
  run jq -e --slurpfile expected "$golden" 'del(.fleet_cost.as_of, .fleet_cost.as_of_epoch) == $expected[0]' <<<"$out"
  assert_success
  assert_output true
  find "$HOME/.claude/projects" -name '*.jsonl' -exec sed -i 's/"output_tokens":/"output_tokens":9,"original_output_tokens":/g' {} +
  out=$(TZ=UTC "$AU" burn --days 2 --before 2026-01-02T00:00:00+00:00 --json)
  run jq -e --slurpfile expected "$golden" 'del(.fleet_cost.as_of, .fleet_cost.as_of_epoch) == $expected[0]' <<<"$out"
  assert_failure
  assert_output false
}

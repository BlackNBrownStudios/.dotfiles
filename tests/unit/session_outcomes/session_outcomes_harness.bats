#!/usr/bin/env bats
# agentctl-session-outcomes, other harnesses: opencode and codex sessions, their cost and backfill-harness.
# One of the tests/unit/session_outcomes/*.bats files, split so CI shards can spread them; the fixtures and setup they share are in common.bash beside it.
# shard-seconds: 43 (estimated by test share of the old session_outcomes.bats; tests/shard.sh reads it until main's table lists this file)

load 'common'

# ── opencode sessions and gateway cost ───────────────────────────────────────
# oc_db -- an opencode DB as 2.1.4 writes it, the columns this reads: a root session that stopped
# at $STOP with a child subagent, and one `gh pr create` that printed #10 beside a `gh pr view` of #99.
oc_db() {
  export SO_OPENCODE_DB="$SANDBOX/opencode.db" SO_PROJECT_LIB="$SANDBOX/project-name.sh"
  echo 'resolve_project_name() { basename "$1"; }' > "$SO_PROJECT_LIB"
  local stop_ms=$((STOP * 1000)) create view
  create=$(jq -cn '{content: [{type: "tool", name: "bash", state: {status: "completed", input: {command: "gh pr create --fill"}, content: [{type: "text", text: "https://github.com/o/r/pull/10\n"}]}}]}')
  view=$(jq -cn '{content: [{type: "tool", name: "bash", state: {status: "completed", input: {command: "gh pr view 99"}, content: [{type: "text", text: "https://github.com/o/r/pull/99"}]}}]}')
  sqlite3 "$SO_OPENCODE_DB" <<EOF
CREATE TABLE session_v2 (id text, parent_id text, directory text, title text, model text, summary_files integer, cost real, tokens_input integer, tokens_output integer, tokens_reasoning integer, tokens_cache_read integer, tokens_cache_write integer, time_created integer, time_updated integer);
CREATE TABLE session_message (session_id text, type text, data text);
INSERT INTO session_v2 VALUES ('ses_root', NULL, '/w/proj', 'fix-menu', '{"id":"claude-sonnet-5","providerID":"litellm"}', 2, 1.5, 10, 20, 0, 100, 30, $((stop_ms - 600000)), $((stop_ms - 5000)));
INSERT INTO session_v2 VALUES ('ses_child', 'ses_root', '/w/proj', 'sub', NULL, NULL, 0.25, 1, 2, 3, 4, 5, $((stop_ms - 300000)), $stop_ms);
INSERT INTO session_message VALUES ('ses_root', 'assistant', '$create');
INSERT INTO session_message VALUES ('ses_child', 'assistant', '$view');
EOF
}

# real_resolver -- the shipped project-name.sh over a registry that knows only /w/proj, and an
# unregistered git clone at $SANDBOX/w/<name>: the reader files by the resolver alone.
real_resolver() {
  export SO_PROJECT_LIB="$REPO_ROOT/.config/shared-hooks/project-name.sh" PROJECT_MAP_FILE="$SANDBOX/map.json"
  jq -n '{paths: {"/w/proj": "proj"}}' > "$PROJECT_MAP_FILE"
  git init -q "$SANDBOX/w/$1"
}

# cx_rollouts -- Codex rollout files as 0.164 writes them: a root exec session in /w/proj that ran
# 600s to $STOP, a `gh pr create` that printed #12 beside a `gh pr view` of #99, and a subagent rollout.
cx_rollouts() {
  export SO_CODEX_SESSIONS="$SANDBOX/.codex/sessions" SO_PROJECT_LIB="$SANDBOX/project-name.sh"
  echo 'resolve_project_name() { basename "$1"; }' > "$SO_PROJECT_LIB"
  mkdir -p "$SO_CODEX_SESSIONS/2026/10/19"
  local t0 t1 d="$SO_CODEX_SESSIONS/2026/10/19"
  t0=$(date -u -d "@$((STOP - 600))" +%Y-%m-%dT%H:%M:%S.000Z); t1=$(date -u -d "@$STOP" +%Y-%m-%dT%H:%M:%S.500Z)
  jq -cn --arg t0 "$t0" --arg t1 "$t1" '
    {timestamp: $t0, type: "session_meta", payload: {id: "cx-root", cwd: "/w/proj", originator: "codex_exec", source: "exec"}},
    {timestamp: $t0, type: "turn_context", payload: {model: "gpt-6.1-sol"}},
    {timestamp: $t0, type: "event_msg", payload: {type: "user_message", message: "fix the menu\nmore"}},
    {timestamp: $t0, type: "response_item", payload: {type: "custom_tool_call", name: "apply_patch", call_id: "p1", input: "x"}},
    {timestamp: $t0, type: "response_item", payload: {type: "function_call", name: "exec_command", call_id: "c1", arguments: ({cmd: "gh pr create --fill"} | tojson)}},
    {timestamp: $t0, type: "response_item", payload: {type: "function_call_output", call_id: "c1", output: "https://github.com/o/r/pull/12\n"}},
    {timestamp: $t0, type: "response_item", payload: {type: "function_call", name: "exec_command", call_id: "c2", arguments: ({cmd: "gh pr view 99"} | tojson)}},
    {timestamp: $t0, type: "response_item", payload: {type: "function_call_output", call_id: "c2", output: "https://github.com/o/r/pull/99"}},
    {timestamp: $t1, type: "event_msg", payload: {type: "token_count", info: {total_token_usage: {input_tokens: 100, cached_input_tokens: 60, output_tokens: 20}}}}
  ' > "$d/rollout-2026-10-19T00-00-00-cx-root.jsonl"
  jq -cn --arg t0 "$t0" '
    {timestamp: $t0, type: "session_meta", payload: {id: "cx-sub", cwd: "/w/proj", source: {subagent: {thread_spawn: {parent_thread_id: "cx-root"}}}}},
    {timestamp: $t0, type: "turn_context", payload: {model: "gpt-6-luna"}},
    {timestamp: $t0, type: "event_msg", payload: {type: "token_count", info: {total_token_usage: {input_tokens: 10, cached_input_tokens: 0, output_tokens: 5}}}}
  ' > "$d/rollout-2026-10-19T00-01-00-cx-sub.jsonl"
}

# cx_item_rollouts -- the item format 0.164 writes for a run the fleet starts: UserMessage and
# CommandExecution items with exit codes, token_usage_record per response, a turn that ended in a
# usage limit. A root with a failing test, a passing one, a gh poll, a commit that printed
# "3 files changed" and a PR create, a grep whose output looks like a commit, a FileChange item with its
# apply_patch call (one edit, not two), plus a subagent that ran one failing command.
cx_item_rollouts() {
  export SO_CODEX_SESSIONS="$SANDBOX/.codex/sessions" SO_PROJECT_LIB="$SANDBOX/project-name.sh"
  echo 'resolve_project_name() { basename "$1"; }' > "$SO_PROJECT_LIB"
  local d="$SO_CODEX_SESSIONS/2026/10/19" t0 t1 t2
  mkdir -p "$d"
  t0=$(date -u -d "@$((STOP - 600))" +%Y-%m-%dT%H:%M:%S.000Z); t1=$(date -u -d "@$((STOP - 300))" +%Y-%m-%dT%H:%M:%S.000Z)
  t2=$(date -u -d "@$STOP" +%Y-%m-%dT%H:%M:%S.000Z)
  jq -cn --arg t0 "$t0" --arg t1 "$t1" --arg t2 "$t2" '
    def cmd($c; $out; $exit): {timestamp: $t1, type: "event_msg", payload: {type: "item_completed", item: {type: "CommandExecution", command: ["/usr/bin/zsh", "-lc", $c], aggregated_output: $out, exit_code: $exit, duration: {secs: 0, nanos: 4000}}}};
    {timestamp: $t0, type: "session_meta", payload: {id: "cx-item", cwd: "/w/proj", originator: "codex_exec", source: "exec"}},
    {timestamp: $t0, type: "turn_context", payload: {model: "gpt-6.1-sol", effort: "high"}},
    {timestamp: $t0, type: "event_msg", payload: {type: "task_started"}},
    {timestamp: $t0, type: "event_msg", payload: {type: "item_completed", item: {type: "UserMessage", content: [{type: "text", text: "Read the skill and follow it for this task:\nfix the menu #size/s\nmore"}]}}},
    cmd("bats tests/unit/menu.bats"; "not ok 1"; 1),
    cmd("bats tests/unit/menu.bats"; "ok 1"; 0),
    cmd("gh pr checks 12"; "pass"; 0),
    cmd("git add -A && git commit -m x"; "[b 1a2b3c4] x\n 3 files changed, 9 insertions(+)"; 0),
    cmd("gh pr create --fill"; "https://github.com/o/r/pull/12\n"; 0),
    cmd("rg \"git commit\" notes.md"; "[b 1234567] x\n 50 files changed"; 0),
    {timestamp: $t1, type: "event_msg", payload: {type: "item_completed", item: {type: "FileChange", changes: {"a.txt": {}}}}},
    {timestamp: $t1, type: "response_item", payload: {type: "function_call", name: "apply_patch", call_id: "p1"}},
    {timestamp: $t1, type: "token_usage_record", payload: {response_id: "r1"}},
    {timestamp: $t1, type: "token_usage_record", payload: {response_id: "r2"}},
    {timestamp: $t1, type: "token_usage_record", payload: {response_id: "r2"}},
    {timestamp: $t1, type: "event_msg", payload: {type: "token_count", info: {last_token_usage: {input_tokens: 400}, total_token_usage: {input_tokens: 100, cached_input_tokens: 60, output_tokens: 20}}}},
    {timestamp: $t2, type: "event_msg", payload: {type: "token_count", info: {last_token_usage: {input_tokens: 900}, total_token_usage: {input_tokens: 200, cached_input_tokens: 100, output_tokens: 40}}}},
    {timestamp: $t2, type: "event_msg", payload: {type: "task_complete", error: {message: "limit", codex_error_info: "usage_limit_exceeded"}}}
  ' > "$d/rollout-2026-10-19T00-00-00-cx-item.jsonl"
  jq -cn --arg t0 "$t0" '
    {timestamp: $t0, type: "session_meta", payload: {id: "cx-isub", cwd: "/w/proj", source: {subagent: {thread_spawn: {parent_thread_id: "cx-item"}}}}},
    {timestamp: $t0, type: "turn_context", payload: {model: "gpt-6.1-sol", effort: "low"}},
    {timestamp: $t0, type: "event_msg", payload: {type: "item_completed", item: {type: "CommandExecution", command: ["/usr/bin/zsh", "-lc", "pytest -q"], aggregated_output: "1 failed", exit_code: 2}}},
    {timestamp: $t0, type: "event_msg", payload: {type: "token_count", info: {last_token_usage: {input_tokens: 1500}, total_token_usage: {input_tokens: 10, cached_input_tokens: 0, output_tokens: 5}}}}
  ' > "$d/rollout-2026-10-19T00-01-00-cx-isub.jsonl"
}

# cx_prices [MODEL...] -- a harness map pricing the named Codex models (USD per million tokens).
cx_prices() {
  export SO_HARNESSES="$SANDBOX/harnesses.json"
  jq -n '{harnesses: {codex: {prices: {
    "gpt-6.1-sol":  {input: 10, cached_input: 1,   output: 30},
    "gpt-6-luna":   {input: 2,  cached_input: 0.2, output: 4}}}}}' > "$SO_HARNESSES"
}

# gw_ready -- a harness map, a reader key and a gateway serving $SANDBOX/gw.json for any tag.
gw_ready() {
  queue_stub
  printf 'sk-read\n' > "$SANDBOX/reader.key"
  export SO_HARNESSES="$SANDBOX/harnesses.json" SO_CURL=curl-gw
  jq -n --arg k "$SANDBOX/reader.key" '{gateway: {url: "https://gw.test", reader_key_file: $k}}' > "$SO_HARNESSES"
  printf '#!/usr/bin/env bash\ncat > "%s/gw.stdin"; echo "$*" >> "%s/gw.log"\ncat "%s/gw.json"\n' "$SANDBOX" "$SANDBOX" "$SANDBOX" > "$SANDBOX/bin/curl-gw"
  chmod +x "$SANDBOX/bin/curl-gw"
  echo '{"metadata":{"total_spend":3.14159,"total_api_requests":12}}' > "$SANDBOX/gw.json"
  {
    jq -cn '{slug: "oc", agent: "opencode", started: "2026-10-18T23:30:00Z", sessions: "sess-a"}'
    jq -cn '{slug: "plain", agent: "claude", started: "2026-10-18T23:30:00Z", sessions: "sess-b"}'
    jq -cn '{slug: "queued", agent: "opencode"}'
  } > "$SANDBOX/items.jsonl"
}

@test "an opencode session gets one line: milliseconds read as seconds, its child rolled in, its own PR, not one it looked at" {
  oc_db
  run "$SUBJECT" run
  assert_success
  assert_equal "$(cat "$SO_OUT"/proj/*.jsonl | jq -rs '[.[].session_id | select(startswith("ses_"))] | join(" ")')" ses_root
  r() { cat "$SO_OUT"/proj/*.jsonl | jq -rs "map(select(.session_id == \"ses_root\")) | last | $1"; }
  assert_equal "$(r '[.harness, .project, .title, .updated_epoch, .duration_s, .cost_usd, .tokens_total, .edits] | join(" ")')" "opencode proj fix-menu $STOP 600 1.75 175 2"
  assert_equal "$(r '[.prs[].number] | join(" ")')" 10
  assert_equal "$(r '.prs_merged')" 1
  assert_equal "$(r '.models | join(" ")')" claude-sonnet-5
}

@test "an opencode session with no file summary carries null edits, not 0" {
  oc_db
  sqlite3 "$SO_OPENCODE_DB" "UPDATE session_v2 SET summary_files = NULL WHERE id = 'ses_root'"
  run "$SUBJECT" run
  assert_success
  assert_equal "$(cat "$SO_OUT"/proj/*.jsonl | jq -rs 'map(select(.session_id == "ses_root")) | last | .edits | tostring')" null
}

@test "an opencode session in a repo the registry does not know files under _unscoped; a known one keeps its project" {
  oc_db
  real_resolver bnb-agents
  sqlite3 "$SO_OPENCODE_DB" "INSERT INTO session_v2 VALUES ('ses_stray', NULL, '$SANDBOX/w/bnb-agents', 'smoke', NULL, 0, 0.1, 1, 1, 0, 0, 0, $(( (STOP - 120) * 1000 )), $(( (STOP - 60) * 1000 )));"
  run "$SUBJECT" run
  assert_success
  [ ! -e "$SO_OUT/bnb-agents" ]
  assert_equal "$(cat "$SO_OUT"/_unscoped/*.jsonl | jq -rs 'map(.session_id) | join(" ")')" ses_stray
  assert_equal "$(cat "$SO_OUT"/proj/*.jsonl | jq -rs '[.[].session_id | select(startswith("ses_"))] | join(" ")')" ses_root
}

@test "an opencode session's Forgejo PR: a POST to the pulls API that printed its html_url is claimed" {
  oc_db
  fj_setup
  local fj
  fj=$(jq -cn '{content: [{type: "tool", name: "bash", state: {status: "completed", input: {command: "curl -X POST -d @pr.json https://git.example.test/api/v1/repos/o/audio/pulls"}, content: [{type: "text", text: "https://git.example.test/o/audio/pulls/12"}]}}]}')
  sqlite3 "$SO_OPENCODE_DB" "INSERT INTO session_message VALUES ('ses_root', 'assistant', '$fj');"
  run "$SUBJECT" run
  assert_success
  assert_equal "$(cat "$SO_OUT"/proj/*.jsonl | jq -rs 'map(select(.session_id == "ses_root")) | last | [.prs[] | "\(.repo)#\(.number) \(.state)"] | join(",")')" \
    "o/r#10 MERGED,git.example.test/o/audio#12 MERGED"
}

@test "a sandboxed harness's sessions are read from its own run DB beside the shared one; an unreadable one loses only its lines" {
  oc_db
  export SO_HARNESSES="$SANDBOX/harnesses.json"
  jq -n --arg d "$SANDBOX/oc-free" '{harnesses: {ocfree: {launcher: "opencode", sandbox: "ocfree", config_dir: $d}, "opencode-go": {launcher: "opencode"}}}' > "$SO_HARNESSES"
  mkdir -p "$SANDBOX/oc-free/run/data/opencode"
  cp "$SO_OPENCODE_DB" "$SANDBOX/oc-free/run/data/opencode/opencode.db"
  sqlite3 "$SANDBOX/oc-free/run/data/opencode/opencode.db" "UPDATE session_v2 SET id = 'ses_free' WHERE id = 'ses_root'; UPDATE session_v2 SET parent_id = 'ses_free' WHERE parent_id = 'ses_root'; UPDATE session_message SET session_id = 'ses_free' WHERE session_id = 'ses_root';"
  run "$SUBJECT" run
  assert_success
  assert_equal "$(cat "$SO_OUT"/proj/*.jsonl | jq -rs '[.[].session_id | select(startswith("ses_"))] | sort | join(" ")')" 'ses_free ses_root'
  # A run DB that is not a DB: the shared one's line is still written, and the report names the bad one.
  printf 'not sqlite' > "$SANDBOX/oc-free/run/data/opencode/opencode.db"
  rm -rf "$SO_OUT"
  run "$SUBJECT" run
  assert_success
  assert_equal "$(cat "$SO_OUT"/proj/*.jsonl | jq -rs '[.[].session_id | select(startswith("ses_"))] | join(" ")')" ses_root
  assert_output --partial "opencode rows unread from $SANDBOX/oc-free/run/data/opencode/opencode.db"
}

@test "a run placed on a fleet worker gets its line from that worker's headless-rows; a worker that does not answer is a note, then read when it wakes" {
  oc_db
  # Each worker holds a lane DB of its own with one gateway run in it: w1 ses_eval1, w2 ses_eval2.
  local w
  for w in 1 2; do
    mkdir -p "$SANDBOX/w$w"
    cp "$SO_OPENCODE_DB" "$SANDBOX/w$w/opencode.db"
    sqlite3 "$SANDBOX/w$w/opencode.db" "UPDATE session_v2 SET id = 'ses_eval$w' WHERE id = 'ses_root'; UPDATE session_v2 SET parent_id = 'ses_eval$w' WHERE parent_id = 'ses_root'; UPDATE session_message SET session_id = 'ses_eval$w' WHERE session_id = 'ses_root';"
  done
  # The roster warns that its fetch failed but still lists both workers: passed on, never "unread".
  printf '#!/bin/sh\necho "fleet-hosts: fetch failed, so the roster is as last fetched" >&2\nprintf "w1\\nw2\\n"\n' > "$SANDBOX/bin/workers-stub"
  # w2 is asleep (ssh 255) until $SANDBOX/w2.awake exists.
  cat > "$SANDBOX/bin/worker-stub" <<STUB
#!/usr/bin/env bash
echo "\$*" >> "$SANDBOX/worker.calls"
[ "\$1" = w1 ] || [ -e "$SANDBOX/\$1.awake" ] || { echo "ssh: connect to host \$1: No route to host" >&2; exit 255; }
[ "\$2 \$4 \$5" = "timeout agentctl-session-outcomes headless-rows" ] || exit 9
SO_OPENCODE_DB="$SANDBOX/\$1/opencode.db" SO_HARNESSES=/nonexistent SO_CODEX_SESSIONS=/nonexistent SO_AGY_RUNS=/nonexistent exec "$SUBJECT" headless-rows
STUB
  chmod +x "$SANDBOX/bin/workers-stub" "$SANDBOX/bin/worker-stub"
  export SO_WORKERS=workers-stub SO_WORKER_RUN=worker-stub
  run "$SUBJECT" run
  assert_success
  assert_equal "$(cat "$SO_OUT"/proj/*.jsonl | jq -rs '[.[].session_id | select(startswith("ses_"))] | sort | join(" ")')" 'ses_eval1 ses_root'
  assert_equal "$(cat "$SO_OUT"/proj/*.jsonl | jq -rs 'map(select(.session_id == "ses_eval1")) | last | [.harness, .cost_usd, .tokens_total] | join(" ")')" "opencode 1.75 175"
  assert_output --partial "w2 rows unread (rc 255): ssh: connect to host w2"
  assert_output --partial "fleet-hosts: fetch failed, so the roster is as last fetched"
  refute_output --partial "fleet workers unread"
  grep -qx "w1 timeout 300 agentctl-session-outcomes headless-rows" "$SANDBOX/worker.calls"
  # w2 wakes: its run, never seen, is written on the next run; w1's, already seen, is not again.
  touch "$SANDBOX/w2.awake"
  run "$SUBJECT" run
  assert_success
  assert_equal "$(cat "$SO_OUT"/proj/*.jsonl | jq -rs '[.[].session_id | select(startswith("ses_eval"))] | join(" ")')" 'ses_eval1 ses_eval2'
  refute_output --partial "rows unread"
}

@test "an opencode session is observed once, and turns final like any other" {
  oc_db
  "$SUBJECT" run >/dev/null
  run "$SUBJECT" run
  assert_success
  assert_equal "$(outcome)" NOOP
  SO_NOW=$((SO_NOW + 8 * 86400)) run "$SUBJECT" run
  assert_success
  assert_equal "$(cat "$SO_OUT"/proj/*.jsonl | jq -rs 'map(select(.session_id == "ses_root")) | last | .final')" true
}

@test "the harness comes from the queue item: claude-lazer on its session, claude with no item, and an opencode item's PR joins" {
  oc_db
  queue_stub
  {
    jq -cn '{slug: "lz", agent: "claude-lazer", sessions: "sess-a"}'
    jq -cn '{slug: "oc", agent: "opencode", sessions: "ses_root", pr: "o/r#11"}'
  } > "$SANDBOX/items.jsonl"
  run "$SUBJECT" run
  assert_success
  assert_equal "$(field a .harness) $(field b .harness)" 'claude-lazer claude'
  assert_equal "$(cat "$SO_OUT"/proj/*.jsonl | jq -rs 'map(select(.session_id == "ses_root")) | last | [.prs[].number] | join(" ")')" '10 11'
}

@test "a Claude session never reads codex or opencode: not from an agent: codex item, an opencode-go item, or a codex stamp an earlier run left" {
  oc_db
  queue_stub
  export SO_HARNESSES="$SANDBOX/harnesses.json"
  jq -n '{harnesses: {"opencode-go": {launcher: "opencode"}, codex: {launcher: "codex"}, "lazer-reserve": {launcher: "claude-lazer"}}}' > "$SO_HARNESSES"
  {
    jq -cn '{slug: "cx", agent: "codex", sessions: "sess-a sess-c"}'
    jq -cn '{slug: "gl", agent: "opencode-go", sessions: "sess-b"}'
    jq -cn '{slug: "lz", agent: "lazer-reserve", sessions: "sess-d"}'
  } > "$SANDBOX/items.jsonl"
  # c: an earlier run stamped codex on it (the 8473b997 shape); the re-observation must not keep it
  mkdir -p "$SO_OUT/proj"
  jq -cn '{session_id: "sess-c", harness: "codex", updated_epoch: 1}' > "$SO_OUT/proj/2026-09.jsonl"
  jq -c 'del(.harness)' "$SO_SESSIONS/proj/sessions.jsonl" > "$SANDBOX/reg" && mv "$SANDBOX/reg" "$SO_SESSIONS/proj/sessions.jsonl"
  run "$SUBJECT" run
  assert_success
  assert_equal "$(field a .harness) $(field b .harness) $(field c .harness)" 'claude claude claude'
  # negative controls: a gateway item still gives its Claude session the gateway harness, and an
  # opencode session's own row keeps opencode
  assert_equal "$(field d .harness)" lazer-reserve
  assert_equal "$(cat "$SO_OUT"/proj/*.jsonl | jq -rs 'map(select(.session_id == "ses_root")) | last | .harness')" opencode
  # with no harness map the launcher is the name itself: a codex item or prior still reads claude
  export SO_HARNESSES="$SANDBOX/no-map.json"
  run "$SUBJECT" run --all
  assert_success
  assert_equal "$(field a .harness) $(field c .harness)" 'claude claude'
  # the same rule over old outcomes rows: backfill gives a codex item's Claude session claude
  jq -cn '{slug: "cx", agent: "codex", sessions: "old-cx"}' > "$SANDBOX/items.jsonl"
  mkdir -p "$SO_OUT/old"
  jq -cn '{session_id: "old-cx", account: "claude"}' > "$SO_OUT/old/2026-11.jsonl"
  run "$SUBJECT" backfill-harness 2026-11
  assert_success
  assert_equal "$(jq -r .harness "$SO_OUT/old/2026-11.jsonl")" claude
}

@test "an opencode session on Lazer direct says so: provider lazer on its row, with its cost" {
  oc_db
  sqlite3 "$SO_OPENCODE_DB" "UPDATE session_v2 SET model = '{\"id\":\"claude-sonnet-5.5\",\"providerID\":\"lazer\"}' WHERE id = 'ses_root'"
  run "$SUBJECT" run
  assert_success
  assert_equal "$(cat "$SO_OUT"/*/*.jsonl | jq -rs 'map(select(.session_id == "ses_root")) | last | "\(.provider) \(.cost_usd)"')" 'lazer 1.75'
  # negative control: a Claude transcript's row has no provider
  assert_equal "$(cat "$SO_OUT"/*/*.jsonl | jq -rs 'map(select(.session_id == "sess-a")) | last | .provider')" null
}

@test "backfill-harness: a month's rows with no harness get the run's rule, nothing else changes, and the old file stays as .bak" {
  queue_stub
  jq -cn '{slug: "lz", agent: "claude-lazer", sessions: "old-lz"}' > "$SANDBOX/items.jsonl"
  mkdir -p "$SO_OUT/proj" "$SO_OUT/_runner" "$SO_OUT/done"
  {
    jq -cn '{session_id: "old-lz", cost_usd: 2.5, harness: null}'
    jq -cn '{session_id: "old-cc", cost_usd: 1.25}'
    jq -cn '{session_id: "new-oc", cost_usd: 3, harness: "opencode"}'
  } > "$SO_OUT/proj/2026-11.jsonl"
  jq -cn '{session_id: "runner", cost_usd: 0.5, runner: true}' > "$SO_OUT/_runner/2026-11.jsonl"
  jq -cn '{session_id: "other-month", cost_usd: 9}' > "$SO_OUT/proj/2026-10.jsonl"
  jq -cn '{session_id: "all-set", harness: "claude"}' > "$SO_OUT/done/2026-11.jsonl"
  before=$(cat "$SO_OUT"/*/2026-11.jsonl | jq -s 'map(.cost_usd // 0) | add')
  run "$SUBJECT" backfill-harness 2026-11
  assert_success
  assert_output 'session-outcomes: 3 row(s) in 2 file(s) given a harness for 2026-11'
  assert_equal "$(jq -r .harness "$SO_OUT/proj/2026-11.jsonl" | paste -sd' ')" 'claude-lazer claude opencode'
  assert_equal "$(jq -r .harness "$SO_OUT/_runner/2026-11.jsonl")" claude
  assert_equal "$(cat "$SO_OUT"/*/2026-11.jsonl | jq -s 'map(.cost_usd // 0) | add')" "$before"
  assert_equal "$(jq -c 'del(.harness)' "$SO_OUT/proj/2026-11.jsonl" | md5sum)" "$(jq -c 'del(.harness)' "$SO_OUT/proj/2026-11.jsonl.bak" | md5sum)"
  # negative controls: another month and a file with every harness set are not touched
  assert_equal "$(jq -c .harness "$SO_OUT/proj/2026-10.jsonl")" null
  [ ! -e "$SO_OUT/done/2026-11.jsonl.bak" ] && [ ! -e "$SO_OUT/proj/2026-10.jsonl.bak" ]
  run "$SUBJECT" backfill-harness 2026-11
  assert_output 'session-outcomes: 0 row(s) in 0 file(s) given a harness for 2026-11'
}

@test "backfill-harness: a row with no session_id still gets claude; a .bak left from an earlier run leaves that file alone" {
  queue_stub
  : > "$SANDBOX/items.jsonl"
  mkdir -p "$SO_OUT/proj" "$SO_OUT/held"
  jq -cn '{cost_usd: 1}' > "$SO_OUT/proj/2026-11.jsonl"
  chmod 600 "$SO_OUT/proj/2026-11.jsonl"
  jq -cn '{session_id: "old", cost_usd: 2}' > "$SO_OUT/held/2026-11.jsonl"
  echo stale > "$SO_OUT/held/2026-11.jsonl.bak"
  run "$SUBJECT" backfill-harness 2026-11
  assert_success
  assert_output --partial 'held/2026-11.jsonl.bak from an earlier backfill is still there'
  assert_output --partial '1 row(s) in 1 file(s)'
  assert_equal "$(jq -r .harness "$SO_OUT/proj/2026-11.jsonl")" claude
  assert_equal "$(stat -c %a "$SO_OUT/proj/2026-11.jsonl")" 600
  [ ! -e "$SO_OUT/proj/2026-11.jsonl.next" ]
  assert_equal "$(jq -c .harness "$SO_OUT/held/2026-11.jsonl")" null
  assert_equal "$(cat "$SO_OUT/held/2026-11.jsonl.bak")" stale
}

@test "backfill-harness: an unreadable queue changes nothing, and a bad month is a usage error" {
  export SO_QUEUE=false
  mkdir -p "$SO_OUT/proj"
  jq -cn '{session_id: "old", cost_usd: 1}' > "$SO_OUT/proj/2026-11.jsonl"
  run "$SUBJECT" backfill-harness 2026-11
  assert_failure 1
  assert_equal "$(jq -c .harness "$SO_OUT/proj/2026-11.jsonl")" null
  run "$SUBJECT" backfill-harness 11
  assert_failure 2
}

@test "a row names every work item whose sessions list it, in ledger order, and none with no item" {
  queue_stub
  {
    jq -cn '{slug: "first", sessions: "sess-a"}'
    jq -cn '{slug: "second", sessions: "sess-old sess-a"}'
  } > "$SANDBOX/items.jsonl"
  run "$SUBJECT" run
  assert_success
  assert_equal "$(field a '.items | join(" ")')" 'first second'
  assert_equal "$(field b '.items | length')" 0
}

@test "a reshaped opencode DB costs its own rows only: Claude sessions still write, and the report says so" {
  oc_db
  sqlite3 "$SO_OPENCODE_DB" 'ALTER TABLE session_v2 DROP COLUMN cost'
  run "$SUBJECT" run
  assert_success
  assert_output --partial 'opencode rows unread'
  assert_equal "$(outcome)" WORKED
  assert_equal "$(lines | wc -l)" 3
}

@test "a codex session gets one line from its rollout: uncached input, its subagent rolled in, its own PR and the queue's" {
  cx_rollouts
  queue_stub
  jq -cn '{slug: "cx", agent: "codex", sessions: "cx-root", pr: "o/r#13"}' > "$SANDBOX/items.jsonl"
  run "$SUBJECT" run
  assert_success
  assert_equal "$(cat "$SO_OUT"/proj/*.jsonl | jq -rs '[.[].session_id | select(startswith("cx-"))] | join(" ")')" cx-root
  r() { cat "$SO_OUT"/proj/*.jsonl | jq -rs "map(select(.session_id == \"cx-root\")) | last | $1"; }
  assert_equal "$(r '[.harness, .project, .title, .updated_epoch, .duration_s, .tokens_total, .edits] | join(" ")')" "codex proj fix the menu $STOP 600 135 1"
  assert_equal "$(r '.cost_usd')" null
  assert_equal "$(r '[.prs[].number] | join(" ")')" '12 13'
  assert_equal "$(r '.models | join(" ")')" 'gpt-6-luna gpt-6.1-sol'
}

@test "a codex session in a repo the registry does not know files under _unscoped, never a stray key the doctor fails" {
  cx_rollouts
  real_resolver qmk_firmware
  local t0
  t0=$(date -u -d "@$((STOP - 60))" +%Y-%m-%dT%H:%M:%S.000Z)
  jq -cn --arg t0 "$t0" --arg cwd "$SANDBOX/w/qmk_firmware" '
    {timestamp: $t0, type: "session_meta", payload: {id: "cx-stray", cwd: $cwd, originator: "codex_exec", source: "exec"}},
    {timestamp: $t0, type: "event_msg", payload: {type: "user_message", message: "trackball speed"}}
  ' > "$SO_CODEX_SESSIONS/2026/10/19/rollout-2026-10-19T00-02-00-cx-stray.jsonl"
  queue_stub
  run "$SUBJECT" run
  assert_success
  [ ! -e "$SO_OUT/qmk_firmware" ]
  assert_equal "$(cat "$SO_OUT"/_unscoped/*.jsonl | jq -rs 'map(.session_id) | join(" ")')" cx-stray
  assert_equal "$(cat "$SO_OUT"/proj/*.jsonl | jq -rs '[.[].session_id | select(startswith("cx-"))] | join(" ")')" cx-root
  # the next run reads the _unscoped line as seen and writes nothing more
  run "$SUBJECT" run
  assert_success
  assert_equal "$(cat "$SO_OUT"/_unscoped/*.jsonl | grep -c .)" 1
}

@test "a codex item-format row carries the Claude row's facts: errors, counts, durations, peak context, effort, account, title" {
  cx_item_rollouts
  queue_stub
  run "$SUBJECT" run
  assert_success
  r() { cat "$SO_OUT"/proj/*.jsonl | jq -rs "map(select(.session_id == \"cx-item\")) | last | $1"; }
  assert_equal "$(r '[.title, .effort, .error, .account, .transcript, .edits] | join("|")')" 'fix the menu #size/s|high|usage_limit_exceeded|.codex|true|3'
  assert_equal "$(r '.hard_errors | [.api_error, .denied, .tool_errors] | tostring')" '[1,null,2]'
  assert_equal "$(r '.activity | [.tool_calls, .test_runs, .test_failures, .ci_polls, .api_messages, .tokens] | tostring')" '[8,3,2,1,2,255]'
  assert_equal "$(r '[.delivery.peak_context, .time_use.work_min, .time_use.test_min] | tostring')" '[900,10,null]'
  assert_equal "$(r '[.prs[].number] | tostring')" '[12]'
  assert_equal "$(r '[.activity.tokens_after_last_edit, .activity.compactions, .corrections] | tostring')" '[null,null,null]'
}

@test "a codex row from the older format has null for what it lacks: no exit codes, no effort, no response ids; edits from patches" {
  cx_rollouts
  queue_stub
  run "$SUBJECT" run
  assert_success
  r() { cat "$SO_OUT"/proj/*.jsonl | jq -rs "map(select(.session_id == \"cx-root\")) | last | $1"; }
  assert_equal "$(r '.hard_errors | [.api_error, .denied, .tool_errors] | tostring')" '[0,null,null]'
  assert_equal "$(r '.activity | [.tool_calls, .test_failures, .api_messages] | tostring')" '[3,null,null]'
  assert_equal "$(r '[.effort, .error, .delivery.peak_context, .edits] | tostring')" '[null,null,null,1]'
}

@test "a codex row that edited only through shell carries null edits, not 0; one with an apply_patch counts it" {
  cx_rollouts
  local d="$SO_CODEX_SESSIONS/2026/10/19" t0
  t0=$(date -u -d "@$((STOP - 600))" +%Y-%m-%dT%H:%M:%S.000Z)
  jq -cn --arg t0 "$t0" '
    {timestamp: $t0, type: "session_meta", payload: {id: "cx-shell", cwd: "/w/proj", originator: "codex_exec", source: "exec"}},
    {timestamp: $t0, type: "turn_context", payload: {model: "gpt-6.1-sol"}},
    {timestamp: $t0, type: "response_item", payload: {type: "function_call", name: "exec_command", call_id: "c1", arguments: ({cmd: "python3 - <<EOF\nopen(\"a\", \"w\").write(\"x\")\nEOF"} | tojson)}},
    {timestamp: $t0, type: "event_msg", payload: {type: "token_count", info: {total_token_usage: {input_tokens: 10, cached_input_tokens: 0, output_tokens: 5}}}}
  ' > "$d/rollout-2026-10-19T00-02-00-cx-shell.jsonl"
  queue_stub
  run "$SUBJECT" run
  assert_success
  r() { cat "$SO_OUT"/proj/*.jsonl | jq -rs "map(select(.session_id == \"$1\")) | last | $2"; }
  assert_equal "$(r cx-shell '.edits | tostring')" 'null'
  assert_equal "$(r cx-root '.edits | tostring')" '1'
}

@test "a codex session is priced from the config table: uncached, cached and output tokens, its subagent's model apart" {
  cx_rollouts
  cx_prices
  queue_stub
  run "$SUBJECT" run
  assert_success
  r() { cat "$SO_OUT"/proj/*.jsonl | jq -rs "map(select(.session_id == \"cx-root\")) | last | $1"; }
  assert_equal "$(r '.cost_usd')" 0.0011
  assert_equal "$(r '.cost_by_model | to_entries | sort_by(.key) | map("\(.key)=\(.value)") | join(" ")')" 'gpt-6-luna=0.00004 gpt-6.1-sol=0.00106'
}

@test "a codex session with any model the table does not price has no cost, not a partial one" {
  cx_rollouts
  cx_prices
  jq 'del(.harnesses.codex.prices["gpt-6-luna"])' "$SO_HARNESSES" > "$SANDBOX/h2.json" && mv "$SANDBOX/h2.json" "$SO_HARNESSES"
  queue_stub
  run "$SUBJECT" run
  assert_success
  assert_equal "$(cat "$SO_OUT"/proj/*.jsonl | jq -rs 'map(select(.session_id == "cx-root")) | last | [.cost_usd, .cost_by_model] | tostring')" '[null,null]'
}

@test "a codex price entry missing a rate, a bad price file and a multi-model rollout cost nothing and drop no row" {
  cx_rollouts
  cx_prices
  queue_stub
  cx_cost() { cat "$SO_OUT"/proj/*.jsonl | jq -rs 'map(select(.session_id == "cx-root")) | last | [.cost_usd, .cost_src] | tostring'; }
  run "$SUBJECT" run --all
  assert_success
  assert_equal "$(cx_cost)" '[0.0011,"price"]'
  jq 'del(.harnesses.codex.prices["gpt-6-luna"].cached_input)' "$SO_HARNESSES" > "$SANDBOX/h2.json" && mv "$SANDBOX/h2.json" "$SO_HARNESSES"
  run "$SUBJECT" run --all
  assert_success
  assert_equal "$(cx_cost)" '[null,null]'
  printf '{not json\n' > "$SO_HARNESSES"
  run "$SUBJECT" run --all
  assert_success
  assert_equal "$(cat "$SO_OUT"/proj/*.jsonl | jq -rs '[.[].session_id | select(startswith("cx-"))] | unique | join(" ")')" cx-root
  assert_equal "$(cx_cost)" '[null,null]'
  cx_prices
  jq -c 'select(.type == "turn_context") |= (.payload.model = "gpt-6-luna")' "$SO_CODEX_SESSIONS"/2026/10/19/rollout-*-cx-root.jsonl > "$SANDBOX/r.jsonl"
  jq -cn --arg t "$(jq -r '.timestamp' "$SANDBOX/r.jsonl" | head -1)" '{timestamp: $t, type: "turn_context", payload: {model: "gpt-6.1-sol"}}' >> "$SANDBOX/r.jsonl"
  mv "$SANDBOX/r.jsonl" "$SO_CODEX_SESSIONS"/2026/10/19/rollout-2026-10-19T00-00-00-cx-root.jsonl
  run "$SUBJECT" run --all
  assert_success
  assert_equal "$(cx_cost)" '[null,null]'
}

@test "two sessions with no transcript side by side still let every PR get its state" {
  cx_rollouts
  jq -cn --arg t0 "$(date -u -d "@$STOP" +%Y-%m-%dT%H:%M:%S.000Z)" '
    {timestamp: $t0, type: "session_meta", payload: {id: "cx-two", cwd: "/w/proj", source: "exec"}}
  ' > "$SO_CODEX_SESSIONS/2026/10/19/rollout-2026-10-19T00-03-00-cx-two.jsonl"
  run "$SUBJECT" run
  assert_success
  refute_output --partial 'parse error'
  assert_equal "$(cat "$SO_OUT"/proj/*.jsonl | jq -rs 'map(select(.session_id == "cx-root")) | last | .prs[0] | "\(.number) \(.state)"')" '12 MERGED'
}

@test "an unreadable codex rollout costs its own line only, and the rest still write" {
  cx_rollouts
  printf '{not json\n' > "$SO_CODEX_SESSIONS/2026/10/19/rollout-2026-10-19T00-02-00-bad.jsonl"
  run "$SUBJECT" run
  assert_success
  assert_equal "$(cat "$SO_OUT"/proj/*.jsonl | jq -rs '[.[].session_id | select(startswith("cx-"))] | join(" ")')" cx-root
}

@test "gateway spend lands on the item by its tag and UTC dates, beside cost_usd; the key stays off the command line" {
  gw_ready
  run "$SUBJECT" run
  assert_success
  grep -qx 'set oc gateway_cost_usd=3.1416' "$SANDBOX/sets.log" || fail "no gateway cost: $(cat "$SANDBOX/sets.log")"
  grep -q '^set oc cost_usd=' "$SANDBOX/sets.log" || fail "cost_usd did not write"
  ! grep -q 'plain gateway\|queued gateway' "$SANDBOX/sets.log" || fail "wrote a gateway cost on a claude or unstarted item"
  grep -q 'tags=queue:oc&start_date=2026-10-18&end_date=2026-10-20' "$SANDBOX/gw.log" || fail "wrong query: $(cat "$SANDBOX/gw.log")"
  ! grep -q sk-read "$SANDBOX/gw.log" || fail "key on the command line"
  grep -q 'Bearer sk-read' "$SANDBOX/gw.stdin" || fail "key not handed over"
}

@test "gateway cost does not wait on a new session: the NOOP path writes it too" {
  gw_ready
  "$SUBJECT" run >/dev/null
  : > "$SANDBOX/sets.log"
  echo '{"metadata":{"total_spend":4,"total_api_requests":13}}' > "$SANDBOX/gw.json"
  run "$SUBJECT" run
  assert_success
  assert_equal "$(outcome)" NOOP
  assert_equal "$(cat "$SANDBOX/sets.log")" 'set oc gateway_cost_usd=4'
}

@test "a failed gateway read leaves the field unset, never 0, and cost_usd still writes; so does a tag with no requests" {
  gw_ready
  printf '#!/usr/bin/env bash\nexit 22\n' > "$SANDBOX/bin/curl-gw"
  run "$SUBJECT" run
  assert_success
  ! grep -q gateway_cost_usd "$SANDBOX/sets.log" || fail "a failed read wrote a cost"
  grep -q '^set oc cost_usd=' "$SANDBOX/sets.log" || fail "cost_usd did not write"
  assert_equal "$(outcome)" WORKED
  gw_ready
  : > "$SANDBOX/sets.log"
  echo '{"metadata":{"total_spend":0,"total_api_requests":0}}' > "$SANDBOX/gw.json"
  SO_NOW=$((SO_NOW + 60)) run "$SUBJECT" run
  assert_success
  ! grep -q gateway_cost_usd "$SANDBOX/sets.log" || fail "a tag with no requests wrote \$0"
}

@test "a transcript another fleet host wrote is read on that host; one asleep holds its session, one cut off by the timeout keeps what it read; one off the roster stays unread (P2 ar-5419)" {
  # NEGATIVE CONTROL: before this a workstation session observed on the lease holder had no local copy
  # of its transcript, so its line read transcript:false with no PRs (1,080 of about 3,960 rows in 48h).
  remote_fixture
  run "$SUBJECT" run
  assert_success
  grep -qx "w1 timeout 300 agentctl-session-outcomes transcript-reads 1" "$SANDBOX/host.calls"
  assert_equal "$(head -n1 "$SANDBOX/w1.stdin" | jq -c 'keys')" '["sigs"]'
  assert_equal "$(field r '[.transcript, ([.prs[].number] | join(","))] | join(" ")')" 'true 11'
  assert_equal "$(field s .session_id) $(field v .session_id)" 'null null'
  assert_equal "$(field u '[.transcript, ([.prs[].number] | join(","))] | join(" ")')" 'true 11'
  assert_equal "$(field t '[.transcript, (.prs | length)] | join(" ")')" 'false 0'
  assert_output --partial "w2 transcripts unread (rc 255): ssh: connect to host w2"
  assert_output --partial "w3 transcripts unread (rc 124): , 1 read, 1 session(s) held for the next run"
  assert_output --partial "1 transcript(s) on w9, a host the roster does not list, unread"
  assert_output --partial "cloud sessions unread"
  assert_equal "$(field a '[.transcript, ([.prs[].number] | join(","))] | join(" ")')" 'true 10'
  # w2 wakes, and w3's held session is the first it reads: both are written on the next run.
  touch "$SANDBOX/w2.awake"
  run "$SUBJECT" run
  assert_success
  assert_equal "$(field s '[.transcript, ([.prs[].number] | join(","))] | join(" ")')" 'true 10'
  assert_equal "$(field v '[.transcript, ([.prs[].number] | join(","))] | join(" ")')" 'true 10'
  refute_output --partial "w2 transcripts unread"
}

@test "with the fleet roster unread, another host's sessions are held, never written transcript:false (P2 ar-5419)" {
  remote_fixture
  printf '#!/bin/sh\necho "fleet-hosts: inventory unreadable" >&2\nexit 1\n' > "$SANDBOX/bin/roster-stub"
  run "$SUBJECT" run
  assert_success
  assert_output --partial "fleet roster unread (fleet-hosts: inventory unreadable "
  assert_equal "$(field r .session_id) $(field t .session_id)" 'null null'
  [ ! -e "$SANDBOX/host.calls" ] || ! grep -q transcript-reads "$SANDBOX/host.calls"
}

# remote_fixture: sessions r (w1), s (w2, asleep until $SANDBOX/w2.awake), u and v (w3, whose read prints one
# line and times out), t (w9, off the roster). The host stub runs transcript-reads here, each /on-<host>/ path
# read from $SANDBOX/<host>/; the roster stub lists w1 w2 w3.
remote_fixture() {
  mkdir -p "$SANDBOX/w1" "$SANDBOX/w2" "$SANDBOX/w3"
  cp "$TR/b.jsonl" "$SANDBOX/w1/r.jsonl"; cp "$TR/a.jsonl" "$SANDBOX/w2/s.jsonl"
  cp "$TR/b.jsonl" "$SANDBOX/w3/u.jsonl"; cp "$TR/a.jsonl" "$SANDBOX/w3/v.jsonl"
  for s in r:w1 s:w2 u:w3 v:w3 t:w9; do
    jq -cn --arg s "${s%:*}" --arg h "${s#*:}" --argjson u "$STOP" \
      '{session_id: ("sess-" + $s), project: "proj", transcript: ("/on-" + $h + "/" + $s + ".jsonl"), host: $h,
        title: ("title " + $s), updated: $u, edits: 1, cost_usd: 1, tokens: {total: 100}}'
  done >> "$SO_SESSIONS/proj/sessions.jsonl"
  printf '#!/bin/sh\nprintf "w1\\nw2\\nw3\\n"\n' > "$SANDBOX/bin/roster-stub"
  cat > "$SANDBOX/bin/host-stub" <<STUB
#!/usr/bin/env bash
echo "\$* \${FLEET_SSH_STDIN:-}" >> "$SANDBOX/host.calls"
[ "\$1" = w1 ] || [ "\$1" = w3 ] || [ -e "$SANDBOX/\$1.awake" ] || { echo "ssh: connect to host \$1: No route to host" >&2; exit 255; }
[ "\$4" != headless-rows ] || exit 0
[ "\$2 \$4 \$5" = "timeout agentctl-session-outcomes transcript-reads" ] || exit 9
tee "$SANDBOX/\$1.stdin" | sed "s|/on-\$1/|$SANDBOX/\$1/|" | "$SUBJECT" transcript-reads > "$SANDBOX/\$1.out"
[ "\$1" != w3 ] || { head -n1 "$SANDBOX/w3.out"; exit 124; }
cat "$SANDBOX/\$1.out"
STUB
  chmod +x "$SANDBOX/bin/host-stub" "$SANDBOX/bin/roster-stub"
  export SO_WORKER_RUN=host-stub SO_WORKERS=roster-stub
}

#!/usr/bin/env bats
# agent-usage fleet-cost: billed sessions keep their bill, the rest are priced at rates fitted to the
# billed ones, and a model the fit cannot price is named and never $0. Prometheus is a stub.

setup() {
  load '../vendor/bats-support/load'
  load '../vendor/bats-assert/load'
  load '../helpers/sandbox'
  load '../helpers/prom_lib_curl'
  sandbox_init basic
  prom_lib_curl
  export BURN_PEERS=true
  export AU="$REPO_ROOT/.local/bin/agent-usage"
  export PROJECTS_ROOT="$HOME/.claude/projects" SESS_ROOT="$HOME/sess" OUTCOMES_ROOT="$HOME/outcomes" AGENT_QUEUE_DIR="$HOME/queue"
  export FLEET_SHEPHERD_DIR="$HOME/shepherd" AGENTCTL_STATE_DIR="$HOME/state" PROM_LIB="$HOME/prom-stub.sh" FIX="$HOME/fix" TOKENS_DIR="$HOME/token-usage"
  mkdir -p "$TOKENS_DIR" "$PROJECTS_ROOT/-p" "$SESS_ROOT" "$OUTCOMES_ROOT/p" "$AGENT_QUEUE_DIR" "$FLEET_SHEPHERD_DIR" "$AGENTCTL_STATE_DIR" "$FIX"
  NOW=$(date +%s); export NOW
  printf 'pass1\n' | sed 's/^/1\t/' > "$FLEET_SHEPHERD_DIR/passes.tsv"
  cat > "$PROM_LIB" <<'STUB'
prom_q() {
  local f
  case "$1" in
    *prometheus_tsdb_lowest_timestamp_seconds*) f=history ;;
    *"by (model)"*litellm_spend_metric_total*) f=gw-models ;;
    *litellm_spend_metric_total*) f=gw ;;
    *USD_total*offset*) f=before ;;
    *agentctl_runner*USD_total*) f=window ;;
    *USD_total*) f=fit-cost ;;
    *token_usage*) f=fit-tok ;;
  esac
  printf '{"status":"success","data":{"result":%s}}' "$(cat "$FIX/$f")"
}
STUB
  # Opus billed at 4/20/0.2/8 per Mtok over mixed sessions; noisy is a model whose bills fit nothing.
  python3 - <<'PY'
import json, os, random
fix = os.environ["FIX"]
random.seed(7)
cost, tok = [], []
def add(sid, model, t, usd):
    cost.append({"metric": {"session_id": sid, "model": model}, "value": [0, str(usd)]})
    for k, v in zip(("input", "output", "cacheRead", "cacheCreation"), t):
        tok.append({"metric": {"session_id": sid, "model": model, "type": k}, "value": [0, str(v)]})
for i in range(12):
    t = [random.randint(1, 9) * 10**5, random.randint(1, 9) * 10**5, random.randint(1, 9) * 10**7, random.randint(1, 9) * 10**6]
    add(f"o{i}", "claude-opus-5-5", t, sum(r * v / 1e6 for r, v in zip((4, 20, 0.2, 8), t)))
for i in range(12):
    t = [10**6, 10**6, 10**7, 10**6]
    add(f"n{i}", "claude-noisy-1", [v * random.randint(1, 9) for v in t], random.uniform(1, 200))
for i in range(2):
    add(f"f{i}", "claude-few-1", [10**5] * 4, 1.0)
json.dump(cost, open(f"{fix}/fit-cost", "w"))
json.dump(tok, open(f"{fix}/fit-tok", "w"))
w = [{"metric": {"session_id": "billed", "model": "claude-opus-5-5", "agentctl_runner": "dream"}, "value": [0, "11"]},
     {"metric": {"session_id": "ghost", "model": "claude-opus-5-5"}, "value": [0, "2"]}]
json.dump(w, open(f"{fix}/window", "w"))
json.dump([{"metric": {"session_id": "billed", "model": "claude-opus-5-5"}, "value": [0, "1"]}], open(f"{fix}/before", "w"))
json.dump([{"metric": {}, "value": [0, "5.5"]}], open(f"{fix}/gw", "w"))
json.dump([{"metric": {"model": "gw-sonnet"}, "value": [0, "9"]}], open(f"{fix}/gw-models", "w"))
json.dump([{"metric": {}, "value": [0, "0"]}], open(f"{fix}/history", "w"))   # every window inside Prometheus's history
PY
}

turn() { # SID MODEL INPUT OUTPUT CACHE_WRITE CACHE_READ
  jq -cn --arg s "$1" --arg m "$2" --argjson i "$3" --argjson o "$4" --argjson w "$5" --argjson r "$6" --arg t "$(date -u -d "@$((NOW - 600))" +%FT%TZ)" \
    '{type:"assistant",timestamp:$t,sessionId:$s,cwd:"/p",entrypoint:($ENV.ENTRY // "cli"),message:{id:($s+$m),model:$m,usage:{input_tokens:$i,output_tokens:$o,cache_creation_input_tokens:$w,cache_read_input_tokens:$r}}}' \
    >> "$PROJECTS_ROOT/-p/$1.jsonl"
}
cost() { "$AU" fleet-cost --json | jq -c "$1 | walk(if type == \"number\" then . + 0 else . end)"; }

@test "a fit recovers the billed rates and scores them on sessions it did not see" {
  turn unbilled claude-opus-5-5 1000 1000 1000 1000
  run cost '.rates["claude-opus-5-5"] | [.input, .output, .cache_read, .cache_write, .sessions, (.fit_error_pct < 5)]'
  assert_success
  assert_output '[4,20,0.2,8,12,true]'
}

@test "an unbilled session is priced from its tokens; a billed one keeps its bill less what came before the window" {
  turn unbilled claude-opus-5-5 1000000 1000000 0 0
  turn billed claude-opus-5-5 1 1 1 1
  run cost '[.total.claude_measured, .by_model["claude-opus-5-5"].measured, .by_model["claude-opus-5-5"].estimated, .coverage.sessions_estimated]'
  assert_success
  assert_output '[12,12,24,1]'
}

@test "a model the fit cannot price is named with why and adds no dollars" {
  turn few claude-few-1 1000000 1000000 0 0
  turn noisy claude-noisy-1 1000000 1000000 0 0
  turn never claude-never-1 1000000 1000000 0 0
  run cost '[.total.estimated, (.unpriced | to_entries | map([.key, .value.why]) | sort), (.rates | has("claude-noisy-1"))]'
  assert_success
  assert_output '[0,[["claude-few-1","too few priced tokens"],["claude-never-1","no billed sessions"],["claude-noisy-1","the fit missed its held-out sessions"]],false]'
}

@test "a model with no fit in the window is priced at its newest snapshot rate, which says the day; a fitted one ignores it" {
  echo '{"fleet_cost":{"rates":{"claude-few-1":{"input":1,"output":5,"cache_read":0,"cache_write":0},"claude-opus-5-5":{"input":99,"output":99,"cache_read":99,"cache_write":99}}}}' > "$TOKENS_DIR/2026-11-05.json"
  echo '{"fleet_cost":{"rates":{"claude-few-1":{"input":2,"output":10,"cache_read":0,"cache_write":0,"from":"2026-11-01"}}}}' > "$TOKENS_DIR/2026-11-06.json"
  echo 'not json' > "$TOKENS_DIR/2026-11-07.json"
  turn few claude-few-1 1000000 1000000 0 0
  turn unbilled claude-opus-5-5 1000000 1000000 0 0
  run cost '[.by_model["claude-few-1"].estimated, .by_model["claude-opus-5-5"].estimated, .rates_from, (.unpriced | has("claude-few-1"))]'
  assert_success
  assert_output '[12,24,{"claude-few-1":"2026-11-01"},false]'
}

@test "a fit tried and rejected is not overridden by a carried rate, and a snapshot of the wrong shape is skipped" {
  echo '{"fleet_cost":{"rates":{"claude-noisy-1":{"input":1,"output":5,"cache_read":0,"cache_write":0}}}}' > "$TOKENS_DIR/2026-11-05.json"
  echo '{"fleet_cost":{"rates":[1,2]}}' > "$TOKENS_DIR/2026-11-06.json"
  echo '{"fleet_cost":{"rates":{"claude-few-1":null,"claude-never-1":"x"}}}' > "$TOKENS_DIR/2026-11-07.json"
  turn noisy claude-noisy-1 1000000 1000000 0 0
  turn never claude-never-1 1000000 1000000 0 0
  run cost '[.total.estimated, .rates_from, (.unpriced | keys)]'
  assert_success
  assert_output '[0,{},["claude-never-1","claude-noisy-1"]]'
}

@test "the gateway's own model names are its metered dollars, not an estimate" {
  turn lazer gw-sonnet 1000000 1000000 0 0
  run cost '[.other_harness.gateway.usd, .other_harness.gateway.sessions, .total.estimated, (.unpriced | length)]'
  assert_success
  assert_output '[5.5,1,0,0]'
}

@test "shepherd and every runner are their own rows; a session with no transcript still counts by its bill" {
  turn pass1 claude-opus-5-5 1000000 0 0 0
  ENTRY=sdk-cli turn billed claude-opus-5-5 1 1 1 1
  printf '{"session_id":"billed","agent":"dream","account":"/h/.claude-bnb"}\n' > "$AGENTCTL_STATE_DIR/calls.jsonl"
  run cost '[.by_runner.shepherd.usd, .by_runner.dream.measured, .by_account["claude-bnb"].measured, .by_origin.interactive.measured]'
  assert_success
  assert_output '[4,10,10,2]'
  # a rotation takes the call out of the live log, and the session keeps its runner and account
  gzip -c "$AGENTCTL_STATE_DIR/calls.jsonl" > "$AGENTCTL_STATE_DIR/calls.jsonl.1.gz"
  : > "$AGENTCTL_STATE_DIR/calls.jsonl"
  run cost '[.by_runner.dream.measured, .by_account["claude-bnb"].measured]'
  assert_output '[10,10]'
}

@test "billed sessions costing more than their transcripts sets the helper line on the unbilled ones, with its range" {
  turn billed claude-opus-5-5 2000000 0 0 0   # priced $8, billed $10: 25% the transcript never saw
  turn unbilled claude-opus-5-5 1000000 0 0 0
  run cost '[.total.helper_usd, .total.helper_range, .total.estimated]'
  assert_success
  assert_output '[1,[0,1],5]'
}

@test "billed sessions costing less than their transcripts leave no helper line and no negative range" {
  turn billed claude-opus-5-5 3000000 0 0 0   # priced $12, billed $10
  turn unbilled claude-opus-5-5 1000000 0 0 0
  run cost '[.total.helper_usd, .total.helper_range, .total.estimated]'
  assert_success
  assert_output '[0,[0,0],4]'
}

@test "a session on the gateway is its metered line only, and a later row for a session replaces an earlier one" {
  { printf '{"session_id":"g","harness":"opencode","provider":"litellm","updated_epoch":%s,"cost_usd":40}\n' "$NOW"
    printf '{"session_id":"o","harness":"opencode-go","provider":"go","updated_epoch":%s,"cost_usd":40}\n' "$NOW"
    printf '{"session_id":"l","harness":"claude-lazer","updated_epoch":%s,"cost_usd":40}\n' "$NOW"
    printf '{"session_id":"x","harness":"codex","updated_epoch":%s,"cost_usd":9,"cost_src":"price"}\n' "$NOW"
    printf '{"session_id":"x","harness":"codex","updated_epoch":%s,"cost_usd":1,"cost_src":"price"}\n' "$((NOW - 60))"
  } > "$OUTCOMES_ROOT/p/2026.jsonl"
  run cost '[.other_harness.codex.usd, (.other_harness | keys)]'
  assert_output '[9,["codex","gateway"]]'
}

@test "a session with two runner labels loses what came before once and keeps the label it has" {
  jq -c '. + [{metric: {session_id: "billed", model: "claude-opus-5-5"}, value: [0, "3"]}]' "$FIX/window" > "$FIX/w" && mv "$FIX/w" "$FIX/window"
  run cost '[.total.claude_measured, .by_runner.dream.measured]'
  assert_output '[15,13]'
}

@test "a token type no billed session had makes the model unpriced, never $0 for that type" {
  python3 - <<'PY'
import json, os, random
fix = os.environ["FIX"]
random.seed(9)
cost, tok = [], []
for i in range(12):
    t = [random.randint(1, 9) * 10**6, random.randint(1, 9) * 10**6, random.randint(1, 9) * 10**7, 0]
    cost.append({"metric": {"session_id": f"z{i}", "model": "claude-nocw-1"}, "value": [0, str(sum(r * v / 1e6 for r, v in zip((4, 20, 0.2), t)))]})
    for k, v in zip(("input", "output", "cacheRead", "cacheCreation"), t):
        tok.append({"metric": {"session_id": f"z{i}", "model": "claude-nocw-1", "type": k}, "value": [0, str(v)]})
json.dump(cost, open(f"{fix}/fit-cost", "w"))
json.dump(tok, open(f"{fix}/fit-tok", "w"))
PY
  turn u claude-nocw-1 0 0 1000000 0
  run cost '[.total.estimated, .unpriced["claude-nocw-1"].why]'
  assert_output '[0,"no billed cache_write tokens to fit"]'
}

@test "Codex is tagged by its price source and a Prometheus failure writes nothing" {
  printf '{"session_id":"x","harness":"codex","updated_epoch":%s,"cost_usd":3.5,"cost_src":"price"}\n{"session_id":"y","harness":"codex","updated_epoch":%s,"cost_usd":null}\n' "$NOW" "$NOW" > "$OUTCOMES_ROOT/p/2026-11.jsonl"
  run cost '.other_harness.codex'
  assert_output '{"usd":3.5,"sessions":2,"priced":1,"source":"price"}'
  # a price table is an estimate; only the gateway's dollars are metered
  run cost '[.total.measured, .total.estimated]'
  assert_output '[17.5,3.5]'
  # API cash is the gateway's metered line; the Codex plan's priced work is subscription burn
  run cost '[.total.cash == .other_harness.gateway.usd, .total.cash > 0, .total.burn - .total.claude_measured, .total.cash + .total.burn == .total.usd]'
  assert_output '[true,true,3.5,true]'
  run "$AU" fleet-cost
  assert_output --regexp 'about \$[0-9]+ \(API cash \$[0-9]+, subscription burn \$[0-9]+; \$18 measured, \$4 estimated\)'
  echo 'prom_q() { return 1; }' > "$PROM_LIB"
  run "$AU" fleet-cost --json
  assert_failure
  refute_output --partial '"total"'
}

@test "every priced session is a row, dearest first, summing to the total less the gateway, helper and id-less lines" {
  turn unbilled claude-opus-5-5 1000000 1000000 0 0
  ENTRY=sdk-cli turn billed claude-opus-5-5 1 1 1 1
  printf '{"session_id":"x","harness":"codex","updated_epoch":%s,"cost_usd":9,"cost_src":"price","project":"p","title":"t"}\n' "$NOW" > "$OUTCOMES_ROOT/p/2026.jsonl"
  printf '{"session_id":"billed","agent":"dream","account":"/h/.claude-bnb"}\n' > "$AGENTCTL_STATE_DIR/calls.jsonl"
  printf '{"session_id":"","harness":"codex","updated_epoch":%s,"cost_usd":3}\n' "$NOW" >> "$OUTCOMES_ROOT/p/2026.jsonl"
  run cost '[[.by_session[] | [.sid, .usd, .measured, .harness]], (([.by_session[].usd] | add) + .other_harness.gateway.usd + .total.helper_usd + 3 == .total.usd)]'   # the $3 with no session id counts, with no row
  assert_success
  assert_output '[[["unbilled",24,0,"claude"],["billed",10,10,"claude"],["x",9,0,"codex"],["ghost",2,2,"claude"]],true]'
  run cost '[.by_session[] | select(.sid == "billed" or .sid == "x") | [.origin, .agent, .account, .project, .title]]'
  assert_output '[["runner","dream","claude-bnb",null,null],["interactive",null,null,"p","t"]]'
  # by_project groups the same rows, and total.unattributed is what no row carries: gateway, helper, the $3 line
  run cost '[(.by_project | map_values([.usd, .sessions, .tokens])), .total.sessions, (.total.unattributed * 100 | round) == ((.other_harness.gateway.usd + .total.helper_usd + 3) * 100 | round)]'
  assert_output '[{"?":[36,3,2000004],"p":[9,1,0]},4,true]'
}

@test "a session that cost nothing has no row, never a \$0 one" {
  turn free claude-noisy-1 1000 1000 0 0   # an unpriced model: tokens, no dollars
  run cost '[.by_session[] | .sid] | index("free")'
  assert_success
  assert_output 'null'
}

@test "a session row carries its dollars by model and its tokens; an outcomes row books its split, else its models joined" {
  turn unbilled claude-opus-5-5 1000000 1000000 0 0
  turn billed claude-opus-5-5 1 1 1 1
  printf '{"session_id":"x","harness":"codex","updated_epoch":%s,"cost_usd":9,"models":["gpt-5.4","<synthetic>"],"tokens_total":70}\n{"session_id":"z","harness":"codex","updated_epoch":%s,"cost_usd":4,"models":["gpt-5.4","gpt-5.4-mini"],"cost_by_model":{"gpt-5.4":3,"gpt-5.4-mini":1,"<synthetic>":2}}\n{"session_id":"j","harness":"codex","updated_epoch":%s,"cost_usd":5,"models":["gpt-5.4-mini","gpt-5.4"]}\n' "$NOW" "$NOW" "$NOW" > "$OUTCOMES_ROOT/p/2026.jsonl"
  run cost '[.by_session[] | select(.sid != "ghost") | [.sid, .models, .tokens]] | sort_by(.[0])'
  assert_success
  assert_output '[["billed",{"claude-opus-5-5":10},4],["j",{"gpt-5.4+gpt-5.4-mini":5},null],["unbilled",{"claude-opus-5-5":24},2000000],["x",{"gpt-5.4":9},70],["z",{"gpt-5.4":3,"gpt-5.4-mini":1},null]]'
}

@test "an opencode row names its provider, and a session with tokens and no price is listed unpriced, never a \$0 row" {
  { printf '{"session_id":"lz","harness":"opencode","provider":"lazer","updated_epoch":%s,"cost_usd":1.5,"tokens_total":90}\n' "$NOW"
    printf '{"session_id":"lz0","harness":"opencode","provider":"lazer","updated_epoch":%s,"cost_usd":0,"tokens_total":800}\n' "$NOW"
    printf '{"session_id":"probe","harness":"opencode","provider":"lazer","updated_epoch":%s,"cost_usd":0,"tokens_total":0}\n' "$NOW"
    printf '{"session_id":"cx","harness":"codex","updated_epoch":%s,"cost_usd":null,"tokens_total":50}\n' "$NOW"
  } > "$OUTCOMES_ROOT/p/2026-11.jsonl"
  run cost '[[.by_session[] | select(.harness != "claude") | [.sid, .provider]], .unpriced_sessions]'
  assert_success
  assert_output '[[["lz","lazer"]],[{"sid":"cx","harness":"codex","provider":null,"tokens":50},{"sid":"lz0","harness":"opencode","provider":"lazer","tokens":800}]]'
  # negative control: a Claude row names no provider
  run cost '[.by_session[] | select(.harness == "claude") | has("provider")] | any'
  assert_output 'false'
}

@test "a non-Claude session books what it spent in the window, its newest total less its newest total before it" {
  local old=$((NOW - 3 * 86400)) mid=$((NOW - 2 * 86400))
  { printf '{"session_id":"multi","harness":"opencode","provider":"lazer","updated_epoch":%s,"cost_usd":1.0,"tokens_total":10}\n' "$old"
    printf '{"session_id":"multi","harness":"opencode","provider":"lazer","updated_epoch":%s,"cost_usd":1.5,"tokens_total":20}\n' "$mid"
    printf '{"session_id":"multi","harness":"opencode","provider":"lazer","updated_epoch":%s,"cost_usd":1.75,"tokens_total":30,"cost_by_model":{"m1":1.25,"m2":0.5}}\n' "$NOW"
    printf '{"session_id":"idle","harness":"opencode","provider":"lazer","updated_epoch":%s,"cost_usd":2.0,"tokens_total":10}\n' "$old"
    printf '{"session_id":"idle","harness":"opencode","provider":"lazer","updated_epoch":%s,"cost_usd":2.0,"tokens_total":10}\n' "$NOW"
    printf '{"session_id":"fresh","harness":"opencode","provider":"lazer","updated_epoch":%s,"cost_usd":0.5,"tokens_total":10}\n' "$NOW"
    printf '{"session_id":"flip","harness":"opencode","provider":"lazer","updated_epoch":%s,"cost_usd":0,"tokens_total":40}\n' "$old"
    printf '{"session_id":"flip","harness":"opencode","provider":"lazer","updated_epoch":%s,"cost_usd":0.25,"tokens_total":50}\n' "$NOW"
    printf '{"session_id":"still","harness":"opencode","provider":"lazer","updated_epoch":%s,"cost_usd":0,"tokens_total":40}\n' "$old"
    printf '{"session_id":"still","harness":"opencode","provider":"lazer","updated_epoch":%s,"cost_usd":0,"tokens_total":60}\n' "$NOW"
  } > "$OUTCOMES_ROOT/p/2026-11.jsonl"
  run cost '[([.by_session[] | select(.harness != "claude") | [.sid, .usd, .models]] | sort_by(.[0])), [.unpriced_sessions[].sid], .other_harness.opencode.usd]'
  assert_success
  assert_output '[[["flip",0.25,{}],["fresh",0.5,{}],["multi",0.25,{"m1":0.179,"m2":0.071}]],["still"],1]'
  # the earlier days book the rest: the three days' rows for multi sum to its final total
  run cost '[.by_session[] | select(.sid == "multi") | [.usd, .tokens]]'
  assert_output '[[0.25,10]]'
  run bash -c "\"$AU\" fleet-cost --json --before \"$(date -u -d "@$((mid + 3600))" +%FT%TZ)\" | jq -c '[.by_session[] | select(.sid == \"multi\") | .usd]'"
  assert_output '[0.5]'
  run bash -c "\"$AU\" fleet-cost --json --before \"$(date -u -d "@$((old + 3600))" +%FT%TZ)\" | jq -c '[.by_session[] | select(.sid == \"multi\") | .usd]'"
  assert_output '[1.0]'
}

@test "burn prices every session: an unbilled one counts in the per-PR cost and the zero-merge share, the billed-only registry does neither" {
  turn billed claude-opus-5-5 2500000 0 0 0   # priced $10, billed $10: no helper line; the stub also bills a ghost $2
  turn unbilled claude-opus-5-5 1000000 1000000 0 0
  jq -cn --argjson e "$NOW" --arg m "$(date -u -d "@$((NOW - 600))" +%FT%TZ)" \
    '{session_id:"billed",updated_epoch:$e,prs_merged:1,prs:[{repo:"p/r",number:1,state:"MERGED",merged_at:$m}]}' > "$OUTCOMES_ROOT/p/o.jsonl"
  run sh -c "'$AU' burn --days 1 --json | jq -c '[.cost.usd, .per_merged_pr.cost_usd, .registry.cost_usd, .by_session.unbilled.cost_usd, .zero_merge_context_share, .by_origin.interactive.zero_merge_context, .first_turn_context.by_origin] | walk(if type == \"number\" then . + 0 else . end)'"
  assert_success
  assert_output '[41.5,41.5,0,24,0.286,1000000,{"interactive":{"sessions":2,"median":1750000}}]'
}

# reply SID MODEL VERSION MIN_AGO ID CACHE_WRITE CACHE_READ [CALL]: one response, with one Bash call when CALL is set
reply() {
  jq -cn --arg s "$1" --arg m "$2" --arg v "$3" --arg id "$5" --argjson w "$6" --argjson r "$7" --arg c "${8:-}" --arg t "$(date -u -d "@$((NOW - $4 * 60))" +%FT%TZ)" \
    '{type:"assistant",timestamp:$t,sessionId:$s,version:$v,cwd:"/p",entrypoint:"cli",message:{id:$id,model:$m,content:(if $c == "" then [] else [{type:"tool_use",id:$c,name:"Bash",input:{command:"ls"}}] end),
      usage:{input_tokens:0,output_tokens:0,cache_creation_input_tokens:$w,cache_read_input_tokens:$r,cache_creation:{ephemeral_1h_input_tokens:$w}}}}' >> "$PROJECTS_ROOT/-p/$1.jsonl"
}
result() { # SID MIN_AGO CALL TEXT
  jq -cn --arg c "$3" --arg x "$4" --arg t "$(date -u -d "@$((NOW - $2 * 60))" +%FT%TZ)" \
    '{type:"user",timestamp:$t,message:{content:[{type:"tool_result",tool_use_id:$c,content:$x}]}}' >> "$PROJECTS_ROOT/-p/$1.jsonl"
}

@test "lanes: replies, cost, tool characters and cache-write cause split by model and Claude Code version, priced at the fitted rates" {
  reply a claude-opus-5-5 2.1.353 50 r1 1000000 0 c1
  result a 49 c1 12345678
  reply a claude-opus-5-5 2.1.353 48 r2 1000000 0            # nothing read back two minutes on: the prefix changed
  reply a claude-opus-5-5 2.1.357 47 r3 0 1000000            # the same session on a newer version is its own lane
  reply a claude-few-1 2.1.357 46 r4 1000 1000000            # no rate: the lane counts, its dollars are unknown
  run sh -c "'$AU' burn --days 1 --json | jq -c '.lanes[] | [.model, .version, .thread, .replies, .usd, .usd_per_reply, .tool_chars_per_call, (.cache_write_by_cause | map_values(.tokens))] | walk(if type == \"number\" then . + 0 else . end)'"
  assert_success
  assert_line --index 0 '["claude-opus-5-5","2.1.353","main",2,16,8,8,{"start":1000000,"prefix_change":1000000}]'
  assert_line --index 1 '["claude-opus-5-5","2.1.357","main",1,0.2,0.2,null,{"tail":0}]'
  assert_line --index 2 '["claude-few-1","2.1.357","main",1,null,null,null,{"tail":1000}]'
}

@test "landed_tasks: a landed item costs its sessions' whole bill, a shared session is split, an unbilled one is unpriced; work groups by item type" {
  mkdir -p "$AGENT_QUEUE_DIR/done" "$SESS_ROOT/p"
  item() { printf 'slug: %s\nproject: p\noutcome: %s\nsize: s\nsessions: %s\nfinished: %s\n%s---\nfix(ci): t\n' "$1" "$2" "$3" "$(date -u -d "@$((NOW - 300))" +%FT%TZ)" "${4:-}" > "$AGENT_QUEUE_DIR/done/$1.md"; }
  item one landed "s1 s2"; item two landed s2 $'type: check\n'; item three landed s3; item four dropped s1
  printf '{"session_id":"%s","cost_usd":%s,"cost_by_model":{"claude-opus-5-5":%s}}\n' s1 6 6 s2 4 4 s3 null null > "$SESS_ROOT/p/sessions.jsonl"
  turn s2 claude-opus-5-5 1000000 0 0 0
  turn free claude-opus-5-5 500000 0 0 0
  run sh -c "'$AU' burn --days 1 --json | jq -c '(.landed_tasks[] | [.model, .size, .tasks, .unpriced, .usd, .median_usd]), (.work[] | select(.project == \"p\") | [.work, .usd, .items]) | walk(if type == \"number\" then . + 0 else . end)'"
  assert_success
  assert_line '["claude-opus-5-5","s",2,1,7,3.5]'   # one: 6/2 + 4/2, two: 4/2, three: no bill
  assert_line '["check",4,1]'
}

@test "a caller's PROM_TIMEOUT does not cut the store reads below their measured 40 s guard" {
  turn unbilled claude-opus-5-5 1000 1000 1000 1000
  PROM_TIMEOUT=1 run "$AU" fleet-cost --json
  assert_success
  run grep -c -- '-m 40 ' "$SANDBOX/curl.log"
  refute_output 0
  run grep -c -- '-m 1 ' "$SANDBOX/curl.log"
  assert_output 0
}

#!/usr/bin/env bats
# claude-acct usage sources (store usage, src/acct/fetch.rs): the gateway rows of sources.conf (teams, keys, route budgets), the gateway snapshot, models, and check pace and underuse.
# claude-acct reads no network: usage is seeded as cache files and curl is stubbed. The setup and stubs every claude_acct_*.bats loads are in claude_acct/common.bash.

bats_require_minimum_version 1.5.0

load 'common'

# 2026-12-02 to 12-05: razer-laptop held the lease, the agy rows named the workstation, and razer listed no agy source (ar-7623).
@test "sources: a host= row is read on the first host it names: another host asks that one, and names it when it cannot" {
  src_setup
  sed -i 's/^codex   codex         \(.*\)$/codex   codex         \1 host=ws,other/' "$CLAUDE_ACCT_SOURCES"
  rollout 40 10 84
  # razer asks ws (fleet_host_run, here since FLEET_HOST is ws), whose claude-acct reads the row as its own
  mkdir -p "$HOME/.local/bin"
  ln -s "$ACCT" "$HOME/.local/bin/claude-acct"
  CLAUDE_ACCT_HOST=razer FLEET_HOST=ws run --separate-stderr "$ACCT" status --json
  [ "$(field codex .state <<<"$output")" = ok ]
  [ "$(field codex .week_used <<<"$output")" = 40 ]
  CLAUDE_ACCT_HOST=razer FLEET_HOST=ws run --separate-stderr "$ACCT" usage-source codex
  assert_success
  # negative control: ws cannot be asked, so the row is unread and the stderr names the host
  rm -f "$XDG_CACHE_HOME/claude-acct/codex.json"
  : > "$SANDBOX/empty.yml"
  CLAUDE_ACCT_HOST=razer FLEET_HOST=other FLEET_INVENTORY="$SANDBOX/empty.yml" run --separate-stderr "$ACCT" status --json
  [ "$(field codex .state <<<"$output")" = unread ]
  [[ "$stderr" == *"codex: its host ws did not read it"* ]] || fail "$stderr"
  # ws that did not answer is not asked again within the TTL, though it would answer now
  CLAUDE_ACCT_HOST=razer FLEET_HOST=ws run --separate-stderr "$ACCT" status --json
  [ "$(field codex .state <<<"$output")" = unread ]
  [[ "$stderr" == *"codex: its host ws did not answer"*"asked again after 300 s"* ]] || fail "$stderr"
  touch -d '@1' "$XDG_CACHE_HOME/claude-acct/host-ws.failed"
  CLAUDE_ACCT_HOST=razer FLEET_HOST=ws run --separate-stderr "$ACCT" status --json
  [ "$(field codex .state <<<"$output")" = ok ]
  # a name no row has is a fault, for usage-source and the underuse watch
  run --separate-stderr "$ACCT" usage-source nosuch
  assert_failure 3
  CLAUDE_ACCT_HOST=razer run --separate-stderr "$ACCT" check underuse nosuch
  assert_output 'not a paced source: nosuch'
  # the shipped file has razer-laptop ask the workstation for both agy rows
  run grep -cE '^agy(-3p)? .* host=cachyos-x8664-main( |$)' "$REPO_ROOT/.config/claude-acct/sources"
  assert_output 2
}

@test "sources: a gateway source with no key file is unread and the stderr names the file" {
  src_setup
  rm "$SRC/res.key"
  run --separate-stderr "$ACCT" status --json
  [ "$(field res .state <<<"$output")" = unread ]
  [[ "$stderr" == *"res: no key file $SRC/res.key"* ]] || fail "$stderr"
}

@test "sources: a gateway that gives no key info is unread and the stderr says so" {
  src_setup
  echo '{}' > "$SANDBOX/gw/sk-res.json"
  run --separate-stderr "$ACCT" status --json
  [ "$(field res .state <<<"$output")" = unread ]
  [[ "$stderr" == *"res: could not read the key's info from the gateway"* ]] || fail "$stderr"
  # negative control: a key with info reads, and says nothing
  budget sk-res key 5 20
  rm -f "$XDG_CACHE_HOME"/claude-acct/*.json
  run --separate-stderr "$ACCT" status --json
  [ "$(field res .state <<<"$output")" = ok ]
  [[ "$stderr" != *"res:"* ]] || fail "$stderr"
}

@test "sources: two rows on one Codex plan split it by reserve, and room --source --json prints the row" {
  src_setup
  printf 'codex-core codex %s/codex reserve=5\n' "$SRC" >> "$SANDBOX/sources"
  sed -i '/^codex /s/reserve=5/reserve=30/' "$SANDBOX/sources"
  grep -q '^codex .*reserve=30' "$SANDBOX/sources" || fail "fixture: the codex row did not take reserve=30"
  rollout 75 10 84
  run --separate-stderr "$ACCT" room --source codex --json
  assert_failure 1
  jq -e '.name == "codex" and (.room.reasons | index("reserve"))' <<<"$output" >/dev/null || fail "codex at 75% is not held by its 30% reserve: $output"
  run --separate-stderr "$ACCT" room --source codex-core --json
  jq -e '.name == "codex-core" and (.room.reasons | index("reserve") | not)' <<<"$output" >/dev/null || fail "codex-core at 75% is held by a reserve: $output"
}

@test "sources: dollar budgets carry no pace verdict, and the key never reaches argv" {
  src_setup
  budget sk-lazer key 90 100
  budget team team 90 100
  budget sk-res key 1 20
  run --separate-stderr "$ACCT" status --json
  [ "$(field lazer '.room.reasons | index("pace")' <<<"$output")" = null ]
  [ "$(field lazer .week_gone <<<"$output")" = null ]
  run grep -c 'sk-' "$SANDBOX/curl.argv"
  assert_output 0
  grep -q 'Bearer sk-res' "$SANDBOX/curl.stdin" || fail "the key did not arrive on stdin"
}

@test "check pace: the shipped sources mute the two agy rows alone, which flip over pace with each run" {
  # A capped lazer-core team 429s every key in it (the classifier, knowledge-engine), so it must trip; agy and
  # agy-3p ride their pace line, so they stay out (the sources file says why).
  run awk '!/^[ \t]*#/ { for (i = 4; i <= NF; i++) if ($i ~ /^alert=/) print $1, $i }' "$REPO_ROOT/.config/claude-acct/sources"
  assert_success
  assert_output "$(printf 'agy alert=off\nagy-3p alert=off')"
}

@test "sources: an unknown kind, a bad line, and a name that is also an account are named, not rowed" {
  src_setup
  printf 'bogus  nope  /x\nmain codex /y\nbad\n' >> "$SANDBOX/sources"
  week main 30 84
  run --separate-stderr "$ACCT" status --json
  assert_success
  [[ "$stderr" == *"main is also an account"* ]] || fail "$stderr"
  [[ "$stderr" == *"unknown kind 'nope'"* ]] || fail "$stderr"
  [ "$(field bogus .state <<<"$output")" = unread ]
  run --separate-stderr "$ACCT" room --source nosuch
  assert_failure 3
}

@test "sources: a team the gateway refuses reads the spend it refused at, and is capped, under a lower recorded spend" {
  src_setup
  budget sk-lazer key 0 100
  budget team team 203.7 250
  budget sk-res key 50 100
  # Negative control: admitted, the row is the recorded spend
  run --separate-stderr "$ACCT" status --json
  [ "$(field lazer .usd_used <<<"$output")" = 203.7 ]
  [ "$(field lazer .room.capped <<<"$output")" = false ]
  rm -f "$XDG_CACHE_HOME"/claude-acct/*.json
  refused sk-lazer 'Budget has been exceeded! Team=t1 Current cost: 380.0063406899994, Max budget: 250.0'
  run --separate-stderr "$ACCT" status --json
  [ "$(field lazer .usd_used <<<"$output")" = 380.0063406899994 ]
  [ "$(field lazer .room.capped <<<"$output")" = true ]
  [ "$(field res .usd_used <<<"$output")" = 50 ]
  # the probe bills nothing and names a model the key may call
  grep -q 'v1/messages/count_tokens' "$SANDBOX/curl.argv"
  grep -q '"model":"m1"' "$SANDBOX/curl.argv"
  run grep -c 'sk-lazer' "$SANDBOX/curl.argv"
  assert_output 0
}

@test "sources: a probe that cannot tell warns and keeps the recorded spend" {
  src_setup
  budget sk-lazer key 0 100
  budget team team 203.7 250
  budget sk-res key 50 100
  # Negative control: an admitted probe says nothing
  run --separate-stderr "$ACCT" status --json
  [[ "$stderr" != *"budget probe"* ]] || fail "$stderr"
  rm -f "$XDG_CACHE_HOME"/claude-acct/*.json
  refused sk-lazer 'key not allowed to access model m1'
  run --separate-stderr "$ACCT" status --json
  [ "$(field lazer .usd_used <<<"$output")" = 203.7 ]
  [[ "$stderr" == *"the budget probe could not tell"* ]] || fail "$stderr"
  rm -f "$XDG_CACHE_HOME"/claude-acct/*.json "$SANDBOX/gw/refused.sk-lazer"
  jq '.info.models = []' "$SANDBOX/gw/sk-lazer.json" > "$SANDBOX/gw/k" && mv "$SANDBOX/gw/k" "$SANDBOX/gw/sk-lazer.json"
  run --separate-stderr "$ACCT" status --json
  [ "$(field lazer .usd_used <<<"$output")" = 203.7 ]
  [[ "$stderr" == *"no model to run the budget probe with"* ]] || fail "$stderr"
}

@test "sources: a gateway that cannot be reached leaves the key unread, not zero" {
  src_setup
  printf '#!/usr/bin/env bash\nexit 22\n' > "$SANDBOX/bin/curl"
  run --separate-stderr "$ACCT" status --json
  [ "$(field res .state <<<"$output")" = unread ]
  [ "$(field res .room.reason <<<"$output")" = unread ]
  run --separate-stderr "$ACCT" room --source res
  assert_failure 2
}

# route_info -- the gateway's model info: "m1 (glm)" has a 5h deployment budget of $2.85, "m1 (kimi)" none
route_info() {
  echo '{"data":[{"model_name":"m1 (glm)","litellm_params":{"max_budget":2.85,"budget_duration":"5h"}},
    {"model_name":"m1 (kimi)","litellm_params":{},"model_info":{"id":"kimi-id"}}]}' > "$SANDBOX/gw/model-info.json"
}

@test "sources: room --source --model refuses a route past its deployment budget the key budget admits" {
  src_setup
  route_info
  budget sk-res key 5 20
  budget sk-lazer key 40 100
  budget team team 40 100
  # The router's refusal, in the live shape of 2026-11-18 (go glm-5.3).
  echo '{"error":{"message":"No deployments available - crossed budget: Exceeded budget for deployment model_name: m1 (glm), litellm_params.model: openai/glm, model_id: abc: 3.050827799999999 >= 5h","code":"429"}}' > "$SANDBOX/gw/route-spent"
  run --separate-stderr "$ACCT" room --source res --model "m1 (glm)"
  assert_failure 1
  assert_output 'res: the gateway refuses m1 (glm): its deployment budget of $2.85 per 5h is spent ($3.05)'
  run --separate-stderr "$ACCT" room --source res --model "m1 (glm)" --json
  assert_failure 1
  [ "$(jq -r '.room.reason' <<<"$output")" = route ]
  # Negative control: without --model the key's budget alone answers, room, and no completion is sent.
  : > "$SANDBOX/curl.argv"
  run --separate-stderr "$ACCT" room --source res
  assert_success
  ! grep -q 'chat/completions' "$SANDBOX/curl.argv"
}

@test "sources: room --source --model sends no probe for a route with no deployment budget, nor on a spent key" {
  src_setup
  route_info
  budget sk-res key 5 20
  budget sk-lazer key 40 100
  budget team team 40 100
  echo '{"error":{"message":"crossed budget: x: 9.0 >= 5h"}}' > "$SANDBOX/gw/route-spent"
  run --separate-stderr "$ACCT" room --source res --model "m1 (kimi)"
  assert_success
  ! grep -q 'chat/completions' "$SANDBOX/curl.argv"
  # A route the gateway admits is room.
  rm "$SANDBOX/gw/route-spent"
  run --separate-stderr "$ACCT" room --source res --model "m1 (glm)"
  assert_success
  grep -q 'chat/completions' "$SANDBOX/curl.argv"
  # The verdict is cached for TTL: a second ask sends no second probe.
  : > "$SANDBOX/curl.argv"
  run --separate-stderr "$ACCT" room --source res --model "m1 (glm)"
  assert_success
  ! grep -q 'chat/completions' "$SANDBOX/curl.argv"
  # A probe that answers neither a completion nor a refusal says so, and is not read as a refusal.
  rm -f "$XDG_CACHE_HOME/claude-acct/route-"*
  echo '{"error":{"message":"upstream timeout"}}' > "$SANDBOX/gw/route-spent"
  run --separate-stderr "$ACCT" room --source res --model "m1 (glm)"
  assert_success
  [[ "$stderr" == *'the route probe for m1 (glm) could not tell'* ]] || fail "no warning: $stderr"
  # A key already at its cap answers on its own: no route probe is spent on it.
  budget sk-res key 20 20
  rm -f "$XDG_CACHE_HOME/claude-acct/res.json"
  : > "$SANDBOX/curl.argv"
  run --separate-stderr "$ACCT" room --source res --model "m1 (glm)"
  assert_failure 1
  ! grep -q 'chat/completions' "$SANDBOX/curl.argv"
}

@test "sources: room --source --model refuses a route with no budget the gateway sheds on an upstream 429" {
  src_setup
  route_info
  budget sk-res key 5 20
  budget sk-lazer key 40 100
  budget team team 40 100
  # The upstream's refusal, in the live shape of 2026-11-21 (ocfree beam-free past its daily quota).
  echo '{"error":{"message":"litellm.RateLimitError: RateLimitError: OpenAIException - Rate limit exceeded. Please try again later.","code":"429"}}' > "$SANDBOX/gw/route-spent"
  # Healthy in Prometheus: no probe is sent, and the route is room.
  echo '{"status":"success","data":{"resultType":"vector","result":[]}}' > "$SANDBOX/gw/shed.json"
  run --separate-stderr "$ACCT" room --source res --model "m1 (kimi)"
  assert_success
  ! grep -q 'chat/completions' "$SANDBOX/curl.argv"
  grep -qF 'model_id="kimi-id"' "$SANDBOX/curl.argv"
  # The healthy reading is cached for TTL: a second ask reads Prometheus no second time.
  : > "$SANDBOX/curl.argv"
  run --separate-stderr "$ACCT" room --source res --model "m1 (kimi)"
  assert_success
  ! grep -q 'litellm_deployment_state' "$SANDBOX/curl.argv"
  # A budgeted route's 429 that Prometheus does not show is no refusal: it may be a passing one.
  run --separate-stderr "$ACCT" room --source res --model "m1 (glm)"
  assert_success
  # Shed: the probe is sent and its 429 refuses the start.
  echo '{"status":"success","data":{"resultType":"vector","result":[{"metric":{},"value":[0,"1"]}]}}' > "$SANDBOX/gw/shed.json"
  rm -f "$XDG_CACHE_HOME/claude-acct/route-"*
  run --separate-stderr "$ACCT" room --source res --model "m1 (kimi)"
  assert_failure 1
  assert_output 'res: the upstream refuses m1 (kimi): it answers 429, a rate limit or a spent quota'
  grep -q 'chat/completions' "$SANDBOX/curl.argv"
  # Shed but the upstream answers again: room (the probe's 200 is what clears the shed state).
  rm -f "$XDG_CACHE_HOME/claude-acct/route-"* "$SANDBOX/gw/route-spent"
  run --separate-stderr "$ACCT" room --source res --model "m1 (kimi)"
  assert_success
  # Prometheus unreadable: read as not shed, no probe, and said on stderr.
  rm -f "$XDG_CACHE_HOME/claude-acct/route-"* "$SANDBOX/gw/shed.json"
  : > "$SANDBOX/curl.argv"
  run --separate-stderr "$ACCT" room --source res --model "m1 (kimi)"
  assert_success
  ! grep -q 'chat/completions' "$SANDBOX/curl.argv"
  [[ "$stderr" == *'Prometheus is unreadable, so whether the gateway sheds m1 (kimi) is not read'* ]] || fail "$stderr"
}

@test "sources: room --source --model refuses a budgeted route whose upstream says its plan's usage limit is spent" {
  src_setup
  route_info
  budget sk-res key 5 20
  budget sk-lazer key 40 100
  budget team team 40 100
  # OpenCode Go's refusal past its monthly window, in the live shape of 2026-11-28 (ar-4225).
  echo '{"error":{"message":"litellm.RateLimitError: RateLimitError: OpenAIException - OpenCode Go usage limit reached (monthly, resets in 13d 5h). To keep going now, turn on Extra Usage or upgrade to Go Plus.","type":"throttling_error","code":"429"}}' > "$SANDBOX/gw/route-spent"
  run --separate-stderr "$ACCT" room --source res --model "m1 (glm)"
  assert_failure 1
  assert_output 'res: the upstream refuses m1 (glm): its monthly usage limit is spent, resets in 13d 5h'
  # Held until the reset it names, past TTL: each probe is a failed request the failure-rate alert counts.
  : > "$SANDBOX/curl.argv"
  CLAUDE_ACCT_TTL=0 run --separate-stderr "$ACCT" room --source res --model "m1 (glm)"
  assert_failure 1
  assert_output 'res: the upstream refuses m1 (glm): its monthly usage limit is spent, resets in 13d 5h'
  run grep -q 'chat/completions' "$SANDBOX/curl.argv"
  assert_failure
  # Rounded up by its smallest unit: 13d 5h, plus 1h.
  hold=$(( $(cat "$XDG_CACHE_HOME/claude-acct/route-m1__glm_.txt.until") - $(date +%s) ))
  (( hold > 13 * 86400 + 5 * 3600 + 3000 && hold <= 13 * 86400 + 6 * 3600 )) || fail "hold $hold"
  # Negative control: a hold whose reset has passed probes again, and a route that admits clears it.
  echo 1 > "$XDG_CACHE_HOME/claude-acct/route-m1__glm_.txt.until"
  rm "$SANDBOX/gw/route-spent"
  CLAUDE_ACCT_TTL=0 run --separate-stderr "$ACCT" room --source res --model "m1 (glm)"
  assert_success
  grep -q 'chat/completions' "$SANDBOX/curl.argv"
  [ ! -e "$XDG_CACHE_HOME/claude-acct/route-m1__glm_.txt.until" ] || fail "hold kept after the route admitted"
  # A reset it cannot read holds nothing.
  echo '{"error":{"message":"OpenCode Go usage limit reached (monthly, resets in 13 days)","code":"429"}}' > "$SANDBOX/gw/route-spent"
  CLAUDE_ACCT_TTL=0 run --separate-stderr "$ACCT" room --source res --model "m1 (glm)"
  assert_failure 1
  [ ! -e "$XDG_CACHE_HOME/claude-acct/route-m1__glm_.txt.until" ] || fail "hold written for an unread reset"
  [[ "$stderr" == *'which is not read'* ]] || fail "$stderr"
  # Negative control: a plain 429 on the same budgeted route is still read as a passing one, room.
  rm -f "$XDG_CACHE_HOME/claude-acct/route-"*
  echo '{"error":{"message":"litellm.RateLimitError: RateLimitError: OpenAIException - Rate limit exceeded. Please try again later.","code":"429"}}' > "$SANDBOX/gw/route-spent"
  run --separate-stderr "$ACCT" room --source res --model "m1 (glm)"
  assert_success
}

# rpd_reads <requests> -- Prometheus answers store route-rpd's query with that many requests today
rpd_reads() { jq -nc --arg n "$1" '{status: "success", data: {resultType: "vector", result: [{metric: {}, value: [0, $n]}]}}' > "$SANDBOX/gw/rpd.json"; }

@test "sources: room --source --model refuses a route once its requests since 00:00 UTC reach the source's rpd" {
  src_setup
  route_info
  printf 'free litellm-key %s/res.key rpd=1800\n' "$SRC" >> "$SANDBOX/sources"
  budget sk-res key 5 20
  budget sk-lazer key 40 100
  budget team team 40 100
  echo '{"status":"success","data":{"resultType":"vector","result":[]}}' > "$SANDBOX/gw/shed.json"
  # Below the cap: room, and the line counts today's requests against it.
  rpd_reads 1799.6
  run --separate-stderr "$ACCT" room --source free --model "m1 (kimi)"
  assert_success
  assert_output --partial ', 1799 of its rpd 1800 requests today'
  grep -qF 'requested_model="m1 (kimi)"' "$SANDBOX/curl.argv"
  # At the cap: refused, reason route_rpd, the why naming the count and the cap.
  rpd_reads 1800
  run --separate-stderr "$ACCT" room --source free --model "m1 (kimi)" --json
  assert_failure 1
  [ "$(jq -r .room.ok <<<"$output")" = false ]
  [ "$(jq -r .room.reason <<<"$output")" = route_rpd ]
  [ "$(jq -r .room.why <<<"$output")" = '1800 requests on m1 (kimi) since 00:00 UTC, at its rpd of 1800; it takes starts again after midnight UTC' ]
  # The window is the UTC day: just after midnight the range is the seconds since it, and 0 requests is room.
  rpd_reads 0
  : > "$SANDBOX/curl.argv"
  CLAUDE_ACCT_NOW=$(( NOW - NOW % 86400 + 30 )) run --separate-stderr "$ACCT" room --source free --model "m1 (kimi)"
  assert_success
  grep -qF '[30s]' "$SANDBOX/curl.argv"
  # Prometheus unreadable: room, said on stderr.
  rm "$SANDBOX/gw/rpd.json"
  run --separate-stderr "$ACCT" room --source free --model "m1 (kimi)"
  assert_success
  [[ "$stderr" == *"today's requests on m1 (kimi) are not read against its rpd 1800"* ]] || fail "$stderr"
  # Negative controls: without --model, or on a source with no rpd, no request count is read.
  rpd_reads 5000
  : > "$SANDBOX/curl.argv"
  run --separate-stderr "$ACCT" room --source free
  assert_success
  run --separate-stderr "$ACCT" room --source res --model "m1 (kimi)"
  assert_success
  ! grep -q litellm_proxy_total_requests "$SANDBOX/curl.argv"
}

# ar-10060: a dispatch round's picks share one read of the room inputs (CLAUDE_ACCT_BASE), and each pick's verdict still
# counts the picks before it (CLAUDE_ACCT_PENDING).
@test "room --json over a round's shared inputs (CLAUDE_ACCT_BASE) reads them once and counts the pick before it (ar-10060)" {
  src_setup
  session_rates 1   # one working session burns 1 point an hour
  week main 30 84
  week alt 99 84    # alt is in its reserve, so main is the only account with room
  local base="$BATS_TEST_TMPDIR/acct-base"
  # Pick one: no base yet, so the inputs are read live and kept, one read counted.
  CLAUDE_ACCT_BASE=$base run --separate-stderr "$ACCT" room --json
  assert_success
  assert_equal "$(jq -r .pick <<<"$output")" main
  assert_equal "$(wc -l < "$base.reads")" 1
  # main's week moves after the base was read: the round's picks still read the kept inputs.
  week main 99 84
  # Pick two: pick one pending on main counts as live there, over the same inputs (no second read).
  CLAUDE_ACCT_BASE=$base CLAUDE_ACCT_PENDING=$'claude\t\n' run --separate-stderr "$ACCT" room --json
  assert_success
  assert_equal "$(field main '[.live, .room.reason]' <<<"$output" | jq -c .)" '[1,"ok"]'
  assert_equal "$(wc -l < "$base.reads")" 1
  # Negative controls: with nothing pending main has no live session, and without the base the live read
  # sees main's week in its reserve.
  CLAUDE_ACCT_BASE=$base run --separate-stderr "$ACCT" room --json
  assert_success
  assert_equal "$(jq -r .pick <<<"$output")" main
  assert_equal "$(field main .live <<<"$output")" 0
  run --separate-stderr "$ACCT" room --json
  assert_failure 1
  assert_equal "$(field main .room.reason <<<"$output")" reserve
  # A pass of another shape (room --source reads its row alone) reads live and leaves the base as it was.
  CLAUDE_ACCT_BASE=$base run --separate-stderr "$ACCT" room --source main
  assert_failure 1
  assert_equal "$(wc -l < "$base.reads")" 1
}

# 2026-11-19: the go canary lane started 8 runs into one $2.85 window, each refused at its first message (ar-3902).
@test "sources: room --source --model paces a priced route at its budget over run_usd, counting the runs started on it in its window, any item's" {
  src_setup
  route_info
  budget sk-res key 5 20
  budget sk-lazer key 40 100
  budget team team 40 100
  sed -i 's/^res .*/& run_usd=1.2/' "$SANDBOX/sources"
  echo '{"gateway":{"url":"http://gw.test"},"harnesses":{"gotrain":{"source":"res","launcher":"opencode","models":{"glm":"go/m1 (glm)","kimi":"go/m1 (kimi)"}},"other":{"source":"lazer","launcher":"opencode","models":{"glm":"go/m1 (glm)"}}}}' > "$CLAUDE_ACCT_HARNESSES"
  # $2.85 over $1.2 a run is 2 runs a 5h window. Negative control: one run in it, one 6h ago, one on kimi,
  # one on another source: room.
  queue_items "$(item g1 gotrain done '' glm $((NOW - 3600)))" "$(item g0 gotrain done '' glm $((NOW - 6 * 3600)))" \
    "$(item k1 gotrain running '' kimi)" "$(item o1 other running '' glm)"
  run --separate-stderr "$ACCT" room --source res --model "m1 (glm)"
  assert_success
  # A second run on the route, a trainee beside the first: the window carries no third.
  queue_items "$(item g1 gotrain done '' glm $((NOW - 3600)))" "$(item g2 gotrain running '' glm $((NOW - 60)))"
  run --separate-stderr "$ACCT" room --source res --model "m1 (glm)"
  assert_failure 1
  assert_output 'res: 2 runs started on m1 (glm) in the last 5h, all its $2.85 a window carries at $1.2 a run'
  run --separate-stderr "$ACCT" room --source res --model "m1 (glm)" --json
  assert_failure 1
  [ "$(jq -r '.room.reason' <<<"$output")" = route_pace ]
  # The route with no deployment budget, and the source asked with no model, have room.
  run --separate-stderr "$ACCT" room --source res --model "m1 (kimi)"
  assert_success
  run --separate-stderr "$ACCT" room --source res
  assert_success
}

@test "sources: room --source reads that source and its parent, not another key or a Claude account" {
  src_setup
  echo sk-other > "$SRC/other.key"
  printf 'other litellm-key %s/other.key parent=lazer\n' "$SRC" >> "$SANDBOX/sources"
  budget sk-res key 5 20
  budget sk-lazer key 40 100
  budget team team 40 100
  run --separate-stderr "$ACCT" room --source res
  assert_success
  # the key and the parent's key, each read and probed, and the team: five calls, none for sk-other or the usage endpoint
  [ "$(wc -l < "$SANDBOX/curl.argv")" = 5 ]
  grep -q 'sk-res' "$SANDBOX/curl.stdin"
  ! grep -q 'sk-other' "$SANDBOX/curl.stdin"
  ! grep -q 'anthropic' "$SANDBOX/curl.argv"
}

# gw_setup -- src_setup with a viewer key, a gateway config, and a gateway that answers the team and
# key lists in the live shape: a key object carries its secret (token, key_name) beside the fields kept.
gw_setup() {
  src_setup
  echo sk-viewer > "$SRC/viewer.key"
  jq --arg r "$SRC/viewer.key" '.gateway.reader_key_file = $r' "$CLAUDE_ACCT_HARNESSES" > "$SRC/h.json" && mv "$SRC/h.json" "$CLAUDE_ACCT_HARNESSES"
  printf 'codex codex %s/codex reserve=30 priority=low\ncore litellm-team %s/lazer.key\nres litellm-key %s/res.key parent=core\n' "$SRC" "$SRC" "$SRC" > "$CLAUDE_ACCT_SOURCES"
  cat > "$SRC/litellm.yaml" <<'EOS'
router_settings:
  model_group_alias: {fast: "fast (gpt-oss-120b)"}
  fallbacks:
    - {"fast (gpt-oss-120b)": ["assist (gemini-flash)"]}
EOS
  export CLAUDE_ACCT_GATEWAY_CONFIG="$SRC/litellm.yaml"
  echo '[{"team_id":"t1","team_alias":"lazer-pool","spend":60,"max_budget":50,"blocked":false,"budget_duration":"1mo","metadata":{"priority":"low"}}]' > "$SANDBOX/gw/team-list.json"
  echo '{"keys":[{"token":"hash-abc123","key_name":"sk-...wxyz","key_alias":"comms-triage","team_id":"t1","spend":1.5,"max_budget":25,"blocked":false,"budget_duration":"30d","models":["fast"],"metadata":{"consumer":"comms tier 2","priority":"must"}}]}' > "$SANDBOX/gw/key-list.json"
  cat > "$SANDBOX/bin/curl" <<'EOS'
#!/usr/bin/env bash
cat > /dev/null
case "${*: -1}" in
  */team/list) cat "$SANDBOX/gw/team-list.json" ;;
  */key/list*) cat "$SANDBOX/gw/key-list.json" ;;
  */key/info) echo '{"info":{"key_alias":"comms-triage","token":"hash-abc123"}}' ;;
  *) exit 22 ;;
esac
EOS
  chmod +x "$SANDBOX/bin/curl"
}

@test "gateway: the snapshot joins teams, keys, sources and the config's fallbacks, with no key secret" {
  gw_setup
  run "$ACCT" gateway --out "$SRC/gw.json"
  assert_success
  run jq -c '[.keys[0].alias, .keys[0].team, .keys[0].priority, .teams[0].priority, (.sources | map([.priority, .key])), .fallbacks["fast (gpt-oss-120b)"][0], .aliases.fast]' "$SRC/gw.json"
  assert_output '["comms-triage","lazer-pool","must","low",[["low",null],[null,null],[null,"comms-triage"]],"assist (gemini-flash)","fast (gpt-oss-120b)"]'
  run grep -c 'hash-abc123\|wxyz\|sk-' "$SRC/gw.json"
  assert_output 0
}

@test "gateway: a gateway that cannot be read keeps the old snapshot and exits 1" {
  gw_setup
  echo '{"old":true}' > "$SRC/gw.json"
  printf '#!/usr/bin/env bash\nexit 22\n' > "$SANDBOX/bin/curl"
  run "$ACCT" gateway --out "$SRC/gw.json"
  assert_failure 1
  assert_output --partial 'is unchanged'
  run cat "$SRC/gw.json"
  assert_output '{"old":true}'
  run bash -c 'ls -A "$1" | grep -c "^.gateway"' _ "$SRC"
  assert_output 0
}

@test "gateway: a key list longer than one page keeps the old snapshot and exits 1" {
  gw_setup
  echo '{"old":true}' > "$SRC/gw.json"
  jq -c '. + {total_count: 101, current_page: 1, total_pages: 2}' "$SANDBOX/gw/key-list.json" > "$SRC/kl.json" && mv "$SRC/kl.json" "$SANDBOX/gw/key-list.json"
  run "$ACCT" gateway --out "$SRC/gw.json"
  assert_failure 1
  assert_output --partial 'more keys than one page'
  run cat "$SRC/gw.json"
  assert_output '{"old":true}'
}

@test "gateway: the config comes from the home-config clone's upstream tip, not its working tree" {
  gw_setup
  unset CLAUDE_ACCT_GATEWAY_CONFIG
  export HOME_CONFIG="$SRC/hc"
  git init -q --bare "$SRC/hc.git"
  git clone -q "$SRC/hc.git" "$HOME_CONFIG" 2>/dev/null
  mkdir -p "$HOME_CONFIG/apps/litellm"
  cp "$SRC/litellm.yaml" "$HOME_CONFIG/apps/litellm/config.yaml"
  git -C "$HOME_CONFIG" -c user.name=t -c user.email=t@t add -A
  git -C "$HOME_CONFIG" -c user.name=t -c user.email=t@t commit -qm tip
  git -C "$HOME_CONFIG" push -q origin HEAD 2>/dev/null
  git -C "$HOME_CONFIG" branch -q -u "origin/$(git -C "$HOME_CONFIG" branch --show-current)"
  echo 'router_settings: {}' > "$HOME_CONFIG/apps/litellm/config.yaml"
  run "$ACCT" gateway --out "$SRC/gw.json"
  assert_success
  run jq -c '[(.aliases | length > 0), (.fallbacks | length > 0)]' "$SRC/gw.json"
  assert_output '[true,true]'
}

@test "gateway: no config to read leaves aliases and fallbacks null and still writes the snapshot" {
  gw_setup
  unset CLAUDE_ACCT_GATEWAY_CONFIG
  export HOME_CONFIG="$SRC/no-such-clone"
  run "$ACCT" gateway --out "$SRC/gw.json"
  assert_success
  assert_output --partial 'aliases and fallbacks are null'
  run jq -c '[.aliases, .fallbacks, .keys[0].alias]' "$SRC/gw.json"
  assert_output '[null,null,"comms-triage"]'
}

@test "textfile: with no dir it writes into the one the machine's node_exporter reads, a k3s node's included" {
  export CLAUDE_ACCT_NOW=$NOW
  week main 30 84
  local ws="$SANDBOX/node_exporter/textfile" k3s="$SANDBOX/node-exporter-textfile"
  unset PROM_TEXTFILE_DIR
  export PROM_TEXTFILE_DIRS="$ws:$k3s"
  mkdir -p "$HOME/.local/bin"; printf '#!/usr/bin/env bash\nexit 0\n' > "$HOME/.local/bin/fleet-lease"; chmod +x "$HOME/.local/bin/fleet-lease"
  # no collector on this machine: skipped, nothing written, status 0
  run "$ACCT" textfile
  assert_success
  [ ! -e "$ws" ] && [ ! -e "$k3s" ]
  mkdir -p "$k3s"
  run "$ACCT" textfile
  assert_success
  run cat "$k3s/claude_acct.prom"
  assert_line 'claude_account_read_ok{account="main",kind="claude"} 1'
  [ ! -e "$ws" ]
}

@test "textfile: with no dir only the fleet-lease holder publishes; another machine or one that cannot tell writes nothing" {
  # a fleet worker's copy read every source unread and, merged by account, blanked every Burn row
  export CLAUDE_ACCT_NOW=$NOW
  week main 30 84
  export PROM_TEXTFILE_DIR="$SANDBOX/tf"
  mkdir -p "$PROM_TEXTFILE_DIR" "$HOME/.local/bin"
  # the check runs ~/.local/bin/fleet-lease, as the units do, never a PATH lookup: a fleet
  # worker's systemd PATH has no ~/.local/bin, and its 127 kept the copy that blanked the rows
  printf '#!/usr/bin/env bash\nexit 0\n' > "$SANDBOX/bin/fleet-lease"; chmod +x "$SANDBOX/bin/fleet-lease"
  lease() { printf '#!/usr/bin/env bash\n[ "$1" = claude-acct-usage ] || exit 9\nexit %s\n' "$1" > "$HOME/.local/bin/fleet-lease"; chmod +x "$HOME/.local/bin/fleet-lease"; }
  echo 'old 1' > "$PROM_TEXTFILE_DIR/claude_acct.prom"
  lease 2
  run "$ACCT" textfile
  assert_success
  assert_output --partial 'fleet-lease cannot tell who holds the lease (exit 2)'
  run cat "$PROM_TEXTFILE_DIR/claude_acct.prom"
  assert_output 'old 1'
  lease 1
  run env PATH="$SANDBOX/bin:/usr/bin:/bin" "$ACCT" textfile
  assert_success
  # not written; `fleet-lease renew` removes the copy (fleet_lease.bats)
  run cat "$PROM_TEXTFILE_DIR/claude_acct.prom"
  assert_output 'old 1'
  # an explicit dir is not the collector's, so it publishes on any machine
  mkdir -p "$SANDBOX/own"
  run "$ACCT" textfile "$SANDBOX/own"
  assert_success
  [ -s "$SANDBOX/own/claude_acct.prom" ]
  lease 0
  run "$ACCT" textfile
  assert_success
  run cat "$PROM_TEXTFILE_DIR/claude_acct.prom"
  assert_line 'claude_account_read_ok{account="main",kind="claude"} 1'
}

# --- models: the catalog a litellm key may call --------------------------
@test "models: a litellm-key source lists the ids its key may call, one a line" {
  src_setup
  sed -i 's|\*/team/info\*) cat|*/v1/models) cat "$SANDBOX/gw/models.$key.json" ;;\n  */team/info*) cat|' "$SANDBOX/bin/curl"
  echo '{"data":[{"id":"m1 (glm)"},{"id":"m1 (kimi)"}]}' > "$SANDBOX/gw/models.sk-res.json"
  run --separate-stderr "$ACCT" models res
  assert_success
  assert_output $'m1 (glm)\nm1 (kimi)'
  # The key went in on stdin, never on the command line.
  run grep -c 'sk-res' "$SANDBOX/curl.argv"
  assert_output 0
}

@test "models: a source that is no litellm-key row exits 3, and an unreadable gateway exits 1" {
  src_setup
  run --separate-stderr "$ACCT" models codex
  assert_failure 3
  run --separate-stderr "$ACCT" models nosuch
  assert_failure 3
  run --separate-stderr "$ACCT" models res
  assert_failure 1
  [[ "$stderr" == *"could not read res's models"* ]] || fail "$stderr"
}

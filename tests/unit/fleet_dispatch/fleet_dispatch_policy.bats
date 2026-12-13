#!/usr/bin/env bats
# fleet-dispatch, item tiers, the policy, the gate, the judge and next_items, and how sprint, requested and idle rows rank.
# One of the tests/unit/fleet_dispatch/*.bats files, split so CI shards can spread them (ar-6688);
# the fixtures and setup they share are in main.bash beside it.

load 'main'

@test "item_tier: an untiered item on a harness project is tier 3, whoever queued it; a tier tag, the text, or another project says otherwise" {
  t() { jq -cn --arg p "$1" --arg tags "$2" --arg title "$3" '{slug: "s", mode: "oneshot", project: $p, tags: $tags, title: $title, task: $title}'; }
  assert_equal "$(item_tier "$(t agent-runtime '' 'chore(hooks): prune them')")" 3
  assert_equal "$(item_tier "$(t notes-cockpit '' 'fix: x')")" 3
  assert_equal "$(item_tier "$(t agent-runtime 'cleanup tier2' 'fix: x')")" 2
  assert_equal "$(item_tier "$(t agent-runtime '' 'fix: x #tier/1')")" 1
  assert_equal "$(item_tier "$(t game '' 'fix: x')")" 1
  assert_equal "$(item_tier "$(t game 'night' 'fix: x')")" 1
  # A hand-added harness item is told the gate at start, and agent-land reads the same answer.
  run item_brief "$(t agent-runtime '' 'chore(hooks): prune them')"
  assert_output --partial 'This is tier 3 (harness or tooling)'
  run item_brief "$(t game '' 'fix: x')"
  refute_output --partial 'This is tier 3'
  agent-queue add --project agent-runtime --slug hand "chore(hooks): prune them" >/dev/null
  run "$REPO_ROOT/.local/bin/fleet-dispatch" item-tier hand
  assert_success
  assert_output 3
  run "$REPO_ROOT/.local/bin/fleet-dispatch" item-tier nosuch
  assert_failure
}

@test "tier3 gate: only rows tier 3 alone holds back; a requested row goes, decisions, devices, the human's machine and lower tiers stay out" {
  pr_lane_ready
  row agent-runtime agent 'requested row' '- [ ] fix the requested row #requested #tier/3'
  row agent-runtime agent 'decide(app): fold it' '- [ ] decide(app): fold it #tier/3'
  row agent-runtime agent 'typed decide' '- [ ] decide(board): fold it #tier/3'
  row agent-runtime agent 'pad run' '- [ ] fix the pad controller switch #tier/3'
  row agent-runtime agent 'waybar row' '- [ ] waybar: fix pulse colours #tier/3'
  row agent-runtime agent 'tier two' '- [ ] fix the tier two row #tier/2'
  row agent-runtime agent 'unclear' '- [ ] fix something somewhere #tier/3'
  row agent-runtime agent 'started' '- [/] fix the started row #tier/3'
  row agent-runtime agent 'untagged' '- [ ] fix the untagged row'
  for k in 'requested row' 'decide(app): fold it' 'typed decide' 'pad run' 'waybar row' 'tier two' 'started' 'untagged'; do pr_lane_verdict "$k"; done
  pr_lane_verdict unclear unclear false

  run t3_rows ''
  assert_equal "$(jq -r .key <<<"$output" | paste -sd,)" 'requested row,unclear,untagged'
  fill
  assert_success
  assert_equal "$(pr_lane_keys)" 'requested row,untagged'
}

@test "tier3 gate: a #requested row takes a slot ahead of an older #high row" {
  pr_lane_ready
  row agent-runtime agent 'retire the hook' '- [ ] retire the dead hook #high'
  row agent-runtime agent 'route the reds' '- [ ] route the reds to owners #requested #low'
  pr_lane_verdict 'retire the hook' timers; pr_lane_verdict 'route the reds' reds
  fill --dry-run --json
  assert_equal "$(jq -r 'select(.state == "ready" and .worker == "tier3") | .key' <<<"$output" | paste -sd,)" 'route the reds,retire the hook'
}

@test "tier3 gate: no area holds a row (two share timers), up to the pass limit: observer rows first, then #high, newest first" {
  pr_lane_ready
  row agent-runtime agent 'add a panel' '- [ ] add a panel for y #high'
  row agent-runtime agent 'shorter briefs' '- [ ] shorter briefs for tier3 items #kpi/board_open #high'
  row agent-runtime agent 'add a column' '- [ ] add a column to z #high'
  row agent-runtime agent 'retire the timer' '- [ ] retire the dead timer #low'
  row agent-runtime agent 'retire the hook' '- [ ] retire the dead hook #low'
  row agent-runtime agent 'add w' '- [ ] add w #low'
  pr_lane_verdict 'add a panel'; pr_lane_verdict 'shorter briefs'; pr_lane_verdict 'add a column'
  pr_lane_verdict 'retire the timer' timers; pr_lane_verdict 'retire the hook' timers; pr_lane_verdict 'add w'

  fill --dry-run --json
  assert_equal "$(jq -r 'select(.state == "ready" and .worker == "tier3") | .key' <<<"$output" | paste -sd,)" 'shorter briefs,add a column,add a panel,add w,retire the hook,retire the timer'
  [ -z "$(ls "$AGENT_QUEUE_DIR/queued" 2>/dev/null)" ] || fail "fill --dry-run queued an item"
  [ "$(state_of 'shorter briefs')" = '- [ ]' ] || fail "fill --dry-run started a row"
  fill
  assert_success
  assert_equal "$(pr_lane_keys)" 'add a column,add a panel,shorter briefs'
  [ "$(state_of 'retire the hook')" = '- [ ]' ] || fail "a fourth row was started"
}

@test "tier3 gate: a typed finding and a #kpi/ row rank as observer rows, the word kpi in a body does not" {
  pr_lane_ready
  row agent-runtime agent 'add a kpi chip' '- [ ] add a kpi: chip to the hub #high'
  row agent-runtime agent 'check kpi' '- [ ] check(kpi): board_open past threshold #low'
  row agent-runtime agent 'tagged' '- [ ] shorter briefs #kpi/ask_answered_pct #low'
  pr_lane_verdict 'add a kpi chip'; pr_lane_verdict 'check kpi'; pr_lane_verdict 'tagged'

  fill --dry-run --json
  # Both observer rows rank ahead of the #high row that only names kpi in its body.
  assert_equal "$(jq -r 'select(.state == "ready" and .worker == "tier3") | .key' <<<"$output" | tail -1)" 'add a kpi chip'
  assert_equal "$(jq -r 'select(.state == "ready" and .worker == "tier3") | .key' <<<"$output" | head -2 | sort | paste -sd,)" 'check kpi,tagged'
}

@test "tier3 gate: a row agent-queue will not take is un-started again" {
  pr_lane_ready
  row agent-runtime agent 'fix it' '- [ ] fix it #tier/3'
  pr_lane_verdict 'fix it'
  mv "$SANDBOX/bin/agent-queue" "$SANDBOX/bin/agent-queue.real"
  stub agent-queue '[ "$1" = add ] && { echo "no room" >&2; exit 1; }; exec "$(dirname "$0")/agent-queue.real" "$@"'
  fill
  assert_output --partial 'could not queue agent-runtime row, un-started: gm-1'
  [ "$(state_of 'fix it')" = '- [ ]' ] || fail "row left started"
}

@test "a promote agent-queue refuses because another live item works the row (exit 8) leaves the row started (ar-6521)" {
  pr_lane_ready
  row agent-runtime agent 'fix it' '- [ ] fix it #tier/3'
  pr_lane_verdict 'fix it'
  mv "$SANDBOX/bin/agent-queue" "$SANDBOX/bin/agent-queue.real"
  stub agent-queue '[ "$1" = add ] && { echo "agent-queue: row gm-1: lander already works that row; its landing closes it" >&2; exit 8; }; exec "$(dirname "$0")/agent-queue.real" "$@"'
  fill
  assert_output --partial 'skip agent-runtime: row left started: row gm-1: lander already works that row'
  [ "$(state_of 'fix it')" = '- [/]' ] || fail "row un-started under the item that works it"
}

@test "tier3 gate: a cancelled tier3 item (default profile, no profile: line) hands its row back" {
  pr_lane_ready
  row agent-runtime agent 'fix it' '- [ ] fix it #tier/3'
  pr_lane_verdict 'fix it'
  fill
  [ "$(state_of 'fix it')" = '- [/]' ] || fail "row not started"
  # Every tier-3 item names its profile now; drop the line to prove the default-profile hand-back still holds.
  sed -i "/^profile: /d" "$(qitem queued gm-1)"
  agent-queue cancel gm-1
  run cmd_reap
  assert_output --partial 'un-started agent-runtime: gm-1 (queue item gm-1 ended cancelled)'
  [ "$(state_of 'fix it')" = '- [ ]' ] || fail "row left started"
}

@test "tier3 gate: the judge reads a new row as tier 3, and its dispatch goes to the gate; its skip does not" {
  pr_lane_ready
  row agent-runtime agent 'fix it' '- [ ] fix it'
  row agent-runtime agent 'vague' '- [ ] fix something'
  stub judge-stub 'printf "%s" "$2" > "$NOTES_FIXTURE/prompt"; cat "$NOTES_FIXTURE/judge.out"'
  cat > "$NOTES_FIXTURE/judge.out" <<'J'
{"verdicts":[{"project": "agent-runtime", "lane": "agent", "key": "fix it", "tier": 3, "size": "S", "area": "hooks", "clear": true, "agent_only": true, "verdict": "dispatch", "rule": "fits", "reason": "tier 3"},
{"project": "agent-runtime", "lane": "agent", "key": "vague", "tier": 3, "size": "S", "area": "hooks", "clear": false, "agent_only": true, "verdict": "skip", "rule": "unclear", "reason": "not clear"}]}
J
  fill
  assert_success
  # an untagged agent-runtime row goes to the judge as its tier-3 copy, so tier 3 is the highest it may dispatch at
  grep -qF '"key":"fix it"' "$NOTES_FIXTURE/prompt" || fail "$(cat "$NOTES_FIXTURE/prompt")"
  grep -F '"key":"fix it"' "$NOTES_FIXTURE/prompt" | grep -qF '"tier":3' || fail "$(cat "$NOTES_FIXTURE/prompt")"
  assert_equal "$(pr_lane_keys)" 'fix it'
}

@test "policy_sig: a workers.json edit keeps every verdict fresh; a policy edit that keeps the rule is not judged again" {
  project game beta "$SANDBOX/repos/game"
  row game agent 'judged' "- [ ] judged $T"
  verdict game agent 'judged' skip
  echo '{"fleet": {"max_tier": 1, "lane": "agent"}}' > "$DISPATCH_WORKERS"
  run cmd_candidates
  assert_output ''
  echo 'policy v3' >> "$DISPATCH_POLICY"
  # 2026-11-07: re-judging every unchanged row after an edit spent the judge's day budget by 06:20.
  run cmd_candidates
  assert_output ''
  # The edit voids nothing: the old verdict still counts as the row's verdict.
  run cmd_suggest --json
  assert_equal "$(jq -r .verdict <<<"$output")" skip
}

@test "policy rename: a verdict whose rule id left the policy reads unjudged and is judged again, one whose id stays keeps its verdict (ar-4831)" {
  # #3255 removed the alpha rule but kept the id (stage), so 576 rows kept their "Size M at alpha" skip. A changed rule gets a new id.
  printf '%s\n' '- (stage-scope) the row is more than its project stage allows' >> "$DISPATCH_POLICY"
  project game alpha "$SANDBOX/repos/game"
  row game agent 'kept' "- [ ] kept $T"
  row game agent 'stale' "- [ ] stale $T"
  mkdir -p "$FLEET_DISPATCH_DIR"
  jq -cn --arg sig "made-under-an-older-policy" --arg k kept --arg l "$(line_of game agent kept)" \
    '{project: "game", lane: "agent", key: $k, verdict: "skip", rule: "stage-scope", reason: "r", policy: $sig, line: $l}' >> "$FLEET_DISPATCH_DIR/verdicts.jsonl"
  jq -cn --arg sig "made-under-an-older-policy" --arg k stale --arg l "$(line_of game agent stale)" \
    '{project: "game", lane: "agent", key: $k, verdict: "skip", rule: "stage", reason: "Size M at alpha", policy: $sig, line: $l}' >> "$FLEET_DISPATCH_DIR/verdicts.jsonl"
  run cmd_candidates
  assert_success
  assert_equal "$(jq -r .key <<<"$output" | paste -sd,)" 'stale'
  run cmd_suggest --json
  assert_equal "$(jq -r '"\(.key)=\(.verdict)"' <<<"$output" | paste -sd' ')" 'kept=skip stale=unjudged'
}

@test "skip TTL: an agent-lane skip older than DISPATCH_SKIP_TTL_HOURS reads unjudged and is judged again, a newer one and a human-lane one hold (ar-1282)" {
  # 2026-11-30: 56 open rows sat on cached skips, one trader skip still read "today is 11-26".
  printf '%s\n' '- (stage-scope) the row is more than its project stage allows' >> "$DISPATCH_POLICY"
  project game alpha "$SANDBOX/repos/game"
  row game agent 'fresh' "- [ ] fresh $T"
  row game agent 'old' "- [ ] old $T"
  mkdir -p "$FLEET_DISPATCH_DIR"
  for k in fresh old; do
    if [ "$k" = fresh ]; then at=$(date -d '-1 hour' '+%Y-%m-%dT%H:%M:%S%:z'); else at=$(date -d '-13 hours' '+%Y-%m-%dT%H:%M:%S%:z'); fi
    jq -cn --arg sig "$(policy_sig)" --arg k "$k" --arg l "$(line_of game agent "$k")" --arg at "$at" \
      '{project: "game", lane: "agent", key: $k, verdict: "skip", rule: "stage-scope", reason: "waits on a deploy", policy: $sig, line: $l, at: $at}' >> "$FLEET_DISPATCH_DIR/verdicts.jsonl"
  done
  DISPATCH_SKIP_TTL_HOURS=12 run cmd_candidates
  assert_success
  assert_equal "$(jq -r .key <<<"$output" | paste -sd,)" 'old'
  DISPATCH_SKIP_TTL_HOURS=12 run cmd_suggest --json
  assert_equal "$(jq -r '"\(.key)=\(.verdict)"' <<<"$output" | paste -sd' ')" 'fresh=skip old=unjudged'
  # a human-lane skip holds past the TTL: the row is already on the person's sheet, so judging it again buys nothing
  jq -cn --arg at "$(date -d '-13 hours' '+%Y-%m-%dT%H:%M:%S%:z')" \
    '{project: "game", lane: "human", key: "sheet", verdict: "skip", rule: "needs-person", reason: "a person signs", at: $at}' >> "$FLEET_DISPATCH_DIR/verdicts.jsonl"
  DISPATCH_SKIP_TTL_HOURS=12 run latest_verdicts
  assert_equal "$(jq -r '"\(.lane)/\(.key)"' <<<"$output" | sort | paste -sd,)" 'agent/fresh,human/sheet'
  # 0 is off: both skips hold
  DISPATCH_SKIP_TTL_HOURS=0 run cmd_candidates
  assert_equal "$output" ''
}

@test "judge: a reply that names no rule is an error record, and the verdict from an older policy stays in force" {
  stub judge-stub 'printf "%s\n" "{\"verdicts\":[{\"project\":\"game\",\"lane\":\"agent\",\"key\":\"olddisp\",\"verdict\":\"skip\",\"rule\":\"nope\"}]}"'
  project game beta "$SANDBOX/repos/game"
  row game agent 'olddisp' "- [ ] olddisp $T"
  verdict game agent 'olddisp' dispatch
  echo 'policy v2' >> "$DISPATCH_POLICY"
  run judge "$(jq -nc --arg l "$(line_of game agent olddisp)" '{project:"game",stage:"beta",lane:"agent",key:"olddisp",text:"- [ ] olddisp",prio:1,line:$l}')"
  assert_equal "$(jq -r 'select(.key == "olddisp") | .verdict' "$FLEET_DISPATCH_DIR/verdicts.jsonl" | paste -sd,)" 'dispatch,error'
  assert_equal "$(latest_verdicts | jq -r 'select(.key == "olddisp") | .verdict')" dispatch
}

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

@test "store reads fail closed: a stale binary without the op makes the tier 3, the judge refuse, the gate the whole reason, and the Stopped read warn" {
  dispatch_store() { echo "fleet-dispatch store: unknown op $1" >&2; return 2; }
  assert_equal "$(item_tier '{"project": "game", "title": "fix: x"}')" 3
  run policy_sig
  assert_failure
  assert_equal "$(held_short 'budget: out (until 09:00)' 2>/dev/null)" 'budget: out (until 09:00)'
  assert_equal "$(held_short '' 2>&1)" ''
  # a store that answers with nothing (a reason that is all notes) keeps the reason, with no warning
  dispatch_store() { :; }
  assert_equal "$(held_short 'budget: out (until 09:00)' 2>&1)" 'budget: out (until 09:00)'
  dispatch_store() { echo "fleet-dispatch store: unknown op $1" >&2; return 2; }
  run stopped_line
  assert_equal "$status" 2
  assert_output --partial 'a standing hold is unknown'
}

@test "report: a policy path only the conf sets is the one its sig hashes, as the judge's bash stamps it" {
  local other="$SANDBOX/other-policy.md"
  printf '%s\n' 'policy' '- (fits) another file' > "$other"
  unset DISPATCH_POLICY
  dispatch_conf "DISPATCH_POLICY=$other"
  row game agent 'conf policy' "- [ ] conf policy $T"
  DISPATCH_POLICY="$other" verdict game agent 'conf policy' dispatch
  run "$REPO_ROOT/.local/bin/fleet-dispatch" report
  assert_success
  assert_output --partial 'conf policy'
  refute_output --partial 'stale: policy changed'
  # NEGATIVE CONTROL: the same verdict under an edited policy file reads stale
  echo 'policy v2' >> "$other"
  run "$REPO_ROOT/.local/bin/fleet-dispatch" report
  assert_output --partial 'stale: policy changed'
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

  run walk_store t3 ''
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

@test "tier3 gate: one row an area, as a day row (two share timers, the second waits): observer rows first, then #high, newest first" {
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
  assert_equal "$(jq -r 'select(.state == "ready" and .worker == "tier3") | .key' <<<"$output" | paste -sd,)" 'shorter briefs,add a column,add a panel,add w,retire the hook'
  [ -z "$(ls "$AGENT_QUEUE_DIR/queued" 2>/dev/null)" ] || fail "fill --dry-run queued an item"
  [ "$(state_of 'shorter briefs')" = '- [ ]' ] || fail "fill --dry-run started a row"
  fill
  assert_success
  # A real fill queues every pick the dry run named; the second timers row still waits.
  assert_equal "$(pr_lane_keys)" 'add a column,add a panel,add w,retire the hook,shorter briefs'
  [ "$(state_of 'retire the timer')" = '- [ ]' ] || fail "the second row of one area was started"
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
  assert_equal "$(jq -r 'select(.state == "ready" and .worker == "tier3") | .key' <<<"$output" | awk 'NR<=2' | sort | paste -sd,)" 'check kpi,tagged'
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
  agent-queue drop gm-1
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
{"verdicts":[{"project": "agent-runtime", "owner": "agent", "key": "fix it", "tier": 3, "size": "S", "area": "hooks", "clear": true, "agent_only": true, "verdict": "dispatch", "rule": "fits", "reason": "tier 3"},
{"project": "agent-runtime", "owner": "agent", "key": "vague", "tier": 3, "size": "S", "area": "hooks", "clear": false, "agent_only": true, "verdict": "skip", "rule": "unclear", "reason": "not clear"}]}
J
  fill
  assert_success
  # an untagged agent-runtime row goes to the judge as its tier-3 copy, so tier 3 is the highest it may dispatch at
  grep -qF '"key":"fix it"' "$NOTES_FIXTURE/prompt" || fail "$(cat "$NOTES_FIXTURE/prompt")"
  grep -qF '"tier":3' <<<"$(grep -F '"key":"fix it"' "$NOTES_FIXTURE/prompt")" || fail "$(cat "$NOTES_FIXTURE/prompt")"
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
    '{project: "game", owner: "agent", key: $k, verdict: "skip", rule: "stage-scope", reason: "r", policy: $sig, line: $l}' >> "$FLEET_DISPATCH_DIR/verdicts.jsonl"
  jq -cn --arg sig "made-under-an-older-policy" --arg k stale --arg l "$(line_of game agent stale)" \
    '{project: "game", owner: "agent", key: $k, verdict: "skip", rule: "stage", reason: "Size M at alpha", policy: $sig, line: $l}' >> "$FLEET_DISPATCH_DIR/verdicts.jsonl"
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
      '{project: "game", owner: "agent", key: $k, verdict: "skip", rule: "stage-scope", reason: "waits on a deploy", policy: $sig, line: $l, at: $at}' >> "$FLEET_DISPATCH_DIR/verdicts.jsonl"
  done
  DISPATCH_SKIP_TTL_HOURS=12 run cmd_candidates
  assert_success
  assert_equal "$(jq -r .key <<<"$output" | paste -sd,)" 'old'
  DISPATCH_SKIP_TTL_HOURS=12 run cmd_suggest --json
  assert_equal "$(jq -r '"\(.key)=\(.verdict)"' <<<"$output" | paste -sd' ')" 'fresh=skip old=unjudged'
  # a human-lane skip holds past the TTL: the row is already on the person's sheet, so judging it again buys nothing
  jq -cn --arg at "$(date -d '-13 hours' '+%Y-%m-%dT%H:%M:%S%:z')" \
    '{project: "game", owner: "human", key: "sheet", verdict: "skip", rule: "needs-person", reason: "a person signs", at: $at}' >> "$FLEET_DISPATCH_DIR/verdicts.jsonl"
  DISPATCH_SKIP_TTL_HOURS=12 run latest_verdicts
  assert_equal "$(jq -r '"\(.owner)/\(.key)"' <<<"$output" | sort | paste -sd,)" 'agent/fresh,human/sheet'
  # 0 is off: both skips hold
  DISPATCH_SKIP_TTL_HOURS=0 run cmd_candidates
  assert_equal "$output" ''
}

@test "judge: a reply that names no rule is an error record, and the verdict from an older policy stays in force" {
  stub judge-stub 'printf "%s\n" "{\"verdicts\":[{\"project\":\"game\",\"owner\":\"agent\",\"key\":\"olddisp\",\"verdict\":\"skip\",\"rule\":\"nope\"}]}"'
  project game beta "$SANDBOX/repos/game"
  row game agent 'olddisp' "- [ ] olddisp $T"
  verdict game agent 'olddisp' dispatch
  echo 'policy v2' >> "$DISPATCH_POLICY"
  run judge "$(jq -nc --arg l "$(line_of game agent olddisp)" '{project:"game",stage:"beta",owner:"agent",key:"olddisp",text:"- [ ] olddisp",prio:1,line:$l}')"
  assert_equal "$(jq -r 'select(.key == "olddisp") | .verdict' "$FLEET_DISPATCH_DIR/verdicts.jsonl" | paste -sd,)" 'dispatch,error'
  assert_equal "$(latest_verdicts | jq -r 'select(.key == "olddisp") | .verdict')" dispatch
}

@test "judge asks across projects: each project's best row, then each one's next" {
  # the first call's prompt: the rows it leaves out are asked for again in a second one
  stub judge-stub '[ -e "$NOTES_FIXTURE/prompt" ] || printf "%s" "$2" > "$NOTES_FIXTURE/prompt"
    printf "%s\n" "{\"verdicts\":[{\"project\":\"p\",\"owner\":\"human\",\"key\":\"p1\",\"verdict\":\"skip\",\"rule\":\"unclear\"}]}"'
  run judge '{"project":"p","stage":"prod","owner":"human","key":"p1","text":"- [ ] p1","prio":1}
{"project":"p","stage":"prod","owner":"human","key":"p2","text":"- [ ] p2","prio":1}
{"project":"p","stage":"prod","owner":"human","key":"p3","text":"- [ ] p3","prio":1}
{"project":"a","stage":"alpha","owner":"human","key":"a1","text":"- [ ] a1","prio":2}'
  assert_success
  # Rank alone would send p1, p2, p3 and a1 last.
  assert_equal "$(grep -o '"key":"[a-z0-9]*"' "$NOTES_FIXTURE/prompt" | cut -d'"' -f4 | paste -sd, -)" 'p1,a1,p2,p3'
}

@test "judge: a cleanup row goes first within a round, never ahead of it" {
  # the first call's prompt: the rows it leaves out are asked for again in a second one
  stub judge-stub '[ -e "$NOTES_FIXTURE/prompt" ] || printf "%s" "$2" > "$NOTES_FIXTURE/prompt"
    printf "%s\n" "{\"verdicts\":[{\"project\":\"p\",\"owner\":\"human\",\"key\":\"p1\",\"verdict\":\"skip\",\"rule\":\"unclear\"}]}"'
  run judge '{"project":"p","stage":"prod","owner":"human","key":"p1","text":"- [ ] p1","prio":1,"cleanup":0}
{"project":"p","stage":"prod","owner":"human","key":"p2","text":"- [ ] p2","prio":1,"cleanup":0}
{"project":"p","stage":"prod","owner":"human","key":"p3","text":"- [ ] p3","prio":1,"cleanup":0}
{"project":"a","stage":"alpha","owner":"human","key":"a1","text":"- [ ] a1","prio":0}'
  assert_success
  # Cleanup ahead of the rounds sent p1, p2, p3 and a1 last.
  assert_equal "$(grep -o '"key":"[a-z0-9]*"' "$NOTES_FIXTURE/prompt" | cut -d'"' -f4 | paste -sd, -)" 'p1,a1,p2,p3'
}

@test "gate names every closed gate, room's own reason included; a dispatch hold is the only answer when it holds" {
  acct
  echo '99.00 99.00 99.00 1/1 1' > "$DISPATCH_LOADAVG"
  run gate
  assert_output --regexp '^no account has room under its weekly pace and after its live sessions, and no other source has room; load 99.00 on [0-9]+ cores is over the [0-9.]+ pace$'
  stub claude-acct 'exit 2'
  run gate
  assert_output --partial 'account usage unreadable (claude-acct room --json gave no answer); load 99.00'
  # A check that prints no hold line (the real one always prints it on exit 1) is a switch nobody can read.
  stub agent-hold 'exit 1'
  run gate
  assert_output 'held (agent-hold dispatch) by agent-hold: agent-hold check dispatch failed, so the switch cannot be read'
  stub agent-hold 'echo "held: dispatch since 2026-11-12T09:04:57-0800 by binks: load 72.9; no new sessions"; exit 1'
  run gate
  assert_output 'held (agent-hold dispatch) by binks: load 72.9; no new sessions'
}

# session-snapshot up releases its dispatch hold once it hands the reopens to the walk (ar-3601): the
# walk itself keeps a pass from starting new work while it runs, and a walk that ended holds nothing.
@test "gate reads closed while a restore walk runs, and open once it ends" {
  acct
  echo "activating" > "$NOTES_FIXTURE/systemctl.show.fleet-restore.service.ActiveState"
  run gate
  assert_output --partial 'a restore walk is reopening sessions (fleet-restore.service;'
  echo "inactive" > "$NOTES_FIXTURE/systemctl.show.fleet-restore.service.ActiveState"
  run gate
  refute_output --partial 'restore walk'
}

@test "red: a red item merges its own PR: no --pr-only, and its brief names fix-red" {
  project game beta "$SANDBOX/repos/game"
  stub wt 'printf "%s\n" "$WT_NEW_CMD" >> "$NOTES_FIXTURE/cmds.log"; echo "game-agent-1"'
  agent-queue add --project game --slug r --tags 'red cause:ab12' "fix r"
  cmd_start --item r >/dev/null || fail "start r"
  run cat "$NOTES_FIXTURE/cmds.log"
  assert_output --partial '/one-shot fix r'
  refute_output --partial '--pr-only'
  assert_output --partial 'read ~/.claude/skills/fix-red/SKILL.md first'
  assert_output --partial 'Merge with agent-land <N>'
  refute_output --partial 'this is its escalation'
  # reflective-penguin P2: triage's escalation of a red whose fixes did not hold is the root-cause pass
  : > "$NOTES_FIXTURE/cmds.log"
  agent-queue add --project game --slug r2 --tags 'red cause:cd34 escalate retry:r' "fix r again" >/dev/null
  cmd_start --item r2 >/dev/null || fail "start r2"
  run cat "$NOTES_FIXTURE/cmds.log"
  assert_output --partial 'this is its escalation: before any fix, do the root-cause pass of fix-red section 3'
  refute_output --partial 'this is its cause item'
  # ar-6018: a cause item's brief lists each earlier fix's PR, read from the queue by fleet-triage triage --backs
  : > "$NOTES_FIXTURE/cmds.log"
  stub fleet-triage "echo \"\$*\" >> '$NOTES_FIXTURE/fb.log'; printf 'ar-1\to/r#5\t2026-11-20T00:00:00Z\nar-3\to/r#6\t2026-11-21T00:00:00Z\nprobe\t/st/links.out\n'"
  agent-queue add --project game --slug r3 --tags 'red watch cause:ef56 cause retry:ar-1,ar-3' "check(watch): links tripped since x" >/dev/null
  cmd_start --item r3 >/dev/null || fail "start r3"
  run cat "$NOTES_FIXTURE/fb.log"
  assert_output --regexp '^triage --backs ef56 [0-9]+ links$'
  run cat "$NOTES_FIXTURE/cmds.log"
  assert_output --partial 'came back after each earlier close: o/r#5 (item ar-1, finished 2026-11-20T00:00:00Z), o/r#6 (item ar-3, finished 2026-11-21T00:00:00Z). So this is its cause item, the one owner of the loop'
  assert_output --partial 'before and after (fix-red step 5); the probe output now is in /st/links.out. Before any fix'
  refute_output --partial 'for an alert'
  # an alert's cause item names its rule's for: and threshold as the check that may be wrong
  : > "$NOTES_FIXTURE/cmds.log"
  agent-queue add --project game --slug r4 --tags 'red alert cause:ab9f cause retry:ar-1,ar-3' "check(alert): Drift on h1" >/dev/null
  cmd_start --item r4 >/dev/null || fail "start r4"
  run cat "$NOTES_FIXTURE/cmds.log"
  assert_output --partial 'what it counts; for an alert, its rule'
  assert_output --partial 'for: duration or threshold), not the system'
  # ar-6929: a final item's brief carries what each earlier try recorded, and how to name a human-only step
  : > "$NOTES_FIXTURE/cmds.log"
  agent-queue add --project game --slug f1 --tags 'red cause:gh78' "fix f" >/dev/null
  agent-queue move f1 done --status cancelled --why 'the cron never ran' >/dev/null
  agent-queue add --project game --slug f2 --tags 'red cause:gh78 final retry:f1' "fix f last" >/dev/null
  cmd_start --item f2 >/dev/null || fail "start f2"
  run cat "$NOTES_FIXTURE/cmds.log"
  assert_output --partial 'so this is its final item: triage queues none after it. What each earlier item found: f1: the cron never ran.'
  assert_output --partial 'close this item with agent-queue move f2 done --status cancelled --why'
  refute_output --partial 'this is its escalation'
}

@test "promote: --model pins the item's model, as triage's escalation does; without it the item names none" {
  project game beta "$SANDBOX/repos/game"
  row game agent 'deep one' '- [ ] deep one <!-- id:gm-8 -->'
  run "$REPO_ROOT/.local/bin/fleet-dispatch" promote --agent --project game --profile bnb --model opus --raw '- [ ] deep one <!-- id:gm-8 -->'
  assert_success
  run agent-queue show gm-8
  assert_line 'model: opus'
  # NEGATIVE CONTROL: a plain promote leaves the model to the lane
  row game agent 'plain one' '- [ ] plain one <!-- id:gm-9 -->'
  run "$REPO_ROOT/.local/bin/fleet-dispatch" promote --agent --project game --profile bnb --raw '- [ ] plain one <!-- id:gm-9 -->'
  assert_success
  run agent-queue show gm-9
  refute_line --partial 'model:'
}

# ar-7194: a privacy or terms draft the judge dispatched under legal-pr stops at its PR, parked for the human
@test "legal-pr: promote tags a row the judge dispatched under legal-pr, and only that rule" {
  echo '- (legal-pr) a privacy draft' >> "$DISPATCH_POLICY"
  project game beta "$SANDBOX/repos/game"
  row game agent 'privacy draft' '- [ ] docs(docs): privacy and terms pages <!-- id:gm-20 -->'
  verdict game agent gm-20 dispatch
  jq -c 'if .key == "gm-20" then .rule = "legal-pr" else . end' "$FLEET_DISPATCH_DIR/verdicts.jsonl" > "$SANDBOX/v" && mv "$SANDBOX/v" "$FLEET_DISPATCH_DIR/verdicts.jsonl"
  run "$REPO_ROOT/.local/bin/fleet-dispatch" promote --agent --project game --profile bnb --raw '- [ ] docs(docs): privacy and terms pages <!-- id:gm-20 -->'
  assert_success
  run agent-queue show gm-20
  assert_line --regexp '^tags: .*legal-pr'
  # NEGATIVE CONTROL: the same row under `fits` is an ordinary item
  row game agent 'plain docs' '- [ ] docs(docs): plain <!-- id:gm-21 -->'
  verdict game agent gm-21 dispatch
  run "$REPO_ROOT/.local/bin/fleet-dispatch" promote --agent --project game --profile bnb --raw '- [ ] docs(docs): plain <!-- id:gm-21 -->'
  assert_success
  run agent-queue show gm-21
  refute_line --partial 'legal-pr'
}

@test "legal-pr: a restart with no verdict in force still reads the row's earlier item's tag" {
  project game beta "$SANDBOX/repos/game"
  local k
  for k in 'gm-22 legal-pr' 'gm-23 docs'; do   # gm-23, whose earlier item has no such tag, is the negative control
    agent-queue add --project game --slug "${k% *}" --from "board:game:${k% *}" --tags "${k#* }" "docs(docs): privacy pages" >/dev/null
    agent-queue move "${k% *}" done --status ok >/dev/null 2>&1
    row game agent "${k% *}" "- [/] docs(docs): privacy pages <!-- id:${k% *} -->"
    run cmd_promote --agent --project game --profile bnb --restart --raw "- [/] docs(docs): privacy pages <!-- id:${k% *} -->"
    assert_success
  done
  assert_equal "$(agent-queue list --state queued --json | jq -r '"\(.slug) \(.tags // "")"' | sort | paste -sd,)" 'gm-22 legal-pr,gm-23 '
}

@test "legal-pr: the brief runs --pr-only with compliance-counsel and parks the PR with pr_owner human" {
  project game beta "$SANDBOX/repos/game"
  stub wt 'printf "%s\n" "$WT_NEW_CMD" >> "$NOTES_FIXTURE/cmds.log"; echo "game-agent-1"'
  agent-queue add --project game --slug lp --tags 'legal-pr tier2' "docs(docs): privacy and terms pages" >/dev/null
  cmd_start --item lp >/dev/null || fail "start lp"
  run cat "$NOTES_FIXTURE/cmds.log"
  assert_output --partial '/one-shot --pr-only docs(docs): privacy and terms pages'
  assert_output --partial 'compliance-counsel'
  assert_output --partial 'pr=<owner>/<repo>#<N> pr_owner=human; agent-queue move lp review'
  refute_output --partial 'Merge with agent-land'
  # NEGATIVE CONTROL: without the tag the same text merges its own PR and sets no owner
  : > "$NOTES_FIXTURE/cmds.log"
  agent-queue add --project game --slug lq --tags 'tier2' "docs(docs): privacy and terms pages" >/dev/null
  cmd_start --item lq >/dev/null || fail "start lq"
  run cat "$NOTES_FIXTURE/cmds.log"
  refute_output --partial '--pr-only'
  refute_output --partial 'pr_owner=human'
  assert_output --partial 'Merge with agent-land <N>'
}

# hc-2205: a human-merge row held for its auth words alone, which the judge dispatched under auth-pr, starts PR-only
@test "auth-pr: only an auth-only row judged under auth-pr passes the tier-3 gate, and promote tags it" {
  pr_lane_ready
  echo '- (auth-pr) login or access-control work' >> "$DISPATCH_POLICY"
  row agent-runtime agent 'auth judged' '- [ ] feat(web): a read-only login page in src/auth.rs #tier/3'
  row agent-runtime agent 'auth fits' '- [ ] feat(web): a logout link beside the oauth2 button #tier/3'
  row agent-runtime agent 'auth unjudged' '- [ ] feat(web): show the user name after auth #tier/3'
  row agent-runtime agent 'auth secret' '- [ ] feat(web): move the auth secret into config #tier/3'
  pr_lane_verdict 'auth judged' web; pr_lane_verdict 'auth fits' web2; pr_lane_verdict 'auth secret' web3
  jq -c 'if .key == "auth judged" or .key == "auth secret" then .rule = "auth-pr" else . end' "$FLEET_DISPATCH_DIR/verdicts.jsonl" > "$SANDBOX/v" && mv "$SANDBOX/v" "$FLEET_DISPATCH_DIR/verdicts.jsonl"

  run walk_store t3 ''
  assert_success
  assert_equal "$(jq -r .key <<<"$output" | paste -sd,)" 'auth judged'
  # The judge's walk sees the unjudged auth row too, so it can name auth-pr; a secret word beside auth keeps it out.
  run walk_store t3 '' judging
  assert_equal "$(jq -r .key <<<"$output" | sort | paste -sd,)" 'auth fits,auth judged,auth unjudged'
  # NEGATIVE CONTROL: the row with no auth-pr verdict still reads as the human's to merge
  # (the walk names the auth-pr line for a row a word holds; the t3 walk above takes it only under the verdict)
  assert_equal "$(walk_of '- [ ] feat(web): a read-only login page in src/auth.rs #tier/3')" '|tier3 skip: auth|tier3 only: the tier-3 gate takes it under auth-pr, as a PR the human merges'
  assert_equal "$(walk_of '- [ ] feat(web): show the user name after auth #tier/3')" '|tier3 skip: auth|tier3 only: the tier-3 gate takes it under auth-pr, as a PR the human merges'
  # auth-pr lets through words alone: the same auth-pr row tagged #needs/human-merge stays the human's (P5, ar-10077)
  assert_equal "$(walk_of '- [ ] feat(web): a read-only login page in src/auth.rs #tier/3 #needs/human-merge')" '|tier3 skip: #needs/human-merge|'
  sed -i 's|src/auth.rs #tier/3$|& #needs/human-merge|' "$NOTES_FIXTURE/rows.agent-runtime.agent"
  run walk_store t3 ''
  assert_success
  assert_output ''
  sed -i 's| #needs/human-merge$||' "$NOTES_FIXTURE/rows.agent-runtime.agent"

  # The unjudged auth row reaches the judge, which here skips it, so it stays off the queue.
  stub judge-stub 'printf "%s" "$2" > "$NOTES_FIXTURE/prompt"; cat "$NOTES_FIXTURE/judge.out"'
  echo '{"verdicts":[{"project": "agent-runtime", "owner": "agent", "key": "auth unjudged", "tier": 3, "size": "S", "area": "web", "clear": false, "agent_only": true, "verdict": "skip", "rule": "unclear", "reason": "not clear"}]}' > "$NOTES_FIXTURE/judge.out"
  fill
  assert_success
  grep -qF '"key":"auth unjudged"' "$NOTES_FIXTURE/prompt" || fail "$(cat "$NOTES_FIXTURE/prompt")"
  assert_equal "$(pr_lane_keys)" 'auth judged'
  run agent-queue list --json --state queued
  assert_output --partial 'auth-pr'
}

@test "auth-pr: every auth word is a skip_words word, and a key or secret word beside one keeps the row off auth-pr" {
  pr_lane_ready
  local w i=0
  for w in auth oauth oauth2 authn authz authentication authorization; do
    grep -qiE "$DISPATCH_T3_SKIP_WORDS" <<<"fix the $w check" || fail "$w is no skip word"
    row agent-runtime agent "auth $((i += 1))" "- [ ] feat(web): fix the $w check #tier/3"
  done
  # NEGATIVE CONTROL: other words of the list are never auth-pr's
  for w in 'the auth token secret' 'auth for prod' 'auth api key' 'the auth billing page' 'the sudo prompt'; do
    row agent-runtime agent "no $((i += 1))" "- [ ] feat(web): fix $w #tier/3"
  done
  # The judge's walk passes any row that names auth words alone, so it lists those and no other.
  run walk_store t3 '' judging
  assert_success
  assert_equal "$(jq -r .key <<<"$output" | sort | paste -sd,)" 'auth 1,auth 2,auth 3,auth 4,auth 5,auth 6,auth 7'
}

@test "auth-pr: the brief runs --pr-only with a security-engineer review and parks the PR with pr_owner human" {
  project game beta "$SANDBOX/repos/game"
  stub wt 'printf "%s\n" "$WT_NEW_CMD" >> "$NOTES_FIXTURE/cmds.log"; echo "game-agent-1"'
  agent-queue add --project game --slug ap --tags 'auth-pr tier3' "feat(web): a read-only login page" >/dev/null
  cmd_start --item ap >/dev/null || fail "start ap"
  run cat "$NOTES_FIXTURE/cmds.log"
  assert_output --partial '/one-shot --pr-only feat(web): a read-only login page'
  assert_output --partial 'security-engineer'
  assert_output --partial 'Review: security-engineer and /code-review high'
  assert_output --partial 'pr=<owner>/<repo>#<N> pr_owner=human; agent-queue move ap review'
  refute_output --partial 'Merge with agent-land'
  # NEGATIVE CONTROL: without the tag the same text merges its own PR and sets no owner
  : > "$NOTES_FIXTURE/cmds.log"
  agent-queue add --project game --slug aq --tags 'tier3' "feat(web): a read-only login page" >/dev/null
  cmd_start --item aq >/dev/null || fail "start aq"
  run cat "$NOTES_FIXTURE/cmds.log"
  refute_output --partial '--pr-only'
  refute_output --partial 'pr_owner=human'
  refute_output --partial 'security-engineer'
}

@test "canary: a canary item starts on its task as written: no /one-shot and no PR or landing lines" {
  project game beta "$SANDBOX/repos/game"
  stub wt 'printf "%s\n" "$WT_NEW_CMD" >> "$NOTES_FIXTURE/cmds.log"; echo "game-agent-1"'
  agent-queue add --project game --slug c --from canary --tags canary "Canary eval c: run fleet-bench canary start c" >/dev/null
  cmd_start --item c >/dev/null || fail "start c"
  run cat "$NOTES_FIXTURE/cmds.log"
  assert_output --regexp 'bypassPermissions Canary\\ eval\\ c:\\ run\\ fleet-bench\\ canary\\ start\\ c$'
  refute_output --partial '/one-shot'
  refute_output --partial 'Run agent-land in the foreground'
  refute_output --partial 'PR body'
}

@test "red: a plain item's brief does not name fix-red" {
  project game beta "$SANDBOX/repos/game"
  stub wt 'printf "%s\n" "$WT_NEW_CMD" >> "$NOTES_FIXTURE/cmds.log"; echo "game-agent-1"'
  agent-queue add --project game --slug p --tags 'ui' "fix p"
  cmd_start --item p >/dev/null || fail "start p"
  run cat "$NOTES_FIXTURE/cmds.log"
  refute_output --partial 'fix-red'
}

@test "next_items keeps the queue's order (agent-queue owns it) and keeps a gateway one" {
  runnable() {
    printf '%s\n' '{"slug":"r1","tags":"red"}' '{"slug":"c","tags":"cleanup"}' '{"slug":"g","agent":"lazer"}' '{"slug":"a"}'
  }
  run next_items
  assert_success
  assert_equal "$(jq -r .slug <<<"$output" | tr '\n' ' ')" 'r1 c g a '
}

@test "next_items from the real queue: a low red, then the high items by queued time; a cleanup tag does not reorder" {
  project game beta "$SANDBOX/repos/game"
  agent-queue add --project game --slug plain "plain"
  agent-queue add --project game --slug tidy --tags cleanup "tidy"
  agent-queue add --project game --slug broke --priority low --tags 'red cause:ab12' "broke"
  stub fleet-presence 'echo away 0 x'
  run next_items
  assert_success
  assert_equal "$(jq -r .slug <<<"$output" | tr '\n' ' ')" 'broke plain tidy '
}

@test "next_items from the real queue: a sprint item goes after red and urgent, before the project rank and a plain high item" {
  project game beta "$SANDBOX/repos/game"
  agent-queue add --project game --slug plain "plain"
  agent-queue add --project game --slug sp --tags sprint "sprint row"
  agent-queue add --project game --slug urg --priority urgent "urgent"
  agent-queue add --project game --slug broke --priority low --tags 'red cause:ab12' "broke"
  stub fleet-presence 'echo away 0 x'
  run next_items
  assert_success
  assert_equal "$(jq -r .slug <<<"$output" | tr '\n' ' ')" 'broke urg sp plain '
}

@test "sprint rank: a row an open sprint holds is picked ahead of an urgent row of another project, and its item carries the sprint tag" {
  export DISPATCH_PROFILES=bnb
  project game beta "$SANDBOX/repos/game"
  project app beta "$SANDBOX/repos/app"
  # app sorts before game on a tie, so the sprint row belongs to game: only the sprint rank can put it first.
  row app human ap-1 "- [ ] fix(app): menu text #urgent $T <!-- id:ap-1 -->"
  row game human gm-9 "- [ ] fix(game): crash on load #high $T <!-- id:gm-9 -->"
  verdict app human ap-1 dispatch S 1 menu
  verdict game human gm-9 dispatch S 1 crash
  # Negative control: with no sprint in the feed the other project's row is next.
  assert_equal "$(picks_order)" 'ap-1 gm-9'
  # A sprint of game with the row open and one done, and a queued sprint of app that has not started.
  jq -nc '[{project: "game", queued: false, tasks: [{id: "gm-9", state: "open"}, {id: "gm-8", state: "done"}]},
           {project: "app", queued: true, tasks: [{id: "ap-1", state: "open"}]}]' > "$NOTES_FIXTURE/board.sprints"
  assert_equal "$(picks_order)" 'gm-9 ap-1'
  DRY=0 JUDGE_RC='' fill_day
  [ -n "$(qitem queued gm-9)" ] || fail "the sprint row was not queued: $(ls "$AGENT_QUEUE_DIR/queued")"
  ! grep -q '^tags:.*sprint' "$(qitem queued ap-1)" || fail "a queued sprint's row ranked as the open sprint's: $(cat "$(qitem queued ap-1)")"
  grep -q '^tags:.*sprint' "$(qitem queued gm-9)" || fail "the item has no sprint tag: $(cat "$(qitem queued gm-9)")"
}

@test "sprint rank: an open-version row the window left out ranks as sprint once it unblocks, with no relock, after the committed row" {
  export DISPATCH_PROFILES=bnb
  project game beta "$SANDBOX/repos/game"
  project app beta "$SANDBOX/repos/app"
  row app human ap-1 "- [ ] fix(app): menu text #urgent $T <!-- id:ap-1 -->"
  # gm-7 waited #after/ a row that has since closed, so the lock left it out. It is #urgent and on the sheet
  # and its area sorts first (picks breaks a tie by area), so only the committed-first key puts gm-9 ahead.
  row game agent gm-7 "- [ ] fix(game): unblocked row #urgent $T <!-- id:gm-7 -->"
  row game agent gm-9 "- [ ] fix(game): committed row #high $T <!-- id:gm-9 -->"
  verdict game agent gm-7 dispatch S 1 boot
  verdict app human ap-1 dispatch S 1 menu
  verdict game agent gm-9 dispatch S 1 crash
  # NEGATIVE CONTROL: a sprint read from its snapshot alone ranks the unblocked row behind the other project's.
  jq -nc '[{project: "game", queued: false, tasks: [{id: "gm-9", state: "open"}]}]' > "$NOTES_FIXTURE/board.sprints"
  assert_equal "$(picks_order)" 'gm-9 ap-1 gm-7'
  # The feed lists it under the open sprint's `uncommitted`: the next pass ranks it as sprint, no relock run.
  jq -nc '[{project: "game", queued: false, tasks: [{id: "gm-9", state: "open"}], uncommitted: ["gm-7", "gm-9"]},
           {project: "app", queued: true, tasks: [], uncommitted: ["ap-1"]}]' > "$NOTES_FIXTURE/board.sprints"
  assert_equal "$(picks_order)" 'gm-9 gm-7 ap-1'
  [[ "$(DRY=1 JUDGE_RC='' fill_day)" == *'open sprint, uncommitted'* ]] || fail "the why does not name it: $(DRY=1 JUDGE_RC='' fill_day)"
  DRY=0 JUDGE_RC='' fill_day
  grep -q '^tags:.*sprint' "$(qitem queued gm-7)" || fail "the uncommitted row's item has no sprint tag: $(cat "$(qitem queued gm-7)")"
}

@test "sprint-stalled: an open sprint row with no item, session or open gate for an hour trips, named with its verdict; gated, parent, started, human-lane and out-of-sprint rows do not; queued it clears (ar-4333)" {
  project game beta "$SANDBOX/repos/game"
  row game agent gm-1 "- [ ] fix(game): committed and unowned $T <!-- id:gm-1 -->"
  row game agent gm-2 "- [ ] fix(game): waits on gm-1 $T #after/gm-1 <!-- id:gm-2 -->"
  row game agent gm-3 "- [ ] fix(game): left out at the lock, unowned $T <!-- id:gm-3 -->"
  row game agent gm-4 "- [ ] feat(game): a parent $T <!-- id:gm-4 -->"
  row game agent gm-5 "- [ ] fix(game): the parent's child #of/gm-4 $T #after/gm-1 <!-- id:gm-5 -->"
  row game agent gm-6 "- [/] fix(game): a session holds it $T <!-- id:gm-6 -->"
  row game agent gm-7 "- [ ] fix(game): not in the sprint $T <!-- id:gm-7 -->"
  row game human gm-8 "- [ ] fix(game): the human's own $T <!-- id:gm-8 -->"
  verdict game agent gm-1 skip
  jq -nc '[{project: "game", queued: false, tasks: [{id: "gm-1", state: "open"}, {id: "gm-2", state: "open"}, {id: "gm-4", state: "open"},
           {id: "gm-6", state: "doing"}, {id: "gm-8", state: "open"}], uncommitted: ["gm-3", "gm-5"]}]' > "$NOTES_FIXTURE/board.sprints"
  # The first sighting starts the clock: under the hour nothing trips.
  run cmd_sprint_stalled
  assert_success
  assert_output --partial '(2 unowned for less)'
  assert_equal "$(cut -f2 "$FLEET_DISPATCH_DIR/sprint-stalled.tsv" | paste -sd,)" 'gm-1,gm-3'
  age_sightings 61
  run cmd_sprint_stalled
  assert_failure
  assert_output --partial '  gm-1 (game, 61 min); last verdict skip: r'
  assert_output --partial '  gm-3 (game, uncommitted, 61 min); never judged'
  assert_line --index -1 '2 open sprint row(s) stalled: gm-1, gm-3 (fleet-dispatch suggest says why each waits)'
  for k in gm-2 gm-4 gm-5 gm-6 gm-7 gm-8; do refute_output --partial "  $k ("; done
  # Queued, the row is owned: it drops out, and the other still trips.
  board_item gm-1 "$(date -u +%Y-%m-%dT%H:%M:%SZ)"
  run cmd_sprint_stalled
  assert_failure
  refute_output --partial '  gm-1 ('
  assert_line --index -1 '1 open sprint row(s) stalled: gm-3 (fleet-dispatch suggest says why each waits)'
  # A row that leaves the sprint and comes back counts from its new sighting.
  jq -nc '[{project: "game", queued: false, tasks: [], uncommitted: []}]' > "$NOTES_FIXTURE/board.sprints"
  run cmd_sprint_stalled
  assert_success
  jq -nc '[{project: "game", queued: false, tasks: [], uncommitted: ["gm-3"]}]' > "$NOTES_FIXTURE/board.sprints"
  run cmd_sprint_stalled
  assert_success
  # A dispatch hold is on purpose: nothing trips, and the clock restarts.
  age_sightings 61
  stub agent-hold 'exit 1'
  run cmd_sprint_stalled
  assert_success
  assert_output --partial 'dispatch is held (agent-hold)'
  [ ! -e "$FLEET_DISPATCH_DIR/sprint-stalled.tsv" ] || fail "the sightings outlived the hold"
}

@test "sprint-stalled: a queue or gate read that fails is unreadable (rc 2), never a trip" {
  project game beta "$SANDBOX/repos/game"
  row game agent gm-1 "- [ ] fix(game): unowned $T <!-- id:gm-1 -->"
  jq -nc '[{project: "game", queued: false, tasks: [{id: "gm-1", state: "open"}]}]' > "$NOTES_FIXTURE/board.sprints"
  stub agent-queue 'exit 1'
  run cmd_sprint_stalled
  assert_failure 2
  assert_output --partial 'unreadable: agent-queue gate --all failed'
  unset GATES_LOADED
  stub_list='case "$1" in list) exit 1 ;; *) exec "'"$SANDBOX"'/bin/aq-real" "$@" ;; esac'
  sandbox_split_tool agent-queue
  mv "$SANDBOX/bin/agent-queue" "$SANDBOX/bin/aq-real"
  stub agent-queue "$stub_list"
  run cmd_sprint_stalled
  assert_failure 2
  assert_output --partial 'unreadable: agent-queue list --json failed'
  # An empty worker table or a board feed with no sprints reads as no rows to cmd_candidates: rc 2, and
  # an hour of sightings that would trip survives it.
  stub agent-queue 'exec "'"$SANDBOX"'/bin/aq-real" "$@"'
  printf 'game\tgm-1\t%s\n' "$(( $(date +%s) - 61 * 60 ))" > "$FLEET_DISPATCH_DIR/sprint-stalled.tsv"
  cp "$DISPATCH_WORKERS" "$SANDBOX/workers.keep"
  echo '{}' > "$DISPATCH_WORKERS"
  run cmd_sprint_stalled
  assert_failure 2
  assert_output --partial 'unreadable: no workers in'
  cp "$SANDBOX/workers.keep" "$DISPATCH_WORKERS"
  cp "$SANDBOX/bin/notes" "$SANDBOX/notes.keep"
  stub notes 'case "$1" in board) echo "{\"rows\": []}" ;; *) exit 1 ;; esac'
  run cmd_sprint_stalled
  assert_failure 2
  assert_output --partial 'unreadable: notes board --json failed or has no sprints'
  grep -q "^game$(printf '\t')gm-1$(printf '\t')" "$FLEET_DISPATCH_DIR/sprint-stalled.tsv" || fail "an unreadable pass wiped the sightings"
  # A walk that fails on a board that reads keeps them too (ar-10975).
  cp "$SANDBOX/notes.keep" "$SANDBOX/bin/notes"
  echo 'not json' > "$SANDBOX/bad-kinds.json"   # a kind registry that does not parse fails every walk
  DISPATCH_KINDS="$SANDBOX/bad-kinds.json" run cmd_sprint_stalled
  assert_failure 2
  assert_output --partial 'unreadable: the candidates walk failed'
  grep -q "^game$(printf '\t')gm-1$(printf '\t')" "$FLEET_DISPATCH_DIR/sprint-stalled.tsv" || fail "a failed walk wiped the sightings"
  # Control: with every read restored the same sightings trip.
  run cmd_sprint_stalled
  assert_failure 1
  assert_output --partial '  gm-1 (game, 61 min)'
}

@test "requested-stalled: a human-asked #requested agent row 72h or more old with no queue item trips, named with why; fresh, unrequested, agent-asked, started, queued, gated and held rows do not (ar-6888)" {
  NOTES_INGEST="$SANDBOX/ingest.jsonl"
  project game beta "$SANDBOX/repos/game"
  local old fresh; old=$(date -u -d '-4 days' +%F) fresh=$(date -u -d '-2 days' +%F)
  row game agent gm-1 "- [ ] fix(game): old ask, skipped #requested since:$old $T <!-- id:gm-1 -->"
  row game agent gm-2 "- [ ] fix(game): old ask, never judged #requested since:$old $T <!-- id:gm-2 -->"
  row game agent gm-3 "- [ ] fix(game): fresh ask #requested since:$fresh $T <!-- id:gm-3 -->"
  row game agent gm-4 "- [ ] fix(game): old, not asked for since:$old $T <!-- id:gm-4 -->"
  row game agent gm-5 "- [ ] fix(game): old ask an agent filed #requested since:$old $T <!-- id:gm-5 -->"
  row game agent gm-6 "- [/] fix(game): old ask a session holds #requested since:$old $T <!-- id:gm-6 -->"
  row game agent gm-7 "- [ ] fix(game): old ask, queued #requested since:$old $T <!-- id:gm-7 -->"
  row game agent gm-8 "- [ ] fix(game): old ask, waits on gm-1 #requested since:$old $T #after/gm-1 <!-- id:gm-8 -->"
  row game agent gm-9 "- [ ] feat(game): old ask, a parent #requested since:$old $T <!-- id:gm-9 -->"
  row game agent gm-10 "- [ ] fix(game): old ask, a child #requested since:$old $T #of/gm-9 #after/gm-1 <!-- id:gm-10 -->"
  row game agent gm-11 "- [ ] fix(game): old ask, a human hold #requested since:$old $T #hold/critical <!-- id:gm-11 -->"
  verdict game agent gm-1 skip
  jq -cn '{id: "gm-5", action: "added", want: "human", by: "agent", session_id: "s-1"}' > "$NOTES_INGEST"
  board_item gm-7 "$(date -u +%Y-%m-%dT%H:%M:%SZ)"
  run cmd_requested_stalled
  assert_failure 1
  assert_output --regexp '  gm-1 \(game, (9[6-9]|1[0-1][0-9])h\): .*; last verdict skip: r'
  assert_output --regexp '  gm-2 \(game, (9[6-9]|1[0-1][0-9])h\): .*; never judged'
  assert_line --index -1 '2 requested row(s) unstarted past 72h: gm-1, gm-2 (fleet-dispatch suggest says why each waits)'
  for k in gm-3 gm-4 gm-5 gm-6 gm-7 gm-8 gm-9 gm-10 gm-11; do refute_output --partial "  $k ("; done
  # Negative control: the same rows aged under the line trip nothing.
  sed -i "s/since:$old/since:$fresh/" "$NOTES_FIXTURE"/rows.game.agent
  run cmd_requested_stalled
  assert_success
  assert_output --partial 'no open requested row has sat 72h unstarted'
}

@test "requested-stalled: a row of an off project trips nothing (ar-7109), a dispatch hold is deliberate, and a failed read is unreadable (rc 2), never a trip (ar-6888)" {
  project game beta "$SANDBOX/repos/game"
  row game agent gm-1 "- [ ] fix(game): old ask #requested since:$(date -u -d '-4 days' +%F) $T <!-- id:gm-1 -->"
  DISPATCH_OFF_PROJECTS=game run cmd_requested_stalled
  assert_success
  assert_output 'every requested row past 72h is started, queued, held on purpose or on an off project'
  # NEGATIVE CONTROL: the project on, the same row is named
  DISPATCH_OFF_PROJECTS='' run cmd_requested_stalled
  assert_failure 1
  assert_output --regexp '  gm-1 \(game, [0-9]+h\): '
  stub agent-hold 'exit 1'
  run cmd_requested_stalled
  assert_success
  assert_output --partial 'dispatch is held (agent-hold)'
  stub agent-hold 'exit 0'
  cp "$SANDBOX/bin/notes" "$SANDBOX/notes.keep"
  stub notes 'case "$1" in board) echo "{}" ;; *) exit 1 ;; esac'
  run cmd_requested_stalled
  assert_failure 2
  assert_output --partial 'unreadable: notes board --json failed or has no rows'
  cp "$SANDBOX/notes.keep" "$SANDBOX/bin/notes"
  # A candidates read that fails is unreadable, not "dispatch does not list it" for every row.
  DISPATCH_T3_OBSERVER='(' run cmd_requested_stalled
  assert_failure 2
  assert_output --partial 'unreadable: fleet-dispatch candidates failed'
  stub agent-queue 'exit 1'
  run cmd_requested_stalled
  assert_failure 2
}

@test "requested-stalled: a #plan row says inbox-plan is off when the human switched it off; on, it only waits on it (ar-6987)" {
  project game beta "$SANDBOX/repos/game"
  row game agent gm-1 "- [ ] fix(game): old ask #requested #plan since:$(date -u -d '-4 days' +%F) $T <!-- id:gm-1 -->"
  stub agentctl '[ "$1 $2" = "enabled inbox-plan" ] && { echo "inbox-plan is off (ENABLED=no); agentctl enable inbox-plan turns it on" >&2; exit 1; }; exit 0'
  run cmd_requested_stalled
  assert_failure 1
  assert_output --regexp '  gm-1 \(game, [0-9]+h\): #plan, waits on inbox-plan, but inbox-plan is off \(ENABLED=no\), agentctl enable inbox-plan turns it on; never judged'
  # Negative control: with the runner on, the row only waits on it.
  stub agentctl 'exit 0'
  run cmd_requested_stalled
  assert_failure 1
  assert_output --regexp '  gm-1 \(game, [0-9]+h\): #plan, waits on inbox-plan; never judged'
}

# 2026-12-15 (ar-9843): the probe read gates only from candidates, which omits a draft project's rows, so it named rows
# on a pending ask. A row waits on no queue item now (ar-10415), so a listed row there is runnable.
@test "requested-stalled: an unlisted project's row on a pending ask is not named, and one with no gate names why its project is unlisted (ar-9843)" {
  mkdir -p "$SANDBOX/repos/game" "$SANDBOX/repos/sketch"
  project game beta "$SANDBOX/repos/game"
  project sketch draft "$SANDBOX/repos/sketch"
  local old; old=$(date -u -d '-4 days' +%F)
  row sketch agent sk-1 "- [ ] fix(sketch): old ask on an open ask #requested since:$old $T #ask/a1 <!-- id:sk-1 -->"
  row sketch agent sk-2 "- [ ] fix(sketch): old ask, no gate #requested since:$old $T <!-- id:sk-2 -->"
  row game agent gm-1 "- [ ] fix(game): old ask, listed #requested since:$old $T <!-- id:gm-1 -->"
  gate_ask a1 pending
  verdict game agent gm-1 dispatch S 1 jump
  run cmd_requested_stalled
  assert_failure 1
  refute_output --partial '  sk-1 ('
  assert_output --regexp '  sk-2 \(sketch, [0-9]+h\): dispatch does not list project sketch: it is a draft \(stage draft\)[^;]*; never judged'
  # NEGATIVE CONTROL: the ask answered, sk-1 is named like sk-2.
  gate_ask a1 answered judge
  run cmd_requested_stalled
  assert_failure 1
  assert_output --regexp '  sk-1 \(sketch, [0-9]+h\): dispatch does not list project sketch: '
  assert_output --regexp '  gm-1 \(game, [0-9]+h\): listed and runnable, no pass started it'
}

@test "idle pool rank: fill reads the pool from prometheus and picks a row on an idle pool ahead of another project's on a tie, naming and logging it; a busy pool or no knob gives no boost" {
  export DISPATCH_PROFILES=bnb DISPATCH_CLASSES="$SANDBOX/classes.json"
  project game beta "$SANDBOX/repos/game"
  project app beta "$SANDBOX/repos/app"
  # These fixture rows carry no feed rank, so they tie, and app sorts before game: only the term puts game's first.
  row app human ap-1 "- [ ] fix(app): menu text #high $T <!-- id:ap-1 -->"
  row game human gm-9 "- [ ] fix(game): crash on load #high $T <!-- id:gm-9 -->"
  verdict app human ap-1 dispatch S 1 menu
  verdict game human gm-9 dispatch S 1 crash
  pool_prom
  echo '{"idle_pool": {"pools": ["unity"], "busy_below": 0.5}}' > "$DISPATCH_CLASSES"
  # Negative controls: a busy pool (12 of 14), then an idle one with no knob, leave app's row first.
  echo 12 > "$NOTES_FIXTURE/busy"
  [ "$(picks_order)" = "ap-1 gm-9" ] || fail "busy pool: $(picks_order)"
  grep -q 'cc:pool_busy{pool=~"unity"} / cc:pool_slots{pool=~"unity"} < 0.5' "$NOTES_FIXTURE/curl.log" || fail "idle query: $(cat "$NOTES_FIXTURE/curl.log")"
  echo 3 > "$NOTES_FIXTURE/busy"
  [ "$(DISPATCH_CLASSES=/dev/null picks_order)" = "ap-1 gm-9" ] || fail "no knob: $(DISPATCH_CLASSES=/dev/null picks_order)"
  [ "$(picks_order)" = "gm-9 ap-1" ] || fail "idle pool: $(picks_order)"
  [[ "$(DRY=1 JUDGE_RC='' fill_day)" == *"gm-9 [idle pool unity,"* ]] || fail "why: $(DRY=1 JUDGE_RC='' fill_day)"
  # A real pick logs the term.
  DRY=0 JUDGE_RC='' fill_day
  [ -n "$(qitem queued gm-9)" ] || fail "gm-9 was not queued: $(ls "$AGENT_QUEUE_DIR/queued")"
  grep -q 'rank term idle pool unity: game human row gm-9' "$FLEET_DISPATCH_JOURNAL" || fail "no rank-term log line: $(cat "$FLEET_DISPATCH_JOURNAL")"
}

@test "idle pool rank: the term breaks ties inside one head of the feed rank (due, priority, #requested), above age, and moves no row past another head; with no pool idle the feed order stands" {
  # frank is head * 1e6 + created day (notes-cli Rank::key): head 19 #urgent, 21 #high, 23 #low, no due date.
  r() { jq -cn --arg k "$1" --arg p "$2" --argjson fr "$3" --arg pi "$4" \
        '{project: $p, stage: "beta", owner: "human", key: $k, frank: $fr} + (if $pi != "" then {pool_idle: $pi} else {} end)'; }
  rows=$(r ap-1 app 21020000 ''; r gm-9 game 21020010 unity; r gm-7 game 23019000 unity; r ap-2 app 19020020 ''; r ap-3 app 21020005 '')
  order() { jq -sr "$RANK_JQ"'rank | map(.key) | join(" ")'; }
  assert_equal "$(order <<<"$rows")" "ap-2 gm-9 ap-1 ap-3 gm-7"
  # Negative control: no row on an idle pool, so the feed's own order.
  assert_equal "$(jq -c 'del(.pool_idle)' <<<"$rows" | order)" "ap-2 ap-1 ap-3 gm-9 gm-7"
}

@test "runnable: a board item is runnable while the human is here, red or plain, and counts from when it was queued" {
  project game beta "$SANDBOX/repos/game"
  agent-queue add --project game --slug p --from board:game:p "plain"
  agent-queue add --project game --slug r --from board:game:r --tags 'red cause:ab12' "red one"
  stub fleet-presence 'echo here 0 x'
  run next_items
  assert_success
  assert_equal "$(jq -r .slug <<<"$output" | sort | tr '\n' ' ')" 'p r '
  assert_equal "$(jq -r 'select(.t == (.queued | fromdateiso8601)) | .slug' <<<"$output" | sort | tr '\n' ' ')" 'p r '
}

#!/usr/bin/env bats
# A part of fleet_dispatch_run.bats (see its header), split so CI shards can spread them (ar-5740, ar-8405).
# The setup and fixtures all of them use are in run.bash beside it.
# shard-seconds: 362 (the sum of its tests' times in main run 48312435948, split off a file the table weighed higher; tests/shard.sh reads it until main's table lists this file)

load 'run'

@test "a source at its reserve is skipped, and the next fit takes the item on the claude-reserve key" {
  route_ready
  srcs codex:reserve:1 reserve:ok:20
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  assert_success
  assert_output --partial 'started queue item fix-menu on lazer-reserve (sonnet)'
  mask_sid "$NOTES_FIXTURE/calls.log"
  assert_called 'claude-lazer --model sonnet --session-id SID --permission-mode bypassPermissions'
  assert_called 'reserve.key AGENT_HARNESS=lazer-reserve '
  assert_not_called 'eval.key'
  assert_not_called 'agent-codex'
  assert_equal "$(qfield "$(qitem running fix-menu)" agent)" lazer-reserve
}

@test "an Opus item waits while only sources outside its lane have room, and a later pass does not ask model-lane again that day" {
  route_ready
  srcs codex:reserve:1 reserve:ok:20
  export LANE=opus
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  assert_success
  assert_output --partial 'no account has room; alt is the closest, 4 points over its weekly pace, and no queue item has a source with room it may run on: fix-menu (claude: no account has room; codex: codex: inside its reserve)'
  assert_equal "$(outcome)" BLOCKED
  assert_not_called 'wt new'
  rm -f "$NOTES_FIXTURE/calls.log"
  # The cache is keyed by day; re-date it so a run that crosses midnight still reads it (PR 4262 run 46540843648).
  sed -i "s/^[0-9-]*\t/$(date +%F)\t/" "$FLEET_DISPATCH_DIR/lane-cache"
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  assert_output --partial 'fix-menu (claude: no account has room; codex: codex: inside its reserve)'
  assert_not_called 'model-lane classify'
  [ -n "$(qitem queued fix-menu)" ] || fail "an Opus item left the queue"
  # Once an account has room, the cached verdict no longer skips it: it is classified afresh and starts.
  acct alt:ok:/home/u/.claude-personal
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  assert_output --partial 'started queue item fix-menu'
  assert_called 'model-lane classify'
}

# A bare-ID row (`ucp-212`, no words) is what the router's LLM sends to Opus (ar-1014); LANE stands in for it.
@test "a bare-ID row on the Opus lane routes to codex at the next fit while no account has room" {
  route_ready
  srcs codex:ok:5 reserve:ok:20
  export LANE=opus
  agent-queue add --project game --slug ucp-212 --priority urgent "ucp-212" >/dev/null
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  assert_success
  assert_output --partial 'started queue item ucp-212 on codex (sol), routed by model-lane while no account has room'
  assert_equal "$(outcome)" WORKED
  assert_called 'agent-codex run -m gpt-6.1-sol'
  assert_called 'model-lane log --item ucp-212 --task ucp-212 --lane opus --by rule --picked opus --ran sol --harness codex'
  f=$(qitem running ucp-212)
  assert_equal "$(qfield "$f" agent) $(qfield "$f" routed) $(qfield "$f" model)" 'codex codex sol'
  # Negative control: with an account that has room, claude takes the next one at fit 0, though codex ranks lower.
  acct main:ok
  srcs codex:ok:0.5
  agent-queue add --project game --slug ucp-213 --priority urgent "ucp-213" >/dev/null
  : > "$NOTES_FIXTURE/calls.log"
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  assert_output --partial 'started queue item ucp-213'
  assert_equal "$(qfield "$(qitem running ucp-213)" agent) $(qfield "$(qitem running ucp-213)" model)" 'claude opus'
  assert_not_called 'agent-codex'
}

@test "a plan item goes to a headless harness only when it resumes; the same item in oneshot mode always may" {
  route_ready
  srcs codex:ok:1 reserve:ok:20
  harness_set '.harnesses.codex |= del(.resume)'
  agent-queue set fix-menu mode=plan >/dev/null
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  assert_output --partial 'started queue item fix-menu on lazer-reserve (sonnet)'
  assert_not_called 'agent-codex'
  # With resume, codex takes a plan item: it posts the plan and is resumed on the answer.
  harness_set '.harnesses.codex.resume = true'
  agent-queue add --project game --slug plan-next --mode plan --priority urgent "Plan the next menu" >/dev/null
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  assert_output --partial 'started queue item plan-next on codex (sol)'
  # Negative control: a oneshot item takes codex, the lower rank.
  agent-queue add --project game --slug fix-next --priority high "Fix the next menu" >/dev/null
  export DISPATCH_PER_PASS=3   # gm-1 may wait ahead of it
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  assert_output --partial 'started queue item fix-next on codex (sol)'
}

@test "a routed tier-3 item goes to no other harness past the ceiling; pinned to a headless one, its brief stops at the PR" {
  route_ready
  srcs codex:ok:5 reserve:ok:20
  agent-queue add --project game --slug ci-first --priority urgent "ci: the runner retries a dead batch" >/dev/null
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  assert_success
  assert_output --partial 'queue item ci-first has no source with room it may run on: codex: tier 3 is past the unattended ceiling; claude: no account has room; lazer-reserve: tier 3 is past the unattended ceiling'
  [ -n "$(qitem queued ci-first)" ] || fail "a routed tier 3 item went to a headless harness"
  [ -n "$(qitem running fix-menu)" ] || fail "the Sonnet item behind it did not route"
  # Pinned to codex by the human, it starts PR-only: the merge waits on a review codex cannot run.
  agent-queue set ci-first agent=codex model=sol >/dev/null
  : > "$NOTES_FIXTURE/calls.log"
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  assert_output --partial 'started queue item ci-first on codex (sol), the harness it is pinned to'
  assert_called 'Read ~/.claude/skills/one-shot/SKILL.md and follow it with --pr-only'
  assert_called 'agent-queue move ci-first review'
  assert_not_called 'Run agent-land in the foreground'
  assert_not_called 'merges only behind the red-fix gate'
}

@test "a pinned item starts on its harness in a pass, logged under eval, whoever else has room" {
  route_ready
  acct main:ok
  srcs codex:ok:5
  agent-queue add --project game --slug canary-codex --agent codex --priority urgent "canary: fix the menu" >/dev/null
  agent-queue set canary-codex model=sol >/dev/null
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  assert_output --partial 'started queue item canary-codex on codex (sol), the harness it is pinned to'
  assert_called 'model-lane log --item canary-codex --task canary: fix the menu --lane eval --by human --harness codex --picked sol --ran sol'
  f=$(qitem running canary-codex)
  assert_equal "$(qfield "$f" agent) $(qfield "$f" routed)" 'codex '
  # A pinned item with no model is skipped with the reason, never a failed start on every pass.
  agent-queue add --project game --slug canary-bare --agent codex --priority urgent "canary: fix the map" >/dev/null
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  assert_output --partial 'queue item canary-bare has no source with room it may run on: codex: the item names no model: for it'
  refute_output --partial 'could not start queue item canary-bare'
  assert_equal "$(item_state canary-bare)" queued
}

@test "a pinned item whose source has no room is skipped, and the claude item behind it starts" {
  route_ready
  acct main:ok
  srcs eval:reserve:1
  agent-queue add --project game --slug gw-first --agent opencode --priority urgent "Eval" >/dev/null
  agent-queue set gw-first model=qwen >/dev/null
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  assert_success
  assert_output --partial 'queue item gw-first has no source with room it may run on: opencode: eval: inside its reserve'
  [ -n "$(qitem queued gw-first)" ] || fail "a pass started a pinned item with no room"
  [ -n "$(qitem running fix-menu)" ] || fail "the claude item behind it did not start"
}

@test "a pinned item whose model's route is spent, under a source with room, is skipped, never a failed start" {
  route_ready
  acct main:ok
  srcs eval:ok:1
  route_spent 'code (qwen-3-coder)' 'eval: the gateway refuses code (qwen-3-coder): its deployment budget of $2.85 per 5h is spent ($2.88)'
  agent-queue add --project game --slug gw-first --agent opencode --priority urgent "Eval" >/dev/null
  agent-queue set gw-first model=qwen >/dev/null
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  assert_success
  assert_output --partial 'queue item gw-first has no source with room it may run on: opencode: eval: the gateway refuses code (qwen-3-coder)'
  refute_output --partial 'could not start queue item gw-first'
  assert_called 'claude-acct room --source eval --model code (qwen-3-coder)'
  [ -n "$(qitem queued gw-first)" ] || fail "a pass started a pinned item on a spent route"
  [ -n "$(qitem running fix-menu)" ] || fail "the claude item behind it did not start"
  assert_equal "$(outcome)" WORKED
}

@test "a run pass says one pass steps line naming the reap's steps and the pass's, which add up to its total (ar-6530)" {
  game_ready
  stub wt 'echo "wt $* :: $WT_NEW_CMD" >> "$NOTES_FIXTURE/calls.log"; echo "game-agent-1"'
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  assert_success
  assert_equal "$(grep -c 'pass steps: ' <<<"$output")" 1
  line=$(grep 'pass steps: ' <<<"$output")
  for step in 'reap wait' 'reap rows' 'reap jobs' 'reap settle-after' 'reap ask-held' 'reap landed' 'reap sessions' 'reap replays' 'reap orphans' \
      'reap held rows' 'reap answered gates' 'reap moved gates' 'reap plans' 'reap epics' scan gates triage \
      exits beside pace room asks preempt top-ups floors fill 'rest (1 started)' judge; do
    [[ "$line" == *"$step "[0-9]*s* ]] || fail "no $step step in: $line"
  done
  # The line is on stderr, which fleet-triage triage greps with TRIAGE_ERR_RE: a step name that matches it
  # files a false red (K0u6wr, "reap failed rows"). Step labels differ from their function names for this.
  err_re=$(sed -nE 's/^: "\$\{TRIAGE_ERR_RE:=([^}]*)\}".*/\1/p' "$REPO_ROOT/.local/src/fleet-bench/fleet-bench")
  [[ -n "$err_re" ]] || fail "could not read TRIAGE_ERR_RE's default from fleet-bench"
  ! grep -qiE -- "$err_re" <<<"$line" || fail "a step name matches fleet-bench's TRIAGE_ERR_RE: $line"
  sum=$(grep -oE '[0-9]+s(,|;)' <<<"$line" | tr -dc '0-9\n' | awk '{ n += $1 } END { print n + 0 }')
  total=$(sed -E 's/.*; ([0-9]+)s in all$/\1/' <<<"$line")
  # The marks telescope, so total - sum is only the process start before the pass: bounding it would time the runner.
  [ "$sum" -le "$total" ] || fail "the steps add to ${sum}s of ${total}s: $line"
}

# 2026-12-06: the skip exits ran before the starts and held every start of the 13:31 pass for 17 minutes.
@test "a pass takes its skip exits after its starts: the route step follows the starts' rest in its pass steps" {
  two_items
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  local steps; steps=$(grep -o 'pass steps: .*' <<<"$output") || fail "no pass steps line: $output"
  # exits_pass marks `exits` itself, so the mark proves it ran, and ran after the starts
  [[ $steps == *"rest ("*", exits "*", route "* ]] || fail "the exits did not run after the starts: $steps"
  # NEGATIVE CONTROL: no exits step ahead of the starts
  [[ $steps != *"exits "*"rest ("* ]] || fail "the exits ran before the starts: $steps"
}

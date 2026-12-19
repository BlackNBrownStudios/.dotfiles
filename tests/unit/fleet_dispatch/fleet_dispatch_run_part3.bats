#!/usr/bin/env bats
# A part of fleet_dispatch_run.bats (see its header), split so CI shards can spread them (ar-5740, ar-8405).
# The setup and fixtures all of them use are in run.bash beside it.
# shard-seconds: 130 (main run 48349454627's per-test JUnit times for these tests, after the ar-8486 split; tests/shard.sh reads it until main's table lists this file)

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
  export ACCT_FLEET_CAP=1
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
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  assert_output --partial 'started queue item fix-next on codex (sol)'
}


# ar-8640: routed, every claude-only item was refused one at a time, about 3 s each, so a kick round ran 47 min.
@test "an item only claude may run is skipped unrouted while no account has room, once a route found it so" {
  route_ready
  srcs codex:reserve:1 reserve:ok:20
  export LANE=haiku
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  assert_success
  assert_output --partial 'queue item fix-menu has no source with room it may run on: claude: no account has room'
  assert_equal "$(awk -F"\t" '$2 == "fix-menu" { print $3 }' "$FLEET_DISPATCH_DIR/lane-cache" | jq -r .claude_only)" true
  rm -f "$NOTES_FIXTURE/calls.log"
  sed -i "s/^[0-9-]*\t/$(date +%F)\t/" "$FLEET_DISPATCH_DIR/lane-cache"
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  assert_success
  assert_output --partial 'claude alone may run, as no account has room (no account has room; alt is the closest'
  refute_output --partial 'queue item fix-menu has no source with room'
  assert_equal "$(outcome)" BLOCKED
  assert_not_called 'model-lane classify'
  # Once an account has room, the item routes and starts.
  acct alt:ok:/home/u/.claude-personal
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  assert_output --partial 'started queue item fix-menu'
}

# ar-4554: on 2026-12-18 about 94 claude-only items waited on account room for 5 h while each pass read a green NOOP
# naming only the one item with no checkout here, so queue-age tripped with no stall shown.
@test "a pass whose other items are held names the claude-only items no account has room for, and is BLOCKED, never NOOP" {
  route_ready
  srcs codex:reserve:1 reserve:ok:20
  export LANE=haiku
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  assert_equal "$(awk -F"\t" '$2 == "fix-menu" { print $3 }' "$FLEET_DISPATCH_DIR/lane-cache" | jq -r .claude_only)" true
  sed -i "s/^[0-9-]*\t/$(date +%F)\t/" "$FLEET_DISPATCH_DIR/lane-cache"
  project web beta "$SANDBOX/repos/web"
  agent-queue add --project web --slug fix-web --priority high "Fix the web form" >/dev/null
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  assert_success
  assert_output --partial "this machine has no checkout of $SANDBOX/repos/web"
  assert_equal "$(outcome)" BLOCKED
  assert_output --regexp 'over its weekly pace, so no source with room takes [0-9]+ items? claude alone may run \(claude: no account has room\); and no checkout here for web: fix-web'
  [ -n "$(qitem queued fix-web)" ] || fail "the item left the queue: $output"
  # Negative control: once an account has room, the claude-only item starts.
  acct alt:ok:/home/u/.claude-personal
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  assert_output --partial 'started queue item fix-menu'
}

# ar-4554: NO_ROUTE is the pass's, so an item a trainee-floor start earlier in the pass left unrouted must not turn the
# main fill's checkout hold BLOCKED; only an item this start_items call left unrouted (unrouted=1) does.
@test "pick_stop names and settles only the items its own start_items call left unrouted, never an earlier start's" {
  run bash -c 'source "$1/.local/src/fleet-dispatch/lib/queue.sh"
    settle() { echo "settle $*"; }; say() { echo "say $*"; }; held_settle() { echo "held $*"; }
    NO_ROUTE=("t1 (codex: over its pace)") n=0 PICK_FULL=0 PICK_WHY="no checkout here for web: fix-web"
    pick_stop; unrouted=1; pick_stop' _ "$REPO_ROOT"
  assert_success
  assert_line --index 0 'settle NOOP no checkout here for web: fix-web'
  assert_line --index 1 'held no source with room takes t1 (codex: over its pace); and no checkout here for web: fix-web'
}

# ar-10011: a kick hung 70 min on a git fetch holding the pass lock, and every timed pass beside it settled a green
# NOOP "another pass is running", so nothing paged and no coordinator woke while dispatch started nothing.
@test "a pass lock held past DISPATCH_LOCK_STALE_S fails each pass naming its holder and emits dispatch-blind once; a younger hold stays a NOOP" {
  game_ready
  mkdir -p "$FLEET_DISPATCH_DIR"
  # A bound of -1 puts every live holder past it, so the test needs no aged process. flock -o keeps the fd from the
  # passes it runs, so flock alone holds the lock, as a wedged kick does, and both passes find the same holder.
  DISPATCH_LOCK_STALE_S=-1 run flock -o "$FLEET_DISPATCH_DIR/.lock" bash -c '"$1" run; "$1" run' _ "$REPO_ROOT/.local/bin/fleet-dispatch"
  assert_failure
  assert_output --regexp 'pass lock held [0-9]+s by [0-9]+ flock \(parent [0-9]+ '
  assert_equal "$(outcome)" FAILED
  assert_equal "$(grep -c -- '--action dispatch-blind --from - --by fleet-dispatch -- pass lock held ' "$NOTES_FIXTURE/calls.log")" 1
  assert_not_called 'wt new'
  # NEGATIVE CONTROL: the same hold under the measured bound is a pass beside a running one: NOOP, no event.
  rm -f "$NOTES_FIXTURE/calls.log"
  run flock -o "$FLEET_DISPATCH_DIR/.lock" "$REPO_ROOT/.local/bin/fleet-dispatch" run
  assert_success
  assert_output --partial 'another pass is running'
  assert_equal "$(outcome)" NOOP
  assert_not_called 'dispatch-blind'
}

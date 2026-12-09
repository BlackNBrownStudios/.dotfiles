#!/usr/bin/env bats
# A part of fleet_dispatch_run_holds.bats (see its header), split so each part fits one pool shard, under tests/shard.sh's SHARD_POOL_SECONDS (ar-8486).
# shard-seconds: 160 (main run 48349454627's per-test JUnit times for these tests; tests/shard.sh reads it until main's table lists this file)

load 'fleet_dispatch_run_holds'


# 2026-11-06 (P3 live): the pass's own fleet-triage triage reported NOOP under AGENTCTL_NAME=fleet-dispatch,
# which ended the hold at the top of every pass, so the Stopped line never reached its threshold.
@test "the pass's fleet-triage triage reports under its own name and leaves the hold standing" {
  local d="$HOME/.local/state/agentctl/fleet-dispatch"
  two_items
  export AGENTCTL_NAME=fleet-dispatch DISPATCH_PER_PASS=1
  stub fleet-triage '[ "$1" = triage ] || exit 0; . "$HOME/.local/lib/agent-proof.sh"; proof_outcome "${AGENTCTL_NAME:-fleet-bench}" NOOP "every row already current"'
  acct "main:pace::5 points over its weekly pace"
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  assert_equal "$(outcome)" BLOCKED
  echo "$(( $(date +%s) - 2 * 3600 - 30 ))" > "$d/held_since"
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  assert_equal "$(outcome)" BLOCKED
  run "$REPO_ROOT/.local/bin/fleet-dispatch" stopped
  assert_failure
  assert_output --partial 'Dispatch stopped 2h00m: no account has room'
  grep -q 'every row already current' "$HOME/.local/state/agentctl/fleet-bench/activity.log" || fail "triage's outcome went nowhere"
  ! grep -q 'every row already current' "$d/activity.log" || fail "triage reported as fleet-dispatch"
}


# 2026-12-01: starved pool:unity held every game row on the board from 20:41 while the fleet ran under its pace target (the human: block none).
@test "a starved pool on any bind holds no item and no board row: the pass promotes and starts game work" {
  project game beta "$SANDBOX/repos/game"
  agent-queue add --project game --slug fix-game --priority high "fix the game" >/dev/null
  row game human 'fix game crash' "- [ ] fix game crash #high $T"
  verdict game human 'fix game crash' dispatch
  local b
  for b in '' labels off capacity admission; do
    findings "$(finding starved pool:unity '["game"]' "$b")"
    run "$REPO_ROOT/.local/bin/fleet-dispatch" run --dry-run
    assert_output --partial 'would start queue item fix-game'
    refute_output --partial 'starved pool:unity'
  done
  # A pool that names no repos holds nothing either. The pass queues the game row and starts game work.
  export DISPATCH_PER_PASS=1
  findings "$(finding starved pool:unity)"
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  assert_success
  assert_output --partial 'started game-agent-1: game: '
  refute_output --partial 'every board row it holds waits'
  refute_output --partial 'starved pool:unity'
  [ -n "$(agent-queue list --json 2>/dev/null | jq -r 'select(.title | test("fix game crash")) | .slug')" ] || fail "the game row stayed on the board under a starved pool"
  assert_equal "$(outcome)" WORKED
}


# 2026-12-03: no fleet-bench finding holds a start (the human: zero holds like the landing max, ar-7493).
@test "no finding holds an item, an urgent one too: a starved host, a blind reader, a throughput drop, a host overload" {
  project game beta "$SANDBOX/repos/game"
  agent-queue add --project game --slug fix-game --priority high "fix the game" >/dev/null
  agent-queue add --project game --slug urgent-1 --priority urgent "first urgent" >/dev/null
  findings "$(finding starved host)" "$(finding blind merges:unity-core-playground-agent-40-b)" "$(finding throughput-drop game)" '{"rule":"host-overload","scope":"mac-studio"}'
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run --dry-run
  assert_output --partial 'would start queue item urgent-1'
  refute_output --partial 'waits: starved host'
  refute_output --partial 'finding firing'
}


# 2026-11-05: held unity items kept every pass off the board for 7h, so the rows filed to fix the
# hold never started.
@test "every queue item a hold keeps sends the pass on to the board, and an unheld row starts" {
  held_game_app_row
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  assert_success
  assert_output --partial 'cluster for game: fix-game (infra: k3s nodes red'
  assert_output --partial 'queued app: '
  assert_output --partial 'started game-agent-1: app: '
  assert_equal "$(outcome)" WORKED
  [ -n "$(qitem queued fix-game)" ] || fail "the held item stays queued"
}


# 2026-12-01: a finding held game rows on the board while the fleet ran under its pace target (the human: block none).
@test "the fill promotes a row a hold would keep: the hold stops its start, never the queue" {
  project game beta "$SANDBOX/repos/game"
  row game human 'fix game crash' "- [ ] fix game crash #high $T"
  verdict game human 'fix game crash' dispatch
  cluster_red game
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  assert_success
  refute_output --partial 'every board row it holds waits'
  assert_output --partial 'queued game: '
  assert_output --partial '(infra: k3s nodes red'
  assert_not_called 'wt new'
  local slug; slug=$(agent-queue list --json --state queued 2>/dev/null | jq -r 'select(.project == "game") | .slug')
  [ -n "$slug" ] || fail "the row a hold would keep stayed on the board"
  # Negative control: once the cluster clears the item starts.
  stub fleet-shepherd 'true'
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  assert_output --partial "started queue item $slug"
}


# 2026-12-01: held_return sent finding-held board items back to their rows, where the fill kept them (the human: block none).
@test "held_return returns no board item a hold keeps: it stays queued and records the hold as its outside hold" {
  project game beta "$SANDBOX/repos/game"
  row game human 'fix crash on load' "- [ ] fix crash on load #high $T"
  verdict game human 'fix crash on load' dispatch
  row game human 'fix crash on save' "- [ ] fix crash on save #high $T"
  verdict game human 'fix crash on save' dispatch
  DISPATCH_PER_PASS=0 run "$REPO_ROOT/.local/bin/fleet-dispatch" fill
  assert_success
  local old fresh
  old=$(agent-queue list --json --state queued 2>/dev/null | jq -r 'select(.title | test("load")) | .slug')
  fresh=$(agent-queue list --json --state queued 2>/dev/null | jq -r 'select(.title | test("save")) | .slug')
  [ -n "$old" ] && [ -n "$fresh" ] || fail "the fill queued no item for each row"
  sed -i 's/^queued: .*/queued: 2026-01-01T00:00:00Z/' "$(qitem queued "$old")"
  export DISPATCH_STARVED_MIN=60 ACCT_FLEET_CAP=0
  cluster_red game
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  assert_success
  refute_output --partial 'to its board row'
  assert_not_called 'wt new'
  [ -n "$(qitem queued "$old")" ] || fail "the item held past DISPATCH_STARVED_MIN went back to its row"
  [ -n "$(qitem queued "$fresh")" ] || fail "the fresh item left the queue"
  # What stays queued records the hold as its outside hold, so the queued age skips it (ar-4554).
  [ "$(agent-queue list --json --state queued 2>/dev/null | jq -r --arg s "$old" 'select(.slug == $s) | "\(.outside_hold) \(.ready)"')" = "cluster infra: k3s nodes red null" ] || fail "the held item kept its ready behind the hold"
}

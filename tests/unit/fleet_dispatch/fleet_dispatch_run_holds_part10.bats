#!/usr/bin/env bats
# A part of fleet_dispatch_run_holds.bats (see its header), split so each part fits one shard (ar-8486).

load 'fleet_dispatch_run_holds'

@test "run places a light queue item on a fleet worker when this machine is over its load pace" {
  game_ready
  worker '2.0 16 1 50'
  # The fixture board row is not under test: the early promote would queue it and start it with the item, so the board starts empty.
  : > "$NOTES_FIXTURE/rows.game.human"
  echo "$(( $(nproc) * 2 )).00 1 1 1/1 1" > "$DISPATCH_LOADAVG"
  agent-queue add --project game --slug fix-menu --priority high "Fix the menu sides" >/dev/null
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  assert_success
  assert_output --partial 'on razer-laptop'
  # The worker links its own account dirs first, so its pane opens on the prompt, not a first-run screen.
  local link wtnew
  link=$(grep -n "exec env 'claude-acct' 'link'" "$NOTES_FIXTURE/calls.log" | awk 'NR<=1' | cut -d: -f1)
  wtnew=$(grep -n '^wt new --host razer-laptop' "$NOTES_FIXTURE/calls.log" | awk 'NR<=1' | cut -d: -f1)
  [ -n "$link" ] && [ "$link" -lt "$wtnew" ] || fail "claude-acct link did not run on the worker before wt new (link=$link wt=$wtnew)"
  # Its trust prompt is answered on the worker, whose tmux holds the pane, not on this machine.
  grep -qF "exec env 'claude-acct' 'trust' 'lab' '=game-agent-1:' 'bypass permissions on'" "$NOTES_FIXTURE/calls.log" || fail "claude-acct trust did not run on the worker"
  ! grep -q '^claude-acct trust' "$NOTES_FIXTURE/calls.log" || fail "claude-acct trust ran on this machine for a worker pane"
  assert_called "wt new --host razer-laptop --server lab --detach -c $SANDBOX/repos/game :: AGENT_QUEUE_ITEM=fix-menu"
  f=$(qitem running fix-menu)
  [ -n "$f" ] || fail "fix-menu is not running"
  assert_equal "$(qfield "$f" host) $(qfield "$f" session)" 'razer-laptop lab:game-agent-1'
  # Its @dispatch mark goes to the worker's tmux, not this machine's.
  assert_called 'ssh -n -T -o BatchMode=yes -o ConnectTimeout=5 -o ServerAliveInterval=5 -o ServerAliveCountMax=2 -p 22 kb@192.0.2.26 PATH="$HOME/.local/bin:$PATH" LANG="${LANG:-C.UTF-8}" exec env '\''tmux'\'' '\''-L'\'' '\''lab'\'' '\''set-option'\'''
  # The start reaches origin, then the worker's store pulls it and reads it running, so a close there
  # moves running to done instead of a stale queued copy (a rename/rename that stopped razer-laptop's
  # sync, ar-3439). The push is a full sync in the foreground: a --now one leaves its write to a sync
  # already waiting and returns before origin has it (cachyos-x8664-main, 2026-12-02).
  local push pull check prepush
  ! grep -qx 'store-sync --now' "$NOTES_FIXTURE/calls.log" || fail "the start pushed with a --now sync, which can return before origin has the move"
  # The item reaches origin before the pane opens, so the worker's session reads it from its first command
  # (ar-8035): the round's one full sync before its launches, none inside the launch (ar-8363).
  assert_output --regexp 'start: store push for fix-menu before their panes: [0-9]+s'
  prepush=$(awk -v l="$link" -v w="$wtnew" 'NR > l && NR < w && /^store-sync *$/ { print NR; exit }' "$NOTES_FIXTURE/calls.log")
  [ -z "$prepush" ] || fail "the launch ran its own sync between its account link and wt new; the round pushes for it (link=$link wt=$wtnew)"
  assert_equal "$(awk -v l="$link" 'NR < l && /^store-sync *$/' "$NOTES_FIXTURE/calls.log" | wc -l)" 1   # the round's push: this pass fills after its starts
  # The first bare sync after wt new is the round's push of its starts.
  assert_output --regexp 'start: store push for fix-menu after their starts: [0-9]+s'
  push=$(awk -v w="$wtnew" 'NR > w && /^store-sync *$/ { print NR; exit }' "$NOTES_FIXTURE/calls.log")
  pull=$(grep -n '^systemd-run --user --wait --quiet --collect store-sync$' "$NOTES_FIXTURE/calls.log" | awk 'NR<=1' | cut -d: -f1)
  check=$(grep -nF "exec env 'agent-queue' 'show' 'fix-menu'" "$NOTES_FIXTURE/calls.log" | awk 'NR<=1' | cut -d: -f1)
  [ -n "$push" ] && [ -n "$pull" ] && [ -n "$check" ] && [ "$wtnew" -lt "$push" ] && [ "$push" -lt "$pull" ] && [ "$pull" -lt "$check" ] ||
    fail "the start was not pushed, pulled on the worker and read back there in that order (wt=$wtnew push=$push pull=$pull check=$check)"
  refute_output --partial 'a close there before its next sync conflicts'
  # The start says each step's seconds, so a slow start names its slow step; the round's push and pull are not its steps (ar-8066).
  assert_output --regexp 'start steps for fix-menu on razer-laptop: lock [0-9]+s, load [0-9]+s, checks [0-9]+s, brief [0-9]+s, link [0-9]+s, wt [0-9]+s, record [0-9]+s, events [0-9]+s'
  refute_output --regexp 'start steps for fix-menu on razer-laptop: [a-z0-9, ]*(sync|pull)'
  assert_output --regexp 'start: store pull on razer-laptop for fix-menu: [0-9]+s'
}

# ar-8969: claude-acct link exits 0, so a failed link is ssh's own exit; 255 is a worker that did not answer, which fleet-hosts or ssh already said.
@test "a start whose claude-acct link on the worker exits 255 says no first-run screen, and another exit says its number (ar-8969)" {
  game_ready
  worker '2.0 16 1 50'
  echo "$(( $(nproc) * 2 )).00 1 1 1/1 1" > "$DISPATCH_LOADAVG"
  sed -i '2i [ "${1:-}" != link ] || exit "$(cat "$NOTES_FIXTURE/link.rc")"' "$SANDBOX/bin/claude-acct"
  agent-queue add --project game --slug fix-menu --priority high "Fix the menu sides" >/dev/null
  echo 255 > "$NOTES_FIXTURE/link.rc"
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  assert_output --partial 'on razer-laptop'
  refute_output --partial 'claude-acct link failed'
  # NEGATIVE CONTROL: another exit is still said, with its number and no first-run claim.
  agent-queue add --project game --slug fix-tabs --priority high "Fix the tab sides" >/dev/null
  echo 7 > "$NOTES_FIXTURE/link.rc"
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  assert_output --partial 'claude-acct link failed on razer-laptop (exit 7)'
}

@test "pass record: a held pass writes its gate, started 0 and no floor (ar-5022)" {
  local d="$HOME/.local/state/agentctl/fleet-dispatch"
  two_items
  acct "main:pace::5 points over its weekly pace (17% used, 7% of its week gone, 5 points of slack)"
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  assert_equal "$(outcome)" BLOCKED
  [ "$(wc -l < "$d/passes.jsonl")" = 1 ] || fail "$(cat "$d/passes.jsonl")"
  assert_equal "$(last_pass)" '{"outcome":"BLOCKED","gate":"no account has room","started":0,"floor":false,"paced":false}'
  jq -e '.ts | test("^20[0-9]{2}-[0-9]{2}-[0-9]{2}T")' "$d/passes.jsonl" >/dev/null || fail "no ISO ts: $(cat "$d/passes.jsonl")"
  # NEGATIVE CONTROL: a dry run is no pass and writes no record
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run --dry-run
  [ "$(wc -l < "$d/passes.jsonl")" = 1 ] || fail "a dry run wrote a record: $(cat "$d/passes.jsonl")"
}

@test "pass record: a pass with every run unit held writes that as its gate (ar-5022)" {
  six_of_six_units
  agent-queue add --project game --slug later-one --priority high "later one" >/dev/null
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  assert_success
  assert_equal "$(last_pass | jq -r '[.gate, .started, .floor] | @tsv')" "$(printf 'at N run units held, none free, starting nothing\t0\tfalse')"
}

# ar-8065: each real room read leaves one room.jsonl line beside passes.jsonl, {ts, runnable, room, live, free, wake},
# which fleet-bench close_to_start_p90_s joins to the queue's closes and starts.
@test "room record: a pass writes the runnable items it saw, its room, live and the free units; a held item is not runnable and a dry run writes none (ar-8065)" {
  local f="$HOME/.local/state/agentctl/fleet-dispatch/room.jsonl"
  six_of_six_units
  agent-queue add --project game --slug later-one --priority high "later one" >/dev/null
  agent-queue add --project game --slug held-one --tags "at:2099-01-01T00:00" "held one" >/dev/null
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  assert_success
  [ -s "$f" ] || fail "no room record"
  assert_equal "$(tail -n 1 "$f" | jq -c '[.runnable, .room, .free, .wake, (.ts | test("^20[0-9]{2}-"))]')" '[1,0,0,null,true]'
  local n; n=$(wc -l < "$f")
  # NEGATIVE CONTROL: a dry run reads the room but writes no record
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run --dry-run
  assert_equal "$(wc -l < "$f")" "$n"
}

# ar-12441: on razer a read with no run units free (an earlier read's launch held the last one, its start seconds away)
# wrote room 0 with held null, so close_to_start_p90_s counted each close it ended as a start lost: 13 of 13 after the
# #7580 fix. A read none fits while an item is runnable names its hold.
@test "room record: a read with a runnable item and no run units free names units; one with nothing runnable names none (ar-12441)" {
  local f="$HOME/.local/state/agentctl/fleet-dispatch/room.jsonl"
  six_of_six_units
  agent-queue add --project game --slug later-one --priority high "later one" >/dev/null
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  assert_success
  assert_equal "$(tail -n 1 "$f" | jq -c '[.runnable, .room, .free, .held]')" '[1,0,0,"units"]'
  # NEGATIVE CONTROL: the same full machine with no runnable item owes no start, so its line names no hold
  local k; k=$(wc -l < "$f")
  agent-queue drop later-one >/dev/null
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  assert_success
  assert_equal "$(sed -n "$(( k + 1 ))p" "$f" | jq -c '[.runnable, .room, .held]')" '[0,0,null]'
}

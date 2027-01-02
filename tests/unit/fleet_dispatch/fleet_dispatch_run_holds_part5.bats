#!/usr/bin/env bats
# A part of fleet_dispatch_run_holds.bats (see its header), split so CI shards can spread them (ar-5740, ar-8405).
# The setup and fixtures all of them use are in fleet_dispatch_run_holds.bash beside it.

load 'fleet_dispatch_run_holds'


# Promote stamps each row's asker from notes' chain event log, the agent's, a script's and the human's apart.
@test "the fill promotes every #requested row, and promote stamps the asker by notes' chain event log" {
  project game beta "$SANDBOX/repos/game"
  project app beta "$SANDBOX/repos/app"
  export DISPATCH_NOTES_INGEST="$SANDBOX/ingest.jsonl"
  # A session's `--want human` (wind-down) is the agent's; a voice note is the human's. Each row carries
  # its id, which the pick's key and promote's stamp both are, as on the agent board.
  jq -cn '{id: "ga-1", action: "added", want: "human", by: "agent", session_id: "s-1"}' > "$DISPATCH_NOTES_INGEST"
  jq -cn '{id: "ga-2", action: "added", want: "voice"}' >> "$DISPATCH_NOTES_INGEST"
  # A script logs no session either, so a sessionless `--want human` is the human's only with no named tool.
  jq -cn '{id: "ga-3", action: "added", want: "human", by: "fleet-dispatch"}' >> "$DISPATCH_NOTES_INGEST"
  row game human ga-3 "- [ ] retry the probe #high #requested $T <!-- id:ga-3 -->"
  verdict game human ga-3 dispatch
  row game human ga-1 "- [ ] tidy the hook #high #requested $T <!-- id:ga-1 -->"
  verdict game human ga-1 dispatch
  row game human ga-2 "- [ ] fix crash on load #high #requested $T <!-- id:ga-2 -->"
  verdict game human ga-2 dispatch
  row app human 'fix app crash' "- [ ] fix app crash #low $T"
  verdict app human 'fix app crash' dispatch
  run "$REPO_ROOT/.local/bin/fleet-dispatch" fill
  assert_success
  local f
  f=$(grep -rl 'tidy the hook' "$AGENT_QUEUE_DIR" 2>/dev/null | awk 'NR<=1')
  [ -n "$f" ] || fail "the agent's #requested row was left out of the fill: $output"
  grep -q '^asker: agent$' "$f" || fail "promote did not stamp the agent's row as the agent's: $(cat "$f")"
  f=$(grep -rl 'retry the probe' "$AGENT_QUEUE_DIR" 2>/dev/null | awk 'NR<=1')
  [ -n "$f" ] || fail "the script's #requested row was left out of the fill: $output"
  ! grep -q '^asker: human$' "$f" || fail "a script's sessionless #requested row was read as the human's: $(cat "$f")"
  f=$(grep -rl 'fix crash on load' "$AGENT_QUEUE_DIR" 2>/dev/null | awk 'NR<=1')
  [ -n "$f" ] || fail "the human's #requested row was left out of the fill: $output"
  grep -q '^asker: human$' "$f" || fail "promote did not stamp the row's asker: $(cat "$f")"
}

@test "overlaps: an item whose row is like a running item's starts while that item runs, as no file of either is held" {
  project game beta "$SANDBOX/repos/game"
  started_item live lab:game-agent-l1
  printf 'game-agent-l1\n' > "$NOTES_FIXTURE/tmux.sessions.lab"
  agent-queue add --project game --slug later --priority high "the menu again" >/dev/null
  agent-queue set later overlaps=live >/dev/null
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  assert_success
  refute_output --partial 'overlaps'
  assert_output --regexp 'started [^ ]+: game: later'
}

# 2026-12-18 (ar-4935, the human): load and cost are the only limits on how many start; the project share cap went.
# A project that took most of the day's starts still starts its next item when the room is free.
@test "a project over its old share still starts when room is free" {
  run_room 1
  two_items
  share_history 3 1
  # game's page still carries the old #dispatch/share/30 tag; it caps nothing now.
  printf '#!/bin/sh\nprintf "game\\tshare\\t30\\n"\n' > "$SANDBOX/switches"; chmod +x "$SANDBOX/switches"
  export DISPATCH_SWITCHES_CMD="$SANDBOX/switches"
  run "$REPO_ROOT/.local/bin/fleet-dispatch" headroom
  refute_output --partial 'project share'
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  assert_success
  assert_output --partial 'started game-agent-1: game: fix-game'
  refute_output --partial 'project share'
  [ -n "$(qitem queued fix-app)" ] || fail "the cap of 1 let a second item start"
}

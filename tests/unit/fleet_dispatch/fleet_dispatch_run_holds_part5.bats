#!/usr/bin/env bats
# A part of fleet_dispatch_run_holds.bats (see its header), split so CI shards can spread them (ar-5740, ar-8405).
# The setup and fixtures all of them use are in fleet_dispatch_run_holds.bash beside it.
# shard-seconds: 144 (main run 48349454627's per-test JUnit times for these tests, after the ar-8486 split; tests/shard.sh reads it until main's table lists this file)

load 'fleet_dispatch_run_holds'


# Promote stamps each row's asker from notes' chain event log, the agent's, a script's and the human's apart.
@test "the fill promotes every #requested row, and promote stamps the asker by notes' chain event log" {
  project game beta "$SANDBOX/repos/game"
  project app beta "$SANDBOX/repos/app"
  export DISPATCH_NOTES_INGEST="$SANDBOX/ingest.jsonl" DISPATCH_LOW_WATER=4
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
  f=$(grep -rl 'tidy the hook' "$AGENT_QUEUE_DIR" 2>/dev/null | head -n1)
  [ -n "$f" ] || fail "the agent's #requested row was left out of the fill: $output"
  grep -q '^asker: agent$' "$f" || fail "promote did not stamp the agent's row as the agent's: $(cat "$f")"
  f=$(grep -rl 'retry the probe' "$AGENT_QUEUE_DIR" 2>/dev/null | head -n1)
  [ -n "$f" ] || fail "the script's #requested row was left out of the fill: $output"
  ! grep -q '^asker: human$' "$f" || fail "a script's sessionless #requested row was read as the human's: $(cat "$f")"
  f=$(grep -rl 'fix crash on load' "$AGENT_QUEUE_DIR" 2>/dev/null | head -n1)
  [ -n "$f" ] || fail "the human's #requested row was left out of the fill: $output"
  grep -q '^asker: human$' "$f" || fail "promote did not stamp the row's asker: $(cat "$f")"
}


# P3 of plan i-want-he-final-soft-dragonfly (ar-10416): no hold keeps queued work waiting while run units are free.
@test "min_live: a short class's heavy item waiting on run units keeps none of them: a light item of the other class starts on the free unit" {
  five_of_six_units
  min_live_classes 1
  agent-queue add --project game --slug big-game --priority high --tags gamework --weight heavy "big game"
  agent-queue add --project game --slug small-rest --priority high --weight light "small rest"
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  assert_success
  refute_output --partial 'its class under min_live'
  assert_output --regexp 'started [^ ]+: game: small-rest'
  [ -n "$(qitem queued big-game)" ] || fail "the heavy item left the queue with one unit free"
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

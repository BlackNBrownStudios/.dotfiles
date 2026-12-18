#!/usr/bin/env bats
# A part of fleet_dispatch_run_holds.bats (see its header), split so CI shards can spread them (ar-5740, ar-8405).
# The setup and fixtures all of them use are in fleet_dispatch_run_holds.bash beside it.
# shard-seconds: 144 (main run 48349454627's per-test JUnit times for these tests, after the ar-8486 split; tests/shard.sh reads it until main's table lists this file)

load 'fleet_dispatch_run_holds'


# ar-4912: every `--want` stamps #requested, a session's wind-down leftovers included, so an item an
# agent filed (asker=agent) counts under the cap; the human's own (asker=human) still passes it.
@test "project share: a #requested item an agent filed (asker=agent) waits at the cap; the human's starts" {
  export ACCT_FLEET_CAP=1
  project game beta "$SANDBOX/repos/game"
  project app beta "$SANDBOX/repos/app"
  share_history 1 1
  agent-queue add --project game --slug follow-up --priority high --tags requested "an agent's follow-up" >/dev/null
  agent-queue set follow-up asker=agent >/dev/null
  agent-queue add --project app --slug fix-app --priority low "fix the app" >/dev/null
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  assert_success
  assert_output --partial 'started game-agent-1: app: fix-app'
  assert_output --partial 'held by project share'
  [ -n "$(qitem queued follow-up)" ] || fail "the agent's #requested item started past the cap"
  # The control: the same item in the human's words passes the cap, with other work still queued.
  agent-queue move fix-app done --status cancelled >/dev/null
  agent-queue add --project app --slug fix-app-2 --priority low "fix the app" >/dev/null
  agent-queue set follow-up asker=human >/dev/null
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  assert_success
  assert_output --partial 'started game-agent-1: game: follow-up'
  refute_output --partial 'held by project share'
}


# 2026-12-01: the fill no longer passes a full share's rows over (the human: block none); promote still stamps each row's asker.
@test "project share: a full share's fill promotes the agent's #requested capped row too, and promote stamps the asker by notes' chain event log" {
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
  share_history 1 0
  run "$REPO_ROOT/.local/bin/fleet-dispatch" fill
  assert_success
  refute_output --partial "so the board fills from other projects"
  local f
  f=$(grep -rl 'tidy the hook' "$AGENT_QUEUE_DIR" 2>/dev/null | head -n1)
  [ -n "$f" ] || fail "the agent's #requested capped row was left out of the fill: $output"
  grep -q '^asker: agent$' "$f" || fail "promote did not stamp the agent's row as the agent's: $(cat "$f")"
  f=$(grep -rl 'retry the probe' "$AGENT_QUEUE_DIR" 2>/dev/null | head -n1)
  [ -n "$f" ] || fail "the script's #requested capped row was left out of the fill: $output"
  ! grep -q '^asker: human$' "$f" || fail "a script's sessionless #requested row was read as the human's: $(cat "$f")"
  f=$(grep -rl 'fix crash on load' "$AGENT_QUEUE_DIR" 2>/dev/null | head -n1)
  [ -n "$f" ] || fail "the human's #requested capped row was left out of the fill: $output"
  grep -q '^asker: human$' "$f" || fail "promote did not stamp the row's asker: $(cat "$f")"
}


# 2026-12-01: held_return sent share-held board items back to their rows (the human: block none): the cap holds starts, never the queue.
@test "project share: held_return returns no board item the cap has held DISPATCH_STARVED_MIN" {
  project game beta "$SANDBOX/repos/game"
  row game human 'fix crash on load' "- [ ] fix crash on load #high $T"
  verdict game human 'fix crash on load' dispatch
  row game human 'fix crash on save' "- [ ] fix crash on save #high $T"
  verdict game human 'fix crash on save' dispatch
  run "$REPO_ROOT/.local/bin/fleet-dispatch" fill
  assert_success
  local old fresh
  old=$(agent-queue list --json --state queued 2>/dev/null | jq -r 'select(.title | test("load")) | .slug')
  fresh=$(agent-queue list --json --state queued 2>/dev/null | jq -r 'select(.title | test("save")) | .slug')
  [ -n "$old" ] && [ -n "$fresh" ] || fail "the fill queued no item for each row"
  sed -i 's/^queued: .*/queued: 2026-01-01T00:00:00Z/' "$(qitem queued "$old")"
  export DISPATCH_STARVED_MIN=60 ACCT_FLEET_CAP=0
  share_history 1 0
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  refute_output --partial 'to its board row'
  [ -n "$(agent-queue list --json --state active 2>/dev/null | jq -r --arg s "$old" 'select(.slug == $s) | .slug')" ] || fail "the share-held item left the queue"
  [ -n "$(agent-queue list --json --state active 2>/dev/null | jq -r --arg s "$fresh" 'select(.slug == $s) | .slug')" ] || fail "the fresh item left the queue"
}


@test "project share: the canary top-up names the full projects, so a Claude lane skips those alone" {
  project game beta "$SANDBOX/repos/game"
  export DISPATCH_CANARY_KEEP=2
  stub fleet-triage "[ \"\$1\" = canary ] || exit 0; echo \"\$*\" >> '$SANDBOX/bench.calls'; echo 'canary: 1 queued'"
  # A Claude canary the cap holds keeps no lane busy, so it is not counted.
  agent-queue add --project game --slug ca-held --from canary --tags canary "a claude canary" >/dev/null
  share_history 1 0
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  assert_output --partial 'canary top-up (keep 2, 0 queued, 2 wanted, Claude lanes skip the full share of game): canary: 1 queued'
  assert_equal "$(cat "$SANDBOX/bench.calls")" 'canary queue --max 2 --off-claude game'
  # The negative control: the cap off, the same pass asks for every lane.
  rm "$SANDBOX/bench.calls"
  DISPATCH_PROJECT_SHARE='' run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  assert_equal "$(cat "$SANDBOX/bench.calls")" 'canary queue --max 2'
}


# Ask GDUmQQ (ar-4554): a canary on a harness with its own source spends no Claude session, as a trainee start does not.
@test "project share: a canary pinned to a harness with its own source passes the cap; a Claude one waits" {
  local full sourced claude plain
  share_state() { :; }
  SHARE_STATE='{"full":true,"total":2,"projects":{"game":{"cap":30,"n":2,"full":true}},"sourced":["codex"]}'
  sourced='{"slug":"ca-cx","project":"game","agent":"codex","from":"canary","tags":"canary"}'
  claude='{"slug":"ca-cl","project":"game","agent":"claude","from":"canary","tags":"canary"}'
  plain='{"slug":"fix-cx","project":"game","agent":"codex","tags":""}'
  [ -z "$(share_why "$sourced")" ] || fail "the sourced canary was held: $(share_why "$sourced")"
  [[ "$(share_why "$claude")" == "project share: "* ]] || fail "the Claude canary passed the cap"
  [[ "$(share_why "$plain")" == "project share: "* ]] || fail "a plain item on a sourced harness passed the cap"
  # pr_queue_depth applies the same test.
  runnable() { printf '%s\n' "$sourced" "$claude" "$plain"; }
  assert_equal "$(queue_depth)" 1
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

#!/usr/bin/env bats
# A part of fleet_dispatch_reap_settle.bats (see its header), split so each part fits one pool shard, under tests/shard.sh's SHARD_POOL_SECONDS (ar-8486).
# shard-seconds: 158 (main run 48349454627's per-test JUnit times for these tests; tests/shard.sh reads it until main's table lists this file)

load 'common'


# Confirmed gone stays gone: settle_item leaves an item whose PR is open waiting, and it must not
# re-enter the mark-then-confirm cycle, logging a fresh miss and settling half as often.
@test "reap keeps a confirmed miss for an item it parks in review on its open PR" {
  pr_item OPEN
  agent-queue move fix-crash waiting >/dev/null
  sed -i 's/^agent: claude$/agent: claude\nsessions: old-1/' "$AGENT_QUEUE_DIR"/waiting/*-fix-crash.md
  printf 'game-agent-1\n' > "$NOTES_FIXTURE/tmux.sessions.lab"
  stub agent-panel 'echo "{\"target\":\"lab/game-agent-1:1\",\"status\":\"busy\",\"session_id\":\"new-1\"}"'
  stub agent-ask 'exit 0'
  export DISPATCH_REAP_CONFIRM=0
  for _ in 1 2 3 4; do cmd_reap >/dev/null; done
  [ -n "$(qitem review fix-crash)" ] || fail "the item did not park in review"
  [ -e "$FLEET_DISPATCH_DIR/reap-miss/fix-crash" ] || fail "the confirmed mark was dropped"
  run grep -c 'is not on agent-panel' "$FLEET_DISPATCH_JOURNAL"
  assert_output 1
}


@test "reap moves nothing when it cannot read the sessions or the asks" {
  project game beta "$SANDBOX/repos/game"
  started_item p lab:game-agent-1 '' '' human waiting
  printf 'game-agent-1\n' > "$NOTES_FIXTURE/tmux.sessions.lab"
  stub agent-panel 'exit 1'
  stub agent-ask 'exit 0'
  run cmd_reap
  [ -n "$(qitem waiting p)" ] || fail "moved an item on an unreadable agent-panel"
  stub agent-panel 'echo "{\"target\":\"lab/game-agent-1:1\",\"status\":\"busy\"}"'
  stub agent-ask 'exit 1'
  run cmd_reap
  [ -n "$(qitem waiting p)" ] || fail "moved an item on an unreadable agent-ask"
}


@test "reap reads the server from the item: a live session on default is kept, one gone from it is settled" {
  project game beta "$SANDBOX/repos/game"
  row game human 'fix crash' '- [/] fix crash'
  started_item fix-crash default:game-agent-1 run '' 'board:game:fix crash'
  printf 'game-agent-1\n' > "$NOTES_FIXTURE/tmux.sessions.default"
  stub agent-panel 'exit 0'; stub agent-ask 'exit 0'
  run cmd_reap
  [ -n "$(qitem running fix-crash)" ] || fail "reaped a session live on the server its item names"
  assert_not_called 'start'

  # The same name live on lab only is not this session.
  : > "$NOTES_FIXTURE/tmux.sessions.default"
  printf 'game-agent-1\n' > "$NOTES_FIXTURE/tmux.sessions.lab"
  run cmd_reap
  [ -z "$(qitem running fix-crash)" ] || fail "kept an item whose session is gone from its server"
  grep -qF -- '- [ ] fix crash' "$NOTES_FIXTURE/rows.game.human" || fail "row still started"
}


@test "reap: a recorded session restore has not reopened yet is not reaped, until restore consumes its record (ar-2140)" {
  project game beta "$SANDBOX/repos/game"
  export DISPATCH_REAP_CONFIRM=0   # the second witness has its own test
  row game human 'fix crash' '- [/] fix crash'
  started_item fix-crash lab:game-agent-1 run '' 'board:game:fix crash'
  started_item other lab:game-agent-2 run
  # A hub item records no tmux session, only the Claude that works it.
  started_item hub-work '' run
  sed -i 's/^agent: claude$/agent: claude\nsessions: conv-hub/' "$AGENT_QUEUE_DIR"/running/*-hub-work.md
  mkdir -p "$FLEET_DISPATCH_DIR/panes"
  jq -n '{server: "lab", instance: "1 1", panes: [{session: "game-agent-1", window: "w", cwd: "/x", claude: "conv-1"}]}' \
    > "$FLEET_DISPATCH_DIR/panes/lab.lost.json"
  jq -n '{server: "hub", instance: "2 2", panes: [{session: "dotfiles", window: "h", cwd: "/x", claude: "conv-hub"}]}' \
    > "$FLEET_DISPATCH_DIR/panes/hub.lost.json"
  # A record that will not read holds every session of its server.
  started_item odd default:game-agent-5 run
  : > "$NOTES_FIXTURE/tmux.sessions.default"
  echo '{"server": "default", "pan' > "$FLEET_DISPATCH_DIR/panes/default.lost.json"
  # A miss from before the death is no witness once the record holds the item.
  mkdir -p "$FLEET_DISPATCH_DIR/reap-miss" && date +%s > "$FLEET_DISPATCH_DIR/reap-miss/hub-work"
  stub agent-panel 'echo "{\"target\":\"lab/game-agent-9:1\",\"status\":\"busy\",\"session_id\":\"someone-else\"}"'
  stub agent-ask 'exit 0'
  run cmd_reap; run cmd_reap
  assert_success
  [ -n "$(qitem running fix-crash)" ] || fail "reaped a session its lost record still owes a reopen"
  grep -qF -- '- [/] fix crash' "$NOTES_FIXTURE/rows.game.human" || fail "un-started the row of a session owed a reopen"
  [ -n "$(qitem running hub-work)" ] || fail "reaped a hub conversation its lost record still owes a reopen"
  [ ! -e "$FLEET_DISPATCH_DIR/reap-miss/hub-work" ] || fail "kept a miss mark while the record held the item"
  [ -n "$(qitem running odd)" ] || fail "an unreadable lost record let reap settle its server's session"
  # Negative control: a session no record holds is gone as before.
  [ -z "$(qitem running other)" ] || fail "kept a gone session no lost record holds"

  # Restore consumed the records: a session still missing now is gone.
  mv "$FLEET_DISPATCH_DIR/panes/lab.lost.json" "$FLEET_DISPATCH_DIR/panes/lab.restored.json"
  mv "$FLEET_DISPATCH_DIR/panes/hub.lost.json" "$FLEET_DISPATCH_DIR/panes/hub.restored.json"
  run cmd_reap; run cmd_reap
  [ -z "$(qitem running fix-crash)" ] || fail "kept a gone session after restore finished"
  [ -z "$(qitem running hub-work)" ] || fail "kept a gone hub conversation after restore finished"
}


@test "reap: a lost record holds an item by its Claude, so a later item in a recycled lane is reaped (ar-7853)" {
  project game beta "$SANDBOX/repos/game"
  export DISPATCH_REAP_CONFIRM=0
  # The record's conversation in lane game-agent-1 was conv-old.
  mkdir -p "$FLEET_DISPATCH_DIR/panes"
  jq -n '{server: "lab", instance: "1 1", panes: [{session: "game-agent-1", window: "w", cwd: "/x", claude: "conv-old"}]}' \
    > "$FLEET_DISPATCH_DIR/panes/lab.lost.json"
  # A later item wt started in the same lane name, with a Claude of its own.
  started_item later lab:game-agent-1 run
  sed -i 's/^agent: claude$/agent: claude\nsessions: conv-new/' "$AGENT_QUEUE_DIR"/running/*-later.md
  # Negative control: the item whose Claude the record holds stays owed its reopen.
  started_item owed lab:game-agent-1 run
  sed -i 's/^agent: claude$/agent: claude\nsessions: conv-old/' "$AGENT_QUEUE_DIR"/running/*-owed.md
  # A record that will not read still holds an item that records its Claude: cannot-tell is live.
  started_item blind default:game-agent-5 run
  sed -i 's/^agent: claude$/agent: claude\nsessions: conv-blind/' "$AGENT_QUEUE_DIR"/running/*-blind.md
  : > "$NOTES_FIXTURE/tmux.sessions.default"
  echo '{"server": "default", "pan' > "$FLEET_DISPATCH_DIR/panes/default.lost.json"
  stub agent-panel 'echo "{\"target\":\"lab/game-agent-9:1\",\"status\":\"busy\",\"session_id\":\"someone-else\"}"'
  stub agent-ask 'exit 0'
  run cmd_reap; run cmd_reap
  assert_success
  [ -z "$(qitem running later)" ] || fail "a lost record held a later item by its recycled lane name"
  [ -n "$(qitem running owed)" ] || fail "reaped an item whose Claude the lost record still owes a reopen"
  [ -n "$(qitem running blind)" ] || fail "an unreadable lost record let reap settle an item that records its Claude"
}


@test "reap: a lost record holds an item by its newest Claude only, so one restarted after the death is reaped" {
  project game beta "$SANDBOX/repos/game"
  export DISPATCH_REAP_CONFIRM=0
  mkdir -p "$FLEET_DISPATCH_DIR/panes"
  jq -n '{server: "lab", instance: "1 1", panes: [{session: "game-agent-1", window: "w", cwd: "/x", claude: "conv-old"}]}' \
    > "$FLEET_DISPATCH_DIR/panes/lab.lost.json"
  # Dispatch restarted the item after the death: conv-old is on the record, its newer conv-new ended too.
  started_item moved lab:game-agent-2 run
  sed -i 's/^agent: claude$/agent: claude\nsessions: conv-old conv-new/' "$AGENT_QUEUE_DIR"/running/*-moved.md
  # Negative control: an item whose newest Claude is the one on the record stays owed its reopen.
  started_item owed lab:game-agent-1 run
  sed -i 's/^agent: claude$/agent: claude\nsessions: conv-older conv-old/' "$AGENT_QUEUE_DIR"/running/*-owed.md
  stub agent-panel 'echo "{\"target\":\"lab/game-agent-9:1\",\"status\":\"busy\",\"session_id\":\"someone-else\"}"'
  stub agent-ask 'exit 0'
  run cmd_reap; run cmd_reap
  assert_success
  [ -z "$(qitem running moved)" ] || fail "a lost record held an item by a Claude it had before its restart"
  [ -n "$(qitem running owed)" ] || fail "reaped an item whose newest Claude the lost record still owes a reopen"
}


@test "tier3 gate: a cleanup row ranks first and promotes high, a feat or a deps bump merges behind the same gate, an L row is left to route" {
  pr_lane_ready
  row agent-runtime agent 'drop the dead timer' '- [ ] chore(timer): drop the dead timer #tier/3 #low'
  row agent-runtime agent 'prune the hooks' '- [ ] refactor(hooks): prune the dead hooks #tier/3'
  row agent-runtime agent 'add a panel' '- [ ] feat(panel): add a timer panel #tier/3'
  # A chore that bumps a dependency is shared infrastructure (DISPATCH_CLEANUP_NOT), not cleanup.
  row agent-runtime agent 'bump jq' '- [ ] chore(deps): bump jq to 1.8 #tier/3'
  pr_lane_verdict 'drop the dead timer' timer; pr_lane_verdict 'prune the hooks' hooks false L; pr_lane_verdict 'add a panel' panel; pr_lane_verdict 'bump jq' jq

  fill --dry-run --json
  # Cleanup ranks first (its #low lifted to high); every S or M tier-3 row is the one gate's.
  assert_equal "$(jq -r 'select(.state == "ready" and .worker == "tier3") | .key' <<<"$output" | paste -sd, -)" 'drop the dead timer,bump jq,add a panel'
  fill
  assert_success
  f=$(agent-queue list --json --state queued | jq -r 'select(.title | test("drop the dead timer")) | .slug')
  [ -n "$f" ] || fail "the cleanup row was not queued"
  run agent-queue show "$f" --json
  assert_equal "$(jq -r '"\(.tags) | \(.priority) | \(.hold // "")"' <<<"$output")" 'cleanup tier3 | high | '
  run item_brief "$output"
  refute_output --partial -- '--pr-only'
  assert_output --partial 'agent-land refuses a tier-3 PR without that line'
  assert_output --partial 'Merge with agent-land'
  # The L row the judge skipped is neither started nor queued by fill: route gives it a shaping item (route_rows).
  [ "$(state_of 'prune the hooks')" = '- [ ]' ] || fail "an L cleanup row was started"
  assert_equal "$(pr_lane_keys)" 'add a panel,bump jq'
  g=$(agent-queue list --json --state queued | jq -r 'select(.title | test("add a timer panel")) | .slug')
  run item_brief "$(agent-queue show "$g" --json)"
  refute_output --partial -- '--pr-only'
  assert_output --partial 'agent-land refuses a tier-3 PR without that line'
}


@test "tier3 gate: a tier-3 cleanup pick ranks as a day pick does, and a focus project adds nothing" {
  pr_lane_ready
  focus_on agent-runtime
  row agent-runtime agent 'drop the dead timer' '- [ ] chore(timer): drop the dead timer #tier/3'
  pr_lane_verdict 'drop the dead timer' timer
  run t3_picks "$(t3_rows '')"
  assert_success
  assert_equal "$(jq -r .why <<<"$output")" 'cleanup, tier3, #normal, alpha'
}


@test "reap closes a queue item whose session ended: ok with a PR, failed without; a closed one is left alone" {
  project game beta "$SANDBOX/repos/game"
  agent-queue add --project game --slug a "do a"
  agent-queue add --project game --slug b "do b"
  agent-queue add --project game --slug c "do c"
  stub wt 'echo "game-$WT_N"'
  for s in a b c; do WT_N=$s cmd_start --item "$s" >/dev/null; done
  agent-queue set a pr=12 merged=0123abcd
  agent-queue move c done --status ok
  printf 'game-c\n' > "$NOTES_FIXTURE/tmux.sessions.lab"
  run cmd_reap
  assert_success
  assert_output --partial 'failed queue item b'
  assert_equal "$(qfield "$(ls "$AGENT_QUEUE_DIR"/done/*/*-a.md)" status)" ok
  assert_equal "$(qfield "$(ls "$AGENT_QUEUE_DIR"/done/*/*-b.md)" status)" failed
}


# The exit that held about 20 of razer's 36 dotfiles trees (ar-9532): a run's session died mid-work, reap
# settled its item and left the tree. Reap archives it once the item is out of running and waiting.
@test "reap archives a gone run's tree once its item leaves running, and keeps the note settle wrote" {
  project game beta "$SANDBOX/repos/game"
  started_item fix-crash lab:game-agent-1
  : > "$NOTES_FIXTURE/tmux.sessions.lab"
  stub wt 'echo "wt $*" >> "$NOTES_FIXTURE/calls.log"; [ "$1" != archive ] || echo "archived $2 to /x/archive/$2@T.bundle"'
  run cmd_reap
  assert_success
  [ -z "$(qitem running fix-crash)" ] || fail "the gone session's item stayed running"
  grep -qxF 'wt archive game-agent-1' "$NOTES_FIXTURE/calls.log" || fail "reap did not archive the gone run's tree"
  f=$(find "$AGENT_QUEUE_DIR" -name "*-fix-crash.md" -print -quit)
  [[ "$(qfield "$f" note)" == *"$REAP_DIED_NOTE"* && "$(qfield "$f" note)" != *archived* ]] ||
    fail "the archive rewrote the note settle wrote: $(qfield "$f" note)"
  grep -qF "reaped game-agent-1: queue item fix-crash's tree archived to /x/archive/game-agent-1@T.bundle; wt revive puts it back" "$FLEET_DISPATCH_JOURNAL" ||
    fail "the journal does not name the bundle"
}


# A review item's PR head is pushed and its lander works in gh pr checkout, so its gone run's tree goes too:
# review items held 13 of hp-victus's 66 dotfiles trees with no session (2026-12-15). Reap settles a review
# item every pass, so the archive is tried once a session, not an ssh and a fetch each pass.
@test "reap archives a review item's gone tree once, leaves a slot another item holds, and logs a refused archive" {
  pr_item OPEN
  : > "$NOTES_FIXTURE/tmux.sessions.lab"
  # A try that never reached wt (ssh down: 255) is tried again next pass; one wt answered is not.
  stub wt 'echo "wt $*" >> "$NOTES_FIXTURE/calls.log"; exit 255'
  run cmd_reap
  assert_success
  [ -n "$(qitem review fix-crash)" ] || fail "the open PR did not park the item in review"
  grep -qxF 'wt archive game-agent-1' "$NOTES_FIXTURE/calls.log" || fail "reap did not archive the review item's gone tree"
  stub wt 'echo "wt $*" >> "$NOTES_FIXTURE/calls.log"; [ "$1" != archive ] || echo "archived $2 to /x/archive/$2@T.bundle"'
  run cmd_reap
  assert_success
  run grep -cxF 'wt archive game-agent-1' "$NOTES_FIXTURE/calls.log"
  assert_output 2
  run cmd_reap
  assert_success
  [ -n "$(qitem review fix-crash)" ] || fail "the item left review"
  run grep -cxF 'wt archive game-agent-1' "$NOTES_FIXTURE/calls.log"
  assert_output 2
  # A tree wt keeps (landed, occupied) stays, with wt's reason in the journal.
  started_item other lab:game-agent-2
  stub wt 'echo "wt $*" >> "$NOTES_FIXTURE/calls.log"; echo "wt: game-agent-2 is landed; nothing to archive" >&2; exit 1'
  run cmd_reap
  assert_success
  grep -qxF 'wt archive game-agent-2' "$NOTES_FIXTURE/calls.log" || fail "reap did not try the second tree"
  grep -qF "reaped game-agent-2: queue item other's tree not archived (wt archive rc 1): wt: game-agent-2 is landed; nothing to archive" "$FLEET_DISPATCH_JOURNAL" ||
    fail "the journal does not give wt's reason"
  # A recycled slot: game-agent-3 is live with a later item's Claude, so the earlier item's run is gone but the tree is the later one's.
  started_item early lab:game-agent-3
  sed -i 's/^agent: claude$/agent: claude\nsessions: conv-old/' "$AGENT_QUEUE_DIR"/running/*-early.md
  started_item later lab:game-agent-3
  sed -i 's/^agent: claude$/agent: claude\nsessions: conv-new/' "$AGENT_QUEUE_DIR"/running/*-later.md
  printf 'game-agent-3\n' > "$NOTES_FIXTURE/tmux.sessions.lab"
  stub agent-panel 'echo "{\"target\":\"lab/game-agent-3:1\",\"status\":\"busy\",\"session_id\":\"conv-new\"}"'
  stub agent-ask 'exit 0'
  export DISPATCH_REAP_CONFIRM=0
  run cmd_reap; run cmd_reap
  assert_success
  [ -z "$(qitem running early)" ] || fail "the earlier item's gone Claude was not reaped"
  [ -n "$(qitem running later)" ] || fail "reaped the item whose Claude is live"
  if grep -qxF 'wt archive game-agent-3' "$NOTES_FIXTURE/calls.log"; then fail "reap archived a slot a running item holds"; fi
  grep -qF "reaped game-agent-3: queue item early's tree not archived: queue item later holds that slot now" "$FLEET_DISPATCH_JOURNAL" ||
    fail "the journal does not say which item holds the slot"
}

# Each read of an item is an `agent-queue show`, about 0.1 s: a gone item took 5 (restart check, state, fields, row,
# closed check), and 76 gone items a pass on razer spent most of 'reap sessions' (ar-9667). NEGATIVE CONTROL: before
# reap_settle shared its reads this counted 5.
@test "reap reads a gone item twice, before its settle and after it, and still fails it and un-starts its row (ar-9667)" {
  project game beta "$SANDBOX/repos/game"
  row game human 'fix crash' '- [/] fix crash'
  started_item fix-crash lab:game-agent-1 run '' 'board:game:fix crash'
  agent-queue() { [ "$1 ${2-}" != 'show fix-crash' ] || echo show >> "$BATS_TEST_TMPDIR/shows"; command agent-queue "$@"; }
  run cmd_reap
  assert_success
  assert_equal "$(qfield "$(ls "$AGENT_QUEUE_DIR"/done/*/*-fix-crash.md)" status)" failed
  grep -qF -- '- [ ] fix crash' "$NOTES_FIXTURE/rows.game.human" || fail "row still started"
  assert_equal "$(wc -l < "$BATS_TEST_TMPDIR/shows")" 2
}

#!/usr/bin/env bats
# The fourth part of fleet_dispatch_reap_restore.bats (see its header), split so CI shards can spread them: the whole file ran about 700 s on one core, past a pool shard's 10 min guard (PR run 47961421642, ar-8167).
# The fixtures and setup they share are in common.bash beside it.

load 'common'

@test "reap: an item moved while reap reads its PR is left as it is, no note written" {
  pr_item OPEN
  # gh answers after a human requeued the item: the move reap planned is from a state it no longer has.
  gh_script 'agent-queue move fix-crash queued >/dev/null; cat "$NOTES_FIXTURE/pr.state"'
  run cmd_reap
  assert_success
  refute_output --partial 'waiting queue item'
  f=$(qitem queued fix-crash)
  [ -n "$f" ] || fail "the requeue was undone"
  assert_equal "$(qfield "$f" note)" ''
}

@test "reap: a PR gh cannot read leaves the item where it is" {
  pr_item OPEN
  : > "$NOTES_FIXTURE/pr.state"
  run cmd_reap
  assert_success
  assert_equal "$(agent-queue show fix-crash --json | jq -r .state)" running
}

@test "reap: an agent row started with no queue item is un-started only once it stays orphaned DISPATCH_ORPHAN_ROW_HOURS" {
  project game beta "$SANDBOX/repos/game"
  row game agent gm-1 '- [/] fix x <!-- id:gm-1 -->'
  run cmd_reap
  assert_success
  grep -qF -- '- [/] fix x' "$NOTES_FIXTURE/rows.game.agent" || fail "un-started on first sight"
  grep -qP '^bnb\tgame\tgm-1\t[0-9]+$' "$FLEET_DISPATCH_DIR/orphans.tsv" || fail "first sighting not recorded"
  : > "$FLEET_DISPATCH_DIR/orphans.tsv"; orphan_seen game gm-1 23
  run cmd_reap
  grep -qF -- '- [/] fix x' "$NOTES_FIXTURE/rows.game.agent" || fail "un-started before DISPATCH_ORPHAN_ROW_HOURS"
  : > "$FLEET_DISPATCH_DIR/orphans.tsv"; orphan_seen game gm-1 25
  run cmd_reap
  assert_output --partial 'un-started game: gm-1'
  grep -qF -- '- [ ] fix x' "$NOTES_FIXTURE/rows.game.agent" || fail "row still started"
  assert_equal "$(jq -r 'select(.key == "gm-1") | .verdict + ": " + .reason' "$FLEET_DISPATCH_DIR/verdicts.jsonl")" 'failed: started 24h with no queue item'
  ! grep -q gm-1 "$FLEET_DISPATCH_DIR/orphans.tsv" || fail "un-started row still tracked"
}

@test "reap: an orphan whose promote was cut before its add is un-started past the reap grace with no verdict; an item event since its open, a start by anyone else, or a record it cannot read leaves it to the timer (ar-6517)" {
  export DISPATCH_NOTES_INGEST="$SANDBOX/ingest.jsonl"; NOTES_INGEST=$DISPATCH_NOTES_INGEST
  project game beta "$SANDBOX/repos/game"
  row game agent gm-8 '- [/] fix z <!-- id:gm-8 -->'
  ev() { jq -cn --arg a "$1" --arg b "$2" --arg s "$3" '{action: $a, from: "game", id: "gm-8", by: $b, stage: $s}' >> "$NOTES_INGEST"; }
  # promoted once before: its item events precede the row's hand-back, so they do not count
  ev started fleet-dispatch backlog; ev item-added fleet-dispatch queue; ev unstarted fleet-dispatch backlog
  ev tagged fleet-dispatch backlog; ev started fleet-dispatch backlog
  run cmd_reap
  assert_success
  grep -qF -- '- [/] fix z' "$NOTES_FIXTURE/rows.game.agent" || fail "un-started on first sight"
  # an item filed after the start: its promote finished, so the row is the timer's
  cp "$NOTES_INGEST" "$SANDBOX/cut"; ev item-added fleet-dispatch queue
  : > "$FLEET_DISPATCH_DIR/orphans.tsv"; orphan_seen game gm-8 1
  run cmd_reap
  refute_output --partial 'un-started game: gm-8'
  # a start by a session, not by promote
  sed 's/"by":"fleet-dispatch","stage":"backlog"}$/"by":"s-1","stage":"backlog"}/' "$SANDBOX/cut" > "$NOTES_INGEST"
  run cmd_reap
  refute_output --partial 'un-started game: gm-8'
  # no record to read
  rm "$NOTES_INGEST"
  run cmd_reap
  refute_output --partial 'un-started game: gm-8'
  grep -qF -- '- [/] fix z' "$NOTES_FIXTURE/rows.game.agent" || fail "un-started without a cut promote"
  cp "$SANDBOX/cut" "$NOTES_INGEST"
  run cmd_reap
  assert_success
  assert_output --partial 'un-started game: gm-8 (its promote stopped before it filed an item)'
  grep -qF -- '- [ ] fix z' "$NOTES_FIXTURE/rows.game.agent" || fail "row still started"
  ! grep -q gm-8 "$FLEET_DISPATCH_DIR/verdicts.jsonl" 2>/dev/null || fail "a cut promote was judged failed"
  ! grep -q gm-8 "$FLEET_DISPATCH_DIR/orphans.tsv" || fail "un-started row still tracked"
}

@test "reap: an orphan whose newest item closed ok with no PR is closed on that item past the reap grace; a first sighting, a reopen since, or a board it cannot read, leaves it to the timer (ar-6517)" {
  project game beta "$SANDBOX/repos/game"
  row game agent gm-7 '- [/] fix y <!-- id:gm-7 -->'
  agent-queue add --project game --from board:game:gm-7 --slug gm-7 "fix y" >/dev/null
  echo "no open task matches" > "$NOTES_FIXTURE/ptask.done.fail"   # the move's own close is lost
  agent-queue move gm-7 done --status ok >/dev/null 2>&1
  rm "$NOTES_FIXTURE/ptask.done.fail"
  grep -qF -- '- [/] fix y' "$NOTES_FIXTURE/rows.game.agent" || fail "fixture: the move closed the row"
  # first sighting: a row a session started a moment ago keeps it while its item is filed
  run cmd_reap
  assert_success
  refute_output --partial 'settled game: gm-7'
  : > "$FLEET_DISPATCH_DIR/orphans.tsv"; orphan_seen game gm-7 1
  # the row's marker carries the reopened: stamp notes ptask reopen writes in the shared store (ar-13032)
  sed -i "s/<!-- id:gm-7 -->/<!-- id:gm-7 reopened:$(date -u -d '+1 min' +%Y-%m-%dT%H:%M:%SZ) -->/" "$NOTES_FIXTURE/rows.game.agent"
  run cmd_reap
  assert_success
  refute_output --partial 'settled game: gm-7'
  echo 'notes: the record is locked' > "$NOTES_FIXTURE/board.id.fail"
  run cmd_reap
  assert_success
  refute_output --partial 'settled game: gm-7'
  grep -qF -- '- [/] fix y' "$NOTES_FIXTURE/rows.game.agent" || fail "a reopened or unread row was closed"
  # a reopen before the item finished is that item's own work: the close it lost is made now
  rm "$NOTES_FIXTURE/board.id.fail"
  sed -i -E "s/reopened:[^ ]+/reopened:$(date -u -d '-1 day' +%Y-%m-%dT%H:%M:%SZ)/" "$NOTES_FIXTURE/rows.game.agent"
  run cmd_reap
  assert_success
  assert_output --partial 'settled game: gm-7 (closed)'
  grep -qF -- '- [x] fix y' "$NOTES_FIXTURE/rows.game.agent" || fail "row not closed"
  grep -qF -- '--owner agent done gm-7 --proof item:gm-7' "$NOTES_FIXTURE/calls.log" || fail "not closed on the item"
  ! grep -q gm-7 "$FLEET_DISPATCH_DIR/verdicts.jsonl" 2>/dev/null || fail "a lost close was judged failed"
}

@test "reap: an orphan parent whose item closed ok over open children is un-started past the reap grace, with no failed verdict (ar-6517)" {
  project game beta "$SANDBOX/repos/game"
  row game agent gm-5 '- [/] fix parent <!-- id:gm-5 run:1130 -->'
  agent-queue add --project game --from board:game:gm-5 --slug gm-5 "fix parent" >/dev/null
  echo 'error: gm-5 has 1 open child row(s) (gm-6); pass --children drop to close them with it, or --children <id> to move them under another row' > "$NOTES_FIXTURE/ptask.done.fail"
  agent-queue move gm-5 done --status ok >/dev/null 2>&1
  # as a move before this fix left it, or one on a worker whose notes did not sync
  printf 'gm-5\t- [/] fix parent <!-- id:gm-5 run:1130 -->\n' > "$NOTES_FIXTURE/rows.game.agent"
  : > "$FLEET_DISPATCH_DIR/orphans.tsv"; orphan_seen game gm-5 1
  run cmd_reap
  assert_success
  assert_output --partial 'settled game: gm-5 (un-started, it closes with its open children (gm-6))'
  grep -qF -- '- [ ] fix parent' "$NOTES_FIXTURE/rows.game.agent" || fail "parent still started"
  ! grep -q gm-5 "$FLEET_DISPATCH_DIR/verdicts.jsonl" 2>/dev/null || fail "a waiting parent was judged failed"
}

@test "reap: an orphan whose newest item ended failed long ago is handed back past the reap grace, not at the 24h timer (ar-8775)" {
  # 2026-12-10: ar-8601 and ucp-4561 sat started with no live item; reap_done_rows reads only today's and yesterday's
  # finished items, so an item that ended earlier never settled its row.
  project game beta "$SANDBOX/repos/game"
  row game agent gm-9 '- [/] fix w <!-- id:gm-9 -->'
  local d; d=$(date -d '-3 days' +%F)
  started_item fix-w lab:game-agent-1 run '' 'board:game:gm-9' "done/$d"
  sed -i "s/^owner: human/owner: agent/; /^---$/i status: failed\nfinished: ${d}T10:00:00Z" "$AGENT_QUEUE_DIR/done/$d/20261103-100000-fix-w.md"
  agent-queue set fix-w row=game:gm-9 >/dev/null
  mkdir -p "$FLEET_DISPATCH_DIR"
  # first sight and inside the grace: the row keeps its start
  run orphan_sweep
  assert_success
  grep -qF -- '- [/] fix w' "$NOTES_FIXTURE/rows.game.agent" || fail "un-started on first sight"
  # past the grace, well short of 24h
  : > "$FLEET_DISPATCH_DIR/orphans.tsv"; orphan_seen game gm-9 1
  run orphan_sweep
  assert_success
  assert_output --partial 'un-started game: gm-9 (queue item fix-w ended failed)'
  grep -qF -- '- [ ] fix w' "$NOTES_FIXTURE/rows.game.agent" || fail "row still started"
  assert_equal "$(jq -r 'select(.key == "gm-9") | .verdict' "$FLEET_DISPATCH_DIR/verdicts.jsonl")" failed
  [ ! -s "$FLEET_DISPATCH_DIR/orphans.tsv" ] || fail "settled orphan still tracked"
  # NEGATIVE CONTROL: started again with no item, the same old failure is not charged a second time
  sed -i 's/- \[ \] fix w/- [\/] fix w/' "$NOTES_FIXTURE/rows.game.agent"
  orphan_seen game gm-9 1
  run orphan_sweep
  assert_success
  grep -qF -- '- [/] fix w' "$NOTES_FIXTURE/rows.game.agent" || fail "un-started again on an old failure"
  assert_equal "$(jq -r 'select(.key == "gm-9") | .verdict' "$FLEET_DISPATCH_DIR/verdicts.jsonl" | wc -l)" 1
}

@test "reap: orphan sweep reads every board profile and routes unstart to the row's profile" {
  project game beta "$SANDBOX/repos/game"
  row game agent gm-4 '- [/] outside dispatch <!-- id:gm-4 -->'
  jq -cn '{profile: "extra", project: "game", owner: "agent", id: "gm-4", state: "doing"}' > "$NOTES_FIXTURE/board.rows"
  run orphan_sweep
  assert_success
  grep -qP '^extra\tgame\tgm-4\t[0-9]+$' "$FLEET_DISPATCH_DIR/orphans.tsv" || fail "profile outside dispatch unseen"
  printf 'extra\tgame\tgm-4\t%s\n' "$(( $(date +%s) - 73 * 3600 ))" > "$FLEET_DISPATCH_DIR/orphans.tsv"
  run orphan_sweep
  assert_success
  assert_output --partial 'un-started game: gm-4'
  grep -qxF 'notes --profile extra ptask game --owner agent unstart gm-4' "$NOTES_FIXTURE/calls.log"
  [ ! -s "$FLEET_DISPATCH_DIR/orphans.tsv" ] || fail "settled orphan still tracked"
}

@test "reap: a started legacy row without an id keeps its text key" {
  row game agent 'legacy fix' '- [/] Legacy fix'
  orphan_seen game 'legacy fix' 73
  echo '{"profile":"bnb","project":"game","owner":"agent","id":null,"text":"Legacy fix","state":"doing"}' > "$NOTES_FIXTURE/board.rows"
  run orphan_sweep
  assert_success
  assert_output --partial 'un-started game: legacy fix'
  grep -qxF 'notes --profile bnb ptask game --owner agent unstart legacy fix' "$NOTES_FIXTURE/calls.log"
}

@test "reap: unreadable or malformed board preserves orphan sightings and changes no rows" {
  orphan_seen game gm-5 96
  cp "$FLEET_DISPATCH_DIR/orphans.tsv" "$SANDBOX/seen"
  stub notes 'exit 1'
  run orphan_sweep
  assert_success
  cmp "$SANDBOX/seen" "$FLEET_DISPATCH_DIR/orphans.tsv"
  stub notes 'echo "{\"rows\": []}"; exit 1'
  run orphan_sweep
  assert_success
  cmp "$SANDBOX/seen" "$FLEET_DISPATCH_DIR/orphans.tsv"
  stub notes 'printf "notes %s\n" "$*" >> "$NOTES_FIXTURE/calls.log"; echo "{\"rows\": null}"'
  run orphan_sweep
  assert_success
  cmp "$SANDBOX/seen" "$FLEET_DISPATCH_DIR/orphans.tsv"
  ! grep -q ' unstart ' "$NOTES_FIXTURE/calls.log"
}

@test "reap: a done item's PR merged after its session closed it records merged: and closes the row on merge proof" {
  landed_item MERGED
  run cmd_reap
  assert_success
  assert_output --partial 'closed game: fix crash (queue item fix-crash, PR o/game#12 merged)'
  assert_equal "$(agent-queue show fix-crash --json | jq -r .merged)" "$OID"
  run grep -F 'ptask game --owner agent done fix crash' "$NOTES_FIXTURE/calls.log"
  assert_output "notes --profile bnb ptask game --owner agent done fix crash --proof pr:o/game#12 commit:${OID:0:12}"
  # ar-13397: so does a row no session started, past the grace; but not one that reads as other work, as
  # pmp-639 did once a renumber moved the item's own row off that id (2027-01-01)
  f=$(grep -rl '^slug: fix-crash' "$AGENT_QUEUE_DIR/done")
  sed -i "s/^finished: .*/finished: $(date -u -d '-1 hour' +%FT%TZ)/" "$f"
  printf 'fix crash\t- [ ] fix(payments): charge a care request only once\n' > "$NOTES_FIXTURE/rows.game.agent"
  run cmd_reap
  assert_success
  refute_output --partial 'closed game'
  printf 'fix crash\t- [ ] fix crash\n' > "$NOTES_FIXTURE/rows.game.agent"
  run cmd_reap
  assert_success
  assert_output --partial 'closed game: fix crash (queue item fix-crash, PR o/game#12 merged)'
}

@test "reap: a done item with merged: recorded closes its row with no gh call" {
  landed_item MERGED
  agent-queue set fix-crash "merged=$OID" >/dev/null
  : > "$NOTES_FIXTURE/calls.log"
  run cmd_reap
  assert_output --partial 'closed game: fix crash'
  ! grep -q '^gh ' "$NOTES_FIXTURE/calls.log" || fail "read gh for a recorded merge"
}

@test "reap: a done item whose pr: gh says does not exist is said and left to the orphan timer; a repo with a checkout here, or any other failure, is the forge not answering (ar-4702)" {
  landed_item MERGED
  gh_script 'echo "GraphQL: Could not resolve to a PullRequest with the number of 12. (repository.pullRequest)" >&2; exit 1'
  run cmd_reap
  assert_success
  assert_output --partial 'land_orphan: fix-crash: the forge has no PR o/game#12, so no PR holds its row'
  refute_output --partial 'closed game: fix crash'
  # a repo no checkout here holds is missing too
  AQ_PR_PROVEN=1 agent-queue set fix-crash pr=o/gone#12 >/dev/null
  gh_script 'echo "GraphQL: Could not resolve to a Repository with the name o/gone. (repository)" >&2; exit 1'
  run cmd_reap
  assert_output --partial 'land_orphan: fix-crash: the forge has no PR o/gone#12'
  # NEGATIVE CONTROLS: GitHub says the same of a repo the token cannot see, so one a checkout here has as
  # a remote is not missing; nor is a forge that did not answer.
  git -C "$SANDBOX/repos/game" remote add mirror https://github.com/O/Game.git
  AQ_PR_PROVEN=1 agent-queue set fix-crash pr=o/game#12 >/dev/null
  gh_script 'echo "GraphQL: Could not resolve to a Repository with the name o/game. (repository)" >&2; exit 1'
  run cmd_reap
  assert_success
  refute_output --partial 'land_orphan:'
  gh_script 'echo "HTTP 502: Bad Gateway" >&2; exit 1'
  run cmd_reap
  assert_success
  refute_output --partial 'land_orphan:'
}

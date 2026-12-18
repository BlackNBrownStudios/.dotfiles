#!/usr/bin/env bats
# agent-queue `takes:` (ar-6921): an item names every board row it works, on either lane, so the row starts,
# a second item cannot claim it, return un-starts it, and the landing closes it. The notes stub is the
# repo's own (board.json is the board; ptask calls land in calls.log).

load 'common'

# The board: a human-lane row on the arena sheet, an agent-lane one, and a closed one.
taken_board() {
  jq -n '{rows: [{project: "arena", id: "ar-5324", state: "open", owner: "human", profile: "bnb", priority: "high"},
                 {project: "arena", id: "ar-5325", state: "open", owner: "agent", profile: "bnb", priority: "low"},
                 {project: "arena", id: "ar-5326", state: "done", owner: "agent", profile: "bnb"}]}' > "$NOTES_FIXTURE/board.json"
  jq '.trackers.arena.lab = "bnb"' "$AGENT_QUEUE_PROJECT_MAP" > "$SANDBOX/m.json" && mv "$SANDBOX/m.json" "$AGENT_QUEUE_PROJECT_MAP"
  : > "$NOTES_FIXTURE/calls.log"
}

@test "add --takes records the rows as <board>:<id> and starts each on its own lane: the human sheet takes no --owner agent" {
  taken_board
  run "$AQ" add --running --project arena --session hub:arena-agent-1 --slug works-two --takes ar-5324,ar-5325 "Work two rows"
  assert_success
  [ "$(field "$(item running works-two)" takes)" = "arena:ar-5324 arena:ar-5325" ]
  grep -qxF 'notes --profile bnb ptask arena run ar-5324' "$NOTES_FIXTURE/calls.log" || fail "human row not marked on its sheet: $(cat "$NOTES_FIXTURE/calls.log")"
  grep -qxF 'notes --profile bnb ptask arena --owner agent run ar-5325' "$NOTES_FIXTURE/calls.log" || fail "agent row not marked on the agent lane"
}

@test "add --takes refuses a row no board holds open, and writes nothing" {
  taken_board
  run "$AQ" add --running --project arena --session hub:arena-agent-1 --slug bad-take --takes ar-5326 "Work a closed row"
  assert_failure
  assert_output --partial "ar-5326: not one open row on any board"
  [ -z "$(ls "$AGENT_QUEUE_DIR"/running 2>/dev/null)" ]
}

@test "a taken row has one owner: --row, another --takes and set takes= are all refused, naming the item" {
  taken_board
  "$AQ" add --running --project arena --session hub:arena-agent-1 --slug first --takes ar-5324 "First"
  run "$AQ" add --running --project arena --session hub:arena-agent-2 --slug second --takes ar-5324 "Second"
  assert_failure
  assert_output --partial "first already works that row"
  jq '.trackers.arena.code = "ar"' "$AGENT_QUEUE_PROJECT_MAP" > "$SANDBOX/m.json" && mv "$SANDBOX/m.json" "$AGENT_QUEUE_PROJECT_MAP"
  run "$AQ" add --running --project arena --session hub:arena-agent-2 --slug third --row ar-5324 "Third"
  assert_failure
  assert_output --partial "first already works that row"
  "$AQ" add --running --project arena --session hub:arena-agent-2 --slug fourth "Fourth"
  run "$AQ" set fourth takes=ar-5324
  assert_failure
  assert_output --partial "first already works that row"
  # NEGATIVE CONTROL: a row nobody takes is set without complaint.
  run "$AQ" set fourth takes=ar-5325
  assert_success
  [ "$(field "$(item running fourth)" takes)" = "arena:ar-5325" ]
}

@test "an owner check that cannot run refuses the add, never reads as a free row (a build older than the add-run op)" {
  taken_board
  "$AQ" add --running --project arena --session hub:arena-agent-1 --slug first --takes ar-5324 "First"
  sandbox_split_tool agent-queue
  # The entry calls "$SANDBOX/bin/agent-queue store <op>": a front whose add-run op (its takes step runs the owner
  # check) exits 78, as one built before it does.
  rm "$SANDBOX/bin/agent-queue"
  printf '#!/usr/bin/env bash\n[ "$1 $2" != "store add-run" ] || { echo "store: the fleet build is older than this bash" >&2; exit 78; }\nexec "%s/src/fleet/target/release/agent-queue" "$@"\n' "$SANDBOX" > "$SANDBOX/bin/agent-queue"
  chmod +x "$SANDBOX/bin/agent-queue"
  run "$SANDBOX/bin/agent-queue" add --running --project arena --session hub:arena-agent-2 --slug second --takes ar-5324 "Second"
  assert_failure
  assert_output --partial "older than this bash"
  ! compgen -G "$AGENT_QUEUE_DIR/*/*-second.md"
  # NEGATIVE CONTROL: the same copied front with a working add-run op refuses on the owner, so the check above is the failed read.
  ln -sfn ../src/fleet/target/release/agent-queue "$SANDBOX/bin/agent-queue"
  run "$SANDBOX/bin/agent-queue" add --running --project arena --session hub:arena-agent-2 --slug second --takes ar-5324 "Second"
  assert_failure
  assert_output --partial "first already works that row"
}

@test "set takes= starts the rows it adds and un-starts the ones it drops; an empty value clears" {
  taken_board
  "$AQ" add --running --project arena --session hub:arena-agent-1 --slug mover "Mover"
  : > "$NOTES_FIXTURE/calls.log"
  run "$AQ" set mover takes=ar-5324
  assert_success
  grep -qxF 'notes --profile bnb ptask arena run ar-5324' "$NOTES_FIXTURE/calls.log"
  : > "$NOTES_FIXTURE/calls.log"
  run "$AQ" set mover takes=
  assert_success
  grep -qxF 'notes --profile bnb ptask arena unstart ar-5324' "$NOTES_FIXTURE/calls.log" || fail "dropped row stayed started: $(cat "$NOTES_FIXTURE/calls.log")"
  [ -z "$(field "$(item running mover)" takes)" ]
}

@test "return un-starts every taken row, never drops one" {
  taken_board
  "$AQ" add --project arena --slug queued-two --takes ar-5324,ar-5325 "Queued two"
  : > "$NOTES_FIXTURE/calls.log"
  run "$AQ" return queued-two --why "test" --drop
  grep -qxF 'notes --profile bnb ptask arena unstart ar-5324' "$NOTES_FIXTURE/calls.log" || fail "human row not un-started: $output $(cat "$NOTES_FIXTURE/calls.log")"
  grep -qxF 'notes --profile bnb ptask arena --owner agent unstart ar-5325' "$NOTES_FIXTURE/calls.log" || fail "agent row not un-started"
  ! grep -q ' drop ' "$NOTES_FIXTURE/calls.log" || fail "a taken row was dropped"
}

@test "an add naming an open row it does not link warns; --takes silences it; with no --takes the row stays open" {
  taken_board
  run "$AQ" add --running --project arena --session hub:arena-agent-1 --slug mentions "Fix the thing ar-5324 asked about"
  assert_success
  assert_output --partial "task names open row ar-5324; pass --takes ar-5324 if this work closes it"
  # NEGATIVE CONTROL: no --takes, so the row was never marked, and a linked row or a closed one draws no warning.
  ! grep -qE 'ptask arena( --owner agent)? (run|start|unstart) ar-5324' "$NOTES_FIXTURE/calls.log" || fail "an unlinked row was marked: $(cat "$NOTES_FIXTURE/calls.log")"
  run "$AQ" add --running --project arena --session hub:arena-agent-2 --slug linked --takes ar-5324 "Fix the thing ar-5324 asked about, not ar-5326"
  assert_success
  refute_output --partial "task names open row"
}

@test "add --plan writes a phase's taken rows into its item's takes:, and a closed or started row is left out" {
  story_notes; echo 7 > "$NOTES_FIXTURE/story.seq"
  jq -n '{rows: [{project: "level", id: "lv-1", state: "open", priority: "low"},
                 {project: "level", id: "lv-2", state: "open", priority: "low"},
                 {project: "level", id: "lv-3", state: "done", priority: "low"},
                 {project: "level", id: "lv-4", state: "open", priority: "low"},
                 {project: "level", id: "lv-5", state: "doing", priority: "low"}]}' > "$NOTES_FIXTURE/board.json"
  printf '## Phases\n\n- [ ] P1 First (independent): takes lv-1\n- [ ] P2 Second (independent), takes lv-2 and takes lv-4\n- [ ] P3 Third (independent), takes lv-3 and takes lv-5\n' > "$SANDBOX/tk.md"
  AGENT_QUEUE_START=0 run "$AQ" add --plan "$SANDBOX/tk.md" --project level --priority high
  assert_success
  [ "$(field "$(item queued tk-p2)" row)" = level:lv-2 ]
  [ "$(field "$(item queued tk-p2)" takes)" = "level:lv-2 level:lv-4" ]
  [ "$(field "$(item queued tk-p1)" takes)" = "level:lv-1" ]
  # NEGATIVE CONTROL: a closed row and one already started take nothing.
  [ -z "$(field "$(item queued tk-p3)" takes)" ]
  # A queued phase starts nothing: its extra rows stay open and gated until the phase runs.
  ! grep -qE 'ptask level( --owner agent)? (run|start) lv-4' "$NOTES_FIXTURE/calls.log" || fail "a queued phase started its taken row: $(cat "$NOTES_FIXTURE/calls.log")"
}

@test "add --plan tags a phase needs:<x> for each #needs/<x> on an open row it takes, once, beside the plan's own tags (ar-10314)" {
  story_notes; echo 7 > "$NOTES_FIXTURE/story.seq"
  jq -n '{rows: [{project: "level", id: "lv-1", state: "open", priority: "low", tags: ["of/lv-0", "needs/cluster"], tags_cased: ["of/lv-0", "needs/cluster"]},
                 {project: "level", id: "lv-2", state: "open", priority: "low", tags: ["needs/cluster", "needs/lease"]},
                 {project: "level", id: "lv-3", state: "open", priority: "low", tags: ["of/lv-0"]},
                 {project: "level", id: "lv-4", state: "done", priority: "low", tags: ["needs/workflow-scope"]},
                 {project: "level", id: "lv-5", state: "open", priority: "low", tags: ["needs/cluster"]}]}' > "$NOTES_FIXTURE/board.json"
  printf '## Phases\n\n- [ ] P1 First (independent): takes lv-1\n- [ ] P2 Second (independent), takes lv-5 and takes lv-2\n- [ ] P3 Third (independent), takes lv-3 and takes lv-4\n' > "$SANDBOX/nd.md"
  AGENT_QUEUE_START=0 run "$AQ" add --plan "$SANDBOX/nd.md" --project level --priority high --tags extra
  assert_success
  [ "$(field "$(item queued nd-p1)" tags)" = "extra needs:cluster" ]
  [ "$(field "$(item queued nd-p2)" tags)" = "extra needs:cluster needs:lease" ]
  # NEGATIVE CONTROL: a taken row with no needs/ tag, and a closed one with one, add nothing to the plan's tags.
  [ "$(field "$(item queued nd-p3)" tags)" = "extra" ]
}

@test "agent-land closes an item's takes: from the item, never from the plan line (item_taken_rows)" {
  it='{"slug":"x","row":"arena:ar-1","takes":"arena:ar-1 arena:ar-5324 level:lv-9"}'
  run bash -c 'it=$1; . "$2/.local/src/agent-land/lib/item.sh" 2>/dev/null; item_taken_rows' _ "$it" "$REPO_ROOT"
  assert_success
  assert_output $'ar-5324\nlv-9'
  # NEGATIVE CONTROL: an item with no takes: closes nothing beside its own row.
  run bash -c 'it=$1; . "$2/.local/src/agent-land/lib/item.sh" 2>/dev/null; item_taken_rows' _ '{"slug":"x","row":"arena:ar-1"}' "$REPO_ROOT"
  assert_success
  assert_output ''
}

@test "a promote's add (--from board:) of a row another live item works or takes is refused, exit 8, writing nothing (ar-6521)" {
  # 2026-12-01: an adopt landing linked ucp-3386 from its PR's Task: line, a promote queued a second item on the row,
  # agent-land left the row to that item, and its return un-started the row with the work merged.
  taken_board
  "$AQ" add --running --project arena --session hub:arena-agent-1 --slug lander "Land the stranded PR"
  : > "$NOTES_FIXTURE/calls.log"
  "$AQ" link lander arena:ar-5325 profile=bnb >/dev/null
  # link marks the row taken by the item's state, so the board no longer reads it free.
  grep -qxF 'notes --profile bnb ptask arena --owner agent run ar-5325' "$NOTES_FIXTURE/calls.log" || fail "linked row not marked: $(cat "$NOTES_FIXTURE/calls.log")"
  run "$AQ" add --project arena --from board:arena:ar-5325 --slug ar-5325 "fix(x): the row's own work"
  assert_failure 8
  assert_output --partial "row ar-5325: lander already works that row; its landing closes it"
  [ -z "$(item queued ar-5325)" ]
  "$AQ" add --running --project arena --session hub:arena-agent-2 --slug taker --takes ar-5324 "Take the human row"
  run "$AQ" add --project arena --from board:arena:ar-5324 --slug ar-5324 "fix(x): the taken row"
  assert_failure 8
  assert_output --partial "taker already works that row"
  # NEGATIVE CONTROL: once the lander is done, its row is no live item's, and the promote goes in.
  "$AQ" move lander done --status failed >/dev/null
  run "$AQ" add --project arena --from board:arena:ar-5325 --slug ar-5325 "fix(x): the row's own work"
  assert_success
  [ -n "$(item queued ar-5325)" ]
}

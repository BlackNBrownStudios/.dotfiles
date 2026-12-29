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

@test "add --plan files no item for a phase whose taken row a live item works, and one some of whose rows are worked waits after it (ar-11954)" {
  story_notes; echo 7 > "$NOTES_FIXTURE/story.seq"
  jq -n '{rows: [{project: "level", id: "lv-1", state: "open", priority: "low"},
                 {project: "level", id: "lv-2", state: "open", priority: "low"},
                 {project: "level", id: "lv-4", state: "open", priority: "low"}]}' > "$NOTES_FIXTURE/board.json"
  "$AQ" add --running --project level --session hub:level-agent-1 --slug works-lv1 --takes lv-1 "Work lv-1"
  printf '## Phases\n\n- [ ] P1 close out lv-1 (takes lv-1) (independent)\n- [ ] P2 Both (independent), takes lv-1 and takes lv-2\n- [ ] P3 Other (independent), takes lv-4\n' > "$SANDBOX/tw.md"
  AGENT_QUEUE_START=0 run "$AQ" add --plan "$SANDBOX/tw.md" --project level --priority high
  assert_success
  assert_output --partial "works-lv1 (a live item) already works: no second item"
  # The phase whose one row works-lv1 works is that item's: no second session starts for it.
  [ -z "$(item queued tw-p1)" ] || fail "a phase was queued beside the item that works its row: $(item queued tw-p1)"
  # A phase with a row nobody works is filed, and waits after the item that works its other row.
  [ "$(field "$(item queued tw-p2)" after)" = works-lv1 ]
  [ "$(field "$(item queued tw-p2)" takes)" = "level:lv-2" ]
  # NEGATIVE CONTROL: a phase whose rows nobody works is queued as before, waiting on nothing.
  [ "$(field "$(item queued tw-p3)" takes)" = "level:lv-4" ]
  [ -z "$(field "$(item queued tw-p3)" after)" ]
}

@test "add --plan holds a phase on the gates of a row it takes in Waiting: filed as that row with its brief, never queued beside it (ar-11151)" {
  story_notes; echo 7 > "$NOTES_FIXTURE/story.seq"
  jq -n '{rows: [{project: "level", id: "lv-1", state: "open", owner: "agent", section: "tasks", priority: "low"},
                 {project: "level", id: "lv-9", state: "open", owner: "agent", section: "tasks", priority: "low"}],
          waiting: [{project: "level", id: "lv-2", state: "open", owner: "agent", section: "waiting", priority: "low", text: "the held work", details: ["its own words"], tags: ["after/lv-9"]}]}' > "$NOTES_FIXTURE/board.json"
  printf '## Phases\n\n- [ ] P1 First (independent): takes lv-1\n- [ ] P2 Second (independent): takes lv-2\n- [ ] P3 Third (independent): takes lv-2\n' > "$SANDBOX/wt.md"
  run "$AQ" add --plan "$SANDBOX/wt.md" --project level --priority high --dry-run
  assert_success
  assert_line --regexp '^would queue wt-p2	phases 2	after -	takes lv-2	priority high	held after/lv-9$'
  assert_line --regexp '^would queue wt-p1	phases 1	after -	takes lv-1	priority high$'
  : > "$NOTES_FIXTURE/calls.log"
  AGENT_QUEUE_START=0 run "$AQ" add --plan "$SANDBOX/wt.md" --project level --priority high
  assert_success
  assert_output --partial "held wt-p2 -> level:lv-2"
  refute_output --partial "lv-2, which is not an open row"
  run "$AQ" show wt-p2 --json
  assert_failure
  assert_called "ptask level --owner agent edit lv-2 --detail=taken by a plan phase, which runs on this row: --detail=Phase 2 of the plan $SANDBOX/wt.md"
  # Promote reads the priority off the row, so the row takes the phase's.
  assert_called 'tag --add after/lv-9 lv-2'
  assert_called 'tag --add high lv-2'
  ! grep -q 'start lv-2' "$NOTES_FIXTURE/calls.log" || fail "the held row was started: $(cat "$NOTES_FIXTURE/calls.log")"
  # A second phase that takes the held row waits on the same gate, on the one row filed here.
  run "$AQ" show wt-p3 --json
  assert_failure
  run grep -c 'ptask level --owner agent add ' "$NOTES_FIXTURE/calls.log"
  assert_output 1
  assert_called '-- Third: takes lv-2 (P3) #high #after/lv-9'
  # NEGATIVE CONTROL: the phase whose row is on Tasks is queued on it.
  [ "$(field "$(item queued wt-p1)" row)" = level:lv-1 ]
}

@test "add --plan raises the row in Waiting an (urgent) phase is held on to #urgent #interrupt, and no other (ar-11151)" {
  story_notes; echo 7 > "$NOTES_FIXTURE/story.seq"
  jq -n '{rows: [{project: "level", id: "lv-9", state: "open", owner: "agent", section: "tasks"}],
          waiting: [{project: "level", id: "lv-2", state: "open", owner: "agent", section: "waiting", text: "the held work", tags: ["after/lv-9"]},
                    {project: "level", id: "lv-3", state: "open", owner: "agent", section: "waiting", text: "more held work", tags: ["after/lv-9"]}]}' > "$NOTES_FIXTURE/board.json"
  printf '## Phases\n\n- [ ] P1 First (urgent) (independent): takes lv-2\n- [ ] P2 Second (independent): takes lv-3\n' > "$SANDBOX/ur.md"
  run "$AQ" add --plan "$SANDBOX/ur.md" --project level --priority high --from auto:plans
  assert_success
  assert_output --partial "held ur-p1 -> level:lv-2"
  assert_output --partial "raised row level:lv-2 (ur-p1) to #urgent #interrupt"
  # NEGATIVE CONTROL: the unmarked phase's held row takes the plan's priority alone.
  assert_output --partial "held ur-p2 -> level:lv-3"
  refute_output --partial "raised row level:lv-3"
}

@test "add --plan: a plan whose one phase takes a row in Waiting is held on it, exit 0, and --keep on that phase is refused (ar-11151)" {
  story_notes; echo 7 > "$NOTES_FIXTURE/story.seq"
  jq -n '{rows: [{project: "level", id: "lv-9", state: "open", owner: "agent", section: "tasks"}, {project: "level", id: "lv-4", state: "open", owner: "agent", section: "tasks"}],
          waiting: [{project: "level", id: "lv-2", state: "open", owner: "agent", section: "waiting", text: "the held work", tags: ["after/lv-9"]}]}' > "$NOTES_FIXTURE/board.json"
  printf '## Phases\n\n- [ ] P1 Only: takes lv-2 and takes lv-4\n' > "$SANDBOX/on.md"
  run "$AQ" add --plan "$SANDBOX/on.md" --project level --priority high --keep 1
  assert_failure
  assert_output --partial "--keep 1: that phase takes a row held in Waiting on after/lv-9 (nothing was added)"
  assert_not_called ' tag --add '
  run "$AQ" add --plan "$SANDBOX/on.md" --project level --priority high
  assert_success
  # The phase goes on the taken row that waits on nothing, held as the other is, and the other waits on it.
  assert_output --partial "held on-p1 -> level:lv-4"
  assert_called 'tag --add after/lv-9 lv-4'
  assert_called 'tag --add high lv-4'
  assert_called 'edit lv-4 --detail=taken by a plan phase, which runs on this row and closes lv-2: '
  assert_called 'tag --add after/lv-4 lv-2'
  assert_not_called ' add --'
  # Promoted once the gate clears, the phase's item records the other row it takes, as one add --plan queues does,
  # and starts though that row waits on its own, which promote has started by then.
  jq -n '{rows: [{project: "level", id: "lv-4", state: "doing", owner: "agent", section: "tasks"}],
          waiting: [{project: "level", id: "lv-2", state: "open", owner: "agent", section: "waiting", text: "the held work", tags: ["after/lv-4"]}]}' > "$NOTES_FIXTURE/board.json"
  AGENT_QUEUE_START=0 run "$AQ" add --project level --from board:level:lv-4 --slug lv-4 -- "the free work
taken by a plan phase, which runs on this row and closes lv-2:
Phase 1 of the plan $SANDBOX/on.md: Only. Read the plan whole, then do ONLY this phase, to merged."
  assert_success
  local f; f=$(item queued lv-4)
  [[ " $(field "$f" takes) " == *" level:lv-2 "* ]] || fail "lv-2 is not on takes: $(field "$f" takes)"
  [ "$("$AQ" next --json | jq -r .slug)" = lv-4 ]
}

@test "add --plan: a taken row in Waiting that waits only on the phase's other row is on the queued item's takes: (ar-11151)" {
  story_notes
  jq -n '{rows: [{project: "level", id: "lv-4", state: "open", owner: "agent", section: "tasks"}],
          waiting: [{project: "level", id: "lv-2", state: "open", owner: "agent", section: "waiting", tags: ["after/lv-4"]}]}' > "$NOTES_FIXTURE/board.json"
  printf '## Phases\n\n- [ ] P1 First (independent): takes lv-2 and takes lv-4\n- [ ] P2 Second (independent)\n' > "$SANDBOX/ow.md"
  AGENT_QUEUE_START=0 run "$AQ" add --plan "$SANDBOX/ow.md" --project level --priority high
  assert_success
  local f; f=$(item queued ow-p1)
  [ "$(field "$f" row)" = level:lv-4 ]
  [[ " $(field "$f" takes) " == *" level:lv-2 "* ]] || fail "lv-2 is not on takes: $(field "$f" takes)"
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

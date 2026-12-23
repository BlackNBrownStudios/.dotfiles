#!/usr/bin/env bats
# landed_phases and tick_landed_phases (ar-10389): a landing ticks every plan phase its item ran with no --plan, from
# the item's plan: and phases:, its task's "Phase N of the plan <file>" brief, or that brief on a row it takes.

load 'common'

# tick_fixture: a plan with three open phases and one ticked, at $TP.
tick_fixture() {
  TP="$HOME/.agent/plans/_live/port.md"
  mkdir -p "${TP%/*}"
  printf '%s\n' '# port' '' '## Phases' '' '- [x] P1 first (#7)' '- [ ] P2 second' '- [ ] P3 third' '- [ ] P5 fifth' >"$TP"
}

# phase_item <slug> <body> [<frontmatter line>...]: a running item with that task body.
phase_item() {
  local slug=$1 body=$2
  shift 2
  mkdir -p "$AGENT_QUEUE_DIR/running"
  {
    printf 'slug: %s\nproject: dotfiles\nmode: oneshot\npriority: high\nfrom: human\nagent: claude\n' "$slug"
    printf 'queued: 2026-11-03T10:00:00Z\nstarted: 2026-11-03T10:00:00Z\n'
    [ $# -eq 0 ] || printf '%s\n' "$@"
    printf -- '---\n%s\n' "$body"
  } >"$AGENT_QUEUE_DIR/running/20261103-100000-$slug.md"
}

@test "landed_phases: an item's plan: and phases: tick its phase with no --plan (ar-10389)" {
  tick_fixture
  phase_item p2 'do the second' "plan: $TP" 'phases: 2'
  run "$LAND" 42 --item p2
  assert_success
  assert_line "plan: ticked phase 2 of $TP"
  run grep -cF -- '- [x] P2 second (o/r#42)' "$TP"
  assert_output 1
  run grep -cF -- '- [ ] P3 third' "$TP"
  assert_output 1
}

# ar-11367: the item's close ticks the line first, with the PR after the row mark, so the phase's own words are not a prefix of it.
@test "landed_phases: a phase with no P<n> that carries a row mark reads ticked, before and after its PR is on it (ar-11367)" {
  tick_fixture
  printf '%s\n' '# port' '' 'rows: ab-9' '' '## Phases' '' '- [ ] port the reader <!-- row:ab-1 -->' >"$TP"
  . "$REPO_ROOT/.local/lib/scratch.sh"   # scratch_mktemp, which the entry sources
  source_untraced "$REPO_ROOT/.local/src/agent-land/agent-land"
  pr=42
  run plan_ticked "$TP" 'port the reader'
  assert_failure
  run plan_tick "$TP" 'port the reader'
  assert_success
  run cat "$TP"
  assert_line -- '- [x] port the reader <!-- row:ab-1 --> (#42)'
  printf '%s\n' '## Phases' '' '- [x] port the reader <!-- row:ab-1 --> (o/r#42)' >"$TP"
  run plan_tick "$TP" 'port the reader (o/r#42)'
  assert_success
  # NEGATIVE CONTROL: another PR's tick is not this one's
  pr=43
  run plan_ticked "$TP" 'port the reader (o/r#42)'
  assert_failure
}

# ar-11367: validate.rs passes the parsed name, which has no mark, so a mark before the line's last words is no mismatch.
@test "--phase finds its line past a row mark in the middle of it, and still wants exactly one (ar-11367)" {
  tick_fixture
  printf '%s\n' '# port' '' '## Phases' '' '- [ ] P1 port <!-- row:ab-1 --> (after 2)' '- [ ] P2 second <!-- row:ab-2 -->' >"$TP"
  phase_item p1 'do the first'
  run "$LAND" 42 --item p1 --plan "$TP" --phase 'P1 port (after 2)'
  assert_success
  run cat "$TP"
  assert_line -- '- [x] P1 port <!-- row:ab-1 --> (after 2) (#42)'
  assert_line -- '- [ ] P2 second <!-- row:ab-2 -->'
  # NEGATIVE CONTROL: words no open line has stop the landing before the merge
  printf 'OPEN\n' >"$NOTES_FIXTURE/state"
  phase_item p2 'do the second'
  run "$LAND" 42 --item p2 --plan "$TP" --phase 'P2 other words'
  assert_failure
  assert_output --partial 'plan: 0 unchecked lines start with'
}

@test "landed_phases: an item with no plan: ticks the phase its task brief names, and the dry run says so (ar-10389)" {
  tick_fixture
  phase_item p3 "Phase 3 of the plan $TP: the third one"
  run "$LAND" 42 --item p3 --dry-run
  assert_success
  assert_line "plan: tick phase 3 of $TP, the item's (landed_phases), when still open"
  run grep -cF -- '(#42)' "$TP"
  assert_output 0
  run "$LAND" 42 --item p3
  assert_success
  assert_line "plan: ticked phase 3 of $TP"
  run grep -cF -- '- [x] P3 third (o/r#42)' "$TP"
  assert_output 1
}

@test "landed_phases: a row the item takes ticks the phase its brief names, beside the item's own (ar-10389)" {
  tick_fixture
  jq -n --arg d "Phase 5 of the plan $TP" '{rows: [{profile: "personal", project: "agent-runtime", owner: "agent", id: "ar-88", state: "doing", details: ["close it out", $d]}]}' >"$NOTES_FIXTURE/board.json"
  phase_item closer "Phase 2 of the plan $TP" 'takes: agent-runtime:ar-88'
  run "$LAND" 42 --item closer
  assert_success
  assert_line "plan: ticked phase 2 of $TP"
  assert_line "plan: ticked phase 5 of $TP"
  run grep -cF -- '#42)' "$TP"
  assert_output 2
}

@test "landed_phases: no tick for a ticked phase, a brief cited mid-line, an unknown phase or a --partial landing (ar-10389)" {
  tick_fixture
  # ticked already: left with its own PR
  phase_item done1 "Phase 1 of the plan $TP"
  run "$LAND" 42 --item done1
  assert_success
  refute_output --partial 'ticked phase'
  run grep -cF -- '- [x] P1 first (#7)' "$TP"
  assert_output 1
  # a follow-up that only cites a phase is not that phase
  printf 'OPEN\n' >"$NOTES_FIXTURE/state"
  phase_item follow "A follow-up to Phase 3 of the plan $TP: a leftover"
  run "$LAND" 42 --item follow
  assert_success
  refute_output --partial 'ticked phase'
  # a phase the plan does not have is a line, not a failed landing
  printf 'OPEN\n' >"$NOTES_FIXTURE/state"
  phase_item ghost "Phase 9 of the plan $TP"
  run "$LAND" 42 --item ghost
  assert_success
  assert_line "plan: phase 9 of $TP is not one line there, or the plan is gone; left as is"
  # --partial: the phase is not finished
  printf 'OPEN\n' >"$NOTES_FIXTURE/state"
  phase_item part "Phase 3 of the plan $TP"
  run "$LAND" 42 --item part --partial
  assert_success
  refute_output --partial 'ticked phase'
  run grep -cF -- '(#42)' "$TP"
  assert_output 0
  # NEGATIVE CONTROL: the same brief, landed whole, ticks.
  printf 'OPEN\n' >"$NOTES_FIXTURE/state"
  phase_item whole "Phase 3 of the plan $TP"
  run "$LAND" 42 --item whole
  assert_success
  assert_line "plan: ticked phase 3 of $TP"
}

@test "landed_phases: a pointer stub ticks its canonical plan's phase, by the stub's own N (ar-10389)" {
  tick_fixture
  STUB="$HOME/.claude/plans/stub.md"
  mkdir -p "${STUB%/*}"
  printf '%s\n' '# stub' '' "Phase 5 of $TP: the fifth" >"$STUB"
  phase_item viastub "Phase 1 of the plan $STUB"
  run "$LAND" 42 --item viastub
  assert_success
  assert_line "plan: ticked phase 5 of $TP"
  run grep -cF -- '- [x] P5 fifth (#42)' "$TP"
  assert_output 1
  run grep -cF -- '- [x] P1 first (#7)' "$TP"
  assert_output 1
}

@test "landed_phases: a taken row whose last brief names no .md file still lands (ar-10389)" {
  tick_fixture
  jq -n --arg d "Phase 3 of the plan $TP" '{rows: [{profile: "personal", project: "agent-runtime", owner: "agent", id: "ar-89", state: "doing", details: ["close it out", $d, "Phase 4 of the plan ~/notes/plan-without-extension"]}]}' >"$NOTES_FIXTURE/board.json"
  phase_item taker 'close out ar-89' 'takes: agent-runtime:ar-89'
  run "$LAND" 42 --item taker
  assert_success
  assert_line "plan: ticked phase 3 of $TP"
  assert_line --index -1 'landed #42'
}

@test "plan tick: a line reworded while the PR waited is ticked by its phase number, never reported ticked over an open box (ar-10608)" {
  tick_fixture
  phase_item reworded 'do the second'
  printf 'sed -i "s/^- \\[ \\] P2 second/- [ ] P2 the second, reworded/" "%s"\n' "$TP" >"$NOTES_FIXTURE/merge.hook"
  run "$LAND" 42 --item reworded --plan "$TP" --phase 'P2 second'
  assert_success
  assert_line "plan: ticked \"P2 second\""
  run grep -cF -- '- [x] P2 the second, reworded (#42)' "$TP"
  assert_output 1
  run grep -cF -- '- [ ] P3 third' "$TP"
  assert_output 1
}

@test "plan tick: --plan on a phase the close itself ticked says ticked and adds no second proof (ar-10505)" {
  tick_fixture
  phase_item both 'do the second' "plan: $TP" 'phases: 2'
  run "$LAND" 42 --item both --plan "$TP" --phase 'P2 second'
  assert_success
  assert_line 'plan: ticked "P2 second"'
  refute_output --partial 'tick it by hand'
  run grep -cxF -- '- [x] P2 second (o/r#42)' "$TP"
  assert_output 1
}

@test "plan tick: the same command run again after the close ticked its line goes on, past no 'unchecked lines' refusal (ar-10505)" {
  tick_fixture
  phase_item again 'do the second' "plan: $TP" 'phases: 2'
  run "$LAND" 42 --item again --plan "$TP" --phase 'P2 second'
  assert_success
  run "$LAND" 42 --item again --plan "$TP" --phase 'P2 second'
  assert_success
  refute_output --partial 'unchecked lines'
  run grep -cxF -- '- [x] P2 second (o/r#42)' "$TP"
  assert_output 1
  # NEGATIVE CONTROL: a line only another PR ticked is still refused before the merge.
  printf 'OPEN\n' >"$NOTES_FIXTURE/state"
  phase_item stale 'do the first'
  run "$LAND" 42 --item stale --plan "$TP" --phase 'P1 first'
  assert_failure
  assert_output --partial '0 unchecked lines start with'
}

@test "landed_phases: a finished plan's row is answered for in the output, though the item's close ticked the phase (ar-10505)" {
  tick_fixture
  printf '%s\n' '# port' 'rows: ar-78' '' '## Phases' '' '- [x] P1 first (#7)' '- [ ] P2 second' >"$TP"
  phase_item last 'do the second' "plan: $TP" 'phases: 2'
  run "$LAND" 42 --item last
  assert_success
  assert_line "plan: ticked phase 2 of $TP"
  assert_output --partial 'ar-78'
}

@test "landed_phases: a plan gone by the merge is a line, not a failed landing (ar-10505)" {
  tick_fixture
  phase_item lost 'do the second' "plan: $TP" 'phases: 2'
  printf 'rm "%s"\n' "$TP" >"$NOTES_FIXTURE/merge.hook"
  run "$LAND" 42 --item lost
  assert_success
  assert_line "plan: phase 2 of $TP is not one line there, or the plan is gone; left as is"
  assert_line --index -1 'landed #42'
}

@test "plan tick: a phase another PR ticked while this one waited is said, never claimed (ar-10505)" {
  tick_fixture
  phase_item other 'do the second'
  printf 'sed -i "s/^- \\[ \\] P2 second/- [x] P2 second (#421)/" "%s"\n' "$TP" >"$NOTES_FIXTURE/merge.hook"
  run "$LAND" 42 --item other --plan "$TP" --phase 'P2 second'
  assert_success
  refute_output --partial 'plan: ticked'
  assert_output --partial 'tick it by hand'
}

@test "plan tick: a phase gone from its plan lands with a line to tick it by hand, never says ticked (ar-10608)" {
  tick_fixture
  phase_item gone 'do the second'
  printf 'sed -i "/^- \\[ \\] P2 second/d" "%s"\n' "$TP" >"$NOTES_FIXTURE/merge.hook"
  run "$LAND" 42 --item gone --plan "$TP" --phase 'P2 second'
  assert_success
  refute_output --partial 'plan: ticked'
  assert_output --partial 'tick it by hand'
  assert_line --index -1 'landed #42'
}

@test "plan tick: an unlabelled line reworded while the PR waited is left open, not swapped for another by place (ar-10608)" {
  TP="$HOME/.agent/plans/_live/plain.md"
  mkdir -p "${TP%/*}"
  printf '%s\n' '# plain' '' '## Phases' '' '- [ ] build' '- [ ] test' '- [ ] ship' >"$TP"
  phase_item plain 'do test'
  printf 'sed -i -e "/^- \\[ \\] build/i - [ ] first" -e "s/^- \\[ \\] test/- [ ] check it/" "%s"\n' "$TP" >"$NOTES_FIXTURE/merge.hook"
  run "$LAND" 42 --item plain --plan "$TP" --phase 'test'
  assert_success
  assert_output --partial 'tick it by hand'
  run grep -c '(#42)' "$TP"
  assert_output 0
}

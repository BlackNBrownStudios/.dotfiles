#!/usr/bin/env bats
# A queued plan phase follows its plan line as it reads now (ar-7789): `agent-queue phases-resolve --all`, which
# fleet-dispatch reap runs once a pass, finds each item's line by its words without wait markers, else by its
# P<N> label, rewrites phase_keys: to the line, and sets a queued item's after: entries for its plan's other
# phases to what the line's marker says. Before it, the old key kept the marker, so the edit read as the line
# gone and after: kept naming mp-p3. Negative control: a label really gone leaves the item as it is.

setup() {
  load '../../vendor/bats-support/load'
  load '../../vendor/bats-assert/load'
  load '../../helpers/sandbox'
  sandbox_init basic
  sandbox_split_tool agent-queue
  export PROJECT_NAME_LIB="$REPO_ROOT/.config/shared-hooks/project-name.sh"
  export AGENT_QUEUE_DIR="$HOME/.agent/queue" AGENT_QUEUE_START=0
  unset AGENT_STORE_DIR AGENT_STORE_HOOK
  printf '#!/usr/bin/env bash\nexit 0\n' > "$SANDBOX/bin/store-sync"
  chmod +x "$SANDBOX/bin/store-sync"
  mkdir -p "$AGENT_QUEUE_DIR"/{queued,running,review,done}
  PLAN="$SANDBOX/mp.md"
  plan '- [ ] P4: wire the inbox (after P3; needs the return path P3 adds)' '- [ ] P5: docs (after P3; needs the return path P3 adds)'
  item queued mp-p3 3 'P3: the return path' ''
  item queued mp-p4 4 'P4: wire the inbox (after P3; needs the return path P3 adds)' 'ext-1 mp-p3'
  item running mp-p5 5 'P5: docs (after P3; needs the return path P3 adds)' 'mp-p3'
}

# plan <line>... -- the plan: P3 open, then the given lines.
plan() { printf '%s\n' '# mp' '' '## Phases' '' '- [ ] P3: the return path' "$@" > "$PLAN"; }

# item <state> <slug> <phases> <key> <after> -- an item add --plan filed, its key as add wrote it then.
item() {
  local after=''
  [ -z "$5" ] || after="after: $5"$'\n'
  printf 'slug: %s\nproject: game\nmode: oneshot\npriority: high\nfrom: human\nagent: claude\n%splan: %s\nphases: %s\nphase_keys: %s\nqueued: 2026-12-06T10:00:00Z\n---\nphase\n' \
    "$2" "$after" "$PLAN" "$3" "$(jq -cn --arg k "$4" '[$k]')" > "$AGENT_QUEUE_DIR/$1/20261206-100000-$2.md"
}

field() { sed -n "s/^$2: //p" "$AGENT_QUEUE_DIR/$1"/*-"$3".md; }

@test "a marker edited from (after P3; ...) to (independent; ...) clears the plan wait and rewrites the key; a running item keeps its after:" {
  plan '- [ ] P4: wire the inbox (independent; the human wants it today)' '- [ ] P5: docs (independent)'
  run agent-queue phases-resolve --all
  assert_success
  refute_output --partial "is gone"
  assert_output --partial "mp-p4: after: ext-1 mp-p3 -> ext-1"
  [ "$(field queued phase_keys mp-p4)" = '["P4: wire the inbox"]' ]
  [ "$(field queued phases mp-p4)" = 4 ]
  # A running item started on the wait it had: the sweep leaves it alone.
  [ "$(field running after mp-p5)" = mp-p3 ]
  # A second pass has nothing to say.
  run agent-queue phases-resolve --all
  assert_success
  assert_output ''
  # And back: the marker names P3 again, so the item waits on its item again.
  plan '- [ ] P4: wire the inbox (after P3; needs the return path P3 adds)' '- [ ] P5: docs'
  run agent-queue phases-resolve --all
  assert_success
  assert_output --partial "mp-p4: after: ext-1 -> ext-1 mp-p3"
  [ "$(field queued after mp-p4)" = 'ext-1 mp-p3' ]
}

@test "a line reworded under the same P<N> label is found by its label: phase_keys: follows it, phases: stays" {
  plan '- [ ] P4: wire the inbox to the board, reworded (after P3; needs the return path P3 adds)' '- [ ] P5: docs'
  run agent-queue phases-resolve --all
  assert_success
  refute_output --partial "is gone"
  [ "$(field queued phase_keys mp-p4)" = '["P4: wire the inbox to the board, reworded"]' ]
  [ "$(field queued phases mp-p4)" = 4 ]
  [ "$(field queued after mp-p4)" = 'ext-1 mp-p3' ]
}

@test "negative: a label really gone from the plan keeps the item as it is" {
  plan '- [ ] P5: docs'
  run agent-queue phases-resolve --all
  assert_success
  [ "$(field queued phase_keys mp-p4)" = '["P4: wire the inbox (after P3; needs the return path P3 adds)"]' ]
  [ "$(field queued after mp-p4)" = 'ext-1 mp-p3' ]
}

@test "an after: set by hand on a plan item stays: the sweep does not undo it from the marker" {
  plan '- [ ] P4: wire the inbox (independent)' '- [ ] P5: docs'
  agent-queue set mp-p4 after=mp-p3 >/dev/null
  run agent-queue phases-resolve --all
  assert_success
  refute_output --partial "after:"
  [ "$(field queued after mp-p4)" = mp-p3 ]
  [ "$(field queued phase_keys mp-p4)" = '["P4: wire the inbox"]' ]
}

@test "the sweep is quiet on a line it cannot follow; show says it" {
  plan '- [ ] P5: docs'
  run agent-queue phases-resolve --all
  assert_success
  assert_output ''
  run agent-queue show mp-p4
  assert_output --partial "mp-p4: a phase line it was filed for is gone from $PLAN"
}

# ar-7949: another host's plan copy, behind the item, must not map after: mp-p12 mp-p13 mp-p14 away.
# seven <plan line>... -- that plan (P3 open, P6 ticked, then the lines) and the items add --plan filed.
seven() {
  plan '- [x] P6: docs' "$@"
  item queued mp-p7 7 'P7: re-measure' 'mp-p12 mp-p13 mp-p14'
  for n in 12 13 14; do item queued "mp-p$n" "$n" "P$n: fix $n" ''; done
}
TWELVE=('- [ ] P12: fix 12 (independent)' '- [ ] P13: fix 13 (independent)' '- [ ] P14: fix 14 (independent)')

@test "a plan copy older than the item keeps its after:, though its marker gives no wait (ar-7949)" {
  seven "${TWELVE[@]}" '- [ ] P7: re-measure (after P6; needs the count)'
  touch -d '2026-12-06T09:00:00Z' "$PLAN"
  run agent-queue phases-resolve --all
  assert_success
  refute_output --partial "-> none"
  [ "$(field queued after mp-p7)" = 'mp-p12 mp-p13 mp-p14' ]
  run agent-queue show mp-p7
  assert_output --partial "mp-p7: after: mp-p12 mp-p13 mp-p14 is kept, as $PLAN here is older than the item"
}

@test "a plan copy with no line for a phase after: names keeps its after:, though written after the item (ar-7949)" {
  # A stale copy touched here since the add, with no P12 to P14 lines.
  seven '- [ ] P7: re-measure (after P6; needs the count)'
  run agent-queue phases-resolve --all
  assert_success
  refute_output --partial "mp-p7: after:"
  [ "$(field queued after mp-p7)" = 'mp-p12 mp-p13 mp-p14' ]
  run agent-queue show mp-p7
  assert_output --partial "has no line for phase 12, which after: waits on"
}

@test "negative: on the newer copy an edit that drops a wait still clears it (ar-7789 kept)" {
  seven "${TWELVE[@]}" '- [ ] P7: re-measure (after P6, P12, P13, P14; needs the count)'
  run agent-queue phases-resolve --all
  assert_success
  assert_output ''
  plan '- [x] P6: docs' "${TWELVE[@]:1}" '- [x] P12: fix 12' '- [ ] P7: re-measure (after P13, P14; needs the count)'
  run agent-queue phases-resolve --all
  assert_success
  assert_output --partial "mp-p7: after: mp-p12 mp-p13 mp-p14 -> mp-p13 mp-p14"
  [ "$(field queued after mp-p7)" = 'mp-p13 mp-p14' ]
}

@test "an unmarked line leaves after: as filed: a chain filed while unmarked lines waited on the line before keeps its wait (ar-10422)" {
  plan '- [ ] P4: wire the inbox' '- [ ] P5: docs'
  run agent-queue phases-resolve --all
  assert_success
  refute_output --partial "mp-p4: after:"
  [ "$(field queued after mp-p4)" = 'ext-1 mp-p3' ]
  [ "$(field queued phase_keys mp-p4)" = '["P4: wire the inbox"]' ]
  # NEGATIVE CONTROL: the same line marked (independent) still clears the plan wait.
  plan '- [ ] P4: wire the inbox (independent)' '- [ ] P5: docs'
  run agent-queue phases-resolve --all
  assert_success
  assert_output --partial "mp-p4: after: ext-1 mp-p3 -> ext-1"
}

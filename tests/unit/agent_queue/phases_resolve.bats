#!/usr/bin/env bats
# A queued plan phase follows its plan line as it reads now (ar-7789): `agent-queue phases-resolve --all`, which
# fleet-dispatch reap runs once a pass, finds each item's line by the board row id it carries (<!-- row:<id> -->,
# ar-11368), whatever its words, and sets a queued item's after: entries for its plan's other phases to what the
# line's marker says. The other line shapes are tested in queue/phaseresolve.rs.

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

# plan <line>... -- the plan: P3 open, then the given lines, each P<N> line carrying row ar-<N> as add --plan marks it.
plan() {
  printf '%s\n' '# mp' '' '## Phases' '' '- [ ] P3: the return path' "$@" |
    sed -E 's/^(- \[.\] P([0-9]+):.*)$/\1 <!-- row:ar-\2 -->/' > "$PLAN"
}

# item <state> <slug> <phases> <line> <after> -- an item add --plan filed for row ar-<phases>; <line> is what it was filed for.
item() {
  local after=''
  [ -z "$5" ] || after="after: $5"$'\n'
  printf 'slug: %s\nproject: game\nmode: oneshot\npriority: high\nfrom: human\nagent: claude\n%splan: %s\nphases: %s\nrow: game:ar-%s\nqueued: 2026-12-06T10:00:00Z\n---\nPhase %s of the plan %s: %s\n' \
    "$2" "$after" "$PLAN" "$3" "$3" "$3" "$PLAN" "$4" > "$AGENT_QUEUE_DIR/$1/20261206-100000-$2.md"
}

field() { sed -n "s/^$2: //p" "$AGENT_QUEUE_DIR/$1"/*-"$3".md; }

@test "a marker edited from (after P3; ...) to (independent; ...) clears the plan wait; a running item keeps its after:" {
  plan '- [ ] P4: wire the inbox (independent; the human wants it today)' '- [ ] P5: docs (independent)'
  run agent-queue phases-resolve --all
  assert_success
  refute_output --partial "is gone"
  assert_output --partial "mp-p4: after: ext-1 mp-p3 -> ext-1"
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

@test "the sweep is quiet on a line it cannot follow; show says it" {
  plan '- [ ] P5: docs'
  run agent-queue phases-resolve --all
  assert_success
  assert_output ''
  run agent-queue show mp-p4
  assert_output --partial "mp-p4: no line of $PLAN carries its row ar-4"
}

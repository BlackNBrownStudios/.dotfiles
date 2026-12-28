#!/usr/bin/env bats
# `agent-queue plan-drift` (ar-10393): a phase a done item landed ok, read the way plan_landed reads it for
# dispatch (its plan: and phases:, else its task's "Phase N of the plan <file>" line), whose box in that plan is
# still `- [ ]`, is one "<plan> P<n> <slug> <pr>" line and exit 1. The port plan sat with five landed phases
# unticked because a writer skipped the tick and nothing read the two records against each other.
# Negative control: the same store with every landed box ticked reads clean. Only an ok close with proof lands a
# phase (a pr:, a report: or landed_by_other, and not partial: yes): a no-PR ok close with its box open did no work (ar-10505).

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
  mkdir -p "$AGENT_QUEUE_DIR"/{queued,running,review,done/2026-12-08}
  PLAN="$SANDBOX/mp.md"
  CANON=$(realpath -m "$PLAN")
  # ar-1 carries plan: and phases:; ar-2 only its task line, as the port's 2026-12-08 refile wrote them;
  # ar-3 closed failed, so its open box is no drift. Slugs that are not mp-p<N>, so add --plan finds them
  # only through plan_landed, never by its own chain slug.
  done_item ar-1 ok "plan: $PLAN"$'\n'"phases: 1"$'\n'"pr: BNB/x#1" 'P1: the reader'
  done_item ar-2 ok "pr: BNB/x#2" "Phase 2 of the plan $PLAN: the writer"
  done_item ar-3 failed '' "Phase 3 of the plan $PLAN: docs"
}

# plan <box1> <box2> <box3> -- each " " or "x".
plan() { printf '%s\n' '# mp' '' '## Phases' '' "- [$1] P1 the reader" "- [$2] P2 the writer" "- [$3] P3 docs" > "$PLAN"; }

# done_item <slug> <status> <extra frontmatter> <task first line>
done_item() {
  printf 'slug: %s\nproject: game\nmode: oneshot\nstatus: %s\n%s\nfinished: 2026-12-08T10:00:00Z\n---\n%s\n' \
    "$1" "$2" "$3" "$4" > "$AGENT_QUEUE_DIR/done/2026-12-08/20261208-100000-$1.md"
}

@test "a landed phase left unticked is a drift line naming plan, phase, item and PR, by plan: and by task line" {
  plan ' ' ' ' ' '
  run agent-queue plan-drift
  assert_failure 1
  assert_line "$CANON"$'\tP1\tar-1\tBNB/x#1'
  assert_line "$CANON"$'\tP2\tar-2\tBNB/x#2'
  refute_output --partial ar-3
  [ "${#lines[@]}" -eq 2 ]
}

@test "negative control: every landed box ticked reads clean; one unticked again goes red" {
  plan x x ' '
  run agent-queue plan-drift
  assert_success
  assert_output ''
  plan x ' ' ' '
  run agent-queue plan-drift
  assert_failure 1
  assert_output "$CANON"$'\tP2\tar-2\tBNB/x#2'
}

@test "a close ok ticks the box it landed, whoever closes; a failed or validate close leaves it (ar-10505)" {
  local slug
  plan ' ' ' ' ' '
  rm "$AGENT_QUEUE_DIR"/done/2026-12-08/*
  for slug in ok failed validate; do
    printf 'slug: c-%s\nproject: game\nmode: oneshot\nplan: %s\nphases: 1\npr: BNB/x#1\nmerged: 0123abcd\n---\nP1: the reader\n' \
      "$slug" "$PLAN" > "$AGENT_QUEUE_DIR/running/20261208-100000-c-$slug.md"
  done
  sed -i '/^phases:/a tags: validate' "$AGENT_QUEUE_DIR"/running/*-c-validate.md
  agent-queue move c-failed "done" --status failed --why broke
  agent-queue move c-validate "done" --status ok
  run grep -c '^- \[ \]' "$PLAN"
  assert_output 3
  run agent-queue move c-ok "done" --status ok
  assert_success
  assert_line "c-ok: ticked phase 1 of $CANON"
  run grep -cxF -- '- [x] P1 the reader (BNB/x#1)' "$PLAN"
  assert_output 1
  run agent-queue plan-drift
  assert_success
}

# The plan a session kept for its item under the item's name or its board row's id, which no field names (ar-8335, ar-11443).
@test "a close ok ticks the one approved plan kept for the item's row when the item names none; two open phases tick nothing (ar-11443)" {
  local live="$HOME/.agent/plans/_live"
  mkdir -p "$live"
  rm "$AGENT_QUEUE_DIR"/done/2026-12-08/*
  hand_close() {
    printf 'slug: %s\nproject: game\nmode: oneshot\nfrom: board:game:%s\npr: BNB/x#1\nmerged: 0123abcd\n---\nfix it\n' \
      "$1" "$2" > "$AGENT_QUEUE_DIR/running/20261208-100000-$1.md"
    agent-queue move "$1" "done" --status ok "${@:3}"
  }
  printf '%s\n' '# work' '' '## Phases' '' '- [ ] 1. only phase' > "$live/ar-7074.md"
  run hand_close c-one ar-7074
  assert_success
  run cat "$live/ar-7074.md"
  assert_line '- [x] 1. only phase (BNB/x#1)'
  # NEGATIVE CONTROL: with two open phases the PR may be either.
  printf '%s\n' '# work' '' '## Phases' '' '- [ ] 1. a' '- [ ] 2. b' > "$live/ar-7075.md"
  run hand_close c-two ar-7075
  assert_success
  run grep -c '^- \[ \]' "$live/ar-7075.md"
  assert_output 2
  # A close whose caller ticks another plan (agent-land --plan) leaves the row's own plan alone.
  printf '%s\n' '# later work' '' '## Phases' '' '- [ ] 1. later' > "$live/ar-7076.md"
  run hand_close c-three ar-7076 --plan "$live/ar-7074.md"
  assert_success
  run cat "$live/ar-7076.md"
  assert_line '- [ ] 1. later'
}

@test "a deferred box is no drift, and a plan file gone is none either" {
  printf '%s\n' '# mp' '' '## Phases' '' '- [-] P1 the reader' '- [x] P2 the writer' '- [ ] P3 docs' > "$PLAN"
  run agent-queue plan-drift
  assert_success
  rm "$PLAN"
  run agent-queue plan-drift
  assert_success
  assert_output ''
}

@test "add --plan skips the same phases through plan_landed, by plan: and by task line" {
  plan ' ' ' ' ' '
  run agent-queue add --plan "$PLAN" --project game --dry-run
  assert_success
  assert_output --partial "phase 1 of mp.md already landed on item ar-1"
  assert_output --partial "phase 2 of mp.md already landed on item ar-2"
  assert_output --partial "would queue mp-p3"
}

@test "a no-PR ok close or a partial landing lands no phase, so it is no drift and add --plan queues it; a report or landed_by_other lands one" {
  plan x x ' '
  done_item ar-3 ok 'close_why: re-planned' "Phase 3 of the plan $PLAN: docs"
  run agent-queue plan-drift
  assert_success
  run agent-queue add --plan "$PLAN" --project game --dry-run
  assert_output --partial "would queue mp-p3"
  done_item ar-3 ok "pr: BNB/x#3"$'\n'"partial: yes" "Phase 3 of the plan $PLAN: docs"
  run agent-queue plan-drift
  assert_success
  done_item ar-3 ok "end_reason: landed_by_other" "Phase 3 of the plan $PLAN: docs"
  run agent-queue plan-drift
  assert_failure 1
  assert_output "$CANON"$'\tP3\tar-3\t-'
  done_item ar-3 ok "report: r.md" "Phase 3 of the plan $PLAN: docs"
  run agent-queue plan-drift
  assert_failure 1
  assert_output "$CANON"$'\tP3\tar-3\t-'
}

@test "a phase inserted mid-list moves add --plan items by their phase_keys:, so ticked boxes read landed and an open keyed line drifts under its new number (ar-10542)" {
  # add --plan filed ar-5 and ar-6 (slugs off the mp-p<N> chain, as above) when the plan read P1..P3 unlabelled; then a step was inserted after the first line, so the
  # writer sits at 3 and docs at 4 while the done items still name phases: 2 and 3.
  printf '%s\n' '# mp' '' '## Phases' '' '- [x] the reader' '- [ ] a new step' '- [x] the writer (BNB/x#2)' '- [ ] docs' > "$PLAN"
  rm "$AGENT_QUEUE_DIR"/done/2026-12-08/*
  done_item ar-5 ok "plan: $PLAN"$'\n'"phases: 2"$'\n''phase_keys: ["the writer"]'$'\n'"pr: BNB/x#2" 'Phase 2 of the plan: the writer'
  run agent-queue plan-drift
  assert_success
  assert_output ''
  # A landed phase whose keyed line is still open is reported where that line sits now, P4, not P3.
  done_item ar-6 ok "plan: $PLAN"$'\n'"phases: 3"$'\n''phase_keys: ["docs"]'$'\n'"pr: BNB/x#3" 'Phase 3 of the plan: docs'
  run agent-queue plan-drift
  assert_failure 1
  assert_output "$CANON"$'\tP4\tar-6\tBNB/x#3'
  # add --plan reads the same keys: the new step at 2 is not landed, docs at 4 is.
  run agent-queue add --plan "$PLAN" --project game --dry-run
  assert_output --partial "phase 4 of mp.md already landed on item ar-6"
  assert_output --partial "would queue mp-p2"
  # A key that finds no line (docs reworded) is no drift, but keeps the number it was filed with, so
  # add --plan does not queue that landed phase again; an item with no phase_keys: keeps its number.
  printf '%s\n' '# mp' '' '## Phases' '' '- [x] the reader' '- [ ] a new step' '- [x] the writer' '- [ ] docs, renamed' > "$PLAN"
  done_item ar-6 ok "plan: $PLAN"$'\n'"phases: 4"$'\n''phase_keys: ["docs"]'$'\n'"pr: BNB/x#3" 'Phase 4 of the plan: docs'
  run agent-queue plan-drift
  assert_success
  run agent-queue add --plan "$PLAN" --project game --dry-run
  assert_output --partial "phase 4 of mp.md already landed on item ar-6"
  done_item ar-9 ok "plan: $PLAN"$'\n'"phases: 2"$'\n'"pr: BNB/x#9" 'by hand'
  run agent-queue plan-drift
  assert_failure 1
  assert_output "$CANON"$'\tP2\tar-9\tBNB/x#9'
}

@test "--plan reads one plan; --after prints only the drift writing that text over it would add (ar-10607)" {
  plan x x ' '
  other="$SANDBOX/other.md"
  printf '%s\n' '# other' '' '## Phases' '' '- [ ] P1 a' > "$other"
  done_item ar-9 ok "plan: $other"$'\n'"phases: 1"$'\n'"pr: BNB/x#9" 'P1: a'
  run agent-queue plan-drift --plan "$PLAN"
  assert_success
  assert_output ''
  printf '%s\n' '# new' '' '## Phases' '' '- [ ] P1 new' '- [ ] P2 newer' '- [ ] P3 newest' > "$SANDBOX/after.md"
  run agent-queue plan-drift --plan "$PLAN" --after "$SANDBOX/after.md"
  assert_failure 1
  assert_output "$CANON"$'\tP1\tar-1\tBNB/x#1'$'\n'"$CANON"$'\tP2\tar-2\tBNB/x#2'
  # A box already open in the plan is no new drift; the store-wide scan still names the other plan's.
  plan x ' ' ' '
  run agent-queue plan-drift --plan "$PLAN" --after "$SANDBOX/after.md"
  assert_output "$CANON"$'\tP1\tar-1\tBNB/x#1'
  run agent-queue plan-drift
  assert_line --partial $'\tP1\tar-9\t'
  run agent-queue plan-drift --after "$SANDBOX/after.md"
  assert_failure
  assert_output --partial 'usage: agent-queue plan-drift'
  # A revision that inserts a step mid-list moves a keyed landed phase down with its box still ticked:
  # placed against the new text by phase_keys:, it is no new drift; reopened, it is.
  rm "$AGENT_QUEUE_DIR"/done/2026-12-08/*
  printf '%s\n' '# mp' '' '## Phases' '' '- [x] the reader' '- [x] the writer (BNB/x#2)' > "$PLAN"
  done_item ar-5 ok "plan: $PLAN"$'\n'"phases: 2"$'\n''phase_keys: ["the writer"]'$'\n'"pr: BNB/x#2" 'Phase 2 of the plan: the writer'
  printf '%s\n' '# mp' '' '## Phases' '' '- [x] the reader' '- [ ] a new step' '- [x] the writer (BNB/x#2)' > "$SANDBOX/after.md"
  run agent-queue plan-drift --plan "$PLAN" --after "$SANDBOX/after.md"
  assert_success
  printf '%s\n' '# mp' '' '## Phases' '' '- [x] the reader' '- [ ] a new step' '- [ ] the writer' > "$SANDBOX/after.md"
  run agent-queue plan-drift --plan "$PLAN" --after "$SANDBOX/after.md"
  assert_failure 1
  assert_output "$CANON"$'\tP3\tar-5\tBNB/x#2'
}

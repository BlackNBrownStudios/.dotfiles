#!/usr/bin/env bats
# fleet-dispatch inbox_plan_items (plan mighty-dawn P17): a size L or #plan line in a project's `## Inbox` gets an
# `agent-queue add --plan` item in the pass that sees it, a one-phase shaping plan under ~/.agent/plans/<project>/;
# a line that already has one gets none, and a person's own #plan line (no #from/, no #go) is theirs to review.
# One of the tests/unit/fleet_dispatch/*.bats files; the fixtures and setup they share are in main.bash beside it.
# shard-seconds: 4 (estimated: two tests, each one inbox_plan_items call over a stub board)

load 'main'

# items <slug>... -> the queue items that exist: the agent-queue stub's `show` finds these and no other, and every
# call it takes goes to calls.log
items() {
  printf '%s\n' "$@" > "$NOTES_FIXTURE/items"
  stub agent-queue 'printf "agent-queue %s\n" "$*" >> "$NOTES_FIXTURE/calls.log"
case "$1" in
  show) grep -qxF -- "$2" "$NOTES_FIXTURE/items" || { echo "no item: $2" >&2; exit 1; }; echo "{}" ;;
  add) echo "queued" ;;
esac'
}
# key <project> <line text> -> the slug inbox_plan_items names its item by
key() { printf 'inbox-shape-%s' "$(printf '%s\t%s' "$1" "$2" | sha1sum | cut -c1-10)"; }

@test "inbox plan: a size L Inbox line with no item gets one agent-queue add --plan, its plan written; an agent's #plan line too (plan mighty-dawn P17)" {
  items
  printf '%s\n' '- rework the save system #size/l #of/gm-9' '- split the loader #plan #from/agent/ar-1' > "$NOTES_FIXTURE/inbox.game"
  local s1 s2
  s1=$(key game 'rework the save system #size/l #of/gm-9') s2=$(key game 'split the loader #plan #from/agent/ar-1')
  run inbox_plan_items
  assert_success
  assert_equal "$(grep -c '^agent-queue add ' "$NOTES_FIXTURE/calls.log")" 2
  grep -qxF "agent-queue add --plan $HOME/.agent/plans/game/$s1.md --project game --slug $s1 --from auto:inbox-shape" "$NOTES_FIXTURE/calls.log" ||
    fail "$(cat "$NOTES_FIXTURE/calls.log")"
  grep -qF "agent-queue add --plan $HOME/.agent/plans/game/$s2.md " "$NOTES_FIXTURE/calls.log"
  # the plan: the line, what its one phase does, and a Phases checklist agent-queue reads
  grep -qxF 'Line: rework the save system #size/l #of/gm-9' "$HOME/.agent/plans/game/$s1.md"
  grep -qxF -- '- [ ] P1 shape the game Inbox line into a plan of S or M phases and queue it #size/s' "$HOME/.agent/plans/game/$s1.md"
}

@test "inbox plan: NEGATIVE CONTROL: a line whose item exists gets none, nor does a person's #plan line, a size S line or an empty Inbox (plan mighty-dawn P17)" {
  local s1; s1=$(key game 'rework the save system #size/l')
  items "$s1-p1"
  printf '%s\n' '- rework the save system #size/l' '- think about menus #plan' '- tidy a test #size/s' > "$NOTES_FIXTURE/inbox.game"
  : > "$NOTES_FIXTURE/inbox.other"
  # a project switched inbox off, or off dispatch, is not read at all
  printf '%s\n' '- big thing #size/l' > "$NOTES_FIXTURE/inbox.quiet"
  printf '%s\n' '- big thing #size/l' > "$NOTES_FIXTURE/inbox.offd"
  printf 'quiet\tinbox\toff\n' > "$SANDBOX/switches"
  export DISPATCH_SWITCHES_CMD="$SANDBOX/switches.sh" DISPATCH_OFF_PROJECTS=offd
  printf '#!/usr/bin/env bash\ncat %q\n' "$SANDBOX/switches" > "$DISPATCH_SWITCHES_CMD"; chmod +x "$DISPATCH_SWITCHES_CMD"
  run inbox_plan_items
  assert_success
  run grep -cE 'ptask (quiet|offd) inbox' "$NOTES_FIXTURE/calls.log"
  assert_output 0
  grep -qxF "agent-queue show $s1-p1 --json" "$NOTES_FIXTURE/calls.log"
  run grep -c '^agent-queue add ' "$NOTES_FIXTURE/calls.log"
  assert_output 0
  [ ! -e "$HOME/.agent/plans/game/$s1.md" ]
  run grep -c '^agent-queue show ' "$NOTES_FIXTURE/calls.log"
  assert_output 1
}

#!/usr/bin/env bats
# fleet-dispatch's Inbox plans, the inbox-plan-items store op exits_pass runs (inboxplan.rs, plan mighty-dawn P17): a size L or #plan line in a project's `## Inbox` gets an
# `agent-queue add --plan` item in the pass that sees it, a one-phase shaping plan in the project's directory of the plans store;
# a line that already has one gets none, and a person's own #plan line (no #from/, no #go) is theirs to review.
# One of the tests/unit/fleet_dispatch/*.bats files; the fixtures and setup they share are in main.bash beside it.

load 'main'

# items <slug>... -> the queue items that exist: the agent-queue stub's `show` finds these and no other, `add` exits
# with $NOTES_FIXTURE/add.rc (0 when absent), and every call it takes goes to calls.log
items() {
  printf '%s\n' "$@" > "$NOTES_FIXTURE/items"
  stub agent-queue 'printf "agent-queue %s\n" "$*" >> "$NOTES_FIXTURE/calls.log"
case "$1" in
  show) grep -qxF -- "$2" "$NOTES_FIXTURE/items" || { echo "no item: $2" >&2; exit 1; }; echo "{}" ;;
  add) [ ! -f "$NOTES_FIXTURE/add.rc" ] || { echo "agent-queue: refused" >&2; exit "$(cat "$NOTES_FIXTURE/add.rc")"; }; echo "queued" ;;
esac'
}
# inbox_plan_items -- the pass's Inbox plan step as exits_pass runs it, over the shape tags board-keys.sh sets (the
# deleted entry sourced it; empty, every Inbox line is a shape line)
inbox_plan_items() { (. "$REPO_ROOT/.local/lib/board-keys.sh"; dispatch_store inbox-plan-items --shape "$SHAPE_TAG_ERE" --off "$DISPATCH_OFF_PROJECTS" </dev/null) || :; }
# key <project> <the line's words without tags> -> the slug inbox_plan_items names its item by
key() { printf 'inbox-shape-%s' "$(printf '%s\t%s' "$1" "$2" | sha1sum | cut -c1-10)"; }
# switches <line>... -> the project switches dispatch_switches reads (`name TAB field TAB value`)
switches() {
  printf '%s\n' "$@" > "$SANDBOX/switches"
  export DISPATCH_SWITCHES_CMD="$SANDBOX/switches.sh"
  printf '#!/usr/bin/env bash\ncat %q\n' "$SANDBOX/switches" > "$DISPATCH_SWITCHES_CMD"; chmod +x "$DISPATCH_SWITCHES_CMD"
}

@test "inbox plan: a size L Inbox line with no item gets one agent-queue add --plan, its plan written; an agent's #plan line too (plan mighty-dawn P17)" {
  items
  echo work > "$NOTES_FIXTURE/profile.game"
  printf '%s\n' '- rework the save system #size/l #of/gm-9' '- split the loader #plan #from/agent/ar-1' > "$NOTES_FIXTURE/inbox.game"
  local s1 s2
  s1=$(key game 'rework the save system') s2=$(key game 'split the loader')
  run inbox_plan_items
  assert_success
  assert_equal "$(grep -c '^agent-queue add ' "$NOTES_FIXTURE/calls.log")" 2
  grep -qxF "agent-queue add --plan $HOME/.agent/plans/game/$s1.md --project game --slug $s1 --from auto:inbox-shape" "$NOTES_FIXTURE/calls.log" ||
    fail "$(cat "$NOTES_FIXTURE/calls.log")"
  grep -qF "agent-queue add --plan $HOME/.agent/plans/game/$s2.md " "$NOTES_FIXTURE/calls.log"
  # the plan: the line, the Inbox read and written under the project's profile, and a Phases checklist agent-queue reads
  grep -qxF 'Line: rework the save system #size/l #of/gm-9' "$HOME/.agent/plans/game/$s1.md"
  grep -qF '`notes --profile work ptask game inbox drop ' "$HOME/.agent/plans/game/$s1.md"
  grep -qxF -- '- [ ] P1 check(inbox-shape): shape the game Inbox line into a plan of S or M phases and queue it #size/s' "$HOME/.agent/plans/game/$s1.md"
  # its close is one agent-queue takes: move to done refuses with no --status (ar-8832)
  grep -qF 'close this item with `agent-queue move "$AGENT_QUEUE_ITEM" done --status ok`.' "$HOME/.agent/plans/game/$s1.md"
  grep -qxF 'notes --profile work ptask game inbox --json' "$NOTES_FIXTURE/calls.log"
}

@test "inbox plan: NEGATIVE CONTROL: a line whose item exists gets none, a tag added since included, nor does a person's #plan line, a size S line, an empty Inbox or a switched-off project (plan mighty-dawn P17)" {
  local s1; s1=$(key game 'rework the save system')
  items "$s1-p1"
  printf '%s\n' '- rework the save system #size/l #of/gm-9' '- think about menus #plan' '- tidy a test #size/s' > "$NOTES_FIXTURE/inbox.game"
  : > "$NOTES_FIXTURE/inbox.other"
  # a project switched inbox off, or off dispatch, is not read at all
  printf '%s\n' '- big thing #size/l' > "$NOTES_FIXTURE/inbox.quiet"
  printf '%s\n' '- big thing #size/l' > "$NOTES_FIXTURE/inbox.offd"
  switches $'quiet\tinbox\toff'
  export DISPATCH_OFF_PROJECTS=offd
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

@test "inbox plan: an add agent-queue refuses leaves no plan and is tried next pass, and one pass adds every line; switches it cannot read read no Inbox (plan mighty-dawn P17)" {
  items
  printf '%s\n' '- one big thing #size/l' '- two big thing #size/xl' > "$NOTES_FIXTURE/inbox.game"
  local s1; s1=$(key game 'one big thing')
  echo 2 > "$NOTES_FIXTURE/add.rc"
  run inbox_plan_items
  assert_success
  assert_equal "$(grep -c '^agent-queue add ' "$NOTES_FIXTURE/calls.log")" 2
  [ ! -e "$HOME/.agent/plans/game/$s1.md" ]
  rm "$NOTES_FIXTURE/add.rc"
  run inbox_plan_items
  assert_equal "$(grep -c "^agent-queue add --plan $HOME/.agent/plans/game/$s1.md " "$NOTES_FIXTURE/calls.log")" 2
  assert_equal "$(grep -c '^agent-queue add ' "$NOTES_FIXTURE/calls.log")" 4
  [ -f "$HOME/.agent/plans/game/$s1.md" ]
  # the switch read fails: nothing is read, never every Inbox
  : > "$NOTES_FIXTURE/calls.log"
  export DISPATCH_SWITCHES_CMD=false
  run inbox_plan_items
  assert_success
  assert_output --partial 'the project switches could not be read'
  run grep -c 'inbox --json' "$NOTES_FIXTURE/calls.log"
  assert_output 0
}

#!/usr/bin/env bats
# fleet-dispatch's Inbox plans, the inbox-plan-items store op exits_pass runs (inboxplan.rs, plan mighty-dawn P17): a size L or #plan line in a project's `## Inbox` gets an
# `agent-queue add --plan` item in the pass that sees it, a one-phase shaping plan in the project's directory of the plans store.
# inboxplan.rs holds which lines get one; this is the op, the command it runs and the plan file it writes.
# One of the tests/unit/fleet_dispatch/*.bats files; the fixtures and setup they share are in main.bash beside it.

load 'main'

# no_items -- the agent-queue stub's `show` finds no item, and every call it takes goes to calls.log
no_items() {
  stub agent-queue 'printf "agent-queue %s\n" "$*" >> "$NOTES_FIXTURE/calls.log"
case "$1" in
  show) echo "no item: $2" >&2; exit 1 ;;
  add) echo "queued" ;;
esac'
}
# inbox_plan_items -- the pass's Inbox plan step as exits_pass runs it, over the shape tags board-keys.sh sets (the
# deleted entry sourced it; empty, every Inbox line is a shape line)
inbox_plan_items() { (. "$REPO_ROOT/.local/lib/board-keys.sh"; dispatch_store inbox-plan-items --shape "$SHAPE_TAG_ERE" --off "$DISPATCH_OFF_PROJECTS" </dev/null) || :; }
# key <project> <the line's words without tags> -> the slug inbox_plan_items names its item by
key() { printf 'inbox-shape-%s' "$(printf '%s\t%s' "$1" "$2" | sha1sum | cut -c1-10)"; }

@test "inbox plan: a size L Inbox line with no item gets one agent-queue add --plan, its plan written; an agent's #plan line too (plan mighty-dawn P17)" {
  no_items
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

#!/usr/bin/env bats
# fleet-dispatch, the stage switches: each stage of the registry (stages.json, the fixture under
# tests/fixtures/stages) has one agent-hold resource, read through stage_held (.local/lib/stage-hold.sh).
# Promote stops every automatic board -> queue move but the human's own Start; dispatch stops starts only;
# land stops settle; `stopped` lists each held stage (plan lib-caller-sh-69-caller-hand-breezy-prism P3, ar-7247).
# One of the tests/unit/fleet_dispatch/*.bats files; the fixtures and setup they share are in main.bash beside it.
# shard-seconds: 12 (estimated at 1.6 s a test, the rate its sibling files measured; tests/shard.sh reads it until main's table lists this file)

load 'main'

# hold_stages <stage...> -- agent-hold check reads each named stage's resource as held, every other one free.
hold_stages() {
  stub agent-hold "case \" $* \" in *\" \$2 \"*) [ \"\$1\" = check ] && { echo \"held: \$2 since 2026-12-01T09:00:00Z by human: board audit\"; exit 1; } ;; esac; exit 0"
}

# a_ready_row <id> -- a game agent row a fill takes unjudged: an #rbw/ gate rbw already lists.
a_ready_row() {
  row game agent "$1" "- [ ] fix(game): wire the keys $1 $T #rbw/infra/x <!-- id:$1 -->"
}

queued_slugs() { agent-queue list --state queued --json | jq -r .slug | sort | paste -sd' '; }

setup_rows() {
  project game beta "$SANDBOX/repos/game"
  gate_rbw
  printf 'infra\tx\n' > "$NOTES_FIXTURE/rbw.list"
  a_ready_row ga-1
  a_ready_row ga-2
  GATES_LOADED=''; load_gates
}

@test "promote held: a pass's fill, a hand fill and a session's promote move no row; each refusal is one promote held event; the human's own promote passes and says so" {
  setup_rows
  hold_stages promote
  DRY=0 JUDGE_RC='' fill_day 2
  assert_equal "$FILL_HELD" 'promote is held, so no row is promoted (promote since 2026-12-01T09:00:00Z by human: board audit)'
  assert_equal "$(queued_slugs)" ''
  run cmd_fill
  assert_output --partial 'fill: promote is held'
  assert_equal "$(queued_slugs)" ''
  run cmd_fill --dry-run
  assert_output --partial 'fill: promote is held, so a fill would promote none of these'
  # Anyone else promoting by hand (a session, a runner) is held as a pass is, and its refusal is one promote held event on the ledger.
  run cmd_promote --project game --agent --raw "- [ ] fix(game): wire the keys ga-1 $T #rbw/infra/x <!-- id:ga-1 -->"
  assert_failure
  assert_output --partial 'skip game: promote is held, so ga-1 stays on the board (promote since 2026-12-01T09:00:00Z by human: board audit)'
  run grep -c 'ingest record --stage promote --action held --from game --id ga-1' "$NOTES_FIXTURE/calls.log"
  assert_output 1
  assert_equal "$(queued_slugs)" ''
  # NEGATIVE CONTROL: the human's own promote (fleet-dispatch run by them) passes the hold, and the log says so.
  export AGENT_CALLER_FAKE='{"kind":"human","tool":"fleet-dispatch"}'
  _CALLER_LOADED=''
  run cmd_promote --project game --agent --raw "- [ ] fix(game): wire the keys ga-1 $T #rbw/infra/x <!-- id:ga-1 -->"
  assert_success
  ls "$AGENT_QUEUE_DIR"/*/*-ga-1.md >/dev/null || fail "the human's promote queued nothing"
  run grep -c 'human start past the promote hold: game row ga-1' "$FLEET_DISPATCH_DIR/log.md"
  assert_output 1
}

@test "dispatch held alone: the held fill tops the queue up to the low water and starts nothing; with promote held too it queues nothing" {
  setup_rows
  export DISPATCH_LOW_WATER=1
  hold_stages dispatch
  DRY=0 JUDGE_RC='' run held_fill
  assert_success
  assert_output --partial 'held fill: dispatch is held, so the queue is topped up to the low water 1 and nothing starts'
  assert_equal "$(agent-queue list --state queued --json | jq -s length)" 1
  assert_not_called 'wt new'
  # At the low water it promotes no more.
  DRY=0 JUDGE_RC='' run held_fill
  assert_equal "$(agent-queue list --state queued --json | jq -s length)" 1
  # NEGATIVE CONTROL: promote held too, a lower queue still gets nothing.
  rm "$AGENT_QUEUE_DIR"/queued/*.md
  hold_stages dispatch promote
  DRY=0 JUDGE_RC='' run held_fill
  assert_output --partial 'fill: promote is held'
  assert_equal "$(queued_slugs)" ''
}

@test "stopped: each held stage is one line naming who, why and how it clears; --json objects carry stage; none held prints none" {
  hold_stages promote land
  run cmd_stopped
  assert_success
  assert_line 'Promote held since 2026-12-01T09:00:00Z by human: board audit. Clears with agent-hold release promote.'
  assert_line 'Land held since 2026-12-01T09:00:00Z by human: board audit. Clears with agent-hold release land.'
  refute_line --partial 'Intake held'
  run cmd_stopped --json
  assert_success
  assert_equal "$(jq -sc 'map(.stage)' <<<"$output")" '["promote","land"]'
  assert_equal "$(jq -sr '.[0] | "\(.runner) \(.since) \(.clears)"' <<<"$output")" "fleet-dispatch $(date -d 2026-12-01T09:00:00Z +%s) Clears with agent-hold release promote"
  # A registry that cannot be read holds every stage, and says why.
  AGENT_STAGES_FILE="$SANDBOX/missing.json" run cmd_stopped
  assert_output --partial 'names no hold for it, so its switch cannot be read'
  # NEGATIVE CONTROL: nothing held, nothing printed.
  stub agent-hold 'exit 0'
  run cmd_stopped
  assert_success
  assert_output ''
}

@test "land held: reap closes the merged item but settles no row, and once released the same close takes it" {
  pr_item MERGED
  hold_stages land
  run cmd_reap
  assert_success
  refute_output --partial 'closed game'
  run grep -c 'ptask game --agent done fix crash' "$NOTES_FIXTURE/calls.log"
  assert_output 0
  run grep -c 'settle: land is held, so no row is closed or handed back' "$FLEET_DISPATCH_DIR/log.md"
  assert_output 1
  # NEGATIVE CONTROL: released, the same item's row closes on its merge proof.
  stub agent-hold 'exit 0'
  run close_row fix-crash '' "$(agent-queue show fix-crash --json)"
  assert_success
  assert_output --partial 'closed game: fix crash (queue item fix-crash, PR o/game#12 merged)'
}

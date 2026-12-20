#!/usr/bin/env bats
# fleet-dispatch, the stage switches: each stage of the registry (flow.json, the fixture under
# tests/fixtures/flow) has one agent-hold resource, read through stage_held (.local/lib/stage-hold.sh).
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
  run grep -c 'human start past the promote hold: game row ga-1' "$FLEET_DISPATCH_JOURNAL"
  assert_output 1
}

# 2026-12-01: the top-up ran only under the dispatch hold, so a closed gate or a full pace target left the queue under its low water (the human: block none).
@test "top_up_fill tops the queue up to the low water with no hold and under the dispatch hold, and starts nothing; with promote held it queues nothing" {
  setup_rows
  export DISPATCH_LOW_WATER=1
  DRY=0 JUDGE_RC='' run top_up_fill
  assert_success
  assert_output --partial 'top-up: the queue is under the low water 1, so 1 row(s) may be promoted whatever holds starts'
  assert_equal "$(agent-queue list --state queued --json | jq -s length)" 1
  assert_not_called 'wt new'
  # At the low water it promotes no more, dispatch held or not.
  hold_stages dispatch
  DRY=0 JUDGE_RC='' run top_up_fill
  refute_output --partial 'top-up:'
  assert_equal "$(agent-queue list --state queued --json | jq -s length)" 1
  # Under the dispatch hold a lower queue is topped up again.
  rm "$AGENT_QUEUE_DIR"/queued/*.md
  DRY=0 JUDGE_RC='' run top_up_fill
  assert_output --partial 'top-up: the queue is under the low water 1'
  assert_equal "$(agent-queue list --state queued --json | jq -s length)" 1
  assert_not_called 'wt new'
  # NEGATIVE CONTROL: promote held too, a lower queue still gets nothing.
  rm "$AGENT_QUEUE_DIR"/queued/*.md
  hold_stages dispatch promote
  DRY=0 JUDGE_RC='' run top_up_fill
  assert_output --partial 'fill: promote is held'
  assert_equal "$(queued_slugs)" ''
}

# 2026-12-04: the top-up walked the whole board again after the pass's fill had taken every row it offered, about 20s a pass for none (ar-7459).
@test "top_up_fill: after a fill with no floor that took every pick, the pass does not walk the board again; a fill that left picks behind does" {
  setup_rows
  export DISPATCH_LOW_WATER=5
  DRY=0 JUDGE_RC='' FILL_DRAINED=1 run top_up_fill
  assert_success
  assert_output --partial "top-up: this pass's fill took every row the board offers"
  assert_equal "$(queued_slugs)" ''
  # What sets it: a fill that left a pick behind, or one of a floor, does not; one that took every pick does.
  DRY=0 JUDGE_RC='' fill_day 1
  [ -z "$FILL_DRAINED" ] || fail "a fill that left a pick behind read as a full one"
  DRY=0 JUDGE_RC='' fill_day 5 cleanup
  [ -z "$FILL_DRAINED" ] || fail "a floor fill read as a full one"
  DRY=0 JUDGE_RC='' fill_day 5
  [ "$FILL_DRAINED" = 1 ] || fail "a fill that took every pick did not say so"
  # A dry fill never sets it.
  DRY=1 JUDGE_RC='' fill_day 5
  [ -z "$FILL_DRAINED" ] || fail "a dry fill read as a full one"
}

@test "stopped: each held stage is one line naming who, why and how it clears; --json leaves them out; none held prints none" {
  hold_stages promote land
  run "$REPO_ROOT/.local/bin/fleet-dispatch" stopped
  assert_success
  assert_line 'Promote held since 2026-12-01T09:00:00Z by human: board audit. Clears with agent-hold release promote.'
  assert_line 'Land held since 2026-12-01T09:00:00Z by human: board audit. Clears with agent-hold release land.'
  refute_line --partial 'Intake held'
  # --json is the pass's line alone: Home shows each hold already.
  run "$REPO_ROOT/.local/bin/fleet-dispatch" stopped --json
  assert_success
  refute_output --partial 'Promote held'
  # A registry that cannot be read holds every stage, and says why.
  AGENT_FLOW_FILE="$SANDBOX/missing.json" run "$REPO_ROOT/.local/bin/fleet-dispatch" stopped
  assert_output --partial 'names no hold for it, so its switch cannot be read. Clears once its switch can be read.'
  # NEGATIVE CONTROL: nothing held, nothing printed.
  stub agent-hold 'exit 0'
  run "$REPO_ROOT/.local/bin/fleet-dispatch" stopped
  assert_success
  assert_output ''
}

# human.in_loop on stops every stage with a hold, with the reason "human in loop", and writes no hold file (ar-8564).
# set_in_loop <on|off> -- the value in force, as an override row the real `settings get` reads (the fixture registry).
set_in_loop() { export SETTINGS_OVERRIDES="$SANDBOX/overrides"; printf 'human.in_loop|%s|1700000000||human\n' "$1" > "$SETTINGS_OVERRIDES"; }

@test "human in loop on: stopped lists promote, dispatch and land as human in loop and never intake; off lists none; a real hold keeps its own words (ar-8564)" {
  stub agent-hold 'exit 0'
  set_in_loop on
  run "$REPO_ROOT/.local/bin/fleet-dispatch" stopped
  assert_success
  assert_line 'Promote held: human in loop. Clears when the human sets human.in_loop off.'
  assert_line 'Dispatch held: human in loop. Clears when the human sets human.in_loop off.'
  assert_line 'Land held: human in loop. Clears when the human sets human.in_loop off.'
  refute_line --partial 'Intake'
  # A hold that stands keeps its own who and why: the in-loop stop does not cover it.
  hold_stages land
  run "$REPO_ROOT/.local/bin/fleet-dispatch" stopped
  assert_line 'Land held since 2026-12-01T09:00:00Z by human: board audit. Clears with agent-hold release land.'
  assert_line 'Promote held: human in loop. Clears when the human sets human.in_loop off.'
  # NEGATIVE CONTROL: off, nothing is listed for this cause.
  stub agent-hold 'exit 0'
  set_in_loop off
  run "$REPO_ROOT/.local/bin/fleet-dispatch" stopped
  assert_success
  assert_output ''
}

@test "human in loop on: a fill moves no row, the human's own promote still passes, and an unreadable setting reads as off with a line on stderr (ar-8564)" {
  setup_rows
  stub agent-hold 'exit 0'
  set_in_loop on
  DRY=0 JUDGE_RC='' fill_day 2
  assert_equal "$FILL_HELD" 'promote is held, so no row is promoted (promote since - by human.in_loop: human in loop)'
  assert_equal "$(queued_slugs)" ''
  export AGENT_CALLER_FAKE='{"kind":"human","tool":"fleet-dispatch"}'
  _CALLER_LOADED=''
  run cmd_promote --project game --agent --raw "- [ ] fix(game): wire the keys ga-1 $T #rbw/infra/x <!-- id:ga-1 -->"
  assert_success
  ls "$AGENT_QUEUE_DIR"/*/*-ga-1.md >/dev/null || fail "the human's promote queued nothing"
  # Unreadable: the setting reads as off, and stage_held says why on stderr.
  stub settings 'echo "settings: cannot read the settings registry" >&2; exit 1'
  export STAGE_SETTINGS_BIN="$SANDBOX/bin/settings"
  run --separate-stderr stage_held promote
  assert_failure 1
  assert_equal "$output" ''
  [[ "$stderr" == *'human.in_loop cannot be read'*'so it reads as off'* ]] || fail "no stderr line: $stderr"
  # With no STAGE_SETTINGS_BIN, `agent-core settings get` is the read, so a value it cannot give is off too.
  unset STAGE_SETTINGS_BIN
  stub agent-core 'echo "agent-core: human.in_loop is not set to on or off" >&2'
  run --separate-stderr stage_held promote
  assert_failure 1
  [[ "$stderr" == *'human.in_loop cannot be read (agent-core: human.in_loop is not set'*'so it reads as off'* ]] || fail "no stderr line: $stderr"
}

@test "land held: reap closes the merged item but settles no row, and once released the same close takes it" {
  pr_item MERGED
  hold_stages land
  run cmd_reap
  assert_success
  refute_output --partial 'closed game'
  run grep -c 'ptask game --owner agent done fix crash' "$NOTES_FIXTURE/calls.log"
  assert_output 0
  # NEGATIVE CONTROL: released, the same item's row closes on its merge proof.
  stub agent-hold 'exit 0'
  run close_row fix-crash '' "$(agent-queue show fix-crash --json)"
  assert_success
  assert_output --partial 'closed game: fix crash (queue item fix-crash, PR o/game#12 merged)'
}

# 2026-12-07: exits_pass read stage_held's rc inverted (`stage_held promote || return 0`), so route ran only under a
# promote hold and board_unowned_rows climbed from 0 to 171 in a day (ar-8441).
@test "exits_pass: promote free, the pass routes its record, queues its Inbox plans and records the KPI after route; promote held, it does neither and records before (ar-8999)" {
  local calls="$SANDBOX/exits.calls"
  row_state_write() { echo "row_state_write $*" >> "$calls"; }
  route_rows() { echo "route_rows $*" >> "$calls"; }
  inbox_plan_items() { echo inbox_plan_items >> "$calls"; }
  routed_record() { echo routed_record >> "$calls"; }
  hold_stages
  : > "$calls"
  run exits_pass
  assert_success
  assert_equal "$(cat "$calls")" "row_state_write --no-record"$'\n'"route_rows $ROW_STATE"$'\ninbox_plan_items\nrouted_record'
  # route's rc is the pass's, and the pass still records
  route_rows() { echo "route_rows $*" >> "$calls"; return 1; }
  : > "$calls"
  run exits_pass
  assert_failure
  assert_equal "$(tail -n 1 "$calls")" routed_record
  # an unreadable row-state routes nothing and records nothing
  row_state_write() { echo "row_state_write $*" >> "$calls"; return 1; }
  : > "$calls"
  run exits_pass
  assert_success
  assert_equal "$(cat "$calls")" "row_state_write --no-record"
  # NEGATIVE CONTROL: under a promote hold nothing is routed or queued, and the pass is not failed for it; its record
  # is the one row_state_write takes itself.
  row_state_write() { echo "row_state_write $*" >> "$calls"; }
  hold_stages promote
  : > "$calls"
  run exits_pass
  assert_success
  assert_equal "$(cat "$calls")" 'row_state_write '
}

# recursive-fern P1 (ar-4935): promote runs on a board save (fleet-promote.path), not only in the 15-min pass.
@test "fill --wake tops the queue up on a board save outside the pass lock and reports WORKED; a save mid-run gets one more round; promote held or another promote running queues nothing" {
  setup_rows
  export DISPATCH_LOW_WATER=1 DISPATCH_PROMOTE_WAKE="$BATS_TEST_TMPDIR/board.changed"
  : > "$DISPATCH_PROMOTE_WAKE"
  mkdir -p "$DIR"; exec 9>"$DIR/.lock"; flock -n 9   # a pass holds its lock: the wake does not wait on it
  run cmd_fill --wake
  exec 9>&-
  assert_success
  assert_output --partial 'fill --wake: promote: 1 row(s) queued on a board save'
  assert_equal "$(agent-queue list --state queued --json | jq -s length)" 1
  assert_not_called 'wt new'
  # A save during the round (the stub touches the flag in its first round) gets one more round, DISPATCH_PROMOTE_ROUNDS at most.
  rm "$AGENT_QUEUE_DIR"/queued/*.md
  export DISPATCH_LOW_WATER=2 DISPATCH_PROMOTE_ROUNDS=2
  saved_mid_round() {   # in run's subshell, so the stub leaves the real top_up_fill to the rest of the test
    top_up_fill() { echo round >> "$BATS_TEST_TMPDIR/rounds"; [ -e "$BATS_TEST_TMPDIR/saved" ] || { : > "$BATS_TEST_TMPDIR/saved"; touch -d '+1 min' "$DISPATCH_PROMOTE_WAKE"; }; }
    cmd_fill --wake
  }
  run saved_mid_round
  assert_equal "$(wc -l < "$BATS_TEST_TMPDIR/rounds")" 2
  # NEGATIVE CONTROL: another promote holds .promote, so this one queues nothing.
  exec 8>"$DIR/.promote"; flock -n 8
  run cmd_fill --wake
  exec 8>&-
  assert_output --partial 'fill --wake: promote: another promote is running'
  assert_equal "$(queued_slugs)" ''
  # NEGATIVE CONTROL: promote held, a save queues nothing.
  hold_stages promote
  run cmd_fill --wake
  assert_output --partial 'fill --wake: promote: promote is held'
  assert_equal "$(queued_slugs)" ''
}

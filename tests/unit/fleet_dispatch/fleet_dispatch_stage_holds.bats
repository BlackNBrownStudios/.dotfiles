#!/usr/bin/env bats
# fleet-dispatch, the stage switches: each stage of the pipeline (the factory definition's, the fixture under
# tests/fixtures/factory) has one agent-hold resource, read through stage_held (.local/lib/stage-hold.sh).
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

queued_slugs() { agent-queue list --state queued,held --json | jq -r .slug | sort | paste -sd' '; }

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
  DRY=0 JUDGE_RC='' fill_day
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

# 2026-12-01: the board -> queue move ran only under the dispatch hold, so a closed gate or a full fleet left rows on the board (the human: block none).
@test "promote_ready promotes every row the board offers with no hold and under the dispatch hold, and starts nothing; with promote held it queues nothing" {
  setup_rows
  DRY=0 JUDGE_RC='' run promote_ready
  assert_success
  assert_equal "$(queued_slugs)" 'ga-1 ga-2'
  assert_not_called 'wt new'
  # Under the dispatch hold it promotes again: that hold stops starts, never the queue. The rows go back on the board.
  rm "$AGENT_QUEUE_DIR"/queued/*.md
  : > "$NOTES_FIXTURE/rows.game.agent"; a_ready_row ga-1; a_ready_row ga-2
  hold_stages dispatch
  DRY=0 JUDGE_RC='' run promote_ready
  assert_equal "$(queued_slugs)" 'ga-1 ga-2'
  assert_not_called 'wt new'
  # NEGATIVE CONTROL: promote held too, nothing is queued.
  rm "$AGENT_QUEUE_DIR"/queued/*.md
  : > "$NOTES_FIXTURE/rows.game.agent"; a_ready_row ga-1; a_ready_row ga-2
  hold_stages dispatch promote
  DRY=0 JUDGE_RC='' run promote_ready
  assert_output --partial 'fill: promote is held'
  assert_equal "$(queued_slugs)" ''
}

# 2026-12-04: the promote after the pass walked the whole board again after the pass's fill had taken every row it offered, about 20s a pass for none (ar-7459).
@test "promote_ready: after the pass's own fill, it does not walk the board again; a dry one does not count" {
  setup_rows
  DRY=0 JUDGE_RC='' FILL_DRAINED=1 run promote_ready
  assert_success
  assert_output --partial "promote: this pass's fill took every row the board offers"
  assert_equal "$(queued_slugs)" ''
  # What sets it: a real fill.
  DRY=0 JUDGE_RC='' fill_day
  [ "$FILL_DRAINED" = 1 ] || fail "a fill did not say so"
  # A dry fill never sets it.
  DRY=1 JUDGE_RC='' fill_day
  [ -z "$FILL_DRAINED" ] || fail "a dry fill read as a full one"
}

# ar-10975: a failed read counted as a queued row, and a failed walk as a board with no row to take.
@test "fill: a fill queues every ready row and counts each" {
  setup_rows
  DRY=0 JUDGE_RC='' run fill_day
  assert_success
  assert_equal "$(queued_slugs)" 'ga-1 ga-2'
}

@test "fill: a failed walk fails the fill by name and never counts as the board drained" {
  setup_rows
  echo 'not json' > "$SANDBOX/bad-kinds.json"   # a kind registry that does not parse fails every walk
  DISPATCH_KINDS="$SANDBOX/bad-kinds.json" DRY=0 JUDGE_RC='' run promote_ready
  assert_failure 1
  assert_equal "$(queued_slugs)" ''
  DISPATCH_KINDS="$SANDBOX/bad-kinds.json" run cmd_fill --wake
  assert_failure 1
  assert_output --partial 'promote: 0 row(s) queued, but could not judge the new rows (the open rows could not all be read: agentctl logs fleet-dispatch)'
  DISPATCH_KINDS="$SANDBOX/bad-kinds.json" run cmd_fill --dry-run
  assert_failure 1
  assert_output --partial 'the open rows could not all be read'
  refute_output --partial 'no open row to promote'
}

@test "fill: picks that could not be read fail the fill and leave the board undrained; a failed judge fails it too, and the judged picks are still queued" {
  setup_rows
  filled() { fill_day; echo "rc=$? filled=$FILLED drained=[$FILL_DRAINED]"; }
  # The judge's read answers and the picks' read fails: the pass walks the board again.
  picks_unread() { settings_unread; filled; }
  DRY=0 JUDGE_RC='' run picks_unread
  assert_line 'rc=1 filled=0 drained=[]'
  assert_output --partial 'fill: the open rows could not all be read'
  assert_equal "$(queued_slugs)" ''
  # The judge fails on a row no verdict covers: the fill fails, and the picks are still queued.
  row game agent ga-9 "- [ ] fix(game): the bots miss <!-- id:ga-9 -->"
  stub judge-stub 'echo "rate limited" >&2; exit 7'
  DRY=0 JUDGE_RC='' run filled
  assert_line 'rc=1 filled=2 drained=[1]'
  assert_equal "$(queued_slugs)" 'ga-1 ga-2'
}

@test "fill: a promote that cannot read its rules fails the fill and counts no row; a refusal does not fail it" {
  setup_rows
  filled() { fill_day; echo "rc=$? filled=$FILLED drained=[$FILL_DRAINED]"; }
  echo '{}' > "$SANDBOX/no-tier3.json"
  DISPATCH_CLEANUP_NOT='' DISPATCH_CLASSES="$SANDBOX/no-tier3.json" DRY=0 JUDGE_RC='' run filled
  assert_line 'rc=1 filled=0 drained=[]'
  assert_output --partial 'tier3 cleanup_not is not set'
  assert_equal "$(queued_slugs)" ''
  # The queue refuses each add: every read was made, so the board is drained and the fill is no failure.
  stub agent-queue "[ \"\$1\" != add ] || { echo refused >&2; exit 1; }; exec '$REPO_ROOT/.local/bin/agent-queue' \"\$@\""
  DRY=0 JUDGE_RC='' run filled
  assert_line 'rc=0 filled=0 drained=[1]'
  # NEGATIVE CONTROL: the queue takes them again, and both rows are queued.
  stub agent-queue "exec '$REPO_ROOT/.local/bin/agent-queue' \"\$@\""
  assert_equal "$(queued_slugs)" ''
  DRY=0 JUDGE_RC='' run filled
  assert_line 'rc=0 filled=2 drained=[1]'
  assert_equal "$(queued_slugs)" 'ga-1 ga-2'
}

@test "stopped: each held stage is one line naming who, why and how it clears; --json leaves them out; none held prints none" {
  hold_stages promote land
  run "$REPO_ROOT/.local/bin/fleet-dispatch" stopped
  assert_success
  assert_line 'Promote held since 2026-12-01T09:00:00Z by human: board audit. Clears with kblab hold release promote.'
  assert_line 'Land held since 2026-12-01T09:00:00Z by human: board audit. Clears with kblab hold release land.'
  refute_line --partial 'Intake held'
  # --json is the pass's line alone: Home shows each hold already.
  run "$REPO_ROOT/.local/bin/fleet-dispatch" stopped --json
  assert_success
  refute_output --partial 'Promote held'
  # A pipeline that cannot be read holds every stage, and says why.
  AGENT_FACTORY_DIR="$SANDBOX/missing" run "$REPO_ROOT/.local/bin/fleet-dispatch" stopped
  assert_output --partial 'names no hold for it, so its switch cannot be read. Clears once its switch can be read.'
  # NEGATIVE CONTROL: nothing held, nothing printed.
  stub agent-hold 'exit 0'
  run "$REPO_ROOT/.local/bin/fleet-dispatch" stopped
  assert_success
  assert_output ''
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
  # route's moves and the Inbox plans are store ops (routerows.rs, inboxplan.rs): stand in for those two
  local route_rc=0
  dispatch_store() {
    case "$1" in
      route-rows) echo "route_rows ${*:2}" >> "$calls"; return "$route_rc" ;;
      inbox-plan-items) echo inbox_plan_items >> "$calls" ;;
      *) "$SPLIT_BIN/fleet-dispatch" store "$@" ;;
    esac
  }
  routed_record() { echo routed_record >> "$calls"; }
  hold_stages
  : > "$calls"
  run exits_pass
  assert_success
  assert_equal "$(cat "$calls")" "row_state_write --no-record"$'\n'"route_rows --file $ROW_STATE"$'\ninbox_plan_items\nrouted_record'
  # route's rc is the pass's, and the pass still records
  route_rc=1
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
@test "fill --wake promotes on a board save outside the pass lock and reports WORKED; a save mid-run gets one more round; promote held or another promote running queues nothing" {
  setup_rows
  export DISPATCH_PROMOTE_WAKE="$BATS_TEST_TMPDIR/board.changed"
  : > "$DISPATCH_PROMOTE_WAKE"
  mkdir -p "$DIR"; exec 9>"$DIR/.lock"; flock -n 9   # a pass holds its lock: the wake does not wait on it
  run cmd_fill --wake
  exec 9>&-
  assert_success
  assert_output --partial 'fill --wake: promote: 2 row(s) queued on a board save'
  assert_equal "$(queued_slugs)" 'ga-1 ga-2'
  assert_not_called 'wt new'
  # A save during the round (the first queue write saves a third row) gets one more round, DISPATCH_PROMOTE_ROUNDS at most.
  printf -v ga3 '%s\t%s' ga-3 "- [ ] fix(game): wire the keys ga-3 $T #rbw/infra/x <!-- id:ga-3 -->"
  export ga3
  stub agent-queue "[ \"\$1\" != add ] || [ -e \"$BATS_TEST_TMPDIR/saved\" ] || { : > \"$BATS_TEST_TMPDIR/saved\"; printf '%s\\n' \"\$ga3\" >> \"$NOTES_FIXTURE/rows.game.agent\"; touch -d '+1 min' \"$DISPATCH_PROMOTE_WAKE\"; }
exec '$REPO_ROOT/.local/bin/agent-queue' \"\$@\""
  local rounds
  for rounds in 2 1; do
    rm -f "$AGENT_QUEUE_DIR"/queued/*.md "$BATS_TEST_TMPDIR/saved"
    touch "$DISPATCH_PROMOTE_WAKE"
    : > "$NOTES_FIXTURE/rows.game.agent"; a_ready_row ga-1; a_ready_row ga-2
    DISPATCH_PROMOTE_ROUNDS=$rounds run cmd_fill --wake
    [ -e "$BATS_TEST_TMPDIR/saved" ] || fail "the stub never saw a queue write"
    # NEGATIVE CONTROL: with one round allowed, the row saved mid-round waits.
    if [ "$rounds" = 2 ]; then assert_equal "$(queued_slugs)" 'ga-1 ga-2 ga-3'; else assert_equal "$(queued_slugs)" 'ga-1 ga-2'; fi
  done
  rm "$AGENT_QUEUE_DIR"/queued/*.md
  # The rows go back on the board, so each control below has rows a save would queue.
  : > "$NOTES_FIXTURE/rows.game.agent"; a_ready_row ga-1; a_ready_row ga-2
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

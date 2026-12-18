#!/usr/bin/env bats
# A part of fleet_dispatch_reap_settle.bats (see its header): the reap steps and the starved branch of lib/held-rows.sh, which keep a held item out of the queue (ar-10197).
# shard-seconds: 30 (estimated from part3's per-test times for its after-rows test; tests/shard.sh reads it until main's table lists this file)

load 'common'


# ar-10197: on 2026-12-17, 11 queued items were held by the core-only policy and 20 more on an at: days out.
# NEGATIVE CONTROLS: an at: within a day, an item with no row, one with its own PR, a red item, an
# after-deploy step another item filed, and one whose row another live item shares stay queued.
@test "reap: a queued item held core-only or on an at: over a day out goes back to its board row; a near at:, no row, a PR, red or a filed step keeps it (ar-10197)" {
  project game beta "$SANDBOX/repos/game"
  # q <slug> <row id or -> [tags]
  q() {
    agent-queue add --project game --slug "$1" "work $1" >/dev/null
    [ "$2" = - ] || agent-queue set "$1" "row=game:$2" >/dev/null
    [ -z "${3:-}" ] || agent-queue set "$1" "tags=$3" >/dev/null
  }
  far=$(date -d '+3 days' +%Y-%m-%dT%H:00) near=$(date -d '+2 hours' +%Y-%m-%dT%H:00)
  q core gm-1
  agent-queue set core 'outside_hold=core-only: game starts core work only, and the row is not core' >/dev/null
  q later gm-2 "at:$far"
  q soon gm-3 "at:$near"
  q norow - "at:$far"
  q owned gm-4 "at:$far"
  agent-queue set owned open_pr=o/game#4 >/dev/null
  q redi gm-5 "red at:$far"
  q step gm-6 "at:$far"
  agent-queue set step from=item:core >/dev/null
  # return un-starts the row with no owner check, so a row another live item works stays (an ask-resume item on its asker's row).
  q shared gm-7 "at:$far"
  q sharer -
  agent-queue set sharer row=game:gm-7 >/dev/null || fail "the second item did not take the shared row"
  : > "$NOTES_FIXTURE/calls.log"
  run cmd_reap
  assert_success
  grep -q 'reap: held item core returned to its board row (core-only: game starts core work only)' "$FLEET_DISPATCH_JOURNAL" || fail "no journal line for the core-only return"
  grep -q "reap: held item later returned to its board row (held until $far)" "$FLEET_DISPATCH_JOURNAL" || fail "no journal line for the at: return"
  grep -q "tag --add at/.* gm-2" "$NOTES_FIXTURE/calls.log" || fail "the at: row was not gated #at/"
  for s in core later; do assert_equal "$(qfield "$(ls "$AGENT_QUEUE_DIR"/done/*/*-"$s".md)" end_reason)" returned; done
  for s in soon norow owned redi step shared; do [ -n "$(qitem queued "$s")" ] || fail "$s left the queue"; done
}

# ar-10197: on 2026-12-17 five of 13 waiting items had asked over a week before, each holding a session.
# NEGATIVE CONTROLS: a fresh ask, an item the human started (no origin), one with a PR and one with only an
# open_pr: (row_carries reads pr: alone) stay open.
@test "reap: a waiting item whose ask is over 48h old goes back to its row gated #ask/; a fresh ask, a hand-started item or a PR keeps it (ar-10197)" {
  project game beta "$SANDBOX/repos/game"
  # Each runs on a live session, so only the ask's age moves one (a gone session settles by its own path).
  echo game-agent-1 > "$NOTES_FIXTURE/tmux.sessions.lab"
  # w <slug> <row id> <origin or ''> -> posts its ask and prints the id
  w() {
    started_item "$1" lab:game-agent-1 "$3" '' human waiting
    agent-queue set "$1" "row=game:$2" >/dev/null
    agent-ask post --project game --task "$1" --options 'a=go|b=stop' "which way for $1?"
  }
  old=$(w aged gm-20 run) fresh=$(w newer gm-21 run) mine=$(w hand gm-22 '') prd=$(w withpr gm-23 run) opr=$(w withopen gm-24 run)
  agent-queue set withpr pr=o/game#9 >/dev/null
  agent-queue set withopen open_pr=o/game#10 >/dev/null
  for id in "$old" "$mine" "$prd" "$opr"; do sed -i 's/^created: .*/created: 2026-11-01T10:00:00-0800/' "$HOME"/.agent/asks/*/"$id".md; done
  : > "$NOTES_FIXTURE/calls.log"
  run cmd_reap
  assert_success
  grep -q "reap: waiting item aged returned to its board row behind ask $old, its session closed" "$FLEET_DISPATCH_JOURNAL" || fail "no journal line for the aged ask"
  grep -q "tag --add ask/$old.* gm-20" "$NOTES_FIXTURE/calls.log" || fail "the row was not gated #ask/"
  assert_equal "$(qfield "$(ls "$AGENT_QUEUE_DIR"/done/*/*-aged.md)" end_reason)" returned
  # Their live session reads them back to running/ (reap_sessions); none was returned.
  for s in newer hand withpr withopen; do [ -z "$(ls "$AGENT_QUEUE_DIR"/done/*/*-"$s".md 2>/dev/null)" ] || fail "$s was returned"; done
}

# ar-10197: the queue holds only work that can start now, so starved trips on a held item a row could carry.
@test "starved: a queued item with a row held over the window trips the held branch; a near at:, a wait on a PR or no row does not (ar-10197)" {
  project game beta "$SANDBOX/repos/game"
  q() {
    agent-queue add --project game --slug "$1" "work $1" >/dev/null
    [ "$2" = - ] || agent-queue set "$1" "row=game:$2" >/dev/null
    [ -z "${3:-}" ] || agent-queue set "$1" "tags=$3" >/dev/null
    sed -i 's/^queued: .*/queued: 2026-11-01T10:00:00Z/' "$(qitem queued "$1")"
  }
  q soon gm-3 "at:$(date -d '+2 hours' +%Y-%m-%dT%H:00)"
  q norow - "at:2099-01-01T09:00"
  q base gm-4
  agent-queue set base open_pr=o/game#4 >/dev/null
  q stacked gm-5
  agent-queue set stacked after=base >/dev/null
  # An item with a PR waits queued on its pending ask by design (ar-10131): no reap step moves it, so it is no trip.
  ask=$(agent-ask post --project game --task asked --options 'a=go|b=stop' "which way for asked?")
  q asked gm-6 "ask:$ask=a+b"
  agent-queue set asked open_pr=o/game#6 >/dev/null
  cut=$(date +%s)
  run held_queued "$cut"
  assert_success
  assert_output ''
  q later gm-2 "at:2099-01-01T09:00"
  run held_queued "$cut"
  assert_output 'later (at:2099-01-01T09:00, queued 2026-11-01T10:00:00Z)'
  # One whose row can carry the ask is what reap_ask_held returns, so it trips once over the window.
  agent-queue set asked open_pr= >/dev/null
  run held_queued "$cut"
  assert_output --partial "asked (ask:$ask=a+b (pending)"
  starve_marks="$SANDBOX/marks"; : > "$starve_marks"
  run starved_side ''
  assert_failure
  assert_output --partial '  later (at:2099-01-01T09:00'
  grep -qx held "$starve_marks" || fail "the held branch was not marked"
  run starve_reason "$starve_marks"
  assert_output --partial 'queue items held over'
}

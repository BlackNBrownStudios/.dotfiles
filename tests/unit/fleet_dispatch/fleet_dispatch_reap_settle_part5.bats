#!/usr/bin/env bats
# A part of fleet_dispatch_reap_settle.bats (see its header): the reap steps and the starved branch of dispatch/heldrows.rs, which keep a held item out of the queue (ar-10197), and settle_queued_merged, which closes a held item whose PR merged (ar-10522).

load 'common'


# ar-10197: on 2026-12-17, 20 queued items were held on an at: days out.
# An item with its own PR returns too: the PR stays on its returned item (ar-11992).
# An at: hours away returns as well (hc-2407, ar-12064). NEGATIVE CONTROLS: an item with no row a machine filer
# files again when due (a hand add with none gets one filed, ar-12084), a red item, and one whose row another live
# item shares stay queued.
@test "reap: a queued item held on an at: goes back to its board row, however near; an item with a PR, one another item filed or a red returns too; no row or a validate keeps it (ar-10197, ar-12145, ar-12801)" {
  project game beta "$SANDBOX/repos/game"
  # q <slug> <row id or -> [tags]
  q() {
    agent-queue add --project game --slug "$1" "work $1" >/dev/null
    [ "$2" = - ] || agent-queue set "$1" "row=game:$2" >/dev/null
    [ -z "${3:-}" ] || agent-queue set "$1" "tags=$3" >/dev/null
  }
  far=$(date -d '+3 days' +%Y-%m-%dT%H:00) near=$(date -d '+2 hours' +%Y-%m-%dT%H:00)
  fat=at/$(date -d '+3 days' +%Y-%m-%d/%H00) nat=at/$(date -d '+2 hours' +%Y-%m-%d/%H00)
  q later gm-2 "$fat"
  q soon gm-3 "$nat"
  q norow - "$fat"
  agent-queue set norow from=auto:plans >/dev/null
  q owned gm-4 "$fat"
  agent-queue set owned open_pr=o/game#4 >/dev/null
  q redi gm-5 "red $fat"
  q vali gm-8 "validate $fat"
  q step gm-6 "$fat"
  agent-queue set step from=item:later >/dev/null
  # return un-starts the row with no owner check, so a row another live item works stays (an ask-resume item on its asker's row).
  q shared gm-7 "$fat"
  q sharer -
  agent-queue set sharer row=game:gm-7 >/dev/null || fail "the second item did not take the shared row"
  : > "$NOTES_FIXTURE/calls.log"
  run cmd_reap
  assert_success
  grep -q "reap: held item later returned to its board row (held until $far)" "$FLEET_DISPATCH_JOURNAL" || fail "no journal line for the at: return"
  grep -q "tag --add at/.* gm-2" "$NOTES_FIXTURE/calls.log" || fail "the at: row was not gated #at/"
  # by their absence first: the fail-before check reads a missing done file as a missing piece
  for s in later soon owned step redi; do [ -z "$(qitem queued "$s")" ] || fail "$s stayed in the queue"; done
  for s in later soon owned step redi; do assert_equal "$(qfield "$(ls "$AGENT_QUEUE_DIR"/done/*/*-"$s".md)" end_reason)" returned; done
  for s in norow vali shared; do [ -n "$(qitem queued "$s")" ] || fail "$s left the queue"; done
}


# ar-12084: db-1034 sat queued after ar-12305, a board row no item had: the return carries that as the row's own
# #after/ gate (writers.rs after_gates), but the reap only knew live items with a row. NEGATIVE CONTROL: after an
# id no board row has stays queued.
@test "reap: a queued item held after an open board row no item has goes back to its row gated #after/ on it (ar-12084)" {
  project game beta "$SANDBOX/repos/game"
  row game agent gm-9 '- [ ] the ninth part <!-- id:gm-9 -->'
  row game agent gm-3 '- [/] the third part <!-- id:gm-3 -->'
  agent-queue add --project game --slug onrow "work onrow" >/dev/null
  agent-queue set onrow row=game:gm-3 after=gm-9 >/dev/null
  agent-queue add --project game --slug lone "work lone" >/dev/null
  agent-queue add --project game --slug onlone "work onlone" >/dev/null
  agent-queue set onlone after=lone >/dev/null
  : > "$NOTES_FIXTURE/calls.log"
  run cmd_reap
  assert_success
  assert_called 'tag --add after/gm-9 gm-3'
  assert_equal "$(qfield "$(ls "$AGENT_QUEUE_DIR"/done/*/*-onrow.md)" end_reason)" returned
  [ -n "$(qitem queued onlone)" ] || fail "onlone left the queue"
}

# ar-10197: the queue holds only work that can start now, so starved trips on a held item a row could carry.
@test "starved: a queued item with a row held over the window trips the held branch, and so does one with no row, since no step moves it (ar-10197, ar-12146)" {
  project game beta "$SANDBOX/repos/game"
  q() {
    agent-queue add --project game --slug "$1" "work $1" >/dev/null
    [ "$2" = - ] || agent-queue set "$1" "row=game:$2" >/dev/null
    [ -z "${3:-}" ] || agent-queue set "$1" "tags=$3" >/dev/null
    sed -i 's/^queued: .*/queued: 2026-11-01T10:00:00Z/' "$(qitem queued "$1")"
  }
  q norow - "at/2099-01-01/0900"
  q base gm-4
  agent-queue set base open_pr=o/game#4 >/dev/null
  q stacked gm-5
  agent-queue set stacked after=base >/dev/null
  cut=$(date +%s)
  # One stacked after an item with an open PR is held like any other: its row's #after/ gate waits on that row (ar-12145).
  run dispatch_store held-queued --cut "$cut"
  assert_success
  assert_line 'stacked (after base, queued 2026-11-01T10:00:00Z)'
  assert_line 'norow (at/2099-01-01/0900, queued 2026-11-01T10:00:00Z)'
  q later gm-2 "at/2099-01-01/0900"
  run dispatch_store held-queued --cut "$cut"
  assert_line 'later (at/2099-01-01/0900, queued 2026-11-01T10:00:00Z)'
  # An item with a PR whose row can carry its ask is what the reap-ask-held store op returns (ar-11992), so it trips once over the window.
  ask=$(agent-ask post --project game --task asked --options 'a=go|b=stop' "which way for asked?")
  q asked gm-6 "ask/$ask/a/b"
  agent-queue set asked open_pr=o/game#6 >/dev/null
  run dispatch_store held-queued --cut "$cut"
  assert_output --partial "asked (ask/$ask/a/b (pending)"
  run starved_run
  assert_failure
  assert_line --index 0 --partial 'queue items held over'
  assert_output --partial '  later (at/2099-01-01/0900'
  assert_equal "$(jq .starve_held "$STARVED_REC")" 1
  assert_output --partial '  norow (at/2099-01-01/0900'
}


# ar-11157: validate-ar-9908-b1ba450f, stacked on Kblack0610/freelance#1, sat 139 passes over 4 days on the `checkout` gate on
# razer-laptop with no page, as any run start inside the window read healthy. NEGATIVE CONTROL: a stamp 59 minutes old does not trip.
@test "starved: an item held on checkout over the window trips with its repo named, even while other items start (ar-11157)" {
  project game beta "$SANDBOX/repos/nogame"
  rm -rf "$SANDBOX/repos/nogame"
  agent-queue add --project game --slug held1 --priority low "work held1" >/dev/null
  dispatch_event started game "other work" --item other --why "origin=run"
  mkdir -p "${ITEM_SKIPS%/*}"
  printf 'held1\tcheckout\t%s\n' "$(( $(date +%s) - 61 * 60 ))" > "$ITEM_SKIPS"
  run starved_run
  assert_failure
  assert_line --index 0 --partial 'queue items held over 60 min for a missing checkout'
  assert_output --partial "  held1 (held since "
  assert_output --partial "this machine has no checkout of $SANDBOX/repos/nogame)"
  assert_equal "$(jq .starve_checkout "$STARVED_REC")" 1
  printf 'held1\tcheckout\t%s\n' "$(( $(date +%s) - 59 * 60 ))" > "$ITEM_SKIPS"
  run starved_run
  assert_success
  assert_equal "$(jq .starve_checkout "$STARVED_REC")" 0
}

# ucp-4534: requeued to land unity-core-playground#3821 (open_pr: and pr:), then held queued by a start gate, it sat 6 days
# after the PR merged, since the reap read the PR of no queued item (ar-10522). NEGATIVE CONTROLS: an open PR, a split
# whose second PR is still open, a partial item and a job stay queued with no merged: recorded.
@test "reap: a queued item held by a start gate whose PR merged goes to one headless agent-land, which records the merge; an open PR, a split, a partial or a job waits (ucp-4534, ar-10522, ar-12298)" {
  pr_item MERGED
  stub systemctl 'echo "systemctl $*" >> "$NOTES_FIXTURE/calls.log"; false'
  echo 0 > "$NOTES_FIXTURE/land-unit.rc"
  q="$AGENT_QUEUE_DIR/queued"; mkdir -p "$q"
  mv "$AGENT_QUEUE_DIR"/running/*-fix-crash.md "$q/"
  sed -i '/^session: /d; /^started: /d; /^queued: /a open_pr: o/game#12\npr_owner: land\noutside_hold: cluster fleet-shepherd infra' "$q"/*-fix-crash.md
  # w <slug> <header line>... -- a queued item with those header lines.
  w() { local s=$1; shift; queued_item "$s" high 2026-12-11T14:59:05Z; for h in "$@"; do sed -i "/^queued: /a $h" "$q"/*-"$s".md; done; }
  w opn 'open_pr: o/game#7'
  w split 'pr: o/game#12' 'open_pr: o/game#7'
  w part 'pr: o/game#12' 'partial: yes'
  w job 'pr: o/game#12'
  sed -i 's/^mode: oneshot$/mode: job/' "$q"/*-job.md
  printf 'MERGED %s\n' "$OID" > "$NOTES_FIXTURE/pr.12"; printf 'OPEN -\n' > "$NOTES_FIXTURE/pr.7"
  gh_script 'printf "gh %s\n" "$*" >> "$NOTES_FIXTURE/calls.log"; cat "$NOTES_FIXTURE/pr.$3"'
  run cmd_reap
  assert_success
  # agent-land's finish records the merge, files its After deploy: steps and closes the item; a bare close here skipped them.
  grep -q '^systemd-run --user --unit fleet-land-fix-crash .*agent-land 12 --repo o/game --item fix-crash$' "$NOTES_FIXTURE/calls.log" || fail "no headless agent-land for fix-crash"
  f=$(qitem queued fix-crash) && [ -n "$f" ] || fail "fix-crash left the queue before agent-land recorded it"
  assert_equal "$(qfield "$f" headless_land | cut -d' ' -f1)|$(qfield "$f" merged)" "$OID|"
  for s in opn split part job; do
    [ -n "$(qitem queued "$s")" ] || fail "$s left the queue"
    [ -z "$(qfield "$(qitem queued "$s")" merged)" ] || fail "$s recorded merged:"
  done
  # A second pass starts no second agent-land on the same merge.
  run cmd_reap
  assert_success
  assert_equal "$(grep -c '^systemd-run --user --unit fleet-land-' "$NOTES_FIXTURE/calls.log")" 1
}

# #6372 and #6632 left main's merge queue after their lander sessions ended, dispatch closed both items itself, and
# both plan boxes stayed open (ar-10505). Both of its closes tick: a gone session's (settle_item), and a queued item's
# (store start-merged), whose plan its task brief alone names, so that plan's rows: close must find it too. A queued
# item's close is now its headless agent-land's (ar-12298), whose finish closes it with the same move.
@test "reap: an item dispatch closes on its merged PR ticks its plan's phase box and closes a finished plan's row (ar-10505)" {
  pr_item MERGED
  stub systemctl 'echo "systemctl $*" >> "$NOTES_FIXTURE/calls.log"; false'
  echo 0 > "$NOTES_FIXTURE/land-unit.rc"
  q="$AGENT_QUEUE_DIR/queued"; mkdir -p "$q"
  plan="$SANDBOX/tick-plan.md" brief="$SANDBOX/brief-plan.md"
  printf '# p\n\n## Phases\n\n- [ ] P1 one\n- [ ] P2 two\n' > "$plan"
  printf '# b\n\nrows: gm-9\n\n## Phases\n\n- [x] P1 one\n- [ ] P2 two\n' > "$brief"
  printf 'gm-9\t- [ ] chore(x): the plan row <!-- id:gm-9 -->\n' >> "$NOTES_FIXTURE/rows.game.agent"
  agent-queue set fix-crash plan="$plan" phases=1 >/dev/null
  queued_item held high 2026-12-11T14:59:05Z
  sed -i "/^queued: /a pr: o/game#12" "$q"/*-held.md
  sed -i "\$a Phase 2 of the plan $brief: two." "$q"/*-held.md
  run cmd_reap
  assert_success
  run cat "$plan"
  assert_line '- [x] P1 one (o/game#12)'
  assert_line '- [ ] P2 two'
  grep -q '^systemd-run --user --unit fleet-land-held .*agent-land 12 --repo o/game --item held$' "$NOTES_FIXTURE/calls.log" || fail "no headless agent-land for the queued item"
  # agent-land's finish: the merge recorded on the item, then its move to done.
  agent-queue set held pr=o/game#12 "merged=$OID" >/dev/null
  agent-queue move held done --status ok >/dev/null
  run cat "$brief"
  assert_line '- [x] P2 two (o/game#12)'
  grep -qF 'done gm-9 --proof pr:o/game#12' "$NOTES_FIXTURE/calls.log" || fail "the finished plan's row did not close"
}

@test "reap: a PR GitHub merged with no session ticks the plan its item never named, the one kept under the item's name (ar-11443)" {
  local plan="$HOME/.agent/plans/_live/fix-crash.md"
  pr_item MERGED
  mkdir -p "${plan%/*}"
  printf '# p\n\n## Phases\n\n- [ ] the crash is fixed\n' > "$plan"
  run cmd_reap
  assert_success
  assert_equal "$(agent-queue show fix-crash --json | jq -r '[.state, .status] | join("|")')" 'done|ok'
  run cat "$plan"
  assert_line '- [x] the crash is fixed (o/game#12)'
}

# 2026-12-24: a pause ended 51 sessions, and their items read Running for 12 hours; a reap then would have closed each
# one failed, a stop the human chose counted as a failed try (ar-11644).
@test "reap under a pause requeues an item whose session ended with no PR, tries unchanged; a live one stays; no pause fails it (ar-11644)" {
  project game beta "$SANDBOX/repos/game"
  started_item paused-gone lab:game-agent-1
  started_item paused-live lab:game-agent-2
  sed -i '/^mode:/a takeover_tries: 1' "$(qitem running paused-gone)"
  printf 'game-agent-2\n' > "$NOTES_FIXTURE/tmux.sessions.lab"
  stub agent-hold '[ "$2" = runners ] || exit 0; echo "held: runners since 2026-12-24T08:00:00-0800 by human: pause"; exit 1'
  run cmd_reap
  assert_success
  assert_output --partial 'requeued queue item paused-gone (game-agent-1 ended: the fleet is paused (runners since 2026-12-24T08:00:00-0800 by human: pause))'
  f=$(qitem queued paused-gone)
  [ -n "$f" ] || fail "the paused item did not go back to the queue: $(ls -R "$AGENT_QUEUE_DIR")"
  assert_equal "$(qfield "$f" takeover_tries)" 1
  assert_equal "$(qfield "$f" requeue_cause)" paused
  [ -n "$(qitem running paused-live)" ] || fail "an item on a live session left running"
  # The dispatch hold is a pause too.
  started_item dispatch-gone lab:game-agent-3
  stub agent-hold '[ "$2" = dispatch ] || exit 0; echo "held: dispatch since 2026-12-24T08:00:00-0800 by human: pause"; exit 1'
  run cmd_reap
  assert_success
  [ -n "$(qitem queued dispatch-gone)" ] || fail "an item ended under the dispatch hold did not go back to the queue"
  # Negative control: with no hold, an ended item with no PR fails as before.
  started_item free-gone lab:game-agent-4
  stub agent-hold 'exit 0'
  run cmd_reap
  assert_success
  assert_output --partial 'failed queue item free-gone (game-agent-4 ended without closing it, end_reason stopped)'
}

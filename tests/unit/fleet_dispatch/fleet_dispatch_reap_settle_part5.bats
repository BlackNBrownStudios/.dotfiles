#!/usr/bin/env bats
# A part of fleet_dispatch_reap_settle.bats (see its header): the reap steps and the starved branch of lib/held-rows.sh, which keep a held item out of the queue (ar-10197), and settle_queued_merged, which closes a held item whose PR merged (ar-10522).
# shard-seconds: 40 (estimated from part3's per-test times for its after-rows test, plus one reap test for ar-10522; tests/shard.sh reads it until main's table lists this file)

load 'common'


# ar-10197: on 2026-12-17, 20 queued items were held on an at: days out.
# NEGATIVE CONTROLS: an at: within a day, an item with no row, one with its own PR, a red item, an
# after-deploy step another item filed, and one whose row another live item shares stay queued.
@test "reap: a queued item held on an at: over a day out goes back to its board row; a near at:, no row, a PR, red or a filed step keeps it (ar-10197)" {
  project game beta "$SANDBOX/repos/game"
  # q <slug> <row id or -> [tags]
  q() {
    agent-queue add --project game --slug "$1" "work $1" >/dev/null
    [ "$2" = - ] || agent-queue set "$1" "row=game:$2" >/dev/null
    [ -z "${3:-}" ] || agent-queue set "$1" "tags=$3" >/dev/null
  }
  far=$(date -d '+3 days' +%Y-%m-%dT%H:00) near=$(date -d '+2 hours' +%Y-%m-%dT%H:00)
  q later gm-2 "at:$far"
  q soon gm-3 "at:$near"
  q norow - "at:$far"
  q owned gm-4 "at:$far"
  agent-queue set owned open_pr=o/game#4 >/dev/null
  q redi gm-5 "red at:$far"
  q step gm-6 "at:$far"
  agent-queue set step from=item:later >/dev/null
  # return un-starts the row with no owner check, so a row another live item works stays (an ask-resume item on its asker's row).
  q shared gm-7 "at:$far"
  q sharer -
  agent-queue set sharer row=game:gm-7 >/dev/null || fail "the second item did not take the shared row"
  : > "$NOTES_FIXTURE/calls.log"
  run cmd_reap
  assert_success
  grep -q "reap: held item later returned to its board row (held until $far)" "$FLEET_DISPATCH_JOURNAL" || fail "no journal line for the at: return"
  grep -q "tag --add at/.* gm-2" "$NOTES_FIXTURE/calls.log" || fail "the at: row was not gated #at/"
  for s in later; do assert_equal "$(qfield "$(ls "$AGENT_QUEUE_DIR"/done/*/*-"$s".md)" end_reason)" returned; done
  for s in soon norow owned redi step shared; do [ -n "$(qitem queued "$s")" ] || fail "$s left the queue"; done
}


# ar-10554: two writers still left a held item in queued/ after add: auto:plans' phase item held `takes <row>, whose gate
# ... waits` (its hold has no `after <slugs>` form, so deps read null), and a session requeue held `rbw:<f>/<n> (not in rbw yet)`.
# The reap's selection is HELD_JQ, so the case reads it on the hold strings agent-queue prints (hold.rs taken_wait, rbw_pending).
# A gate that never clears on the item's own row goes back too, where the board's dead-gate steps reach it (ar-11125).
# NEGATIVE CONTROLS: a gate that never clears on another row, one that cannot be read, an rbw listing that could not be
# read, no row, a PR or unmerged work of its own, and a row another item shares stay queued.
@test "reap: held-rows selects a takes-gate hold and an rbw entry not yet added, and no other hold (ar-10554)" {
  items=$(jq -nc '
    def it($s; $hold; $o): {slug: $s, state: "queued", row: "ar:\($s)", tags: "needs:cluster", from: "auto:plans", hold: $hold} + $o;
    [ it("takes"; "takes ar-1, whose gate #after/ar-2 waits: after ar-2 (open)"; {}),
      it("rbw"; "rbw:infra/hetzner_forge_s3 (not in rbw yet)"; {from: "board:ar:rbw"}),
      it("dead"; "takes ar-3, whose gate #after/ar-4 never clears: after ar-4: that row was dropped"; {}),
      it("ar-8"; "takes ar-8, whose gate #after/ar-9 never clears: after ar-9: that row was dropped"; {}),
      it("salvaged"; "takes salvaged, whose gate #after/ar-7 waits: after ar-7 (open)"; {salvage: "agent-1-x"}),
      it("branched"; "takes branched, whose gate #after/ar-7 waits: after ar-7 (open)"; {branch: "agent-2-x"}),
      it("unread"; "takes ar-5, whose gates cannot be read (notes board --json failed)"; {}),
      it("locked"; "rbw:infra/k (rbw locked or missing)"; {}),
      it("norow"; "takes ar-6, whose gate #after/ar-7 waits: after ar-7 (open)"; {row: ""}),
      it("owned"; "rbw:infra/k (not in rbw yet)"; {open_pr: "o/r#4"}),
      it("shared"; "rbw:infra/k (not in rbw yet)"; {row: "ar:sh"}),
      it("sharer"; ""; {row: "ar:sh"}) ] | .[]')
  run jq -rs --argjson h "$HELD_AT_NEAR_H" "$HELD_JQ"'
    gates as $g | shared as $sh | map(select(.state == "queued")) as $q
    | $q[] | select(returnable($g; $sh)) | [.slug, returnable_why] | @tsv' <<<"$items"
  assert_success
  assert_line "takes	takes ar-1, whose gate #after/ar-2 waits: after ar-2 (open)"
  assert_line "rbw	rbw:infra/hetzner_forge_s3 (not in rbw yet)"
  assert_line "ar-8	takes ar-8, whose gate #after/ar-9 never clears: after ar-9: that row was dropped"
  assert_equal "${#lines[@]}" 3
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


# ucp-4534: requeued to land unity-core-playground#3821 (open_pr: and pr:), then held queued by a start gate, it sat 6 days
# after the PR merged, since the reap read the PR of no queued item (ar-10522). NEGATIVE CONTROLS: an open PR, a split
# whose second PR is still open, a partial item and a job stay queued with no merged: recorded.
@test "reap: a queued item held by a start gate whose PR merged closes done ok with merged: and its row; an open PR, a split, a partial or a job waits (ucp-4534, ar-10522)" {
  pr_item MERGED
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
  f=$(ls "$AGENT_QUEUE_DIR"/done/*/*-fix-crash.md) || fail "the held item whose PR merged is still $(ls "$AGENT_QUEUE_DIR"/*/*-fix-crash.md)"
  assert_equal "$(qfield "$f" status)|$(qfield "$f" pr)|$(qfield "$f" merged)" "ok|o/game#12|$OID"
  assert_output --partial 'fix-crash not started: its PR o/game#12 already merged; closed done'
  assert_output --partial 'closed game: fix crash (queue item fix-crash, PR o/game#12 merged)'
  grep -qF 'start: queue item fix-crash not started: its PR o/game#12 merged; closed done' "$FLEET_DISPATCH_JOURNAL" || fail "no journal line for the close"
  for s in opn split part job; do
    [ -n "$(qitem queued "$s")" ] || fail "$s left the queue"
    [ -z "$(qfield "$(qitem queued "$s")" merged)" ] || fail "$s recorded merged:"
  done
  # A second pass closes nothing again.
  run cmd_reap
  assert_success
  refute_output --partial 'already merged; closed done'
}

# #6372 and #6632 left main's merge queue after their lander sessions ended, dispatch closed both items itself, and
# both plan boxes stayed open (ar-10505). Both of its closes tick: a gone session's (settle_item), and a queued item's
# (start_merged), whose plan its task brief alone names, so that plan's rows: close must find it too.
@test "reap: an item dispatch closes on its merged PR ticks its plan's phase box and closes a finished plan's row (ar-10505)" {
  pr_item MERGED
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
  run cat "$brief"
  assert_line '- [x] P2 two (o/game#12)'
  grep -qF 'done gm-9 --proof pr:o/game#12' "$NOTES_FIXTURE/calls.log" || fail "the finished plan's row did not close"
}

#!/usr/bin/env bats
# agent-queue the cap: an over-cap add, what an urgent add returns, the held queue, and admission of a filer and a dispatch.
# Everything lives in the sandbox HOME; tmux is the recording stub. The setup and fixtures are in common.bash beside it.
# shard-seconds: 21 (split from the old agent_queue.bats and agent_queue_part2.bats, pro rata to their measured seconds)

load 'common'

@test "the cap holds an add over it: no item, its board row left un-started with the whole brief, the hold logged" {
  story_notes
  export AGENT_QUEUE_CAP=2
  "$AQ" add --project level --slug one "feat(menu): one" >/dev/null
  "$AQ" add --project level --slug two "feat(menu): two" >/dev/null
  : > "$NOTES_FIXTURE/calls.log"
  run "$AQ" add --project level --slug three "feat(menu): three
second line of the brief
- [ ] a step"
  assert_failure 5
  assert_output --partial "held by admission, nothing was queued: 2 items can start now against a cap of 2 (human)"
  assert_output --partial "its board row lv-9 on level is left un-started"
  [ -z "$(ls "$AGENT_QUEUE_DIR"/queued/*-three.md 2>/dev/null)" ] || fail "a held add wrote an item"
  # the brief is one value of several lines, less the row's own words; notes escapes the step
  assert_called "ptask level --agent add --detail=second line of the brief"
  assert_called "- [ ] a step -- feat(menu): three #high"
  run grep -c ' ptask level --agent start ' "$NOTES_FIXTURE/calls.log"
  assert_output 0
  run jq -c '{from, slug, runnable, limit}' "$AGENT_QUEUE_DIR/admission.jsonl"
  assert_output '{"from":"human","slug":"three","runnable":2,"limit":2}'
  # A held add waits in the queue, past the cap, and takes no room while it waits.
  "$AQ" cancel one >/dev/null
  run "$AQ" add --project level --slug later --after two "feat(menu): later"
  assert_success
  assert_equal "$("$AQ" show later --json | jq -r .hold)" "after two"
  assert_equal "$("$AQ" admission --json | jq -r .runnable)" 1
  run "$AQ" add --project level --slug three "feat(menu): three"
  assert_success
}

@test "an over-cap board pull files no second row, and a short task under a different --title keeps its words" {
  story_notes
  export AGENT_QUEUE_CAP=1
  "$AQ" add --project level --slug one "feat(menu): one" >/dev/null
  : > "$NOTES_FIXTURE/calls.log"
  # Dispatch's pull of a board row: the row it came from is the row (ar-3407).
  AGENT_CALLER_FAKE='{"kind":"dispatch"}' run "$AQ" add --project level --from board:level:lv-7 --slug lv-7 "feat(menu): pulled"
  assert_failure 5
  assert_output --partial "row level:lv-7 is left un-started where it is"
  assert_line "held lv-7 -> level:lv-7"
  run grep -c ' ptask level --agent add ' "$NOTES_FIXTURE/calls.log"
  assert_output 0
  [ -z "$(ls "$AGENT_QUEUE_DIR"/*/*-lv-7.md 2>/dev/null)" ] || fail "a held add wrote an item"
  run jq -r 'select(.slug == "lv-7") | .from' "$AGENT_QUEUE_DIR/admission.jsonl"
  assert_output "board:level:lv-7"
  run "$AQ" add --project level --slug titled --title "feat(menu): the title" "the real wording of the task"
  assert_failure 5
  assert_called "--detail=the real wording of the task -- "
}

@test "an over-cap board pull (promote's --from board:) files no second row: the five check rows triage re-added each pass" {
  # ar-6187 and ar-6102, 2026-11-25: fleet-triage triage promoted each open check row at the cap; the held add filed an
  # overflow twin with the cut title on every pass, which inbox-triage then dropped as a dup of the open row.
  story_notes
  export AGENT_QUEUE_CAP=1 AGENT_CALLER_FAKE='{"kind":"dispatch"}'
  "$AQ" add --project level --slug one "feat(menu): one" >/dev/null
  : > "$NOTES_FIXTURE/calls.log"
  local n=6109 t
  for t in "check(alert): TraderLabPodUnschedulable freqtrade-league-66 firing, alertmanager-fleet tripped since 2026-11-25, expected: no fleet=fix alert, evidence: watch-companion-loop list --long alertmanager-fleet" \
    "check(alert): TraderWatchBotBlind trader-web-77fdddd486-zvcpk firing, alertmanager-fleet tripped since 2026-11-25, expected: no fleet=fix alert, evidence: watch-companion-loop list --long alertmanager-fleet" \
    "check(watch): triage-coverage tripped since 2026-11-25, expected: Every standing watch and runner has its own triage-routes line, and every runner's SKILL= names a sk, why: watch playground-gate-budget owned:hc-N is closed" \
    "check(watch): unity-runners-online tripped since 2026-11-25, expected: At least 1 self-hosted runner labelled \`unity\` is online in the org., why: unity_online=N" \
    "check(alert): HomelabCronJobFailed trader-markets-history-bars firing, alertmanager-fleet tripped since 2026-11-25, expected: no fleet=fix alert"; do
    run "$AQ" add --project level --priority high --from "board:level:lv-$n" --slug "lv-$n" --tags "red alert cause:c$n" --title "$t" -- "$t"
    assert_failure 5
    assert_output --partial "row level:lv-$n is left un-started where it is"
    n=$((n + 1))
  done
  # The next pass pulls the same row again and is held again, still filing nothing.
  run "$AQ" add --project level --priority high --from board:level:lv-6109 --slug lv-6109 --tags "red alert cause:c6109" -- "check(alert): TraderLabPodUnschedulable freqtrade-league-66 firing"
  assert_failure 5
  run grep -cE ' ptask level --agent (add|propose) ' "$NOTES_FIXTURE/calls.log"
  assert_output 0
  [ -z "$(ls "$AGENT_QUEUE_DIR"/queued/*-lv-61*.md 2>/dev/null)" ] || fail "a held board pull wrote an item"
  [ "$(jq -r 'select(.slug | startswith("lv-61")) | .slug' "$AGENT_QUEUE_DIR/admission.jsonl" | wc -l)" -eq 6 ]
  # Negative control: the same over-cap add with no board row behind it is a human's, and files its row.
  run "$AQ" add --project level --priority high --slug human-twin "check(watch): triage-coverage tripped since 2026-11-25"
  assert_failure 5
  assert_called "ptask level --agent add -- check(watch): triage-coverage tripped since 2026-11-25 #high"
}

@test "an over-cap add that is #requested files its row with --want, so it ranks first on the board" {
  story_notes
  export AGENT_QUEUE_CAP=1
  "$AQ" add --project level --slug one "feat(menu): one" >/dev/null
  : > "$NOTES_FIXTURE/calls.log"
  run "$AQ" add --project level --tags '#requested' --slug asked "feat(menu): asked"
  assert_failure 5
  assert_called "ptask level --agent add --want human -- feat(menu): asked #high"
}

@test "a project with no board gets the command to file by hand, nothing written, and a machine filer is held the same" {
  export AGENT_QUEUE_CAP=1
  "$AQ" add --project game --slug one "one" >/dev/null
  run "$AQ" add --project game --slug held "held"
  assert_failure 5
  assert_output --partial "game has no board row to file this on: notes ptask game --agent add"
  run "$AQ" add --project game --from research:costs --slug machine-b "machine b"
  assert_failure 5
  [ -z "$(ls "$AGENT_QUEUE_DIR"/queued/*-held.md "$AGENT_QUEUE_DIR"/queued/*-machine-b.md 2>/dev/null)" ] || fail "a held add wrote an item"
}

@test "at the cap an urgent or red add returns the last-ranked item that has a row, never the human's, urgent work or a chain head; with none it is held" {
  # The human, 2026-11-18: urgent must not skip the cap; it pushes out something less critical.
  "$AQ" add --project game --from shepherd --slug a "a" >/dev/null
  "$AQ" add --project game --priority low --slug h "the human's" >/dev/null
  "$AQ" add --project game --from shepherd --priority low --tags '#requested' --slug req "asked for" >/dev/null
  "$AQ" add --project game --from shepherd --priority low --slug head "chain head" >/dev/null
  legacy tail "after: head" --project game --from shepherd --priority low "chain tail"
  "$AQ" add --project game --from shepherd --priority low --slug b "b" >/dev/null
  for s in a req head b; do "$AQ" set "$s" row="game:gm-$s" >/dev/null; done
  pulled a req head b
  # tail, held on head, waits uncounted: five can start.
  export AGENT_QUEUE_CAP=5
  : > "$NOTES_FIXTURE/calls.log"
  CLAUDE_CODE_SESSION_ID=sess-9 run "$AQ" add --project game --priority urgent --slug u1 "urgent one"
  assert_success
  assert_output --partial "returned b to its board row to make room for urgent u1 under the cap of 5"
  [ "$(field "$(ls "$AGENT_QUEUE_DIR"/done/*/*-b.md)" end_reason)" = returned ]
  assert_called "ptask game --agent unstart gm-b"
  CLAUDE_CODE_SESSION_ID=sess-9 run "$AQ" add --project game --priority high --tags red --slug r1 "red one"
  assert_success
  assert_output --partial "returned a to its board row"
  # Negative controls: what is left is the human's, #requested, a chain head and urgent or red work.
  CLAUDE_CODE_SESSION_ID=sess-9 run "$AQ" add --project game --priority urgent --slug u2 "urgent two"
  assert_failure 5
  assert_output --partial "held by admission, nothing was queued: 5 items can start now against a cap of 5"
  run bash -c "'$AQ' list --state active --json | jq -r .slug | sort | paste -sd,"
  assert_output "h,head,r1,req,tail,u1"
  run "$AQ" admission --json
  assert_equal "$(jq -c '[.held_7d, .returned_7d]' <<<"$output")" '[1,2]'
  assert_equal "$(jq -c '[.day.held, .day.why.cap, .day.why.returned]' <<<"$output")" '[1,1,null]'
  run jq -r 'select(.why == "returned") | .slug' "$AGENT_QUEUE_DIR/admission.jsonl"
  assert_output "b
a"
}

@test "at the cap pull-after's pull of a row an ok close cleared returns the last-ranked item; dispatch's own pull is held" {
  # 2026-11-20 (chain-after-stuck): hc-551, ar-3027 and ar-3662 were pulled at the cap, held, and sat on
  # the backlog tier no pass takes.
  "$AQ" add --project game --from shepherd --slug a "a" >/dev/null
  "$AQ" add --project game --from shepherd --priority low --slug b "b" >/dev/null
  for s in a b; do "$AQ" set "$s" row="game:gm-$s" >/dev/null; done
  pulled a b
  export AGENT_QUEUE_CAP=2
  # Negative control: the same row from dispatch's pass is held, and nothing is returned.
  AGENT_CALLER_FAKE='{"kind":"dispatch"}' run "$AQ" add --project game --priority low --from board:game:gm-9 --slug gm-9 "feat(game): the doors"
  assert_failure 5
  refute_output --partial "returned"
  AGENT_QUEUE_PULL=after AGENT_CALLER_FAKE='{"kind":"dispatch"}' run "$AQ" add --project game --priority low --from board:game:gm-9 --slug gm-9 "feat(game): the doors"
  assert_success
  assert_output --partial "returned b to its board row to make room for low gm-9 under the cap of 2"
  run bash -c "'$AQ' list --state active --json | jq -r .slug | sort | paste -sd,"
  assert_output "a,gm-9"
  # A low pull never returns the high item a; and a sibling the same pull-after queued (AQ_ROOM_KEEP) is
  # never returned for the next, so both are held.
  AQ_ROOM_KEEP=" gm-9" AGENT_QUEUE_PULL=after AGENT_CALLER_FAKE='{"kind":"dispatch"}' run "$AQ" add --project game --priority low --from board:game:gm-8 --slug gm-8 "feat(game): the hinges"
  assert_failure 5
  refute_output --partial "returned a"
  AQ_ROOM_KEEP=" gm-9" AGENT_QUEUE_PULL=after AGENT_CALLER_FAKE='{"kind":"dispatch"}' run "$AQ" add --project game --priority high --from board:game:gm-7 --slug gm-7 "feat(game): the locks"
  assert_success
  assert_output --partial "returned a to its board row"
  AQ_ROOM_KEEP=" gm-9 gm-7" AGENT_QUEUE_PULL=after AGENT_CALLER_FAKE='{"kind":"dispatch"}' run "$AQ" add --project game --priority high --from board:game:gm-6 --slug gm-6 "feat(game): the bolts"
  assert_failure 5
  run bash -c "'$AQ' list --state active --json | jq -r .slug | sort | paste -sd,"
  assert_output "gm-7,gm-9"
}

@test "at the cap a low pull or an urgent add never returns a phase of a plan chain; the plain item goes" {
  # 2026-11-23 (ar-5357): P2 and P3 of a plan went back to their rows for low ar-4852 and urgent
  # bar-139, and the chain stopped there.
  printf '# P\n\n## Phases\n\n- [ ] one\n- [ ] two\n' > "$SANDBOX/plan.md"
  # b goes in first, so it ranks before the phases and the last-ranked item is a phase.
  "$AQ" add --project game --from shepherd --priority low --slug b "b" >/dev/null
  "$AQ" add --project game --from shepherd --priority low --slug p2 "feat(game): P2
Phase 2 of the plan $SANDBOX/plan.md: the doors." >/dev/null
  legacy p3 "plan: $SANDBOX/plan.md" --project game --from shepherd --priority low "feat(game): P3"
  for s in p2 p3 b; do "$AQ" set "$s" row="game:gm-$s" >/dev/null; done
  pulled p2 p3 b
  export AGENT_QUEUE_CAP=3
  AGENT_QUEUE_PULL=after AGENT_CALLER_FAKE='{"kind":"dispatch"}' run "$AQ" add --project game --priority low --from board:game:gm-9 --slug gm-9 "feat(game): the hinges"
  assert_success
  assert_output --partial "returned b to its board row to make room for low gm-9 under the cap of 3"
  # What is left is the two phases and gm-9, a sibling of this pull-after (AQ_ROOM_KEEP): all held.
  AQ_ROOM_KEEP=" gm-9" AGENT_QUEUE_PULL=after AGENT_CALLER_FAKE='{"kind":"dispatch"}' run "$AQ" add --project game --priority low --from board:game:gm-8 --slug gm-8 "feat(game): the locks"
  assert_failure 5
  refute_output --partial "returned p"
  CLAUDE_CODE_SESSION_ID=sess-9 run "$AQ" add --project game --priority urgent --slug u1 "urgent one"
  assert_success
  assert_output --partial "returned gm-9 to its board row"
  CLAUDE_CODE_SESSION_ID=sess-9 run "$AQ" add --project game --priority urgent --slug u2 "urgent two"
  assert_failure 5
  refute_output --partial "returned p"
  run bash -c "'$AQ' list --state active --json | jq -r .slug | sort | paste -sd,"
  assert_output "p2,p3,u1"
}

@test "at the cap an urgent or red add never returns an item with an open PR, a recorded PR, pushed work or a handoff; the plain item goes" {
  # 2026-11-25 (ar-6119): a red low add returned an item with open_pr .dotfiles#3611 and a handoff
  # to its row, and the return dropped the handoff.
  "$AQ" add --project game --from shepherd --slug a "a" >/dev/null
  legacy op "open_pr: Org/game#8" --project game --from shepherd --priority low "open pr"
  legacy rp "pr: Org/game#9" --project game --from shepherd --priority low "recorded pr"
  legacy sv "salvage: agent-7-261125-101500" --project game --from shepherd --priority low "salvaged"
  legacy ho "handoff: pushed to the branch, the tests are next" --project game --from shepherd --priority low "handed off"
  for s in a op rp sv ho; do "$AQ" set "$s" row="game:gm-$s" >/dev/null; done
  pulled a op rp sv ho
  export AGENT_QUEUE_CAP=5
  CLAUDE_CODE_SESSION_ID=sess-9 run "$AQ" add --project game --priority low --tags red --slug r1 "red one"
  assert_success
  assert_output --partial "returned a to its board row to make room for low r1 under the cap of 5"
  # Negative control: what is left is the four with a PR, pushed work or a handoff and the red add, so the next is held.
  CLAUDE_CODE_SESSION_ID=sess-9 run "$AQ" add --project game --priority urgent --slug u1 "urgent one"
  assert_failure 5
  refute_output --partial "returned"
  run bash -c "'$AQ' list --state active --json | jq -r .slug | sort | paste -sd,"
  assert_output "ho,op,r1,rp,sv"
  [ "$(field "$(ls "$AGENT_QUEUE_DIR"/queued/*-ho.md)" handoff)" = "pushed to the branch, the tests are next" ]
}

@test "make_room never returns a held item, which takes no room, moves nothing for an add the lock refuses, and never returns an item that started" {
  "$AQ" add --project game --priority low --slug h "the human's" >/dev/null
  "$AQ" add --project game --from shepherd --priority normal --slug m "m" >/dev/null
  legacy n "tags: at:23:59" --project game --from shepherd --priority low "tonight"
  "$AQ" set m row=game:gm-m >/dev/null
  "$AQ" set n row=game:gm-n >/dev/null
  pulled m n
  export AGENT_QUEUE_CAP=2
  # h and m can start; n, held to a time, waits uncounted, so it is no room to make though it ranks last.
  CLAUDE_CODE_SESSION_ID=sess-9 run "$AQ" add --project game --priority urgent --slug u1 "urgent one"
  assert_success
  assert_output --partial "returned m to its board row"
  [ -n "$(item queued n)" ]
  AGENT_QUEUE_CAP=0 "$AQ" add --project game --from shepherd --priority low --slug c "c" >/dev/null
  "$AQ" set c row=game:gm-c >/dev/null
  pulled c
  # A retry of a queued urgent add dies on the duplicate and returns nothing first.
  CLAUDE_CODE_SESSION_ID=sess-9 run "$AQ" add --project game --priority urgent --slug u1 "urgent one"
  assert_failure
  assert_output --partial "already in the queue: u1"
  refute_output --partial "returned c"
  "$AQ" move c running >/dev/null
  AQ_RETURN_QUEUED=1 run "$AQ" return c --why "make room"
  assert_failure
  assert_output --partial "c is running now, not queued: not returned"
  run jq -r 'select(.why == "returned") | .slug' "$AGENT_QUEUE_DIR/admission.jsonl"
  assert_output "m"
}

@test "at the cap a red add returns only a board pull, never a land step's after-merge item the cap exempts, though it ranks last" {
  # 2026-12-05 22:53Z (ar-6394): red ConvergenceDrift adds returned after-merge-928dc4d-2076 and two more
  # applies to their rows, the very applies that clear that alert.
  "$AQ" add --project game --from shepherd --priority normal --slug b "b" >/dev/null
  "$AQ" add --project game --from shepherd --priority low --slug am "chore(after-merge): apply ansible at master" >/dev/null
  for s in b am; do "$AQ" set "$s" row="game:gm-$s" >/dev/null; done
  # b is the board's pull, am a land step's add (inline, not `pulled`, so the test runs on the base: tests/fail-before.sh).
  sed -i 's/^from: shepherd$/from: board:game:gm-b/' "$(item queued b)"
  sed -i 's/^from: shepherd$/from: item:gm-1/' "$(item queued am)"
  export AGENT_QUEUE_CAP=2
  CLAUDE_CODE_SESSION_ID=sess-9 run "$AQ" add --project game --priority high --tags red --slug r1 "red one"
  assert_success
  assert_output --partial "returned b to its board row to make room for high r1 under the cap of 2"
  # Negative control: am, the last-ranked item, is all that is left to return, and it stays; the next red is held.
  CLAUDE_CODE_SESSION_ID=sess-9 run "$AQ" add --project game --priority high --tags red --slug r2 "red two"
  assert_failure 5
  refute_output --partial "returned am"
  run bash -c "'$AQ' list --state active --json | jq -r .slug | sort | paste -sd,"
  assert_output "am,r1"
}

@test "an urgent add over the cap returns nothing, since one return leaves it held; exactly at the cap it returns one" {
  # 2026-11-20 (ar-4026): urgent ptc-q3-bulk-lift returned ar-2860 with 65 runnable items against a cap
  # of 50. Admission then refused the add anyway (64 >= 50), so the return achieved nothing.
  "$AQ" add --project game --from shepherd --priority low --slug a "a" >/dev/null
  "$AQ" add --project game --from shepherd --priority low --slug b "b" >/dev/null
  "$AQ" add --project game --from shepherd --priority low --slug c "c" >/dev/null
  for s in a b c; do "$AQ" set "$s" row="game:gm-$s" >/dev/null; done
  pulled a b c
  export AGENT_QUEUE_CAP=2
  # 3 queued against a cap of 2: one return would leave 2, still at the cap, so nothing goes back.
  CLAUDE_CODE_SESSION_ID=sess-9 run "$AQ" add --project game --priority urgent --slug u1 "urgent one"
  assert_failure 5
  assert_output --partial "held by admission, nothing was queued: 3 items can start now against a cap of 2"
  refute_output --partial "returned"
  run bash -c "'$AQ' list --state active --json | jq -r .slug | sort | paste -sd,"
  assert_output "a,b,c"
  # At the cap (2 queued): one return leaves 1, so c goes back to its row and u1 goes in.
  "$AQ" cancel a --why "drain" >/dev/null
  CLAUDE_CODE_SESSION_ID=sess-9 run "$AQ" add --project game --priority urgent --slug u1 "urgent one"
  assert_success
  assert_output --partial "returned c to its board row to make room for urgent u1 under the cap of 2"
  run bash -c "'$AQ' list --state active --json | jq -r .slug | sort | paste -sd,"
  assert_output "b,u1"
}

@test "the cap never holds a --running, hand-started board or auto:epics verify or dispatch's canary top-up add; dispatch's own board pull and a hand-started item's promote it holds" {
  export AGENT_QUEUE_CAP=1
  "$AQ" add --project game --slug one "one" >/dev/null
  run "$AQ" add --project game --slug human "human"
  assert_failure 5
  # Urgent and red are held too when nothing can be returned: "one" is the human's.
  run "$AQ" add --project game --tags red --slug broken "broken"
  assert_failure 5
  run "$AQ" add --project game --priority urgent --slug urgent "urgent"
  assert_failure 5
  "$AQ" add --project game --running --session s1 --slug mine "mine" >/dev/null
  # The human's own start, from an interactive session with no queue item, goes past the cap.
  AGENT_CALLER_FAKE='{"kind":"human","tool":"fleet-dispatch","claude":true,"headless":false}' "$AQ" add --project game --priority low --from board:game:gm-3 --slug gm-3 "feat(game): started by hand" >/dev/null
  # The same caller with a queue item between (a one-shot the human started) is a capped pull (ar-5767).
  run env AGENT_CALLER_FAKE='{"kind":"human","tool":"fleet-dispatch","item":"sweep","claude":true,"headless":false}' "$AQ" add --project game --priority low --from board:game:gm-5 --slug gm-5 "feat(game): a sweep's promote"
  assert_failure 5
  "$AQ" add --project game --from auto:epics --tags verify --slug verify-e-1 "verify e" >/dev/null
  run "$AQ" add --project game --from board:game:gm-4 --slug gm-4 "feat(game): dispatch's fill"
  assert_failure 5
  AGENT_CALLER_FAKE='{"kind":"dispatch"}' "$AQ" add --project game --from canary --tags canary --slug canary "check(canary): x" >/dev/null
  # Negative control: the same add without dispatch's pull is a filer's, and goes to the board.
  run env -u AGENT_CALLER_FAKE "$AQ" add --project game --from canary --tags canary --slug canary-b "check(canary): y"
  assert_failure
  assert_output --partial "only the board fills the queue"
  run bash -c "'$AQ' list --state active --json | jq -r .slug | sort | paste -sd,"
  assert_output "canary,gm-3,mine,one,verify-e-1"
  [ "$(wc -l < "$AGENT_QUEUE_DIR/admission.jsonl")" -eq 6 ]
}

# ar-5865: agent-land's after-merge apply, added from a dispatched session as item:<landed>, went board-only to
# the outbox 17 times and never ran, so ConvergenceDrift fired on 8 hosts.
@test "agent-land's merge-owed step (a land caller) goes in past the cap from an item's session; without the pull it is board-only" {
  export AGENT_QUEUE_CAP=1
  "$AQ" add --project game --slug one "one" >/dev/null
  # NEGATIVE CONTROL: the same add with no pull is an item's follow-up, and the queue does not take it
  run env -u AGENT_CALLER_FAKE AGENT_QUEUE_ITEM='' "$AQ" add --project game --priority high --from item:ship --slug after-merge-a-1-game "chore(after-merge): apply (left by o/game#1)"
  assert_failure
  assert_output --partial "only the board fills the queue"
  run env AGENT_CALLER_FAKE='{"kind":"land"}' AGENT_QUEUE_ITEM='' "$AQ" add --project game --priority high --from item:ship --slug after-merge-a-2-game "chore(after-merge): apply (left by o/game#2)"
  assert_success
  [ "$(field "$(item queued after-merge-a-2-game)" from)" = item:ship ]
}

# ar-7743: with intake held, a queue item's session filing the landing of its open PR went board-only, and notes
# refused the kept row at the hold, so the landing was lost (20 times, 2026-12-05).
@test "with intake held, a queue item's landing of an open PR goes in past the cap, logged under-way; its follow-up and a merged PR's landing are refused" {
  story_notes
  export AGENT_QUEUE_CAP=1
  "$AQ" add --project level --slug one "feat(menu): fills the cap" >/dev/null
  "$AQ" add --project level --slug ship --running "feat(menu): the item's own work" >/dev/null
  "$AQ" set ship open_pr=o/level#5 >/dev/null
  export AGENT_QUEUE_PR_CACHE="$SANDBOX/pr-cache"; mkdir -p "$AGENT_QUEUE_PR_CACHE"
  echo OPEN > "$AGENT_QUEUE_PR_CACHE/o_level_5"; echo OPEN > "$AGENT_QUEUE_PR_CACHE/o_level_6"; echo OPEN > "$AGENT_QUEUE_PR_CACHE/o_level_9"; echo MERGED > "$AGENT_QUEUE_PR_CACHE/o_level_7"
  # The intake hold, as notes enforces it: an add naming no origin is refused (EXIT_GATED).
  mv "$SANDBOX/bin/notes" "$SANDBOX/bin/notes-story"
  cat > "$SANDBOX/bin/notes" <<'STUB'
#!/usr/bin/env bash
case " $* " in
' row parse ') exec notes-shared "$@" ;;
*' add '*) [[ " $* " == *' --origin '* ]] || { printf 'notes %s\n' "$*" >> "$NOTES_FIXTURE/calls.log"; echo "intake is closed for every board" >&2; exit 6; } ;;
esac
exec notes-story "$@"
STUB
  chmod +x "$SANDBOX/bin/notes"
  # What notes-cli reads back from the typed lines, so land_step judges the title past `type(area): `.
  printf '%s\t%s\t%s\t%s\t1\n' 'chore(menu): land o/level#6' chore menu 'land o/level#6' \
    'feat(menu): landing page for o/level#5' feat menu 'landing page for o/level#5' 'fix(menu): a new idea' fix menu 'a new idea' >> "$NOTES_FIXTURE/row.parse"
  export AGENT_CALLER_FAKE='{"kind":"session","item":"ship"}'
  : > "$NOTES_FIXTURE/calls.log"
  # A PR the line names, typed or not, and one --pr names.
  run "$AQ" add --project level --priority high --slug land-5 "Land PR o/level#5 once p1 closes"
  assert_success
  [ "$(field "$(item queued land-5)" from)" = item:ship ]
  assert_called "--origin agent-queue -- Land PR o/level#5 once p1 closes"
  run "$AQ" add --project level --priority high --slug land-6 "chore(menu): land o/level#6"
  assert_success
  run "$AQ" add --project level --priority high --pr o/level#6 --slug land-8 "Land the menu fix"
  assert_success
  run jq -r 'select(.why == "under-way") | .slug' "$AGENT_QUEUE_DIR/admission.jsonl"
  assert_output $'land-5\nland-6\nland-8'
  assert_equal "$("$AQ" admission --json | jq -c '[.held_7d, .underway_7d]')" '[0,3]'
  # NEGATIVE CONTROLS: a land that names no PR (the item's own open_pr: is not read for it), a bare #7 beside
  # an open --pr, and a title that only says landing are no step.
  run "$AQ" add --project level --priority high --slug land-none "Land the menu work"
  assert_failure 6
  run "$AQ" add --project level --priority high --pr o/level#9 --slug land-bare "Land #7"
  assert_failure 6
  run "$AQ" add --project level --priority high --slug landing "feat(menu): landing page for o/level#5"
  assert_failure 6
  # NEGATIVE CONTROLS: the same session's follow-up, and the landing of a PR already merged, are new work:
  # board-only, and the held intake refuses their rows.
  run "$AQ" add --project level --priority high --slug idea "fix(menu): a new idea"
  assert_failure 6
  assert_output --partial "only the board fills the queue"
  run "$AQ" add --project level --priority high --slug land-7 "Land o/level#7"
  assert_failure 6
  # NEGATIVE CONTROL: the admission.json row aq-pull-land-step is what lets it in; turned off, it is refused as before.
  jq '(.exemptions[] | select(.id == "aq-pull-land-step") | .active) = false' "$AGENT_ADMISSION_FILE" > "$SANDBOX/admission-off.json"
  AGENT_ADMISSION_FILE="$SANDBOX/admission-off.json" run "$AQ" add --project level --priority high --slug land-6b "Land o/level#6"
  assert_failure 6
  run bash -c "'$AQ' list --state active --json | jq -r .slug | sort | paste -sd,"
  assert_output "land-5,land-6,land-8,one,ship"
}

@test "the cap passes dispatch's pull of a plan phase filed on its board row, as it passes the --plan; another board pull it holds" {
  story_notes
  printf '%s\n' '## Phases' '- [ ] P1 one' '- [ ] P2 two' > "$SANDBOX/pp.md"
  # add_plan queues P1, and P2 held after it, each on its story row; P2's brief is the real writer's, the
  # same a row of an older chain carries (a phase row filed before the chain was items).
  run "$AQ" add --plan "$SANDBOX/pp.md" --project level --priority low --slug pp
  assert_equal "$("$AQ" show pp-p2 --json | jq -r .hold)" "after pp-p1"
  brief=$(sed -n 's/.*--agent add --detail=\(Phase 2 of the plan .*: two\. .*\) --detail=item: pp-p2 --origin plan -- two (P2) .*/\1/p' "$NOTES_FIXTURE/calls.log")
  [[ "$brief" == "Phase 2 of the plan $SANDBOX/pp.md: two. "* ]] || fail "no P2 brief in calls.log: $brief"
  export AGENT_QUEUE_CAP=1 AGENT_CALLER_FAKE='{"kind":"dispatch"}'
  # Negative controls: the brief naming a plan file that is gone, a row that only mentions a plan,
  # and the same brief from no board pull are each held at the cap.
  mv "$SANDBOX/pp.md" "$SANDBOX/pp.gone"
  run "$AQ" add --project level --priority low --from board:level:lv-12 --slug lv-12 "feat(level): pp P2: two" $'\n'"$brief"
  assert_failure 5
  mv "$SANDBOX/pp.gone" "$SANDBOX/pp.md"
  run "$AQ" add --project level --priority low --from board:level:lv-7 --slug lv-7 "feat(level): the plan of the planet, phase 2"
  assert_failure 5
  run env -u AGENT_CALLER_FAKE "$AQ" add --project level --priority low --slug p-human "$brief"
  assert_failure 5
  # Dispatch's pull of that row, as fleet-dispatch pull-after promotes it, goes in past the cap. The stub
  # files every story row as lv-9, which pp-p1 now works (a promote of it is refused, ar-6521), so the
  # older chain's row is lv-12.
  run "$AQ" add --project level --priority low --from board:level:lv-12 --slug lv-12 "feat(level): pp P2: two" $'\n'"$brief"
  assert_success
  run bash -c "'$AQ' list --state active --json | jq -r .slug | sort | paste -sd,"
  assert_output "lv-12,pp-p1,pp-p2"
}

@test "only the board fills the queue: an agent's or a filer's add is filed as a board row, the human's and dispatch's go in" {
  story_notes
  unset AGENT_CALLER_FAKE
  : > "$NOTES_FIXTURE/calls.log"
  run "$AQ" add --project level --from shepherd --slug nudge "fix(menu): a filer's follow-up"
  assert_failure 5
  assert_output --partial "only the board fills the queue"
  assert_called "ptask level --agent add -- fix(menu): a filer's follow-up #high"
  [ -z "$(ls "$AGENT_QUEUE_DIR"/queued/*-nudge.md 2>/dev/null)" ] || fail "a filer's add wrote an item"
  run jq -r 'select(.slug == "nudge") | .why' "$AGENT_QUEUE_DIR/admission.jsonl"
  assert_output board-only
  # The row it filed is on stdout, the one line a filer reads; stderr is prose for the log.
  rc=0; out=$("$AQ" add --project level --from shepherd --slug nudge2 "fix(menu): a second follow-up" 2>/dev/null) || rc=$?
  assert_equal "$rc" 5
  assert_equal "$out" "held nudge2 -> level:lv-9"
  # A board origin without dispatch's pull files no second row: the row it names stays put.
  : > "$NOTES_FIXTURE/calls.log"
  run "$AQ" add --project level --from board:level:lv-7 --slug lv-7 "feat(menu): seven"
  assert_failure 5
  assert_output --partial "its row level:lv-7 is left where it is"
  run grep -c ' ptask level --agent add ' "$NOTES_FIXTURE/calls.log"
  assert_output 0
  # A dispatch-run agent (its item not opened by the human) is held the same, even on --after.
  AGENT_CALLER_FAKE='{"kind":"dispatch"}' "$AQ" add --project level --slug agent-item "agent item" >/dev/null
  run env AGENT_QUEUE_ITEM=agent-item "$AQ" add --project level --priority low --after agent-item --slug next "fix(menu): next phase"
  assert_failure 5
  # The human: at a terminal, in a session they started (no item, or an item they opened), or --running.
  "$AQ" add --project level --slug by-hand "feat(menu): by hand" >/dev/null
  "$AQ" set agent-item origin=hand >/dev/null
  AGENT_QUEUE_ITEM=agent-item "$AQ" add --project level --priority low --slug from-hand "feat(menu): from a hand session" >/dev/null
  AGENT_QUEUE_ITEM=agent-item "$AQ" add --project level --from shepherd --running --session s9 --slug own "own work" >/dev/null
  AGENT_CALLER_FAKE='{"kind":"dispatch"}' "$AQ" add --project level --from board:level:lv-8 --slug lv-8 "feat(menu): eight" >/dev/null
  run bash -c "'$AQ' list --state active --json | jq -r .slug | sort | paste -sd,"
  assert_output "agent-item,by-hand,from-hand,lv-8,own"
  # admission counts them as sent to the board, not as held by the cap
  run "$AQ" admission --json
  assert_equal "$(jq -c '[.held_7d, .boarded_7d]' <<<"$output")" '[0,4]'
  # A project with no board to file on: nothing was written, so the add fails rather than reads as filed.
  run "$AQ" add --project game --from shepherd --slug lost "fix(x): no board"
  assert_failure 1
  assert_output --partial "game has no board row to file this on"
}

# ar-5605: a filer's plan used to go to the board as one "run the open phases of plan X" row, which sat
# beside the phase rows or for plans nobody ran (97 rows, 93 dropped). NEGATIVE CONTROL: that row's
# brief, "Run the open phases of the approved plan", is filed no more. A plan's phases chain by item
# after:, which a board row cannot carry once it goes through intake, so a filer's plan queues them too.
@test "a filer's --plan queues each open phase as an item past the cap, the later one held after the first, each on its own story row naming its item; no plan row" {
  story_notes
  # The queue is at its cap: a plan's phases go in past it by design (AQ_ITEM_PLAN), since the plan is work
  # already given and a phase held at the cap would leave the phases after it nothing to wait on.
  export AGENT_QUEUE_CAP=1
  "$AQ" add --project level --slug full "feat(menu): fills the cap" >/dev/null
  unset AGENT_CALLER_FAKE
  echo 20 > "$NOTES_FIXTURE/story.seq"
  printf '# P\n\n## Phases\n\n- [ ] one\n- [ ] two\n' > "$SANDBOX/orphan.md"
  AGENT_QUEUE_START=0 run "$AQ" add --plan "$SANDBOX/orphan.md" --project level --from auto:plans
  assert_success
  refute_output --partial "only the board fills the queue"
  refute_output --partial "held by admission"
  assert_equal "$("$AQ" list --state queued --json | jq -rs 'map(select(.slug | startswith("orphan-")) | "\(.slug)=\(.row)=\(.hold // "")") | join(" ")')" "orphan-p1=level:lv-20= orphan-p2=level:lv-21=after orphan-p1"
  # Two can start against a cap of one; the held second phase is not counted.
  assert_equal "$("$AQ" admission --json | jq -r .runnable)" 2
  assert_called "ptask level --agent add --detail=Phase 1 of the plan $SANDBOX/orphan.md: one."
  assert_called "--detail=item: orphan-p1 --origin plan -- one (P1, P)"
  assert_called "--detail=item: orphan-p2 --origin plan -- two (P2, P)"
  assert_not_called "Run the open phases"
  assert_not_called "#after/"
  # A filer that names no priority files its phases at normal; NEGATIVE CONTROL: the add default (high) tagged them before.
  run grep -e '-- one (P1, P)' "$NOTES_FIXTURE/calls.log"
  assert_output --partial '#normal'
  refute_output --regexp '#(urgent|high|low)'
  # NEGATIVE CONTROL: the admission.json row aq-pull-plan is what lets it in; turned off, the add is board-only.
  jq '(.exemptions[] | select(.id == "aq-pull-plan") | .active) = false' "$AGENT_ADMISSION_FILE" > "$SANDBOX/admission-off.json"
  printf '# Q\n\n## Phases\n\n- [ ] three\n' > "$SANDBOX/off.md"
  AGENT_ADMISSION_FILE="$SANDBOX/admission-off.json" AGENT_QUEUE_START=0 run "$AQ" add --plan "$SANDBOX/off.md" --project level --from auto:plans
  assert_output --partial "only the board fills the queue"
  [ -z "$("$AQ" list --state queued --json | jq -r 'select(.slug | startswith("off-")) | .slug')" ]
}

@test "add --plan from a session whose own plan is another file turns that file into a pointer at the queued plan (ar-5445)" {
  story_notes
  unset AGENT_CALLER_FAKE
  source "$BATS_TEST_DIRNAME/../../../.local/lib/plan-phases.sh"
  printf '# P\n\n## Phases\n\n- [x] one\n- [ ] two\n- [ ] three\n' > "$SANDBOX/proj-plan.md"
  local own="$HOME/.claude/plans/sess-1.md" canon
  canon="$(realpath "$SANDBOX/proj-plan.md")"
  mkdir -p "${own%/*}"
  printf '# mine\n\n## Phases\n- [ ] do it all\n' > "$own"
  # The session's item names the plan it queues (one-shot step 1a); one that queues some other plan keeps its own.
  mkdir -p "$AGENT_QUEUE_DIR/running"
  for s in sess-1 sess-3; do printf 'slug: %s\nproject: level\n---\nqueue the plan proj-plan.md as a chain\n' "$s" > "$AGENT_QUEUE_DIR/running/20260101-000000-$s.md"; done
  printf 'slug: sess-4\nproject: level\nstarted: 2099-01-01T00:00:00Z\n---\nfix the menu, then queue a follow-up plan\n' > "$AGENT_QUEUE_DIR/running/20260101-000000-sess-4.md"
  # A dispatched session's plan is queued as items, as any plan's phases are.
  AGENT_QUEUE_START=0 AGENT_QUEUE_ITEM=sess-1 run "$AQ" add --plan "$SANDBOX/proj-plan.md" --project level --from auto:plans
  assert_success
  assert_output --partial "$own now points at phase 2 of $canon"
  assert_equal "$(plan_pointer "$own")" "$canon	2"
  grep -qxF -- '- [ ] do it all' "$own.queued"
  # NEGATIVE CONTROL: a stub already is left as it is, and so is a session whose own plan is the one queued.
  cp "$own" "$SANDBOX/stub-before"
  AGENT_QUEUE_ITEM=sess-1 run "$AQ" add --plan "$SANDBOX/proj-plan.md" --project level --from auto:plans
  cmp -s "$own" "$SANDBOX/stub-before"
  cp "$SANDBOX/proj-plan.md" "$HOME/.claude/plans/sess-2.md"
  AGENT_QUEUE_ITEM=sess-2 run "$AQ" add --plan "$HOME/.claude/plans/sess-2.md" --project level --from auto:plans
  [ ! -e "$HOME/.claude/plans/sess-2.md.queued" ]
  refute_output --partial 'now points at'
  # A dispatched session's add and the human's write it alike: cancel sess-1's chain so sess-3 may queue the plan.
  for s in proj-plan-p2 proj-plan-p3; do "$AQ" cancel "$s" >/dev/null; done
  printf '# mine\n\n## Phases\n- [ ] do it all\n' > "$HOME/.claude/plans/sess-3.md"
  AGENT_CALLER_FAKE='{"kind":"dispatch","claude":true}' AGENT_QUEUE_ITEM=sess-3 run "$AQ" add --plan "$SANDBOX/proj-plan.md" --project level --priority low
  assert_success
  assert_equal "$(plan_pointer "$HOME/.claude/plans/sess-3.md")" "$canon	2"
  # NEGATIVE CONTROL: a session whose task does not name the plan it queues keeps its own plan.
  printf '# O\n\n## Phases\n\n- [ ] alpha\n- [ ] beta\n' > "$SANDBOX/other-plan.md"
  printf '# mine\n\n## Phases\n- [ ] fix the menu\n' > "$HOME/.claude/plans/sess-4.md"
  AGENT_QUEUE_ITEM=sess-4 run "$AQ" add --plan "$SANDBOX/other-plan.md" --project level --from auto:plans
  refute_output --partial 'now points at'
  [ ! -e "$HOME/.claude/plans/sess-4.md.queued" ]
  grep -qxF -- '- [ ] fix the menu' "$HOME/.claude/plans/sess-4.md"
  # A plan the session wrote after its item started is its task, named in the task or not.
  printf 'slug: sess-5\nproject: level\nstarted: 2001-01-01T00:00:00Z\n---\nwrite and queue a plan for the menu rework\n' > "$AGENT_QUEUE_DIR/running/20260101-000000-sess-5.md"
  printf '# mine\n\n## Phases\n- [ ] write the plan\n' > "$HOME/.claude/plans/sess-5.md"
  printf '# N\n\n## Phases\n\n- [ ] alpha\n- [ ] beta\n' > "$SANDBOX/new-plan.md"
  AGENT_QUEUE_ITEM=sess-5 run "$AQ" add --plan "$SANDBOX/new-plan.md" --project level --from auto:plans
  assert_output --partial 'now points at phase 1'
  [ -e "$HOME/.claude/plans/sess-5.md.queued" ]
}

# fleet-dispatch promote turns that row into the chain (ar-3262). NEGATIVE CONTROL: before it, --from
# board: on a --plan was refused as no filer, and promote queued the row as one item for every phase.
@test "dispatch's --plan --from board: queues the chain from auto:plan-row and puts the row on the plan's rows: line" {
  story_notes
  printf '# pp\n\n## Phases\n\n- [ ] P1 one\n- [ ] P2 two\n' > "$SANDBOX/pp.md"
  cp "$SANDBOX/pp.md" "$SANDBOX/pp.orig"
  # Without dispatch's pull the row stays where it is and nothing is written.
  run env -u AGENT_CALLER_FAKE "$AQ" add --plan "$SANDBOX/pp.md" --project level --priority low --from board:level:lv-5
  assert_failure 5
  assert_output --partial "its row lv-5 is left where it is"
  cmp "$SANDBOX/pp.md" "$SANDBOX/pp.orig" || fail "a held add wrote the plan"
  [ -z "$(ls "$AGENT_QUEUE_DIR"/queued/ 2>/dev/null)" ] || fail "a held add queued a phase"
  # A plan file that is gone is refused by name.
  run env AGENT_CALLER_FAKE='{"kind":"dispatch"}' "$AQ" add --plan "$SANDBOX/gone.md" --project level --from board:level:lv-5
  assert_failure
  assert_output --partial "no such file"
  run env AGENT_CALLER_FAKE='{"kind":"dispatch"}' "$AQ" add --plan "$SANDBOX/pp.md" --project level --priority low --from board:level:lv-5 --slug pp
  assert_success
  assert_equal "$("$AQ" show pp-p2 --json | jq -r .hold)" "after pp-p1"
  f=$(ls "$AGENT_QUEUE_DIR"/queued/*-pp-p1.md)
  assert_equal "$(sed -n 's/^from: //p' "$f")" auto:plan-row
  assert_equal "$(grep -x 'rows: lv-5' "$SANDBOX/pp.md")" 'rows: lv-5'
  assert_equal "$(sed -n 2p "$SANDBOX/pp.md")" 'rows: lv-5'
  ! grep -rq '^from: board:' "$AGENT_QUEUE_DIR"/queued/ || fail "a phase carries the plan row as its own row"
  # A plan whose every phase already landed queues nothing and leaves its rows: line alone.
  printf '# one\n\n## Phases\n\n- [ ] P1 one\n' > "$SANDBOX/one.md"
  AGENT_QUEUE_START=0 "$AQ" add --plan "$SANDBOX/one.md" --project level --slug one >/dev/null
  AGENT_QUEUE_START=0 "$AQ" move one-p1 done --status ok >/dev/null
  cp "$SANDBOX/one.md" "$SANDBOX/one.orig"
  run env AGENT_CALLER_FAKE='{"kind":"dispatch"}' "$AQ" add --plan "$SANDBOX/one.md" --project level --from board:level:lv-6 --slug one
  assert_failure 4
  assert_output --partial "every phase of $SANDBOX/one.md already landed"
  cmp "$SANDBOX/one.md" "$SANDBOX/one.orig" || fail "an all-landed plan got a rows: line"
}

# The project is resolved as every add resolves it: a repo whose work counts on its owner (tools ->
# cockpit, as dotfiles -> agent-runtime) files on the owner's board. NEGATIVE CONTROL: unresolved,
# tools had no board, the add failed, and reap retried every dotfiles plan each pass (ar-2787).
@test "a filer's --plan for a repo with an owner files its phases' story rows on the owner's board" {
  story_notes
  jq '.trackers.cockpit.lab = "bnb" | .trackers.cockpit.code = "ck"' "$AGENT_QUEUE_PROJECT_MAP" > "$SANDBOX/m.json" && mv "$SANDBOX/m.json" "$AGENT_QUEUE_PROJECT_MAP"
  unset AGENT_CALLER_FAKE
  printf '# P\n\n## Phases\n\n- [ ] one\n' > "$SANDBOX/owned.md"
  AGENT_QUEUE_START=0 run "$AQ" add --plan "$SANDBOX/owned.md" --project tools --from auto:plans --priority low
  assert_success
  assert_called "ptask cockpit --agent add --detail=Phase 1 of the plan $SANDBOX/owned.md: one."
}

@test "a queued item held to a time of day or a date waits uncounted; the cap counts what can start now" {
  # A held item waits in the queue (hold_for) and counts once its hold clears, as dispatch starts it then.
  export AGENT_QUEUE_CAP=2
  legacy n1 "tags: at:20:00" --project game "evening one"
  legacy dated "tags: at:2099-01-01T09:00" --project game "dated"
  "$AQ" add --project game --slug free "free" >/dev/null
  run "$AQ" add --project game --slug day "day"
  assert_success
  # NEGATIVE CONTROL: two that can start fill the cap of 2, held ones aside.
  run "$AQ" add --project game --slug more "more"
  assert_failure 5
  assert_output --partial "2 items can start now against a cap of 2"
}

@test "a queue item's session adding without --from files item:<its slug>, held at the cap like any add" {
  export AGENT_QUEUE_CAP=1 AGENT_QUEUE_ITEM=parent AGENT_CALLER_FAKE='{"kind":"dispatch","item":"parent","claude":true}'
  run "$AQ" add --project game --priority low --slug first "first follow-up"
  assert_success
  [ "$(field "$(item queued first)" from)" = item:parent ]
  run "$AQ" add --project game --priority low --slug second "second follow-up"
  assert_failure 5
  assert_output --partial "against a cap of 1 (item:parent)"
  "$AQ" add --project game --slug own --running --session s1 "own work" >/dev/null
  # Urgent is capped too (2026-11-18): with nothing to return it is held, from the item.
  run "$AQ" add --project game --slug now --priority urgent "urgent for the human"
  assert_failure 5
  assert_output --partial "against a cap of 1 (item:parent)"
  # The session's record of its own work is from its item too (ar-4154), never the human's.
  [ "$(field "$(item running own)" from)" = item:parent ]
}

@test "AGENT_QUEUE_CAP=0 is the negative control: the same adds overflow past the cap, and admission --json counts the holds of 7 days" {
  export AGENT_QUEUE_CAP=1
  "$AQ" add --project game --slug one "one" >/dev/null
  AGENT_QUEUE_CAP=0 run "$AQ" add --project game --from auto:x --slug free "free"
  assert_success
  run "$AQ" add --project game --from auto:x --slug held "held"
  assert_failure 5
  printf '{"at":"2000-01-01T00:00:00Z","from":"auto:x","slug":"old"}\n' >> "$AGENT_QUEUE_DIR/admission.jsonl"
  run "$AQ" admission --json
  assert_equal "$(jq -c '[.on, .runnable, .limit, .held_7d, .admits]' <<<"$output")" '[true,2,1,1,false]'
  run env AGENT_QUEUE_CAP=0 "$AQ" admission
  assert_output --partial "admission: off,"
  # A filer retrying the same item counts once, and the next hold drops lines past the window.
  run "$AQ" add --project game --from auto:x --slug held "held"
  assert_failure 5
  run "$AQ" admission --json
  assert_equal "$(jq .held_7d <<<"$output")" 1
  run jq -r .slug "$AGENT_QUEUE_DIR/admission.jsonl"
  assert_output "$(printf 'held\nheld')"
  # day is the last 24h of the same count: a hold two days old is in held_7d and not in day (ar-4985)
  printf '{"at":"%s","project":"game","slug":"old2","why":"cap"}\n' "$(date -u -d '2 days ago' +%Y-%m-%dT%H:%M:%SZ)" >> "$AGENT_QUEUE_DIR/admission.jsonl"
  run "$AQ" admission --json
  assert_equal "$(jq -c '[.held_7d, .day.held, .day.why]' <<<"$output")" '[2,1,{"cap":1}]'
}

@test "the admission window is the queue.AQ_HELD_DAYS setting: AGENT_QUEUE_HELD_DAYS wins, and one that is not a whole number above 0 stops the read" {
  export AGENT_QUEUE_CAP=1
  "$AQ" add --project game --slug one "one" >/dev/null
  run "$AQ" add --project game --from auto:x --slug held "held"
  assert_failure 5
  printf '{"at":"%s","project":"game","slug":"old2","why":"cap"}\n' "$(date -u -d '2 days ago' +%Y-%m-%dT%H:%M:%SZ)" >> "$AGENT_QUEUE_DIR/admission.jsonl"
  run "$AQ" admission --json
  assert_equal "$(jq .held_7d <<<"$output")" 2
  AGENT_QUEUE_HELD_DAYS=1 run "$AQ" admission --json
  assert_equal "$(jq .held_7d <<<"$output")" 1
  AGENT_QUEUE_HELD_DAYS=0 run --separate-stderr "$AQ" admission --json
  assert_failure
  [[ "$stderr" == *"not a whole number above 0"* ]] || fail "$stderr"
}

@test "at the cap, an add of a slug already queued says so, not that admission held it" {
  export AGENT_QUEUE_CAP=1
  "$AQ" add --project game --slug one "one" >/dev/null
  run "$AQ" add --project game --from auto:x --slug one "one again"
  assert_failure 1
  assert_output --partial "already in the queue: one"
  [ ! -e "$AGENT_QUEUE_DIR/admission.jsonl" ]
}

@test "--row, a row move and --plan check the queue for a row or plan without deriving a hold (ar-2544)" {
  story_notes
  export AGENT_QUEUE_CAP=0 # the cap derives every hold to count runnable; this test is about the writers that do not
  export AGENT_QUEUE_PR_CACHE="$SANDBOX/pr-cache"
  gh_script "echo \"gh \$*\" >> \"$SANDBOX/gh.log\"; echo OPEN"
  legacy held "tags: pr:Org/game#7" --project game "a"
  : > "$SANDBOX/gh.log"
  run "$AQ" add --running --project game --row lv-2 --slug by-row "feat(menu): the row's work"
  assert_success
  run "$AQ" add --running --project game --row lv-2 --slug twice "y"
  assert_failure; assert_output --partial "by-row already works that row"
  printf '# p\n\n## Phases\n- [ ] one\n' > "$SANDBOX/p.md"
  run "$AQ" add --project game --plan "$SANDBOX/p.md"
  assert_success
  run "$AQ" add --project game --plan "$SANDBOX/p.md"
  assert_failure; assert_output --partial "already queued"
  [ ! -s "$SANDBOX/gh.log" ] || fail "a writer asked gh: $(cat "$SANDBOX/gh.log")"
}

@test "trim returns the overflow of a queue past its cap, last-ranked board pulls first, never work make_room keeps or an exempt add; silent at the cap" {
  # ar-5767, 2026-11-25 to 12-02: exempt adds, cleared holds and requeues carried the queue past its cap, where
  # admission (per add) and make_room (exactly at the cap) never bring it back; dispatch now trims it each pass.
  export AGENT_QUEUE_CAP=0
  "$AQ" add --project game --from shepherd --priority high --slug a "a" >/dev/null
  "$AQ" add --project game --from shepherd --priority normal --slug b "b" >/dev/null
  "$AQ" add --project game --from shepherd --priority low --slug c "c" >/dev/null
  "$AQ" add --project game --from shepherd --priority low --slug k "a canary" >/dev/null
  "$AQ" add --project game --from shepherd --priority low --tags red --slug r "red" >/dev/null
  legacy p "pr: Org/game#9" --project game --from shepherd --priority low "recorded pr"
  "$AQ" add --project game --priority low --slug h "the human's" >/dev/null
  for s in a b c k r p h; do "$AQ" set "$s" row="game:gm-$s" >/dev/null; done
  # a, b, c, r and p are the board's pulls; k is a canary, an add the cap exempts, which a trim never undoes.
  pulled a b c r p
  sed -i 's/^from: shepherd$/from: canary/' "$(item queued k)"
  export AGENT_QUEUE_CAP=5
  run "$AQ" trim
  assert_success
  assert_output --partial "trim: returned 2 of the 2 runnable items over the cap of 5 to their board rows"
  run bash -c "'$AQ' list --state active --json | jq -r .slug | sort | paste -sd,"
  assert_output "a,h,k,p,r"
  run jq -r 'select(.why == "trimmed") | "\(.slug) \(.from) \(.runnable) \(.limit)"' "$AGENT_QUEUE_DIR/admission.jsonl"
  assert_output "c agent-queue:trim 7 5
b agent-queue:trim 7 5"
  # Trims count apart from make_room's returns and from the holds.
  assert_equal "$("$AQ" admission --json | jq -c '[.held_7d, .returned_7d, .trimmed_7d]')" '[0,0,2]'
  # At the cap it is silent and moves nothing.
  run "$AQ" trim
  assert_success
  assert_output ""
  # Negative control: past the cap with only kept work left (red, a recorded PR, the human's, the canary), it returns none and says so.
  "$AQ" cancel a --why test >/dev/null
  export AGENT_QUEUE_CAP=2
  run "$AQ" trim
  assert_success
  refute_output --partial "returned"
  assert_output --partial "trim: 2 stay over the cap of 2: no other runnable item may go back"
  run bash -c "'$AQ' list --state active --json | jq -r .slug | sort | paste -sd,"
  assert_output "h,k,p,r"
}

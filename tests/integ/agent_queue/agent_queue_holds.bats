#!/usr/bin/env bats
# agent-queue holds: after:, at:, ask:, hold:, rbw:, pr: and nightly: tags, the gate verb, and the checks that no writer leaves a pending hold.
# Everything lives in the sandbox HOME; tmux is the recording stub. The setup and fixtures are in common.bash beside it.
# shard-seconds: 34 (split from the old agent_queue.bats and agent_queue_part2.bats, pro rata to their measured seconds)

load 'common'

@test "an after: successor waits in the queue on its item, uncounted, and is free once that closes ok, whatever the focus" {
  story_notes
  "$AQ" add --project level --slug first --running "a" >/dev/null
  : > "$NOTES_FIXTURE/calls.log"
  run "$AQ" add --project level --slug second --after first "b"
  assert_success
  assert_equal "$("$AQ" show second --json | jq -r '"\(.state)|\(.hold)|\(.after)"')" "queued|after first|first"
  # Its story row carries no gate: the wait is the item's, and the row names it.
  assert_not_called '#after/'
  assert_called '--detail=item: second'
  # Held, it does not count toward admission (negative control: once free it does).
  assert_equal "$("$AQ" admission --json | jq -r .runnable)" 0
  printf 'game\tfocus\n' > "$NOTES_FIXTURE/prios"
  run "$AQ" move first done --status ok
  assert_success
  assert_equal "$("$AQ" show second --json | jq -r '.hold // "free"')" free
  assert_equal "$("$AQ" admission --json | jq -r .runnable)" 1
}

@test "an after: on a re-queued slug holds while the slug is live, whatever an old done record says" {
  "$AQ" add --project game --slug first "a"
  "$AQ" move first running
  "$AQ" move first done --status ok
  "$AQ" add --project game --slug second --priority urgent --after first "b"
  # Negative control: the old done record alone releases the after.
  [ "$("$AQ" next --json | jq -r .slug)" = second ]
  # The same slug queued again is not done, so second holds on it in every live state.
  "$AQ" add --project game --slug first --repeat "again"
  run bash -c "'$AQ' list --json | jq -r 'select(.slug == \"second\") | .hold'"
  assert_output "after first"
  [ "$("$AQ" next --json | jq -r .slug)" = first ]
  "$AQ" move first running
  run bash -c "'$AQ' list --json | jq -r 'select(.slug == \"second\") | .hold'"
  assert_output "after first"
  "$AQ" move first review
  run bash -c "'$AQ' list --json | jq -r 'select(.slug == \"second\") | .hold'"
  assert_output "after first"
  # It finishes ok again: now the hold lifts.
  "$AQ" move first done --status ok
  [ "$("$AQ" next --json | jq -r .slug)" = second ]
}

@test "after holds an item until that slug is done ok" {
  "$AQ" add --project game --slug first "a"
  legacy second "after: first" --project game --from shepherd --priority urgent "b"
  run bash -c "'$AQ' list --json | jq -r 'select(.slug == \"second\") | .hold'"
  assert_output "after first"
  [ "$("$AQ" next --json | jq -r .slug)" = first ]
  "$AQ" move first running
  "$AQ" move first done --status failed
  run "$AQ" next
  assert_failure
  run bash -c "'$AQ' list --json | jq -r 'select(.slug == \"second\") | .hold'"
  assert_output "after first closed failed, dead: it never releases (queue first again, or set after= without it); who closed it and why: agent-queue show first"
  "$AQ" add --project game --slug first --repeat "again"
  run bash -c "'$AQ' list --json | jq -r 'select(.slug == \"second\") | .hold'"
  assert_output "after first"
  "$AQ" move first done --status ok
  [ "$("$AQ" next --json | jq -r .slug)" = second ]
}

@test "move running refuses a queued item while its hold is pending, live, dead or a tag gate, and starts it once clear (ar-3260)" {
  "$AQ" add --project game --slug first "a"
  legacy second "after: first" --project game "b"
  run "$AQ" move second running
  assert_failure
  assert_output --partial "second waits on after first, so it cannot start"
  [ -n "$(item queued second)" ]
  "$AQ" move first running
  "$AQ" move first done --status failed
  run "$AQ" move second running
  assert_failure
  assert_output --partial "second cannot start: after first closed failed, dead"
  "$AQ" add --project game --slug first --repeat "again"
  "$AQ" move first done --status ok
  run "$AQ" move second running
  assert_success
  assert_output "second: queued -> running"
  # A tag gate holds a start the same way, and a resume from review reads no gate.
  legacy clock "tags: at:13:00" --project game "c"
  run "$AQ" move clock running
  assert_failure
  assert_output --partial "clock waits on at:13:00, so it cannot start"
  AGENT_QUEUE_NOW=13:00 run "$AQ" move clock running
  assert_success
  "$AQ" move clock review
  "$AQ" set clock "tags=at:23:00"
  run "$AQ" move clock running
  assert_success
  # A queued item that records a session is fleet-dispatch start's launch, judged before it: the move
  # records it whatever the hold reads now.
  legacy late "tags: at:23:00" --project game "d"
  "$AQ" set late session=game-agent-3
  run "$AQ" move late running
  assert_success
}

@test "add --running --after refuses until every named slug closed ok (ar-3260)" {
  "$AQ" add --project game --slug first "a"
  run "$AQ" add --project game --slug second --running --after first "b"
  assert_failure
  assert_output --partial "second waits on after first, so it cannot start --running"
  [ -z "$(ls "$AGENT_QUEUE_DIR"/*/*-second.md 2>/dev/null)" ] || fail "a refused add wrote an item"
  run "$AQ" add --project game --slug second --running --after nosuch "b"
  assert_failure
  assert_output --partial "--after nosuch: no item has that slug"
  "$AQ" move first running
  "$AQ" move first done --status failed
  run "$AQ" add --project game --slug second --running --after first "b"
  assert_failure
  assert_output --partial "second cannot start --running: after first closed failed, dead"
  "$AQ" add --project game --slug first --repeat "again"
  "$AQ" move first done --status ok
  run "$AQ" add --project game --slug second --running --after first "b"
  assert_success
  [ -n "$(item running second)" ]
}

@test "an after: on an item closed cancelled says the hold is dead, through show as well as list" {
  "$AQ" add --project game --slug first "a"
  legacy second "after: first" --project game "b"
  "$AQ" move first done --status cancelled
  run bash -c "'$AQ' show second --json | jq -r .hold"
  assert_output "after first closed cancelled, dead: it never releases (queue first again, or set after= without it); who closed it and why: agent-queue show first; a drop by hand takes --why and --ask <an ask naming it, answered cancel or drop>"
  run bash -c "'$AQ' list --json | jq -r 'select(.slug == \"second\") | .hold'"
  assert_output "after first closed cancelled, dead: it never releases (queue first again, or set after= without it); who closed it and why: agent-queue show first; a drop by hand takes --why and --ask <an ask naming it, answered cancel or drop>"
}

# ar-39: after: is a list of slugs.
@test "after: takes a list: a comma list and a repeated --after store one line, set too, and an unknown or own slug is refused" {
  # Each landed, so the list is clear and d is queued (a pending one waits on its board row).
  for s in a b c; do "$AQ" add --project game --slug $s "$s" >/dev/null; "$AQ" move $s done --status ok >/dev/null; done
  "$AQ" add --project game --slug d --after a,b --after "c a" "d" >/dev/null
  [ "$(field "$(item queued d)" after)" = "a b c" ]
  "$AQ" set d after=c,b >/dev/null
  [ "$(field "$(item queued d)" after)" = "c b" ]
  run "$AQ" add --project game --slug e --after a,nope "e"
  assert_failure
  assert_output --partial "--after nope: no item has that slug"
  run "$AQ" add --project game --slug e --after a,e "e"
  assert_failure
  assert_output --partial "--after e: an item cannot wait on itself"
  [ -z "$(ls "$AGENT_QUEUE_DIR"/queued/*-e.md 2>/dev/null)" ]
  # set after= is checked the same way.
  run "$AQ" set d after=a,nope
  assert_failure
  assert_output --partial "--after nope: no item has that slug"
  run "$AQ" set d after=d
  assert_failure
  [ "$(field "$(item queued d)" after)" = "c b" ]
}

# ar-10417: p11 sat after p14 in a chain p11 <- p12 <- p13 <- p14, so none of the four could start.
@test "set after= refuses a cycle through other items, and leaves the item as it was" {
  "$AQ" add --project game --slug a --running "a" >/dev/null
  "$AQ" add --project game --slug b --after a "b" >/dev/null
  "$AQ" add --project game --slug c --after b "c" >/dev/null
  run "$AQ" set a after=c
  assert_failure
  assert_output --partial "--after c: a would wait in a cycle (a -> c -> b -> a)"
  [ -z "$(field "$(item running a)" after)" ]
  run "$AQ" set c after=a,b
  assert_success
}

# ar-11365: the landing of #6697 waited 20 hours on ar-11082, a red test another PR had already fixed on main.
@test "an item held on an open red-test row waits while the test is red on main and is free, with why, once another PR turns it green" {
  story_notes
  cat > "$SANDBOX/bin/hub-cases" <<EOF
#!/usr/bin/env bash
printf 'hub-cases %s\n' "\$*" >> "$NOTES_FIXTURE/calls.log"
[ -s "$SANDBOX/green" ] || exit 1
cat "$SANDBOX/green"
EOF
  chmod +x "$SANDBOX/bin/hub-cases"
  hold() { "$AQ" show w --json | jq -r '.hold // ""'; }
  jq -n '{rows: [
    {id: "lv-50", state: "open", project: "level", filed: "2026-12-21", tags: [], text: "fix(tests): unit/menu.bats is red #why/red-main"},
    {id: "lv-51", state: "open", project: "level", filed: "2026-12-21", tags: [], text: "fix(tests): unit/menu.bats is slow #why/ci-time"}]}' > "$NOTES_FIXTURE/board.json"
  echo 3 > "$NOTES_FIXTURE/story.seq"
  "$AQ" add --project level --slug w "feat(menu): waiter" >/dev/null
  run "$AQ" set w after=lv-50
  assert_success
  # Still red on main: the hold stays, and nothing offers the item.
  assert_equal "$(hold)" "after lv-50"
  assert_equal "$("$AQ" show w --json | jq -r '.hold_cleared // ""')" ""
  assert_called 'hub-cases main-green --project level --from '
  [ "$("$AQ" next --json | jq -r .slug)" != w ]
  # Another PR turns it green and the row is still open: free once the cached answer expires.
  echo 'menu.bats passes on main since run 9 (5e0ca856)' > "$SANDBOX/green"
  find "$SANDBOX" -name '_main_green_*' -delete
  assert_equal "$(hold)" ""
  assert_equal "$("$AQ" show w --json | jq -r .hold_cleared)" "after lv-50 (open), but menu.bats passes on main since run 9 (5e0ca856)"
  assert_equal "$("$AQ" next --json | jq -r .slug)" w
  run "$AQ" gate --json after/lv-50
  assert_success
  assert_equal "$(jq -r .state <<<"$output")" clear
  # Negative control: a row on the same green test that is no red main's fix holds until it closes.
  run "$AQ" set w after=lv-51
  assert_success
  assert_equal "$(hold)" "after lv-51"
  # An add told to wait on the green row does not wait, and says why.
  run "$AQ" add --project level --slug x --after lv-50 "feat(menu): second waiter"
  assert_success
  assert_output --partial "x: after lv-50 (open), but menu.bats passes on main since run 9 (5e0ca856)"
}

# ar-10810: set after=ar-10808 was refused, so an item could wait on a board row only from its add.
@test "set after= takes a board row's id: the item waits in queued/ on the row, is free once it is done, and a return gates its row on it" {
  story_notes
  board() { jq -n "$1" > "$NOTES_FIXTURE/board.json"; }
  hold() { "$AQ" show w --json | jq -r '.hold // ""'; }
  board '{rows: [{id: "lv-50", state: "open", tags: []}, {id: "lv-51", state: "open", tags: ["after/lv-3"]}]}'
  echo 3 > "$NOTES_FIXTURE/story.seq"
  "$AQ" add --project level --slug w "feat(menu): waiter" >/dev/null
  "$AQ" add --project level --slug other --running "feat(menu): other" >/dev/null
  assert_equal "$(field "$(item queued w)" row)" level:lv-3
  assert_equal "$(hold)" ""
  run "$AQ" set w after=other,lv-50
  assert_success
  [ "$(field "$(item queued w)" after)" = "other lv-50" ]
  assert_equal "$(hold)" "after other lv-50"
  run "$AQ" set w after=lv-50
  assert_success
  assert_equal "$(hold)" "after lv-50"
  [ "$("$AQ" next --json | jq -r .slug)" != w ]
  run "$AQ" after-open w
  assert_success
  assert_output lv-50
  # A board that cannot be read releases nothing.
  cp "$NOTES_FIXTURE/board.json" "$SANDBOX/good.json"; echo 'not json' > "$NOTES_FIXTURE/board.json"
  assert_equal "$(hold)" "after lv-50"
  # A row dropped after the set is a dead hold that says so.
  board '{rows: [{id: "lv-50", state: "dropped", marker: "id:lv-50 dropped:2026-12-20"}]}'
  assert_equal "$(hold)" "after lv-50 closed dropped, dead: it never releases (set after= without it); its board row was dropped or is gone: agent-queue gate after/lv-50; a drop by hand takes --why and --ask <an ask naming it, answered cancel or drop>"
  board '{rows: [{id: "lv-50", state: "done", marker: "id:lv-50 done:2026-12-20"}]}'
  assert_equal "$(hold)" ""
  assert_equal "$("$AQ" next --json | jq -r .slug)" w
  run "$AQ" after-open w
  assert_failure 1
  assert_output ""
  # Refused, the item as it was: a row on no board, its own row, one that waits on its row, one a waiter works.
  mv "$SANDBOX/good.json" "$NOTES_FIXTURE/board.json"
  run "$AQ" set w after=lv-99
  assert_failure
  assert_output --partial "--after lv-99: after lv-99: no board row has that id"
  jq '.rows += [{id: "lv-3", state: "doing", tags: []}, {id: "lv-60", state: "doing", tags: []}, {id: "lv-61", state: "open", tags: ["after/lv-60"]}]' "$NOTES_FIXTURE/board.json" > "$SANDBOX/b.json"
  mv "$SANDBOX/b.json" "$NOTES_FIXTURE/board.json"
  run "$AQ" set w after=lv-3
  assert_failure
  assert_output --partial "--after lv-3: an item cannot wait on itself"
  run "$AQ" set w after=lv-51
  assert_failure
  assert_output --partial "--after lv-51: w would wait in a cycle (w -> lv-51 -> lv-3)"
  "$AQ" set other row=level:lv-60 after=w >/dev/null
  run "$AQ" set w after=lv-60
  assert_failure
  assert_output --partial "--after lv-60: w would wait in a cycle (w -> lv-60 -> w)"
  # The path back runs through a board gate and then an item's wait, for a set and for a return's gate.
  run "$AQ" set w after=lv-61
  assert_failure
  assert_output --partial "--after lv-61: w would wait in a cycle (w -> lv-61 -> lv-60 -> w)"
  run "$AQ" return w --why "back" --gate after/lv-61
  assert_failure
  assert_output --partial "cannot return w behind after/lv-61: it closes a cycle (lv-3 -> lv-61 -> lv-60 -> w)"
  # An add that takes the row w waits on cannot wait on w.
  run "$AQ" add --project level --slug taker --takes lv-50 --after w "feat(menu): taker"
  assert_failure
  assert_output --partial "--after w: taker would wait in a cycle (taker -> w -> lv-50)"
  [ "$(field "$(item queued w)" after)" = lv-50 ]
  # Back on the board, its row waits on the same row.
  "$AQ" set other after= >/dev/null
  : > "$NOTES_FIXTURE/calls.log"
  run "$AQ" return w --why "back"
  assert_success
  assert_called "tag --add after/lv-50 lv-3"
}

# ar-10810: a return hands its taken rows back, so its gate may wait on a row that waits on one of them.
@test "a return takes a gate on a row that waits on a row the item took" {
  story_notes
  jq -n '{rows: [{id: "lv-3", state: "doing", tags: []}, {id: "lv-70", state: "doing", tags: []}, {id: "lv-71", state: "open", tags: ["after/lv-70"]}]}' > "$NOTES_FIXTURE/board.json"
  echo 3 > "$NOTES_FIXTURE/story.seq"
  "$AQ" add --project level --slug w "feat(menu): waiter" >/dev/null
  sed -i '/^---$/i takes: level:lv-70' "$(item queued w)"
  [ "$(field "$(item queued w)" takes)" = level:lv-70 ]
  # NEGATIVE CONTROL: the item keeps its taken rows through a set, so the same wait is a cycle there.
  run "$AQ" set w after=lv-71
  assert_failure
  assert_output --partial "--after lv-71: w would wait in a cycle (w -> lv-71 -> lv-70)"
  : > "$NOTES_FIXTURE/calls.log"
  run "$AQ" return w --why "back" --gate after/lv-71
  assert_success
  assert_called "tag --add after/lv-71 lv-3"
}

# ar-10087: four validate items had after: cleared; each read free, was picked every pass, and start refused it.
@test "set after= refuses to leave a validate item no author, and a validate item with none reads dead" {
  "$AQ" add --project game --slug a --running "a" >/dev/null
  "$AQ" add --project game --slug v --tags validate --after a "validate a" >/dev/null
  run "$AQ" set v after=
  assert_failure
  assert_output --partial "v is a validate item: after= leaves it no author to review"
  [ "$(field "$(item queued v)" after)" = a ]
  # One written by hand reads dead, so no pass picks it.
  sed -i 's/^after: .*/after: /' "$(item queued v)"
  assert_equal "$("$AQ" show v --json | jq -r '.hold')" 'a validate item whose after: names no author item, so it validates nothing: dead (drop it: agent-queue drop v --why "<its author closed, or its PR landed>")'
  # A tags= in the same call counts, and an add with no --after is refused the same way.
  "$AQ" add --project game --slug q --after a "q" >/dev/null
  run "$AQ" set q tags=validate after=
  assert_failure
  assert_output --partial "q is a validate item"
  run "$AQ" add --project game --slug w --tags validate "validate nothing"
  assert_failure
  assert_output --partial "validates nothing"
  # NEGATIVE CONTROL: a plain item may clear its after:.
  "$AQ" add --project game --slug p --after a "p" >/dev/null
  run "$AQ" set p after=
  assert_success
  [ -z "$(field "$(item queued p)" after)" ]
}

@test "a list after: holds until every slug closed ok and names the live ones and a dead one first" {
  "$AQ" add --project game --slug a --running "a" >/dev/null
  "$AQ" add --project game --slug b --running "b" >/dev/null
  legacy both "after: a b" --project game "both"
  f="$(item queued both)"; sed -i 's/^queued: .*/queued: 2026-11-03T08:00:00Z/' "$f"
  run bash -c "'$AQ' list --json | jq -r 'select(.slug == \"both\") | .hold'"
  assert_output "after a b"
  run "$AQ" bump both urgent
  assert_output --partial "both is held after a b: it starts when those land"
  "$AQ" move a done --status ok >/dev/null
  # One of two closed ok: it still holds on the other.
  run bash -c "'$AQ' show both --json | jq -r '.hold, .ready // \"none\"'"
  assert_output $'after b\nnone'
  "$AQ" move b done --status ok >/dev/null
  [ "$("$AQ" next --json | jq -r .slug)" = both ]
  "$AQ" set a finished=2026-11-03T12:00:00Z >/dev/null
  "$AQ" set b finished=2026-11-03T13:00:00Z >/dev/null
  # ready is the latest finish of the list, through list and show alike.
  run bash -c "'$AQ' list --json | jq -r 'select(.slug == \"both\") | .ready'"
  assert_output 2026-11-03T13:00:00Z
  run bash -c "'$AQ' show both --json | jq -r '.hold // \"none\", .ready'"
  assert_output $'none\n2026-11-03T13:00:00Z'
  # A dead slug in the list is named even while another is live: it never releases.
  "$AQ" add --project game --slug c "c" >/dev/null
  "$AQ" add --project game --slug x "x" >/dev/null
  legacy two "after: c x" --project game --from shepherd "two"
  "$AQ" move x done --status failed >/dev/null
  run bash -c "'$AQ' list --json | jq -r 'select(.slug == \"two\") | .hold'"
  assert_output "after x closed failed, dead: it never releases (queue x again, or set after= without it); who closed it and why: agent-queue show x"
}

@test "at: tags hold until their time, other tags are labels" {
  legacy later "tags: at:18:00 ui" --project game --priority high "b"
  "$AQ" add --project game --slug now --tags ui "c"
  AGENT_QUEUE_NOW=12:00 run "$AQ" next --json
  [ "$(jq -r .slug <<<"$output")" = now ]
  AGENT_QUEUE_NOW=18:30 run "$AQ" next --json
  [ "$(jq -r .slug <<<"$output")" = later ]
}

@test "a night tag is a label: it holds nothing at any hour" {
  "$AQ" add --project game --slug tonight --tags night "a"
  # An hour inside the old night window and one outside it: the tag holds at none of them.
  for hour in 02:00 03:59 12:00; do
    AGENT_QUEUE_NOW=$hour run "$AQ" next --json
    [ "$(jq -r .slug <<<"$output")" = tonight ]
    [ "$(AGENT_QUEUE_NOW=$hour "$AQ" show tonight --json | jq -r '.hold // "none"')" = none ]
  done
}

@test "a dated at: tag holds across days until its moment; at:HH:MM alone does not" {
  legacy tomorrow "tags: at:2026-11-05T09:00" --project game "a"
  legacy clock "tags: at:09:00" --project game "b"
  # 16:00 the day before: the time-of-day tag has passed, the dated one holds.
  AGENT_QUEUE_NOW=2026-11-04T16:00 run "$AQ" next --json
  [ "$(jq -r .slug <<<"$output")" = clock ]
  "$AQ" move clock done --status cancelled
  AGENT_QUEUE_NOW=2026-11-04T16:00 run "$AQ" next --json
  assert_failure
  AGENT_QUEUE_NOW=2026-11-05T08:59 run "$AQ" next --json
  assert_failure
  AGENT_QUEUE_NOW=2026-11-05T09:00 run "$AQ" next --json
  [ "$(jq -r .slug <<<"$output")" = tomorrow ]
  run "$AQ" add --project game --tags "at:2026-13-01T09:00" "x"
  assert_failure; assert_output --partial "at:YYYY-MM-DDTHH:MM"
}

@test "an ask: tag holds an item until that agent-ask is answered, with that option when one is named (ar-455)" {
  export AGENT_ASK_ROOT="$SANDBOX/asks"; mkdir -p "$AGENT_ASK_ROOT/game"
  ask() { printf 'id: %s\nstatus: %s\nanswer: %s\nanswered_by: %s\n' "$1" "$2" "${3:-}" "${4:-}" > "$AGENT_ASK_ROOT/game/$1.md"; }
  # add refuses a malformed tag and an id no ask file has, so the gate is never silently open or shut.
  for t in "ask:" "ask:../x" "ask:a1=" "ask:a1"; do
    run "$AQ" add --project game --slug nope --tags "$t" "x"
    assert_failure
  done
  ask a1 pending
  legacy money "tags: ask:a1=a" --project game "go live"
  run "$AQ" next --json
  assert_failure
  run "$AQ" next --json
  assert_failure
  ask a1 answered 'b. stay on paper'
  run "$AQ" next --json
  assert_failure
  ask a1 cancelled
  run "$AQ" next --json
  assert_failure
  # Any answer releases it, the judge's and an agent's too (agent-ask decides who may answer).
  ask a1 answered 'a' judge
  run "$AQ" next --json
  [ "$(jq -r .slug <<<"$output")" = money ]
  ask a1 answered 'A, go live' agent
  run "$AQ" next --json
  [ "$(jq -r .slug <<<"$output")" = money ]
  ask a2 pending
  legacy any "tags: ask:a2" --project game --priority urgent "any answer"
  ask a2 answered 'whatever'
  run "$AQ" next --json
  [ "$(jq -r .slug <<<"$output")" = any ]
}

# 2026-11-07: can-we-get-cloud-vast-clarke-p3-live queued behind an ask the judge had answered, and
# upwork-p2..p5 behind one later cancelled; neither ask could ever release them.
# 2026-11-08: upwork-p2 sat behind a bare tag on an ask whose option c meant stop, so c would have started it.
@test "an ask: tag may list several releasing options, and must name them when the ask offers options" {
  export AGENT_ASK_ROOT="$SANDBOX/asks"; mkdir -p "$AGENT_ASK_ROOT/game"
  ask() { printf 'id: %s\nstatus: %s\nanswer: %s\nanswered_by: %s\noptions: a|b|c\n' "$1" "$2" "${3:-}" "${4:-}" > "$AGENT_ASK_ROOT/game/$1.md"; }
  ask o1 pending
  run "$AQ" add --project game --slug bare --tags "ask:o1" "x"
  assert_failure
  assert_output --partial 'that ask offers a,b,c'
  # A board gate naming no option (a decision sheet's line or project line) is the human's while the ask is
  # pending (plan mighty-dawn P14); an item tag naming one is still refused (negative control).
  run "$AQ" gate --json ask/o1/line
  assert_equal "$(jq -r .state <<<"$output")" pending
  run "$AQ" gate --json ask/o1/project
  assert_equal "$(jq -r .state <<<"$output")" pending
  run "$AQ" gate --json ask/o1/lien
  assert_equal "$(jq -r .state <<<"$output")" dead
  run "$AQ" add --project game --slug typo --tags "ask:o1=line" "x"
  assert_failure
  assert_output --partial 'that ask offers a,b,c'
  legacy go "tags: ask:o1=a+b" --project game "go"
  # Negative control: an option the tag does not list holds, and says so for row-state (and starved) to read.
  ask o1 answered 'c' human
  run "$AQ" next --json
  assert_failure
  run "$AQ" list --state queued
  assert_output --partial 'answered c, not a+b'
  ask o1 answered 'B, the other' human
  run "$AQ" next --json
  [ "$(jq -r .slug <<<"$output")" = go ]
  # 2026-11-12: a free-text answer, whose first word names no option, is the human's own answer and releases.
  ask o1 answered 'Neither: shape the whole bowl' human
  run "$AQ" next --json
  [ "$(jq -r .slug <<<"$output")" = go ]
  # Free text releases only what the ask offers: a decision sheet's line gate, no option, reads dead on it, so
  # fleet-dispatch settles each line (plan naur P4); an offered option on the same answer still releases.
  run "$AQ" gate --json ask/o1/line
  assert_equal "$(jq -r .state <<<"$output")" dead
  run "$AQ" gate --json ask/o1/a
  assert_equal "$(jq -r .state <<<"$output")" clear
  # A sheet answer opening with the gate's own word picks no line: line and project read dead on it (mighty-dawn P14).
  ask o1 answered 'project lab inbox' human
  run "$AQ" gate --json ask/o1/project
  assert_equal "$(jq -r .state <<<"$output")" dead
  ask o1 answered 'line 3 start' human
  run "$AQ" gate --json ask/o1/line
  assert_equal "$(jq -r .state <<<"$output")" dead
  # Only a sheet's words: an ask that offers project, or offers no options, releases on an answer naming it.
  printf 'id: o2\nstatus: answered\nanswer: project\nanswered_by: human\noptions: Project: start it|skip\n' > "$AGENT_ASK_ROOT/game/o2.md"
  run "$AQ" gate --json ask/o2/project
  assert_equal "$(jq -r .state <<<"$output")" clear
  # Negative control: the other option it offers still reads dead for project.
  printf 'id: o2\nstatus: answered\nanswer: skip\nanswered_by: human\noptions: Project: start it|skip\n' > "$AGENT_ASK_ROOT/game/o2.md"
  run "$AQ" gate --json ask/o2/project
  assert_equal "$(jq -r .state <<<"$output")" dead
  printf 'id: o3\nstatus: answered\nanswer: line 2 first\nanswered_by: human\n' > "$AGENT_ASK_ROOT/game/o3.md"
  run "$AQ" gate --json ask/o3/line
  assert_equal "$(jq -r .state <<<"$output")" clear
  # Negative control: an empty answer still holds.
  ask o1 answered '' human
  run "$AQ" next --json
  assert_failure
}

# drop's guard (cancelverbs.rs guard) holds exactly the active items from the human or a #requested row.
@test "drop's guard holds the items the human asked for, and no other" {
  "$AQ" add --project game --slug typed --from human "chore(x): the human typed it" >/dev/null
  "$AQ" add --project game --from board:game:g2-9 --slug asked --tags "ui requested" "chore(x): a #requested row" >/dev/null
  "$AQ" add --project game --from shepherd --slug agents "chore(x): an agent's own" >/dev/null
  # An empty from: must not hand its tags (requested) to the from field.
  "$AQ" add --project game --from shepherd --slug nofrom --tags requested "chore(x): an empty from" >/dev/null
  sed -i 's/^from: .*/from: /' "$(ls "${AGENT_QUEUE_DIR:-$HOME/.agent/queue}"/queued/*-nofrom.md)"
  "$AQ" add --project game --slug closed --from human "chore(x): closed by the human" >/dev/null
  "$AQ" move closed done --status ok >/dev/null
  local s
  for s in typed asked nofrom; do
    run env CLAUDE_CODE_SESSION_ID=sid-1 "$AQ" drop "$s" --why "a test"
    assert_failure; assert_output --partial "$s is work the human asked for"
  done
  run env CLAUDE_CODE_SESSION_ID=sid-1 "$AQ" drop agents --why "a test"
  assert_success
}

# agent-ask reads holds on every card and answer through ask-holds, which reads the header lines
# alone: it must name exactly what list --json's tags do, and nothing from a done item.
@test "ask-holds lists each active item held on an ask, as list --json's tags have them" {
  export AGENT_ASK_ROOT="$SANDBOX/asks"; mkdir -p "$AGENT_ASK_ROOT/game"
  for i in h1 h2; do printf 'id: %s\nstatus: pending\noptions: a|b\n' "$i" > "$AGENT_ASK_ROOT/game/$i.md"; done
  legacy one "tags: ui ask:h1=a+b" --project game "one"
  legacy two "tags: ask:h1=a ask:h2=b" --project game "two"
  "$AQ" add --project game --slug free "no ask"
  legacy gone "tags: ask:h2=a" --project game "gone"
  "$AQ" drop gone >/dev/null
  run "$AQ" ask-holds
  assert_success
  assert_equal "$(sort <<<"$output")" "$(printf 'one\th1\ta+b\ntwo\th1\ta\ntwo\th2\tb')"
  assert_equal "$(sort <<<"$output")" "$("$AQ" list --json | jq -r '.slug as $s | (.tags // "") | split(" ")[]
    | select(startswith("ask:")) | .[4:] | [$s, split("=")[0], (split("=")[1] // "")] | @tsv' | sort)"
  run "$AQ" ask-holds h2
  assert_output "$(printf 'two\th2\tb')"
  run "$AQ" ask-holds nope
  assert_success
  assert_output ''
}

@test "an ask: tag refuses an option the ask does not offer, which could never match an answer" {
  export AGENT_ASK_ROOT="$SANDBOX/asks"; mkdir -p "$AGENT_ASK_ROOT/game"
  printf 'id: o2\nstatus: pending\noptions: go|stop-burst+do-bridge|steps done, verify it\n' > "$AGENT_ASK_ROOT/game/o2.md"
  for t in ask:o2=goo ask:o2=go+ ask:o2=go++steps ask:o2=do-bridge; do
    run "$AQ" add --project game --slug nope --tags "$t" "x"
    assert_failure; assert_output --partial 'that ask offers go,stop-burst+do-bridge,steps done, verify it'
  done
  # Negative controls: a real option in any case, a slug holding a +, and a multi-word option by its first word.
  legacy one "tags: ask:o2=GO" --project game "x"
  legacy two "tags: ask:o2=stop-burst+do-bridge+go" --project game "x"
  legacy three "tags: ask:o2=steps" --project game "x"
  # An ask with no options has nothing to check a name against.
  printf 'id: o3\nstatus: pending\n' > "$AGENT_ASK_ROOT/game/o3.md"
  legacy four "tags: ask:o3=anything" --project game "x"
}

@test "add and set tags= refuse an ask that can never release the item: cancelled, another option" {
  export AGENT_ASK_ROOT="$SANDBOX/asks"; mkdir -p "$AGENT_ASK_ROOT/game"
  ask() { printf 'id: %s\nstatus: %s\nanswer: %s\nanswered_by: %s\n' "$1" "$2" "${3:-}" "${4:-}" > "$AGENT_ASK_ROOT/game/$1.md"; }
  ask dead cancelled
  ask judged answered a judge
  ask other answered 'b, stay' human
  for t in ask:dead ask:other=a; do
    run "$AQ" add --project game --slug nope --tags "$t" "x"
    assert_failure; assert_output --partial 'can never release it'
  done
  # Negative control: a pending ask, and the human's answer naming that option, are accepted.
  ask live pending
  legacy p3 "tags: tier3 ask:live=a" --project game "go live"
  ask yes answered 'a' human
  legacy p4 "tags: ask:yes=a" --project game "the next"
  # The judge's answer naming that option releases it too, so it is accepted.
  legacy p5 "tags: ask:judged=a" --project game "the judged next"
  # Re-pointing an item off a dead ask goes through set, which checks the same way.
  run "$AQ" set p3 tags="tier3 ask:dead"
  assert_failure; assert_output --partial 'can never release it (cancelled)'
  "$AQ" set p3 tags="tier3 ask:yes=a"
}

@test "a needs:cluster tag is accepted on add and on set tags=, and any other needs: word is refused (ar-5944)" {
  run "$AQ" add --project game --slug cl-a --tags "needs:cluster" "reads the cluster"
  assert_success
  run "$AQ" add --project game --slug cl-b --tags "needs:gpu" "x"
  assert_failure; assert_output --partial 'a needs tag is needs:cluster'
  # set refuses weight= (not settable), so a session keeps its own item on the workstation with the tag.
  run "$AQ" set cl-a weight=heavy
  assert_failure
  run "$AQ" set cl-a tags="size/s needs:cluster"
  assert_success
  run "$AQ" set cl-a tags="needs:cpu"
  assert_failure; assert_output --partial 'a needs tag is needs:cluster'
  # needs:workflow-scope (ar-8572): dispatch's mark for an item whose PR changes .github/workflows.
  run "$AQ" set cl-a tags="size/s needs:workflow-scope"
  assert_success
}

@test "a board gate on an item is refused by add and set tags= with its queue form, and an item that has one is held, not started (ar-6837)" {
  run "$AQ" add --project game --slug bg-a --tags "at/2026-11-30/0900" "x"
  assert_failure; assert_output --partial "use at:2026-11-30T09:00"
  run "$AQ" add --project game --slug bg-b --tags "rbw/infra/key" "x"
  assert_failure; assert_output --partial "use rbw:infra/key"
  run "$AQ" add --project game --slug bg-e --tags "pr/o/r/7" "x"
  assert_failure; assert_output --partial "use pr:o/r#7"
  run "$AQ" add --project game --slug bg-f --tags "nightly/repo/2026-11-30" "x"
  assert_failure; assert_output --partial "use at:2026-11-30T00:00,nightly:repo"
  run "$AQ" add --project game --slug bg-g --tags "ask/" "x"
  assert_failure; assert_output --partial "which an item does not read"
  run "$AQ" add --project game --slug bg-h --tags "after/some-row" "x"
  assert_failure; assert_output --partial "which an item does not read"
  run "$AQ" add --project game --slug bg-c "x"
  assert_success
  run "$AQ" set bg-c tags="at/0900"
  assert_failure; assert_output --partial "use at:09:00"
  run "$AQ" set bg-c tags="size/s"
  assert_success
  # Negative control: an item filed before the refusal, past check_tags, is held and never starts.
  legacy bg-d "tags: at/2026-11-30/0900" --project game "d"
  run bash -c "'$AQ' show bg-d --json | jq -r .hold"
  assert_output --partial "at/2026-11-30/0900 (not in the queue form"
}

@test "a hold: tag holds an item while agent-hold holds that resource, whoever asks (ar-613)" {
  export AGENT_HOLD_DIR="$SANDBOX/holds"
  for t in "hold:" "hold:../x" "hold:a/b" "hold:.."; do
    run "$AQ" add --project game --slug nope --tags "$t" "x"
    assert_failure; assert_output --partial "hold:<resource>"
  done
  legacy forms "tags: hold:mac-desktop" --project game "fill the store forms"
  run "$AQ" next --json
  [ "$(jq -r .slug <<<"$output")" = forms ]
  # A claim by another session holds it, and so does one by the asker: the item's own session is not the claimer.
  "$REPO_ROOT/.local/bin/agent-hold" claim mac-desktop --by unity-agent-6 "steam forms" >/dev/null
  run "$AQ" next --json
  assert_failure
  run "$AQ" list --state queued
  assert_output --partial "hold:mac-desktop (since"
  assert_output --partial "by unity-agent-6: steam forms)"
  run env TMUX=x "$AQ" next --json
  assert_failure
  # Asked from the claimer's own directory with no tmux, agent-hold would name the caller unity-agent-6.
  mkdir -p "$SANDBOX/unity-agent-6"; cd "$SANDBOX/unity-agent-6"
  run env -u TMUX "$AQ" next --json
  assert_failure
  cd "$SANDBOX"
  # set tags= is checked like add.
  run "$AQ" set forms "tags=hold:a/b"
  assert_failure; assert_output --partial "hold:<resource>"
  "$REPO_ROOT/.local/bin/agent-hold" release mac-desktop --by unity-agent-6 >/dev/null
  run "$AQ" next --json
  [ "$(jq -r .slug <<<"$output")" = forms ]
}

@test "an rbw: tag holds an item until rbw lists that folder and name, and locked rbw holds it" {
  # A fake rbw: unlocked unless rbw.locked exists, and list prints rbw.list. Never the real one.
  printf '#!/usr/bin/env bash\necho "rbw $*" >> "%s/rbw.calls"\n[ ! -e /dev/fd/8 ] || echo "rbw $*" >> "%s/rbw.lockfd"\nflock -n -x "$AGENT_QUEUE_DIR/.lock" true || echo "rbw $*" >> "%s/rbw.underlock"\ncase "$1" in\n  unlocked) [ ! -e "%s/rbw.locked" ] ;;\n  list) cat "%s/rbw.list" ;;\n  *) exit 9 ;;\nesac\n' \
    "$SANDBOX" "$SANDBOX" "$SANDBOX" "$SANDBOX" "$SANDBOX" > "$SANDBOX/rbw-fake"
  chmod +x "$SANDBOX/rbw-fake"
  export AGENT_QUEUE_RBW="$SANDBOX/rbw-fake"
  # Each read below sees a changed rbw, so none answers from the listing's TTL file (ar-9143).
  export AGENT_QUEUE_PR_TTL=0
  printf 'trading\tkalshi-key\nother\tmanifold-key\n' > "$SANDBOX/rbw.list"
  for t in "rbw:" "rbw:trading" "rbw:trading/" "rbw:/"; do
    run "$AQ" add --project game --slug nope --tags "$t" "x"
    assert_failure; assert_output --partial "rbw:<folder>/<name>"
  done
  legacy deploy-key "tags: rbw:trading/manifold-key" --project game "deploy the manifold key"
  # Same name in another folder, and a prefix of a listed name, do not release it.
  run "$AQ" next --json
  assert_failure
  run "$AQ" list --state queued
  assert_output --partial "rbw:trading/manifold-key (not in rbw yet)"
  printf 'trading\tmanifold-key-old\n' >> "$SANDBOX/rbw.list"
  run "$AQ" next --json
  assert_failure
  printf 'trading\tmanifold-key\n' >> "$SANDBOX/rbw.list"
  : > "$SANDBOX/rbw.locked"
  run "$AQ" list --state queued
  assert_output --partial "rbw:trading/manifold-key (rbw locked or missing)"
  run env AGENT_QUEUE_RBW="$SANDBOX/no-such-rbw" "$AQ" next --json
  assert_failure
  rm "$SANDBOX/rbw.locked"
  mv "$SANDBOX/rbw.list" "$SANDBOX/rbw.list.ok"   # list fails while unlocked
  run "$AQ" list --state queued
  assert_output --partial "rbw:trading/manifold-key (rbw list failed)"
  mv "$SANDBOX/rbw.list.ok" "$SANDBOX/rbw.list"
  run "$AQ" next --json
  [ "$(jq -r .slug <<<"$output")" = deploy-key ]
  # A read asks rbw only after it lets the lock go (ar-2427), and so does every writer: an add reads its
  # holds before the lock, and a move back to queued reads none (the item waits there held), so an
  # rbw-agent rbw starts never holds the lock for good.
  [ ! -e "$SANDBOX/rbw.underlock" ]
  "$AQ" add --project game --slug held --tags "rbw:trading/no-such-key" "held" >/dev/null
  "$AQ" add --project game --running --slug first --tags "rbw:trading/no-such-key" "first" >/dev/null
  "$AQ" move first queued >/dev/null
  assert_equal "$("$AQ" list --state queued --json | jq -r 'select(.slug == "first") | .hold')" "rbw:trading/no-such-key (not in rbw yet)"
  [ -s "$SANDBOX/rbw.calls" ]
  [ ! -e "$SANDBOX/rbw.underlock" ]
  [ ! -e "$SANDBOX/rbw.lockfd" ]
  # Only the read-only verbs ran: never get, unlock or sync.
  run grep -cvE '^rbw (unlocked|list --fields folder,name)$' "$SANDBOX/rbw.calls"
  assert_output 0
}

# ar-2474: an entry in no folder is rbw:/<name> (rbw lists it with an empty folder).
@test "an rbw:/<name> tag names a folderless entry: held until rbw lists it with no folder, a foldered twin does not release it" {
  printf '#!/usr/bin/env bash\ncase "$1" in\n  unlocked) exit 0 ;;\n  list) cat "%s/rbw.list" ;;\n  *) exit 9 ;;\nesac\n' "$SANDBOX" > "$SANDBOX/rbw-fake"
  chmod +x "$SANDBOX/rbw-fake"
  export AGENT_QUEUE_RBW="$SANDBOX/rbw-fake"
  printf 'trading\tfreellmapi-key\n' > "$SANDBOX/rbw.list"
  legacy llm-key "tags: rbw:/freellmapi-key" --project game "deploy the freellmapi key"
  run "$AQ" list --state queued
  assert_output --partial "rbw:/freellmapi-key (not in rbw yet)"
  run "$AQ" next --json
  assert_failure
  printf '\tfreellmapi-key\n' >> "$SANDBOX/rbw.list"
  # Within the TTL a read answers from the listing's file, so the key added just now shows one window late (ar-9143).
  run "$AQ" next --json
  assert_failure
  run env AGENT_QUEUE_PR_TTL=0 "$AQ" next --json
  [ "$(jq -r .slug <<<"$output")" = llm-key ]
}

# ar-7769: the vault is on the tools lease holder, and the fleet lease holder that runs dispatch may have
# no rbw (razer-laptop read every #rbw/ gate as "rbw locked or missing").
@test "an rbw gate is read on the tools lease holder: clears once the entry is listed there, holds by name until then" {
  # Each machine's rbw reads its own fixture dir: this one's is locked, vault-host's (the ssh stub's) is unlocked.
  # Here it is AGENT_QUEUE_RBW; the holder runs the rbw on its own PATH, the same fake.
  printf '#!/usr/bin/env bash\necho "rbw $*" >> "$NOTES_FIXTURE/rbw.calls"\ncase "$1" in\n  unlocked) [ ! -e "$NOTES_FIXTURE/rbw.locked" ] ;;\n  list) cat "$NOTES_FIXTURE/rbw.list" ;;\n  *) exit 9 ;;\nesac\n' > "$SANDBOX/rbw-fake"
  chmod +x "$SANDBOX/rbw-fake"
  cp "$SANDBOX/rbw-fake" "$SANDBOX/bin/rbw"
  export AGENT_QUEUE_RBW="$SANDBOX/rbw-fake"
  sandbox_fleet vault-host
  : > "$NOTES_FIXTURE/rbw.locked"
  printf 'trading\tkalshi-key\n' > "$SANDBOX/vault-host/rbw.list"
  st() { jq -r --arg t "$1" 'select(.tag == $t) | "\(.state)|\(.why)"' <<<"$output"; }
  # Negative control: while this machine holds the tools lease, its own locked rbw is the one read.
  run "$AQ" gate --json rbw/trading/kalshi-key
  assert_failure 3
  [ "$(st rbw/trading/kalshi-key)" = "pending|rbw trading/kalshi-key (rbw locked or missing)" ]
  [ ! -e "$SANDBOX/vault-host/rbw.calls" ]
  # vault-host holds it: one ssh there serves every rbw tag, a listed entry clears, a missing one holds by name.
  export FLEET_LEASE_TOOLS_HOLDER=vault-host
  run "$AQ" gate --json rbw/trading/kalshi-key rbw/trading/manifold-key
  assert_failure 3
  [ "$(st rbw/trading/kalshi-key)" = "clear|" ]
  [ "$(st rbw/trading/manifold-key)" = "pending|rbw trading/manifold-key (not in rbw yet)" ]
  [ "$(grep -c '^ssh .*192.0.2.40' "$NOTES_FIXTURE/calls.log")" = 1 ]
  [ "$(grep -c '^rbw list' "$SANDBOX/vault-host/rbw.calls")" = 1 ]
  [ "$(grep -c '^rbw' "$NOTES_FIXTURE/rbw.calls")" = 1 ]   # the negative control's one unlocked, nothing since
  # The holder's list failing, its rbw locked, the holder down, off the roster or unknown: the gate holds and says which.
  mv "$SANDBOX/vault-host/rbw.list" "$SANDBOX/vault-host/rbw.list.ok"
  run "$AQ" gate --json rbw/trading/kalshi-key
  [ "$(st rbw/trading/kalshi-key)" = "pending|rbw trading/kalshi-key (rbw list failed on vault-host)" ]
  mv "$SANDBOX/vault-host/rbw.list.ok" "$SANDBOX/vault-host/rbw.list"
  : > "$SANDBOX/vault-host/rbw.locked"
  run "$AQ" gate --json rbw/trading/kalshi-key
  [ "$(st rbw/trading/kalshi-key)" = "pending|rbw trading/kalshi-key (rbw locked or missing on vault-host)" ]
  : > "$SANDBOX/vault-host/down"
  run "$AQ" gate --json rbw/trading/kalshi-key
  [[ "$(st rbw/trading/kalshi-key)" == "pending|"*"vault-host, the tools lease holder, did not answer"* ]]
  FLEET_LEASE_TOOLS_HOLDER=gone-host run "$AQ" gate --json rbw/trading/kalshi-key
  [[ "$(st rbw/trading/kalshi-key)" == "pending|"*"gone-host, the tools lease holder, is not in the fleet roster"* ]]
  FLEET_LEASE_TOOLS_HOLDER=none run "$AQ" gate --json rbw/trading/kalshi-key
  [[ "$(st rbw/trading/kalshi-key)" == "pending|"*"no machine is known to hold the tools lease"* ]]
}

# queue-held-to-board (ar-3121): a row waits on its gate on the board, so gate is the queue's own
# hold_for read through each board form, plus the row lookup for after/.
@test "gate answers each board form clear, pending or dead in hold_for's words, one rbw list for every rbw tag" {
  gate_rbw
  export AGENT_ASK_ROOT="$SANDBOX/asks"; mkdir -p "$AGENT_ASK_ROOT/game"
  ask() { printf 'id: %s\nstatus: %s\nanswer: %s\nanswered_by: %s\noptions: a|b\n' "$1" "$2" "${3:-}" "${4:-}" > "$AGENT_ASK_ROOT/game/$1.md"; }
  ask a1 pending
  ask a2 answered 'a' judge
  ask a3 answered 'b, sure' human
  mkdir -p "$HOME/.cache/agent-queue/pr" && echo MERGED > "$HOME/.cache/agent-queue/pr/o_r_7"
  run "$AQ" gate --json '#rbw/infra/x' rbw/infra/y rbw/other/z at/1100 at/1300 at/2599 at/2026-01-02/0900 \
    ask/a1/a ask/a2/a ask/a3 ask/a3/a pr/o/r/7 size/s
  assert_failure 3
  st() { jq -r --arg t "$1" 'select(.tag == $t) | "\(.state)|\(.why)|\(.queue)"' <<<"$output"; }
  [ "$(st rbw/infra/x)" = "clear||rbw:infra/x" ]
  [ "$(st rbw/infra/y)" = "pending|rbw infra/y (not in rbw yet)|rbw:infra/y" ]
  [ "$(st at/1100)" = "clear||at:11:00" ]
  [ "$(st at/1300)" = "pending|at 13:00|at:13:00" ]
  [[ "$(st at/2599)" == dead"|"*"a time tag is at:HH:MM"* ]]
  [ "$(st at/2026-01-02/0900)" = "clear||at:2026-01-02T09:00" ]
  [[ "$(st ask/a1/a)" == "pending|ask a1=a (pending)|ask:a1=a" ]]
  # A judge's answer releases the gate like the human's.
  [ "$(st ask/a2/a)" = "clear||ask:a2=a" ]
  # No option named on an ask that offers some: every option releases it.
  [ "$(st ask/a3)" = "clear||ask:a3=a+b" ]
  [[ "$(st ask/a3/a)" == dead"|"*"answered b"* ]]
  [ "$(st pr/o/r/7)" = "clear||pr:o/r#7" ]
  [ "$(st size/s)" = "none||" ]
  # Three rbw tags, one list.
  [ "$(grep -c '^rbw list' "$SANDBOX/rbw.calls")" = 1 ]
  run "$AQ" gate rbw/infra/x at/1100 size/s
  assert_success
  assert_line "clear    rbw/infra/x"
}

# The board's "held until" label (notes-cli at_gate::held_until) reads the same fixture, so a row
# the board shows held is one this gate holds, and the label clears when the gate does.
@test "gate holds each #at/ row of the shared fixture exactly while the board would label it held" {
  local tag now want state exp n=0
  while IFS=$'\t' read -r tag now want; do
    [[ -z "$tag" || "$tag" == \#* ]] && continue
    state=$(AGENT_QUEUE_NOW="$now" "$AQ" gate --json "$tag" | jq -r .state)
    # A refused row never opens: the gate calls it dead, so dispatch holds the row (ar-10069: it read none and started).
    case "$want" in -) exp=clear ;; refused) exp=dead ;; *) exp=pending ;; esac
    [ "$state" = "$exp" ] || { echo "$tag at $now: $state, fixture says $want"; return 1; }
    n=$((n + 1))
  done < "$REPO_ROOT/tests/fixtures/at-gates.tsv"
  [ "$n" -ge 6 ]
  # ar-10069: a date-only tag read none, so dispatch started its row a week early; dead holds it and names the hour.
  run "$AQ" gate --json at/2026-12-31
  assert_failure 3
  [ "$(jq -r .state <<<"$output")" = dead ] || { echo "$output"; return 1; }
  assert_output --partial "write #at/2026-12-31/HHMM"
}

@test "gate after/<row-id> reads each row by id wherever it sits, and --all answers every open row's gates" {
  gate_rbw
  # .tags is what notes lower-cases for grouping; .tags_cased is as written. A gate reads tags_cased, so
  # the ask id keeps its case (2026-11-18: every #ask/ gate on the board read "no agent-ask has that id").
  export AGENT_ASK_ROOT="$SANDBOX/asks"; mkdir -p "$AGENT_ASK_ROOT/game"
  printf 'id: AbC12x\nstatus: pending\noptions: a|b\n' > "$AGENT_ASK_ROOT/game/AbC12x.md"
  # .elsewhere is what only --id finds: a row aimed at a later version and a dropped one (the open
  # board and its done feed list neither: 2026-11-23, queue-starved tripped on both), a dup-closed one.
  jq -n '{rows: ([{id: "ar-1", state: "open", tags: ["after/ar-2", "size/s"]}, {id: "ar-2", state: "doing", tags: ["rbw/infra/x"]},
                 {id: "ar-9", state: "open", tags: ["after/ar-4"]},
                 {id: "ar-7", state: "open", tags: ["ask/abc12x/a"], tags_cased: ["ask/AbC12x/a"]}]),
          waiting: [{id: "ar-8", state: "open", tags: ["after/ar-3"]}],
          done: [{id: "ar-3", state: "done", marker: "id:ar-3 done:2026-11-01", tags: ["rbw/infra/gone"]}],
          elsewhere: [{id: "ar-4", state: "done", marker: "id:ar-4 filed:2026-11-01 dropped: on the game sheet"},
                      {id: "ar-5", state: "open", version: "v0.9.0", marker: "id:ar-5"},
                      {id: "ar-6", state: "done", marker: "id:ar-6 dup:ar-5", dup: "ar-5"},
                      {id: "ar-12", state: "done", marker: "id:ar-12 dup:ar-13", dup: "ar-13"},
                      {id: "ar-13", state: "done", marker: "id:ar-13 dup:ar-3", dup: "ar-3"},
                      {id: "ar-14", state: "done", marker: "id:ar-14 dup:ar-15", dup: "ar-15"},
                      {id: "ar-15", state: "done", marker: "id:ar-15 dup:ar-14", dup: "ar-14"}]}' > "$NOTES_FIXTURE/board.json"
  run "$AQ" gate --json after/ar-2 after/ar-3 after/ar-4 after/ar-5 after/ar-6 after/ar-404
  assert_failure 3
  st() { jq -r --arg t "$1" 'select(.tag == $t) | "\(.state)|\(.why)"' <<<"$output"; }
  [ "$(st after/ar-2)" = "pending|after ar-2 (open)" ]
  [ "$(st after/ar-3)" = "clear|" ]
  [[ "$(st after/ar-4)" == "dead|after ar-4: that row was dropped"* ]]
  [ "$(st after/ar-5)" = "pending|after ar-5 (open)" ]
  [ "$(st after/ar-6)" = "pending|after ar-6 (folded into ar-5) (open)" ]
  [[ "$(st after/ar-404)" == "dead|after ar-404: no board row"* ]]
  # Every id in one read: ar-6's dup target was asked for already.
  [ "$(grep -c '^notes board' "$NOTES_FIXTURE/calls.log")" = 1 ]
  grep -qx 'notes board --json --id ar-2 --id ar-3 --id ar-4 --id ar-5 --id ar-6 --id ar-404' "$NOTES_FIXTURE/calls.log"
  # A dup target no tag names is read too, hop by hop, and the last row's state is the gate's.
  : > "$NOTES_FIXTURE/calls.log"
  run "$AQ" gate --json after/ar-12
  assert_success
  [ "$(st after/ar-12)" = "clear|" ]
  [ "$(grep -c '^notes board --json --id' "$NOTES_FIXTURE/calls.log")" = 3 ]
  # A dup cycle ends at the hop cap, dead, never in a loop.
  run "$AQ" gate --json after/ar-14
  assert_failure 3
  [[ "$(st after/ar-14)" == "dead|after ar-14 (folded into ar-15) (folded into ar-14)"*"folded more than"* ]]
  # A feed jq cannot read is an unread board, so the gate holds pending, never dead.
  cp "$NOTES_FIXTURE/board.json" "$SANDBOX/good.json"; echo 'not json' > "$NOTES_FIXTURE/board.json"
  run "$AQ" gate after/ar-2
  assert_failure 3
  assert_output --partial "pending  after/ar-2: after ar-2 (notes board --json failed)"
  mv "$SANDBOX/good.json" "$NOTES_FIXTURE/board.json"
  # --all: the open rows' gates only, Waiting's included (ar-8's), no other tag and no closed row's: the
  # open board with Waiting, then one --id read.
  : > "$NOTES_FIXTURE/calls.log"
  run "$AQ" gate --json --all
  assert_failure 3
  [ "$(jq -sr 'map(.tag) | sort | join(" ")' <<<"$output")" = "after/ar-2 after/ar-3 after/ar-4 ask/AbC12x/a rbw/infra/x" ]
  [ "$(st ask/AbC12x/a)" = "pending|ask AbC12x=a (pending)" ]
  [ "$(grep -c '^notes board --json --waiting$' "$NOTES_FIXTURE/calls.log")" = 1 ]
  [ "$(grep -c '^notes board --json --id' "$NOTES_FIXTURE/calls.log")" = 1 ]
  # Once ar-2 closes done, ar-1's gate clears.
  jq '.done += [.rows[1] | .state = "done" | .marker = "id:ar-2 done:2026-11-18"] | .rows |= map(select(.id != "ar-2"))' \
    "$NOTES_FIXTURE/board.json" > "$SANDBOX/b.json" && mv "$SANDBOX/b.json" "$NOTES_FIXTURE/board.json"
  run "$AQ" gate after/ar-2
  assert_success
  # A board that cannot be read fails --all, so no pass reads its rows as ungated, and holds an after/.
  printf '#!/usr/bin/env bash\nexit 1\n' > "$SANDBOX/bin/notes"
  run "$AQ" gate --json --all
  assert_failure 1
  run "$AQ" gate after/ar-2
  assert_failure 3
  assert_output --partial "notes board --json failed"
}

@test "gate --all clears each #hold/ row whose id, epic or plan is granted, and the tag and an ungranted row stay held (ar-5237)" {
  gate_rbw
  export AGENT_HOLD_DIR="$SANDBOX/holds"
  "$REPO_ROOT/.local/bin/agent-hold" set critical --kind resource --by coordinator "lockdown" >/dev/null
  "$REPO_ROOT/.local/bin/agent-hold" grant critical ar-1 ar-50 plan-x >/dev/null
  jq -n '{rows: [{id: "ar-1", state: "open", text: "fix(a): one", tags: ["hold/critical"]},
                 {id: "ar-2", state: "open", text: "fix(b): two", tags: ["hold/critical", "of/ar-50"]},
                 {id: "ar-3", state: "open", text: "feat(c): P1", details: ["Phase 1 of the plan /p/plan-x.md: c"], tags: ["hold/critical"]},
                 {id: "ar-4", state: "open", text: "fix(d): four", tags: ["hold/critical", "of/ar-51"]}], done: []}' > "$NOTES_FIXTURE/board.json"
  run "$AQ" gate --json --all
  assert_failure 3
  [ "$(jq -sr 'map(select(.row == null) | "\(.tag)|\(.state)") | join(" ")' <<<"$output")" = "hold/critical|pending" ]
  [ "$(jq -sr 'map(select(.row != null) | "\(.row)|\(.state)|\(.queue)") | sort | join(" ")' <<<"$output")" = \
    "ar-1|clear|hold:critical ar-2|clear|hold:critical ar-3|clear|hold:critical" ]
  [[ "$(jq -sr 'map(select(.row == "ar-2")) | .[0].why' <<<"$output")" == "granted ar-50 by the critical hold" ]]
  # Text names the row a grant clears; no grant, no row line.
  run "$AQ" gate --all
  assert_output --partial "(row ar-1)"
  "$REPO_ROOT/.local/bin/agent-hold" release critical >/dev/null
  "$REPO_ROOT/.local/bin/agent-hold" set critical --kind resource --by coordinator "lockdown" >/dev/null
  run "$AQ" gate --json --all
  [ "$(jq -sr 'map(select(.row != null)) | length' <<<"$output")" = 0 ]
}

@test "a queued hold: item starts when its row, epic or plan is granted; an ungranted one stays held (ar-5237)" {
  export AGENT_HOLD_DIR="$SANDBOX/holds"
  legacy forms "tags: hold:critical" --project game "fill the store forms"
  legacy other "tags: hold:critical" --project game "other work"
  "$REPO_ROOT/.local/bin/agent-hold" set critical --kind resource --by coordinator "lockdown" >/dev/null
  run "$AQ" next --json
  assert_failure
  "$REPO_ROOT/.local/bin/agent-hold" grant critical forms >/dev/null
  run "$AQ" next --json
  [ "$(jq -r .slug <<<"$output")" = forms ]
  run "$AQ" list --state queued
  assert_output --partial "hold:critical (since"
}

@test "gate names the fix for a dead after/: a date or time is an at/ gate, a queue item's slug is its row (ar-4471)" {
  jq -n '{rows: [{id: "ar-1", state: "open", tags: []}], done: []}' > "$NOTES_FIXTURE/board.json"
  mkdir -p "$AGENT_QUEUE_DIR/queued"
  printf 'slug: build-it\nproject: game\nrow: game:ar-1\nqueued: 2026-11-07T01:00:00Z\n---\nbuild it\n' > "$AGENT_QUEUE_DIR/queued/20261107-010000-build-it.md"
  run "$AQ" gate --json after/2026-11-23 after/0900 after/build-it after/nothing-here
  assert_failure 3
  st() { jq -r --arg t "$1" 'select(.tag == $t) | "\(.state)|\(.why)"' <<<"$output"; }
  [ "$(st after/2026-11-23)" = "dead|after 2026-11-23: no board row has that id; a date is an at gate: #at/2026-11-23/HHMM" ]
  [ "$(st after/0900)" = "dead|after 0900: no board row has that id; a time is an at gate: #at/0900" ]
  [ "$(st after/build-it)" = "dead|after build-it: no board row has that id; build-it is a queue item, its row is #after/ar-1" ]
  [ "$(st after/nothing-here)" = "dead|after nothing-here: no board row has that id" ]
}

@test "gate names the fix for a dead after/ on an agent-ask, bare or as ask-<id>, and only for an ask that exists (ar-5747)" {
  jq -n '{rows: [], done: []}' > "$NOTES_FIXTURE/board.json"
  export AGENT_ASK_ROOT="$SANDBOX/asks"; mkdir -p "$AGENT_ASK_ROOT/game"
  printf 'id: EZJJhS\nstatus: pending\n' > "$AGENT_ASK_ROOT/game/EZJJhS.md"
  run "$AQ" gate --json after/ask-EZJJhS after/EZJJhS after/ask-Nope12
  assert_failure 3
  st() { jq -r --arg t "$1" 'select(.tag == $t) | "\(.state)|\(.why)"' <<<"$output"; }
  [ "$(st after/ask-EZJJhS)" = "dead|after ask-EZJJhS: no board row has that id; EZJJhS is an agent-ask, its gate is #ask/EZJJhS" ]
  [ "$(st after/EZJJhS)" = "dead|after EZJJhS: no board row has that id; EZJJhS is an agent-ask, its gate is #ask/EZJJhS" ]
  # Negative control: no ask has that id, so no ask fix is named.
  [ "$(st after/ask-Nope12)" = "dead|after ask-Nope12: no board row has that id" ]
}

@test "a queued item whose body's last Blocked heading is not followed by an Unblocked one holds, and has no ready (ar-4471)" {
  mkdir -p "$AGENT_QUEUE_DIR/queued"
  hdr='project: game\npriority: high\nqueued: 2026-11-07T01:00:00Z\nweight: light\n'
  printf "slug: b\n${hdr}---\ntask\n\n## Blocked 2026-11-14 (agent-11)\nneeds a login\n" > "$AGENT_QUEUE_DIR/queued/20261107-010000-b.md"
  printf "slug: u\n${hdr}---\ntask\n\n## Blocked 2026-11-14 (agent-11)\nx\n\n## Unblocked 2026-11-20 (human)\ny\n" > "$AGENT_QUEUE_DIR/queued/20261107-010001-u.md"
  printf "slug: p\n${hdr}---\ntask, mentions ## Blocked inline only\n" > "$AGENT_QUEUE_DIR/queued/20261107-010002-p.md"
  list="$("$AQ" list --json --state queued)"
  hold() { jq -r --arg s "$1" 'select(.slug == $s) | "\(.hold // "none")|\(.ready // "none")"' <<<"$list"; }
  [ "$(hold b)" = 'blocked: "## Blocked 2026-11-14 (agent-11)" in its body; a later "## Unblocked" heading releases it|none' ]
  [ "$(hold u)" = "none|2026-11-07T01:00:00Z" ]
  [ "$(hold p)" = "none|2026-11-07T01:00:00Z" ]
  # show reads the same hold as the listing.
  [ "$(jq -r .hold <<<"$("$AQ" show b --json)")" = "$(jq -r 'select(.slug == "b") | .hold' <<<"$list")" ]
}

@test "a pr: tag holds an item until gh says the PR merged, and after still holds with it" {
  export AGENT_QUEUE_PR_CACHE="$SANDBOX/pr-cache"
  # gh stub: the state for PR N is the file $SANDBOX/pr-N; every call is logged.
  gh_script "echo \"gh \$*\" >> \"$SANDBOX/gh.log\"; cat \"$SANDBOX/pr-\$3\""
  echo OPEN > "$SANDBOX/pr-7"; echo OPEN > "$SANDBOX/pr-8"
  legacy blocked "tags: pr:Org/game#7" --project game --priority urgent "a"
  "$AQ" add --project game --slug base "b"
  legacy both "after: base\ntags: pr:Org/game#8" --project game --priority urgent "c"
  run bash -c "'$AQ' list --json | jq -r 'select(.slug == \"blocked\") | .hold'"
  assert_output "pr:Org/game#7 not merged"
  [ "$("$AQ" next --json | jq -r .slug)" = base ]
  echo MERGED > "$SANDBOX/pr-7"; echo MERGED > "$SANDBOX/pr-8"
  AGENT_QUEUE_PR_TTL=0 run "$AQ" next --json
  [ "$(jq -r .slug <<<"$output")" = blocked ]
  run bash -c "'$AQ' list --json | jq -r 'select(.slug == \"both\") | .hold'"
  assert_output "after base"
  # A merged PR is cached for good: once more with gh failing makes no difference.
  gh_script 'exit 1'
  [ "$("$AQ" next --json | jq -r .slug)" = blocked ]
  run "$AQ" add --project game --tags "pr:1653" "x"
  assert_failure; assert_output --partial "pr:<owner>/<repo>#<N>"
}

@test "a pr: tag holds while gh cannot read the PR" {
  export AGENT_QUEUE_PR_CACHE="$SANDBOX/pr-cache"
  gh_script 'exit 1'
  legacy blocked "tags: pr:Org/game#9" --project game "a"
  run bash -c "'$AQ' list --json | jq -r '.hold'"
  assert_output "pr:Org/game#9 not merged"
}

# 2026-11-14: the pr: holds on home-config PRs asked gh, which sees only the GitHub mirror, on every
# pass, uncached: 5,241 failed REST calls that day, and the hold never released.
@test "a pr: tag on a Forgejo-canonical repo reads Forgejo's API, never gh, and releases on its merge" {
  export AGENT_QUEUE_PR_CACHE="$SANDBOX/pr-cache" AGENT_QUEUE_PR_TTL=0
  mkdir -p "$REPO/.forgejo/workflows"; : > "$REPO/.forgejo/workflows/mirror-to-github.yaml"
  git -C "$REPO" remote add forgejo https://git.example.test/o/game.git
  gh_script "echo \"gh \$*\" >> \"$SANDBOX/gh.log\"; exit 1"
  printf '#!/usr/bin/env bash\necho sekret\n' > "$SANDBOX/bin/rbw-fj"
  printf '#!/usr/bin/env bash\nurl=${*: -1}; echo "$url" >> "%s/fj.urls"\ncase "$url" in */pulls/5) cat "%s/fj.pr" ;; */status) echo "{\\"statuses\\": []}" ;; *) exit 22 ;; esac\n' \
    "$SANDBOX" "$SANDBOX" > "$SANDBOX/bin/curl-fj"
  chmod +x "$SANDBOX/bin/rbw-fj" "$SANDBOX/bin/curl-fj"
  export SO_CURL=curl-fj SO_RBW=rbw-fj SO_FORGEJO_HOSTS=git.example.test
  echo '{"number": 5, "state": "open", "merged": false, "head": {"sha": "h1"}}' > "$SANDBOX/fj.pr"
  legacy blocked "tags: pr:kblack0610/game#5" --project game "a"
  run bash -c "'$AQ' list --json | jq -r '.hold'"
  assert_output "pr:kblack0610/game#5 not merged"
  # Read, not failed: a failed read would cache an empty state.
  [ "$(cat "$SANDBOX/pr-cache/kblack0610_game_5")" = OPEN ] || fail "open PR read as '$(cat "$SANDBOX/pr-cache/kblack0610_game_5")'"
  echo '{"number": 5, "state": "closed", "merged": true, "merge_commit_sha": "m1", "head": {"sha": "h1"}}' > "$SANDBOX/fj.pr"
  [ "$("$AQ" next --json | jq -r .slug)" = blocked ]
  grep -qx 'https://git.example.test/api/v1/repos/o/game/pulls/5' "$SANDBOX/fj.urls" || fail "Forgejo not asked"
  ! grep -q '/status$' "$SANDBOX/fj.urls" || fail "a state read also read the head's statuses"
  [ ! -e "$SANDBOX/gh.log" ] || fail "gh was asked: $(cat "$SANDBOX/gh.log")"
}

# ar-10270: an OPEN read seconds before agent-land merged kblack0610/home-config#2502 answered every
# landed_by_other and --done-by close from the cache for its TTL, though Forgejo said merged=true.
@test "a merge proof reads Forgejo past a cached OPEN and caches MERGED (negative control: a hold keeps the TTL)" {
  export AGENT_QUEUE_PR_CACHE="$SANDBOX/pr-cache"
  mkdir -p "$REPO/.forgejo/workflows"; : > "$REPO/.forgejo/workflows/mirror-to-github.yaml"
  git -C "$REPO" remote add forgejo https://git.example.test/o/game.git
  gh_script "echo \"gh \$*\" >> \"$SANDBOX/gh.log\"; exit 1"
  printf '#!/usr/bin/env bash\necho sekret\n' > "$SANDBOX/bin/rbw-fj"
  printf '#!/usr/bin/env bash\nurl=${*: -1}; echo "$url" >> "%s/fj.urls"\ncase "$url" in */pulls/5) cat "%s/fj.pr" ;; */status) echo "{\\"statuses\\": []}" ;; *) exit 22 ;; esac\n' \
    "$SANDBOX" "$SANDBOX" > "$SANDBOX/bin/curl-fj"
  chmod +x "$SANDBOX/bin/rbw-fj" "$SANDBOX/bin/curl-fj"
  export SO_CURL=curl-fj SO_RBW=rbw-fj SO_FORGEJO_HOSTS=git.example.test
  echo '{"number": 5, "state": "closed", "merged": true, "merge_commit_sha": "m1", "head": {"sha": "h1"}}' > "$SANDBOX/fj.pr"
  mkdir -p "$SANDBOX/pr-cache"; echo OPEN > "$SANDBOX/pr-cache/kblack0610_game_5"
  legacy held "tags: pr:kblack0610/game#5" --project game "a"
  run bash -c "'$AQ' list --json | jq -r 'select(.slug == \"held\") | .hold'"
  assert_output "pr:kblack0610/game#5 not merged"
  [ ! -e "$SANDBOX/fj.urls" ] || fail "a hold asked Forgejo inside the TTL"
  "$AQ" add --project game --running --slug lb "fix(game): lb" >/dev/null
  run "$AQ" move lb done --status ok --end landed_by_other --why "landed by kblack0610/game#5: it did this"
  assert_success
  grep -qx 'https://git.example.test/api/v1/repos/o/game/pulls/5' "$SANDBOX/fj.urls" || fail "Forgejo not asked"
  assert_equal "$(cat "$SANDBOX/pr-cache/kblack0610_game_5")" MERGED
  [ ! -e "$SANDBOX/gh.log" ] || fail "gh was asked: $(cat "$SANDBOX/gh.log")"
}

@test "drop --done-by reads the PR itself past a gh open-PR list that still lists it (negative control: a hold answers from the list)" {
  export AGENT_QUEUE_PR_CACHE="$SANDBOX/pr-cache"
  gh_script "echo \"gh \$*\" >> \"$SANDBOX/gh.log\"; if [ \"\$2\" = list ]; then cat \"$SANDBOX/open\"; else cat \"$SANDBOX/pr-\$3\"; fi"
  printf '7\n' > "$SANDBOX/open"; echo MERGED > "$SANDBOX/pr-7"
  legacy held "tags: pr:Org/game#7" --project game "a"
  run bash -c "'$AQ' list --json | jq -r 'select(.slug == \"held\") | .hold'"
  assert_output "pr:Org/game#7 not merged"
  ! grep -q '^gh pr view' "$SANDBOX/gh.log" || fail "a hold viewed a PR its open list answers"
  "$AQ" add --project game --from human --slug mine "the human's phase" >/dev/null
  CLAUDE_CODE_SESSION_ID=sess-9 run "$AQ" drop mine --done-by Org/game#7 --why "its P3 did the change"
  assert_success
  grep -q '^gh pr view 7' "$SANDBOX/gh.log" || fail "the proof did not view the PR: $(cat "$SANDBOX/gh.log")"
  assert_equal "$(cat "$SANDBOX/pr-cache/Org_game_7")" MERGED
}

@test "a pr: read that fails is cached for the TTL, so a pass of lists costs one list and one view (negative control: TTL 0 asks again)" {
  export AGENT_QUEUE_PR_CACHE="$SANDBOX/pr-cache"
  gh_script "echo \"gh \$*\" >> \"$SANDBOX/gh.log\"; exit 1"
  legacy blocked "tags: pr:Org/game#9" --project game "a"
  for _ in 1 2 3; do "$AQ" list --json >/dev/null; done
  assert_equal "$(grep -c '^gh pr list' "$SANDBOX/gh.log")|$(grep -c '^gh pr view' "$SANDBOX/gh.log")" "1|1"
  AGENT_QUEUE_PR_TTL=0 "$AQ" list --json >/dev/null
  assert_equal "$(grep -c '^gh pr list' "$SANDBOX/gh.log")|$(grep -c '^gh pr view' "$SANDBOX/gh.log")" "2|2"
}

# 2026-12-08: one `pr view` per held PR every AQ_PR_TTL was 723 calls/h on the App, which ran out and
# spilled onto the human's token; the repo's open list answers every open PR in one call.
@test "five held open PRs in one repo cost one open-PR list, and a PR missing from it gets its own view (negative control: a failed list reads each PR)" {
  export AGENT_QUEUE_PR_CACHE="$SANDBOX/pr-cache"
  gh_script "echo \"gh \$*\" >> \"$SANDBOX/gh.log\"; if [ \"\$2\" = list ]; then cat \"$SANDBOX/open\"; else cat \"$SANDBOX/pr-\$3\"; fi"
  printf '%s\n' 1 2 3 4 5 > "$SANDBOX/open"
  echo MERGED > "$SANDBOX/pr-6"
  for n in 1 2 3 4 5 6; do legacy "p$n" "tags: pr:Org/game#$n" --project game "p$n"; done
  run bash -c "'$AQ' list --json | jq -r '\"\(.slug) \(.hold // \"\")\"' | sort"
  assert_output "p1 pr:Org/game#1 not merged
p2 pr:Org/game#2 not merged
p3 pr:Org/game#3 not merged
p4 pr:Org/game#4 not merged
p5 pr:Org/game#5 not merged
p6 "
  assert_equal "$(grep -c '^gh pr list -R Org/game --state open' "$SANDBOX/gh.log")" 1
  assert_equal "$(grep '^gh pr view' "$SANDBOX/gh.log" | cut -d' ' -f1-4)" "gh pr view 6"
  # An answer from a list read a minute ago is a minute old too, so a merge shows within one TTL.
  touch -d '-60 seconds' "$AGENT_QUEUE_PR_CACHE/_open_Org_game"; rm "$AGENT_QUEUE_PR_CACHE/Org_game_1"
  "$AQ" list --json >/dev/null
  assert_equal "$(stat -c %Y "$AGENT_QUEUE_PR_CACHE/Org_game_1")" "$(stat -c %Y "$AGENT_QUEUE_PR_CACHE/_open_Org_game")"
  assert_equal "$(grep -c '^gh pr list' "$SANDBOX/gh.log")" 1
  # NEGATIVE CONTROL: the list fails, so each PR is read alone and still answers right.
  : > "$SANDBOX/gh.log"; rm -rf "$AGENT_QUEUE_PR_CACHE"
  printf '%s\n' 1 2 3 4 5 | while read -r n; do echo OPEN > "$SANDBOX/pr-$n"; done
  gh_script "echo \"gh \$*\" >> \"$SANDBOX/gh.log\"; [ \"\$2\" != list ] || exit 1; cat \"$SANDBOX/pr-\$3\""
  run bash -c "'$AQ' list --json | jq -r 'select(.hold // \"\" | test(\"not merged\")) | .slug' | sort | tr '\n' ' '"
  assert_output "p1 p2 p3 p4 p5 "
  assert_equal "$(grep -c '^gh pr list' "$SANDBOX/gh.log")|$(grep -c '^gh pr view' "$SANDBOX/gh.log")" "1|6"
}

# 2026-12-16: a cold open-PR list was 7.9 s of a project page read (ar-9980). `list --cached` answers from the list it has and refreshes behind the read.
@test "list --cached answers from a stale open-PR list without waiting on gh, and the detached refresh replaces it (negative control: a plain list waits)" {
  export AGENT_QUEUE_PR_CACHE="$SANDBOX/pr-cache"
  mkfifo "$SANDBOX/go"
  gh_script "echo \"gh \$*\" >> \"$SANDBOX/gh.log\"; if [ \"\$2\" = list ]; then read -r _ < \"$SANDBOX/go\"; echo 2; else echo MERGED; fi"
  legacy held "tags: pr:Org/game#1" --project game "a"
  mkdir -p "$AGENT_QUEUE_PR_CACHE"; echo 1 > "$AGENT_QUEUE_PR_CACHE/_open_Org_game"
  touch -d '-1 hour' "$AGENT_QUEUE_PR_CACHE/_open_Org_game"
  # the gh list blocks on the fifo: only a read that does not wait on it can return
  run "$AQ" list --json --cached
  assert_success
  [[ "$output" == *"pr:Org/game#1 not merged"* ]] || fail "the stale list did not answer: $output"
  # the refresh runs behind the read: release gh, then wait on the lock it holds
  echo go > "$SANDBOX/go"
  flock "$AGENT_QUEUE_PR_CACHE/_open_Org_game.lock" true
  assert_equal "$(cat "$AGENT_QUEUE_PR_CACHE/_open_Org_game")" 2
  # NEGATIVE CONTROL: with no cached list there is nothing to serve, so a --cached read waits for gh like any other
  rm -rf "$AGENT_QUEUE_PR_CACHE"
  ( echo go > "$SANDBOX/go" ) &
  run "$AQ" list --json --cached
  wait
  assert_equal "$(cat "$AGENT_QUEUE_PR_CACHE/_open_Org_game")" 2
}

@test "a failed background refresh keeps the stale open-PR list and renews its date (negative control: a plain list caches unread)" {
  export AGENT_QUEUE_PR_CACHE="$SANDBOX/pr-cache"
  mkfifo "$SANDBOX/go"
  gh_script "echo \"gh \$*\" >> \"$SANDBOX/gh.log\"; [ \"\$2\" != list ] || { read -r _ < \"$SANDBOX/go\"; exit 1; }; echo MERGED"
  legacy held "tags: pr:Org/game#1" --project game "a"
  mkdir -p "$AGENT_QUEUE_PR_CACHE"; echo 1 > "$AGENT_QUEUE_PR_CACHE/_open_Org_game"
  touch -d '-1 hour' "$AGENT_QUEUE_PR_CACHE/_open_Org_game"
  "$AQ" list --json --cached >/dev/null
  # the detached refresh takes the lock before it runs gh: once gh has read the fifo it holds it, so flock cannot win first
  echo go > "$SANDBOX/go"
  flock "$AGENT_QUEUE_PR_CACHE/_open_Org_game.lock" true
  assert_equal "$(cat "$AGENT_QUEUE_PR_CACHE/_open_Org_game")" 1
  [ $(( $(date +%s) - $(stat -c %Y "$AGENT_QUEUE_PR_CACHE/_open_Org_game") )) -lt 60 ] || fail "the date was not renewed"
  # NEGATIVE CONTROL: a plain list reads in the foreground and caches the failure as unread. The PR's own entry is
  # aged too: hold.rs dates it by the list's mtime at its read, fresh when the background refresh won that race,
  # and a fresh entry answers OPEN with no read (merge-queue run 50170607663).
  touch -d '-1 hour' "$AGENT_QUEUE_PR_CACHE/_open_Org_game" "$AGENT_QUEUE_PR_CACHE/Org_game_1"
  ( echo go > "$SANDBOX/go" ) &
  "$AQ" list --json >/dev/null
  wait
  assert_equal "$(cat "$AGENT_QUEUE_PR_CACHE/_open_Org_game")" unread
}

@test "a pr: tag on a PR closed unmerged holds and says it never releases" {
  export AGENT_QUEUE_PR_CACHE="$SANDBOX/pr-cache"
  gh_script "cat \"$SANDBOX/pr-\$3\""
  echo CLOSED > "$SANDBOX/pr-11"
  legacy dead "tags: pr:Org/game#11" --project game "a"
  run bash -c "'$AQ' list --json | jq -r '.hold'"
  assert_output "pr:Org/game#11 closed unmerged, never releases: drop the item or set its tags without it"
  [ -z "$("$AQ" next --json)" ] || fail "a closed PR released its hold"
}

# nightly: holds read schedules-sync pending over a hand-written state file and run ledger. The desk
# is in Los Angeles: the night runner starts a pass at 22:00 local, 06:00 UTC the next day (PST).
# nstate <synced_at> [<night set JSON>]: Org/game with an every-10-minutes drop-closed-gates.yml
# whose run is going, which never holds a nightly: item.
nstate() {
  local set_='{"night": {"test.yml": "Tests (all)"}, "wide": {}, "held": {"soak.yml": "Soak (all)"}}'
  jq -n --arg s "$1" --argjson n "${2:-$set_}" '{repos: [{repo: "Org/game", base: "main", synced_at: $s, night: $n,
    workflows: [{path: ".github/workflows/drop-closed-gates.yml", crons: ["*/10 * * * *"], timeout_min: 5,
                 runs: [{id: 90, created_at: $s, status: "in_progress"}]}]}]}' > "$SCHEDULES_STATE"
}

# nrun <id> <created_at> <status>: a full run of test.yml on main, the night member
nrun() {
  jq -nc --argjson id "$1" --arg c "$2" --arg st "$3" '{forge: "github", repo: "Org/game", id: $id, attempt: 1,
    workflow: "Tests (all)", path: ".github/workflows/test.yml", branch: "main", event: "workflow_dispatch",
    status: $st, created_at: $c, ended_at: null}' >> "$SCHEDULES_RUNS_LEDGER"
}

@test "a nightly: tag holds while the night set's runs go, and releases when they finish" {
  export TZ=America/Los_Angeles SCHEDULES_STATE="$SANDBOX/schedules.json" SCHEDULES_RUNS_LEDGER="$SANDBOX/runs.jsonl"
  legacy triage "tags: nightly:game" --project game --priority urgent "a"
  "$AQ" add --project game --slug other "b"
  # No state file yet: held, never released on a guess.
  AGENT_QUEUE_NOW=2026-11-06T05:00 run bash -c "'$AQ' list --json | jq -r 'select(.slug == \"triage\") | .hold'"
  assert_output "nightly:game (no schedules state)"
  nstate 2026-11-06T12:55:00Z
  nrun 1 2026-11-06T06:00:00Z in_progress
  AGENT_QUEUE_NOW=2026-11-06T05:00 run bash -c "'$AQ' list --json | jq -r 'select(.slug == \"triage\") | .hold'"
  assert_output "nightly:game (test.yml running)"
  [ "$(AGENT_QUEUE_NOW=2026-11-06T05:00 "$AQ" next --json | jq -r .slug)" = other ]
  nstate 2026-11-06T14:05:00Z
  nrun 1 2026-11-06T06:00:00Z completed
  [ "$(AGENT_QUEUE_NOW=2026-11-06T06:10 "$AQ" next --json | jq -r .slug)" = triage ]
  # The same finished file read 40 minutes later is stale, and holds.
  AGENT_QUEUE_NOW=2026-11-06T06:50 run bash -c "'$AQ' list --json | jq -r 'select(.slug == \"triage\") | .hold'"
  assert_output --partial "nightly:game (schedules state for game stale"
  AGENT_QUEUE_NOW=2026-11-06T06:50 run bash -c "'$AQ' stats --json | jq -c .sitting.held_by"
  assert_output '{"nightly":1}'
  run "$AQ" add --project game --tags "nightly:Org/game" "x"
  assert_failure; assert_output --partial "nightly:<repo>"
}

# ar-1585: a nightly:unity-core-playground hold printed "drop-closed-gates.yml due HH:MM" all day.
@test "a nightly: hold releases once the night member finished while drop-closed-gates.yml still has runs due" {
  export TZ=America/Los_Angeles SCHEDULES_STATE="$SANDBOX/schedules.json" SCHEDULES_RUNS_LEDGER="$SANDBOX/runs.jsonl"
  legacy day "tags: nightly:game" --project game "a"
  nstate 2026-11-06T21:55:00Z
  nrun 1 2026-11-06T06:00:00Z completed
  [ "$(AGENT_QUEUE_NOW=2026-11-06T14:00 "$AQ" next --json | jq -r .slug)" = day ]
  # NEGATIVE CONTROL: the same fixture with the night member still running holds.
  nrun 1 2026-11-06T06:00:00Z in_progress
  nstate 2026-11-06T17:55:00Z
  AGENT_QUEUE_NOW=2026-11-06T09:59 run bash -c "'$AQ' list --json | jq -r '.hold'"
  assert_output "nightly:game (test.yml running)"
  [ -z "$(AGENT_QUEUE_NOW=2026-11-06T09:59 "$AQ" next --json)" ] || fail "a running night released its hold"
}

@test "a nightly: hold on a repo with no night set holds and names it, never judging its crons" {
  export TZ=America/Los_Angeles SCHEDULES_STATE="$SANDBOX/schedules.json" SCHEDULES_RUNS_LEDGER="$SANDBOX/runs.jsonl"
  legacy bare "tags: nightly:game" --project game "a"
  nstate 2026-11-06T21:55:00Z
  jq '.repos[0] |= (del(.night) | .night_absent = "2026-11-06T00:00:00Z")' "$SCHEDULES_STATE" > "$SCHEDULES_STATE.x" && mv "$SCHEDULES_STATE.x" "$SCHEDULES_STATE"
  nrun 1 2026-11-06T06:00:00Z completed
  AGENT_QUEUE_NOW=2026-11-06T14:00 run bash -c "'$AQ' list --json | jq -r '.hold'"
  assert_output "nightly:game (no night set for game (no config/ci/nightly.json))"
  [ -z "$(AGENT_QUEUE_NOW=2026-11-06T14:00 "$AQ" next --json)" ] || fail "no night set released the hold"
}

@test "a dated at: tag with a nightly: tag waits for that date's night, not the last one" {
  export TZ=America/Los_Angeles SCHEDULES_STATE="$SANDBOX/schedules.json" SCHEDULES_RUNS_LEDGER="$SANDBOX/runs.jsonl"
  nstate 2026-11-07T09:05:00Z
  nrun 1 2026-11-06T06:00:00Z completed
  legacy validate "tags: at:2026-11-07T00:00 nightly:game" --project game "a"
  AGENT_QUEUE_NOW=2026-11-06T09:00 run bash -c "'$AQ' list --json | jq -r '.hold'"
  assert_output "at:2026-11-07T00:00"
  AGENT_QUEUE_NOW=2026-11-07T01:00 run bash -c "'$AQ' list --json | jq -r '.hold'"
  assert_output "nightly:game (test.yml not started)"
}

@test "a nightly: hold with a dated at: stays released after midnight once that night's 22:00 pass finished" {
  # Judged by today, the next morning every slot of 11-09 held again (nightly-validate-20261108).
  export TZ=America/Los_Angeles SCHEDULES_STATE="$SANDBOX/schedules.json" SCHEDULES_RUNS_LEDGER="$SANDBOX/runs.jsonl"
  nstate 2026-11-09T16:15:00Z
  nrun 1 2026-11-09T06:00:00Z completed
  nrun 2 2026-11-09T16:00:00Z in_progress
  legacy validate "tags: at:2026-11-08T00:00 nightly:game" --project game "a"
  [ "$(AGENT_QUEUE_NOW=2026-11-09T08:20 "$AQ" next --json | jq -r .slug)" = validate ]
  # NEGATIVE CONTROL: with no at: date the same hold reads the newest full run, which is going.
  "$AQ" drop validate
  legacy today "tags: nightly:game" --project game "b"
  AGENT_QUEUE_NOW=2026-11-09T08:20 run bash -c "'$AQ' list --json | jq -r 'select(.slug == \"today\") | .hold'"
  assert_output "nightly:game (test.yml running)"
}

@test "a session's held add and --plan's later phases file gated board rows; dispatch's add, a set of tags= or after= and a move back to queued leave the item held in queued/ (ar-10197, ar-10518)" {
  story_notes; gate_rbw
  export AGENT_HOLD_DIR="$SANDBOX/holds"
  echo 1 > "$NOTES_FIXTURE/story.seq"
  # A session's add on a missing rbw item cannot start now: its row waits on the board, gated, and no item is written.
  CLAUDE_CODE_SESSION_ID=s-1 run "$AQ" add --project level --priority low --tags rbw:infra/missing --slug hkey "chore(deploy): the human's key"
  assert_failure 5
  assert_output --partial "held hkey -> level:lv-1 (#rbw/infra/missing)"
  [ -z "$(ls "$AGENT_QUEUE_DIR"/queued/*-hkey.md 2>/dev/null)" ] || fail "the held add wrote an item"
  : > "$NOTES_FIXTURE/calls.log"
  # Dispatch's add on the same missing item queues it held, its story row ungated and naming it.
  run "$AQ" add --project level --priority low --tags rbw:infra/missing --slug key "chore(deploy): the key"
  assert_success
  assert_equal "$("$AQ" show key --json | jq -r '"\(.state)|\(.hold)"')" "queued|rbw:infra/missing (not in rbw yet)"
  assert_called '--detail=item: key'
  "$AQ" add --project level --slug base "feat(menu): base" >/dev/null
  run "$AQ" add --project level --after base --slug next "feat(menu): next"
  assert_success
  assert_equal "$("$AQ" show next --json | jq -r .hold)" "after base"
  # --plan is the one writer that gates a board row: a later phase is its own row #after/ the row before
  # (ar-10518, which reverses ar-3628 P3's item chain); only the first phase is an item.
  printf '# P\n\n## Phases\n\n- [ ] one\n- [ ] two (after 1; needs one)\n- [ ] three (after 2; needs two)\n' > "$SANDBOX/inv.md"
  run "$AQ" add --plan "$SANDBOX/inv.md" --project level
  assert_success
  assert_equal "$("$AQ" list --state queued --json | jq -rs 'map(select(.slug | startswith("inv-"))) | map("\(.slug)=\(.hold // "")") | join(" ")')" "inv-p1="
  assert_line --regexp '^held inv-p2 -> level:lv-[0-9]+ \(#after/lv-[0-9]+\)$'
  assert_line --regexp '^held inv-p3 -> level:lv-[0-9]+ \(#after/lv-[0-9]+\)$'
  # A set that gives a queued item a hold leaves it queued, held; with a row or without one.
  "$AQ" add --project level --slug other "feat(menu): other" >/dev/null
  "$AQ" add --project game --slug bare "bare" >/dev/null
  : > "$NOTES_FIXTURE/calls.log"
  run "$AQ" set other "tags=rbw:infra/missing"
  assert_success
  run "$AQ" set bare "tags=rbw:infra/missing"
  assert_success
  run "$AQ" set base after=key
  assert_success
  assert_equal "$("$AQ" list --state queued --json | jq -rs 'map(select(.slug | IN("other", "bare", "base")) | "\(.slug)=\(.hold)") | sort | join(" ")')" "bare=rbw:infra/missing (not in rbw yet) base=after key other=rbw:infra/missing (not in rbw yet)"
  # A move back to queued (reap's requeue of a gone session) of an item that now waits keeps it queued, held.
  "$AQ" add --project level --slug mv "feat(menu): moved" >/dev/null
  "$AQ" move mv running >/dev/null
  "$AQ" set mv "tags=rbw:infra/missing" >/dev/null
  run "$AQ" move mv queued --if running
  assert_success
  assert_equal "$("$AQ" show mv --json | jq -r '"\(.state)|\(.hold)"')" "queued|rbw:infra/missing (not in rbw yet)"
  # No writer but the session's add and --plan put a gate on a board row.
  assert_not_called '--add rbw/'
  assert_not_called '#rbw/'
  assert_not_called '#after/'
}

@test "a landing follow-up from an item with a PR recorded is gated on its blockers; any other follow-up keeps its own timing (ar-4451)" {
  story_notes
  "$AQ" add --project level --running --slug par "parent" >/dev/null
  legacy mine "after: par" --project level "the item"
  legacy nopr "after: par" --project level "an item with no PR yet"
  "$AQ" set mine pr=Kblack0610/game#12 >/dev/null
  unset AGENT_CALLER_FAKE
  run env AGENT_QUEUE_ITEM=mine "$AQ" add --project level --priority low --slug l1 "Land PR 12 on its branch"
  assert_failure 5
  assert_output --partial "held l1 -> level:lv-12 (#after/lv-9)"
  # NEGATIVE CONTROLS: a follow-up that is not a landing, an item with no PR, a task that only contains
  # a longer word, and one that names its own gate.
  run env AGENT_QUEUE_ITEM=mine "$AQ" add --project level --priority low --slug l2 "fix(x): a gap mine left"
  assert_failure 5
  refute_output --partial "#after/"
  run env AGENT_QUEUE_ITEM=nopr "$AQ" add --project level --priority low --slug l3 "land it: agent-land 13"
  assert_failure 5
  refute_output --partial "#after/"
  run env AGENT_QUEUE_ITEM=mine "$AQ" add --project level --priority low --slug l4 "chore(x): the landscape doc"
  assert_failure 5
  refute_output --partial "#after/"
  "$AQ" add --project level --running --slug other "other" >/dev/null
  run env AGENT_QUEUE_ITEM=mine "$AQ" add --project level --priority low --after other --slug l5 "land PR 12"
  assert_failure 5
  assert_output --partial "held l5 -> level:lv-17 (#after/lv-16)"
}

# ar-9763: a landing held on a red whose fix was only an outbox line ("gate it #after on that row once triage
# files it") had no gate an item can carry, so it started, its session stopped and it parked in review, where
# pr-blocked tripped on its PR (.dotfiles#5866, ar-9657 pass 2).
@test "a landing added --after outbox/<slug> waits as its row gated #outbox/<slug>, never as an item, until triage files the fix and the row waits on that row (ar-9763)" {
  story_notes
  "$AQ" add --project level --running --slug mine "the item" >/dev/null
  "$AQ" set mine pr=Org/game#12 >/dev/null
  unset AGENT_CALLER_FAKE
  # No line from mine waits: no filing would ever gate the landing, so the add is refused.
  printf '{"inbox":{"lines":[]},"rows":[]}' > "$NOTES_FIXTURE/board.json"
  run env AGENT_QUEUE_ITEM=mine "$AQ" add --project level --priority low --after outbox/mine --slug l1 "land PR 12"
  assert_failure 1
  assert_output --partial "--after outbox/mine: no line from mine waits in the outbox or an inbox"
  # Its red's fix waits in the outbox for triage: the landing is filed as its row, gated on that line.
  printf '{"inbox":{"lines":[{"source":"outbox","profile":"","text":"x","raw":"- [ ] #agent #p:level #from/mine fix(x): the red #why/blocks-work"}]},"rows":[]}' > "$NOTES_FIXTURE/board.json"
  run env AGENT_QUEUE_ITEM=mine "$AQ" add --project level --priority low --after outbox/mine --slug l1 "land PR 12"
  assert_failure 5
  assert_output --regexp "held l1 -> level:(lv-[0-9]+) \(#outbox/mine\)"
  row=$(grep -o 'level:lv-[0-9]*' <<<"$output" | cut -d: -f2)
  for st in queued running review; do [ -z "$(item "$st" l1)" ] || fail "l1 is an item in $st"; done
  # Triage files the fix as lv-50: the landing's row now waits on lv-50 in place of the outbox line.
  printf '{"inbox":{"lines":[]},"rows":[{"project":"level","owner":"agent","id":"%s","state":"open","profile":"","tags_cased":["outbox/mine"]}]}' "$row" > "$NOTES_FIXTURE/board.json"
  : > "$NOTES_FIXTURE/calls.log"
  run "$AQ" outbox-filed mine level:lv-50 blocker=yes
  assert_success
  assert_output "level:$row after/lv-50"
  assert_called "ptask level --owner agent tag --add after/lv-50 --remove outbox/mine $row"
  # Then the row reads as any #after/ wait: pending while lv-50 is open.
  printf '{"rows":[{"project":"level","owner":"agent","id":"lv-50","state":"open","tags_cased":[]}]}' > "$NOTES_FIXTURE/board.json"
  run "$AQ" gate --json after/lv-50
  assert_failure 3; assert_output --partial '"state":"pending"'
}

@test "a hand add --after an item running with an open PR waits on its board row until that item closed ok; a dispatch add and a validate item's with no --pr wait in the queue, and a landing follow-up on its row (ar-4537, ar-10426, ar-10197)" {
  story_notes; stack_gh
  # The incident: base came from the board (no row: line), runs with an open PR recorded (a partial
  # landing leaves its other PRs so), and the human's own session adds a landing after it.
  "$AQ" add --project level --slug base --from board:level:lv-1 "a" >/dev/null
  "$AQ" move base running >/dev/null
  "$AQ" set base pr=Org/game#7 >/dev/null
  unset AGENT_CALLER_FAKE
  export CLAUDE_CODE_ENTRYPOINT=cli
  : > "$NOTES_FIXTURE/calls.log"
  run "$AQ" add --project level --after base --priority normal --slug hand "chore(x): land the fix after base lands"
  assert_failure 5
  assert_output --partial "held hand -> level:"
  assert_output --partial "(#after/lv-1)"
  [ -z "$(ls "$AGENT_QUEUE_DIR"/queued/*-hand.md 2>/dev/null)" ] || fail "the held add wrote an item"
  refute_asked start
  # Dispatch's add with the same after: waits in the queue, unstacked: base's open PR is no base to build on (ar-10426).
  printf '# P\n' > "$SANDBOX/p.md"
  run env AGENT_CALLER_FAKE='{"kind":"dispatch"}' AGENT_QUEUE_START=0 CLAUDE_CODE_ENTRYPOINT= "$AQ" add --project level --after base --slug phase "Phase 2 of the plan $SANDBOX/p.md: b"
  assert_success
  assert_equal "$("$AQ" show phase --json | jq -r '"\(.hold // "")|\(.stacked_on // "")"')" "after base|"
  # A validate item names no PR to review here (no --pr), so it never stacks on base's: it waits (ar-7583).
  run env AGENT_CALLER_FAKE='{"kind":"dispatch"}' AGENT_QUEUE_START=0 CLAUDE_CODE_ENTRYPOINT= "$AQ" add --project level --slug validate-base --after base --tags validate --from auto:validate "review PR 7"
  assert_success
  assert_equal "$("$AQ" show validate-base --json | jq -r '"\(.hold // "")|\(.stacked_on // "")"')" "after base|"
  # The phase's landing follow-up waits on base too: a landing is no plan phase.
  "$AQ" set phase pr=Org/game#8 >/dev/null
  run env AGENT_QUEUE_ITEM=phase CLAUDE_CODE_ENTRYPOINT= "$AQ" add --project level --priority low --slug l1 "land PR 8"
  assert_failure 5
  assert_output --partial "(#after/lv-1)"
}

@test "the human's own high add --after a running item with an open PR starts no session and waits on its board row, a plan phase's text too; an add with no after: starts at once (ar-8408, ar-10426, ar-10197)" {
  story_notes; stack_gh
  "$AQ" add --project level --slug base --from board:level:lv-1 "a" >/dev/null
  "$AQ" move base running >/dev/null
  "$AQ" set base pr=Org/game#7 >/dev/null
  "$AQ" add --project level --slug other --from board:level:lv-2 "b" >/dev/null
  # The human in their own interactive session: the caller whose add starts at once (the hand caller).
  export AGENT_CALLER_FAKE='{"kind":"human","claude":true}'
  printf '# P\n' > "$SANDBOX/p.md"
  : > "$NOTES_FIXTURE/calls.log"
  # Priority high is the default and the one that starts at add: the hold is what keeps it queued.
  run "$AQ" add --project level --priority high --after base --slug hand "chore(x): follow base"
  assert_failure 5
  assert_output --partial "(#after/lv-1)"
  # A plan phase's text after base and a queued item waits on both rows: base's open PR is no base to build on (ar-10426).
  run "$AQ" add --project level --priority high --after "base other" --slug phase "Phase 2 of the plan $SANDBOX/p.md: b"
  assert_failure 5
  assert_output --partial "#after/lv-1"
  assert_output --partial "#after/lv-2"
  for s in hand phase; do [ -z "$(ls "$AGENT_QUEUE_DIR"/queued/*-$s.md 2>/dev/null)" ] || fail "the held add wrote $s"; done
  refute_asked start
  # NEGATIVE CONTROL: the same add with no after: starts at once, the start path this test reaches.
  run "$AQ" add --project level --priority high --slug free "chore(x): free of base"
  assert_success
  assert_equal "$("$AQ" show free --json | jq -r '"\(.hold // "")|\(.stacked_on // "")"')" "|"
  assert_asked 'start free'
}

# validate-ar-7557-ff81bbf1 reviewed unity-core-playground#3750 after ar-7557 had closed on home-config#2045, so
# the evaluator read no open PR and dispatch cut its worktree in dotfiles, the item's project repo.
@test "a validate item stacks on the PR it reviews (add --pr, its review_pr:), whether its author is live or closed ok (ar-7583)" {
  story_notes; stack_gh
  echo OPEN > "$SANDBOX/pr-8"
  "$AQ" add --project level --slug base --running "a" >/dev/null
  "$AQ" set base pr=Org/tools#8 >/dev/null
  # Live author whose own pr: names another open PR first: the item stacks on the PR it reviews.
  run env AGENT_CALLER_FAKE='{"kind":"dispatch"}' AGENT_QUEUE_START=0 CLAUDE_CODE_ENTRYPOINT= "$AQ" add --project level --slug validate-base --after base --pr Org/game#7 --tags validate --from auto:validate "review PR 7"
  assert_success
  assert_equal "$("$AQ" show validate-base --json | jq -r '"\(.pr // "")|\(.review_pr)|\(.hold // "")|\(.stacked_on)"')" "|Org/game#7||base=Org/game#7"
  # The author closed ok on its other PR: the review PR is still open, so the item still stacks on it.
  "$AQ" set base pr= >/dev/null
  "$AQ" move base done --status ok >/dev/null
  assert_equal "$("$AQ" show validate-base --json | jq -r '"\(.hold // "")|\(.stacked_on // "")"')" "|base=Org/game#7"
  # An author closed cancelled stays a dead hold, review PR open or not.
  "$AQ" add --project level --slug gone --running "b" >/dev/null
  AGENT_CALLER_FAKE='{"kind":"dispatch"}' AGENT_QUEUE_START=0 CLAUDE_CODE_ENTRYPOINT= "$AQ" add --project level --slug validate-gone --after gone --pr Org/game#7 --tags validate --from auto:validate "review PR 7" >/dev/null
  "$AQ" move gone done --status cancelled >/dev/null
  assert_equal "$("$AQ" show validate-gone --json | jq -r '"\(.hold // "" | test("dead"))|\(.stacked_on // "")"')" "true|"
  # NEGATIVE CONTROL: once the review PR is no longer open, nothing stacks it.
  echo MERGED > "$SANDBOX/pr-7"; rm -rf "$AGENT_QUEUE_PR_CACHE"
  assert_equal "$("$AQ" show validate-base --json | jq -r '"\(.hold // "")|\(.stacked_on // "")"')" "|"
}

# ar-7583 left a fallback: a validate item whose review PR did not read OPEN stacked on its author's other open PR.
# ar-6675 had .dotfiles#4130 under review and .dotfiles-private#33 open, so its review was cut in
# .dotfiles-private; 14 reviews went to the other repo, and two of those trees became 160 MB bundles (2026-12-08).
@test "a validate item whose review PR is unread or merged waits on its live author, never on the author's other open PR" {
  story_notes; stack_gh
  echo OPEN > "$SANDBOX/pr-8"
  "$AQ" add --project level --slug base --running "a" >/dev/null
  "$AQ" set base pr=Org/tools#8 >/dev/null
  # The review PR cannot be read (the gh stub has no state for it): wait, never stack on Org/tools#8.
  rm -f "$SANDBOX/pr-7"
  run env AGENT_CALLER_FAKE='{"kind":"dispatch"}' AGENT_QUEUE_START=0 CLAUDE_CODE_ENTRYPOINT= "$AQ" add --project level --slug validate-base --after base --pr Org/game#7 --tags validate --from auto:validate "review PR 7"
  assert_success
  assert_equal "$("$AQ" show validate-base --json | jq -r '"\(.hold // "")|\(.stacked_on // "")"')" "after base|"
  # Merged while its author is still live: the same wait.
  echo MERGED > "$SANDBOX/pr-7"; rm -rf "$AGENT_QUEUE_PR_CACHE"
  assert_equal "$("$AQ" show validate-base --json | jq -r '"\(.hold // "")|\(.stacked_on // "")"')" "after base|"
  # NEGATIVE CONTROL: the review PR open stacks the item on it, not on the author's own.
  echo OPEN > "$SANDBOX/pr-7"; rm -rf "$AGENT_QUEUE_PR_CACHE"
  assert_equal "$("$AQ" show validate-base --json | jq -r '"\(.hold // "")|\(.stacked_on // "")"')" "|base=Org/game#7"
}

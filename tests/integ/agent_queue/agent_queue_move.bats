#!/usr/bin/env bats
# agent-queue move: requeue, reopen, bump, move and handoff, the end reason, and the done ok merge proof.
# Everything lives in the sandbox HOME; tmux is the recording stub. The setup and fixtures are in common.bash beside it.
# shard-seconds: 29 (split from the old agent_queue.bats and agent_queue_part2.bats, pro rata to their measured seconds)

load 'common'

@test "return writes what the item still waits on onto its row as gate tags before un-starting it" {
  gate_rbw
  export AGENT_ASK_ROOT="$SANDBOX/asks"; mkdir -p "$AGENT_ASK_ROOT/game"
  printf 'id: a1\nstatus: pending\noptions: a|b\n' > "$AGENT_ASK_ROOT/game/a1.md"
  "$AQ" add --project game --running --from shepherd --slug up "upstream" >/dev/null
  "$AQ" set up row=game:gm-9 >/dev/null
  legacy gt "after: up\ntags: rbw:infra/y at:11:00 at:13:00 ask:a1=a" --project game --from shepherd "gated"
  "$AQ" set gt row=game:gm-7 >/dev/null
  legacy gf "after: gt" --project game --from shepherd "follower"
  "$AQ" set gf row=game:gm-8 >/dev/null
  : > "$NOTES_FIXTURE/calls.log"
  run "$AQ" return gt --why "back to the board"
  assert_success
  # The met at:11:00 stays behind; the live after: names its row; the follower waits on the returned row.
  assert_called "ptask game --owner agent tag --add after/gm-9 --add rbw/infra/y --add at/1300 --add ask/a1/a gm-7"
  assert_called "ptask game --owner agent tag --add after/gm-7 gm-8"
  # The gates go on while the row is still started.
  [ "$(grep -n 'tag --add after/gm-9' "$NOTES_FIXTURE/calls.log" | cut -d: -f1)" -lt "$(grep -n 'unstart gm-7' "$NOTES_FIXTURE/calls.log" | cut -d: -f1)" ]
  # An after: on an item with no row has no board form: the return is refused and nothing closes.
  "$AQ" add --project game --running --from shepherd --slug norow "no row" >/dev/null
  legacy behind "after: norow" --project game --from shepherd "behind"
  "$AQ" set behind row=game:gm-6 >/dev/null
  run "$AQ" return behind --why "back"
  assert_failure
  assert_output --partial "cannot return behind: it waits on norow, which has no board row"
  [ -n "$(item queued behind)" ]
  # Returning norow takes behind with it: norow closes here, so behind's row waits on nothing.
  : > "$NOTES_FIXTURE/calls.log"
  run "$AQ" return norow --why "back"
  assert_success
  assert_called "ptask game --owner agent unstart gm-6"
  [ -z "$(grep "tag .*gm-6" "$NOTES_FIXTURE/calls.log")" ]
  # --drop closes the rows, so it writes no gate.
  : > "$NOTES_FIXTURE/calls.log"
  legacy dg "tags: rbw:infra/y" --project game --from shepherd "dropped"
  "$AQ" set dg row=game:gm-5 >/dev/null
  run "$AQ" return dg --why "not wanted" --drop
  assert_success
  refute grep -q ' tag ' "$NOTES_FIXTURE/calls.log"
}

# ar-10491: the 12-18 cleanup returned a close-out chain plan_file_loose had filed serially, and its rows took
# that order as #after gates: ar-10164 got #after/ar-10140, which closed a cycle with the rows' own gates.
@test "return gives a close-out phase's row its real gates, never its plan's serial chain, and refuses a gate that closes a cycle (ar-10491)" {
  # Each close-out line carries its row's id; the item finds its line by that id.
  lp="$SANDBOX/lp.md"
  printf '## Phases\n\n' > "$lp"
  closeout() { printf -- '- [ ] P%s close out %s: work %s (takes %s) <!-- row:%s -->\n' "${1##*-p}" "$2" "$2" "$2" "$2" >> "$lp"
    legacy "$1" "${3:+after: $3\n}${4:+$4\n}plan: $lp" --project game --from shepherd "close out $2"
    "$AQ" set "$1" row="game:$2" >/dev/null; }
  "$AQ" add --project game --running --from shepherd --slug up "upstream" >/dev/null
  "$AQ" set up row=game:gm-9 >/dev/null
  closeout lp-p11 gm-1
  closeout lp-p12 gm-2 lp-p11
  closeout lp-p13 gm-3 "lp-p12 up"
  : > "$NOTES_FIXTURE/calls.log"
  run "$AQ" return lp-p11 --why "queue cleanup"
  assert_success
  assert_output --partial "lp-p12: its row does not wait on lp-p11"
  assert_output --partial "lp-p13: its row does not wait on lp-p12"
  # The chain still goes back whole, each row un-started, and none waits on another's row.
  for s in lp-p11 lp-p12 lp-p13; do [ "$(field "$(done_item "$s")" end_reason)" = returned ]; done
  refute grep -E 'after/gm-[12]' "$NOTES_FIXTURE/calls.log"
  # NEGATIVE CONTROL: a wait outside the plan is real and goes onto the row.
  assert_called "ptask game --owner agent tag --add after/gm-9 gm-3"
  # NEGATIVE CONTROL: a wait set by hand is real too, close-out or not.
  closeout lh-p1 gm-4
  closeout lh-p2 gm-5 lh-p1 "after_by_hand: yes"
  : > "$NOTES_FIXTURE/calls.log"
  run "$AQ" return lh-p1 --why "back"
  assert_success
  assert_called "tag --add after/gm-4 gm-5"
  # A gate whose row already waits on this row through the board closes a cycle: refused, the row un-started.
  jq -n '{rows: [{id: "gm-7", state: "open", tags: ["after/gm-8"]}, {id: "gm-8", state: "open", tags: ["after/gm-6"]}]}' > "$NOTES_FIXTURE/board.json"
  "$AQ" add --project game --running --from shepherd --slug cu "cycle upstream" >/dev/null
  "$AQ" set cu row=game:gm-7 >/dev/null
  legacy cw "after: cu" --project game --from shepherd "cycle waiter"
  "$AQ" set cw row=game:gm-6 >/dev/null
  : > "$NOTES_FIXTURE/calls.log"
  run "$AQ" return cw --why "back"
  assert_success
  assert_output --partial "cw: refused after/gm-7 on its row gm-6 on game: it closes a cycle (gm-6 -> gm-7 -> gm-8 -> gm-6)"
  refute grep -q 'after/gm-7' "$NOTES_FIXTURE/calls.log"
  assert_called "unstart gm-6"
  # NEGATIVE CONTROL: a closed row in the path holds nothing, so the gate goes on.
  jq '.rows[1].state = "done"' "$NOTES_FIXTURE/board.json" > "$SANDBOX/b.json" && mv "$SANDBOX/b.json" "$NOTES_FIXTURE/board.json"
  legacy cv "after: cu" --project game --from shepherd "no cycle now"
  "$AQ" set cv row=game:gm-6 >/dev/null
  : > "$NOTES_FIXTURE/calls.log"
  run "$AQ" return cv --why "back"
  assert_success
  assert_called "tag --add after/gm-7 gm-6"
  # A --gate that closes one is refused before anything closes.
  "$AQ" add --project game --from shepherd --slug cg "named gate" >/dev/null
  "$AQ" set cg row=game:gm-8 >/dev/null
  jq '.rows[1].state = "open"' "$NOTES_FIXTURE/board.json" > "$SANDBOX/b.json" && mv "$SANDBOX/b.json" "$NOTES_FIXTURE/board.json"
  run "$AQ" return cg --why "back" --gate after/gm-7
  assert_failure
  assert_output --partial "cannot return cg behind after/gm-7: it closes a cycle (gm-8 -> gm-7 -> gm-8)"
  [ -n "$(item queued cg)" ]
}

# ar-4042: an item gated on the PR it opened waits for its own merge and never starts again.
@test "a pr: gate on the item's own PR is refused by set and stripped by return, another PR's gate stays (ar-4042)" {
  story_notes
  export AGENT_QUEUE_PR_CACHE="$SANDBOX/pr-cache"
  gh_script 'echo OPEN'
  "$AQ" add --project game --running --from shepherd --slug own "own work" >/dev/null
  "$AQ" set own row=game:gm-3 pr=Org/game#5 >/dev/null
  run "$AQ" set own tags="pr:org/game#5"
  assert_failure
  assert_output --partial "pr:org/game#5 is the PR own opened itself"
  # NEGATIVE CONTROL: another PR is no own PR.
  run "$AQ" set own tags="pr:Org/game#6"
  assert_success
  # A PR recorded in open_pr:, one in a list, and one the same set records all count.
  "$AQ" set own open_pr=Org/game#8 >/dev/null
  run "$AQ" set own tags="pr:Org/game#8"
  assert_failure
  "$AQ" set own pr="Org/game#5 Org/game#9" >/dev/null
  run "$AQ" set own tags="pr:Org/game#9"
  assert_failure
  "$AQ" add --project game --running --from shepherd --slug fresh "fresh" >/dev/null
  run "$AQ" set fresh pr=Org/game#12 tags=pr:Org/game#12
  assert_failure
  # A gate written past the check (an older item, a hand edit) is dropped on the return, the other kept.
  sed -i 's|^tags: .*|tags: pr:Org/game#5 pr:Org/game#6|' "$(item running own)"
  : > "$NOTES_FIXTURE/calls.log"
  run "$AQ" return own --why "back"
  assert_success
  assert_output --partial "dropped pr:Org/game#5"
  assert_called "ptask game --owner agent tag --add pr/Org/game/6 gm-3"
  refute grep -q 'pr/Org/game/5' "$NOTES_FIXTURE/calls.log"
}

@test "return leaves a row started, exit 1, when it did not take its gates" {
  gate_rbw
  legacy gx "tags: rbw:infra/y" --project game --from shepherd "x"
  "$AQ" set gx row=game:gm-4 >/dev/null
  printf '#!/usr/bin/env bash\necho "notes $*" >> "$NOTES_FIXTURE/calls.log"\ncase "$*" in *" tag "*) exit 1 ;; esac\n' > "$SANDBOX/bin/notes"
  chmod +x "$SANDBOX/bin/notes"
  run "$AQ" return gx --why "back"
  assert_failure
  assert_output --partial "did not take its gates, so it stays started: notes ptask game --owner agent tag --add rbw/infra/y gm-4"
  refute grep -q 'unstart gm-4' "$NOTES_FIXTURE/calls.log"
}

# ar-7205: bk-266 returned itself 45 times overnight 2026-11-30, each run "blocked" with an answered ask
# and no gate, and each pass promoted its open row again.
@test "a session returns its own item only behind a pending --gate, which goes onto its row; another caller needs none (ar-7205)" {
  export AGENT_ASK_ROOT="$SANDBOX/asks"; mkdir -p "$AGENT_ASK_ROOT/game"
  printf 'id: p1\nstatus: pending\noptions: a|b\n' > "$AGENT_ASK_ROOT/game/p1.md"
  printf 'id: d1\nstatus: answered\nanswer: a\nanswered_by: human\noptions: a|b\n' > "$AGENT_ASK_ROOT/game/d1.md"
  "$AQ" add --project game --running --from shepherd --slug blk "blocked work" >/dev/null
  "$AQ" set blk row=game:gm-7 >/dev/null
  : > "$NOTES_FIXTURE/calls.log"
  AGENT_QUEUE_ITEM=blk run "$AQ" return blk --why "blocked: prerequisite untriaged" --ask d1
  assert_failure
  assert_output --partial "from its own session with no --gate"
  # An answered ask holds nothing, and a tag that is no gate holds nothing either.
  AGENT_QUEUE_ITEM=blk run "$AQ" return blk --why "blocked" --gate ask/d1
  assert_failure; assert_output --partial "already clear"
  AGENT_QUEUE_ITEM=blk run "$AQ" return blk --why "blocked" --gate size/m
  assert_failure; assert_output --partial "not a board gate tag"
  # Its own row is open, so after/<its row> reads pending, but it would wait on itself for good.
  AGENT_QUEUE_ITEM=blk run "$AQ" return blk --why "blocked" --gate after/gm-7
  assert_failure; assert_output --partial "its own row"
  [ -n "$(item running blk)" ]
  refute grep -qE ' (tag|unstart) ' "$NOTES_FIXTURE/calls.log"
  AGENT_QUEUE_ITEM=blk run "$AQ" return blk --why "blocked: waits on p1" --gate '#ask/p1'
  assert_success
  assert_called "ptask game --owner agent tag --add ask/p1 gm-7"
  [ "$(grep -n 'tag --add ask/p1' "$NOTES_FIXTURE/calls.log" | cut -d: -f1)" -lt "$(grep -n 'unstart gm-7' "$NOTES_FIXTURE/calls.log" | cut -d: -f1)" ]
  # NEGATIVE CONTROL: another caller's plain return (reap, the human) needs no gate.
  "$AQ" add --project game --running --from shepherd --slug other "other work" >/dev/null
  "$AQ" set other row=game:gm-8 >/dev/null
  AGENT_QUEUE_ITEM=blk run "$AQ" return other --why "back"
  assert_success
  assert_called "ptask game --owner agent unstart gm-8"
  # A gate needs a row to carry it, and --drop writes none.
  "$AQ" add --project game --running --from shepherd --slug norow "no row" >/dev/null
  run "$AQ" return norow --why "back" --gate ask/p1
  assert_failure; assert_output --partial "no board row to carry a gate"
  run "$AQ" return norow --why "back" --gate ask/p1 --drop
  assert_failure; assert_output --partial "--gate has nothing to gate"
}

# ar-7957: bk-266 returned "blocked on a prerequisite in the outbox" with an answered ask; the prerequisite had no row
# to gate on, so the row was promoted again at once (started twice in 15 min on 2026-11-30).
@test "a session returns its own item behind #outbox/<slug> while its follow-up waits for triage; triage's filing moves the gate to #after/<row> (ar-7957)" {
  export AGENT_ASK_ROOT="$SANDBOX/asks"; mkdir -p "$AGENT_ASK_ROOT/game"
  printf 'id: d1\nstatus: answered\nanswer: a\nanswered_by: human\noptions: a|b\n' > "$AGENT_ASK_ROOT/game/d1.md"
  "$AQ" add --project game --running --from shepherd --slug blk "blocked work" >/dev/null
  "$AQ" set blk row=game:gm-7 >/dev/null
  waiting() { printf '{"inbox":{"lines":[{"source":"outbox","profile":"p","text":"x","raw":"- [ ] #agent #p:game #from/%s fix(game): the prerequisite #size/s"}]},"rows":[{"project":"game","owner":"agent","id":"gm-7","state":"open","profile":"p","tags_cased":["outbox/blk"]}]}' "$1" > "$NOTES_FIXTURE/board.json"; }
  : > "$NOTES_FIXTURE/calls.log"
  # The answered ask is the bug's gate: it holds nothing. No line waits yet: nothing to wait for.
  AGENT_QUEUE_ITEM=blk run "$AQ" return blk --why "blocked: prerequisite untriaged" --ask d1 --gate ask/d1
  assert_failure; assert_output --partial "already clear"
  printf '{"inbox":{"lines":[]},"rows":[]}' > "$NOTES_FIXTURE/board.json"
  AGENT_QUEUE_ITEM=blk run "$AQ" return blk --why "blocked" --gate outbox/blk
  assert_failure; assert_output --partial "can never clear"
  [ -n "$(item running blk)" ]
  # Another item's line is not this item's prerequisite.
  waiting other
  AGENT_QUEUE_ITEM=blk run "$AQ" return blk --why "blocked" --gate outbox/blk
  assert_failure; assert_output --partial "can never clear"
  # Its own follow-up waits: the row takes the gate, un-started.
  waiting BLK
  AGENT_QUEUE_ITEM=blk run "$AQ" return blk --why "blocked: waits on its follow-up" --gate outbox/blk
  assert_success
  assert_called "ptask game --owner agent tag --add outbox/blk gm-7"
  assert_called "ptask game --owner agent unstart gm-7"
  run "$AQ" gate --json outbox/blk
  assert_failure 3; assert_output --partial '"state":"pending"'
  # Triage files one line as gm-9 while another from blk still waits: the row waits on gm-9 beside the gate.
  waiting blk
  : > "$NOTES_FIXTURE/calls.log"
  run "$AQ" outbox-filed blk game:gm-9 profile=p
  assert_success; assert_output "game:gm-7 after/gm-9"
  assert_called "--profile p ptask game --owner agent tag --add after/gm-9 gm-7"
  refute grep -q 'remove outbox/blk' "$NOTES_FIXTURE/calls.log"
  # The last line filed: the gate is swapped. The row itself is never gated on itself.
  printf '{"inbox":{"lines":[]},"rows":[{"project":"game","owner":"agent","id":"gm-7","state":"open","profile":"p","tags_cased":["outbox/blk"]}]}' > "$NOTES_FIXTURE/board.json"
  : > "$NOTES_FIXTURE/calls.log"
  run "$AQ" outbox-filed blk game:gm-9 profile=p
  assert_success; assert_output "game:gm-7 after/gm-9"
  assert_called "--profile p ptask game --owner agent tag --add after/gm-9 --remove outbox/blk gm-7"
  run "$AQ" outbox-filed blk game:gm-7
  assert_success; assert_output ""
  # A #from tag that ends a sentence still names its writer.
  waiting 'blk.'
  run "$AQ" gate --json outbox/blk
  assert_failure 3; assert_output --partial '"state":"pending"'
  # Dropped with no row, or filed and not yet moved: the line is gone and the gate reads dead, never clear.
  printf '{"inbox":{"lines":[]},"rows":[]}' > "$NOTES_FIXTURE/board.json"
  run "$AQ" gate --json outbox/blk
  assert_failure 3; assert_output --partial '"state":"dead"'
}

# 2026-12-08: about 18 land-train closes carried no end_reason, so fleet-bench counted them uncaused (ar-8501).
@test "a failed close of a merge train's item records end_reason stopped; an ok close and an explicit --end are left as given" {
  "$AQ" add --running --project game --from auto:train --slug land-train-9 "land train #9: #1" >/dev/null
  run "$AQ" move land-train-9 done --status failed
  assert_success
  assert_equal "$(field "$(done_item land-train-9)" end_reason)" stopped
  "$AQ" add --running --project game --from auto:train --slug land-train-10 "land train #10: #2" >/dev/null
  "$AQ" set land-train-10 pr=o/game#10 merged=abc123 >/dev/null
  run "$AQ" move land-train-10 done --status ok
  assert_success
  assert_equal "$(field "$(done_item land-train-10)" end_reason)" ""
  "$AQ" add --running --project game --from auto:train --slug land-train-11 "land train #11: #3" >/dev/null
  run "$AQ" move land-train-11 done --status failed --end provider
  assert_success
  assert_equal "$(field "$(done_item land-train-11)" end_reason)" provider
}

# 2026-12-15 (ar-9764): sessions, ask-resume and the canary close failed with no --end, so hc-2137 and 10 more since
# 2026-12-08 said nothing about how their run ended. Every failed close with none records stopped.
@test "a failed close with no --end records end_reason stopped from any filer; --end, a reason already on the item, a cancel and a canary are left as given" {
  "$AQ" add --running --project game --from session --slug s1 "s1" >/dev/null
  CLAUDE_CODE_SESSION_ID= AGENT_QUEUE_ITEM=s1 run "$AQ" move s1 done --status failed
  assert_success
  assert_equal "$(field "$(done_item s1)" end_reason)" stopped
  [[ "$(field "$(done_item s1)" note)" == "closed failed with no reason given"* ]] || fail "note: $(field "$(done_item s1)" note)"
  "$AQ" add --running --project game --slug s2 "s2" >/dev/null
  run "$AQ" move s2 done --status failed --why "the gate stayed red"
  assert_success
  assert_equal "$(field "$(done_item s2)" end_reason) $(field "$(done_item s2)" note)" "stopped the gate stayed red"
  # NEGATIVE CONTROLS: a given --end, an end the run already recorded, and a cancel keep what they had.
  "$AQ" add --running --project game --slug s3 "s3" >/dev/null
  run "$AQ" move s3 done --status failed --end timeout
  assert_success
  assert_equal "$(field "$(done_item s3)" end_reason)" timeout
  "$AQ" add --running --project game --slug s4 "s4" >/dev/null
  "$AQ" set s4 end_reason=limit >/dev/null
  run "$AQ" move s4 done --status failed
  assert_success
  assert_equal "$(field "$(done_item s4)" end_reason)" limit
  "$AQ" add --running --project game --slug s5 "s5" >/dev/null
  run "$AQ" drop s5
  assert_success
  assert_equal "$(field "$(done_item s5)" end_reason)" ""
  "$AQ" add --running --project game --from canary --slug s6 "s6" >/dev/null   # its oracle's verdict is its cause
  run "$AQ" move s6 done --status failed
  assert_success
  assert_equal "$(field "$(done_item s6)" end_reason)" ""
}

# 2026-12-11 (ar-9031): 29 of 30 failed items sampled had no reason line.
@test "a failed close records why: --why as the note, an observed line when it has no reason, an existing end_reason or note left as it is" {
  "$AQ" add --running --project game --from session --slug w1 "w1" >/dev/null
  run "$AQ" move w1 done --status failed --why "the PR was abandoned"
  assert_success
  assert_equal "$(field "$(done_item w1)" note)" "the PR was abandoned"
  "$AQ" add --running --project game --from session --slug w2 "w2" >/dev/null
  CLAUDE_CODE_SESSION_ID= AGENT_QUEUE_ITEM=w2 run "$AQ" move w2 done --status failed
  assert_success
  [[ "$(field "$(done_item w2)" note)" == "closed failed with no reason given"*"(w2)" ]] || fail "note: $(field "$(done_item w2)" note)"
  "$AQ" add --running --project game --from session --slug w3 "w3" >/dev/null
  run "$AQ" move w3 done --status failed --end provider
  assert_success
  assert_equal "$(field "$(done_item w3)" note)" ""
  "$AQ" add --running --project game --from session --slug w4 "w4" >/dev/null
  "$AQ" set w4 "note=session x ended before it closed the item" >/dev/null
  run "$AQ" move w4 done --status failed
  assert_success
  assert_equal "$(field "$(done_item w4)" note)" "session x ended before it closed the item"
  "$AQ" add --running --project game --from session --slug w5 "w5" >/dev/null
  run "$AQ" move w5 done --status failed --why $'two\nlines'
  assert_failure; assert_output --partial "--why is one line"
  "$AQ" add --running --project game --from session --slug w6 "w6" >/dev/null
  run "$AQ" move w6 review --why "nope"
  assert_failure; assert_output --partial "--as and --ask record a cancel"
  # A move back to queued takes one line of why for its item-moved event (queue_on_ask's "on ask <id>"), never --ask.
  run "$AQ" move w6 queued --cause blocked --why "on ask A1" --ask A1
  assert_failure; assert_output --partial "--as and --ask record a cancel"
  run "$AQ" move w6 queued --cause blocked --why "on ask A1"
  assert_success
}

@test "requeue --hold puts a started item back in queued/ behind the resource, row or none, and is not a model redo (ar-613)" {
  export AGENT_HOLD_DIR="$SANDBOX/holds"
  printf '#!/usr/bin/env bash\necho "model-lane $*" >> "$NOTES_FIXTURE/calls.log"\n' > "$SANDBOX/bin/model-lane"
  chmod +x "$SANDBOX/bin/model-lane"
  "$AQ" add --project game --running --slug forms --tags "ui" "fill the store forms" >/dev/null
  "$AQ" set forms "lane_run=r-forms" row=game:gm-4 >/dev/null
  run "$AQ" requeue forms --hold "../x"
  assert_failure
  run "$AQ" requeue forms
  assert_failure
  # Behind a free resource it would restart at once, so the session is told to claim it.
  run "$AQ" requeue forms --hold mac-desktop
  assert_failure; assert_output --partial "claim it"
  "$REPO_ROOT/.local/bin/agent-hold" claim mac-desktop --by other "steam forms" >/dev/null
  # The wait is the item's own: with no board row it waits in queued/ on its hold: tag.
  : > "$NOTES_FIXTURE/calls.log"
  run "$AQ" requeue forms --hold mac-desktop
  assert_success
  f="$(item queued forms)"
  [ -n "$f" ] || fail "forms is not queued"
  [ "$(field "$f" tags)" = "ui hold:mac-desktop" ]
  [ -z "$(ls "$AGENT_QUEUE_DIR"/done/*/*-forms.md 2>/dev/null)" ] || fail "forms closed instead of waiting"
  # No board gate, and the model is not charged a redo.
  assert_not_called "tag --add hold/"
  # Its row goes back to Next up: the move runs in a subshell, and its mark still reaches the row.
  assert_called "ptask game --owner agent start gm-4"
  run grep '^model-lane' "$NOTES_FIXTURE/calls.log"
  assert_failure
}

@test "requeue --hold of a hand-queued item with no board row files no row and waits in queued/ (ar-4237)" {
  story_notes
  export AGENT_HOLD_DIR="$SANDBOX/holds"
  # The row write is refused at add (a failed notes), so the item starts with none.
  echo 1 > "$NOTES_FIXTURE/story.rc"; echo "notes failed" > "$NOTES_FIXTURE/story.out"
  "$AQ" add --project level --running --slug hand "feat(menu): fill the store forms" >/dev/null 2>&1
  rm "$NOTES_FIXTURE/story.rc"
  [ -z "$(field "$(item running hand)" row)" ] || fail "the item already has a row"
  "$REPO_ROOT/.local/bin/agent-hold" claim mac-desktop --by other "steam forms" >/dev/null
  : > "$NOTES_FIXTURE/calls.log"
  run "$AQ" requeue hand --hold mac-desktop
  assert_success
  assert_not_called "ptask level --owner agent add"
  f="$(item queued hand)"
  [ -n "$f" ] || fail "hand is not queued"
  [ "$(field "$f" tags)" = hold:mac-desktop ]
  [ -z "$(field "$f" row)" ] || fail "a requeue filed a row"
}

@test "one waiter per release: the best desk class starts, the rest wait behind it, desk:auth only while the human is here" {
  # A pinned clock: at-tonight's at:23:59 is due on a wall clock at 23:59, and then it heads the auth class.
  export AGENT_HOLD_DIR="$SANDBOX/holds" AGENT_QUEUE_NOW=12:00
  presence() { printf '#!/usr/bin/env bash\necho "%s 5 tmux"\n' "$1" > "$SANDBOX/bin/fleet-presence"; chmod +x "$SANDBOX/bin/fleet-presence"; }
  presence here
  run "$AQ" add --project game --slug bad --tags "hold:mac-desktop desk:nope" "x"
  assert_failure; assert_output --partial "desk:<class>"
  "$REPO_ROOT/.local/bin/agent-hold" claim mac-desktop --by other "steam forms" >/dev/null
  legacy shots "tags: hold:mac-desktop desk:listing" --project game "store screenshots" >/dev/null
  legacy plain "tags: hold:mac-desktop" --project game "no class" >/dev/null
  legacy signup "tags: hold:mac-desktop desk:legal" --project game "xbox sign-up" >/dev/null
  # Held by its own at: as well, an older item of the same class does not keep the desktop from the rest.
  legacy at-tonight "tags: hold:mac-desktop desk:auth at:23:59" --project game "tonight" >/dev/null
  legacy code "tags: hold:mac-desktop desk:auth" --project game "2fa step" >/dev/null
  run "$AQ" next --json
  assert_failure
  "$REPO_ROOT/.local/bin/agent-hold" release mac-desktop --by other >/dev/null
  run "$AQ" next --json
  [ "$(jq -r .slug <<<"$output")" = code ]
  run "$AQ" list --state queued
  assert_output --partial "hold:mac-desktop (behind code, auth)"
  # Control: its at: is what keeps the older at-tonight behind code, up to the minute it is due.
  AGENT_QUEUE_NOW=23:58 run "$AQ" list --state queued
  assert_output --partial "hold:mac-desktop (behind code, auth)"
  AGENT_QUEUE_NOW=23:59 run "$AQ" list --state queued
  assert_output --partial "hold:mac-desktop (behind at-tonight, auth)"
  AGENT_QUEUE_NOW=23:59 run "$AQ" next --json
  [ "$(jq -r .slug <<<"$output")" = at-tonight ]
  # Away, the 2FA item waits and the next class takes the desktop.
  presence away
  run "$AQ" next --json
  [ "$(jq -r .slug <<<"$output")" = signup ]
  run "$AQ" list --state queued
  assert_output --partial "hold:mac-desktop (desk:auth waits for the human, away)"
  assert_output --partial "hold:mac-desktop (behind signup, legal)"
  # Started, the item drops its hold: and keeps its class, and the desktop stays its own until its
  # session claims it: no second waiter starts in between.
  "$AQ" move signup running >/dev/null
  [ "$(field "$(item running signup)" tags)" = desk:legal ]
  [ "$(field "$(item running signup)" desk_start)" = mac-desktop ]
  run "$AQ" next --json
  assert_failure
  run "$AQ" list --state queued
  assert_output --partial "hold:mac-desktop (behind signup, starting)"
  # A session that never claims holds the line only AQ_DESK_START_MIN; then the next best (listing over no class) is head.
  sed -i "s/^started: .*/started: $(date -u -d '11 minutes ago' +%Y-%m-%dT%H:%M:%SZ)/" "$(item running signup)"
  run "$AQ" next --json
  [ "$(jq -r .slug <<<"$output")" = shots ]
}

@test "within one desk class the head is the urgent item, and one held by its after: is passed over (ar-2359)" {
  # desk_head reads slug, after, tags and priority from the items engine's --heads listing (src/queue/items.rs): this pins each.
  export AGENT_HOLD_DIR="$SANDBOX/holds" AGENT_QUEUE_NOW=12:00
  printf '#!/usr/bin/env bash\necho "here 5 tmux"\n' > "$SANDBOX/bin/fleet-presence"; chmod +x "$SANDBOX/bin/fleet-presence"
  "$AQ" add --project game --slug blocker "still live" >/dev/null
  legacy old "tags: hold:mac-desktop desk:listing" --project game "oldest" >/dev/null
  legacy waits "after: blocker\ntags: hold:mac-desktop desk:listing" --project game --priority urgent "held by after" >/dev/null
  legacy hot "tags: hold:mac-desktop desk:listing" --project game --priority urgent "urgent" >/dev/null
  legacy late "tags: hold:mac-desktop desk:listing" --project game --priority low "low" >/dev/null
  run "$AQ" list --state queued
  assert_output --partial "hold:mac-desktop (behind hot, listing)"
  # Control: with hot gone, the oldest heads (late waits behind it), not waits, which its after: holds.
  "$AQ" drop hot --why "test" >/dev/null
  run "$AQ" list --state queued
  assert_output --partial "hold:mac-desktop (behind old, listing)"
  refute_output --partial "behind waits"
}

@test "a set hold is no desk: on its release every waiter starts, not one per turn (ar-11679)" {
  export AGENT_HOLD_DIR="$SANDBOX/holds" AGENT_QUEUE_NOW=12:00
  "$REPO_ROOT/.local/bin/agent-hold" set dispatch --kind resource --by fleet-dispatch "pause" >/dev/null
  legacy one "tags: tier2 hold:dispatch" --project game "ship" >/dev/null
  legacy two "tags: tier3 hold:dispatch" --project game "fix" >/dev/null
  run "$AQ" list --state queued
  assert_output --partial "hold:dispatch (since"
  "$REPO_ROOT/.local/bin/agent-hold" release dispatch --by fleet-dispatch >/dev/null
  run "$AQ" list --state queued
  refute_output --partial "hold:dispatch ("
}

@test "requeue --class tags the item's desk class once, and a later --class replaces it" {
  export AGENT_HOLD_DIR="$SANDBOX/holds"
  "$AQ" add --project game --running --slug forms "fill the store forms" >/dev/null
  "$AQ" set forms row=game:gm-9 >/dev/null
  "$REPO_ROOT/.local/bin/agent-hold" claim mac-desktop --by other "steam forms" >/dev/null
  run "$AQ" requeue forms --hold mac-desktop --class nope
  assert_failure; assert_output --partial "desk:<class>"
  run "$AQ" requeue forms --ask q1 --class legal
  assert_failure; assert_output --partial "usage"
  : > "$NOTES_FIXTURE/calls.log"
  "$AQ" requeue forms --hold mac-desktop --class legal >/dev/null
  assert_not_called "tag --add hold/"
  [ "$(field "$(item queued forms)" tags)" = "hold:mac-desktop desk:legal" ]
  # One class per item: a --class replaces the one it had.
  "$AQ" add --project game --running --slug legal --tags desk:legal "sign the terms" >/dev/null
  "$AQ" set legal row=game:gm-8 >/dev/null
  : > "$NOTES_FIXTURE/calls.log"
  "$AQ" requeue legal --hold mac-desktop --class auth >/dev/null
  [ "$(field "$(item queued legal)" tags)" = "hold:mac-desktop desk:auth" ]
}

# ar-7309: a wait on the human is no requeue; reap holds the item on the ask (ask_home: its row, else queued/ on an ask: tag).
@test "requeue --ask is gone: it prints usage and leaves the item running" {
  "$AQ" add --project game --running --slug codexrun "pick a palette" >/dev/null
  "$AQ" set codexrun row=game:gm-9 >/dev/null
  run "$AQ" requeue codexrun --ask q9
  assert_failure; assert_output --partial "usage: agent-queue requeue <slug> --hold <resource>"
  [ -n "$(item running codexrun)" ] || fail "a refused requeue moved the item"
}

# ar-900: reap failed a live item on one agent-panel read, and the shepherd had to mv its file back by hand.
@test "reopen puts a failed item back with its session and note and starts its row again; an active, ok or cancelled one is refused" {
  printf '#!/usr/bin/env bash\necho "notes $*" >> "$NOTES_FIXTURE/calls.log"\n' > "$SANDBOX/bin/notes"
  chmod +x "$SANDBOX/bin/notes"
  "$AQ" add --project game --running --slug cut "cut the beta" >/dev/null
  "$AQ" set cut "session=lab:game-agent-1" "row=game:gm-7" "profile=bnb" "owner=human" >/dev/null
  "$AQ" claim cut --sid e4347d61 >/dev/null
  run "$AQ" reopen cut
  assert_failure; assert_output --partial "still active"
  "$AQ" move cut done --status failed >/dev/null
  "$AQ" set cut "note=session lab:game-agent-1 ended before it closed the item" >/dev/null
  : > "$NOTES_FIXTURE/calls.log"
  run "$AQ" reopen cut --to sideways
  assert_failure
  run "$AQ" reopen cut --why "reap read live e4347d61 as gone"
  assert_success; assert_output --partial "cut: done -> running (reopened, was failed)"
  f="$(item running cut)"
  [ -z "$(field "$f" status)" ] || fail "status: survived the reopen"
  [ -z "$(field "$f" finished)" ] || fail "finished: survived the reopen"
  [ "$(field "$f" session)" = "lab:game-agent-1" ] || fail "session: was lost"
  [ "$(field "$f" sessions)" = e4347d61 ] || fail "sessions: was lost"
  [ "$(field "$f" note)" = "reopened from done (failed: session lab:game-agent-1 ended before it closed the item): reap read live e4347d61 as gone" ] || fail "note: $(field "$f" note)"
  # A human-lane row, so no --owner agent: started again on its own board, and marked running.
  run grep ' ptask ' "$NOTES_FIXTURE/calls.log"
  assert_output "notes --profile bnb ptask game start gm-7
notes --profile bnb ptask game run gm-7"
  [ -z "$(ls "$AGENT_QUEUE_DIR"/done/*/*-cut.md 2>/dev/null)" ] || fail "a done copy was left behind"
  # No lane is the agent lane, and no profile is notes' default.
  "$AQ" move cut done --status failed >/dev/null
  sed -i '/^owner: /d; /^profile: /d' "$AGENT_QUEUE_DIR"/done/*/*-cut.md
  : > "$NOTES_FIXTURE/calls.log"
  "$AQ" reopen cut >/dev/null
  run grep ' ptask ' "$NOTES_FIXTURE/calls.log"
  assert_output "notes ptask game --owner agent start gm-7
notes ptask game --owner agent run gm-7"
  # A row that will not start again fails the reopen, after the item is back.
  "$AQ" move cut done --status failed >/dev/null
  printf '#!/usr/bin/env bash\nexit 1\n' > "$SANDBOX/bin/notes"
  run "$AQ" reopen cut
  assert_failure; assert_output --partial "could not be started again"
  [ -n "$(item running cut)" ] || fail "a failed row restart left the item done"
  # A cancel was a decision and an ok close may have started the items after it: neither is a reopen.
  "$AQ" drop cut >/dev/null
  run "$AQ" reopen cut
  assert_failure; assert_output --partial "closed cancelled, not failed"
  "$AQ" add --project game --running --slug cut "cut the beta again" >/dev/null
  "$AQ" move cut done --status ok >/dev/null
  run "$AQ" reopen cut
  assert_failure; assert_output --partial "closed ok, not failed"
  run "$AQ" reopen nosuch
  assert_failure; assert_output --partial "no finished item"
}

# ar-8222: reap returns the item of a session that ended on an ask to its row behind that ask (ask_home), and
# the ask's resume lands under it with agent-land --item, which reopens it; a plain drop stays refused.
@test "reopen puts back an item returned behind an answered ask, its cancel stamps off; a closed row, a gate still waiting, no ask or another live item on the row is refused" {
  cat > "$SANDBOX/bin/notes" <<'STUB'
#!/usr/bin/env bash
echo "notes $*" >> "$NOTES_FIXTURE/calls.log"
case " $* " in *" board --json "*) cat "$NOTES_FIXTURE/board.json" ;; esac
STUB
  chmod +x "$SANDBOX/bin/notes"
  row() { printf '{"rows":[{"project":"game","id":"gm-8","state":"open","tags_cased":[%s]}]}' "$1" > "$NOTES_FIXTURE/board.json"; }
  export AGENT_ASK_ROOT="$SANDBOX/asks"; mkdir -p "$AGENT_ASK_ROOT/game"
  printf 'id: OtPvmy\nstatus: pending\n' > "$AGENT_ASK_ROOT/game/OtPvmy.md"
  row '"ask/OtPvmy"'
  "$AQ" add --project game --running --slug park "approve the look" >/dev/null
  "$AQ" set park "session=lab:game-agent-2" "row=game:gm-8" >/dev/null
  "$AQ" claim park --sid c7cdc5f5 >/dev/null
  CLAUDE_CODE_SESSION_ID=reap-1 "$AQ" return park --why "session lab:game-agent-2 ended on ask OtPvmy: its board row waits on that ask" >/dev/null
  [ "$(field "$(ls "$AGENT_QUEUE_DIR"/done/*/*-park.md)" end_reason)" = returned ] || fail "the return did not close it returned"
  # The ask is still pending: the row waits on the human, not on a reopen.
  run "$AQ" reopen park
  assert_failure; assert_output --partial "behind gates that still wait: agent-queue gate ask/OtPvmy"
  printf 'id: OtPvmy\nstatus: answered\nanswer: yes\nanswered_by: human\n' > "$AGENT_ASK_ROOT/game/OtPvmy.md"
  # NEGATIVE CONTROL: a return behind no ask (settle-after's after/, a hand return) is left to its row's gates.
  row '"after/gm-1"'
  run "$AQ" reopen park
  assert_failure; assert_output --partial "behind no ask (gates: after/gm-1)"
  # The row was closed meanwhile: nothing to reopen, and the item stays done.
  echo '{"rows":[]}' > "$NOTES_FIXTURE/board.json"
  run "$AQ" reopen park
  assert_failure; assert_output --partial "which is no longer open (closed or dropped)"
  [ -n "$(ls "$AGENT_QUEUE_DIR"/done/*/*-park.md)" ] || fail "a refused reopen moved the item"
  # Another live item works the row now (a promote after the answer): land under that one.
  row '"ask/OtPvmy"'
  "$AQ" add --project game --running --slug promoted "approve the look again" >/dev/null
  "$AQ" set promoted row=game:gm-8 >/dev/null
  run "$AQ" reopen park
  assert_failure; assert_output --partial "promoted works that row now: land under it (agent-land <N> --item promoted)"
  # The caller's own item on the row (an ask-resume run's item shares it) is no other worker.
  : > "$NOTES_FIXTURE/calls.log"
  AGENT_QUEUE_ITEM=promoted run "$AQ" reopen park --why "agent-land #3361 lands it"
  assert_success; assert_output --partial "park: done -> running (reopened, was returned)"
  f="$(item running park)"
  for k in status finished end_reason cancelled_by cancel_why; do
    [ -z "$(field "$f" "$k")" ] || fail "$k: survived the reopen"
  done
  [ "$(field "$f" sessions)" = c7cdc5f5 ] || fail "sessions: was lost"
  [[ "$(field "$f" note)" == "reopened from done (returned"*"): agent-land #3361 lands it" ]] || fail "note: $(field "$f" note)"
  run grep ' ptask ' "$NOTES_FIXTURE/calls.log"
  assert_output "notes ptask game --owner agent start gm-8
notes ptask game --owner agent run gm-8"
}

# ar-1031: agent-land closed shape-city-steam-console and its row on dotfiles-private#652, a side PR.
@test "reopen --unland takes a false ok close's PR off the item and reopens its row; a PR it does not record is refused" {
  printf '#!/usr/bin/env bash\necho "notes $*" >> "$NOTES_FIXTURE/calls.log"\n' > "$SANDBOX/bin/notes"
  chmod +x "$SANDBOX/bin/notes"
  "$AQ" add --project game --running --slug store "store page" >/dev/null
  "$AQ" set store "row=game:gm-9" "profile=bnb" "pr=o/game#5 o/tools#652" "merged=aaa bbb" "closing_pr=o/tools#652" >/dev/null
  "$AQ" move store done --status ok >/dev/null
  : > "$NOTES_FIXTURE/calls.log"
  run "$AQ" reopen store --unland o/tools
  assert_failure; assert_output --partial "--unland takes <owner>/<repo>#<N>"
  run "$AQ" reopen store --unland o/tools#7
  assert_failure; assert_output --partial "store records pr:o/game#5 o/tools#652, not o/tools#7"
  [ -n "$(ls "$AGENT_QUEUE_DIR"/done/*/*-store.md)" ] || fail "a refused reopen moved the item"
  run "$AQ" reopen store --unland O/Tools#652 --why "a skill fix, not the store page"
  assert_success; assert_output --partial "store: done -> running (reopened, was ok)"
  f="$(item running store)"
  [ "$(field "$f" pr)" = "o/game#5" ] || fail "pr: $(field "$f" pr)"
  [ "$(field "$f" merged)" = aaa ] || fail "merged: $(field "$f" merged)"
  [ -z "$(field "$f" closing_pr)" ] || fail "closing_pr: survived"
  [ "$(field "$f" note)" = "reopened from done (ok, unlanded O/Tools#652): a skill fix, not the store page" ] || fail "note: $(field "$f" note)"
  run grep ' ptask ' "$NOTES_FIXTURE/calls.log"
  assert_output "notes --profile bnb ptask game --owner agent reopen gm-9 --why closed on O/Tools#652, not its work: a skill fix, not the store page
notes --profile bnb ptask game --owner agent start gm-9
notes --profile bnb ptask game --owner agent run gm-9"
  # A failed close takes no --unland: nothing landed to take off.
  "$AQ" move store done --status failed >/dev/null
  run "$AQ" reopen store --unland o/game#5
  assert_failure; assert_output --partial "--unland undoes an ok close, and store closed failed"
  # pr: and merged: out of step name no commit by index: refused, nothing changed.
  "$AQ" add --project game --running --slug skew "skew" >/dev/null
  "$AQ" set skew "pr=o/game#6 o/tools#653" "merged=ccc" >/dev/null
  "$AQ" move skew done --status ok >/dev/null
  run "$AQ" reopen skew --unland o/tools#653
  assert_failure; assert_output --partial "skew records 2 pr: and 1 merged: entries, not in step"
  # A bare ref is the PR by its number; a row reopen that fails (the row was never closed) still starts it.
  printf '#!/usr/bin/env bash\necho "notes $*" >> "$NOTES_FIXTURE/calls.log"\n[[ " $* " != *" reopen "* ]]\n' > "$SANDBOX/bin/notes"
  "$AQ" add --project game --running --slug bare "bare" >/dev/null
  "$AQ" set bare "row=game:gm-10" "pr=654 o/game#7" "merged=ddd eee" >/dev/null
  "$AQ" move bare done --status ok >/dev/null
  : > "$NOTES_FIXTURE/calls.log"
  run "$AQ" reopen bare --unland o/tools#654
  assert_success; assert_output --partial "board row gm-10 on game was not reopened"
  assert_output --partial "bare: board row gm-10 started again"
  f="$(item running bare)"
  [ "$(field "$f" pr)" = "o/game#7" ] && [ "$(field "$f" merged)" = eee ] || fail "pr: $(field "$f" pr) merged: $(field "$f" merged)"
}

@test "bump changes priority and with it the order" {
  "$AQ" add --project game --slug a "a"
  "$AQ" add --project game --slug b "b"
  run "$AQ" bump b urgent
  assert_success
  [ "$("$AQ" next --json | jq -r .slug)" = b ]
  run "$AQ" bump b soon
  assert_failure
  # normal is a word again (priority.md): it takes, and ranks between high and low.
  run "$AQ" bump b normal
  assert_success
  [ "$("$AQ" next --json | jq -r .slug)" = a ]
  # NEGATIVE CONTROL: a retired word (medium) is refused; urgent|high|normal|low is the whole set, as on the sheets.
  run "$AQ" bump b medium
  assert_failure; assert_output --partial "urgent, high, normal or low"
  run "$AQ" add --project game --priority medium "x"
  assert_failure
}

@test "move walks the states and stamps each one" {
  "$AQ" add --project game --slug w "w"
  "$AQ" set w session=game-agent-1 account=main
  "$AQ" move w running
  f="$(item running w)"
  [ -n "$(field "$f" started)" ]
  [ "$(field "$f" session)" = lab:game-agent-1 ]
  "$AQ" move w review
  [ -n "$(field "$(item review w)" review)" ]
  run "$AQ" list --state active
  assert_output --partial $'review\t'
  run "$AQ" list --state review --json
  [ "$(jq -r .slug <<<"$output")" = w ]
  run "$AQ" move w done
  assert_failure; assert_output --partial "--status"
  "$AQ" move w done --status ok
  f="$(ls "$AGENT_QUEUE_DIR"/done/*/*-w.md)"
  [ "$(field "$f" status)" = ok ]
  [ -n "$(field "$f" finished)" ]
  [ "$(field "$f" account)" = main ]
}

@test "a move reports the outcome of the item's model-lane run with its cause: ok, failed, redo on a requeue, unrated on a cancel" {
  printf '#!/usr/bin/env bash\necho "model-lane $*" >> "$NOTES_FIXTURE/calls.log"\n' > "$SANDBOX/bin/model-lane"
  chmod +x "$SANDBOX/bin/model-lane"
  for s in ok fl rq cx; do "$AQ" add --project game --running --slug "$s" "$s" >/dev/null; "$AQ" set "$s" "lane_run=r-$s" >/dev/null; done
  "$AQ" add --project game --running --slug none "none" >/dev/null
  "$AQ" move ok done --status ok >/dev/null
  "$AQ" set fl note="its PR was closed unmerged" >/dev/null   # a failed run's note is its why (ar-4263)
  "$AQ" move fl done --status failed >/dev/null
  "$AQ" move rq queued >/dev/null
  "$AQ" move cx done --status cancelled >/dev/null
  "$AQ" move none done --status ok >/dev/null
  run grep '^model-lane' "$NOTES_FIXTURE/calls.log"
  assert_output $'model-lane outcome r-ok ok --cause close\nmodel-lane outcome r-fl failed --why its PR was closed unmerged --cause close\nmodel-lane outcome r-rq redo --cause requeue\nmodel-lane outcome r-cx unrated --cause cancel'
  # The requeued item's next start logs a run of its own.
  [ -z "$(field "$(item queued rq)" lane_run)" ]
}

@test "move --end records why a run ended; a run that ended outside the model files unrated, that end its cause, on a close or a requeue; timeout and stopped still rate" {
  printf '#!/usr/bin/env bash\necho "model-lane $*" >> "$NOTES_FIXTURE/calls.log"\n' > "$SANDBOX/bin/model-lane"
  chmod +x "$SANDBOX/bin/model-lane"
  for s in lim prov cut ref req tmo stp; do "$AQ" add --project game --running --slug "$s" "$s" >/dev/null; "$AQ" set "$s" "lane_run=r-$s" >/dev/null; done
  "$AQ" move lim done --status failed --end limit >/dev/null
  "$AQ" move prov done --status failed --end provider >/dev/null
  "$AQ" move cut done --status failed --end cut >/dev/null
  "$AQ" move ref done --status failed --end refused >/dev/null
  "$AQ" move req queued --end limit >/dev/null
  "$AQ" move tmo done --status failed --end timeout >/dev/null
  "$AQ" move stp done --status failed --end stopped >/dev/null   # negative control: a stop is the model's own end
  run grep '^model-lane' "$NOTES_FIXTURE/calls.log"
  assert_output $'model-lane outcome r-lim unrated --cause limit\nmodel-lane outcome r-prov unrated --cause provider\nmodel-lane outcome r-cut unrated --cause cut\nmodel-lane outcome r-ref unrated --cause refused\nmodel-lane outcome r-req unrated --cause limit\nmodel-lane outcome r-tmo failed --why the run ended before it closed the item (end timeout) --cause close\nmodel-lane outcome r-stp failed --why the run ended before it closed the item (end stopped) --cause close'
  [ "$(field "$(ls "$AGENT_QUEUE_DIR"/done/*/*-lim.md)" end_reason)" = limit ]
  [ "$(field "$(item queued req)" end_reason)" = limit ]
  # A new run has not ended: the reason goes when the item runs again.
  "$AQ" move req running >/dev/null
  [ -z "$(field "$(item running req)" end_reason)" ]
}

@test "move --cause names why a started item went back: a red PR's fix-ci and a conflict rate redo, a green PR's land handoff and a lost host file unrated; refused off a requeue or outside MOVE_CAUSES (ar-4725)" {
  printf '#!/usr/bin/env bash\necho "model-lane $*" >> "$NOTES_FIXTURE/calls.log"\n' > "$SANDBOX/bin/model-lane"
  chmod +x "$SANDBOX/bin/model-lane"
  for s in red cfl grn lst tk; do "$AQ" add --project game --running --slug "$s" "$s" >/dev/null; "$AQ" set "$s" "lane_run=r-$s" >/dev/null; done
  "$AQ" move red review >/dev/null; "$AQ" move cfl review >/dev/null; "$AQ" move grn review >/dev/null
  run "$AQ" move grn queued --cause green
  assert_failure
  assert_output --partial '--cause is one of fix-ci conflict land takeover lost reject'
  run "$AQ" move grn done --status ok --cause land
  assert_failure
  assert_output --partial 'use it with move <slug> queued'
  "$AQ" move red queued --cause fix-ci --if review >/dev/null
  "$AQ" move cfl queued --cause conflict --if review >/dev/null
  "$AQ" move grn queued --cause land --if review >/dev/null
  "$AQ" move lst queued --cause lost >/dev/null
  "$AQ" move tk queued --cause takeover >/dev/null
  run grep '^model-lane' "$NOTES_FIXTURE/calls.log"
  assert_output $'model-lane outcome r-red redo --cause fix-ci\nmodel-lane outcome r-cfl redo --cause conflict\nmodel-lane outcome r-grn unrated --cause land\nmodel-lane outcome r-lst unrated --cause lost\nmodel-lane outcome r-tk redo --cause takeover'
  # An unrated end outranks the mover's cause: the run says why it ended.
  "$AQ" move red running >/dev/null; "$AQ" set red lane_run=r-red2 >/dev/null
  "$AQ" move red queued --cause fix-ci --end limit >/dev/null
  run tail -n 1 "$NOTES_FIXTURE/calls.log"
  assert_output 'model-lane outcome r-red2 unrated --cause limit'
  # A trainee's no-diff run that said why (already-fixed, blocked) files unrated: no model's miss. So does a
  # partial's first requeue for its final landing: its PR merged (settle_partial, ar-7426).
  for s in afx blk prt; do "$AQ" add --project game --running --slug "$s" "$s" >/dev/null; "$AQ" set "$s" "lane_run=r-$s" >/dev/null; done
  "$AQ" move afx queued --cause already-fixed >/dev/null
  "$AQ" move blk queued --cause blocked >/dev/null
  "$AQ" move prt queued --cause partial >/dev/null
  run grep -E '^model-lane outcome r-(afx|blk|prt) ' "$NOTES_FIXTURE/calls.log"
  assert_output $'model-lane outcome r-afx unrated --cause already-fixed\nmodel-lane outcome r-blk unrated --cause blocked\nmodel-lane outcome r-prt unrated --cause partial'
}

@test "handoff passes a running item to a fresh session: its pushed branch as salvage, its note, an unrated end; refused while its work is not pushed (ar-2777)" {
  printf '#!/usr/bin/env bash\necho "model-lane $*" >> "$NOTES_FIXTURE/calls.log"\n' > "$SANDBOX/bin/model-lane"
  chmod +x "$SANDBOX/bin/model-lane"
  handoff_repo
  "$AQ" add --project game --running --slug h "h" >/dev/null
  "$AQ" set h lane_run=r-h >/dev/null
  run "$AQ" handoff h --note "$NOTE" --dir "$WT"
  assert_failure
  assert_output --partial "feat at $(git -C "$WT" rev-parse --short=12 HEAD) is not on origin: push it first"
  git -C "$WT" push -q origin feat 2>/dev/null
  : > "$WT/untracked"
  run "$AQ" handoff h --note "$NOTE" --dir "$WT"
  assert_failure
  assert_output --partial 'has uncommitted changes'
  rm "$WT/untracked"
  run "$AQ" handoff h --note "$SANDBOX/missing.md" --dir "$WT"
  assert_failure
  assert_output --partial 'is missing or empty'
  cp "$NOTE" "$BATS_TEST_TMPDIR/scratch.md"
  run "$AQ" handoff h --note "$BATS_TEST_TMPDIR/scratch.md" --dir "$WT"
  assert_failure
  assert_output --partial 'is outside $HOME'
  # Nothing refused moved the item.
  [ -n "$(item running h)" ]
  run "$AQ" handoff h --note "$NOTE" --dir "$WT"
  assert_success
  assert_output --partial "h: handed off (1 of 2); end this session now (/wind-down auto): the next start reads $NOTE"
  it=$("$AQ" show h --json)
  assert_equal "$(jq -r '[.state, .salvage, .handoff, .handoffs, .end_reason] | join("|")' <<<"$it")" "queued|feat@$(git -C "$WT" rev-parse HEAD)|$NOTE|1|handoff"
  # Unrated: the run did not fail, so model-lane counts it by its end and scores nothing (a plain move to queued files a redo).
  run grep '^model-lane' "$NOTES_FIXTURE/calls.log"
  assert_output 'model-lane outcome r-h unrated --cause handoff'
  run "$AQ" handoff h --note "$NOTE" --dir "$WT"
  assert_failure
  assert_output --partial 'h is queued, not running'
}

@test "handoff stops at AGENT_HANDOFF_MAX; an item with a PR, or a head the trunk holds, carries no salvage (ar-2777)" {
  handoff_repo
  git -C "$WT" push -q origin feat 2>/dev/null
  "$AQ" add --project game --running --slug p "p" >/dev/null
  "$AQ" set p pr=o/game#12 >/dev/null
  run "$AQ" handoff p --note "$NOTE" --dir "$WT"
  assert_success
  [ -z "$(field "$(item queued p)" salvage)" ]
  "$AQ" move p running >/dev/null
  AGENT_HANDOFF_MAX=1 run "$AQ" handoff p --note "$NOTE" --dir "$WT"
  assert_failure
  assert_output --partial 'p has handed off 1 times (AGENT_HANDOFF_MAX 1): finish it in this session'
  [ -n "$(item running p)" ]
  # On main, which origin holds: nothing to carry, and no branch needed.
  git -C "$WT" checkout -q main
  "$AQ" add --project game --running --slug m "m" >/dev/null
  # An older salvage (a lost run's) is not this head: the handoff clears it.
  "$AQ" set m salvage=feat@0000000 >/dev/null
  run "$AQ" handoff m --note "$NOTE" --dir "$WT"
  assert_success
  [ -z "$(field "$(item queued m)" salvage)" ]
  [ "$(field "$(item queued m)" handoffs)" = 1 ]
}

@test "a handoff whose note is in the handoffs store removes the notes there older than AGENT_HANDOFF_KEEP_D that no open item names, never a named or fresh one, nor a plan file (ar-10961)" {
  handoff_repo
  git -C "$WT" push -q origin feat 2>/dev/null
  H="$HOME/.agent/handoffs"; mkdir -p "$H"
  for n in gone open fresh; do echo x > "$H/$n.md"; done
  touch -d '20 days ago' "$H/gone.md" "$H/open.md"
  touch -d '20 days ago' "$NOTE"
  cp "$NOTE" "$H/now.md"
  # NEGATIVE CONTROL: a keep longer than the oldest note keeps every one. Queued o now names open.md.
  "$AQ" add --project game --running --slug o "o" >/dev/null
  AGENT_HANDOFF_KEEP_D=30 run "$AQ" handoff o --note "$H/open.md" --dir "$WT"
  assert_success
  [ -f "$H/gone.md" ] || fail "a 30-day keep removed a 20-day note"
  "$AQ" add --project game --running --slug a "a" >/dev/null
  # A note outside the store judges nothing.
  "$AQ" add --project game --running --slug b "b" >/dev/null
  run "$AQ" handoff b --note "$NOTE" --dir "$WT"
  assert_success
  [ -f "$H/gone.md" ] || fail "a plan-file handoff pruned the store"
  run "$AQ" handoff a --note "$H/now.md" --dir "$WT"
  assert_success
  [ ! -e "$H/gone.md" ] || fail "the 20-day note no open item names was kept"
  [ -f "$H/open.md" ] && [ -f "$H/fresh.md" ] && [ -f "$H/now.md" ] && [ -f "$NOTE" ]
}

# 2026-12-17: a home-config worktree has only its `forgejo` remote, and agent-land's handoff past the cache
# lifetime was refused there for want of an origin default branch (ar-10310).
@test "handoff from a checkout whose only remote is its Forgejo one reads the trunk and the pushed branch there; refused naming forgejo while the branch is not pushed (ar-10310)" {
  handoff_repo
  # The forge: a bare repo on a host SO_FORGEJO_HOSTS lists, reached by ssh, which serves it from the sandbox.
  git init -q --bare "$SANDBOX/forge/o/game.git"
  printf '#!/usr/bin/env bash\ncd "%s/forge" && eval "git ${2#git-}"\n' "$SANDBOX" > "$SANDBOX/bin/ssh-forge"
  chmod +x "$SANDBOX/bin/ssh-forge"
  export GIT_SSH_COMMAND=ssh-forge GIT_SSH_VARIANT=simple SO_FORGEJO_HOSTS=git.example.test
  git -C "$WT" remote remove origin
  git -C "$WT" remote add forgejo git.example.test:o/game.git
  # Forgejo-canonical, as home-config is: the trunk carries the mirror marker, the work is one commit past it.
  git -C "$WT" checkout -q main
  mkdir -p "$WT/.forgejo/workflows"
  : > "$WT/.forgejo/workflows/mirror-to-github.yaml"
  git -C "$WT" add .forgejo
  git -C "$WT" -c user.email=t@t -c user.name=t commit -q -m marker
  git -C "$WT" push -q forgejo main 2>/dev/null
  git -C "$WT" checkout -q -B feat
  git -C "$WT" -c user.email=t@t -c user.name=t commit -q --allow-empty -m work
  "$AQ" add --project game --running --slug fj "fj" >/dev/null
  # NEGATIVE CONTROL: the branch is not on the forge yet, and the refusal names the remote it must go to.
  run "$AQ" handoff fj --note "$NOTE" --dir "$WT"
  assert_failure
  assert_output --partial "feat at $(git -C "$WT" rev-parse --short=12 HEAD) is not on forgejo: push it first (git push forgejo feat)"
  [ -n "$(item running fj)" ]
  git -C "$WT" push -q forgejo feat 2>/dev/null
  run "$AQ" handoff fj --note "$NOTE" --dir "$WT"
  assert_success
  assert_output --partial "fj: handed off (1 of 2)"
  assert_equal "$(jq -r '[.state, .salvage] | join("|")' <<<"$("$AQ" show fj --json)")" "queued|feat@$(git -C "$WT" rev-parse HEAD)"
}

@test "handoff --await parks the item in review on its own PR, no salvage, and a plain handoff clears it; AGENT_HANDOFF_MAX still refuses a third (ar-6496)" {
  handoff_repo
  git -C "$WT" push -q origin feat 2>/dev/null
  "$AQ" add --project game --running --slug a "a" >/dev/null
  run "$AQ" handoff a --note "$NOTE" --dir "$WT" --await 'not a pr'
  assert_failure
  assert_output --partial '--await takes <owner>/<repo>#<N>'
  [ -n "$(item running a)" ]
  run "$AQ" handoff a --note "$NOTE" --dir "$WT" --await o/game#12
  assert_success
  assert_output --partial "a: handed off (1 of 2) to wait on o/game#12 in review; end this session now with /wind-down, not auto"
  it=$("$AQ" show a --json)
  assert_equal "$(jq -r '[.state, .end_reason, .awaiting, .pr, .handoffs, (.salvage // "")] | join("|")' <<<"$it")" "review|handoff|o/game#12|o/game#12|1|"
  # An item that already records PRs keeps them; the awaited one is added once.
  "$AQ" move a running >/dev/null
  "$AQ" set a pr=o/game#7 merged=abcdef0123456789abcdef0123456789abcdef01 >/dev/null
  run "$AQ" handoff a --note "$NOTE" --dir "$WT" --await o/game#12
  assert_success
  # merged: goes with the open PR's add, so the lists never read two refs and one merge (ar-9229).
  assert_equal "$(jq -r '[.pr, (.merged // "")] | join("|")' <<<"$("$AQ" show a --json)")" "o/game#7 o/game#12|"
  # NEGATIVE CONTROL: two handoffs spent, a third is refused, awaiting or not, and the item stays running.
  "$AQ" move a running >/dev/null
  run "$AQ" handoff a --note "$NOTE" --dir "$WT" --await o/game#12
  assert_failure
  assert_output --partial 'a has handed off 2 times (AGENT_HANDOFF_MAX 2): finish it in this session'
  [ -n "$(item running a)" ]
  # A partial item hands off awaiting its PR too: reap parks it on that PR (settle_partial awaits_checks). It was
  # refused, and bar-231's session waited 14h on its final landing's checks (ar-7559).
  "$AQ" add --project game --running --slug pt "pt" >/dev/null
  # Its record is already out of step (two refs, one merge, as a handoff left ar-9096): the --await
  # takes the open one out of pr:, which leaves the merged one beside its merge, and names it in open_pr: (ar-11355).
  "$AQ" set pt partial=yes 'pr=o/game#7 o/game#13' merged=abcdef0123456789abcdef0123456789abcdef01 >/dev/null
  run "$AQ" handoff pt --note "$NOTE" --dir "$WT" --await o/game#13
  assert_success
  assert_equal "$(jq -r '[.state, .end_reason, .awaiting, .partial, .pr, (.merged // ""), .open_pr] | join("|")' <<<"$("$AQ" show pt --json)")" \
    "review|handoff|o/game#13|yes|o/game#7|abcdef0123456789abcdef0123456789abcdef01|o/game#13"
  # A plain handoff afterwards forgets the wait.
  AGENT_HANDOFF_MAX=9 run "$AQ" handoff a --note "$NOTE" --dir "$WT"
  assert_success
  [ -z "$(field "$(item queued a)" awaiting)" ]
}

@test "done ok refuses an item with pr: and no merged:, and its after: item stays queued" {
  "$AQ" add --project game --running --slug p "p" >/dev/null
  legacy next "after: p" --project game "next" >/dev/null
  "$AQ" set p pr=o/game#9999 >/dev/null
  run "$AQ" move p done --status ok
  assert_failure
  assert_output --partial 'p has pr:o/game#9999 and no merged:'
  assert_output --partial 'agent-land'
  [ -f "$(item running p)" ]
  [ -f "$(item queued next)" ]
  assert_equal "$(asked)" ''   # nothing pulled on an unmerged close
  # The ways out: review until it merges, or a close that is not ok.
  "$AQ" move p review
  "$AQ" move p done --status failed
  [ "$(field "$(ls "$AGENT_QUEUE_DIR"/done/*/*-p.md)" status)" = failed ]
}

@test "done ok closes an item with pr: once merged: is set (negative control)" {
  "$AQ" add --project game --running --slug m2 "m2" >/dev/null
  "$AQ" set m2 pr=o/game#9999 merged=abc123 >/dev/null
  run "$AQ" move m2 done --status ok
  assert_success
  assert_output --partial 'm2: running -> done'
  [ "$(field "$(ls "$AGENT_QUEUE_DIR"/done/*/*-m2.md)" status)" = ok ]
}

# ci-cleanup-dotfiles-p1 closed ok 87 s after agent-land queued its validate item: stamped no-pr, the
# verdict had no item to land and #5194 sat 18 h (ar-8576).
@test "done ok refuses an item whose open_pr: waits on an active validate item, and closes once it is done or pr: is set (ar-8576)" {
  "$AQ" add --project game --running --slug p "p" >/dev/null
  "$AQ" add --project game --slug validate-p-abc12345 "review p" >/dev/null
  "$AQ" set validate-p-abc12345 review_pr=O/game#9999 >/dev/null
  "$AQ" set p open_pr=o/game#9999 validate=validate-p-abc12345 >/dev/null
  run "$AQ" move p done --status ok
  assert_failure 7
  assert_output --partial 'p has open_pr:o/game#9999 waiting on its validate item validate-p-abc12345 (queued)'
  [ -f "$(item running p)" ]
  # failed and cancelled are no landing claim: they still close.
  "$AQ" add --project game --running --slug f "f" >/dev/null
  "$AQ" set f open_pr=o/game#9998 validate=validate-p-abc12345 >/dev/null
  "$AQ" move f done --status failed >/dev/null
  [ "$(field "$(ls "$AGENT_QUEUE_DIR"/done/*/*-f.md)" status)" = failed ]
  # The validate item done, the same move closes it.
  "$AQ" move validate-p-abc12345 done --status ok >/dev/null
  run "$AQ" move p done --status ok
  assert_success
  [ "$(field "$(ls "$AGENT_QUEUE_DIR"/done/*/*-p.md)" status)" = ok ]
  # pr: set (the landing agent-land records) closes it while the validate item is still queued.
  "$AQ" add --project game --running --slug q "q" >/dev/null
  "$AQ" add --project game --slug validate-q-abc12345 "review q" >/dev/null
  "$AQ" set q open_pr=o/game#9997 validate=validate-q-abc12345 >/dev/null
  run "$AQ" move q done --status ok
  assert_failure 7
  "$AQ" set q pr=o/game#9997 merged=abc123 >/dev/null
  run "$AQ" move q done --status ok
  assert_success
  # A validate item that reviews another PR is not this PR's verdict: it closes.
  "$AQ" add --project game --running --slug r "r" >/dev/null
  "$AQ" add --project game --slug validate-r-abc12345 "review r" >/dev/null
  "$AQ" set validate-r-abc12345 review_pr=o/private#5 >/dev/null
  "$AQ" set r open_pr=o/game#9996 validate=validate-r-abc12345 >/dev/null
  run "$AQ" move r done --status ok
  assert_success
}

# ar-9063: 15 ok closes in 7 days read no-pr though their kind ends in an answer carried out, a merge or a hand task.
@test "done ok with no PR reads unrated for an item from an ask, a merge train's runner or a session, no-pr for any other source (ar-9063)" {
  for f in ask:vmz4th auto:train session; do
    "$AQ" add --project game --running --slug "o-${f//:/-}" --from "$f" "o" >/dev/null
    "$AQ" move "o-${f//:/-}" done --status ok >/dev/null
    [ "$(field "$(ls "$AGENT_QUEUE_DIR"/done/*/*-o-"${f//:/-}".md)" outcome)" = unrated ] || fail "$f: no PR did not read unrated"
  done
  # A PR it landed still reads landed, and a failed close stays failed: the source only decides the no-PR close.
  "$AQ" add --project game --running --slug o-landed --from session "o" >/dev/null
  "$AQ" set o-landed pr=o/game#1 merged=abc123 >/dev/null
  "$AQ" move o-landed done --status ok >/dev/null
  [ "$(field "$(ls "$AGENT_QUEUE_DIR"/done/*/*-o-landed.md)" outcome)" = landed ]
  "$AQ" add --project game --running --slug o-failed --from auto:train "o" >/dev/null
  "$AQ" move o-failed done --status failed >/dev/null
  [ "$(field "$(ls "$AGENT_QUEUE_DIR"/done/*/*-o-failed.md)" outcome)" = failed ]
  # NEGATIVE CONTROL: another source closed clean with no PR is still a miss.
  for f in human item:o-landed; do
    "$AQ" add --project game --running --slug "o-${f//:/-}" --from "$f" "o" >/dev/null
    "$AQ" move "o-${f//:/-}" done --status ok >/dev/null
    [ "$(field "$(ls "$AGENT_QUEUE_DIR"/done/*/*-o-"${f//:/-}".md)" outcome)" = no-pr ] || fail "$f: no PR did not read no-pr"
  done
}

@test "a new pr: drops the last PR's merged:, so done ok waits for the new merge" {
  "$AQ" add --project game --running --slug re "re" >/dev/null
  "$AQ" set re pr=o/game#1 merged=aaa111 >/dev/null
  "$AQ" set re pr=o/game#1 >/dev/null
  [ "$(field "$(item running re)" merged)" = aaa111 ]
  "$AQ" set re pr=o/game#2 >/dev/null
  [ -z "$(field "$(item running re)" merged)" ]
  run "$AQ" move re done --status ok
  assert_failure; assert_output --partial 'no merged:'
  "$AQ" set re pr=o/game#2 merged=bbb222 >/dev/null
  "$AQ" move re done --status ok
}

@test "setting pr= on a done item keeps its merged: sha" {
  "$AQ" add --project game --running --slug d "d" >/dev/null
  "$AQ" set d pr=o/game#1 merged=aaa111 >/dev/null
  "$AQ" move d done --status ok >/dev/null
  local f
  f="$(ls "$AGENT_QUEUE_DIR"/done/*/*-d.md)"
  "$AQ" set d pr= >/dev/null
  [ -z "$(field "$f" pr)" ]
  [ "$(field "$f" merged)" = aaa111 ]
  "$AQ" set d pr=o/game#2 >/dev/null
  [ "$(field "$f" pr)" = o/game#2 ]
  [ "$(field "$f" merged)" = aaa111 ]
  # Two PRs against one sha would put the lists out of step for reopen --unland: dropped.
  "$AQ" set d "pr=o/game#2 o/game#3" >/dev/null
  [ -z "$(field "$f" merged)" ]
}

# ar-1228: release-lane-reserve's five PRs, written comma-separated, read as one ref (2026-11-09).
@test "pr= written comma-separated is stored as the space list agent-land and reap split, once per PR" {
  "$AQ" add --project game --running --slug cs "cs" >/dev/null
  "$AQ" set cs "pr=o/game#1,o/web#2, o/game#1" >/dev/null
  [ "$(field "$(item running cs)" pr)" = 'o/game#1 o/web#2' ]
  # NEGATIVE CONTROL: a space list is stored as written.
  "$AQ" set cs "pr=o/web#2 o/game#1" >/dev/null
  [ "$(field "$(item running cs)" pr)" = 'o/web#2 o/game#1' ]
  # The same list in either shape is no new pr:, so a done ok item keeps its merged: list.
  "$AQ" set cs merged="aaa111 bbb222" >/dev/null
  "$AQ" move cs done --status ok >/dev/null
  "$AQ" set cs "pr=o/web#2,o/game#1" >/dev/null
  [ "$(field "$(ls "$AGENT_QUEUE_DIR"/done/*/*-cs.md)" merged)" = 'aaa111 bbb222' ]
}

@test "a failed done item still drops merged: on a new pr:, and a title naming merged= does not skip the drop" {
  "$AQ" add --project game --running --slug fd "fd" >/dev/null
  "$AQ" set fd pr=o/game#1 merged=aaa111 >/dev/null
  "$AQ" move fd done --status failed >/dev/null
  local f
  f="$(ls "$AGENT_QUEUE_DIR"/done/*/*-fd.md)"
  "$AQ" set fd pr=o/game#2 >/dev/null
  [ -z "$(field "$f" merged)" ]
  "$AQ" add --project game --running --slug tm "tm" >/dev/null
  "$AQ" set tm pr=o/game#1 merged=aaa111 >/dev/null
  "$AQ" set tm pr=o/game#2 "title=x merged=y" >/dev/null
  [ -z "$(field "$(item running tm)" merged)" ]
}

@test "a failing model-lane never fails the move" {
  printf '#!/usr/bin/env bash\nexit 1\n' > "$SANDBOX/bin/model-lane"; chmod +x "$SANDBOX/bin/model-lane"
  "$AQ" add --project game --running --slug m "m" >/dev/null; "$AQ" set m lane_run=r1 >/dev/null
  run "$AQ" move m done --status ok
  assert_success
  assert_output --partial 'model-lane outcome r1 ok --cause close failed'
  [ -f "$(ls "$AGENT_QUEUE_DIR"/done/*/*-m.md)" ]
}

@test "move --if moves only while the item is still in the state the caller read" {
  "$AQ" add --project game --slug cas "cas" >/dev/null
  "$AQ" move cas running >/dev/null
  run "$AQ" move cas review --if queued
  [ "$status" -eq 3 ]
  assert_output --partial "cas is running, not queued: left as it is"
  [ -f "$(item running cas)" ]
  run "$AQ" move cas done --status failed --if queued
  [ "$status" -eq 3 ]
  [ -f "$(item running cas)" ]
  run "$AQ" move cas review --if running
  assert_success
  [ -f "$(item review cas)" ]
}

# agent-land's exit 5 parked p2, ar-10175 and ar-8095 in review with open_pr: alone; reap reads pr:, so each sat until
# a hand set pr= (2026-12-17, ar-10218).
@test "a move to review with no pr: records the open_pr: its landing set, so reap reads its PR with no hand edit (ar-10218)" {
  "$AQ" add --project game --running --slug rv "rv" >/dev/null
  "$AQ" set rv open_pr=o/game#21 >/dev/null
  "$AQ" move rv review --if running >/dev/null
  assert_equal "$(jq -r '[.state, .pr, .open_pr] | join("|")' <<<"$("$AQ" show rv --json)")" "review|o/game#21|o/game#21"
  run "$AQ" list --state review --json
  assert_equal "$(jq -r 'select(.slug == "rv") | .pr' <<<"$output")" o/game#21
  # NEGATIVE CONTROL: a pr: already recorded (a split item's first PR) is kept, and no open_pr: records none.
  "$AQ" add --project game --running --slug rk "rk" >/dev/null
  "$AQ" set rk pr=o/game#7 open_pr=o/private#8 >/dev/null
  "$AQ" move rk review >/dev/null
  assert_equal "$(jq -r .pr <<<"$("$AQ" show rk --json)")" o/game#7
  # A list (one PR per repo) is recorded whole.
  "$AQ" add --project game --running --slug rl "rl" >/dev/null
  "$AQ" set rl "open_pr=o/game#8 o/app#1" >/dev/null
  "$AQ" move rl review >/dev/null
  assert_equal "$(jq -r .pr <<<"$("$AQ" show rl --json)")" "o/game#8 o/app#1"
  "$AQ" add --project game --running --slug rn "rn" >/dev/null
  "$AQ" move rn review >/dev/null
  assert_equal "$(jq -r '.pr // ""' <<<"$("$AQ" show rn --json)")" ""
  # A validate item reviews its author's PR and owns none.
  "$AQ" add --project game --running --slug validate-rv-abc12345 "review rv" >/dev/null
  "$AQ" set validate-rv-abc12345 review_pr=o/game#21 open_pr=o/game#21 >/dev/null
  "$AQ" move validate-rv-abc12345 review >/dev/null
  assert_equal "$(jq -r '.pr // ""' <<<"$("$AQ" show validate-rv-abc12345 --json)")" ""
}

@test "move back to queued drops where the item ran and keeps who worked it" {
  "$AQ" add --project game --running --session game-agent-1 --slug b "b"
  "$AQ" set b origin=run account=main
  "$AQ" claim b --sid s1 && "$AQ" claim b --sid s2
  "$AQ" move b review
  run "$AQ" move b queued
  assert_success
  f="$(item queued b)"
  for k in session window started review origin; do [ -z "$(field "$f" "$k")" ] || { echo "$k left"; return 1; }; done
  [ "$(field "$f" sessions)" = "s1 s2" ]
  [ "$(field "$f" account)" = main ]
  [ "$(field "$f" slug)" = b ]
  [ -n "$(sed -n '/^---$/,$p' "$f" | sed 1d)" ]
}

@test "move to waiting is refused: waiting is no state any more" {
  "$AQ" add --project game --running --slug nw "nw" >/dev/null
  run "$AQ" move nw waiting
  assert_failure
  assert_output --partial "state is queued, running, review or done, not waiting"
  [ -f "$(item running nw)" ]
}

# plan dispatch-event-wake: the wake file is what fleet-dispatch-kick.path watches. One write in item_event
# covers every transition, so a start (queued -> running) is no event and a kick's own starts wake nothing.
@test "an item added to the queue or closed wakes a dispatch kick; a start, a set and a running add do not (dispatch-event-wake)" {
  export FLEET_DISPATCH_DIR="$SANDBOX/dispatch"
  wake="$FLEET_DISPATCH_DIR/.wake"
  "$AQ" add --project game --slug w1 "w1"
  grep -q 'item-added w1' "$wake" || fail "an add wrote no wake: $(cat "$wake" 2>/dev/null)"
  rm -f "$wake"
  "$AQ" set w1 session=game-agent-1 account=main
  "$AQ" move w1 running
  "$AQ" move w1 review
  [ ! -e "$wake" ] || fail "a set or a move to running or review wrote a wake"
  "$AQ" move w1 done --status ok
  grep -q 'item-moved w1' "$wake" || fail "a close wrote no wake"
  # What the queue asks for wakes a kick too, after its event is written, so that kick finds it.
  "$AQ" add --project game --mode plan --slug p1 "p1"
  grep -q 'asked: start p1$' "$wake" || fail "a start asked for wrote no wake: $(cat "$wake")"
  rm -f "$wake"
  "$AQ" add --running --project game --slug w2 "w2"
  [ ! -e "$wake" ] || fail "an add of a running item wrote a wake"
  "$AQ" add --project game --slug w3 "w3"
  rm -f "$wake"
  "$AQ" drop w3 --why "not wanted"
  grep -q 'w3' "$wake" || fail "a cancel wrote no wake"
}

# ar-8320: a worker's own wake reaches no kick (the kick runs on the lease holder), so its close waited for the
# holder's minute record import, 31 to 111 s for 22 of 441 closes on 2026-12-06.
@test "a close on a worker wakes the lease holder's kick through a transient unit, marked after its record line; an add and a close on the holder do not (ar-8320)" {
  export FLEET_DISPATCH_DIR="$SANDBOX/dispatch"
  local runs="$NOTES_FIXTURE/systemd-run.log"
  printf '#!/usr/bin/env bash\nprintf "%%s\\n" "$*" >> "%s"\n' "$runs" > "$SANDBOX/bin/systemd-run"
  : > "$runs"   # present and empty: a close that sends no wake fails on the output, the bug, not on a missing file
  # The record line's instant: the notes stub keeps no ingest line, so this wrapper notes when it was written.
  mv "$SANDBOX/bin/notes" "$SANDBOX/bin/notes-real"
  printf '#!/usr/bin/env bash\n[ "${1:-} ${2:-} ${6:-}" != "ingest record item-moved" ] || date +%%s%%N >> "%s"\nexec "%s" "$@"\n' \
    "$NOTES_FIXTURE/recorded" "$SANDBOX/bin/notes-real" > "$SANDBOX/bin/notes"
  chmod +x "$SANDBOX/bin/systemd-run" "$SANDBOX/bin/notes"
  # Negative control: on the holder (the sandbox's fleet-lease stub) a close's own wake is the kick's.
  "$AQ" add --project game --slug h1 "h1"
  "$AQ" move h1 done --status ok
  [ ! -s "$runs" ] || fail "a close on the holder went over ssh: $(cat "$runs")"
  export FLEET_LEASE_STUB_RC=1 FLEET_LEASE_STUB_HOLDER=hub FLEET_HOST=wk
  "$AQ" add --project game --slug w1 "w1"
  [ ! -s "$runs" ] || fail "an add went to the holder before its store has it: $(cat "$runs")"
  "$AQ" move w1 done --status ok
  run cat "$runs"
  assert_output --regexp '^--user --quiet --collect --no-block -p RuntimeMaxSec=60 .*/fleet-host-run hub bash -c .*dispatch_wake_worker.* dispatch-wake wk [0-9]+ wk: item-moved w1$'
  local at
  at=$(awk '{ print $(NF - 3) }' "$runs")
  [ "$at" -ge "$(tail -n 1 "$NOTES_FIXTURE/recorded")" ] || fail "the mark $at is before the close's record line"
}

# watch_fixture <slug> <tags> <title>: a running item, and a watch-companion-loop stub that logs each call,
# in watch.log, whether the queue lock was free then, and exits NOTES_FIXTURE/watch.rc.
watch_fixture() {
  mkdir -p "$AGENT_QUEUE_DIR/running"
  printf 'slug: %s\nproject: game\npriority: urgent\nfrom: fleet-bench\ntags: %s\nqueued: 2026-11-24T10:00:00Z\nstarted: 2026-11-24T10:00:00Z\n---\n%s\n' \
    "$1" "$2" "$3" > "$AGENT_QUEUE_DIR/running/20261124-100000-$1.md"
  cat > "$SANDBOX/bin/watch-companion-loop" <<'EOS'
#!/usr/bin/env bash
# `quarantined` is a read of the quarantines in force, answered from NOTES_FIXTURE/quarantined and not logged
[ "$1" != quarantined ] || { cat "$NOTES_FIXTURE/quarantined" 2>/dev/null; exit 0; }
held=free; flock -n "$AGENT_QUEUE_DIR/.lock" true 2>/dev/null || held=held
printf 'watch-companion-loop %s lock=%s\n' "$*" "$held" >> "$NOTES_FIXTURE/watch.log"
rc=$(cat "$NOTES_FIXTURE/watch.rc" 2>/dev/null || echo 0)
case "$rc" in 0) ;; 2) echo "no watch named $2" ;; 75) echo "lock busy" ;; *) echo "TRIP: board-chain 12 KPIs over" ;; esac
exit "$rc"
EOS
  # fleet-triage triage --route answers the route in NOTES_FIXTURE/route (an agent route, -, by default)
  cat > "$SANDBOX/bin/fleet-triage" <<'EOS'
#!/usr/bin/env bash
[ "$1 $2" = "triage --route" ] || exit 2
printf '%s\t%s\t-\t\n' "$3" "$(cat "$NOTES_FIXTURE/route" 2>/dev/null || echo -)"
EOS
  chmod +x "$SANDBOX/bin/watch-companion-loop" "$SANDBOX/bin/fleet-triage"
}

@test "move done ok refuses a red check(watch) item while its watch trips, outside the lock; it closes once the watch reads OK (ar-5414)" {
  watch_fixture red-chain 'red watch' 'check(watch): board-chain tripped since 2026-11-20, expected: chain OK'
  printf '1\n' > "$NOTES_FIXTURE/watch.rc"
  run "$AQ" move red-chain done --status ok
  assert_failure 6
  assert_output --partial 'red-chain is a red item for watch board-chain, and done ok would say that red is gone: watch board-chain did not read OK on recheck (exit 1): TRIP: board-chain 12 KPIs over'
  assert_output --partial 'agent-land <N>'
  assert_output --partial 'agent-queue move red-chain review'
  [ -f "$(item running red-chain)" ]
  assert_equal "$(cat "$NOTES_FIXTURE/watch.log")" 'watch-companion-loop recheck board-chain lock=free'
  # A failed or cancelled close says nothing about the red, so it reads no probe.
  : > "$NOTES_FIXTURE/watch.log"
  run "$AQ" move red-chain review
  assert_success
  [ ! -s "$NOTES_FIXTURE/watch.log" ]
  # A close whose --if no longer holds reads 3 before any probe: reap gets the move, not the watch.
  run "$AQ" move red-chain done --status ok --if running
  assert_failure 3
  assert_output --partial 'red-chain is review, not running'
  [ ! -s "$NOTES_FIXTURE/watch.log" ]
  # Once the watch reads OK, the same close goes through.
  printf '0\n' > "$NOTES_FIXTURE/watch.rc"
  run "$AQ" move red-chain done --status ok
  assert_success
  assert_equal "$(field "$(ls "$AGENT_QUEUE_DIR"/done/*/*-red-chain.md)" status)" ok
  assert_equal "$(cat "$NOTES_FIXTURE/watch.log")" 'watch-companion-loop recheck board-chain lock=free'
}

@test "move done ok on a red watch item closes while the watch trips under a quarantine with an owner, and refuses once none holds (ar-5973)" {
  bats_require_minimum_version 1.5.0
  watch_fixture red-quar 'red watch' 'check(watch): board-chain tripped'
  printf '1\n' > "$NOTES_FIXTURE/watch.rc"
  # An owner of `-` or another watch's quarantine is no quarantine of this watch's.
  printf 'other-watch\t2026-12-02T00:00:00-08:00\tar-9\twaits\nboard-chain\t2026-12-02T00:00:00-08:00\t-\twaits\n' > "$NOTES_FIXTURE/quarantined"
  run "$AQ" move red-quar done --status ok
  assert_failure 6
  [ -f "$(item running red-quar)" ]
  printf 'other-watch\t2026-12-02T00:00:00-08:00\tar-9\twaits\nboard-chain\t2026-12-02T00:00:00-08:00\task:aRMp2v\twaits on the human\n' > "$NOTES_FIXTURE/quarantined"
  run --separate-stderr "$AQ" move red-quar done --status ok
  assert_success
  [[ "$stderr" == *'watch: board-chain still trips on recheck, quarantined under ask:aRMp2v until 2026-12-02T00:00:00-08:00, so its close is not probed'* ]]
  assert_equal "$(field "$(ls "$AGENT_QUEUE_DIR"/done/*/*-red-quar.md)" status)" ok
}

@test "move done reads no probe for a non-red item, a red item for no watch, or a failed close (ar-5414)" {
  watch_fixture plain 'infra' 'check(watch): board-chain tripped'
  printf '1\n' > "$NOTES_FIXTURE/watch.rc"
  run "$AQ" move plain done --status ok
  assert_success
  watch_fixture red-alert 'red' 'check(alert): disk full on razer'
  run "$AQ" move red-alert done --status ok
  assert_success
  watch_fixture red-fail 'red watch' 'check(watch): board-chain tripped'
  run "$AQ" move red-fail done --status failed
  assert_success
  [ ! -s "$NOTES_FIXTURE/watch.log" ]
  # A watch routed to alert or owned: closes ok while it trips: its job was the ask or the owner.
  watch_fixture red-owned 'red watch' 'check(watch): board-chain tripped'
  printf 'owned:ar-1\n' > "$NOTES_FIXTURE/route"
  run "$AQ" move red-owned done --status ok
  assert_success
  assert_output --partial 'watch board-chain routes to owned:ar-1, so its close is not probed'
  watch_fixture red-asked 'red watch' 'check(watch): board-chain tripped'
  printf 'alert\n' > "$NOTES_FIXTURE/route"
  run "$AQ" move red-asked done --status ok
  assert_success
  assert_output --partial 'routes to alert'
  [ ! -s "$NOTES_FIXTURE/watch.log" ]
  # A route fleet-triage cannot read (the routes file gone, exit 2) leaves the close to the probe.
  watch_fixture red-unrouted 'red watch' 'check(watch): board-chain tripped'
  printf '#!/usr/bin/env bash\nexit 2\n' > "$SANDBOX/bin/fleet-triage"
  run "$AQ" move red-unrouted done --status ok
  assert_failure 6
  assert_equal "$(cat "$NOTES_FIXTURE/watch.log")" 'watch-companion-loop recheck board-chain lock=free'
}

@test "move done ok on a red watch item: a watch not known here closes and says so, a busy loop lock exits 75 for a retry (ar-5414)" {
  bats_require_minimum_version 1.5.0
  watch_fixture red-gone 'red watch' 'check(watch): board-chain tripped'
  printf '2\n' > "$NOTES_FIXTURE/watch.rc"
  run --separate-stderr "$AQ" move red-gone done --status ok
  assert_success
  [[ "$stderr" == *'watch: board-chain not known here (exit 2), skipping probe check'* ]]
  watch_fixture red-busy 'red watch' 'check(watch): board-chain tripped'
  printf '75\n' > "$NOTES_FIXTURE/watch.rc"
  run --separate-stderr "$AQ" move red-busy done --status ok
  assert_failure 75
  [[ "$stderr" == *'could not take the lock (exit 75); re-run'* ]]
  [ -f "$(item running red-busy)" ]
}

# red_fixture <slug> <extra header lines>: a running red runner item with cause:c0ffee01, and a fleet-triage stub whose
# `triage --causes` prints NOTES_FIXTURE/causes and exits NOTES_FIXTURE/causes.rc, logging each call in triage.log.
red_fixture() {
  mkdir -p "$AGENT_QUEUE_DIR/running"
  printf 'slug: %s\nproject: game\npriority: urgent\nfrom: fleet-bench\ntags: red cause:c0ffee01\n%squeued: 2026-11-24T10:00:00Z\nstarted: 2026-11-24T10:00:00Z\n---\nfix(runner): gc is FAILED\n' \
    "$1" "${2:-}" > "$AGENT_QUEUE_DIR/running/20261124-100000-$1.md"
  cat > "$SANDBOX/bin/fleet-triage" <<'EOS'
#!/usr/bin/env bash
printf '%s\n' "$*" >> "$NOTES_FIXTURE/triage.log"
[ "$1 $2" = "triage --causes" ] || exit 2
cat "$NOTES_FIXTURE/causes" 2>/dev/null
exit "$(cat "$NOTES_FIXTURE/causes.rc" 2>/dev/null || echo 0)"
EOS
  chmod +x "$SANDBOX/bin/fleet-triage"
}

# ar-9703 closed ok with no merge and no proves_at while its alert still fired; triage reopened its row 12 minutes later
# and escalated the cause as a fix that did not hold (plan pasted-content-id-4d39-abstract-llama P7).
@test "move done ok refuses a red item whose cause triage still lists until it has proves_at or a merge; a cleared cause, a failed close or an unreadable list closes (ar-9813)" {
  bats_require_minimum_version 1.5.0
  printf 'red alert cause:0000beef\tcheck(alert): other firing\nred cause:c0ffee01 retry:x\tfix(runner): gc is\n' > "$NOTES_FIXTURE/causes"
  red_fixture red-gc
  run "$AQ" move red-gc done --status ok
  assert_failure 6
  assert_output --partial 'red-gc is a red item whose cause c0ffee01 triage still lists'
  assert_output --partial 'agent-queue set red-gc proves_at='
  [ -f "$(item running red-gc)" ]
  # With its proof time set, the same close goes through, and reads no list.
  : > "$NOTES_FIXTURE/triage.log"
  run "$AQ" set red-gc proves_at=2026-11-25T12:00:00Z
  assert_success
  run "$AQ" move red-gc done --status ok
  assert_success
  assert_equal "$(field "$(ls "$AGENT_QUEUE_DIR"/done/*/*-red-gc.md)" status)" ok
  [ ! -s "$NOTES_FIXTURE/triage.log" ]
  # A merged fix owns its cause past the close (triage-cause-tries), so it closes while the cause is listed.
  red_fixture red-merged $'pr: o/game#12\nmerged: abc123\n'
  run "$AQ" move red-merged done --status ok
  assert_success
  # A failed close says nothing about the red.
  red_fixture red-fail
  run "$AQ" move red-fail done --status failed
  assert_success
  [ ! -s "$NOTES_FIXTURE/triage.log" ]
  # A cause the list no longer holds (a longer cause that starts with it is another) closes.
  printf 'red cause:c0ffee012\tfix(runner): gc2 is\n' > "$NOTES_FIXTURE/causes"
  red_fixture red-cleared
  run "$AQ" move red-cleared done --status ok
  assert_success
  # A list fleet-triage cannot read is said, and the close goes through.
  printf '1\n' > "$NOTES_FIXTURE/causes.rc"
  red_fixture red-unread
  run --separate-stderr "$AQ" move red-unread done --status ok
  assert_success
  [[ "$stderr" == *"red-unread's cause c0ffee01 not checked (fleet-triage triage --causes could not be read)"* ]]
}

# ar-10925's fix merged and closed with no proves_at at 05:05Z on 2026-12-21; its CronJob next ran a day later, and triage
# queued the red again at 05:47Z.
@test "move done ok on a merged red alert item stamps proves_at from its CronJob's next run; its own proves_at stays, and another subject or an unread Prometheus stamps none (ar-10954)" {
  bats_require_minimum_version 1.5.0
  export CC_PROM_URL=http://prom.test
  cat > "$SANDBOX/bin/curl" <<'EOS'
#!/usr/bin/env bash
printf '%s\n' "$*" >> "$NOTES_FIXTURE/curl.log"
[ ! -e "$NOTES_FIXTURE/prom.down" ] || exit 7
r=
case "$*" in *'kube_cronjob_next_schedule_time{cronjob="pg-backup"}'*) r='{"metric":{},"value":[1,"1797996000"]}' ;; esac
printf '{"status":"success","data":{"resultType":"vector","result":[%s]}}\n' "$r"
EOS
  chmod +x "$SANDBOX/bin/curl"
  # alert_item <slug> <subject> <extra header lines>: red_fixture's item as a firing alert's
  alert_item() {
    red_fixture "$1" "$3"
    sed -i "s/^tags: red /tags: red alert /; s/^fix(runner): .*/check(alert): WorkloadCpuOverRequest $2 firing since 2026-12-20/" "$(item running "$1")"
  }
  local merged=$'pr: o/game#12\nmerged: abc123\n'
  alert_item cron pg-backup "$merged"
  run "$AQ" move cron done --status ok
  assert_success
  assert_equal "$(field "$(done_item cron)" proves_at)" "$(date -u -d @1797996000 +%FT%TZ)"
  assert_equal "$(field "$(done_item cron)" status)" ok
  # proves_run repeats it in the JSON triage reads, so the hold is not cut at a day (causes.rs settling).
  assert_equal "$("$AQ" list --json --state all --since "$(date -d yesterday +%F)" | jq -r 'select(.slug == "cron") | .proves_run == .proves_at')" true
  # Taking the PR off takes its time off too, so the next close reads the job's next run again.
  run "$AQ" reopen cron --unland o/game#12
  assert_success
  assert_equal "$(field "$(item running cron)" proves_at)$(field "$(item running cron)" proves_run)" ''
  rm "$(item running cron)"   # it holds the cause, so no other item of it could be reopened
  # NEGATIVE CONTROLS: the fixer's own time stands, the job's run beside it, and an alert on no CronJob gets neither.
  alert_item own pg-backup "${merged}"$'proves_at: 2026-12-22T04:00:00Z\n'
  run "$AQ" move own done --status ok
  assert_success
  assert_equal "$(field "$(done_item own)" proves_at) $(field "$(done_item own)" proves_run)" '2026-12-22T04:00:00Z 2026-12-23T03:20:00Z'
  # Taking its PR off drops the job's run alone: no close would set the fixer's time again.
  run "$AQ" reopen own --unland o/game#12
  assert_success
  assert_equal "$(field "$(item running own)" proves_at) $(field "$(item running own)" proves_run)" '2026-12-22T04:00:00Z '
  alert_item node deskslim-1 "$merged"
  run --separate-stderr "$AQ" move node done --status ok
  assert_success
  assert_equal "$(field "$(done_item node)" proves_at)" ''
  [[ "$stderr" != *proves_at* ]]
  # A close with no merge claims no fix: it is refused as any red's, naming the time to set.
  printf 'red alert cause:c0ffee01\tcheck(alert): WorkloadCpuOverRequest pg-backup firing\n' > "$NOTES_FIXTURE/causes"
  alert_item bare pg-backup ''
  run "$AQ" move bare done --status ok
  assert_failure 6
  assert_output --partial "agent-queue set bare proves_at=2026-12-23T03:20:00Z, its CronJob's next run"
  # The time it names is held in full, as proves_run says.
  run "$AQ" set bare proves_at=2026-12-23T03:20:00Z
  assert_success
  run "$AQ" move bare done --status ok
  assert_success
  assert_equal "$(field "$(done_item bare)" proves_run)" 2026-12-23T03:20:00Z
  # A Prometheus that does not answer is said, and the close goes through.
  : > "$NOTES_FIXTURE/prom.down"
  alert_item down pg-backup "$merged"
  run --separate-stderr "$AQ" move down done --status ok
  assert_success
  assert_equal "$(field "$(done_item down)" proves_at)" ''
  [[ "$stderr" == *'down: proves_at not set, since Prometheus could not be asked whether pg-backup is a CronJob'* ]]
}

# ar-7347, hc-1589, ucp-4259 and ar-7851 closed ok with no PR and each kept its reason elsewhere (a body, a plan,
# a transcript), so an audit of the no-pr closes read none from the item (ar-9097).
@test "done ok that stamps no-pr from a session or script needs --why, kept as close_why and in the item-moved event; a pr, a report-exit kind and a terminal need none (ar-9097)" {
  story_notes
  export DISPATCH_KINDS="$REPO_ROOT/.config/fleet-dispatch/kinds.json"
  for s in np ok chk term; do "$AQ" add --project game --running --slug "$s" "$s" >/dev/null; done
  "$AQ" set ok pr=o/game#7 merged=abc123 >/dev/null
  "$AQ" set chk type=check >/dev/null
  # A pr-exit item with no pr: is refused, naming the form, and stays running.
  run env CLAUDE_CODE_SESSION_ID=sess-1 "$AQ" move np done --status ok
  assert_failure
  assert_output --partial 'done ok stamps it no-pr'
  assert_output --partial 'agent-queue move np done --status ok --why "<what made a PR unneeded'
  [ -f "$(item running np)" ]
  # A script with an item (AGENT_QUEUE_ITEM) owes it too, and a multi-line reason is refused.
  run env AGENT_QUEUE_ITEM=np "$AQ" move np done --status ok
  assert_failure
  run env CLAUDE_CODE_SESSION_ID=sess-1 "$AQ" move np done --status ok --why $'two\nlines'
  assert_failure
  assert_output --partial '--why is one line'
  # With --why it closes, outcome no-pr, the reason on the item and in the event.
  run env CLAUDE_CODE_SESSION_ID=sess-1 "$AQ" move np done --status ok --why "the test was fixed by playground #3596"
  assert_success
  assert_equal "$(field "$(done_item np)" outcome)" no-pr
  assert_equal "$(field "$(done_item np)" close_why)" "the test was fixed by playground #3596"
  run grep -c -- '--action item-moved .*--item np .*--to done --why running -> done (ok): the test was fixed by playground #3596' "$NOTES_FIXTURE/calls.log"
  assert_output 1
  # A pr: close and a report-exit kind (check) need none, and a --why on an ok close is kept either way.
  CLAUDE_CODE_SESSION_ID=sess-1 "$AQ" move ok done --status ok >/dev/null
  assert_equal "$(field "$(done_item ok)" outcome)" landed
  CLAUDE_CODE_SESSION_ID=sess-1 "$AQ" move chk done --status ok --why "clean" >/dev/null
  assert_equal "$(field "$(done_item chk)" outcome)" unrated
  assert_equal "$(field "$(done_item chk)" close_why)" clean
  # The human at a terminal owes none, as with a cancel.
  "$AQ" move term done --status ok >/dev/null
  assert_equal "$(field "$(done_item term)" outcome)" no-pr
  # An untyped phase its plan ticks "(no PR: ...)" is typed check at the close, so a session owes it no --why (ar-8838).
  printf '# P\n\n## Phases\n\n- [ ] board pass\n' > "$SANDBOX/cw.md"
  AGENT_QUEUE_START=0 "$AQ" add --plan "$SANDBOX/cw.md" --project game >/dev/null || fail "add cw"
  sed -i 's/- \[ \] board pass/- [x] board pass (no PR: 12 rows briefed)/' "$SANDBOX/cw.md"
  run env CLAUDE_CODE_SESSION_ID=sess-1 "$AQ" move cw-p1 done --status ok
  assert_success
  assert_equal "$(field "$(done_item cw-p1)" type)/$(field "$(done_item cw-p1)" outcome)" check/unrated
}

@test "a close ok whose work a merged PR did reads unrated as landed_by_other, and an untyped phase ticked (no PR: ...) closes as kind check (ar-8838)" {
  export DISPATCH_KINDS="$REPO_ROOT/.config/fleet-dispatch/kinds.json" AGENT_QUEUE_PR_CACHE="$SANDBOX/pr-cache"
  gh_script "cat \"$SANDBOX/pr-\$3\""
  echo OPEN > "$SANDBOX/pr-7"; echo MERGED > "$SANDBOX/pr-8"
  for s in lb nr; do "$AQ" add --project game --running --slug "$s" "fix(game): $s" >/dev/null; done
  "$AQ" set lb note="its row" >/dev/null
  # No PR named, a bare number, or an open PR: refused, the item stays running.
  run "$AQ" move lb done --status ok --end landed_by_other
  assert_failure; assert_output --partial "--why names the merged PR that landed it"
  run "$AQ" move lb done --status ok --end landed_by_other --why "already done, see Org/game#8"
  assert_failure; assert_output --partial 'landed by <owner>/<repo>#N'
  run "$AQ" move lb done --status ok --end landed_by_other --why "landed by Org/game#7"
  assert_failure; assert_output --partial "is OPEN here, not MERGED"
  [ -f "$(item running lb)" ]
  run "$AQ" move lb done --status ok --end landed_by_other --why "landed by https://github.com/Org/game/pull/8: its P2 did it"
  assert_success
  f="$(done_item lb)"
  assert_equal "$(field "$f" outcome)" unrated
  assert_equal "$(field "$f" end_reason)" landed_by_other
  assert_equal "$(field "$f" note)" "landed by https://github.com/Org/game/pull/8: its P2 did it; was: its row"
  assert_equal "$(field "$f" pr)" ''
  # NEGATIVE CONTROL: the same fix closed ok with no PR and no end is still the miss.
  "$AQ" move nr done --status ok >/dev/null
  assert_equal "$(field "$(done_item nr)" outcome)" no-pr
  # A phase ticked "(no PR: ...)" is a check; one ticked with its PR (its text naming "no PR" mid-line), or a typed one, keeps kind pr.
  printf '# P\n\n## Phases\n\n- [ ] board pass\n' > "$SANDBOX/np.md"
  printf '# P\n\n## Phases\n\n- [ ] the change\n' > "$SANDBOX/wp.md"
  printf '# P\n\n## Phases\n\n- [ ] the fix\n' > "$SANDBOX/tp.md"
  for p in np wp tp; do AGENT_QUEUE_START=0 "$AQ" add --plan "$SANDBOX/$p.md" --project game >/dev/null || fail "add $p"; done
  "$AQ" set tp-p1 type=fix >/dev/null
  sed -i 's/- \[ \] board pass/- [x] board pass (no PR: 12 rows briefed)/' "$SANDBOX/np.md"
  sed -i 's/- \[ \] the change/- [x] the change for items with no PR (Org\/game#8)/' "$SANDBOX/wp.md"
  sed -i 's/- \[ \] the fix/- [x] the fix (no PR: done by hand)/' "$SANDBOX/tp.md"
  for p in np wp tp; do "$AQ" move "$p-p1" done --status ok >/dev/null || fail "close $p-p1"; done
  assert_equal "$(for p in np wp tp; do printf '%s/%s ' "$(field "$(done_item "$p-p1")" type)" "$(field "$(done_item "$p-p1")" outcome)"; done)" 'check/unrated /no-pr fix/no-pr '
}

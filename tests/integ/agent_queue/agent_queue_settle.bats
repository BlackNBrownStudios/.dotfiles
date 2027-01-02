#!/usr/bin/env bats
# agent-queue settle: cancel, return and a failed phase, human work, and who and why a close records.
# Everything lives in the sandbox HOME; tmux is the recording stub. The setup and fixtures are in common.bash beside it.

load 'common'

@test "cancel moves a queued item to done, and kills the session dispatch made for a running item" {
  export FLEET_HOST=ws
  "$AQ" add --project game --slug q "q"
  run "$AQ" drop q
  assert_success
  [ "$(field "$(ls "$AGENT_QUEUE_DIR"/done/*/*-q.md)" status)" = cancelled ]
  run grep -c kill-session "$NOTES_FIXTURE/calls.log"
  assert_output 0
  "$AQ" add --project game --running --session game-agent-2 --slug r "r"
  "$AQ" set r origin=run host=ws
  run "$AQ" drop r
  assert_success
  run grep -- "-L lab kill-session -t =game-agent-2" "$NOTES_FIXTURE/calls.log"
  assert_success
  run "$AQ" drop r
  assert_failure; assert_output --partial "nothing active"
  # fleet-dispatch writes <server>:<tmux session>: the kill goes to that server.
  "$AQ" add --project game --running --session default:game-agent-3 --slug s "s"
  "$AQ" set s origin=hand host=ws
  run "$AQ" drop s
  assert_success
  run grep -- "-L default kill-session -t =game-agent-3" "$NOTES_FIXTURE/calls.log"
  assert_success
  # An item with no host: ran wherever its starter did, so nothing is closed: returning two razer-laptop
  # items from cachyos killed the same-named sessions there (2026-12-31, ar-13004).
  "$AQ" add --project game --running --session lab:game-agent-6 --slug nohost "no host"
  "$AQ" set nohost origin=run
  run "$AQ" drop nohost --why "done another way"
  assert_success
  assert_output --partial "the item records no host:"
  run grep -- "kill-session -t =game-agent-6" "$NOTES_FIXTURE/calls.log"
  assert_failure
}


# 2026-11-24 22:45Z: dotfiles-agent-22 returned its own item, the return killed its session, and the
# `add --after` it chained next never ran (ar-5293).
@test "return or cancel from the item's own session leaves that session up; another caller's still closes it" {
  export FLEET_HOST=ws
  "$AQ" add --project game --running --from shepherd --session lab:game-agent-4 --slug mine "mine"
  "$AQ" set mine origin=run host=ws
  echo game-agent-4 > "$NOTES_FIXTURE/tmux.session"
  TMUX="/tmp/tmux-1000/lab,1,0" AGENT_QUEUE_ITEM=mine run "$AQ" drop mine --why "done another way"
  assert_success
  assert_output --partial "left lab:game-agent-4 open: it is the caller's own session"
  run grep -c kill-session "$NOTES_FIXTURE/calls.log"
  assert_output 0
  # negative control: the same item closed from another session kills its session
  "$AQ" add --project game --running --from shepherd --session lab:game-agent-5 --slug theirs "theirs"
  "$AQ" set theirs origin=run host=ws
  TMUX="/tmp/tmux-1000/lab,1,0" AGENT_QUEUE_ITEM=mine run "$AQ" drop theirs --why "done another way"
  assert_success
  run grep -- "-L lab kill-session -t =game-agent-5" "$NOTES_FIXTURE/calls.log"
  assert_success
  # The event is written before the kill, so a kill that ends its caller cannot lose it (ar-4902).
  ev=$(grep -n -- "--action item-cancelled.*theirs\|theirs.*--action item-cancelled" "$NOTES_FIXTURE/calls.log" | tail -n 1 | cut -d: -f1)
  kill=$(grep -n -- "-L lab kill-session -t =game-agent-5" "$NOTES_FIXTURE/calls.log" | cut -d: -f1)
  [ -n "$ev" ] && [ "$ev" -lt "$kill" ]
}

# ar-7884: ar-3360 and ar-3430 were cancelled as a duplicate and as done, and reap handed their rows back.
@test "drop --as done, duplicate or moot records cancel_as:, needs a why, and takes no other value" {
  "$AQ" add --project game --from shepherd --slug d1 "d1"
  "$AQ" add --project game --from shepherd --slug d2 "d2"
  "$AQ" add --project game --from shepherd --slug d3 "d3"
  run "$AQ" drop d1 --as gone --why "x"
  assert_failure; assert_output --partial "is done, duplicate or moot, not gone"
  run "$AQ" drop d1 --as duplicate
  assert_failure; assert_output --partial "duplicate drops the item's board row with its --why"
  [ -n "$(item queued d1)" ]
  CLAUDE_CODE_SESSION_ID=sess-9 run "$AQ" drop d1 --as duplicate --why "duplicate of d2"
  assert_success
  f="$(ls "$AGENT_QUEUE_DIR"/done/*/*-d1.md)"
  [ "$(field "$f" cancel_as)" = duplicate ]
  [ "$(field "$f" cancel_why)" = "duplicate of d2" ]
  # move done --status cancelled takes it too; a plain drop records none, and no other move takes it
  run "$AQ" move d2 running --as done
  assert_failure; assert_output --partial "and --ask record a cancel"
  CLAUDE_CODE_SESSION_ID=sess-9 run "$AQ" move d2 done --status cancelled --as done --why "landed by #12"
  assert_success
  [ "$(field "$(ls "$AGENT_QUEUE_DIR"/done/*/*-d2.md)" cancel_as)" = done ]
  CLAUDE_CODE_SESSION_ID=sess-9 run "$AQ" drop d3 --why "blocked"
  assert_success
  [ -z "$(field "$(ls "$AGENT_QUEUE_DIR"/done/*/*-d3.md)" cancel_as)" ]
}

# ar-8161: sessions cancelled moot, stale and owned-by work plainly, and agent-land so cancelled a validate item
# whose PR head moved; reap read each as a failed run, un-started the row, and the next fill ran it again.
@test "a session's plain drop of a row item is refused; --as moot or a terminal drop closes it" {
  "$AQ" add --project game --from board:game:g2-7 --slug r1 "row work" >/dev/null
  "$AQ" add --project game --from shepherd --slug r2 "linked row work" >/dev/null
  "$AQ" set r2 row=game:g2-8 >/dev/null
  "$AQ" add --project game --from board:game:g2-9 --slug r3 "row work, the human's hand" >/dev/null
  CLAUDE_CODE_SESSION_ID=sess-9 run "$AQ" drop r1 --why "moot: the loader rewrite removed it"
  assert_failure
  assert_output --partial "r1 works board row game:g2-7, and a plain drop hands that row back to run again"
  # Owned by another item: the refusal points at a return gated on the owner's row (agent_queue_move.bats tests that gate).
  assert_output --partial "agent-queue return r1"
  assert_output --partial "--gate after/<that item's row id>"
  AGENT_QUEUE_ITEM=sweeper run "$AQ" move r2 done --status cancelled --why "stale"
  assert_failure; assert_output --partial "r2 works board row game:g2-8"
  [ -n "$(item queued r1)" ] && [ -n "$(item queued r2)" ]
  CLAUDE_CODE_SESSION_ID=sess-9 run "$AQ" drop r1 --as moot --why "moot: the loader rewrite removed it"
  assert_success
  [ "$(field "$(done_item r1)" cancel_as)" = moot ]
  AGENT_QUEUE_ITEM=sweeper run "$AQ" move r2 done --status cancelled --as moot --why "stale: the watch it fixed is gone"
  assert_success
  [ "$(field "$(done_item r2)" cancel_as)" = moot ]
  # NEGATIVE CONTROL: the human at a terminal is not held, and records no canceller.
  run "$AQ" drop r3
  assert_success
  [ -z "$(field "$(done_item r3)" cancel_as)" ]
}

# ar-13569: triage drops a cleared alert's item only while no run has started it.
@test "drop --if drops an item only in that state, and leaves one that moved on or is gone with exit 3" {
  "$AQ" add --project game --slug i1 "never started" >/dev/null
  "$AQ" add --project game --slug i2 "started" >/dev/null
  "$AQ" move i2 running >/dev/null
  run "$AQ" drop i1 --as moot --if queued --why "the alert cleared"
  assert_success
  [ "$(field "$(done_item i1)" cancel_as)" = moot ]
  run "$AQ" drop i2 --as moot --if queued --why "the alert cleared"
  assert_failure 3
  assert_output --partial "i2 is running, not queued: left as it is"
  [ -n "$(item running i2)" ]
  run "$AQ" drop i3 --as moot --if queued --why "the alert cleared"
  assert_failure 3
  assert_output --partial "i3 is not active, not queued"
  # evidence says its own reason, so it takes no state
  run "$AQ" drop i2 --done-by o/r#1 --if queued --why "x"
  assert_failure
  assert_output --partial "--dup-of and --done-by are their own proof"
}

# 2026-11-12: two cleanup sessions cancelled 425 items and the items said only "cancelled".
@test "cancel from a session needs --why, and records who and why on the item and in the event" {
  "$AQ" add --project game --from shepherd --slug w1 "w1"
  "$AQ" add --project game --from shepherd --slug w2 "w2"
  CLAUDE_CODE_SESSION_ID=sess-9 run "$AQ" drop w1
  assert_failure; assert_output --partial "needs --why"
  [ -n "$(item queued w1)" ]
  : > "$NOTES_FIXTURE/calls.log"
  CLAUDE_CODE_SESSION_ID=sess-9 AGENT_QUEUE_ITEM=other run "$AQ" drop w1 --why "superseded by w2"
  assert_success
  f="$(ls "$AGENT_QUEUE_DIR"/done/*/*-w1.md)"
  [ "$(field "$f" status)" = cancelled ]
  [ "$(field "$f" cancelled_by)" = sess-9 ]
  [ "$(field "$f" cancel_why)" = "superseded by w2" ]
  assert_called "--action item-cancelled"
  assert_called "--by sess-9 --why superseded by w2"
  # a script with only the item slug is named by it
  AGENT_QUEUE_ITEM=sweeper run "$AQ" drop w2
  assert_failure; assert_output --partial "needs --why"
  AGENT_QUEUE_ITEM=sweeper run "$AQ" drop w2 --why "dup"
  assert_success
  [ "$(field "$(ls "$AGENT_QUEUE_DIR"/done/*/*-w2.md)" cancelled_by)" = sweeper ]
}

@test "cancel at a terminal with no session needs no --why and writes no canceller" {
  "$AQ" add --project game --slug h1 "h1"
  run "$AQ" drop h1
  assert_success
  f="$(ls "$AGENT_QUEUE_DIR"/done/*/*-h1.md)"
  [ "$(field "$f" status)" = cancelled ]
  [ -z "$(field "$f" cancelled_by)" ]
  [ -z "$(field "$f" cancel_why)" ]
  "$AQ" add --project game --slug h2 "h2"
  run "$AQ" drop h2 --why "not needed"
  assert_success
  [ "$(field "$(ls "$AGENT_QUEUE_DIR"/done/*/*-h2.md)" cancel_why)" = "not needed" ]
}

# 2026-11-12 (ar-2299): a bulk return by `cancel` left every item after: it dead, and a cleanup then
# cancelled those one by one, 40 chains lost.
@test "return sends A back with B after: A: B is returned, not left dead, and both rows are un-started" {
  "$AQ" add --project game --from shepherd --slug ra "a"
  legacy rb "after: ra" --project game --from shepherd "b"
  legacy rc "after: rb" --project game --from shepherd "c"
  "$AQ" add --project game --from shepherd --slug rz "unrelated"
  "$AQ" set ra row=game:gm-1
  "$AQ" set rb row=game:gm-2
  : > "$NOTES_FIXTURE/calls.log"
  CLAUDE_CODE_SESSION_ID=sess-9 run "$AQ" return ra
  assert_failure; assert_output --partial "says why"
  [ -n "$(item queued ra)" ]
  CLAUDE_CODE_SESSION_ID=sess-9 run "$AQ" return ra --class hand --why "out of focus"
  assert_success
  for s in ra rb rc; do
    f="$(ls "$AGENT_QUEUE_DIR"/done/*/*-$s.md)"
    [ "$(field "$f" status)" = cancelled ]
    [ "$(field "$f" end_reason)" = returned ]
    [ "$(field "$f" cancel_why)" = "out of focus" ]
  done
  [ -z "$(field "$(ls "$AGENT_QUEUE_DIR"/done/*/*-ra.md)" cancel_cause)" ]
  [ "$(field "$(ls "$AGENT_QUEUE_DIR"/done/*/*-rb.md)" cancel_cause)" = "returned with ra" ]
  [ "$(field "$(ls "$AGENT_QUEUE_DIR"/done/*/*-rc.md)" cancel_cause)" = "returned with ra" ]
  # nothing is left queued behind a closed item, and the unrelated item is untouched
  run bash -c "'$AQ' list --json | jq -r '.slug + \" \" + (.hold // \"\")'"
  assert_output "rz "
  assert_called "ptask game --owner agent unstart gm-1"
  assert_called "ptask game --owner agent wait --unstart gm-2"
  assert_called "--action item-cancelled"
  assert_called "--by sess-9 --why returned: out of focus"
}

@test "return exits 1 and names the row command when a board row could not be un-started, the return stands" {
  "$AQ" add --project game --slug ua "a"
  "$AQ" set ua row=game:gm-5
  printf '#!/usr/bin/env bash\necho "notes $*" >> "$NOTES_FIXTURE/calls.log"\ncase "$*" in *unstart*) exit 1 ;; esac\n' > "$SANDBOX/bin/notes"
  chmod +x "$SANDBOX/bin/notes"
  run "$AQ" return ua --class hand --why "back"
  assert_failure
  assert_output --partial "ua is returned, but its board row gm-5 on game was not un-started: notes ptask game --owner agent unstart gm-5"
  [ "$(field "$(ls "$AGENT_QUEUE_DIR"/done/*/*-ua.md)" end_reason)" = returned ]
}

@test "return of an item already behind a dead after: keeps that root cause" {
  "$AQ" add --project game --from shepherd --slug va "a"
  legacy vb "after: va" --project game --from shepherd "b"
  CLAUDE_CODE_SESSION_ID=sess-1 "$AQ" drop va --why "set aside"
  "$AQ" return vb --class hand --why "back"
  [ "$(field "$(ls "$AGENT_QUEUE_DIR"/done/*/*-vb.md)" cancel_cause)" = "after va closed cancelled by sess-1: set aside" ]
}

@test "negative control: a plain drop of A still leaves B dead, and cancelling B records A as the cause" {
  "$AQ" add --project game --from shepherd --slug na "a"
  legacy nb "after: na" --project game --from shepherd "b"
  legacy nc "after: nb" --project game --from shepherd "c"
  CLAUDE_CODE_SESSION_ID=sess-1 "$AQ" drop na --why "set aside"
  run bash -c "'$AQ' show nb --json | jq -r .hold"
  assert_output --partial "after na closed cancelled, dead"
  [ -n "$(item queued nb)" ]
  # the cleanup loop that cancels the dead ones leaves the root cause on each, down the chain
  CLAUDE_CODE_SESSION_ID=sess-2 "$AQ" drop nb --why "dead chain"
  CLAUDE_CODE_SESSION_ID=sess-2 "$AQ" drop nc --why "dead chain"
  [ "$(field "$(ls "$AGENT_QUEUE_DIR"/done/*/*-nb.md)" cancel_cause)" = "after na closed cancelled by sess-1: set aside" ]
  [ "$(field "$(ls "$AGENT_QUEUE_DIR"/done/*/*-nc.md)" cancel_cause)" = "after na closed cancelled by sess-1: set aside" ]
  # a cancel with nothing dead before it records no cause
  "$AQ" add --project game --slug nd "d"
  "$AQ" drop nd
  [ -z "$(field "$(ls "$AGENT_QUEUE_DIR"/done/*/*-nd.md)" cancel_cause)" ]
}

@test "a session returns the human's work to its board row with no ask, but not an item with no row" {
  "$AQ" add --project game --from shepherd --slug ga "a"
  legacy gb "after: ga" --project game "b"
  # gb has no board row: returning it would leave the human's work nowhere, so the guard holds the chain
  CLAUDE_CODE_SESSION_ID=sess-9 run "$AQ" return ga --class hand --why "drain the queue under its cap"
  assert_failure; assert_output --partial "gb is work the human asked for"
  [ -n "$(item queued ga)" ] && [ -n "$(item queued gb)" ]
  "$AQ" set gb row=game:gm-7
  CLAUDE_CODE_SESSION_ID=sess-9 run "$AQ" return ga --class hand --why "drain the queue under its cap"
  assert_success
  [ -z "$(item queued ga)" ] && [ -z "$(item queued gb)" ]
  [ "$(field "$(ls "$AGENT_QUEUE_DIR"/done/*/*-gb.md)" end_reason)" = returned ]
  assert_called "ptask game --owner agent unstart gm-7"
}

@test "a session drops the human's work only on an answered ask that names the whole chain, and closes nothing otherwise" {
  export AGENT_ASK_ROOT="$SANDBOX/asks"; mkdir -p "$AGENT_ASK_ROOT/game"
  ask() { printf 'id: %s\nstatus: %s\nanswer: %s\nanswered_by: %s\noptions: drop|keep\n%s\n' "$1" "$2" "${3:-}" "${4:-}" "${5:-}" > "$AGENT_ASK_ROOT/game/$1.md"; }
  "$AQ" add --project game --from shepherd --slug ga "a"
  legacy gb "after: ga" --project game "b"
  "$AQ" set gb row=game:gm-8
  CLAUDE_CODE_SESSION_ID=sess-9 run "$AQ" return ga --why "out of focus" --drop
  assert_failure; assert_output --partial "gb is work the human asked for"
  [ -n "$(item queued ga)" ] && [ -n "$(item queued gb)" ]
  ask h1 answered drop human "ga only"
  CLAUDE_CODE_SESSION_ID=sess-9 run "$AQ" return ga --why "out of focus" --ask h1 --drop
  assert_failure; assert_output --partial "does not name gb"
  [ -n "$(item queued ga)" ]
  ask h2 answered drop human "ga gb"
  : > "$NOTES_FIXTURE/calls.log"
  CLAUDE_CODE_SESSION_ID=sess-9 run "$AQ" return ga --why "out of focus" --ask h2 --drop
  assert_success
  [ "$(field "$(ls "$AGENT_QUEUE_DIR"/done/*/*-gb.md)" cancel_why)" = "out of focus (ask h2)" ]
  assert_called "ptask game --owner agent drop gm-8"
}

@test "return follows only the items that wait on it, and an item that waits on two returns with either" {
  "$AQ" add --project game --slug qa "a"
  "$AQ" add --project game --slug qx "x"
  legacy qb "after: qa qx" --project game "b"
  "$AQ" return qa --class hand --why "back to the board"
  [ -n "$(item queued qx)" ]
  [ "$(field "$(ls "$AGENT_QUEUE_DIR"/done/*/*-qb.md)" end_reason)" = returned ]
  run "$AQ" return nope --class hand --why "x"
  assert_failure; assert_output --partial "nothing active with slug nope"
}

# ar-6144: a failed chain phase left every item after it in a dead hold for good. settle-after returns
# them to their rows (the row of the failed item runs again) or files one ask for the chain.
asks() { ls "$HOME"/.agent/asks/*/*.md 2>/dev/null; }

@test "a failed phase with tries left returns each item after it, transitively, to its row, still after the failed row (ar-6144)" {
  export DISPATCH_FIX_TRIES=2
  "$AQ" add --project game --from shepherd --slug fa "a"
  legacy fb "after: fa" --project game --from shepherd "b"
  legacy fc "after: fb" --project game --from shepherd "c"
  "$AQ" add --project game --from shepherd --slug fz "unrelated"
  "$AQ" set fa row=game:gm-1; "$AQ" set fb row=game:gm-2; "$AQ" set fc row=game:gm-3
  "$AQ" move fa running >/dev/null
  : > "$NOTES_FIXTURE/calls.log"
  AGENT_QUEUE_ITEM=reaper run "$AQ" move fa done --status failed --end timeout
  assert_success
  for s in fb fc; do
    f="$(done_item $s)"
    [ "$(field "$f" status)" = cancelled ]
    [ "$(field "$f" end_reason)" = returned ]
    [ "$(field "$f" cancel_cause)" = "returned with fa, which closed failed (end timeout)" ]
  done
  # Each row waits again on the row before it, the failed one included, and goes back un-started.
  assert_called "ptask game --owner agent tag --add after/gm-1 gm-2"
  assert_called "ptask game --owner agent tag --add after/gm-2 gm-3"
  assert_called "ptask game --owner agent wait --unstart gm-2"
  assert_called "ptask game --owner agent wait --unstart gm-3"
  assert_called "--by reaper --why returned: fa failed"
  [ -z "$(asks)" ]
  run bash -c "'$AQ' list --json | jq -r '.slug + \" \" + (.hold // \"\")'"
  assert_output "fz "
}

# ar-9661: land-pr-...-5827 sat behind failed ar-8489 for good while ar-9635 landed ar-8489's PR #5830.
@test "a failed blocker whose PR a live item took over re-gates the items after it onto that item, with no return and no ask (ar-9661)" {
  export DISPATCH_FIX_TRIES=2
  "$AQ" add --project game --from shepherd --slug fa "a"
  legacy fb "after: fa" --project game --from shepherd "b"
  legacy fc "after: fb" --project game --from shepherd "c"
  "$AQ" set fa row=game:gm-1; "$AQ" set fb row=game:gm-2; "$AQ" set fc row=game:gm-3
  "$AQ" add --project game --running --slug ft "takes over the PR"
  "$AQ" set ft pr=o/game#7
  "$AQ" move fa running >/dev/null
  "$AQ" set fa pr=o/game#7
  : > "$NOTES_FIXTURE/calls.log"
  run "$AQ" move fa done --status failed
  assert_success
  assert_output --partial "re-gated fb onto ft"
  [ "$(field "$(item queued fb)" after)" = ft ]
  [ "$(field "$(item queued fc)" after)" = fb ]
  [ -z "$(field "$(item queued fb)" dead_ask)" ]
  assert_called "--stage queue --action item-set --from game --item fb"
  assert_called "after=ft: fa failed, ft took over its PR"
  [ -z "$(asks)" ]
  run grep -c "ptask game --owner agent unstart" "$NOTES_FIXTURE/calls.log"
  assert_output 0
  # It is held on ft now, and the hold clears when ft lands.
  run bash -c "'$AQ' list --json | jq -r 'select(.slug == \"fb\") | .hold // \"\"'"
  assert_output "after ft"
  "$AQ" set ft merged=aaa111
  run "$AQ" move ft done --status ok
  assert_success
  run bash -c "'$AQ' list --json | jq -r 'select(.slug == \"fb\") | .hold // \"\"'"
  assert_output ""
  # A later tick finds nothing to settle.
  run "$AQ" settle-after --all
  assert_success
  [ -n "$(item queued fb)" ]
}

@test "a live item that names #of/<failed> in its brief and lists a PR takes over too (ar-9661)" {
  export DISPATCH_FIX_TRIES=2
  "$AQ" add --project game --from shepherd --slug fa "a"
  legacy fb "after: fa" --project game --from shepherd "b"
  "$AQ" set fa row=game:gm-1; "$AQ" set fb row=game:gm-2
  "$AQ" add --project game --running --slug ft "redo the work #of/fa"
  "$AQ" set ft pr=o/game#9
  "$AQ" move fa running >/dev/null
  run "$AQ" move fa done --status failed
  assert_success
  assert_output --partial "re-gated fb onto ft"
  [ "$(field "$(item queued fb)" after)" = ft ]
  [ -z "$(asks)" ]
}

# Negative controls: the same failure, each with a taker the search must not take.
@test "a failed blocker with no taker, an unrelated live item, or a taker with no PR still returns or asks (ar-9661)" {
  export DISPATCH_FIX_TRIES=2
  "$AQ" add --project game --from shepherd --slug fa "a"
  legacy fb "after: fa" --project game --from shepherd "b"
  "$AQ" set fa row=game:gm-1; "$AQ" set fb row=game:gm-2
  # Unrelated live item with its own PR, one in another project on the same PR, and an #of/ taker with no PR.
  "$AQ" add --project game --running --slug fu "unrelated"
  "$AQ" set fu pr=o/game#3
  "$AQ" add --project app --running --slug fo "other project"
  "$AQ" set fo pr=o/game#7
  "$AQ" add --project game --running --slug fn "redo the work #of/fa"
  # A phase sibling on a PR that lists partial: yes shares it by design.
  "$AQ" add --project game --running --slug fp "phase of a shared PR"
  "$AQ" set fp pr=o/game#7
  sed -i '0,/^pr: /s//partial: yes\npr: /' "$(item running fp)"
  "$AQ" move fa running >/dev/null
  "$AQ" set fa pr=o/game#7
  run "$AQ" move fa done --status failed
  assert_success
  refute_output --partial "re-gated"
  # The old path ran: fb went back to its row.
  [ "$(field "$(done_item fb)" end_reason)" = returned ]
  [ -z "$(item queued fb 2>/dev/null)" ]
}

@test "re-gating a plan phase marks its after: by hand, and every item in the chain loses its dead_ask (ar-9661)" {
  export DISPATCH_FIX_TRIES=2
  "$AQ" add --project game --from shepherd --slug fa "a"
  legacy fb "after: fa" --project game --from shepherd "b"
  legacy fc "after: fb" --project game --from shepherd "c"
  "$AQ" set fa row=game:gm-1; "$AQ" set fb row=game:gm-2; "$AQ" set fc row=game:gm-3
  sed -i '0,/^after: /s//plan: \/x\/p.md\ndead_ask: old1\nafter: /' "$(item queued fb)"
  sed -i '0,/^after: /s//dead_ask: old2\nafter: /' "$(item queued fc)"
  "$AQ" add --project game --running --slug ft "takes over the PR"
  "$AQ" set ft pr=o/game#7
  "$AQ" move fa running >/dev/null
  "$AQ" set fa pr=o/game#7
  run "$AQ" move fa done --status failed
  assert_success
  assert_output --partial "re-gated fb onto ft"
  [ "$(field "$(item queued fb)" after)" = ft ]
  [ "$(field "$(item queued fb)" after_by_hand)" = yes ]
  [ -z "$(field "$(item queued fb)" dead_ask)" ]
  [ -z "$(field "$(item queued fc)" dead_ask)" ]
  [ -z "$(field "$(item queued fc)" after_by_hand)" ]
}

@test "a failed phase asks once when an item after it is the human's work, and acts on the answer (ar-6144)" {
  export DISPATCH_FIX_TRIES=2
  "$AQ" add --project game --from shepherd --slug ha "a"
  legacy hb "after: ha" --project game "b"
  "$AQ" set ha row=game:gm-1; "$AQ" set hb row=game:gm-2
  run "$AQ" move ha done --status failed
  assert_success
  assert_output --partial "asked "
  [ "$(asks | wc -l)" = 1 ]
  a="$(asks)"; id="$(basename "$a" .md)"
  grep -q "ha failed" "$a"
  grep -q "hb" "$a"
  grep -q "hb is work the human asked for" "$a"
  [ -n "$(item queued hb)" ]
  [ "$(field "$(item queued hb)" dead_ask)" = "$id" ]
  # The stamp is an item-set under queue, a pair the pipeline takes; an `asked` there is refused and dropped.
  assert_called "--stage queue --action item-set --from game --item hb"
  assert_called "--why dead_ask=$id: ha failed"
  run grep -q -- '--stage queue --action asked' "$NOTES_FIXTURE/calls.log"
  assert_failure
  # The guard and a second settle file no second ask while it is pending.
  run "$AQ" settle-after --all
  assert_success
  run "$AQ" settle-after ha
  assert_success
  [ "$(asks | wc -l)" = 1 ]
  [ -n "$(item queued hb)" ]
  # Answered return, its resume sends hb back to its row, after the failed one.
  env -u AGENT_CALLER_FAKE "$SANDBOX/bin/agent-ask" answer "$id" return >/dev/null
  : > "$NOTES_FIXTURE/calls.log"
  run "$AQ" settle-after ha "$id"
  assert_success
  [ "$(field "$(done_item hb)" end_reason)" = returned ]
  [ "$(field "$(done_item hb)" cancel_why)" = "ha failed (ask $id)" ]
  assert_called "ptask game --owner agent tag --add after/gm-1 gm-2"
  assert_called "ptask game --owner agent wait --unstart gm-2"
}

@test "a failed phase whose row has no tries left, or that has no row, asks instead of returning (ar-6144)" {
  export DISPATCH_FIX_TRIES=0
  "$AQ" add --project game --from shepherd --slug ta "a"
  legacy tb "after: ta" --project game --from shepherd "b"
  "$AQ" set ta row=game:gm-1; "$AQ" set tb row=game:gm-2
  "$AQ" move ta done --status failed >/dev/null
  [ -n "$(item queued tb)" ]
  grep -q "its row gm-1 has no tries left" "$(asks)"
  grep -q "^recommend: return" "$(asks)"
  # No row to run again: the items go back or drop, nothing is returned yet.
  "$AQ" add --project game --from shepherd --slug na "a"
  legacy nb "after: na" --project game --from shepherd "b"
  "$AQ" set nb row=game:gm-3
  "$AQ" move na done --status failed >/dev/null
  [ -n "$(item queued nb)" ]
  [ "$(asks | wc -l)" = 2 ]
  # The sandbox path has a space: grep the directory, never an unquoted list of files.
  grep -rlq "na has no board row to run again" "$HOME/.agent/asks"
}

# 2026-12-07..18: validate-land-train-3788 and three more, and a port phase, waited for good on items that closed failed.
# Their chains had no rows, so the ask recommended keep ("they start only if X is queued again"), the judge answered
# keep in 13 s, and nobody queued X again (ar-10081). Retry, which queues X again itself, replaces keep, and a validate
# chain on a failed item closes with no ask.
@test "a rowless chain after a failed item asks retry or drop, a retry queues it again, and a legacy keep asks again (ar-10081)" {
  export DISPATCH_FIX_TRIES=2
  "$AQ" add --project game --from shepherd --slug ra "a"
  legacy rb "after: ra" --project game --from shepherd "b"
  "$AQ" set ra row=game:gm-1
  "$AQ" move ra running >/dev/null
  "$AQ" move ra done --status failed >/dev/null
  a="$(asks)"; id="$(basename "$a" .md)"
  grep -q "^recommend: retry" "$a"
  grep -qx "options: retry|drop" "$a"
  run grep -c "keep" "$a"
  assert_output 0
  [ "$(field "$(item queued rb)" dead_ask)" = "$id" ]
  env -u AGENT_CALLER_FAKE "$SANDBOX/bin/agent-ask" answer "$id" retry >/dev/null
  : > "$NOTES_FIXTURE/calls.log"
  run "$AQ" settle-after ra "$id"
  assert_success
  assert_output --partial "ra: done -> queued"
  f="$(item queued ra)"
  [ -n "$f" ]
  [ "$(field "$f" settle_retry)" = "$id" ]
  [ -z "$(field "$f" started)" ]
  [ -n "$(field "$f" first_started)" ]
  [ -z "$(field "$f" status)" ]
  assert_called "ptask game --owner agent start gm-1"
  [ "$(field "$(item queued rb)" after)" = ra ]
  [ -z "$(field "$(item queued rb)" dead_ask)" ]
  # It failed again after the retry: the next ask recommends drop and says so.
  "$AQ" move ra done --status failed >/dev/null
  a2="$(grep -rl "failed again after the retry ask $id" "$HOME/.agent/asks" | awk 'NR<=1')"
  [ -n "$a2" ]
  grep -q "^recommend: drop" "$a2"
  [ "$(field "$(item queued rb)" dead_ask)" = "$(basename "$a2" .md)" ]
  # NEGATIVE CONTROL: a row with no tries left gets drop recommended, retry still offered.
  export DISPATCH_FIX_TRIES=0
  "$AQ" add --project game --from shepherd --slug za "a"
  legacy zb "after: za" --project game --from shepherd "b"
  "$AQ" set za row=game:gm-5
  "$AQ" move za done --status failed >/dev/null
  z="$(grep -rl "za (a) closed failed" "$HOME/.agent/asks" | awk 'NR<=1')"
  grep -q "^recommend: drop" "$z"
  grep -qx "options: retry|drop" "$z"
  # Tries that do not read recommend nothing: no ask until they do (ar-13447).
  export DISPATCH_FIX_TRIES=2 FLEET_DISPATCH_DIR="$SANDBOX/dispatch"
  mkdir -p "$FLEET_DISPATCH_DIR/verdicts.jsonl"
  "$AQ" add --project game --from shepherd --slug ua "a"
  legacy ub "after: ua" --project game --from shepherd "b"
  "$AQ" set ua row=game:gm-6
  "$AQ" move ua done --status failed >/dev/null
  run "$AQ" settle-after ua
  assert_failure 1
  assert_output --partial "verdicts.jsonl could not be read"
  assert_output --partial "no ask is filed for the 1 items after it"
  [ -z "$(field "$(item queued ub)" dead_ask)" ]
  rmdir "$FLEET_DISPATCH_DIR/verdicts.jsonl"
  run "$AQ" settle-after ua
  assert_success
  grep -q "^recommend: retry" "$HOME/.agent/asks/game/$(field "$(item queued ub)" dead_ask).md"
  # An ask filed before ar-10081 and answered keep leaves the waits and takes the stamp off, so the next settle asks again.
  "$AQ" add --project game --from shepherd --slug ka "a"
  "$AQ" add --project game --from shepherd --slug ko "other"
  legacy kb "after: ka ko" --project game --from shepherd "b"
  "$AQ" move ka done --status failed >/dev/null
  k="$(grep -rl "ka failed" "$HOME/.agent/asks" | awk 'NR<=1')"; kid="$(basename "$k" .md)"
  sed -i 's/^status: .*/status: answered/; s/^answer: .*/answer: keep/' "$k"
  grep -q "^answer: keep" "$k" || printf 'answer: keep\n' >> "$k"
  run "$AQ" settle-after ka "$kid"
  assert_success
  [ "$(field "$(item queued kb)" after)" = "ka ko" ]
  [ -z "$(field "$(item queued kb)" dead_ask)" ]
  n="$(asks | wc -l)"
  run "$AQ" settle-after ka
  assert_success
  [ "$(asks | wc -l)" = $((n + 1)) ]
  [ -n "$(field "$(item queued kb)" dead_ask)" ]
  # NEGATIVE CONTROL: an answer that picks no option leaves the item waiting.
  "$AQ" add --project game --from shepherd --slug xa "a"
  legacy xb "after: xa" --project game --from shepherd "b"
  "$AQ" move xa done --status failed >/dev/null
  x="$(grep -rl "xa failed" "$HOME/.agent/asks" | awk 'NR<=1')"; xid="$(basename "$x" .md)"
  sed -i 's/^status: .*/status: answered/; s/^answer: .*/answer: maybe/' "$x"
  grep -q "^answer: maybe" "$x" || printf 'answer: maybe\n' >> "$x"
  run "$AQ" settle-after xa "$xid"
  [ "$(field "$(item queued xb)" after)" = xa ]
}

@test "a validate chain after a failed item closes with no ask: nothing is left to review (ar-10081)" {
  export DISPATCH_FIX_TRIES=2
  "$AQ" add --project game --from shepherd --slug va "a"
  legacy vb "after: va
tags: validate" --project game --from shepherd "validate a"
  run "$AQ" move va done --status failed
  assert_success
  [ -z "$(asks)" ]
  [ -z "$(ls "$AGENT_QUEUE_DIR"/queued/*-vb.md 2>/dev/null)" ]
  [ -n "$(done_item vb)" ]
  grep -q "nothing left to validate" "$(done_item vb)"
  # A failed item that left an open PR closes its validate chain too: a later landing files its own (land-train-3788).
  "$AQ" add --project game --from shepherd --slug pa "a"
  legacy pb "after: pa
tags: validate" --project game --from shepherd "validate a"
  "$AQ" set pa pr=o/game#8
  "$AQ" move pa done --status failed >/dev/null
  [ -z "$(asks)" ]
  [ "$(field "$(done_item pb)" status)" = cancelled ]
  # NEGATIVE CONTROL: a chain with one item that is no validate item still asks.
  "$AQ" add --project game --from shepherd --slug wa "a"
  legacy wb "after: wa
tags: validate" --project game --from shepherd "validate a"
  legacy wc "after: wb" --project game --from shepherd "c"
  "$AQ" move wa done --status failed >/dev/null
  [ "$(asks | wc -l)" = 1 ]
  [ -n "$(item queued wb)" ]
}

@test "the reap guard settles an item already in a dead hold in one pass, failed or cancelled, and a second pass changes nothing (ar-6144, ar-12293)" {
  export DISPATCH_FIX_TRIES=2
  "$AQ" add --project game --from shepherd --slug da "a"
  "$AQ" set da row=game:gm-1
  "$AQ" move da done --status failed >/dev/null
  # An item queued behind it before settle-after existed, and one behind an ok close.
  legacy db "after: da" --project game --from shepherd "b"
  "$AQ" set db row=game:gm-2
  "$AQ" add --project game --from shepherd --slug oa "a"
  legacy ob "after: oa" --project game --from shepherd "b"
  "$AQ" move oa done --status ok >/dev/null
  run bash -c "'$AQ' show db --json | jq -r .hold"
  assert_output --partial "after da closed failed, dead"
  : > "$NOTES_FIXTURE/calls.log"
  run "$AQ" settle-after --all
  assert_success
  [ "$(field "$(done_item db)" end_reason)" = returned ]
  assert_called "ptask game --owner agent wait --unstart gm-2"
  # NEGATIVE CONTROL: the item after an ok close is released and left alone.
  [ -n "$(item queued ob)" ]
  [ -z "$("$AQ" show ob --json | jq -r '.hold // ""')" ]
  : > "$NOTES_FIXTURE/calls.log"
  run "$AQ" settle-after --all
  assert_success
  assert_output ""
  assert_not_called "ptask"
  [ -z "$(asks)" ]
  # ar-12293: where-is-our-rust-cozy-penguin-p2 and ar-12237 sat held on ar-11715, closed cancelled by a return,
  # their after: set by hand while it was open and they were not queued, so the return took neither along.
  "$AQ" add --project game --from shepherd --slug ca "a"
  "$AQ" set ca row=game:gm-11
  "$AQ" return ca --class hand --why "back to its row" >/dev/null
  legacy cb "after: ca" --project game --from shepherd "b"
  "$AQ" set cb row=game:gm-12; "$AQ" set cb open_pr=o/game#9
  run bash -c "'$AQ' show cb --json | jq -r .hold"
  assert_output --partial "after ca closed cancelled, dead"
  : > "$NOTES_FIXTURE/calls.log"
  run "$AQ" settle-after --all
  assert_success
  assert_equal "$("$AQ" show cb --json | jq -r .state)" done
  f="$(done_item cb)"
  [ "$(field "$f" end_reason)" = returned ]
  [ "$(field "$f" cancel_cause)" = "returned with ca, which closed cancelled (end returned)" ]
  assert_called "ptask game --owner agent tag --add after/gm-11 gm-12"
  assert_called "ptask game --owner agent wait --unstart gm-12"
  [ -z "$(asks)" ]
  # A second pass finds nothing.
  : > "$NOTES_FIXTURE/calls.log"
  run "$AQ" settle-after --all
  assert_success
  assert_output ""
  assert_not_called "ptask"
  # NEGATIVE CONTROL: after a drop its row never runs again, so the item stays for the cleanup loop, untouched.
  "$AQ" add --project game --from shepherd --slug ya "a"
  "$AQ" set ya row=game:gm-14
  CLAUDE_CODE_SESSION_ID=sess-1 "$AQ" drop ya --as moot --why "set aside" >/dev/null
  legacy yb "after: ya" --project game --from shepherd "b"
  "$AQ" set yb row=game:gm-15
  : > "$NOTES_FIXTURE/calls.log"
  run "$AQ" settle-after --all
  assert_success
  assert_output ""
  assert_not_called "ptask"
  [ -n "$(item queued yb)" ]
  [ -z "$(asks)" ]
  # One with no row to go back to is asked about once, drop recommended: a returned item runs again from its row.
  "$AQ" add --project game --from shepherd --slug xa "a"
  "$AQ" set xa row=game:gm-13
  "$AQ" return xa --class hand --why "back to its row" >/dev/null
  legacy xn "after: xa" --project game --from shepherd "has no row"
  run "$AQ" settle-after --all
  assert_success
  a="$(asks)"
  [ "$(wc -l <<<"$a")" -eq 1 ]
  grep -q "^recommend: drop" "$a"
  grep -qx "options: retry|drop" "$a"
  [ -n "$(field "$(item queued xn)" dead_ask)" ]
  run "$AQ" settle-after --all
  assert_success
  [ "$(asks | wc -l)" -eq 1 ]
}

# ar-10810: set after= takes a board row's id, so a row dropped later is a hold that never releases.
@test "an item waiting on a dropped board row goes back to its row with that gate, and one with no row is asked about once" {
  row_is() { jq -n --arg s "$1" '{rows: [], done: [{id: "gm-70", state: $s, marker: "id:gm-70 \($s):2026-12-20"}]}' > "$NOTES_FIXTURE/board.json"; }
  legacy wr "after: gm-70" --project game --from shepherd "waits on a row"
  "$AQ" set wr row=game:gm-1
  legacy wn "after: gm-70" --project game --from shepherd "has no row"
  # NEGATIVE CONTROL: a row that closed done releases both, and the guard leaves them.
  row_is "done"
  run "$AQ" settle-after --all
  assert_success
  [ -n "$(item queued wr)" ]
  row_is dropped
  : > "$NOTES_FIXTURE/calls.log"
  run "$AQ" settle-after --all
  assert_success
  [ "$(field "$(done_item wr)" end_reason)" = returned ]
  assert_called "ptask game --owner agent tag --add after/gm-70 gm-1"
  a="$(grep -rl "wn waits on a closed board row" "$HOME/.agent/asks")"
  [ "$(grep -c . <<<"$a")" = 1 ]
  id="$(basename "$a" .md)"
  [ "$(field "$(item queued wn)" hold_ask)" = "$id" ]
  # A hold that dies after the ask was posted is not what its answer releases.
  legacy_hold wn "tags: ask:gone1"
  env -u AGENT_CALLER_FAKE "$SANDBOX/bin/agent-ask" answer "$id" release >/dev/null
  run "$AQ" settle-after wn "$id"
  assert_success
  assert_output --partial "released wn off dead after/gm-70"
  [ -z "$(field "$(item queued wn)" after)" ]
  [ "$(field "$(item queued wn)" tags)" = ask:gone1 ]
}

# 2026-12-02: f984-once-harm-p3 and bnb-99 sat queued behind cancelled asks, which held them for good and nothing
# settled (ar-7308). A closed ask is a dead hold, and the reap guard sends its item back to the board row, which
# owns a wait on the human and settles the dead #ask/ gate itself (fleet-dispatch settle_answered_gates).
@test "a cancelled, missing or other-answered ask is a dead hold the reap guard returns to its row, gate and all; a pending ask still holds (ar-7308)" {
  export DISPATCH_FIX_TRIES=2
  mkdir -p "$HOME/.agent/asks/game"
  ask() { printf 'id: %s\nstatus: %s\nanswer: %s\nanswered_by: %s\noptions: go|stop\n' "$1" "$2" "${3:-}" "${4:-}" > "$HOME/.agent/asks/game/$1.md"; }
  ask c1 cancelled; ask o1 answered stop judge; ask p1 pending
  legacy dc "tags: ask:c1=go" --project game --from shepherd "cancelled ask"
  legacy dd "after: dc" --project game --from shepherd "after it"
  legacy dm "tags: ask:m1" --project game --from shepherd "missing ask"
  legacy dj "tags: ask:o1=go" --project game --from shepherd "judge answered stop"
  legacy dp "tags: ask:p1=go" --project game --from shepherd "pending ask"
  legacy dn "tags: ask:c1=go ask:m1" --project game --from shepherd "no row"
  "$AQ" set dc row=game:gm-1; "$AQ" set dd row=game:gm-2; "$AQ" set dm row=game:gm-3
  "$AQ" set dj row=game:gm-4; "$AQ" set dp row=game:gm-5
  run bash -c "'$AQ' show dc --json | jq -r .hold"
  assert_output --partial "ask:c1=go (cancelled), dead"
  run bash -c "'$AQ' show dj --json | jq -r .hold"
  assert_output --partial "answered stop, not go), dead"
  run bash -c "'$AQ' show dm --json | jq -r .hold"
  assert_output --partial "(no such ask), dead"
  # NEGATIVE CONTROL: a pending ask holds, and is not dead.
  run bash -c "'$AQ' show dp --json | jq -r .hold"
  assert_output --partial "ask:p1=go (pending)"
  refute_output --partial dead
  # NEGATIVE CONTROL: with no asks root to read, an ask is unreadable, not dead, and nothing is returned.
  run bash -c "AGENT_ASK_ROOT='$SANDBOX/no-asks' '$AQ' show dc --json | jq -r .hold"
  assert_output --partial "asks unreadable"
  refute_output --partial dead
  : > "$NOTES_FIXTURE/calls.log"
  run env AGENT_ASK_ROOT="$SANDBOX/no-asks" "$AQ" settle-after --all
  assert_success
  assert_not_called "ptask"
  run "$AQ" settle-after --all
  assert_success
  for s in dc dd dm dj; do [ "$(field "$(done_item $s)" end_reason)" = returned ]; done
  [ "$(field "$(done_item dd)" cancel_cause)" = "returned with dc" ]
  # Each row takes the closed ask's gate, for the board to settle, and the row after it waits on it.
  assert_called "ptask game --owner agent tag --add ask/c1/go gm-1"
  assert_called "ptask game --owner agent tag --add after/gm-1 gm-2"
  assert_called "ptask game --owner agent tag --add ask/o1/go gm-4"
  # A gate on an ask that does not exist goes nowhere: the row goes back with no gate.
  assert_not_called "ask/m1"
  # A gated row goes back into its sheet's Waiting; the row with no gate goes back on the board.
  for r in gm-1 gm-2 gm-4; do assert_called "ptask game --owner agent wait --unstart $r"; done
  assert_called "ptask game --owner agent unstart gm-3"
  assert_called "--why returned: its ask:c1=go hold never releases"
  [ -n "$(item queued dp)" ]
  assert_not_called "gm-5"
  # dn has no row to carry the gate: one ask, stamped on it.
  a="$(grep -rl "dn waits on a closed ask" "$HOME/.agent/asks")"
  [ "$(grep -c . <<<"$a")" = 1 ]
  id="$(basename "$a" .md)"
  grep -q "^recommend: release" "$a"
  grep -q "dn has no board row to carry the gate" "$a"
  [ "$(field "$(item queued dn)" hold_ask)" = "$id" ]
  # A second pass, the ask pending, files nothing and touches no row.
  : > "$NOTES_FIXTURE/calls.log"
  run "$AQ" settle-after --all
  assert_success
  assert_not_called "ptask"
  [ "$(grep -rl "dn waits on a closed ask" "$HOME/.agent/asks" | wc -l)" = 1 ]
  # Answered release, its resume takes the dead tag off, and dn starts.
  env -u AGENT_CALLER_FAKE "$SANDBOX/bin/agent-ask" answer "$id" release >/dev/null
  run "$AQ" settle-after dn "$id"
  assert_success
  assert_output --partial "released dn off dead ask:c1=go"
  [ "$(field "$(item queued dn)" tags)" = "ask:m1" ]
  [ -z "$(field "$(item queued dn)" hold_ask)" ]
  # Its other dead tag is not released on that answer: the next pass asks about it afresh.
  run "$AQ" settle-after --all
  assert_success
  [ "$(grep -rl "dn waits on a closed ask" "$HOME/.agent/asks" | wc -l)" = 2 ]
  [ "$(field "$(item queued dn)" tags)" = "ask:m1" ]
  [ -n "$(field "$(item queued dn)" hold_ask)" ] && [ "$(field "$(item queued dn)" hold_ask)" != "$id" ]
}

# ar-11105: a review closes ok on a fail, so an item after it waits for the PR's merge; closed unmerged, that PR
# never merges, and the wait goes back to the board as the gate it settles, or to the human as one ask.
@test "an item after a review whose PR closed unmerged goes back to its row gated on that PR, or asks once with no row" {
  stack_gh
  mkdir -p "$AGENT_QUEUE_DIR/done/2026-12-01"
  printf 'slug: v7\nproject: game\ntags: validate\nreview_pr: Org/game#7\nstatus: ok\nverdict: fail\nfinished: 2026-12-01T00:00:00Z\n---\nreview\n' \
    > "$AGENT_QUEUE_DIR/done/2026-12-01/1-v7.md"
  legacy ea "after: v7" --project game --from shepherd "has a row"
  legacy eb "after: ea" --project game --from shepherd "after it"
  legacy en "after: v7" --project game --from shepherd "no row"
  "$AQ" set ea row=game:gm-1; "$AQ" set eb row=game:gm-2
  # NEGATIVE CONTROL: the PR still open holds them, and nothing is returned or asked.
  run bash -c "'$AQ' show ea --json | jq -r .hold"
  assert_output "pr:Org/game#7 not merged, which v7 reviewed"
  run "$AQ" settle-after --all
  assert_success
  [ -n "$(item queued ea)" ]
  [ -z "$(asks)" ]
  echo CLOSED > "$SANDBOX/pr-7"; rm -rf "$AGENT_QUEUE_PR_CACHE"
  run "$AQ" settle-after --all
  assert_success
  for s in ea eb; do [ "$(field "$(done_item $s)" end_reason)" = returned ]; done
  assert_called "ptask game --owner agent tag --add pr/Org/game/7 gm-1"
  assert_called "ptask game --owner agent tag --add after/gm-1 gm-2"
  a="$(grep -rl "en waits on a closed PR" "$HOME/.agent/asks")"
  [ "$(grep -c . <<<"$a")" = 1 ]
  id="$(basename "$a" .md)"
  grep -q "^recommend: drop" "$a"
  [ "$(field "$(item queued en)" hold_ask)" = "$id" ]
  # Answered release, the review leaves its after:, and it starts.
  env -u AGENT_CALLER_FAKE "$SANDBOX/bin/agent-ask" answer "$id" release >/dev/null
  run "$AQ" settle-after en "$id"
  assert_success
  assert_output --partial "released en off dead after/v7"
  [ -z "$(field "$(item queued en)" after)" ]
  [ -z "$(field "$(item queued en)" hold_ask)" ]
}

# 2026-11-12: a cleanup cancelled 220 from: human items by looping a dead chain (mkt-17 after
# mkt-16, then 18, 19, 20). The judge's answer counts as any answer does (ar-4765): its policy keeps a
# bulk cancel (10 or more records) with the human.
@test "a session cancels the human's work only on an answered ask naming it; the human and other work are not held" {
  export AGENT_ASK_ROOT="$SANDBOX/asks"; mkdir -p "$AGENT_ASK_ROOT/game"
  ask() { printf 'id: %s\nstatus: %s\nanswer: %s\nanswered_by: %s\noptions: drop|keep\n' "$1" "$2" "${3:-}" "${4:-}" > "$AGENT_ASK_ROOT/game/$1.md"; }
  "$AQ" add --project game --slug mkt-16 "mkt-16" >/dev/null
  for n in 17 18 19 20; do legacy "mkt-$n" "after: mkt-$((n - 1))" --project game "mkt-$n"; done
  "$AQ" add --project game --from board:game:g2-9 --tags requested --slug asked "row the human asked for" >/dev/null
  "$AQ" add --project game --from shepherd --slug chore "chore" >/dev/null
  # The terminal cancel (no session env) is the human's: mkt-16 goes, and its chain is dead.
  "$AQ" drop mkt-16 >/dev/null
  run bash -c "'$AQ' show mkt-17 --json | jq -r .hold"
  assert_output --partial "a drop by hand takes --why and --ask <an ask naming it, answered cancel or drop>"
  # The replay: the dead-chain loop refuses every from: human item and the #requested one.
  for s in mkt-17 mkt-18 mkt-19 mkt-20 asked; do
    CLAUDE_CODE_SESSION_ID=sess-9 run "$AQ" drop "$s" --why "dead chain"
    assert_failure; assert_output --partial "$s is work the human asked for"
    [ -n "$(item queued "$s")" ]
  done
  AGENT_QUEUE_ITEM=sweeper run "$AQ" move mkt-17 done --status cancelled --why "dead chain"
  assert_failure; assert_output --partial "work the human asked for"
  # An ask nobody has answered is no decision.
  ask p1 pending
  CLAUDE_CODE_SESSION_ID=sess-9 run "$AQ" drop mkt-17 --why "dead chain" --ask p1
  assert_failure; assert_output --partial "ask p1 is pending"
  CLAUDE_CODE_SESSION_ID=sess-9 run "$AQ" drop mkt-17 --why "dead chain" --ask nope
  assert_failure; assert_output --partial "no such ask"
  [ -n "$(item queued mkt-17)" ]
  run "$AQ" drop mkt-17 --ask "h1=a"
  assert_failure; assert_output --partial "--ask takes an ask id"
  # An answer about other work is not about this item.
  ask h0 answered drop human
  CLAUDE_CODE_SESSION_ID=sess-9 run "$AQ" drop mkt-17 --why "dead chain" --ask h0
  assert_failure; assert_output --partial "ask h0 does not name mkt-17"
  # A sibling slug is other work: grep -w read mkt-17 in mkt-17-2, and a period ends a sentence, not mkt-17.2 (ar-2717).
  ask s1 answered drop human
  echo "question: drop mkt-17-2 and mkt-17.2? they wait on mkt-16" >> "$AGENT_ASK_ROOT/game/s1.md"
  CLAUDE_CODE_SESSION_ID=sess-9 run "$AQ" drop mkt-17 --why "dead chain" --ask s1
  assert_failure; assert_output --partial "ask s1 does not name mkt-17"
  # Only cancel or drop authorizes it, whatever the caller says: "keep" on an ask naming the item does not.
  ask k1 answered keep human
  echo "question: drop mkt-17? it waits on mkt-16, which you cancelled" >> "$AGENT_ASK_ROOT/game/k1.md"
  CLAUDE_CODE_SESSION_ID=sess-9 run "$AQ" drop mkt-17 --why "dead chain" --ask k1
  assert_failure; assert_output --partial "ask k1 is answered keep, not cancel or drop"
  CLAUDE_CODE_SESSION_ID=sess-9 run "$AQ" drop mkt-17 --why "dead chain" --ask k1=keep
  assert_failure; assert_output --partial "--ask takes an ask id"
  # A free-text ask, or one whose options do not cancel, has no answer the guard reads as a cancel.
  printf 'id: f1\nstatus: answered\nanswer: sure, drop it\nanswered_by: human\nquestion: drop mkt-17?\n' > "$AGENT_ASK_ROOT/game/f1.md"
  CLAUDE_CODE_SESSION_ID=sess-9 run "$AQ" drop mkt-17 --why "dead chain" --ask f1
  assert_failure; assert_output --partial "ask f1 offers no cancel or drop option"
  printf 'id: y1\nstatus: answered\noptions: yes|no\nanswer: yes\nanswered_by: human\nquestion: drop mkt-17?\n' > "$AGENT_ASK_ROOT/game/y1.md"
  CLAUDE_CODE_SESSION_ID=sess-9 run "$AQ" drop mkt-17 --why "dead chain" --ask y1
  assert_failure; assert_output --partial "ask y1 offers no cancel or drop option"
  # A free-text answer on an ask with a drop option names none of them.
  ask t1 answered whatever human
  echo "question: drop mkt-17? it waits on mkt-16, which you cancelled" >> "$AGENT_ASK_ROOT/game/t1.md"
  CLAUDE_CODE_SESSION_ID=sess-9 run "$AQ" drop mkt-17 --why "dead chain" --ask t1
  assert_failure; assert_output --partial "ask t1 is answered whatever, not cancel or drop"
  [ -n "$(item queued mkt-17)" ]
  # A conditional move that no longer applies is left alone (exit 3) before the guard reads it.
  CLAUDE_CODE_SESSION_ID=sess-9 run "$AQ" move mkt-17 done --status cancelled --why "x" --if running
  [ "$status" -eq 3 ]
  # The human's answer to an ask naming the items lets them go, and the item names the ask.
  ask h1 answered drop human
  echo "question: drop mkt-17, mkt-18? both wait on mkt-16, which you cancelled" >> "$AGENT_ASK_ROOT/game/h1.md"
  CLAUDE_CODE_SESSION_ID=sess-9 run "$AQ" drop mkt-17 --why "dead chain" --ask h1
  assert_success
  f="$(ls "$AGENT_QUEUE_DIR"/done/*/*-mkt-17.md)"
  [ "$(field "$f" cancel_why)" = "dead chain (ask h1)" ]
  [ "$(field "$f" cancelled_by)" = sess-9 ]
  CLAUDE_CODE_SESSION_ID=sess-9 run "$AQ" move mkt-18 done --status cancelled --why "dead chain" --ask h1
  assert_success
  [ "$(field "$(ls "$AGENT_QUEUE_DIR"/done/*/*-mkt-18.md)" cancel_why)" = "dead chain (ask h1)" ]
  # A session's own answer is no ruling, even on an ask naming the item.
  ask a1 answered drop agent
  echo "question: drop mkt-19? it waits on mkt-16, which you cancelled" >> "$AGENT_ASK_ROOT/game/a1.md"
  CLAUDE_CODE_SESSION_ID=sess-9 run "$AQ" drop mkt-19 --why "dead chain" --ask a1
  assert_failure; assert_output --partial "ask a1 is answered by agent"
  [ -n "$(item queued mkt-19)" ]
  # The judge's answer to an ask naming the item lets it go the same way (ar-4765).
  ask j1 answered drop judge
  echo "question: drop mkt-19? it waits on mkt-16, which you cancelled" >> "$AGENT_ASK_ROOT/game/j1.md"
  CLAUDE_CODE_SESSION_ID=sess-9 run "$AQ" drop mkt-19 --why "dead chain" --ask j1
  assert_success
  [ "$(field "$(ls "$AGENT_QUEUE_DIR"/done/*/*-mkt-19.md)" cancel_why)" = "dead chain (ask j1)" ]
  # Negative controls: other work cancels from a session with a reason, and --ask is drop's alone.
  CLAUDE_CODE_SESSION_ID=sess-9 run "$AQ" drop chore --why "dup" --ask nope
  assert_failure; assert_output --partial "no such ask"
  CLAUDE_CODE_SESSION_ID=sess-9 run "$AQ" drop chore --why "dup"
  assert_success
  run "$AQ" move mkt-20 done --status failed --ask h1
  assert_failure; assert_output --partial "--ask record a cancel"
  # The human at a terminal is never held.
  run "$AQ" drop asked
  assert_success
}

# 2026-12-05: the human said cancel three times ("yes ccancle it", "CANCLE IT NOW") and each needed an
# ask posted first that named the full slug (ar-7651).
@test "a session cancels the human's work on the human's own words that say cancel, typed in this session" {
  # The session's transcript (agent-panel human, stubbed): the one thing the human typed in it.
  mkdir -p "$HOME/.claude/projects/p"; : > "$HOME/.claude/projects/p/sess-9.jsonl"
  typed() { jq -nc --arg t "$1" '{at:"2026-12-05T10:00:00Z",kind:"typed",text:$t,shown:""}' > "$NOTES_FIXTURE/agent-panel.human"; }
  typed 'NO CANCLE IT NOW'
  "$AQ" add --project game --from human --slug p4 "the human's phase" >/dev/null
  "$AQ" add --project game --from human --slug p5 "another phase" >/dev/null
  # Words the human never typed in this session: refused, the item stays.
  CLAUDE_CODE_SESSION_ID=sess-9 run "$AQ" drop p4 --why "no fable" --quote "cancel it"
  assert_failure; assert_output --partial "is not the human's words in this session"
  # Words that do not ask for a cancel are refused before the transcript is read.
  typed 'keep it'
  : > "$NOTES_FIXTURE/calls.log"
  CLAUDE_CODE_SESSION_ID=sess-9 run "$AQ" drop p4 --why "no fable" --quote "keep it"
  assert_failure; assert_output --partial "does not say cancel or drop"
  # A negation, one word, or an ask beside the quote: refused, the transcript never read.
  CLAUDE_CODE_SESSION_ID=sess-9 run "$AQ" drop p4 --why "no fable" --quote "do not cancel it"
  assert_failure; assert_output --partial "says not, don't, never or keep"
  CLAUDE_CODE_SESSION_ID=sess-9 run "$AQ" drop p4 --why "no fable" --quote "cancel"
  assert_failure; assert_output --partial "is one word"
  CLAUDE_CODE_SESSION_ID=sess-9 run "$AQ" drop p4 --why "no fable" --ask a1 --quote "cancel it"
  assert_failure; assert_output --partial "--ask or --quote, not both"
  [ -n "$(item queued p4)" ]
  assert_not_called 'agent-panel human'
  # The human's words, misspelt as typed: the item goes, and names the words and the session.
  typed 'NO CANCLE IT NOW'
  CLAUDE_CODE_SESSION_ID=sess-9 run "$AQ" drop p4 --why "no fable" --quote "NO CANCLE IT NOW"
  assert_success
  f="$(ls "$AGENT_QUEUE_DIR"/done/*/*-p4.md)"
  [ "$(field "$f" status)" = cancelled ]
  [ "$(field "$f" cancel_why)" = "no fable (the human: 'NO CANCLE IT NOW')" ]
  [ "$(field "$f" cancelled_by)" = sess-9 ]
  # NEGATIVE CONTROL: typed words that do ask for a cancel are read from this session's transcript, over the last hour.
  assert_called "agent-panel human $HOME/.claude/projects/p/sess-9.jsonl --since "
  # One quote cancels one item: the same words from the same session do not take p5 too.
  CLAUDE_CODE_SESSION_ID=sess-9 run "$AQ" drop p5 --why "no fable" --quote "NO CANCLE IT NOW"
  assert_failure; assert_output --partial "already cancelled p4"
  [ -n "$(item queued p5)" ]
  # Negative control: with neither --ask nor --quote the guard still holds.
  CLAUDE_CODE_SESSION_ID=sess-9 run "$AQ" drop p5 --why "dup"
  assert_failure; assert_output --partial "p5 is work the human asked for"
  [ -n "$(item queued p5)" ]
}

@test "human-work names the human's items an ask or its answer could take off the queue, and no other (ar-5962)" {
  export AGENT_ASK_ROOT="$SANDBOX/asks"; mkdir -p "$AGENT_ASK_ROOT/game"
  # ask <id> <options> <resume> [<question>]
  ask() { printf 'id: %s\nstatus: pending\noptions: %s\nresume: %s\nquestion: %s\n' "$1" "$2" "$3" "${4:-}" > "$AGENT_ASK_ROOT/game/$1.md"; }
  hw() { run "$AQ" human-work "$1"; assert_success; assert_output "$2"; }
  hwa() { run "$AQ" human-work "$1" --answer "$2"; assert_success; assert_output "$3"; }
  "$AQ" add --project game --slug mine "the human's own add" >/dev/null
  "$AQ" add --project game --from board:game:g2-9 --tags requested --slug asked "row the human asked for" >/dev/null
  "$AQ" add --project game --from shepherd --slug chore "chore" >/dev/null
  # A resume that cancels the human's work, its words read as a shell reads them.
  ask r1 'a|b' "run: agent-queue drop mine --why \"it's moot\" --ask <id>"
  hw r1 mine
  ask r2 'a|b' 'run: agent-queue drop chore --why moot'
  hw r2 ''
  ask r3 'a|b' 'run: ~/.local/bin/agent-queue return asked --why moot --drop && agent-queue drop chore'
  hw r3 asked
  ask r4 'a|b' 'run: agent-queue move mine done --status cancelled --why moot'
  hw r4 mine
  # A plain return puts an item with a board row back on it, so only the one with no row counts.
  ask r5 'a|b' 'run: agent-queue return asked --class hand --why later; agent-queue return mine --class hand --why later'
  hw r5 mine
  # A later command's --drop is not this one's.
  ask r6 'a|b' 'run: agent-queue return asked --why later && agent-queue return chore --why x --drop'
  hw r6 ''
  # A flag before the slug, a command quoted for bash -c, and ; with no spaces are read too.
  ask r7 'a|b' 'run: agent-queue return --drop asked --why moot'
  hw r7 asked
  ask r8 'a|b' "run: bash -c 'cd /tmp;agent-queue drop mine --why moot'"
  hw r8 mine
  # A cancel or drop option on an ask naming the item, the answer cancel_guard reads; a sibling slug is other work.
  ask o1 'drop|keep' '' 'drop asked and chore, not mine-2?'
  hw o1 asked
  ask o2 'a|b' '' 'drop asked?'
  hw o2 ''
  # Given the answer, a named item counts only on a cancel or drop: keep, park or return drops nothing
  # (2cwwjk, Wx4WhQ waited on the human). A resume's item counts on any answer.
  hwa o1 keep ''
  hwa o1 drop asked
  hwa o1 'cancel it' asked
  hwa o1 'Keep.' ''
  # An answer that is no non-cancel option word for word is held: cancel_guard reads a worded one through
  # answer-names, so "dropping it" or an option's note may cancel (validate-fix-agent-ask-t-70589c-eec25cb4).
  hwa o1 'dropping it' asked
  hwa o1 'keep, then drop it' asked
  hwa o1 'remove the row' asked
  hwa o1 '' asked
  hwa r1 keep mine
  run "$AQ" human-work nope
  assert_failure; assert_output --partial "no such ask"
}

@test "cancel keeps a backslash in --why as typed, refuses a multi-line one before touching the item, and carries why to a record-only cancel" {
  "$AQ" add --project game --slug b1 "b1"
  run "$AQ" drop b1 --why $'two\nlines'
  assert_failure; assert_output --partial "one line"
  [ -n "$(item queued b1)" ]
  [ -z "$(field "$(item queued b1)" status)" ]
  "$AQ" drop b1 --why 'C:\tmp a\nb'
  [ "$(field "$(ls "$AGENT_QUEUE_DIR"/done/*/*-b1.md)" cancel_why)" = 'C:\tmp a\nb' ]
}

# 2026-11-10: two probe items deleted by hand sat queued in the record for days, chain_drift 2.
@test "cancel of a slug whose file is gone closes it in the record while the record holds it active" {
  cat > "$SANDBOX/bin/notes" <<'EOF'
#!/usr/bin/env bash
echo "notes $*" >> "$NOTES_FIXTURE/calls.log"
case "$*" in
  # the record replays a written cancel unless NOTES_DROP says the write was lost
  "log --steps --json") if grep -q 'ingest record' "$NOTES_FIXTURE/calls.log" && [ -z "${NOTES_DROP:-}" ]; then
      echo '{"steps":[{"step":"queued","items":[]},{"step":"done","items":["gone","ghost"]}]}'
    else echo '{"steps":[{"step":"queued","items":["ghost"]},{"step":"done","items":["gone"]}]}'; fi ;;
  "log --days 3650 --item ghost --json") echo '{"action":"item-added","from":"game","text":"probe","item":"ghost"}'
    echo '{"action":"item-set","from":"game","text":"probe","item":"ghost"}' ;;
esac
EOF
  chmod +x "$SANDBOX/bin/notes"
  # a write the record never took is no cancel
  NOTES_DROP=1 run "$AQ" drop ghost
  assert_failure; assert_output --partial "ghost is still active in the record"
  : > "$NOTES_FIXTURE/calls.log"
  run "$AQ" drop ghost
  assert_success
  assert_output "cancelled ghost in the record: its file was already gone"
  assert_called "notes ingest record --stage queue --action item-cancelled --from game --item ghost --to done -- probe"
  # a session's reason and name reach the event of a cancel with no file, too
  : > "$NOTES_FIXTURE/calls.log"
  NOTES_DROP=1 CLAUDE_CODE_SESSION_ID=sess-7 run "$AQ" drop ghost --why "file deleted"
  assert_called "--item ghost --to done --by sess-7 --why file deleted -- probe"
  # one the record has closed, or never held, is still nothing active
  for s in gone never; do
    run "$AQ" drop "$s"
    assert_failure; assert_output --partial "nothing active with slug $s"
  done
}

# 2026-11-04: cancelling an item hand-started in a hub:dotfiles window killed hub:dotfiles and
# every window in it. A hand start now records no hub session, but items that name one exist.
@test "cancel of an item recorded on a hub:dotfiles window closes its window, never the session" {
  export FLEET_HOST=ws
  "$AQ" add --project game --running --session hub:dotfiles --slug by-hand "by hand"
  "$AQ" set by-hand window=@9 host=ws
  run "$AQ" drop by-hand
  assert_success
  assert_output --partial "closed window @9 of dotfiles"
  run grep -- "tmux -L hub kill-window -t @9" "$NOTES_FIXTURE/calls.log"
  assert_success
  run grep -c kill-session "$NOTES_FIXTURE/calls.log"
  assert_output 0
}

@test "a hand start on the agent world records its window and host, and cancel closes only that" {
  export FLEET_HOST=ws FLEET_HOSTS_JSON='{"name":"ws","dest":"u@ws","port":22}'
  echo game-agent-1 > "$NOTES_FIXTURE/tmux.session"
  TMUX="/tmp/tmux-1000/lab,1,0" TMUX_PANE=%31 STUB_WINDOW_ID=@9 \
    "$AQ" add --project game --running --slug by-hand "by hand"
  f="$(item running by-hand)"
  [ "$(field "$f" session)" = lab:game-agent-1 ]
  [ "$(field "$f" window)" = @9 ]
  [ "$(field "$f" host)" = ws ]
  run "$AQ" drop by-hand
  assert_success
  run grep -- "tmux -L lab kill-window -t @9" "$NOTES_FIXTURE/calls.log"
  assert_success
  run grep -c kill-session "$NOTES_FIXTURE/calls.log"
  assert_output 0
}

@test "cancel of a hand-started item that recorded no window kills nothing" {
  "$AQ" add --project game --running --session hub:dotfiles --slug old "recorded before windows were"
  run "$AQ" drop old
  assert_success
  assert_output --partial "left hub:dotfiles open"
  run grep -cE "kill-(session|window)" "$NOTES_FIXTURE/calls.log"
  assert_output 0
}

# 2026-12-15: `drop ar-9372 --done-by` killed dotfiles-agent-69, the batch review session, because the trainee row's
# session: still named it (ar-9820).
@test "drop of a trainee row in review leaves the session its session: names running; a running trainee row still closes it" {
  export AGENT_QUEUE_PR_CACHE="$SANDBOX/pr-cache"
  gh_script "cat \"$SANDBOX/pr-\$3\""
  echo MERGED > "$SANDBOX/pr-8"
  "$AQ" add --project game --running --session lab:game-agent-6 --slug tr "trainee row"
  "$AQ" set tr origin=run trainee=agy:hydrogen agent=agy
  "$AQ" move tr review
  run "$AQ" drop tr --done-by Org/game#8 --why "landed another way"
  assert_success
  run grep -c kill-session "$NOTES_FIXTURE/calls.log"
  assert_output 0
  # a rejected trainee row went back to claude (trainee: stays): its claude run in review owns its session
  "$AQ" add --project game --running --session lab:game-agent-8 --slug tr3 "redo"
  export FLEET_HOST=ws
  "$AQ" set tr3 origin=run trainee=agy:hydrogen agent=claude host=ws
  "$AQ" move tr3 review
  run "$AQ" drop tr3 --done-by Org/game#8 --why "landed another way"
  assert_success
  run grep -- "-L lab kill-session -t =game-agent-8" "$NOTES_FIXTURE/calls.log"
  assert_success
  # negative control: the same row still running owns its session
  "$AQ" add --project game --running --session lab:game-agent-7 --slug tr2 "trainee row"
  "$AQ" set tr2 origin=run trainee=agy:hydrogen agent=agy host=ws
  run "$AQ" drop tr2 --done-by Org/game#8 --why "landed another way"
  assert_success
  run grep -- "-L lab kill-session -t =game-agent-7" "$NOTES_FIXTURE/calls.log"
  assert_success
}

@test "cancel never kills a world session, even one an item says dispatch made" {
  export TMUX_SERVERS_DIR="$REPO_ROOT/.config/tmux-servers"
  export FLEET_HOST=ws
  "$AQ" add --project game --running --session hub:dotfiles --slug wrong "a bad record"
  "$AQ" set wrong origin=run host=ws
  run "$AQ" drop wrong
  assert_success
  assert_output --partial "dotfiles is a world session"
  run grep -c kill-session "$NOTES_FIXTURE/calls.log"
  assert_output 0
}

# The only write a return makes to a row besides the un-start is the gate tags of an item still held
# (see "return writes what the item still waits on"); these items wait on nothing.
@test "return writes no brief to its board row: the row already holds it, and an item with no hold adds no tag" {
  story_notes
  "$AQ" add --project game --slug ha "first line of the brief
second line of the brief"
  "$AQ" set ha row=game:gm-1
  "$AQ" add --project game --slug hb "short one-liner"
  "$AQ" set hb row=game:gm-2
  "$AQ" add --project game --from board:game:gm-3 --slug gm-3 "feat(game): row text
generated line"
  "$AQ" add --project game --slug hd "kept
already"
  "$AQ" set hd row=game:gm-4
  : > "$NOTES_FIXTURE/calls.log"
  for s in ha hb gm-3 hd; do "$AQ" return "$s" --class hand --why "back" >/dev/null; done
  run grep -cE ' ptask game --owner agent (edit|tag) ' "$NOTES_FIXTURE/calls.log"
  assert_output 0
  for r in gm-1 gm-2 gm-3 gm-4; do assert_called "ptask game --owner agent unstart $r"; done
}

@test "a partial merge cannot close ok or release after items" {
  "$AQ" add --project game --running --slug partial 'two repos' >/dev/null
  legacy next "after: partial" --project game 'next phase' >/dev/null
  "$AQ" set partial pr=o/game#1 merged=aaa111 partial=yes >/dev/null
  run "$AQ" move partial done --status ok
  assert_failure
  assert_output --partial 'has a partial landing'
  run "$AQ" show next --json
  assert_equal "$(jq -r .hold <<<"$output")" 'after partial'
  "$AQ" set partial partial= >/dev/null
  run "$AQ" move partial done --status ok
  assert_success
  run "$AQ" show next --json
  assert_equal "$(jq -r '.hold // ""' <<<"$output")" ''
}

# ar-8459: 14 of 43 approvals in 7 days asked whether to drop a duplicate or an item another PR already did.
@test "drop --done-by a merged PR or --dup-of a live twin closes the human's item with no ask; with no evidence and no why it refuses" {
  export AGENT_QUEUE_PR_CACHE="$SANDBOX/pr-cache"
  gh_script "cat \"$SANDBOX/pr-\$3\""
  echo OPEN > "$SANDBOX/pr-7"; echo MERGED > "$SANDBOX/pr-8"
  "$AQ" add --project game --from human --slug mine "the human's phase" >/dev/null
  "$AQ" add --project game --from human --slug mine2 "the human's other phase" >/dev/null
  "$AQ" add --project game --from shepherd --slug twin "the same work" >/dev/null
  # The plain drop stays guarded: the item is the human's.
  CLAUDE_CODE_SESSION_ID=sess-9 run "$AQ" drop mine --why "done by Org/game#8"
  assert_failure; assert_output --partial "mine is work the human asked for"
  # A PR that is open, a twin that is not live, itself, both flags and neither: refused, the item stays.
  CLAUDE_CODE_SESSION_ID=sess-9 run "$AQ" drop mine --done-by Org/game#7 --why x
  assert_failure; assert_output --partial "is OPEN here, not MERGED"
  CLAUDE_CODE_SESSION_ID=sess-9 run "$AQ" drop mine --dup-of ghost --why x
  assert_failure; assert_output --partial "ghost is not a live item"
  CLAUDE_CODE_SESSION_ID=sess-9 run "$AQ" drop mine --dup-of mine --why x
  assert_failure; assert_output --partial "cannot duplicate itself"
  CLAUDE_CODE_SESSION_ID=sess-9 run "$AQ" drop mine --dup-of twin --done-by Org/game#8 --why x
  assert_failure; assert_output --partial "not both"
  CLAUDE_CODE_SESSION_ID=sess-9 run "$AQ" drop mine
  assert_failure; assert_output --partial "needs --why"
  CLAUDE_CODE_SESSION_ID=sess-9 run "$AQ" drop mine --dup-of twin
  assert_failure; assert_output --partial "drop needs --why"
  CLAUDE_CODE_SESSION_ID=sess-9 run "$AQ" drop mine --done-by 8 --why x
  assert_failure; assert_output --partial "takes owner/repo#N"
  # A twin of another project is no duplicate.
  "$AQ" add --project app --from human --slug other "another project's item" >/dev/null
  CLAUDE_CODE_SESSION_ID=sess-9 run "$AQ" drop mine --dup-of other --why x
  assert_failure; assert_output --partial "is no duplicate"
  [ -n "$(item queued mine)" ]
  # A merged PR closes it: cancelled, cancel_as: done, and the evidence is the recorded reason.
  CLAUDE_CODE_SESSION_ID=sess-9 run "$AQ" drop mine --done-by Org/game#8 --why "its P3 did the change"
  assert_success
  f="$(ls "$AGENT_QUEUE_DIR"/done/*/*-mine.md)"
  [ "$(field "$f" status)" = cancelled ]
  [ "$(field "$f" cancel_as)" = done ]
  [ "$(field "$f" cancel_why)" = "done by Org/game#8: its P3 did the change" ]
  [ "$(field "$f" cancelled_by)" = sess-9 ]
  # A live twin closes the other one as a duplicate.
  CLAUDE_CODE_SESSION_ID=sess-9 run "$AQ" drop mine2 --dup-of twin --why "same change"
  assert_success
  f="$(ls "$AGENT_QUEUE_DIR"/done/*/*-mine2.md)"
  [ "$(field "$f" cancel_as)" = duplicate ]
  [ "$(field "$f" cancel_why)" = "duplicate of twin: same change" ]
  [ -n "$(item queued twin)" ]
}

@test "drop-evidence names the live twin and the merged PR an ask's words give, and nothing else" {
  export AGENT_QUEUE_PR_CACHE="$SANDBOX/pr-cache"
  gh_script "cat \"$SANDBOX/pr-\$3\""
  echo OPEN > "$SANDBOX/pr-7"; echo MERGED > "$SANDBOX/pr-8"
  "$AQ" add --project game --from human --slug mine-p6 "the human's phase" >/dev/null
  "$AQ" add --project game --from shepherd --slug twin-p3 "the same work" >/dev/null
  run "$AQ" drop-evidence mine-p6
  assert_failure; assert_output ""
  run "$AQ" drop-evidence mine-p6 --text "Drop mine-p6, a duplicate of twin-p3, which Org/game#7 ships?"
  assert_success; assert_output "dup-of twin-p3"
  run "$AQ" drop-evidence mine-p6 --text "Drop mine-p6: Org/game#8 did it, see https://github.com/Org/game/pull/7"
  assert_success; assert_output "done-by Org/game#8"
  # A twin of another project, or one that is not live, is no evidence.
  "$AQ" add --project app --from human --slug app-p1 "another project" >/dev/null
  run "$AQ" drop-evidence mine-p6 --text "a duplicate of app-p1"
  assert_failure; assert_output ""
  "$AQ" drop twin-p3
  run "$AQ" drop-evidence mine-p6 --text "a duplicate of twin-p3"
  assert_failure; assert_output ""
  run "$AQ" drop-evidence no-such --text "Org/game#8"
  assert_failure
}

# ar-11243: hub-core's row runner (`kblab item cancel`) clears both ids, so a session's drop through it read as the human's.
# hub-core session_actions.rs "a_row_a_session_runs_still_reads_as_that_session" covers the runner's half.
@test "a session whose ids a runner cleared, or a caller nothing could derive, is held as a session; the human and a timer are not" {
  export AGENT_QUEUE_PR_CACHE="$SANDBOX/pr-cache"
  gh_script "echo OPEN"
  unset AGENT_QUEUE_ITEM CLAUDE_CODE_SESSION_ID
  for s in w1 w2 w3; do "$AQ" add --project game --slug "$s" "$s" >/dev/null; done
  "$AQ" add --project game --running --from shepherd --slug own "own work" >/dev/null
  "$AQ" set own open_pr=Org/game#7 >/dev/null
  # An agent's session, the human's own attended claude, one whose id no file names, and no answer at all.
  for c in '{"kind":"session","claude":true,"session":"sess-9","item":"x-p1"}' '{"kind":"human","claude":true,"session":"sess-9"}' \
    '{"kind":"machine","claude":true,"headless":true}' '{"kind":"unknown"}'; do
    AGENT_CALLER_FAKE="$c" run "$AQ" drop w1 --why "dead chain"
    assert_failure; assert_output --partial "w1 is work the human asked for"
    AGENT_CALLER_FAKE="$c" run "$AQ" move w1 done --status cancelled --why "dead chain"
    assert_failure; assert_output --partial "w1 is work the human asked for"
    AGENT_CALLER_FAKE="$c" run "$AQ" drop own --why "moot"
    assert_failure; assert_output --partial "own lists PR Org/game#7, OPEN here"
  done
  # A caller nothing could derive may be the human, so its refusal says why it is held; a session's does not.
  AGENT_CALLER_FAKE='{"kind":"unknown"}' run "$AQ" drop w1
  assert_failure; assert_output --partial "could not tell who runs this"
  AGENT_CALLER_FAKE='{"kind":"unknown"}' CLAUDE_CODE_SESSION_ID=sess-9 run "$AQ" drop w1 --why "dead chain"
  assert_failure; refute_output --partial "could not tell who runs this"
  # The row's own argv names no reason, which a session owes.
  AGENT_CALLER_FAKE='{"kind":"session","claude":true,"session":"sess-9"}' run "$AQ" drop w1
  assert_failure; assert_output --partial 'needs --why'
  [ -n "$(item queued w1)" ] && [ -n "$(item running own)" ]
  # The derived session signs its cancel, whatever id it exports.
  "$AQ" add --project game --from shepherd --slug chore "chore" >/dev/null
  AGENT_CALLER_FAKE='{"kind":"session","claude":true,"session":"sess-9"}' CLAUDE_CODE_SESSION_ID=other run "$AQ" drop chore --why "moot"
  assert_success
  [ "$(field "$(done_item chore)" cancelled_by)" = sess-9 ]
  # No claude above it: the ids ssh forwards still name a session, and with none it is the human or a timer.
  AGENT_CALLER_FAKE='{"kind":"human"}' CLAUDE_CODE_SESSION_ID=sess-9 run "$AQ" drop w1 --why "dead chain"
  assert_failure; assert_output --partial "w1 is work the human asked for"
  AGENT_CALLER_FAKE='{"kind":"human"}' run "$AQ" drop w1
  assert_success
  AGENT_CALLER_FAKE='{"kind":"machine"}' run "$AQ" drop w2
  assert_success
  AGENT_CALLER_FAKE='{"kind":"human"}' run "$AQ" drop own
  assert_success
}

# ar-9849: sessions cancelled items whose PRs were still open, and nothing owned those PRs after (private #302,
# #453, bnb-game-servers#67, tilecast#47).
@test "a session's cancel, move --status cancelled or drop of an item with an open PR no other item owns is held; a handed-off, closed or merged PR is not" {
  export AGENT_QUEUE_PR_CACHE="$SANDBOX/pr-cache"
  gh_script "cat \"$SANDBOX/pr-\$3\""
  echo OPEN > "$SANDBOX/pr-7"; echo CLOSED > "$SANDBOX/pr-8"; echo MERGED > "$SANDBOX/pr-9"
  "$AQ" add --project game --running --from shepherd --slug own "own work" >/dev/null
  "$AQ" set own open_pr=Org/game#7 >/dev/null
  CLAUDE_CODE_SESSION_ID=sess-9 run "$AQ" drop own --why "moot"
  assert_failure; assert_output --partial "own lists PR Org/game#7, OPEN here, and no other live item owns it"
  CLAUDE_CODE_SESSION_ID=sess-9 run "$AQ" move own done --status cancelled --why "moot"
  assert_failure; assert_output --partial "strands it"
  "$AQ" add --project game --from shepherd --slug twin "the same work" >/dev/null
  CLAUDE_CODE_SESSION_ID=sess-9 run "$AQ" drop own --dup-of twin --why "same change"
  assert_failure; assert_output --partial "strands it"
  [ -n "$(item running own)" ]
  # A pr: is not landed either.
  "$AQ" set own open_pr= pr=Org/game#7 >/dev/null
  CLAUDE_CODE_SESSION_ID=sess-9 run "$AQ" drop own --why "moot"
  assert_failure; assert_output --partial "own lists PR Org/game#7"
  # Handed off: the live item that takes it over lists the PR, so the cancel closes.
  "$AQ" set twin open_pr=Org/game#7 >/dev/null
  CLAUDE_CODE_SESSION_ID=sess-9 run "$AQ" drop own --why "twin carries its PR"
  assert_success
  [ "$(field "$(ls "$AGENT_QUEUE_DIR"/done/*/*-own.md)" status)" = cancelled ]
  # A closed or a merged PR strands nothing.
  "$AQ" add --project game --running --from shepherd --slug shut "shut" >/dev/null
  "$AQ" set shut open_pr=Org/game#8 >/dev/null
  CLAUDE_CODE_SESSION_ID=sess-9 run "$AQ" drop shut --why "closed unmerged"
  assert_success
  "$AQ" add --project game --running --from shepherd --slug gone "gone" >/dev/null
  "$AQ" set gone open_pr=Org/game#9 >/dev/null
  CLAUDE_CODE_SESSION_ID=sess-9 run "$AQ" move gone done --status cancelled --why "merged elsewhere"
  assert_success
  # The retry after closing the PR reads it now, not the OPEN its refusal cached.
  echo OPEN > "$SANDBOX/pr-10"
  "$AQ" add --project game --running --from shepherd --slug again "again" >/dev/null
  "$AQ" set again open_pr=Org/game#10 >/dev/null
  CLAUDE_CODE_SESSION_ID=sess-9 run "$AQ" drop again --why "moot"
  assert_failure; assert_output --partial "strands it"
  echo CLOSED > "$SANDBOX/pr-10"
  CLAUDE_CODE_SESSION_ID=sess-9 run "$AQ" drop again --why "PR closed"
  assert_success
  # A validate item lists the PR it reviews and owns none, so its cancel is not held.
  "$AQ" set twin open_pr= >/dev/null
  "$AQ" add --project game --from shepherd --slug base "base" >/dev/null
  "$AQ" add --project game --from shepherd --slug rev --tags validate --after base "review PR 7" >/dev/null
  "$AQ" set rev pr=Org/game#7 >/dev/null
  CLAUDE_CODE_SESSION_ID=sess-9 run "$AQ" drop rev --why "its author closed"
  assert_success
  # NEGATIVE CONTROL: the human at a terminal is not held.
  "$AQ" add --project game --running --from shepherd --slug term "term" >/dev/null
  "$AQ" set term open_pr=Org/game#7 >/dev/null
  run "$AQ" drop term
  assert_success
}

# ar-11262: a session's set cleared pr= or open_pr=, or wrote merged=, and the cancel after it passed.
@test "a session's set takes no unowned open PR off its item and writes no merged= over one, and a merged: already there does not pass a cancel" {
  export AGENT_QUEUE_PR_CACHE="$SANDBOX/pr-cache"
  gh_script "cat \"$SANDBOX/pr-\$3\""
  echo OPEN > "$SANDBOX/pr-7"; echo CLOSED > "$SANDBOX/pr-8"; echo MERGED > "$SANDBOX/pr-9"
  "$AQ" add --project game --running --from shepherd --slug own "own work" >/dev/null
  "$AQ" set own pr=Org/game#7 >/dev/null
  CLAUDE_CODE_SESSION_ID=sess-9 run "$AQ" set own pr=
  assert_failure; assert_output --partial "own: this set takes PR Org/game#7, OPEN here, off the item"
  # The item's own session is held too, as its own drop is.
  AGENT_QUEUE_ITEM=own run "$AQ" set own merged=deadbeef
  assert_failure; assert_output --partial "own: merged= says PR Org/game#7 landed, and it is OPEN here"
  [ "$(field "$(item running own)" pr)" = "Org/game#7" ]
  [ -z "$(field "$(item running own)" merged)" ]
  # A merged: written another way is not trusted by the cancel.
  "$AQ" set own merged=deadbeef >/dev/null
  CLAUDE_CODE_SESSION_ID=sess-9 run "$AQ" drop own --why "moot"
  assert_failure; assert_output --partial "own lists PR Org/game#7, OPEN here, and no other live item owns it"
  "$AQ" set own pr= open_pr=Org/game#7 >/dev/null
  CLAUDE_CODE_SESSION_ID=sess-9 run "$AQ" set own open_pr=
  assert_failure; assert_output --partial "takes PR Org/game#7"
  # With no pr: a merged= has nothing to be read against, and one already there does not vouch for the open_pr: a
  # move to review records as pr:.
  CLAUDE_CODE_SESSION_ID=sess-9 run "$AQ" set own merged=deadbeef
  assert_failure; assert_output --partial "own: merged= says a PR landed, and the item has no pr: to read"
  "$AQ" set own merged=deadbeef >/dev/null
  "$AQ" move own review >/dev/null
  [ "$(field "$(item review own)" pr)" = "Org/game#7" ]
  [ -z "$(field "$(item review own)" merged)" ]
  CLAUDE_CODE_SESSION_ID=sess-9 run "$AQ" move own done --status ok
  assert_failure
  "$AQ" move own running >/dev/null
  "$AQ" set own pr= open_pr=Org/game#7 >/dev/null
  # Moved between the fields it stays on the item; handed to a live item it may come off.
  CLAUDE_CODE_SESSION_ID=sess-9 run "$AQ" set own open_pr= pr=Org/game#7
  assert_success
  "$AQ" add --project game --from shepherd --slug twin "the same work" >/dev/null
  "$AQ" set twin open_pr=Org/game#7 >/dev/null
  CLAUDE_CODE_SESSION_ID=sess-9 run "$AQ" set own pr=
  assert_success
  # A PR its forge reads merged takes merged=, and the cancel after it passes; a closed one comes off.
  "$AQ" set own pr=Org/game#9 >/dev/null
  CLAUDE_CODE_SESSION_ID=sess-9 run "$AQ" set own merged=abc1234
  assert_success
  CLAUDE_CODE_SESSION_ID=sess-9 run "$AQ" drop own --why "moot"
  assert_success
  "$AQ" add --project game --running --from shepherd --slug shut "shut" >/dev/null
  "$AQ" set shut open_pr=Org/game#8 >/dev/null
  CLAUDE_CODE_SESSION_ID=sess-9 run "$AQ" set shut open_pr=
  assert_success
  # NEGATIVE CONTROLS: a validate item, a caller that read the forge itself, and the human at a terminal.
  "$AQ" add --project game --from shepherd --slug rev --tags validate --after shut "review PR 7" >/dev/null
  "$AQ" set rev pr=Org/game#7 >/dev/null
  CLAUDE_CODE_SESSION_ID=sess-9 run "$AQ" set rev pr=
  assert_success
  "$AQ" set twin open_pr= >/dev/null
  "$AQ" set shut open_pr=Org/game#7 >/dev/null
  CLAUDE_CODE_SESSION_ID=sess-9 AQ_PR_PROVEN=1 run "$AQ" set shut open_pr=
  assert_success
  "$AQ" set shut pr=Org/game#7 >/dev/null
  run "$AQ" set shut merged=deadbeef
  assert_success
  run "$AQ" set shut pr=
  assert_success
}

# ar-11254: both passed the cancel guards, found by the security review of #6853.
@test "another session closes neither the human's item nor one with an unowned open PR as failed; its own session, reap and the human do" {
  export AGENT_QUEUE_PR_CACHE="$SANDBOX/pr-cache"
  gh_script "cat \"$SANDBOX/pr-\$3\""
  echo OPEN > "$SANDBOX/pr-7"
  "$AQ" add --project game --running --from human --slug asked "asked" >/dev/null
  "$AQ" add --project game --running --from shepherd --slug pred "open PR" >/dev/null
  "$AQ" set pred open_pr=Org/game#7 >/dev/null
  CLAUDE_CODE_SESSION_ID=sess-9 run "$AQ" move asked done --status failed
  assert_failure; assert_output --partial "asked is work the human asked for: only its own session or reap closes it failed"
  AGENT_QUEUE_ITEM=sweeper run "$AQ" move asked done --status failed --why "stale"
  assert_failure; assert_output --partial "only its own session or reap"
  CLAUDE_CODE_SESSION_ID=sess-9 run "$AQ" move pred done --status failed
  assert_failure; assert_output --partial "pred lists PR Org/game#7, OPEN here, and no other live item owns it"
  [ -n "$(item running asked)" ] && [ -n "$(item running pred)" ]
  # Its own session, by the item it works or by a session it records.
  AGENT_QUEUE_ITEM=asked run "$AQ" move asked done --status failed --why "not doable"
  assert_success
  "$AQ" claim pred --sid sess-own >/dev/null
  # A session started for another item does not claim its way past.
  AGENT_QUEUE_ITEM=sweeper CLAUDE_CODE_SESSION_ID=sess-own run "$AQ" move pred done --status failed
  assert_failure
  CLAUDE_CODE_SESSION_ID=sess-own run "$AQ" move pred done --status failed
  assert_success
  # reap, run by hand in a session, and the human at a terminal.
  "$AQ" add --project game --running --from human --slug reaped "reaped" >/dev/null
  CLAUDE_CODE_SESSION_ID=sess-9 AGENT_QUEUE_BY=fleet-dispatch-reap run "$AQ" move reaped done --status failed --end stopped
  assert_success
  "$AQ" add --project game --running --from human --slug term "term" >/dev/null
  run "$AQ" move term done --status failed
  assert_success
}

@test "a session's set takes the human's mark off no item and adds no validate tag, its own item's session included" {
  "$AQ" add --project game --running --from human --slug asked "asked" >/dev/null
  "$AQ" add --project game --running --from shepherd --tags requested --slug row "a requested row" >/dev/null
  "$AQ" add --project game --running --from shepherd --slug pred "open PR" >/dev/null
  CLAUDE_CODE_SESSION_ID=sess-9 run "$AQ" set asked from=
  assert_failure; assert_output --partial "asked is work the human asked for: a session or script does not take that off"
  AGENT_QUEUE_ITEM=asked run "$AQ" set asked from=shepherd
  assert_failure; assert_output --partial "does not take that off"
  CLAUDE_CODE_SESSION_ID=sess-9 run "$AQ" set row tags=
  assert_failure; assert_output --partial "does not take that off"
  # Refused before the PR is recorded too, so no order of the two sets passes.
  CLAUDE_CODE_SESSION_ID=sess-9 run "$AQ" set pred open_pr=Org/game#7 tags=validate
  assert_failure; assert_output --partial "does not add the validate tag"
  CLAUDE_CODE_SESSION_ID=sess-9 run "$AQ" set pred tags=validate
  assert_failure; assert_output --partial "does not add the validate tag"
  [ "$(field "$(item running asked)" from)" = human ]
  [ "$(field "$(item running row)" tags)" = requested ]
  [ -z "$(field "$(item running pred)" tags)" ]
  # A set that keeps the mark passes, as reap's and the human's do.
  AGENT_QUEUE_ITEM=row run "$AQ" set row tags="requested sprint"
  assert_success
  run "$AQ" set asked from=
  assert_success
}

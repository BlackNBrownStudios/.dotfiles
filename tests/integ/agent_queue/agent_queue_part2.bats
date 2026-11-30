#!/usr/bin/env bats
# The second half of agent_queue.bats (see its header), split so CI shards can spread them (ar-5740).
# The setup and fixtures both use are in agent_queue/common.bash.
# shard-seconds: 133 (measured, main run 45582720158; tests/shard.sh reads it until main's table lists this file)

load 'common'

@test "add --plan refuses a plan another active item names; the calling session's own item does not count" {
  plan_fixture
  "$AQ" add --project game --slug mine --running "phase 1 of $SANDBOX/my-plan.md" >/dev/null
  AGENT_QUEUE_ITEM=mine run "$AQ" add --plan "$SANDBOX/my-plan.md" --project game --dry-run
  assert_success
  # queued by hand from the plan's copy in another directory: the file name matches
  "$AQ" add --project game --slug by-hand "Phase 2 of /home/x/.agent/plans/game/my-plan.md" >/dev/null
  AGENT_QUEUE_ITEM=mine run "$AQ" add --plan "$SANDBOX/my-plan.md" --project game --priority high
  assert_failure
  assert_output --partial "already queued or filed: by-hand (nothing was added)"
  run "$AQ" add --plan "$SANDBOX/my-plan.md" --project game --dry-run
  assert_failure
  assert_output --regexp "already queued or filed: (mine by-hand|by-hand mine) "
  [ -z "$(ls "$AGENT_QUEUE_DIR/queued" | grep my-plan)" ]
}

@test "cancel moves a queued item to done, and kills the session dispatch made for a running item" {
  "$AQ" add --project game --slug q "q"
  run "$AQ" cancel q
  assert_success
  [ "$(field "$(ls "$AGENT_QUEUE_DIR"/done/*/*-q.md)" status)" = cancelled ]
  run grep -c kill-session "$NOTES_FIXTURE/calls.log"
  assert_output 0
  "$AQ" add --project game --running --session game-agent-2 --slug r "r"
  "$AQ" set r origin=run
  run "$AQ" cancel r
  assert_success
  run grep -- "-L lab kill-session -t =game-agent-2" "$NOTES_FIXTURE/calls.log"
  assert_success
  run "$AQ" cancel r
  assert_failure; assert_output --partial "nothing active"
  # fleet-dispatch writes <server>:<tmux session>: the kill goes to that server.
  "$AQ" add --project game --running --session default:game-agent-3 --slug s "s"
  "$AQ" set s origin=hand
  run "$AQ" cancel s
  assert_success
  run grep -- "-L default kill-session -t =game-agent-3" "$NOTES_FIXTURE/calls.log"
  assert_success
}

# 2026-11-24 22:45Z: dotfiles-agent-22 returned its own item, the return killed its session, and the
# `add --after` it chained next never ran (ar-5293).
@test "return or cancel from the item's own session leaves that session up; another caller's still closes it" {
  "$AQ" add --project game --running --from shepherd --session lab:game-agent-4 --slug mine "mine"
  "$AQ" set mine origin=run
  echo game-agent-4 > "$NOTES_FIXTURE/tmux.session"
  TMUX="/tmp/tmux-1000/lab,1,0" AGENT_QUEUE_ITEM=mine run "$AQ" cancel mine --why "done another way"
  assert_success
  assert_output --partial "left lab:game-agent-4 open: it is the caller's own session"
  run grep -c kill-session "$NOTES_FIXTURE/calls.log"
  assert_output 0
  # negative control: the same item closed from another session kills its session
  "$AQ" add --project game --running --from shepherd --session lab:game-agent-5 --slug theirs "theirs"
  "$AQ" set theirs origin=run
  TMUX="/tmp/tmux-1000/lab,1,0" AGENT_QUEUE_ITEM=mine run "$AQ" cancel theirs --why "done another way"
  assert_success
  run grep -- "-L lab kill-session -t =game-agent-5" "$NOTES_FIXTURE/calls.log"
  assert_success
  # The event is written before the kill, so a kill that ends its caller cannot lose it (ar-4902).
  ev=$(grep -n -- "--action item-cancelled.*theirs\|theirs.*--action item-cancelled" "$NOTES_FIXTURE/calls.log" | tail -n 1 | cut -d: -f1)
  kill=$(grep -n -- "-L lab kill-session -t =game-agent-5" "$NOTES_FIXTURE/calls.log" | cut -d: -f1)
  [ -n "$ev" ] && [ "$ev" -lt "$kill" ]
}

# 2026-11-12: two cleanup sessions cancelled 425 items and the items said only "cancelled".
@test "cancel from a session needs --why, and records who and why on the item and in the event" {
  "$AQ" add --project game --from shepherd --slug w1 "w1"
  "$AQ" add --project game --from shepherd --slug w2 "w2"
  CLAUDE_CODE_SESSION_ID=sess-9 run "$AQ" cancel w1
  assert_failure; assert_output --partial "needs --why"
  [ -n "$(item queued w1)" ]
  : > "$NOTES_FIXTURE/calls.log"
  CLAUDE_CODE_SESSION_ID=sess-9 AGENT_QUEUE_ITEM=other run "$AQ" cancel w1 --why "superseded by w2"
  assert_success
  f="$(ls "$AGENT_QUEUE_DIR"/done/*/*-w1.md)"
  [ "$(field "$f" status)" = cancelled ]
  [ "$(field "$f" cancelled_by)" = sess-9 ]
  [ "$(field "$f" cancel_why)" = "superseded by w2" ]
  assert_called "--action item-cancelled"
  assert_called "--by sess-9 --why superseded by w2"
  # a script with only the item slug is named by it
  AGENT_QUEUE_ITEM=sweeper run "$AQ" cancel w2
  assert_failure; assert_output --partial "needs --why"
  AGENT_QUEUE_ITEM=sweeper run "$AQ" cancel w2 --why "dup"
  assert_success
  [ "$(field "$(ls "$AGENT_QUEUE_DIR"/done/*/*-w2.md)" cancelled_by)" = sweeper ]
}

@test "cancel at a terminal with no session needs no --why and writes no canceller" {
  "$AQ" add --project game --slug h1 "h1"
  run "$AQ" cancel h1
  assert_success
  f="$(ls "$AGENT_QUEUE_DIR"/done/*/*-h1.md)"
  [ "$(field "$f" status)" = cancelled ]
  [ -z "$(field "$f" cancelled_by)" ]
  [ -z "$(field "$f" cancel_why)" ]
  "$AQ" add --project game --slug h2 "h2"
  run "$AQ" cancel h2 --why "not needed"
  assert_success
  [ "$(field "$(ls "$AGENT_QUEUE_DIR"/done/*/*-h2.md)" cancel_why)" = "not needed" ]
}

@test "move --status cancelled takes the same --why, and --why on any other close is refused" {
  "$AQ" add --project game --from shepherd --slug m1 "m1"
  "$AQ" add --project game --from shepherd --slug m2 "m2"
  CLAUDE_CODE_SESSION_ID=sess-9 run "$AQ" move m1 done --status cancelled
  assert_failure; assert_output --partial "needs --why"
  CLAUDE_CODE_SESSION_ID=sess-9 run "$AQ" move m1 done --status cancelled --why "gone"
  assert_success
  f="$(ls "$AGENT_QUEUE_DIR"/done/*/*-m1.md)"
  [ "$(field "$f" cancelled_by)" = sess-9 ]
  [ "$(field "$f" cancel_why)" = gone ]
  run "$AQ" move m2 done --status failed --why "x"
  assert_failure; assert_output --partial "--why and --ask record a cancel"
  # a failed close from a session still needs no reason
  CLAUDE_CODE_SESSION_ID=sess-9 run "$AQ" move m2 done --status failed
  assert_success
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
  CLAUDE_CODE_SESSION_ID=sess-9 run "$AQ" return ra --why "out of focus"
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
  assert_called "ptask game --agent unstart gm-1"
  assert_called "ptask game --agent unstart gm-2"
  assert_called "--action item-cancelled"
  assert_called "--by sess-9 --why returned: out of focus"
}

@test "return exits 1 and names the row command when a board row could not be un-started, the return stands" {
  "$AQ" add --project game --slug ua "a"
  "$AQ" set ua row=game:gm-5
  printf '#!/usr/bin/env bash\necho "notes $*" >> "$NOTES_FIXTURE/calls.log"\ncase "$*" in *unstart*) exit 1 ;; esac\n' > "$SANDBOX/bin/notes"
  chmod +x "$SANDBOX/bin/notes"
  run "$AQ" return ua --why "back"
  assert_failure
  assert_output --partial "ua is returned, but its board row gm-5 on game was not un-started: notes ptask game --agent unstart gm-5"
  [ "$(field "$(ls "$AGENT_QUEUE_DIR"/done/*/*-ua.md)" end_reason)" = returned ]
}

@test "return of an item already behind a dead after: keeps that root cause" {
  "$AQ" add --project game --from shepherd --slug va "a"
  legacy vb "after: va" --project game --from shepherd "b"
  CLAUDE_CODE_SESSION_ID=sess-1 "$AQ" cancel va --why "set aside"
  "$AQ" return vb --why "back"
  [ "$(field "$(ls "$AGENT_QUEUE_DIR"/done/*/*-vb.md)" cancel_cause)" = "after va closed cancelled by sess-1: set aside" ]
}

@test "negative control: a plain cancel of A still leaves B dead, and cancelling B records A as the cause" {
  "$AQ" add --project game --from shepherd --slug na "a"
  legacy nb "after: na" --project game --from shepherd "b"
  legacy nc "after: nb" --project game --from shepherd "c"
  CLAUDE_CODE_SESSION_ID=sess-1 "$AQ" cancel na --why "set aside"
  run bash -c "'$AQ' show nb --json | jq -r .hold"
  assert_output --partial "after na closed cancelled, dead"
  [ -n "$(item queued nb)" ]
  # the cleanup loop that cancels the dead ones leaves the root cause on each, down the chain
  CLAUDE_CODE_SESSION_ID=sess-2 "$AQ" cancel nb --why "dead chain"
  CLAUDE_CODE_SESSION_ID=sess-2 "$AQ" cancel nc --why "dead chain"
  [ "$(field "$(ls "$AGENT_QUEUE_DIR"/done/*/*-nb.md)" cancel_cause)" = "after na closed cancelled by sess-1: set aside" ]
  [ "$(field "$(ls "$AGENT_QUEUE_DIR"/done/*/*-nc.md)" cancel_cause)" = "after na closed cancelled by sess-1: set aside" ]
  # a cancel with nothing dead before it records no cause
  "$AQ" add --project game --slug nd "d"
  "$AQ" cancel nd
  [ -z "$(field "$(ls "$AGENT_QUEUE_DIR"/done/*/*-nd.md)" cancel_cause)" ]
}

@test "a session returns the human's work to its board row with no ask, but not an item with no row" {
  "$AQ" add --project game --from shepherd --slug ga "a"
  legacy gb "after: ga" --project game "b"
  # gb has no board row: returning it would leave the human's work nowhere, so the guard holds the chain
  CLAUDE_CODE_SESSION_ID=sess-9 run "$AQ" return ga --why "drain the queue under its cap"
  assert_failure; assert_output --partial "gb is work the human asked for"
  [ -n "$(item queued ga)" ] && [ -n "$(item queued gb)" ]
  "$AQ" set gb row=game:gm-7
  CLAUDE_CODE_SESSION_ID=sess-9 run "$AQ" return ga --why "drain the queue under its cap"
  assert_success
  [ -z "$(item queued ga)" ] && [ -z "$(item queued gb)" ]
  [ "$(field "$(ls "$AGENT_QUEUE_DIR"/done/*/*-gb.md)" end_reason)" = returned ]
  assert_called "ptask game --agent unstart gm-7"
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
  assert_called "ptask game --agent drop gm-8"
}

@test "return follows only the items that wait on it, and an item that waits on two returns with either" {
  "$AQ" add --project game --slug qa "a"
  "$AQ" add --project game --slug qx "x"
  legacy qb "after: qa qx" --project game "b"
  "$AQ" return qa --why "back to the board"
  [ -n "$(item queued qx)" ]
  [ "$(field "$(ls "$AGENT_QUEUE_DIR"/done/*/*-qb.md)" end_reason)" = returned ]
  run "$AQ" return nope --why "x"
  assert_failure; assert_output --partial "nothing active with slug nope"
}

# ar-6144: a failed chain phase left every item after it in a dead hold for good. settle-after returns
# them to their rows (the row of the failed item runs again) or files one ask for the chain.
# settle_fd <tries>: the fleet-dispatch stub, which answers row-tries with <tries> (none: it prints nothing).
settle_fd() {
  printf '#!/usr/bin/env bash\necho "fleet-dispatch $*" >> "$NOTES_FIXTURE/calls.log"\n[ "$1" != row-tries ] || cat "%s/row-tries" 2>/dev/null\n' "$SANDBOX" > "$SANDBOX/bin/fleet-dispatch"
  chmod +x "$SANDBOX/bin/fleet-dispatch"
  [ -z "${1:-}" ] || echo "$1" > "$SANDBOX/row-tries"
}
asks() { ls "$HOME"/.agent/asks/*/*.md 2>/dev/null; }

@test "a failed phase with tries left returns each item after it, transitively, to its row, still after the failed row (ar-6144)" {
  settle_fd 2
  "$AQ" add --project game --from shepherd --slug fa "a"
  legacy fb "after: fa" --project game --from shepherd "b"
  legacy fc "after: fb" --project game --from shepherd "c"
  "$AQ" add --project game --from shepherd --slug fz "unrelated"
  "$AQ" set fa row=game:gm-1; "$AQ" set fb row=game:gm-2; "$AQ" set fc row=game:gm-3
  "$AQ" move fa running >/dev/null
  : > "$NOTES_FIXTURE/calls.log"
  AGENT_QUEUE_ITEM=reaper run "$AQ" move fa done --status failed --end timeout
  assert_success
  assert_called "fleet-dispatch row-tries game agent gm-1 fa"
  for s in fb fc; do
    f="$(done_item $s)"
    [ "$(field "$f" status)" = cancelled ]
    [ "$(field "$f" end_reason)" = returned ]
    [ "$(field "$f" cancel_cause)" = "returned with fa, which closed failed (end timeout)" ]
  done
  # Each row waits again on the row before it, the failed one included, and goes back un-started.
  assert_called "ptask game --agent tag --add after/gm-1 gm-2"
  assert_called "ptask game --agent tag --add after/gm-2 gm-3"
  assert_called "ptask game --agent unstart gm-2"
  assert_called "ptask game --agent unstart gm-3"
  assert_called "--by reaper --why returned: fa failed"
  [ -z "$(asks)" ]
  run bash -c "'$AQ' list --json | jq -r '.slug + \" \" + (.hold // \"\")'"
  assert_output "fz "
}

@test "a failed phase asks once when an item after it is the human's work, and acts on the answer (ar-6144)" {
  settle_fd 2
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
  # The guard and a second settle file no second ask while it is pending.
  run "$AQ" settle-after --all
  assert_success
  run "$AQ" settle-after ha
  assert_success
  [ "$(asks | wc -l)" = 1 ]
  [ -n "$(item queued hb)" ]
  # Answered return, its resume sends hb back to its row, after the failed one.
  "$SANDBOX/bin/agent-ask" answer "$id" return >/dev/null
  : > "$NOTES_FIXTURE/calls.log"
  run "$AQ" settle-after ha "$id"
  assert_success
  [ "$(field "$(done_item hb)" end_reason)" = returned ]
  [ "$(field "$(done_item hb)" cancel_why)" = "ha failed (ask $id)" ]
  assert_called "ptask game --agent tag --add after/gm-1 gm-2"
  assert_called "ptask game --agent unstart gm-2"
}

@test "a failed phase whose row has no tries left, or that has no row, asks instead of returning (ar-6144)" {
  settle_fd 0
  "$AQ" add --project game --from shepherd --slug ta "a"
  legacy tb "after: ta" --project game --from shepherd "b"
  "$AQ" set ta row=game:gm-1; "$AQ" set tb row=game:gm-2
  "$AQ" move ta done --status failed >/dev/null
  [ -n "$(item queued tb)" ]
  grep -q "its row gm-1 has no tries left" "$(asks)"
  grep -q "^recommend: return" "$(asks)"
  # No row to run again: the items keep or drop, nothing is returned.
  "$AQ" add --project game --from shepherd --slug na "a"
  legacy nb "after: na" --project game --from shepherd "b"
  "$AQ" set nb row=game:gm-3
  "$AQ" move na done --status failed >/dev/null
  [ -n "$(item queued nb)" ]
  [ "$(asks | wc -l)" = 2 ]
  # The sandbox path has a space: grep the directory, never an unquoted list of files.
  grep -rlq "na has no board row to run again" "$HOME/.agent/asks"
}

@test "the reap guard settles an item already in a dead hold in one pass, and a second pass changes nothing (ar-6144)" {
  settle_fd 2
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
  assert_called "ptask game --agent unstart gm-2"
  # NEGATIVE CONTROL: the item after an ok close is released and left alone.
  [ -n "$(item queued ob)" ]
  [ -z "$("$AQ" show ob --json | jq -r '.hold // ""')" ]
  : > "$NOTES_FIXTURE/calls.log"
  run "$AQ" settle-after --all
  assert_success
  assert_output ""
  assert_not_called "ptask"
  [ -z "$(asks)" ]
}

@test "add --plan resumes a chain an earlier add left part way, and still refuses a chain already whole" {
  story_notes; echo 1 > "$NOTES_FIXTURE/story.seq"
  printf '# pp\n\n## Phases\n\n- [ ] 1. one\n- [ ] 2. two (independent)\n' > "$SANDBOX/pp.md"
  AGENT_QUEUE_START=0 "$AQ" add --plan "$SANDBOX/pp.md" --project level --from shepherd --priority low >/dev/null
  # negative control: the whole chain is queued, so a second add refuses and writes nothing
  AGENT_QUEUE_START=0 run "$AQ" add --plan "$SANDBOX/pp.md" --project level --from shepherd --priority low
  assert_failure; assert_output --partial "the phases of $SANDBOX/pp.md are already queued"
  [ "$(ls "$AGENT_QUEUE_DIR/queued" | wc -l)" -eq 2 ]
  # The plan grew to a chain of four, and an add from before the queue held no gated work left its
  # first two items queued, pp-p2 after pp-p1 (it stopped on a lock it timed out on, ar-2922).
  chain_plan pp
  sed -i '/^from: /i after: pp-p1' "$(item queued pp-p2)"
  # a kept item queued with other phases than the plan gives it now is refused, nothing added
  "$AQ" set pp-p2 phases=3 >/dev/null
  AGENT_QUEUE_START=0 run "$AQ" add --plan "$SANDBOX/pp.md" --project level --from shepherd --priority low
  assert_failure; assert_output --partial "pp-p2 is queued with other phases than"
  [ "$(ls "$AGENT_QUEUE_DIR/queued" | wc -l)" -eq 2 ]
  "$AQ" set pp-p2 phases=2 >/dev/null
  AGENT_QUEUE_START=0 run "$AQ" add --plan "$SANDBOX/pp.md" --project level --from shepherd --priority low
  assert_success
  assert_output --partial "kept pp-p1, queued by an earlier add of"
  assert_output --partial "kept pp-p2, queued by an earlier add of"
  # The rest wait on the board, each on the row before it.
  assert_line 'held pp-p3 -> level:lv-3 (#after/lv-2)'
  assert_line 'held pp-p4 -> level:lv-4 (#after/lv-3)'
  [ "$(ls "$AGENT_QUEUE_DIR/queued" | wc -l)" -eq 2 ]
}

# ar-2922: the add took the lock once per phase and gave up on the first busy one, so one busy queue left P1 only.
@test "add --plan waits on a held lock and queues every phase once it frees; one that never frees exits 75, not 1" {
  printf '# wl\n\n## Phases\n\n- [ ] 1. one\n- [ ] 2. two (independent)\n- [ ] 3. three (independent)\n' > "$SANDBOX/wl.md"
  mkdir -p "$AGENT_QUEUE_DIR"
  # The add's stderr is a fifo opened read-write here, so the first lock miss it reports is the event
  # the lock is freed on: no sleep, and a writer that never reports fails the read's timeout.
  mkfifo "$SANDBOX/err.fifo"
  exec 6<> "$SANDBOX/err.fifo"
  exec 9> "$AGENT_QUEUE_DIR/.lock"
  flock 9
  AGENT_QUEUE_LOCK_WAIT=1 AGENT_QUEUE_START=0 "$AQ" add --plan "$SANDBOX/wl.md" --project game --from shepherd --priority low \
    > "$SANDBOX/add.out" 2> "$SANDBOX/err.fifo" 9>&- 6>&- &
  WRITER=$!
  read -t 20 -r -u 6 line
  [[ "$line" == *"locked by another writer"* ]]
  flock -u 9
  wait "$WRITER" || { cat "$SANDBOX/add.out"; timeout 1 cat <&6; false; }
  [ "$(ls "$AGENT_QUEUE_DIR/queued" | wc -l)" -eq 3 ]
  # negative control: a lock that never frees writes nothing and exits 75, not 1 (before: 1, "queued 0 of 3")
  printf "# w2\n\n## Phases\n\n- [ ] 1. one\n- [ ] 2. two (independent)\n" > "$SANDBOX/w2.md"
  flock 9
  AGENT_QUEUE_LOCK_WAIT=1 AGENT_QUEUE_START=0 run "$AQ" add --plan "$SANDBOX/w2.md" --project game --from shepherd --priority low 9>&-
  assert_failure 75
  assert_output --partial "the queue is busy; adding the plan again (1 of 6 tries)"
  assert_output --partial "run the same add again"
  flock -u 9
  exec 9>&- 6>&-
}

@test "set phases= takes plan checklist numbers, as add --plan writes them, and refuses anything else" {
  "$AQ" add --project game --slug ph "Phase 3 of the plan" >/dev/null
  "$AQ" set ph phases=3,4 >/dev/null
  [ "$(field "$(item queued ph)" phases)" = "3 4" ]
  run "$AQ" set ph phases=P3
  assert_failure; assert_output --partial "phases is plan checklist numbers"
  [ "$(field "$(item queued ph)" phases)" = "3 4" ]
}

@test "an add --plan item keeps phases: on its own lines when the plan gains phases above them; a line gone is kept and said (ar-3190)" {
  story_notes
  printf '%s\n' '# gp' '## Phases' '- [ ] one' '- [ ] two (independent)' > "$SANDBOX/gp.md"
  AGENT_QUEUE_START=0 "$AQ" add --plan "$SANDBOX/gp.md" --project level --from shepherd --priority low >/dev/null
  f="$(item queued gp-p2)"
  [ "$(field "$f" phases)" = 2 ]
  [ "$(field "$f" phase_keys)" = '["two (independent)"]' ]
  # Two lines go in above it, and phase 1 is ticked with its PR: its line is phase 4 now.
  printf '%s\n' '# gp' '## Phases' '- [x] one (#12)' '- [ ] found a' '- [ ] found b' '- [ ] two (independent)' > "$SANDBOX/gp.md"
  run "$AQ" show gp-p2
  assert_success
  assert_line 'phases: 4'
  assert_output --partial "gp-p2: phases: 2 -> 4"
  # The start path reads it the same way: back to 2 by hand, then the move to running finds 4 again.
  sed -i 's/^phases: 4$/phases: 2/' "$f"
  "$AQ" move gp-p2 running >/dev/null 2>&1
  [ "$(field "$(item running gp-p2)" phases)" = 4 ]
  # NEGATIVE CONTROL: its line reworded, the item keeps its number and says why.
  sed -i 's/^- \[ \] two (independent)$/- [ ] two, reworded/' "$SANDBOX/gp.md"
  run "$AQ" show gp-p2
  assert_success
  assert_line 'phases: 4'
  assert_output --partial "a phase line it was filed for is gone from $SANDBOX/gp.md"
  # A number set by hand wins: the keys go, so no later read moves it back.
  "$AQ" set gp-p2 phases=5 >/dev/null
  [ -z "$(field "$(item running gp-p2)" phase_keys)" ]
  run "$AQ" show gp-p2
  assert_line 'phases: 5'
}

@test "set review_fix= takes none or small, what a trainee's review changed before it landed the diff, and refuses anything else" {
  "$AQ" add --project game --slug rf "A trainee row" >/dev/null
  "$AQ" set rf review_fix=small >/dev/null
  [ "$(field "$(item queued rf)" review_fix)" = "small" ]
  run "$AQ" set rf review_fix=big
  assert_failure; assert_output --partial "review_fix is none or small"
  [ "$(field "$(item queued rf)" review_fix)" = "small" ]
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
  "$AQ" cancel mkt-16 >/dev/null
  run bash -c "'$AQ' show mkt-17 --json | jq -r .hold"
  assert_output --partial "a cancel by hand takes --why and --ask <an ask naming it, answered cancel or drop>"
  # The replay: the dead-chain loop refuses every from: human item and the #requested one.
  for s in mkt-17 mkt-18 mkt-19 mkt-20 asked; do
    CLAUDE_CODE_SESSION_ID=sess-9 run "$AQ" cancel "$s" --why "dead chain"
    assert_failure; assert_output --partial "$s is work the human asked for"
    [ -n "$(item queued "$s")" ]
  done
  AGENT_QUEUE_ITEM=sweeper run "$AQ" move mkt-17 done --status cancelled --why "dead chain"
  assert_failure; assert_output --partial "work the human asked for"
  # An ask nobody has answered is no decision.
  ask p1 pending
  CLAUDE_CODE_SESSION_ID=sess-9 run "$AQ" cancel mkt-17 --why "dead chain" --ask p1
  assert_failure; assert_output --partial "ask p1 is pending"
  CLAUDE_CODE_SESSION_ID=sess-9 run "$AQ" cancel mkt-17 --why "dead chain" --ask nope
  assert_failure; assert_output --partial "no such ask"
  [ -n "$(item queued mkt-17)" ]
  run "$AQ" cancel mkt-17 --ask "h1=a"
  assert_failure; assert_output --partial "--ask takes an ask id"
  # An answer about other work is not about this item.
  ask h0 answered drop human
  CLAUDE_CODE_SESSION_ID=sess-9 run "$AQ" cancel mkt-17 --why "dead chain" --ask h0
  assert_failure; assert_output --partial "ask h0 does not name mkt-17"
  # A sibling slug is other work: grep -w read mkt-17 in mkt-17-2, and a period ends a sentence, not mkt-17.2 (ar-2717).
  ask s1 answered drop human
  echo "question: drop mkt-17-2 and mkt-17.2? they wait on mkt-16" >> "$AGENT_ASK_ROOT/game/s1.md"
  CLAUDE_CODE_SESSION_ID=sess-9 run "$AQ" cancel mkt-17 --why "dead chain" --ask s1
  assert_failure; assert_output --partial "ask s1 does not name mkt-17"
  # Only cancel or drop authorizes it, whatever the caller says: "keep" on an ask naming the item does not.
  ask k1 answered keep human
  echo "question: drop mkt-17? it waits on mkt-16, which you cancelled" >> "$AGENT_ASK_ROOT/game/k1.md"
  CLAUDE_CODE_SESSION_ID=sess-9 run "$AQ" cancel mkt-17 --why "dead chain" --ask k1
  assert_failure; assert_output --partial "ask k1 is answered keep, not cancel or drop"
  CLAUDE_CODE_SESSION_ID=sess-9 run "$AQ" cancel mkt-17 --why "dead chain" --ask k1=keep
  assert_failure; assert_output --partial "--ask takes an ask id"
  # A free-text ask, or one whose options do not cancel, has no answer the guard reads as a cancel.
  printf 'id: f1\nstatus: answered\nanswer: sure, drop it\nanswered_by: human\nquestion: drop mkt-17?\n' > "$AGENT_ASK_ROOT/game/f1.md"
  CLAUDE_CODE_SESSION_ID=sess-9 run "$AQ" cancel mkt-17 --why "dead chain" --ask f1
  assert_failure; assert_output --partial "ask f1 offers no cancel or drop option"
  printf 'id: y1\nstatus: answered\noptions: yes|no\nanswer: yes\nanswered_by: human\nquestion: drop mkt-17?\n' > "$AGENT_ASK_ROOT/game/y1.md"
  CLAUDE_CODE_SESSION_ID=sess-9 run "$AQ" cancel mkt-17 --why "dead chain" --ask y1
  assert_failure; assert_output --partial "ask y1 offers no cancel or drop option"
  # A free-text answer on an ask with a drop option names none of them.
  ask t1 answered whatever human
  echo "question: drop mkt-17? it waits on mkt-16, which you cancelled" >> "$AGENT_ASK_ROOT/game/t1.md"
  CLAUDE_CODE_SESSION_ID=sess-9 run "$AQ" cancel mkt-17 --why "dead chain" --ask t1
  assert_failure; assert_output --partial "ask t1 is answered whatever, not cancel or drop"
  [ -n "$(item queued mkt-17)" ]
  # A conditional move that no longer applies is left alone (exit 3) before the guard reads it.
  CLAUDE_CODE_SESSION_ID=sess-9 run "$AQ" move mkt-17 done --status cancelled --why "x" --if running
  [ "$status" -eq 3 ]
  # The human's answer to an ask naming the items lets them go, and the item names the ask.
  ask h1 answered drop human
  echo "question: drop mkt-17, mkt-18? both wait on mkt-16, which you cancelled" >> "$AGENT_ASK_ROOT/game/h1.md"
  CLAUDE_CODE_SESSION_ID=sess-9 run "$AQ" cancel mkt-17 --why "dead chain" --ask h1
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
  CLAUDE_CODE_SESSION_ID=sess-9 run "$AQ" cancel mkt-19 --why "dead chain" --ask a1
  assert_failure; assert_output --partial "ask a1 is answered by agent"
  [ -n "$(item queued mkt-19)" ]
  # The judge's answer to an ask naming the item lets it go the same way (ar-4765).
  ask j1 answered drop judge
  echo "question: drop mkt-19? it waits on mkt-16, which you cancelled" >> "$AGENT_ASK_ROOT/game/j1.md"
  CLAUDE_CODE_SESSION_ID=sess-9 run "$AQ" cancel mkt-19 --why "dead chain" --ask j1
  assert_success
  [ "$(field "$(ls "$AGENT_QUEUE_DIR"/done/*/*-mkt-19.md)" cancel_why)" = "dead chain (ask j1)" ]
  # Negative controls: other work cancels from a session with a reason, and --ask is cancel's alone.
  CLAUDE_CODE_SESSION_ID=sess-9 run "$AQ" cancel chore --why "dup" --ask nope
  assert_failure; assert_output --partial "no such ask"
  CLAUDE_CODE_SESSION_ID=sess-9 run "$AQ" cancel chore --why "dup"
  assert_success
  run "$AQ" move mkt-20 done --status failed --ask h1
  assert_failure; assert_output --partial "--ask record a cancel"
  # The human at a terminal is never held.
  run "$AQ" cancel asked
  assert_success
}

@test "human-work names the human's items an ask could take off the queue, and no other (ar-5962)" {
  export AGENT_ASK_ROOT="$SANDBOX/asks"; mkdir -p "$AGENT_ASK_ROOT/game"
  # ask <id> <options> <resume> [<question>]
  ask() { printf 'id: %s\nstatus: pending\noptions: %s\nresume: %s\nquestion: %s\n' "$1" "$2" "$3" "${4:-}" > "$AGENT_ASK_ROOT/game/$1.md"; }
  hw() { run "$AQ" human-work "$1"; assert_success; assert_output "$2"; }
  "$AQ" add --project game --slug mine "the human's own add" >/dev/null
  "$AQ" add --project game --from board:game:g2-9 --tags requested --slug asked "row the human asked for" >/dev/null
  "$AQ" add --project game --from shepherd --slug chore "chore" >/dev/null
  # A resume that cancels the human's work, its words read as a shell reads them.
  ask r1 'a|b' "run: agent-queue cancel mine --why \"it's moot\" --ask <id>"
  hw r1 mine
  ask r2 'a|b' 'run: agent-queue cancel chore --why moot'
  hw r2 ''
  ask r3 'a|b' 'run: ~/.local/bin/agent-queue return asked --why moot --drop && agent-queue cancel chore'
  hw r3 asked
  ask r4 'a|b' 'run: agent-queue move mine done --status cancelled --why moot'
  hw r4 mine
  # A plain return puts an item with a board row back on it, so only the one with no row counts.
  ask r5 'a|b' 'run: agent-queue return asked --why later; agent-queue return mine --why later'
  hw r5 mine
  # A later command's --drop is not this one's.
  ask r6 'a|b' 'run: agent-queue return asked --why later && agent-queue return chore --why x --drop'
  hw r6 ''
  # A flag before the slug, a command quoted for bash -c, and ; with no spaces are read too.
  ask r7 'a|b' 'run: agent-queue return --drop asked --why moot'
  hw r7 asked
  ask r8 'a|b' "run: bash -c 'cd /tmp;agent-queue cancel mine --why moot'"
  hw r8 mine
  # A cancel or drop option on an ask naming the item, the answer cancel_guard reads; a sibling slug is other work.
  ask o1 'drop|keep' '' 'drop asked and chore, not mine-2?'
  hw o1 asked
  ask o2 'a|b' '' 'drop asked?'
  hw o2 ''
  run "$AQ" human-work nope
  assert_failure; assert_output --partial "no such ask"
}

@test "cancel keeps a backslash in --why as typed, refuses a multi-line one before touching the item, and carries why to a record-only cancel" {
  "$AQ" add --project game --slug b1 "b1"
  run "$AQ" cancel b1 --why $'two\nlines'
  assert_failure; assert_output --partial "one line"
  [ -n "$(item queued b1)" ]
  [ -z "$(field "$(item queued b1)" status)" ]
  "$AQ" cancel b1 --why 'C:\tmp a\nb'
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
  NOTES_DROP=1 run "$AQ" cancel ghost
  assert_failure; assert_output --partial "ghost is still active in the record"
  : > "$NOTES_FIXTURE/calls.log"
  run "$AQ" cancel ghost
  assert_success
  assert_output "cancelled ghost in the record: its file was already gone"
  assert_called "notes ingest record --stage queue --action item-cancelled --from game --item ghost --to done -- probe"
  # a session's reason and name reach the event of a cancel with no file, too
  : > "$NOTES_FIXTURE/calls.log"
  NOTES_DROP=1 CLAUDE_CODE_SESSION_ID=sess-7 run "$AQ" cancel ghost --why "file deleted"
  assert_called "--item ghost --to done --by sess-7 --why file deleted -- probe"
  # one the record has closed, or never held, is still nothing active
  for s in gone never; do
    run "$AQ" cancel "$s"
    assert_failure; assert_output --partial "nothing active with slug $s"
  done
}

# 2026-11-04: cancelling an item hand-started in a hub:dotfiles window killed hub:dotfiles and
# every window in it. A hand start now records no hub session, but items that name one exist.
@test "cancel of an item recorded on a hub:dotfiles window closes its window, never the session" {
  "$AQ" add --project game --running --session hub:dotfiles --slug by-hand "by hand"
  "$AQ" set by-hand window=@9
  run "$AQ" cancel by-hand
  assert_success
  assert_output --partial "closed window @9 of dotfiles"
  run grep -- "tmux -L hub kill-window -t @9" "$NOTES_FIXTURE/calls.log"
  assert_success
  run grep -c kill-session "$NOTES_FIXTURE/calls.log"
  assert_output 0
}

@test "a hand start on the agent world records its window, and cancel closes only that" {
  echo game-agent-1 > "$NOTES_FIXTURE/tmux.session"
  TMUX="/tmp/tmux-1000/lab,1,0" TMUX_PANE=%31 STUB_WINDOW_ID=@9 \
    "$AQ" add --project game --running --slug by-hand "by hand"
  f="$(item running by-hand)"
  [ "$(field "$f" session)" = lab:game-agent-1 ]
  [ "$(field "$f" window)" = @9 ]
  run "$AQ" cancel by-hand
  assert_success
  run grep -- "tmux -L lab kill-window -t @9" "$NOTES_FIXTURE/calls.log"
  assert_success
  run grep -c kill-session "$NOTES_FIXTURE/calls.log"
  assert_output 0
}

@test "cancel of a hand-started item that recorded no window kills nothing" {
  "$AQ" add --project game --running --session hub:dotfiles --slug old "recorded before windows were"
  run "$AQ" cancel old
  assert_success
  assert_output --partial "left hub:dotfiles open"
  run grep -cE "kill-(session|window)" "$NOTES_FIXTURE/calls.log"
  assert_output 0
}

@test "cancel never kills a world session, even one an item says dispatch made" {
  export TMUX_SERVERS_DIR="$REPO_ROOT/.config/tmux-servers"
  "$AQ" add --project game --running --session hub:dotfiles --slug wrong "a bad record"
  "$AQ" set wrong origin=run
  run "$AQ" cancel wrong
  assert_success
  assert_output --partial "dotfiles is a world session"
  run grep -c kill-session "$NOTES_FIXTURE/calls.log"
  assert_output 0
}

@test "the same slug finished twice in a day keeps both records" {
  "$AQ" add --project game --slug twice "1"
  "$AQ" cancel twice
  "$AQ" add --project game --slug twice "2"
  "$AQ" cancel twice
  [ "$(ls "$AGENT_QUEUE_DIR"/done/*/ | grep -c twice)" -eq 2 ]
  run bash -c "'$AQ' show twice | tail -1"
  assert_output 2
}

@test "list --since reads done items from that day on, across days" {
  local slug day
  for slug in old edge new; do "$AQ" add --project game --slug "$slug" "t"; "$AQ" cancel "$slug"; done
  for slug in old:2026-11-01 edge:2026-11-02 new:2026-11-03; do
    day="$AGENT_QUEUE_DIR/done/${slug#*:}"; mkdir -p "$day"
    mv "$AGENT_QUEUE_DIR"/done/"$(date +%F)"/*-"${slug%:*}".md "$day/"
  done
  run bash -c "'$AQ' list --state done --since 2026-11-02 --json | jq -r .slug | sort | tr '\n' ' '"
  assert_output "edge new "
}

# 2026-11-14: `stats --since 7d` read done_24h 0 against 274, since 7d sorted after every day dir.
@test "stats and list --since take 7d and 7 as days back, the same as the day, and refuse any other form" {
  "$AQ" add --project game --slug d1 "d"; "$AQ" move d1 done --status ok
  day="$(date -d '3 days ago' +%F)"
  run "$AQ" stats --json --since "$day"
  assert_success
  want="$(jq -c '[.since, .recent.done_24h, .per_day]' <<<"$output")"
  assert_equal "$(jq -c '.[1]' <<<"$want")" 1
  for form in 3d 3; do
    run "$AQ" stats --json --since "$form"
    assert_success
    assert_equal "$(jq -c '[.since, .recent.done_24h, .per_day]' <<<"$output")" "$want"
    run bash -c "'$AQ' list --state done --since $form --json | jq -r .slug"
    assert_output d1
  done
  # 20261114 and 99999 are digits date reads as a time of day, which would come back as today.
  for bad in 1w 3dd 2026-13-01 20261114 99999; do
    run "$AQ" stats --json --since "$bad"
    assert_failure
    assert_output --partial "--since is a day (YYYY-MM-DD) or days back (7d or 7), not '$bad'"
    run "$AQ" list --since "$bad"
    assert_failure
  done
}

@test "list groups by state and says when nothing is there" {
  run "$AQ" list
  assert_output --partial "nothing"
  "$AQ" add --project game --slug q1 "q"
  "$AQ" add --project game --running --session s1 --slug r1 "r"
  "$AQ" add --project game --slug d1 "d"; "$AQ" cancel d1
  run bash -c "'$AQ' list | cut -f1,3"
  assert_output $'running\tr1\nqueued\tq1'
  run bash -c "'$AQ' list --state all --json | jq -r .state | sort | uniq -c | awk '{print \$2\":\"\$1}' | tr '\n' ' '"
  assert_output "done:1 queued:1 running:1 "
}

@test "stats counts states, outcomes, waits, time to PR and sources from the timestamps" {
  "$AQ" add --project game --slug a "a"
  "$AQ" add --project app --slug b --from shepherd --tags ui "b"
  "$AQ" add --project game --slug c --from board:game:fix-x "c"
  "$AQ" move a running
  "$AQ" set a started=2026-11-03T10:30:00Z
  f="$(item running a)"; sed -i 's/^queued: .*/queued: 2026-11-03T10:00:00Z/' "$f"
  "$AQ" move a done --status ok
  "$AQ" set a finished=2026-11-03T11:30:00Z pr=812
  "$AQ" move b done --status cancelled
  "$AQ" set b finished=2026-11-02T09:00:00Z
  # d started the minute it was added (--running): it is counted apart, not as a 0 min wait.
  "$AQ" add --project game --slug d --running "d"
  # c can start and has sat two hours; e waits on c.
  f="$(item queued c)"; sed -i "s/^queued: .*/queued: $(date -u -d '2 hours ago' +%FT%TZ)/" "$f"
  legacy e "after: c" --project game "e"
  run "$AQ" stats --json --since 2000-01-01
  assert_success
  [ "$(jq -r '.active.queued' <<<"$output")" = 2 ]
  [ "$(jq -r '.started_at_once' <<<"$output")" = 1 ]
  [ "$(jq -r '.wait_minutes_p90' <<<"$output")" = 30 ]
  [ "$(jq -c '.sitting | [.queued, .runnable, .held, .held_by.after, .runnable_age_minutes_median]' <<<"$output")" = '[2,1,1,1,120]' ]
  [ "$(jq -c '.sitting.oldest_runnable | map([.slug, .minutes])' <<<"$output")" = '[["c",120]]' ]
  [ "$(jq -r '.added_per_day | add' <<<"$output")" = 5 ]
  [ "$(jq -r '.done.ok' <<<"$output")" = 1 ]
  [ "$(jq -r '.done.cancelled' <<<"$output")" = 1 ]
  [ "$(jq -r '.wait_minutes_median' <<<"$output")" = 30 ]
  [ "$(jq -r '.run_minutes_median' <<<"$output")" = 60 ]
  [ "$(jq -r '.to_pr_minutes_median' <<<"$output")" = 90 ]
  [ "$(jq -c '.per_day' <<<"$output")" = '{"2026-11-02":1,"2026-11-03":1}' ]
  [ "$(jq -c '.by_source.shepherd | [.done, .cancelled, .prs]' <<<"$output")" = '[1,1,0]' ]
  [ "$(jq -c '.by_project.game | [.done, .ok, .prs, .wait_minutes_median, .to_pr_minutes_median]' <<<"$output")" = '[1,1,1,30,90]' ]
  [ "$(jq -r '.done_by_tag.ui' <<<"$output")" = 1 ]
  run "$AQ" stats
  assert_success
  assert_output --partial "done:"
  assert_output --partial "to PR:   median 90 min"
  assert_output --partial "wait:    median 30 min, p90 30 min from ready to started, 1 started at once and not counted"
  assert_output --partial "sitting: 1 can start, oldest 2h (c), median 2h; 1 held (after 1)"
  assert_output --partial "project: app 1 (0 PR), game 1 (1 PR)"
}

@test "a queued file gone between the listing and the read is no item, and one with no queued: stamp is named (ar-1405)" {
  "$AQ" add --project game --slug a "a"
  # The listing names a queued file that is gone when the read reaches it: an item moved or
  # finished in between. sort is items_in's last step, so a sort that adds the path stands in for the race.
  real="$(command -v sort)"
  gone="$AGENT_QUEUE_DIR/queued/20261110-074700-gone.md"
  printf '#!/usr/bin/env bash\nout="$(%q "$@")"; [ -z "$out" ] || printf "%%s\\n" "$out"\ncase "$out" in *%q*) printf "%%s\\n" %q ;; esac\n' "$real" "$AGENT_QUEUE_DIR/queued/" "$gone" > "$SANDBOX/bin/sort"
  chmod +x "$SANDBOX/bin/sort"
  run bash -c "'$AQ' list --json --state queued | jq -r .slug"
  assert_success
  assert_output a
  run "$AQ" stats --json --since 2000-01-01
  assert_success
  [ "$(jq -c '.sitting | [.queued, .runnable]' <<<"$output")" = '[1,1]' ]
  # With the real sort the listing has no gone path, and the queue reads the same.
  rm "$SANDBOX/bin/sort"
  run "$AQ" stats --json --since 2000-01-01
  assert_success
  [ "$(jq -c '.sitting | [.queued, .runnable]' <<<"$output")" = '[1,1]' ]
  # A real item with no queued: stamp fails stats by its name, not as "strptime/1 requires string inputs".
  sed -i '/^queued:/d' "$(item queued a)"
  run "$AQ" stats --json --since 2000-01-01
  assert_failure
  assert_output --partial "queued item a has no queued: stamp"
}

@test "stats wait for an after: item runs from its predecessor's finish, not from when it was queued" {
  "$AQ" add --project game --slug p "p"
  legacy f "after: p" --project game "f"
  "$AQ" move p running; "$AQ" move p done --status ok
  "$AQ" set p finished=2026-11-03T12:00:00Z
  f="$(item queued f)"; sed -i 's/^queued: .*/queued: 2026-11-03T08:00:00Z/' "$f"
  "$AQ" move f running; "$AQ" set f started=2026-11-03T12:10:00Z
  run "$AQ" stats --json --since 2000-01-01
  assert_success
  assert_equal "$(jq -c '[.wait_minutes_median, .wait_minutes_p90]' <<<"$output")" '[10,10]'
  # negative control: with its predecessor gone from the store, the wait runs from queued
  rm "$AGENT_QUEUE_DIR"/done/*/*-p.md
  run "$AQ" stats --json --since 2000-01-01
  assert_equal "$(jq -c '.wait_minutes_median' <<<"$output")" '250'
}

@test "stats chain: handoff from the predecessor's finish to the start, by priority, over after: items only (ar-3263)" {
  "$AQ" add --project game --slug p --priority urgent "p"
  legacy f "after: p" --project game --priority urgent "f"
  "$AQ" add --project game --slug plain --priority urgent "plain"
  "$AQ" move p running; "$AQ" move p done --status ok
  "$AQ" set p finished=2026-11-03T12:00:00Z
  "$AQ" move plain running
  f="$(item queued f)"; sed -i 's/^queued: .*/queued: 2026-11-03T08:00:00Z/' "$f"
  "$AQ" move f running; "$AQ" set f started=2026-11-03T12:10:00Z
  run "$AQ" stats --json --since 2000-01-01
  assert_success
  # one handoff of 10 min; plain has no after:, so it is not a handoff; the 2026-11 start is not in the last 24h
  assert_equal "$(jq -c '.chain.by_priority' <<<"$output")" '{"urgent":{"n":1,"p50":10,"p90":10}}'
  assert_equal "$(jq -c '.chain.h24' <<<"$output")" '{}'
  run "$AQ" stats --since 2000-01-01
  assert_output --partial "chain:   handoff p50/p90 min from the predecessor's finish to the start (n): urgent 10/10 (1); last 24h: none"
  # negative control: a start inside the last 24h lands in h24
  now=$(date +%s)   # one read, so the 10 min between the two stamps cannot straddle a minute
  "$AQ" set f started="$(date -u -d "@$((now - 3600))" +%FT%TZ)"
  "$AQ" set p finished="$(date -u -d "@$((now - 3600 - 600))" +%FT%TZ)"
  run "$AQ" stats --json --since 2000-01-01
  assert_equal "$(jq -c '.chain.h24' <<<"$output")" '{"urgent":{"n":1,"p50":10,"p90":10}}'
  # an item also gated by an event (ask, pr, nightly, rbw, hold) has no recorded ready time: left out
  "$AQ" set f tags="pr:o/r#5"
  run "$AQ" stats --json --since 2000-01-01
  assert_equal "$(jq -c '.chain.h24' <<<"$output")" '{}'
}

# ar-4436: a return to the queue clears `started`, so the restart read as the wait since the predecessor
# finished (a week, for an item that blocked on a login). It is ready again from its return, and the
# restart is no handoff: its first start is. Read as one, a land retry's 78m wait tripped chain-lag
# (2026-11-25). high, as that item was; chain-lag bounds urgent and high alike.
@test "stats chain: a restarted item's handoff is its first start, and its wait since the return is not one (ar-4436)" {
  "$AQ" add --project game --slug p --priority high "p"
  legacy f "after: p" --project game --priority high "f"
  "$AQ" move p running; "$AQ" move p done --status ok
  now=$(date +%s)
  "$AQ" set p finished="$(date -u -d "@$((now - 7200))" +%FT%TZ)"
  f="$(item queued f)"; sed -i "s/^queued: .*/queued: $(date -u -d "@$((now - 10000))" +%FT%TZ)/" "$f"
  first="$(date -u -d "@$((now - 6600))" +%FT%TZ)"
  "$AQ" move f running; "$AQ" set f started="$first"
  "$AQ" move f queued
  # the real requeue keeps the first start, once
  [ -n "$(sed -n 's/^requeued: //p' "$(item queued f)")" ]
  assert_equal "$(sed -n 's/^first_started: //p' "$(item queued f)")" "$first"
  # timed like that land retry: back 90m ago, restarted 12m ago
  back="$(date -u -d "@$((now - 5400))" +%FT%TZ)"
  "$AQ" move f running; "$AQ" set f started="$(date -u -d "@$((now - 720))" +%FT%TZ)"
  "$AQ" move f queued; "$AQ" move f running
  # a second requeue leaves the first start as it was
  assert_equal "$(sed -n 's/^first_started: //p' "$(item running f)")" "$first"
  sed -i "s/^requeued: .*/requeued: $back/" "$(item running f)"
  "$AQ" set f started="$(date -u -d "@$((now - 720))" +%FT%TZ)"
  run "$AQ" stats --json --since 2000-01-01
  assert_success
  # one handoff, the 10 min from p's finish to f's first start, not the 78 min since its return
  assert_equal "$(jq -c '.chain.h24' <<<"$output")" '{"high":{"n":1,"p50":10,"p90":10}}'
  assert_equal "$(jq -c '.wait_minutes_median' <<<"$output")" '78'
  # negative control: a restart with no first start kept (requeued before it was) is left out
  sed -i "/^first_started:/d" "$(item running f)"
  run "$AQ" stats --json --since 2000-01-01
  assert_equal "$(jq -c '.chain.h24' <<<"$output")" '{}'
}

# ar-617: the Queue table shows each item's wait, so list carries the same ready stats medians.
@test "list --json carries ready: queued, else its after: item's finish when later, none while that holds it" {
  "$AQ" add --project game --slug p "p"
  legacy f "after: p" --project game "f"
  "$AQ" add --project game --slug plain "plain"
  f="$(item queued f)"; sed -i 's/^queued: .*/queued: 2026-11-03T08:00:00Z/' "$f"
  f="$(item queued plain)"; sed -i 's/^queued: .*/queued: 2026-11-03T09:00:00Z/' "$f"
  run "$AQ" list --json --state all
  assert_success
  assert_equal "$(jq -r 'select(.slug == "plain") | .ready' <<<"$output")" 2026-11-03T09:00:00Z
  # f is held after p: it is not ready yet
  assert_equal "$(jq -r 'select(.slug == "f") | .ready // "none"' <<<"$output")" none
  "$AQ" move p running; "$AQ" move p done --status ok
  "$AQ" set p finished=2026-11-03T12:00:00Z
  run "$AQ" list --json --state all
  assert_equal "$(jq -r 'select(.slug == "f") | .ready' <<<"$output")" 2026-11-03T12:00:00Z
  run "$AQ" show f --json
  assert_equal "$(jq -r .ready <<<"$output")" 2026-11-03T12:00:00Z
  # a predecessor that finished before the item was queued leaves ready at queued
  "$AQ" set p finished=2026-11-03T07:00:00Z
  run "$AQ" list --json --state queued
  assert_equal "$(jq -r 'select(.slug == "f") | .ready' <<<"$output")" 2026-11-03T08:00:00Z
}

# ar-1089: fleet-bench ages the queued step from ready, so a time hold must not read as waiting.
@test "list --json ready: none while an at: hold is pending, the tag's time once it released, else queued" {
  export TZ=America/Los_Angeles AGENT_QUEUE_NOW=2026-11-20T12:00
  mkdir -p "$AGENT_QUEUE_DIR/queued"
  mk() { printf "slug: $1\nproject: game\npriority: high\nweight: light\nqueued: $2\ntags: $3\n---\n$1\n" > "$AGENT_QUEUE_DIR/queued/$4-$1.md"; }
  mk dated 2026-11-14T17:00:00Z at:2026-11-16T09:00 20261114
  mk daily_early 2026-11-10T08:00:00Z at:09:00 20261110
  mk daily_late 2026-11-10T20:00:00Z at:09:00 20261111
  mk after_queued 2026-11-19T20:00:00Z at:2026-11-19T09:00 20261119
  mk pending 2026-11-14T17:00:00Z at:2026-11-21T09:00 20261114b
  mk pending_daily 2026-11-14T17:00:00Z at:23:59 20261114c
  run "$AQ" list --json --state queued
  assert_success
  ready() { jq -r --arg s "$1" 'select(.slug == $s) | .ready // "none"' <<<"$output"; }
  # 09:00 PST is 17:00Z
  assert_equal "$(ready dated)" 2026-11-16T17:00:00Z
  assert_equal "$(ready daily_early)" 2026-11-10T17:00:00Z
  assert_equal "$(ready daily_late)" 2026-11-10T20:00:00Z
  assert_equal "$(ready after_queued)" 2026-11-19T20:00:00Z
  # NEGATIVE CONTROL: the same items while their hold is still pending have no ready
  assert_equal "$(ready pending)" none
  assert_equal "$(ready pending_daily)" none
  run "$AQ" show pending --json
  assert_equal "$(jq -r '.hold, (.ready // "none")' <<<"$output")" $'at:2026-11-21T09:00\nnone'
  # an item started by hand before its at: time was never made to wait for it: ready stops at started
  mkdir -p "$AGENT_QUEUE_DIR/running"
  printf 'slug: early\nproject: game\npriority: high\nweight: light\nqueued: 2026-11-14T17:00:00Z\nstarted: 2026-11-20T18:00:00Z\ntags: at:2026-11-21T09:00\n---\nearly\n' \
    > "$AGENT_QUEUE_DIR/running/20261114-early.md"
  run "$AQ" show early --json
  assert_equal "$(jq -r .ready <<<"$output")" 2026-11-20T18:00:00Z
}

# ar-5886: the flow is the chain record's (notes log --steps), one window per local day; the queue dirs are not replayed.
@test "stats flow: each local day is one notes log --steps window mapped to its keys; a day before the record is left out, an unreadable record fails" {
  export TZ=UTC
  cat > "$SANDBOX/bin/notes" <<'EOF'
#!/usr/bin/env bash
echo "notes $*" >> "$NOTES_FIXTURE/calls.log"
[ ! -e "$NOTES_FIXTURE/steps.fail" ] || { echo "notes: the record is locked" >&2; exit 2; }
case "$*" in
  "log --steps --from 2026-11-03 --to 2026-11-04 --json") jq -nc '{items_since: "2026-11-03T12:00:00Z", steps: [
    {step: "queued", in_24h: 2, dwell_n: 2, dwell_p50_min: 30, dwell_p90_min: 40},
    {step: "running", in_24h: 3, dwell_n: 1, dwell_p50_min: 60, dwell_p90_min: 60},
    {step: "waiting", in_24h: 1}, {step: "review", in_24h: 4},
    {step: "done", in_24h: 5, done_ok: 2, done_failed: 1, done_cancelled: 2, lead_n: 5, lead_p50_min: 90, lead_p90_min: 120}]}' ;;
  "log --steps --from "*) jq -nc '{items_since: "2026-11-03T12:00:00Z", steps: [{step: "done", in_24h: 0, done_ok: 0, done_failed: 0, done_cancelled: 0}]}' ;;
esac
EOF
  chmod +x "$SANDBOX/bin/notes"
  run "$AQ" stats --json --flow --since 2026-11-02
  assert_success
  assert_equal "$(jq -c '.flow["2026-11-03"] | [.queued, .started, .waiting, .review, .done, .ok, .failed, .cancelled]' <<<"$output")" '[2,3,1,4,5,2,1,2]'
  assert_equal "$(jq -c '.flow["2026-11-03"] | [.lead_minutes, .wait_minutes, .run_minutes]' <<<"$output")" \
    '[{"n":5,"p50":90,"p90":120},{"n":2,"p50":30,"p90":40},{"n":1,"p50":60,"p90":60}]'
  # 2026-11-02 ended before the record's first event, so it has no figures rather than zeros; today is the last day.
  assert_equal "$(jq -c '.flow | [has("2026-11-02"), (keys | first), (keys | last)]' <<<"$output")" "[false,\"2026-11-03\",\"$(date +%F)\"]"
  assert_called "notes log --steps --from 2026-11-03 --to 2026-11-04 --json"
  # NEGATIVE CONTROL: an unreadable record fails --flow and says so; stats without it never reads the record.
  touch "$NOTES_FIXTURE/steps.fail"
  run "$AQ" stats --json --flow --since 2026-11-02
  assert_failure
  assert_output --partial "notes log --steps could not be read for 2026-11-02"
  : > "$NOTES_FIXTURE/calls.log"
  run "$AQ" stats --json --since 2026-11-02
  assert_success
  [ "$(jq -c .flow <<<"$output")" = null ]
  assert_not_called "notes log --steps"
}

@test "stats counts the flow of the last 1, 6 and 24 hours: added by queued, started by started, done and failed by finished" {
  ago() { date -u -d "$1 ago" +%FT%TZ; }
  for spec in "a 3hours 30minutes ok" "b 10hours 5hours failed" "c 30hours 20hours ok"; do
    set -- $spec
    "$AQ" add --project game --slug "$1" "$1"
    "$AQ" move "$1" done --status "$4"
    "$AQ" set "$1" "finished=$(ago "$3")" "started=$(ago "$3")"
    f="$(ls "$AGENT_QUEUE_DIR"/done/*/*-"$1".md)"; sed -i "s/^queued: .*/queued: $(ago "$2")/" "$f"
  done
  "$AQ" add --project game --slug d "d"
  run "$AQ" stats --json --since 2000-01-01
  assert_success
  assert_equal "$(jq -c '.recent | [.done_1h, .done_6h, .done_24h, .added_1h, .added_6h, .added_24h]' <<<"$output")" '[1,2,3,1,2,3]'
  assert_equal "$(jq -c '.recent | [.failed_1h, .failed_6h, .failed_24h, .started_1h, .started_6h, .started_24h]' <<<"$output")" '[0,1,1,1,2,3]'
}

@test "stats shipped_today and checks_today count ok slugs since local midnight, once each, never the UTC day or a failed item" {
  export TZ=Etc/GMT+8 # west of UTC: last night's 23:59 local is already today in UTC
  today="$(date +%F)"
  at() { date -u -d "@$(date -d "$1" +%s)" +%FT%TZ; } # -u alone would read $1 as UTC
  # a: shipped twice (a repeat run) counts once; k: a check run twice counts once; b: yesterday
  # local; c: failed with a merge, the negative control, counts in neither.
  for spec in "a|$today 00:00:01|ok|abc123" "a|$today 00:00:03|ok|def456" "k|$today 00:00:04|ok|" \
    "k|$today 00:00:05|ok|" "b|$(date -d yesterday +%F) 23:59:59|ok|aaa111" "c|$today 00:00:02|failed|bbb222"; do
    IFS='|' read -r slug when status sha <<<"$spec"
    "$AQ" add --repeat --project game --slug "$slug" "$slug"
    "$AQ" move "$slug" done --status "$status"
    "$AQ" set "$slug" "finished=$(at "$when")" "started=$(at "$when")" "merged=$sha" ${sha:+"pr=o/r#1"}
  done
  run "$AQ" stats --json --since 2000-01-01
  assert_success
  assert_equal "$(jq -c '.recent | [.shipped_today, .checks_today]' <<<"$output")" '[1,1]'
}

@test "backfill-outcome stamps done items of the last N days by the close rule, --dry-run writes nothing, and a set on a done item stamps again (ar-5433)" {
  export DISPATCH_KINDS="$REPO_ROOT/.config/fleet-dispatch/kinds.json"
  for s in a k v z; do "$AQ" add --project game --slug "$s" "$s"; done
  "$AQ" set k type=check
  "$AQ" set v type=fix tags=verify
  for s in a k v z; do "$AQ" move "$s" done --status ok; done
  # a fix with no PR missed; a clean check and a verify (a proof, whatever its kind) say nothing of the model
  assert_equal "$(for s in a k v; do field "$(done_item "$s")" outcome; done | paste -sd' ')" 'no-pr unrated unrated'
  # closed before the stamp existed; z closed outside the window
  for s in a k v z; do sed -i '/^outcome: /d' "$(done_item "$s")"; done
  mkdir -p "$AGENT_QUEUE_DIR/done/2000-01-01"; mv "$(done_item z)" "$AGENT_QUEUE_DIR/done/2000-01-01/"
  run "$AQ" backfill-outcome --dry-run
  assert_success
  assert_line 'a: no-pr'
  assert_line 'k: unrated'
  assert_line 'v: unrated'
  assert_line --partial 'would stamp 3 of 3 done items since'
  assert_equal "$(field "$(done_item a)" outcome)" ''
  run "$AQ" backfill-outcome
  assert_success
  assert_line --partial 'stamped 3 of 3 done items since'
  assert_equal "$(for s in a k v; do field "$(done_item "$s")" outcome; done | paste -sd' ')" 'no-pr unrated unrated'
  assert_equal "$(field "$(done_item z)" outcome)" ''
  run "$AQ" backfill-outcome
  assert_line --partial 'stamped 0 of 3'
  run "$AQ" backfill-outcome --days 100000
  assert_line --partial 'stamped 1 of 4'
  # a PR recorded after the close (agent-land's partial path) makes it landed
  "$AQ" set a pr=o/r#9 merged=0123456789abcdef0123456789abcdef01234567
  assert_equal "$(field "$(done_item a)" outcome)" landed
  # An outcome the rule no longer gives goes. NEGATIVE CONTROL: tab-split, the empty outcome collapsed
  # and the slug was written as k's outcome.
  sed -i '/^status: /d' "$(done_item k)"
  run "$AQ" backfill-outcome --dry-run
  assert_line 'k: no outcome'
  "$AQ" backfill-outcome
  assert_equal "$(grep -c '^outcome:' "$(done_item k)")" 0
  run "$AQ" backfill-outcome --days x
  assert_failure
}

@test "a slug is matched exactly, never as the tail of a longer one" {
  "$AQ" add --project game --slug x-first "x"
  "$AQ" add --project game --slug second --after first-missing "y" 2>/dev/null || true
  run "$AQ" add --project game --slug second --after first "y"
  assert_failure; assert_output --partial "no item has that slug"
  run "$AQ" cancel first
  assert_failure
  "$AQ" add --project game --slug first "f"
  run "$AQ" bump first urgent
  assert_success
  [ "$(field "$(item queued x-first)" priority)" = high ]
}

@test "a slow read works from a snapshot, so a writer goes in while it still derives holds (ar-2427)" {
  # The read stalls in its first rbw call, a hold it derives after reading the files: a fake rbw that
  # says it is in on one fifo and waits for the go on another. Events, not timing.
  mkfifo "$SANDBOX/rbw.in" "$SANDBOX/rbw.go"
  printf '#!/usr/bin/env bash\nif [ "$1" = unlocked ] && [ ! -e "%s/rbw.stalled" ]; then\n  : > "%s/rbw.stalled"; echo in > "%s/rbw.in"; read -r _ < "%s/rbw.go"\nfi\nexit 0\n' \
    "$SANDBOX" "$SANDBOX" "$SANDBOX" "$SANDBOX" > "$SANDBOX/rbw-fake"
  chmod +x "$SANDBOX/rbw-fake"
  export AGENT_QUEUE_RBW="$SANDBOX/rbw-fake"
  legacy held "tags: rbw:trading/key" --project game "deploy the key" >/dev/null
  "$AQ" list --json > "$SANDBOX/read.out" 3>&- &
  READER=$!
  # Opened read-write, a fifo never blocks the open: the read's timeout and the go are the only waits,
  # so a reader that never stalls, or a fake already killed, fails the test instead of hanging it.
  read -t 10 -r _ <> "$SANDBOX/rbw.in"
  # The reader is mid-derive. A writer must not wait on it (timeout: the guard, under the 10s give-up).
  run timeout 5 "$AQ" add --project game --slug later "added while the read runs"
  assert_success
  echo go 1<> "$SANDBOX/rbw.go"
  wait "$READER"
  # The read answers from what it read before the write, hold included.
  [ "$(jq -sr 'map(.slug) | join(",")' "$SANDBOX/read.out")" = held ]
  [ "$(jq -r .hold "$SANDBOX/read.out")" = "rbw:trading/key (not in rbw yet)" ]
  run "$AQ" list --json
  [ "$(jq -sr 'map(.slug) | sort | join(",")' <<<"$output")" = held,later ]
}

@test "a waiting writer holds the gate, so overlapping reads cannot starve it" {
  "$AQ" add --project game "one item" >/dev/null
  # A read already in holds .lock shared; a writer arrives and waits on it.
  exec 7> "$AGENT_QUEUE_DIR/.lock"
  flock -s 7
  "$AQ" add --project game "two item" >/dev/null 2>&1 &
  WRITER=$!   # teardown frees it if an assert fails first
  # No event says another process took a flock, so sample it: one bounded loop, 50ms cadence.
  local i
  for i in $(seq 100); do flock -n "$AGENT_QUEUE_DIR/.gate" true || break; sleep 0.05; done
  run flock -n "$AGENT_QUEUE_DIR/.gate" true
  assert_failure
  # A new read queues behind the waiting writer instead of joining the shared hold.
  run timeout 1 "$AQ" list --json
  [ "$status" -eq 124 ]
  flock -u 7; exec 7>&-
  wait "$WRITER" || { cat "$SANDBOX/add.out"; timeout 1 cat <&6; false; }
  run "$AQ" list --json
  assert_success
  [ "$(jq -sr 'map(.slug) | sort | join(",")' <<<"$output")" = one-item,two-item ]
  # Once in, a taker drops the gate: nothing holds it after the writer is done.
  run flock -n "$AGENT_QUEUE_DIR/.gate" true
  assert_success
}

@test "a read waits for a writer, so a list never misses an item mid-move" {
  "$AQ" add --project game "one item" >/dev/null
  # Hold the writers' lock; a read must block on it, not read a half-moved store.
  exec 9> "$AGENT_QUEUE_DIR/.lock"
  flock 9
  run timeout 1 "$AQ" list --json
  [ "$status" -eq 124 ]
  flock -u 9
  run "$AQ" list --json
  assert_success
  [ "$(jq -r .slug <<<"$output")" = one-item ]
  # A store that does not exist yet reads as empty and is not created by the read.
  rm -rf "$AGENT_QUEUE_DIR"
  run "$AQ" list
  assert_success
  [ ! -e "$AGENT_QUEUE_DIR" ]
}

@test "add files a repo with an owner under its owner, and set refuses the repo name" {
  run "$AQ" add --project tools --slug tool "x"
  assert_success
  [ "$(field "$(item queued tool)" project)" = cockpit ]
  run "$AQ" set tool project=tools
  assert_failure; assert_output --partial "unknown project: tools"
}

@test "add credits the sheet the item's row is on when it shares the checkout" {
  "$AQ" add --project game --from board:level:lv-3 --slug from-row "x"
  [ "$(field "$(item queued from-row)" project)" = level ]
  "$AQ" add --project tools --from board:cockpit:c-1 --slug from-owner-row "x"
  [ "$(field "$(item queued from-owner-row)" project)" = cockpit ]
  # Negative control: a row on a project in another checkout leaves the item where it was filed.
  "$AQ" add --project game --from board:app:a-1 --slug other-checkout "x"
  [ "$(field "$(item queued other-checkout)" project)" = game ]
}

@test "add --plan credits the sheet whose row code the plan's epic: line carries" {
  P="$SANDBOX/epic.md"
  printf '%s\n' '# Arena' '' 'epic: ar-12' '' '## Phases' '' '- [ ] P1 one' > "$P"
  run "$AQ" add --plan "$P" --project game --slug ep
  assert_success
  [ "$(field "$(item queued ep-p1)" project)" = arena ]
  printf '%s\n' 'epic: el-4' '## Phases' '- [ ] P1 one' > "$SANDBOX/far.md"
  "$AQ" add --plan "$SANDBOX/far.md" --project game --slug far
  [ "$(field "$(item queued far-p1)" project)" = game ]
  printf '%s\n' '## Phases' '- [ ] P1 one' > "$SANDBOX/none.md"
  "$AQ" add --plan "$SANDBOX/none.md" --project game --slug none
  [ "$(field "$(item queued none-p1)" project)" = game ]
}

@test "attribute credits the game that owns the most changed files and records every one touched" {
  "$AQ" add --project game --slug pr-a "x"
  run "$AQ" attribute pr-a <<<$'Assets/Arena/A.cs\nAssets/Arena/B.cs\nAssets/Level/L.cs\nAssets/Shared/S.cs'
  assert_success; assert_output "credited to arena (touches arena level)"
  f="$(item queued pr-a)"
  [ "$(field "$f" project)" = arena ]
  [ "$(field "$f" touches)" = "arena level" ]
  # A game's item stays in its repo's candidates: its own game's files can move it again.
  run "$AQ" attribute pr-a <<<'Assets/Level/L.cs'
  assert_output "credited to level (touches level)"
}

@test "attribute leaves the project on shared files, a tie, a prefix lookalike or a repo with no games" {
  "$AQ" add --project game --slug shared "x"
  run "$AQ" attribute shared <<<$'Assets/Shared/S.cs\nAssets/LevelEditor/E.cs\nProjectSettings/x.asset'
  assert_success; assert_output ''
  f="$(item queued shared)"
  [ "$(field "$f" project)" = game ]
  [ -z "$(field "$f" touches)" ]
  run "$AQ" attribute shared <<<$'Assets/Arena/A.cs\nAssets/Level/L.cs'
  assert_output "touches arena level"
  [ "$(field "$f" project)" = game ]
  "$AQ" add --project app --slug app-pr "y"
  run "$AQ" attribute app-pr <<<'Assets/Level/L.cs'
  assert_success; assert_output ''
  [ "$(field "$(item queued app-pr)" project)" = app ]
  run "$AQ" attribute nope </dev/null
  assert_failure; assert_output --partial "no item: nope"
}

@test "credit-of prints what attribute would record and writes nothing" {
  run "$AQ" credit-of game <<<$'Assets/Arena/A.cs\nAssets/Arena/B.cs\nAssets/Level/L.cs'
  assert_success; assert_output $'arena\tarena level'
  run "$AQ" credit-of game <<<$'Assets/Arena/A.cs\nAssets/Level/L.cs'
  assert_output $'\tarena level'
  run "$AQ" credit-of game <<<'Assets/Shared/S.cs'
  assert_success; assert_output ''
  # outside every tracker path, a directory named after the app is the app's
  run "$AQ" credit-of game <<<$'store/arena/listing.json\nstore/arena/art.png\nAssets/Level/L.cs\ndocs/x/arena.md'
  assert_output $'arena\tarena level'
  [ ! -e "$AGENT_QUEUE_DIR" ]
}

@test "a 1b sub-phase takes no place: items keep their phase numbers, and a 1b is read by its label" {
  plan_fixture
  run "$AQ" add --plan "$SANDBOX/my-plan.md" --project game --dry-run
  assert_line --regexp '^would queue my-plan-p6	phases 6	after my-plan-p4$'
  # Someone adds a 1b under the landed phase 1 after the items were queued, and phase 5 lands. By
  # position 5 would now be "4. Fourth" and 6 would be "5. Fifth", ticked: p6 would close, never worked.
  sed -i 's/^- \[x\] 1\. Landed thing: details/&\n- [x] 1b. Follow-up of phase 1 (#7)/; s/^- \[ \] 5\. Fifth/- [x] 5. Fifth/' "$SANDBOX/my-plan.md"
  # NEGATIVE CONTROL: by position this list would be [1,2,3,4,5,6,7] and p6 would read ticked.
  source "$BATS_TEST_DIRNAME/../../../.local/lib/plan-phases.sh"
  [ "$(plan_phase_list "$SANDBOX/my-plan.md" | jq -c 'map(.n)')" = '[1,"1b",2,3,4,5,6]' ]
  # An open 1b is no queue item (no integer for `phases:`): it is named on stderr and skipped, and
  # phase 2 keeps its number and its place in the chain.
  printf '## Phases\n\n- [x] 1. One (#1)\n- [ ] 1b. Follow-up\n- [ ] 2. Two\n' > "$SANDBOX/sub.md"
  run "$AQ" add --plan "$SANDBOX/sub.md" --project game --slug sub --dry-run
  assert_success
  assert_output --partial "skipped open sub-phase(s) 1b"
  assert_line --regexp '^would queue sub-p2	phases 2	after -$'
  refute_output --partial "sub-p1b"
  # A `P3a` / `P3b` label is a sub-phase too (ar-4970): by position the open P3b was 4, the same as
  # the P4 after it, and the add refused the whole plan with "two phases carry the same number".
  # NEGATIVE CONTROL: before the fix this list read [1,2,3,4,4] and the add below failed.
  printf '## Phases\n\n- [x] P1 One (#1)\n- [ ] P2 Two\n- [x] P3a Three A (#2)\n- [ ] P3b Three B\n- [ ] P4 Four\n' > "$SANDBOX/letter.md"
  [ "$(plan_phase_list "$SANDBOX/letter.md" | jq -c 'map(.n)')" = '[1,2,"3a","3b",4]' ]
  run "$AQ" add --plan "$SANDBOX/letter.md" --project game --slug letter --dry-run
  assert_success
  assert_output --partial "skipped open sub-phase(s) 3b"
  assert_line --regexp '^would queue letter-p2	phases 2	after -$'
  assert_line --regexp '^would queue letter-p4	phases 4	after letter-p2$'
  # A stub's phase N is the line numbered N, not the Nth line.
  printf 'Phase 2 of %s/my-plan.md\n' "$SANDBOX" > "$SANDBOX/stub.md"
  [ "$(plan_session_phases "$SANDBOX/stub.md" | jq -c 'map(.name)')" = '["2. Second thing: details"]' ]
  # Names that only look like a label are phases with a place: `P2P sync`, `3D models`, `2D. Layout`.
  printf '## Phases\n\n- [ ] P2P sync\n- [ ] 3D models\n- [ ] 2D. Layout\n' > "$SANDBOX/look.md"
  [ "$(plan_phase_list "$SANDBOX/look.md" | jq -c 'map(.n)')" = '[1,2,3]' ]
}

# A phase session finds work its plan needs and adds it as a phase line (planning.md, Found work:): the add
# again keeps what is filed, files the new line once and gates the phase below it on that line's row.
@test "add --plan on a filed chain, from a dispatched phase's own session: the new phase line is held on the row it takes, and the later phase's row waits on it (ar-6672)" {
  story_notes
  echo 20 > "$NOTES_FIXTURE/story.seq"
  P="$SANDBOX/mid.md"
  printf '# M\n\n## Phases\n\n- [x] P1 one (#1)\n- [ ] P2 two\n- [ ] P4 fix what P2 found, takes lv-50 (after 2; needs what P2 found)\n- [ ] P3 three\n' > "$P"
  "$AQ" add --running --project level --row lv-5 --slug mid-p2 "Phase 2 of the plan $P: two." >/dev/null
  "$AQ" set mid-p2 "plan=$P" phases=2 origin=run >/dev/null
  board() {
    jq -n --arg p "$P" '{rows: ([{project: "level", lane: "agent", id: "lv-9", state: "open", tags: ["after/lv-5"],
      details: ["Phase 3 of the plan \($p): three."]}, {project: "level", profile: "bnb", lane: "agent", id: "lv-50", state: "open", tags: [], details: ["the blocker"]}] + $ARGS.positional), done: []}' \
      --jsonargs "$@" > "$NOTES_FIXTURE/board.json"
  }
  board
  AGENT_QUEUE_ITEM=mid-p2 run "$AQ" add --plan "$P" --project level --priority normal --dry-run
  assert_success
  assert_line --partial 'would queue mid-p4	phases 4	after mid-p2	takes lv-50'
  assert_line 'would gate row lv-9 (mid-p3) on after/<row of mid-p4>'
  : > "$NOTES_FIXTURE/calls.log"
  AGENT_QUEUE_ITEM=mid-p2 run "$AQ" add --plan "$P" --project level --priority normal
  assert_success
  assert_output --partial "kept mid-p2, this session's own item"
  # The new phase takes the open row lv-50, so it is held there, waiting on P2's row: no stand-in row beside it.
  assert_output --partial "held mid-p4 -> level:lv-50 (#after/lv-5)"
  assert_output --partial "kept mid-p3 on its board row lv-9"
  assert_line 'gated row lv-9 (mid-p3) on after/lv-50'
  # lv-9 has no profile, so the tag call carries none (a tab-split read once shifted the lane into it).
  run grep -x 'notes ptask level --agent tag --add after/lv-50 lv-9' "$NOTES_FIXTURE/calls.log"
  assert_success
  # No row: not for the new phase, the plan, or the phases already filed.
  run grep -c ' add ' "$NOTES_FIXTURE/calls.log"
  assert_output 0
  # Run again with lv-50 held on the board: it files nothing twice (the taken row keeps its own brief, so
  # the rerun puts the same gate on it again, which changes nothing).
  board "$(jq -nc '{project: "level", profile: "bnb", lane: "agent", id: "lv-50", state: "open", tags: ["after/lv-5"], details: ["the blocker"]}')"
  : > "$NOTES_FIXTURE/calls.log"
  AGENT_QUEUE_ITEM=mid-p2 run "$AQ" add --plan "$P" --project level --priority normal
  run grep -c ' add ' "$NOTES_FIXTURE/calls.log"
  assert_output 0
}

@test "no writer leaves a queued item with a pending hold: a gated add, --plan, a set of tags= or after= and a move back to queued all wait on the row" {
  story_notes; gate_rbw
  export AGENT_HOLD_DIR="$SANDBOX/holds"
  echo 1 > "$NOTES_FIXTURE/story.seq"
  # A session's add on a missing rbw item files its row with the gate and queues nothing.
  : > "$NOTES_FIXTURE/calls.log"
  CLAUDE_CODE_SESSION_ID=s-1 run "$AQ" add --project level --priority low --tags rbw:infra/missing --slug key "chore(deploy): the key"
  assert_failure 5
  assert_output --partial "held key -> level:lv-1 (#rbw/infra/missing)"
  assert_called "#rbw/infra/missing"
  [ -z "$(ls "$AGENT_QUEUE_DIR"/queued/*-key.md 2>/dev/null)" ] || fail "a gated add wrote an item"
  no_held
  "$AQ" add --project level --slug base "feat(menu): base" >/dev/null
  run "$AQ" add --project level --after base --slug next "feat(menu): next"
  assert_failure 5
  no_held
  printf '# P\n\n## Phases\n\n- [ ] one\n- [ ] two\n- [ ] three\n' > "$SANDBOX/inv.md"
  run "$AQ" add --plan "$SANDBOX/inv.md" --project level
  assert_success
  no_held
  # Its tails wait on their rows, so the same add again refuses rather than file them twice. Negative
  # control: a row naming the plan with no gate (an un-started return) holds no phase, so the add files them.
  printf '{"rows":[{"project":"level","id":"lv-8","state":"open","tags":["after/lv-7"],"details":["Phase 2 of the plan %s: two."]},{"project":"level","id":"lv-9","state":"open","tags":["after/lv-8"],"details":["Phase 3 of the plan %s: three."]}],"done":[]}\n' "$SANDBOX/inv.md" "$SANDBOX/inv.md" > "$NOTES_FIXTURE/board.json"
  run "$AQ" add --plan "$SANDBOX/inv.md" --project level
  assert_failure; assert_output --partial "already queued or filed: inv-p1, rows lv-8 lv-9"
  sed -i 's/"after\/lv-8"/"size\/s"/' "$NOTES_FIXTURE/board.json"
  run "$AQ" add --plan "$SANDBOX/inv.md" --project level
  assert_success; assert_output --partial "held inv-p3 -> "
  rm "$NOTES_FIXTURE/board.json"
  # A set that gives a queued item a gate returns it to its row; one with no row is refused unwritten.
  "$AQ" add --project level --slug other "feat(menu): other" >/dev/null
  : > "$NOTES_FIXTURE/calls.log"
  run "$AQ" set other "tags=rbw:infra/missing"
  assert_success
  assert_called "--add rbw/infra/missing"
  [ -z "$(item queued other 2>/dev/null)" ]
  no_held
  "$AQ" add --project level --slug last "feat(menu): last" >/dev/null
  run "$AQ" set last after=base
  assert_success
  [ -z "$(item queued last 2>/dev/null)" ]
  no_held
  "$AQ" add --project game --slug bare "bare" >/dev/null
  run "$AQ" set bare "tags=rbw:infra/missing"
  assert_failure; assert_output --partial "bare has no board row to wait on its gate"
  [ -z "$(field "$(item queued bare)" tags)" ]
  no_held
  # A move back to queued (reap's requeue of a gone session) of an item that now waits sends it to its
  # row with the gate; one with no row is refused and stays where it was.
  "$AQ" add --project level --slug mv "feat(menu): moved" >/dev/null
  "$AQ" move mv running >/dev/null
  "$AQ" set mv "tags=rbw:infra/missing" >/dev/null
  : > "$NOTES_FIXTURE/calls.log"
  run "$AQ" move mv queued --if running
  assert_success
  assert_called "--add rbw/infra/missing"
  [ -z "$(item queued mv 2>/dev/null)" ] && [ -z "$(item running mv 2>/dev/null)" ]
  no_held
  "$AQ" move bare running >/dev/null
  "$AQ" set bare "tags=rbw:infra/missing" >/dev/null
  run "$AQ" move bare queued
  assert_failure; assert_output --partial "give it a board row"
  [ -n "$(item running bare)" ]
  no_held
  # Negative control: a legacy item written past the writers is what no_held catches.
  legacy old "tags: rbw:infra/missing" --project game "old"
  run no_held
  assert_failure; assert_output --partial "old: "
}

@test "a canary item files no story row, and --from takes only the known origins, research:<facet> among them" {
  story_notes
  run "$AQ" add --project level --from canary --tags canary --slug c1 "check(canary): greet 2026w45"
  assert_success
  refute_output --partial 'story'
  run grep -c ' ptask ' "$NOTES_FIXTURE/calls.log"
  assert_output 0
  [ "$(field "$(item queued c1)" from)" = canary ]
  run "$AQ" add --project game --from research:dotfiles-hooks --slug r1 "research(dotfiles-hooks): look"
  assert_success
  [ "$(field "$(item queued r1)" from)" = research:dotfiles-hooks ]
  run "$AQ" add --project game --from robot --slug c2 "x"
  assert_failure
  assert_output --partial 'human, session, shepherd, canary, trainee, research:<facet>, auto:<filer>, item:<slug>, ask:<id> or board'
  run "$AQ" add --project game --from research: --slug c3 "x"
  assert_failure
}

@test "add files a started story row under the item's epic and links it as row:" {
  story_notes
  run "$AQ" add --project game --epic lv-3 --priority low --slug menus "feat(menu): live main menus #night"
  assert_success
  assert_line "story lv-9 on the level agent board, under lv-3"
  run grep '^notes --profile' "$NOTES_FIXTURE/calls.log"
  assert_line --index 0 'notes --profile bnb ptask level --agent propose -- feat(menu): live main menus'
  assert_line --index 1 'notes --profile bnb ptask level --agent add -- feat(menu): live main menus #low #of/lv-3'
  assert_line --index 2 'notes --profile bnb ptask level --agent start lv-9'
  f="$(item queued menus)"
  [ "$(field "$f" project)" = level ]
  [ "$(field "$f" row)" = level:lv-9 ]
  [ "$(field "$f" lane)" = agent ]
  [ "$(field "$f" profile)" = bnb ]
  [ "$(jq -r .row <<<"$("$AQ" show menus --json)")" = level:lv-9 ]
}

@test "list joins the item's board row: its points and size band, in --json and as an m/5 column" {
  story_notes
  "$AQ" add --project game --epic lv-3 --slug menus "feat(menu): live main menus" >/dev/null
  "$AQ" add --project game --slug bare --from human "chore(x): no row of its own" >/dev/null
  # The row the item works scores 5 points, band m; the other item's row is unscored.
  echo '{"rows":[{"project":"level","id":"lv-9","points":5,"size":"m"}],"done":[]}' > "$NOTES_FIXTURE/board.json"
  run "$AQ" list --json --points
  assert_success
  [ "$(jq -r 'select(.slug == "menus") | "\(.size)/\(.points)"' <<<"$output")" = m/5 ]
  run "$AQ" list
  assert_line --regexp '^queued	.*	menus	.*	m/5$'
  # NEGATIVE CONTROLS: --json without --points never reads the board; with no board feed the list is still the queue.
  run "$AQ" list --json
  assert_success
  [ "$(jq -r 'select(.slug == "menus") | .points // "none"' <<<"$output")" = none ]
  rm "$NOTES_FIXTURE/board.json"
  run "$AQ" list --json --points
  assert_success
  [ "$(jq -r 'select(.slug == "menus") | .points // "none"' <<<"$output")" = none ]
  run "$AQ" list
  assert_line --regexp '^queued	.*	menus	.*	-$'
}

@test "add files the story row with no #size/: the nightly --backlog --size pass scores it" {
  story_notes
  run "$AQ" add --project game --epic lv-3 --slug light --weight light "feat(menu): a light one"
  assert_success
  run "$AQ" add --project game --epic lv-3 --slug heavy --weight heavy "feat(menu): a heavy one"
  assert_success
  run grep -c '#size/' "$NOTES_FIXTURE/calls.log"
  assert_output 0
}

# The row's section follows the item (Now while it runs, Next up once requeued), so every move to
# running marks the row and a move back to queued unmarks it; waiting keeps the mark, and an item
# with no row writes nothing (the negative control).
@test "a move to running marks the item's row run, back to queued starts it again, waiting leaves it" {
  story_notes
  "$AQ" add --project game --epic lv-3 --slug menus "feat(menu): live main menus" >/dev/null
  : > "$NOTES_FIXTURE/calls.log"
  "$AQ" move menus running >/dev/null
  "$AQ" move menus waiting >/dev/null
  "$AQ" move menus queued >/dev/null
  run grep ' ptask ' "$NOTES_FIXTURE/calls.log"
  assert_output 'notes --profile bnb ptask level --agent run lv-9
notes --profile bnb ptask level --agent start lv-9'
  # Added already running, its story row is marked as soon as it is filed.
  : > "$NOTES_FIXTURE/calls.log"
  "$AQ" add --project game --epic lv-3 --running --slug live "feat(menu): live now" >/dev/null
  run grep -c ' ptask level --agent run lv-9$' "$NOTES_FIXTURE/calls.log"
  assert_output 1
  # A row the write cannot reach warns, and the move stands.
  touch "$NOTES_FIXTURE/run.rc"
  "$AQ" move live queued >/dev/null
  run "$AQ" move live running
  assert_success
  assert_output --partial 'not marked run'
  [ -n "$(item running live)" ]
  # No row, no write.
  "$AQ" add --project game --from canary --slug norow "check(canary): x" >/dev/null
  : > "$NOTES_FIXTURE/calls.log"
  "$AQ" move norow running >/dev/null
  run grep -c ' ptask ' "$NOTES_FIXTURE/calls.log"
  assert_output 0
}

# tr-71 and tr-129: added by hand with --from board:, their rows were never marked, so the merge left
# them open (merged_open_rows).
@test "an item promoted from a board row (from: board:, no row:) marks that row run like a row: item" {
  story_notes
  "$AQ" add --project game --from board:level:lv-4 --slug promoted "fix(menu): promoted" >/dev/null
  [ -z "$(field "$(item queued promoted)" row)" ] || fail "the fixture needs an item with no row: line"
  "$AQ" set promoted profile=bnb lane=agent >/dev/null
  : > "$NOTES_FIXTURE/calls.log"
  "$AQ" move promoted running >/dev/null
  "$AQ" move promoted queued >/dev/null
  run grep ' ptask ' "$NOTES_FIXTURE/calls.log"
  assert_output 'notes --profile bnb ptask level --agent run lv-4
notes --profile bnb ptask level --agent start lv-4'
}

# ar-5938: `notes ptask move --project` calls rehome; the row keeps its id, so the item's row: followed
# it to the new board, and nothing is un-started or re-marked (the row carried its started mark).
@test "rehome re-points every active item working the row id to the new board, and touches no other" {
  story_notes
  "$AQ" add --project game --epic lv-3 --slug mover "feat(menu): mover" >/dev/null
  "$AQ" add --project game --epic lv-3 --slug bystander "feat(menu): bystander" >/dev/null
  "$AQ" set bystander row=level:lv-5 >/dev/null
  [ "$(field "$(item queued mover)" row)" = level:lv-9 ]
  : > "$NOTES_FIXTURE/calls.log"
  run "$AQ" rehome lv-9 --from level --board arena --profile work --lane human
  assert_success; assert_output --partial "mover: row arena:lv-9"
  f="$(item queued mover)"
  [ "$(field "$f" row)" = arena:lv-9 ]
  [ "$(field "$f" profile)" = work ]
  [ "$(field "$f" lane)" = human ]
  [ "$(field "$(item queued bystander)" row)" = level:lv-5 ]
  run grep -c ' ptask ' "$NOTES_FIXTURE/calls.log"
  assert_output 0
  # Run again, or with no item on the row: nothing to do, and no error.
  run "$AQ" rehome lv-9 --from level --board arena
  assert_success; assert_output ""
  run "$AQ" rehome lv-77 --from level --board arena
  assert_success; assert_output ""
  # An item on another board that carries the same id is not the moved row's: left alone.
  run "$AQ" rehome lv-5 --from arena --board trader
  assert_success; assert_output ""
  [ "$(field "$(item queued bystander)" row)" = level:lv-5 ]
  # A started item re-points the same way.
  "$AQ" move mover running >/dev/null
  run "$AQ" rehome lv-9 --from arena --board level
  assert_success; assert_output --partial "mover: row level:lv-9"
  [ "$(field "$(item running mover)" row)" = level:lv-9 ]
  # A board-promoted item (no row:, only from: board:) follows its row, from: included.
  "$AQ" add --project game --from board:level:lv-4 --slug promoted "fix(menu): promoted" >/dev/null
  run "$AQ" rehome lv-4 --from level --board arena
  assert_success; assert_output --partial "promoted: row arena:lv-4"
  [ "$(field "$(item queued promoted)" row)" = arena:lv-4 ]
  [ "$(field "$(item queued promoted)" from)" = board:arena:lv-4 ]
  # Refusals.
  run "$AQ" rehome lv-9 --board arena
  assert_failure; assert_output --partial "needs --from"
  run "$AQ" rehome nope --from level --board arena
  assert_failure; assert_output --partial "usage: agent-queue rehome"
  run "$AQ" rehome lv-9 --from level --board arena --lane both
  assert_failure; assert_output --partial "agent or human"
}

# ar-6517: store-sync's board driver renumbered this host's row on a clash; its one item follows to the
# new id, the other host's item keeps the old id, and nothing on the board is un-started.
@test "rehome --to --slug moves one item to the row's new id and leaves the other on the old id" {
  story_notes
  "$AQ" add --project game --epic lv-3 --slug ours "feat(menu): ours" >/dev/null
  "$AQ" add --project game --epic lv-3 --slug theirs "feat(menu): theirs" >/dev/null
  "$AQ" set theirs row=level:lv-9 >/dev/null
  "$AQ" move ours running >/dev/null
  : > "$NOTES_FIXTURE/calls.log"
  run "$AQ" rehome lv-9 --from level --board level --to lv-12 --slug ours
  assert_success; assert_output "ours: row level:lv-12"
  [ "$(field "$(item running ours)" row)" = level:lv-12 ]
  [ "$(field "$(item queued theirs)" row)" = level:lv-9 ]
  run grep -c ' ptask ' "$NOTES_FIXTURE/calls.log"
  assert_output 0
  run "$AQ" rehome lv-9 --from level --board level --to lv-12
  assert_failure; assert_output --partial "needs a row id and --slug"
  run "$AQ" rehome lv-9 --from level --board level --to nope --slug ours
  assert_failure; assert_output --partial "needs a row id and --slug"
  run "$AQ" rehome lv-12 --from level --board level --to lv-12 --slug ours
  assert_failure; assert_output --partial "needs a row id and --slug"
  run "$AQ" rehome lv-12 --from level --board arena --slug ours
  assert_failure; assert_output --partial "--slug goes with --to"
}

# ar-1597: an item re-pointed with set row= left its first row started with no item, which read as
# board_orphan_started until the orphan pass.
@test "set row= or from=board: un-starts the row the item leaves and marks the one it works now" {
  story_notes
  "$AQ" add --project game --epic lv-3 --slug repoint "feat(menu): repoint" >/dev/null
  [ "$(field "$(item queued repoint)" row)" = level:lv-9 ]
  : > "$NOTES_FIXTURE/calls.log"
  run "$AQ" set repoint row=level:lv-2
  assert_success; assert_output --partial "board row lv-9 on level un-started"
  run grep ' ptask ' "$NOTES_FIXTURE/calls.log"
  assert_output 'notes --profile bnb ptask level --agent unstart lv-9
notes --profile bnb ptask level --agent start lv-2'
  # The same row again writes nothing.
  : > "$NOTES_FIXTURE/calls.log"
  "$AQ" set repoint row=level:lv-2 >/dev/null
  run grep -c ' ptask ' "$NOTES_FIXTURE/calls.log"
  assert_output 0
  # The left row is un-started on the profile and lane it was on, even when the set moves both.
  "$AQ" move repoint running >/dev/null
  : > "$NOTES_FIXTURE/calls.log"
  "$AQ" set repoint row=level:lv-8 profile=work lane=human >/dev/null
  run grep ' ptask ' "$NOTES_FIXTURE/calls.log"
  assert_output 'notes --profile bnb ptask level --agent unstart lv-2
notes --profile work ptask level run lv-8'
  # A failed un-start warns with the command; the set stands and succeeds.
  printf '#!/usr/bin/env bash\n[[ " $* " != *" unstart "* ]]\n' > "$SANDBOX/bin/notes"
  run "$AQ" set repoint row=level:lv-1
  assert_success; assert_output --partial "left board row lv-8 on level, not un-started"
  [ "$(field "$(item running repoint)" row)" = level:lv-1 ]
  story_notes
  # A board-promoted item re-pointed by from= leaves its row the same way.
  "$AQ" add --project game --from board:level:lv-4 --slug promoted "fix(menu): promoted" >/dev/null
  : > "$NOTES_FIXTURE/calls.log"
  "$AQ" set promoted from=board:level:lv-6 >/dev/null
  run grep -c 'ptask level --agent unstart lv-4$' "$NOTES_FIXTURE/calls.log"
  assert_output 1
  # A row another active item works stays started.
  "$AQ" add --project game --from board:level:lv-5 --slug holder "fix(menu): holder" >/dev/null
  "$AQ" set promoted from=board:level:lv-5 >/dev/null
  : > "$NOTES_FIXTURE/calls.log"
  "$AQ" set promoted from=board:level:lv-7 >/dev/null
  run grep -c ' unstart ' "$NOTES_FIXTURE/calls.log"
  assert_output 0
  # A done item's rows are its close's business.
  "$AQ" move promoted done --status failed >/dev/null
  : > "$NOTES_FIXTURE/calls.log"
  "$AQ" set promoted from=board:level:lv-3 >/dev/null
  run grep -c ' ptask ' "$NOTES_FIXTURE/calls.log"
  assert_output 0
}

@test "an item closed ok with no PR closes its row on the item; one with a PR leaves it to agent-land" {
  story_notes
  "$AQ" add --project game --epic lv-3 --slug menus "feat(menu): live main menus" >/dev/null
  "$AQ" move menus running >/dev/null
  : > "$NOTES_FIXTURE/calls.log"
  run "$AQ" move menus done --status ok
  assert_success
  assert_line 'menus: board row lv-9 closed'
  run grep ' ptask ' "$NOTES_FIXTURE/calls.log"
  assert_output 'notes --profile bnb ptask level --agent done lv-9 --proof item:menus'
  # a board-promoted item, no profile: notes finds the project's own
  "$AQ" add --project game --from board:game:gm-7 --running --slug promoted "fix(x): y" >/dev/null
  : > "$NOTES_FIXTURE/calls.log"
  run "$AQ" move promoted done --status ok
  assert_line 'promoted: board row gm-7 closed'
  run grep ' ptask ' "$NOTES_FIXTURE/calls.log"
  assert_output 'notes ptask game --agent done gm-7 --proof item:promoted'
  # NEGATIVE CONTROL: a merged PR's row is agent-land's, closed on the merge
  "$AQ" add --project game --epic lv-3 --running --slug landed "feat(menu): b" >/dev/null
  "$AQ" set landed pr=o/r#4 merged=abc123 >/dev/null
  : > "$NOTES_FIXTURE/calls.log"
  run "$AQ" move landed done --status ok
  assert_success
  refute_output --partial 'board row'
  run grep -c ' ptask .* done ' "$NOTES_FIXTURE/calls.log"
  assert_output 0
  # and failed or cancelled leaves it to fleet-dispatch settle_row
  "$AQ" add --project game --epic lv-3 --running --slug lost "feat(menu): c" >/dev/null
  : > "$NOTES_FIXTURE/calls.log"
  run "$AQ" move lost done --status failed
  run grep -c ' ptask .* done ' "$NOTES_FIXTURE/calls.log"
  assert_output 0
}

# ar-6517: ar-5639's item closed ok while its child ar-5867 ran; notes refused the close and the row stayed
# [/] with run: on it, an orphan that close_spent_parents never closes.
@test "an item closed ok on a parent with open children un-starts its row, to close with them; reclose does the same (ar-6517)" {
  story_notes
  echo 'error: gm-5 has 1 open child row(s) (gm-6); pass --children drop to close them with it, or --children <id> to move them under another row' > "$NOTES_FIXTURE/done.out"
  "$AQ" add --project game --from board:game:gm-5 --running --slug parent "fix(x): parent" >/dev/null
  : > "$NOTES_FIXTURE/calls.log"
  run "$AQ" move parent done --status ok
  assert_success
  assert_line 'parent: board row gm-5 un-started, it closes with its open children (gm-6)'
  run grep ' ptask ' "$NOTES_FIXTURE/calls.log"
  assert_output 'notes ptask game --agent done gm-5 --proof item:parent
notes ptask game --agent unstart gm-5'
  # reclose, the orphan pass's path, takes the un-start as its answer
  rm -f "$NOTES_FIXTURE/reopened.jsonl"
  run "$AQ" reclose game:gm-5
  assert_success
  assert_output 'parent: board row gm-5 un-started, it closes with its open children (gm-6)'
  # NEGATIVE CONTROL: any other refusal un-starts nothing and warns
  echo 'error: no open task matches' > "$NOTES_FIXTURE/done.out"
  "$AQ" add --project game --from board:game:gm-7 --running --slug other "fix(x): other" >/dev/null
  : > "$NOTES_FIXTURE/calls.log"
  run "$AQ" move other done --status ok
  assert_success
  assert_output --partial 'its board row gm-7 on game may still be open'
  run grep -c ' unstart ' "$NOTES_FIXTURE/calls.log"
  assert_output 0
  run "$AQ" reclose game:gm-7
  assert_failure 1
}

@test "a row two active items name closes with the last of them, not under the other (ar-6417)" {
  story_notes
  "$AQ" add --project game --from board:game:gm-8 --running --slug first-apply "chore(x): apply one" >/dev/null
  "$AQ" add --project game --from board:game:gm-8 --running --slug second-apply "chore(x): apply two" >/dev/null
  "$AQ" add --project game --from board:game:gm-8 --running --slug third-apply "chore(x): apply three" >/dev/null
  "$AQ" move third-apply waiting >/dev/null
  : > "$NOTES_FIXTURE/calls.log"
  run "$AQ" move first-apply done --status ok
  assert_success
  assert_line 'first-apply: board row gm-8 left open, second-apply still works it'
  run grep -c ' ptask .* done ' "$NOTES_FIXTURE/calls.log"
  assert_output 0
  # an item waiting on the human still works the row
  run "$AQ" move second-apply done --status ok
  assert_success
  assert_line 'second-apply: board row gm-8 left open, third-apply still works it'
  # NEGATIVE CONTROL: the last one closes it
  : > "$NOTES_FIXTURE/calls.log"
  run "$AQ" move third-apply done --status ok
  assert_success
  assert_line 'third-apply: board row gm-8 closed'
  run grep ' ptask .* done ' "$NOTES_FIXTURE/calls.log"
  assert_output 'notes ptask game --agent done gm-8 --proof item:third-apply'
}

@test "a row already closed stays quiet on an ok close; one the close missed, or a board that cannot be read, is named on stderr" {
  story_notes
  touch "$NOTES_FIXTURE/done.rc"
  # lv-90 is another row: the open rows are read by id, not by substring
  printf -- '- [/] docs(menu): z <!-- id:lv-90 -->\n' > "$NOTES_FIXTURE/list.out"
  "$AQ" add --project game --epic lv-3 --running --slug doc "docs(menu): a" >/dev/null
  run "$AQ" move doc done --status ok
  assert_success
  refute_output --partial 'board row'
  "$AQ" add --project game --epic lv-3 --running --slug stuck "docs(menu): b" >/dev/null
  printf -- '- [/] docs(menu): b <!-- id:lv-9 -->\n' > "$NOTES_FIXTURE/list.out"
  run "$AQ" move stuck done --status ok
  assert_success
  assert_output --partial 'agent-queue: stuck is done, but its board row lv-9 on level may still be open (no open task matches): notes --profile bnb ptask level --agent done lv-9 --proof item:stuck'
  touch "$NOTES_FIXTURE/list.rc"
  "$AQ" add --project game --epic lv-3 --running --slug blind "docs(menu): c" >/dev/null
  run "$AQ" move blind done --status ok
  assert_success
  assert_output --partial 'agent-queue: blind is done, but its board row lv-9 on level may still be open'
}

@test "a want's channel reaches the story row's writer only when --want names it" {
  story_notes
  run "$AQ" add --project game --epic lv-3 --slug voiced --want voice "feat(menu): a"
  assert_success
  run "$AQ" add --project game --epic lv-3 --slug own --from human "feat(menu): c"
  assert_success
  run grep 'ptask level --agent add' "$NOTES_FIXTURE/calls.log"
  assert_line --index 0 --partial 'add --want voice -- feat(menu): a #high #of/lv-3'
  assert_line --index 1 'notes --profile bnb ptask level --agent add -- feat(menu): c #high #of/lv-3'
}

@test "--want is refused with --plan: plan items are agent-made and carry no channel" {
  printf '%s\n' '## Phases' '- [ ] P1 one' > "$SANDBOX/w.md"
  run "$AQ" add --plan "$SANDBOX/w.md" --project game --slug wp --want voice
  assert_failure
  assert_output --partial '--want names a human'
}

@test "a plan item's story takes the plan's epic and a heavy item is sized m" {
  story_notes
  printf '%s\n' 'epic: lv-3' '## Phases' '- [ ] P1 one' > "$SANDBOX/lv.md"
  echo 'feat(level): one (P1)' > "$NOTES_FIXTURE/propose.out"
  run "$AQ" add --plan "$SANDBOX/lv.md" --project game --weight heavy --slug lvp
  assert_success
  run grep -c -- '--agent propose -- one (P1)$' "$NOTES_FIXTURE/calls.log"
  assert_output 1
  run grep -c -- "--agent add --detail=Phase 1 of the plan $SANDBOX/lv.md: one\. .* -- feat(level): one (P1) #high #of/lv-3$" "$NOTES_FIXTURE/calls.log"
  assert_output 1
  [ "$(field "$(item queued lvp-p1)" row)" = level:lv-9 ]
}

@test "an epic of another project is not linked, and a long title becomes the row's detail" {
  story_notes
  long="fix(menu): $(printf 'word%.0s ' {1..20})end"
  echo 'fix(menu): word word' > "$NOTES_FIXTURE/propose.out"
  "$AQ" add --project level --epic el-3 --slug far-epic -- "$long"
  run grep -- '--agent add' "$NOTES_FIXTURE/calls.log"
  assert_output --partial "--agent add --detail=$long -- fix(menu): word"
  refute_output --partial '#of/'
  [ "${#long}" -gt 80 ]
}

@test "the story row holds the item's whole body as its brief, less a first line that is the row's own words" {
  story_notes
  "$AQ" add --project level --slug multi -- $'feat(menu): the title screen\ngoal: one record\n  - nested'
  run cat "$NOTES_FIXTURE/calls.log"
  assert_output --partial $'--agent add --detail=goal: one record\n  - nested -- feat(menu): the title screen #high'
  # a --title that is not the body's first line keeps the body whole
  : > "$NOTES_FIXTURE/calls.log"
  "$AQ" add --project level --slug titled --title "feat(menu): a short title" -- $'Phase 2 of the plan: do it\nthen land it'
  run cat "$NOTES_FIXTURE/calls.log"
  assert_output --partial $'--agent add --detail=Phase 2 of the plan: do it\nthen land it -- feat(menu): a short title #high'
  # NEGATIVE CONTROL: a one-line task that is the row's words writes no brief
  : > "$NOTES_FIXTURE/calls.log"
  "$AQ" add --project level --slug one "feat(menu): one line"
  run grep -c -- '--detail' "$NOTES_FIXTURE/calls.log"
  assert_output 0
}

@test "an open twin row is linked, and started only when no item has started it" {
  story_notes
  echo 3 > "$NOTES_FIXTURE/story.rc"
  echo 'already open on /x/agent/README.md: - [ ] feat(menu): twin #size/s <!-- id:lv-4 -->' > "$NOTES_FIXTURE/story.out"
  run "$AQ" add --project level --slug twin "feat(menu): twin"
  assert_success
  [ "$(field "$(item queued twin)" row)" = level:lv-4 ]
  run grep -c -- '--agent start lv-4' "$NOTES_FIXTURE/calls.log"
  assert_output 1
  echo 'already open on /x/agent/README.md: - [/] feat(menu): taken <!-- id:lv-5 -->' > "$NOTES_FIXTURE/story.out"
  "$AQ" add --project level --slug taken "feat(menu): taken"
  [ "$(field "$(item queued taken)" row)" = level:lv-5 ]
  run grep -c -- '--agent start lv-5' "$NOTES_FIXTURE/calls.log"
  assert_output 0
}

@test "--tags interrupt puts #interrupt on the row it files and on an open twin it links; other tags do not" {
  story_notes
  "$AQ" add --project level --slug hot --tags "research interrupt" "feat(menu): hot" >/dev/null
  run grep -c -- '-- feat(menu): hot #high #interrupt$' "$NOTES_FIXTURE/calls.log"
  assert_output 1
  echo 3 > "$NOTES_FIXTURE/story.rc"
  echo 'already open on /x/agent/README.md: - [ ] feat(menu): twin <!-- id:lv-4 -->' > "$NOTES_FIXTURE/story.out"
  "$AQ" add --project level --slug twin --tags "#interrupt" "feat(menu): twin" >/dev/null
  run grep -c -- '--agent tag --add interrupt lv-4' "$NOTES_FIXTURE/calls.log"
  assert_output 1
  # NEGATIVE CONTROL: a row without the tag gets no interrupt
  : > "$NOTES_FIXTURE/calls.log"
  rm "$NOTES_FIXTURE/story.rc"
  "$AQ" add --project level --slug cold --tags research "feat(menu): cold" >/dev/null
  run grep -c -- 'interrupt' "$NOTES_FIXTURE/calls.log"
  assert_output 0
}

@test "a --repeat add that links an open twin brings its brief, priority and tags up to date; without --repeat it is left as it was (ar-5138)" {
  story_notes
  echo 3 > "$NOTES_FIXTURE/story.rc"
  echo 'already open on /x/agent/README.md: - [ ] feat(menu): nightly pass <!-- id:lv-4 -->' > "$NOTES_FIXTURE/story.out"
  "$AQ" add --project level --slug pass --repeat --priority high --tags "cleanup cause:menu" -- $'feat(menu): nightly pass\ntonight: area docs' >/dev/null
  [ "$(field "$(item queued pass)" row)" = level:lv-4 ]
  run cat "$NOTES_FIXTURE/calls.log"
  assert_output --partial '--agent edit lv-4 --brief=tonight: area docs'
  assert_output --partial '--agent tag --add high --add cleanup lv-4'
  # a tag a hashtag cannot carry stays on the item alone
  refute_output --partial 'cause:menu'
  # NEGATIVE CONTROL: the same add without --repeat links its twin and leaves its brief and tags
  : > "$NOTES_FIXTURE/calls.log"
  echo 'already open on /x/agent/README.md: - [ ] feat(menu): nightly pass <!-- id:lv-5 -->' > "$NOTES_FIXTURE/story.out"
  "$AQ" add --project level --slug pass2 --priority high --tags cleanup -- $'feat(menu): nightly pass\ntonight: area skills' >/dev/null
  [ "$(field "$(item queued pass2)" row)" = level:lv-5 ]
  run grep -c -e '--agent edit' -e '--agent tag' "$NOTES_FIXTURE/calls.log"
  assert_output 0
  # NEGATIVE CONTROL: a twin an item already started keeps its brief, since its session has it
  : > "$NOTES_FIXTURE/calls.log"
  echo 'already open on /x/agent/README.md: - [/] feat(menu): nightly pass <!-- id:lv-6 -->' > "$NOTES_FIXTURE/story.out"
  "$AQ" add --project level --slug pass3 --repeat --priority high --tags cleanup -- $'feat(menu): nightly pass\ntonight: area dups' >/dev/null
  [ "$(field "$(item queued pass3)" row)" = level:lv-6 ]
  run grep -c -e '--agent edit' -e '--agent tag' "$NOTES_FIXTURE/calls.log"
  assert_output 0
  # NEGATIVE CONTROL: a session's --repeat add leaves an untouched twin as it is, so its "low" never
  # demotes the human's row and its words never replace the human's brief (ar-2943)
  : > "$NOTES_FIXTURE/calls.log"
  echo 'already open on /x/agent/README.md: - [ ] feat(menu): nightly pass <!-- id:lv-7 -->' > "$NOTES_FIXTURE/story.out"
  CLAUDE_CODE_SESSION_ID=hand-sess "$AQ" add --project level --slug pass4 --repeat --priority low --tags cleanup -- $'feat(menu): nightly pass\ntonight: area chains' >/dev/null
  [ "$(field "$(item queued pass4)" row)" = level:lv-7 ]
  run grep -c -e '--agent edit' -e '--agent tag' "$NOTES_FIXTURE/calls.log"
  assert_output 0
}

@test "add writes its story row with the queue lock free, and a slug or a cause owner queued meanwhile stops it (ar-5606)" {
  story_notes
  notes_lock_probe
  # A race file makes the stub's row write queue the slug first.
  sed -i '3i case " $* " in *" add "*) [ ! -e "$NOTES_FIXTURE/race" ] || { mkdir -p "$AGENT_QUEUE_DIR/queued"; printf "slug: raced\\nproject: level\\ntags: red cause:abc12345\\n---\\nx\\n" > "$AGENT_QUEUE_DIR/queued/20260101-000000-raced.md"; } ;; esac' "$SANDBOX/bin/notes"
  run "$AQ" add --project level --slug free "feat(menu): free"
  assert_success
  assert_line "story lv-9 on the level agent board"
  run "$AQ" add --running --project level --slug linked "feat(menu): linked"
  assert_success
  grep -q -- '--agent add' "$NOTES_FIXTURE/calls.log"
  grep -q -- '--agent run lv-9' "$NOTES_FIXTURE/calls.log"
  [ ! -s "$NOTES_FIXTURE/underlock.log" ] || fail "notes ran with the queue lock held: $(cat "$NOTES_FIXTURE/underlock.log")"
  # Back under the lock, the add finds the slug the other add queued and writes no second item.
  touch "$NOTES_FIXTURE/race"
  run "$AQ" add --project level --slug raced "feat(menu): raced"
  assert_failure
  assert_output --partial "already in the queue: raced (added while its row was written; row lv-"
  [ "$(find "$AGENT_QUEUE_DIR" -name '*-raced.md' | wc -l)" = 1 ]
  # The same goes for a cause: the item queued meanwhile owns cause:abc12345, so this add writes nothing.
  rm "$AGENT_QUEUE_DIR/queued/20260101-000000-raced.md"
  run "$AQ" add --project level --slug owner2 --tags "red cause:abc12345" "feat(menu): owner2"
  assert_failure
  assert_output --partial "cause:abc12345 is already owned by raced"
  [ -z "$(find "$AGENT_QUEUE_DIR" -name '*-owner2.md')" ]
  # NEGATIVE CONTROL: the stub does see a held lock.
  flock -x "$AGENT_QUEUE_DIR/.lock" "$SANDBOX/bin/notes" ptask level --agent board >/dev/null
  [ "$(grep -c '^locked ' "$NOTES_FIXTURE/underlock.log")" = 1 ]
}

@test "move, set and claim write the board row with the queue lock free, so a notes waiting on its ptask.lock holds no queue writer (ar-3025)" {
  story_notes
  notes_lock_probe
  "$AQ" add --project level --slug moved "feat(menu): moved" >/dev/null
  [ "$(field "$(item queued moved)" row)" = level:lv-9 ]
  : > "$NOTES_FIXTURE/calls.log"
  run "$AQ" set moved priority=normal
  assert_success
  grep -q -- '--agent tag --add normal lv-9' "$NOTES_FIXTURE/calls.log"
  # A session's claim of a queued item moves it under its own hold of the lock, and marks the row after.
  CLAUDE_CODE_SESSION_ID=claim-sess run "$AQ" claim moved
  assert_success
  grep -q -- '--agent run lv-9' "$NOTES_FIXTURE/calls.log"
  : > "$NOTES_FIXTURE/calls.log"
  run "$AQ" move moved queued
  assert_success
  grep -q -- '--agent start lv-9' "$NOTES_FIXTURE/calls.log"
  : > "$NOTES_FIXTURE/calls.log"
  run "$AQ" move moved running
  assert_success
  grep -q -- '--agent run lv-9' "$NOTES_FIXTURE/calls.log"
  run "$AQ" move moved done --status ok
  assert_success
  assert_line "moved: board row lv-9 closed"
  grep -q -- '--agent done lv-9' "$NOTES_FIXTURE/calls.log"
  [ ! -s "$NOTES_FIXTURE/underlock.log" ] || fail "notes ran with the queue lock held: $(cat "$NOTES_FIXTURE/underlock.log")"
  # NEGATIVE CONTROL: the stub does see a held lock.
  flock -x "$AGENT_QUEUE_DIR/.lock" "$SANDBOX/bin/notes" ptask level --agent run lv-9 >/dev/null
  [ "$(grep -c '^locked ' "$NOTES_FIXTURE/underlock.log")" = 1 ]
}

@test "a re-queue links its last item's open row by id, whatever its words; a closed one gets a new row" {
  story_notes
  "$AQ" add --project level --slug again "feat(menu): first words" >/dev/null
  "$AQ" move again done --status failed >/dev/null
  # The row was written before rows were typed: no text the new add proposes would match it.
  echo 'feat(menu): other words entirely' > "$NOTES_FIXTURE/propose.out"
  run "$AQ" add --project level --slug again "feat(menu): first words"
  assert_success
  assert_line "story lv-9 on the level agent board"
  [ "$(field "$(item queued again)" row)" = level:lv-9 ]
  [ "$(field "$(item queued again)" profile)" = bnb ]
  run grep -c -- '--agent add' "$NOTES_FIXTURE/calls.log"
  assert_output 1
  run grep -c -- '--agent start lv-9$' "$NOTES_FIXTURE/calls.log"
  assert_output 2
  # negative control: a repeat after an ok close finds its row done, so it files a new one
  "$AQ" move again done --status ok >/dev/null
  touch "$NOTES_FIXTURE/closed.lv-9"
  run "$AQ" add --project level --slug again --repeat "feat(menu): first words"
  assert_success
  run grep -c -- '--agent add' "$NOTES_FIXTURE/calls.log"
  assert_output 2
}

@test "a notes that cannot type the words files no row and never stops the add" {
  story_notes
  touch "$NOTES_FIXTURE/propose.rc"
  run "$AQ" add --project level --slug no-verb "x"
  assert_success
  assert_output --partial "no story row filed on level: error: unrecognized subcommand 'propose'"
  [ -z "$(field "$(item queued no-verb)" row)" ]
  run grep -c -- '--agent add' "$NOTES_FIXTURE/calls.log"
  assert_output 0
}

# ar-6158: a row the board's intake gate or daily cap refuses (notes exit 6) is no row, and an item with no row would run past the cap.
@test "a story row the board's cap refuses queues no item; any other failed write still does (the next test)" {
  story_notes
  echo 6 > "$NOTES_FIXTURE/story.rc"
  echo 'level has taken its 10 new agent rows for today (10 so far, intake_daily_cap in the notes config), so nothing was added' > "$NOTES_FIXTURE/story.out"
  run "$AQ" add --project level --slug capped "x"
  assert_failure 6
  assert_output --partial "no story row filed on level: level has taken its 10 new agent rows for today"
  assert_output --partial "capped is not queued: its board row was refused"
  [ -z "$(item queued capped)" ]
}

@test "a plan whose first phase the cap refuses queues nothing and says to add it again the next day, not now" {
  story_notes
  echo 6 > "$NOTES_FIXTURE/story.rc"
  echo 'level has taken its 10 new agent rows for today (10 so far, intake_daily_cap in the notes config), so nothing was added' > "$NOTES_FIXTURE/story.out"
  printf '%s\n' '## Phases' '- [ ] P1 one' '- [ ] P2 two' > "$SANDBOX/cp.md"
  run env AGENT_QUEUE_START=0 "$AQ" add --plan "$SANDBOX/cp.md" --project level --slug cp
  assert_failure 6
  assert_output --partial "the board's daily cap refused cp-p1"
  assert_output --partial "run the same add again the next day"
  refute_output --partial "approved.jsonl"
  refute_output --partial "run the same add again to queue them"
  [ -z "$(item queued cp-p1)" ]
}

@test "a failed story write never stops the add: the item is written with no row" {
  story_notes
  echo 1 > "$NOTES_FIXTURE/story.rc"
  echo 'error: no such project' > "$NOTES_FIXTURE/story.out"
  run "$AQ" add --project level --slug no-sheet "x"
  assert_success
  assert_output --partial "no story row filed on level: error: no such project"
  [ -z "$(field "$(item queued no-sheet)" row)" ]
  # an item whose row: line is empty has no row to a reader, not the row "" (ar-1551)
  sed -i 's/^agent: /row: \nagent: /' "$(item queued no-sheet)"
  [ "$(grep -c '^row: $' "$(item queued no-sheet)")" = 1 ]
  run jq -sc '[.[] | select(.slug == "no-sheet") | has("row")]' <<<"$("$AQ" list --json --state all)"
  assert_output '[false]'
}

@test "--row links an open board row and starts it: no second row, and from: stays the origin" {
  story_notes
  run "$AQ" add --running --project game --row lv-2 --slug by-hand "feat(menu): the row's work"
  assert_success
  assert_line "story lv-2 on the level agent board"
  f="$(item running by-hand)"
  [ "$(field "$f" project)" = level ]
  [ "$(field "$f" row)" = level:lv-2 ]
  [ "$(field "$f" lane)" = agent ]
  [ "$(field "$f" profile)" = bnb ]
  [ "$(field "$f" from)" = human ]
  run grep '^notes --profile' "$NOTES_FIXTURE/calls.log"
  assert_output "$(printf '%s\n' 'notes --profile bnb ptask level --agent start lv-2' 'notes --profile bnb ptask level --agent run lv-2')"
}

@test "a --running add with no --priority records its row's priority, and a session's new story files at normal (ar-4374)" {
  story_notes
  jq -n '{rows: [{project: "level", id: "lv-2", state: "doing", text: "feat(menu): w", priority: "normal"},
                 {project: "level", id: "lv-2", state: "done", text: "feat(menu): old", priority: "urgent"}]}' > "$NOTES_FIXTURE/board.json"
  "$AQ" add --running --project game --row lv-2 --slug linked "feat(menu): w" >/dev/null
  [ "$(field "$(item running linked)" priority)" = normal ]
  rm -f "$(item running linked)"
  # A priority the add names wins over the row's.
  "$AQ" add --running --project game --row lv-2 --priority low --slug named "feat(menu): w" >/dev/null
  [ "$(field "$(item running named)" priority)" = low ]
  rm -f "$(item running named)"
  # A session's add that files its own story: normal, on the item and the new row.
  : > "$NOTES_FIXTURE/calls.log"
  CLAUDE_CODE_SESSION_ID=s1 "$AQ" add --running --project level --slug own "chore(x): its own work" >/dev/null
  [ "$(field "$(item running own)" priority)" = normal ]
  grep -q ' --agent add .*#normal' "$NOTES_FIXTURE/calls.log"
  # NEGATIVE CONTROL: the human's --running add by hand, no session, keeps high.
  "$AQ" add --running --project level --slug mine "chore(x): the human's" >/dev/null
  [ "$(field "$(item running mine)" priority)" = high ]
}

@test "--row carries the item's longer task onto the row as detail lines the row lacks, so a plain return keeps it (ar-3159)" {
  story_notes
  jq -n '{rows: [{project: "level", id: "lv-2", state: "doing", text: "feat(menu): the row'\''s work", details: ["already on the row"]},
                 {project: "level", id: "lv-2", state: "done", text: "feat(menu): an old copy", details: []}]}' > "$NOTES_FIXTURE/board.json"
  run "$AQ" add --running --project game --row lv-2 --slug longer "$(printf '%s\n' "feat(menu): the row's work" 'the step the row lacks' 'already on the row')"
  assert_success
  run grep ' edit ' "$NOTES_FIXTURE/calls.log"
  assert_output "notes --profile bnb ptask level --agent edit lv-2 --detail=the step the row lacks"
  # NEGATIVE CONTROL: a task that is only the row's own words writes nothing to it.
  rm -f "$(item running longer)"
  : > "$NOTES_FIXTURE/calls.log"
  run "$AQ" add --running --project game --row lv-2 --slug same "feat(menu): the row's work"
  assert_success
  run grep -c ' edit ' "$NOTES_FIXTURE/calls.log"
  assert_output 0
  # A row the board read does not find warns, and the add still links it.
  rm -f "$(item running same)"; echo '{"rows": []}' > "$NOTES_FIXTURE/board.json"
  run "$AQ" add --running --project game --row lv-2 --slug unread "$(printf '%s\n' x 'more')"
  assert_success
  assert_output --partial "row lv-2 on level was not read, so the item's task is not on it"
  [ "$(field "$(item running unread)" row)" = level:lv-2 ]
}

@test "--row refuses an id that is not an open row, a row a live item names and a project with no board, writing nothing" {
  story_notes
  touch "$NOTES_FIXTURE/closed.lv-7"
  run "$AQ" add --project game --row lv-7 --slug shut "x"
  assert_failure; assert_output --partial "--row lv-7: not an open row on the level agent board: no open task matches"
  [ -z "$(item queued shut)" ]
  "$AQ" add --project game --row lv-2 --slug first "x"
  : > "$NOTES_FIXTURE/calls.log"
  run "$AQ" add --project game --row lv-2 --slug second "y"
  assert_failure; assert_output --partial "--row lv-2: first already works that row; to take it over: agent-queue claim first"
  [ -z "$(item queued second)" ]
  run grep -c ' start ' "$NOTES_FIXTURE/calls.log"
  assert_output 0
  run "$AQ" add --project elsewhere --row el-1 --slug no-board "z"
  assert_failure; assert_output --partial "--row el-1: elsewhere has no agent board"
  [ -z "$(item queued no-board)" ]
}

@test "--row links a row moved to the caller's game, which its code no longer names; open on neither is refused" {
  story_notes
  # ar-9 was moved from arena to level: it keeps its id, so the code sheet (arena) no longer has it.
  touch "$NOTES_FIXTURE/closed.arena.ar-9"
  run "$AQ" add --project level --row ar-9 --slug moved "x"
  assert_success
  assert_line "story ar-9 on the level agent board"
  f="$(item queued moved)"
  [ "$(field "$f" project)" = level ]
  [ "$(field "$f" row)" = level:ar-9 ]
  # Negative control: a row still on its code's sheet links there, whichever game the caller named.
  run "$AQ" add --project level --row ar-8 --slug by-code "y"
  assert_success
  [ "$(field "$(item queued by-code)" row)" = arena:ar-8 ]
  touch "$NOTES_FIXTURE/closed.arena.ar-7" "$NOTES_FIXTURE/closed.level.ar-7"
  run "$AQ" add --project level --row ar-7 --slug nowhere "z"
  assert_failure; assert_output --partial "--row ar-7: not an open row on the arena agent board"
  [ -z "$(item queued nowhere)" ]
}

@test "a title whose subject is one open row works that row; a mention, a closed row, two ids or an --epic file a story as before" {
  story_notes
  run "$AQ" add --running --project game --slug named "fix(menu): close it for good (lv-2)"
  assert_success
  assert_output --partial "named works row lv-2, which its title names"
  [ "$(field "$(item running named)" row)" = level:lv-2 ]
  run grep -c ' add ' "$NOTES_FIXTURE/calls.log"
  assert_output 0
  # NEGATIVE CONTROLS: each of these files its own story (the stub mints lv-9).
  touch "$NOTES_FIXTURE/closed.lv-7"
  "$AQ" add --project level --slug said "fix(menu): redo the layout after lv-3 lands"
  [ "$(field "$(item queued said)" row)" = level:lv-9 ]
  "$AQ" add --project level --slug shut "lv-7: fix the menu again"
  [ "$(field "$(item queued shut)" row)" = level:lv-9 ]
  "$AQ" add --project level --slug two "lv-3: fix(menu) beside (lv-4)"
  [ "$(field "$(item queued two)" row)" = level:lv-9 ]
  "$AQ" add --project level --epic lv-5 --slug epic "feat(menu): under its epic (lv-3)"
  [ "$(field "$(item queued epic)" row)" = level:lv-9 ]
  run grep -c ' start lv-3' "$NOTES_FIXTURE/calls.log"
  assert_output 0
  # A bracketed id mid-title only mentions its row; one that ends the title is its subject (ar-5461).
  "$AQ" add --project level --slug mid "fix(menu): move (lv-6) aside and redo the layout"
  [ "$(field "$(item queued mid)" row)" = level:lv-9 ]
  run grep -c ' start lv-6' "$NOTES_FIXTURE/calls.log"
  assert_output 0
  "$AQ" add --project level --slug end "fix(menu): redo the layout [lv-6]."
  [ "$(field "$(item queued end)" row)" = level:lv-6 ]
}

@test "--row takes one row id, on one item, with no story options" {
  story_notes
  : > "$NOTES_FIXTURE/calls.log"
  printf '%s\n' '## Phases' '- [ ] P1 one' > "$SANDBOX/p.md"
  run "$AQ" add --plan "$SANDBOX/p.md" --project game --row lv-2
  assert_failure; assert_output --partial "--row links one item"
  run "$AQ" add --project game --row menus --slug a "x"
  assert_failure; assert_output --partial "--row is a row id"
  run "$AQ" add --project game --row lv-2 --epic lv-3 --slug b "x"
  assert_failure; assert_output --partial "--row links a row already filed"
  run "$AQ" add --project game --row lv-2 --from board:level:lv-2 --slug c "x"
  assert_failure; assert_output --partial "not --from board:level:lv-2"
  run grep -c ' start ' "$NOTES_FIXTURE/calls.log"
  assert_output 0
}

@test "a board item and a project with no lab sheet file no story; a board item's row is its origin" {
  story_notes
  "$AQ" add --project game --from board:level:lv-2 --slug promoted "x"
  "$AQ" add --project game --slug no-lab "y"
  # The item's own chain event is the one notes call.
  run grep -c '^notes ptask' "$NOTES_FIXTURE/calls.log"
  assert_output 0
  [ "$(jq -r .row <<<"$("$AQ" show promoted --json)")" = level:lv-2 ]
  [ "$(jq -r '.row // "none"' <<<"$("$AQ" show no-lab --json)")" = none ]
  run "$AQ" add --project game --epic menus --slug bad "z"
  assert_failure; assert_output --partial "--epic is a row id"
}

# A repo with no sheet of its own names the board it files on (dotfiles-private -> agent-runtime): the
# item stays on its own project and checkout, and its row lives on that board. NEGATIVE CONTROL: before
# the board key, app filed nothing and --row on it was refused.
@test "a project with no sheet files its story and links --row on the board its board key names" {
  story_notes
  jq '.trackers.app.board = "level"' "$AGENT_QUEUE_PROJECT_MAP" > "$SANDBOX/m.json" && mv "$SANDBOX/m.json" "$AGENT_QUEUE_PROJECT_MAP"
  run "$AQ" add --project app --slug overlay "fix(hooks): the overlay's work"
  assert_success
  assert_line "story lv-9 on the level agent board"
  f="$(item queued overlay)"
  [ "$(field "$f" project)" = app ]
  [ "$(field "$f" row)" = level:lv-9 ]
  [ "$(field "$f" profile)" = bnb ]
  run grep '^notes --profile' "$NOTES_FIXTURE/calls.log"
  assert_line --index 1 "notes --profile bnb ptask level --agent add -- fix(hooks): the overlay's work #high"
  : > "$NOTES_FIXTURE/calls.log"
  run "$AQ" add --running --project app --row lv-2 --slug linked "x"
  assert_success
  assert_line "story lv-2 on the level agent board"
  [ "$(field "$(item running linked)" row)" = level:lv-2 ]
  [ "$(field "$(item running linked)" project)" = app ]
  run "$AQ" add --project app --row lv-2 --slug twice "y"
  assert_failure; assert_output --partial "--row lv-2: linked already works that row"
  "$AQ" move linked done --status ok >/dev/null
  : > "$NOTES_FIXTURE/calls.log"
  run "$AQ" add --project app --slug linked --repeat "again"
  assert_success
  assert_line "story lv-2 on the level agent board"
  run grep -c ' add ' "$NOTES_FIXTURE/calls.log"
  assert_output 0
}

@test "every item write appends one queue event naming the item, its row and its PR" {
  story_notes
  "$AQ" add --project game --from board:level:lv-2 --slug chain "x" >/dev/null
  "$AQ" set chain pr=o/r#7 merged=0123abcd >/dev/null
  "$AQ" move chain running >/dev/null
  "$AQ" move chain done --status ok >/dev/null
  "$AQ" add --project game --from board:level:lv-3 --slug gone "y" >/dev/null
  "$AQ" cancel gone >/dev/null
  run grep -o 'ingest record --stage queue --action [a-z-]* --from level --item [a-z]* --id [a-z0-9-]*' "$NOTES_FIXTURE/calls.log"
  assert_output - <<'OUT'
ingest record --stage queue --action item-added --from level --item chain --id lv-2
ingest record --stage queue --action item-set --from level --item chain --id lv-2
ingest record --stage queue --action item-moved --from level --item chain --id lv-2
ingest record --stage queue --action item-moved --from level --item chain --id lv-2
ingest record --stage queue --action item-added --from level --item gone --id lv-3
ingest record --stage queue --action item-cancelled --from level --item gone --id lv-3
OUT
  run grep -c -- '--action item-moved .*--pr o/r#7 .*--to done --why running -> done (ok)' "$NOTES_FIXTURE/calls.log"
  assert_output 1
}

@test "an item write never fails on its event: a notes that cannot record leaves the write standing" {
  printf '#!/usr/bin/env bash\nexit 1\n' > "$SANDBOX/bin/notes"
  chmod +x "$SANDBOX/bin/notes"
  run "$AQ" add --project game --from board:level:lv-2 --slug sturdy "fix(x): y"
  assert_success
  assert_output --partial "notes row parse failed, so sturdy is untyped"
  [ -z "$(field "$(item queued sturdy)" type)" ]
  # Its row (from: board:) is marked too; that write failing warns and the move stands (mark_row).
  run "$AQ" move sturdy running
  assert_success
  assert_line --index 0 "sturdy: queued -> running"
  assert_output --partial "board row lv-2 on level not marked run"
  [ -n "$(item running sturdy)" ]
}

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
  # A gated add files its row and queues nothing, so it takes no room.
  "$AQ" cancel one >/dev/null
  run "$AQ" add --project level --slug later --after two "feat(menu): later"
  assert_failure 5
  [ -z "$(ls "$AGENT_QUEUE_DIR"/queued/*-later.md 2>/dev/null)" ]
  run "$AQ" add --project level --slug three "feat(menu): three"
  assert_success
}

@test "an over-cap add that names --row files no second row, and a short task under a different --title keeps its words" {
  story_notes
  export AGENT_QUEUE_CAP=1
  "$AQ" add --project level --slug one "feat(menu): one" >/dev/null
  : > "$NOTES_FIXTURE/calls.log"
  run "$AQ" add --project level --row lv-2 --slug named "feat(menu): named"
  assert_failure 5
  assert_output --partial "row level:lv-2 is left un-started where it is"
  assert_line "held named -> level:lv-2"
  run grep -c ' ptask level --agent add ' "$NOTES_FIXTURE/calls.log"
  assert_output 0
  # So does dispatch's pull of a board row: the row it came from is the row (ar-3407).
  AGENT_CALLER_FAKE='{"kind":"dispatch"}' run "$AQ" add --project level --from board:level:lv-7 --slug lv-7 "feat(menu): pulled"
  assert_failure 5
  assert_output --partial "row level:lv-7 is left un-started where it is"
  assert_line "held lv-7 -> level:lv-7"
  run grep -c ' ptask level --agent add ' "$NOTES_FIXTURE/calls.log"
  assert_output 0
  [ -z "$(ls "$AGENT_QUEUE_DIR"/*/*-named.md "$AGENT_QUEUE_DIR"/*/*-lv-7.md 2>/dev/null)" ] || fail "a held add wrote an item"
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
  export AGENT_QUEUE_CAP=6
  : > "$NOTES_FIXTURE/calls.log"
  CLAUDE_CODE_SESSION_ID=sess-9 run "$AQ" add --project game --priority urgent --slug u1 "urgent one"
  assert_success
  assert_output --partial "returned b to its board row to make room for urgent u1 under the cap of 6"
  [ "$(field "$(ls "$AGENT_QUEUE_DIR"/done/*/*-b.md)" end_reason)" = returned ]
  assert_called "ptask game --agent unstart gm-b"
  CLAUDE_CODE_SESSION_ID=sess-9 run "$AQ" add --project game --priority high --tags red --slug r1 "red one"
  assert_success
  assert_output --partial "returned a to its board row"
  # Negative controls: what is left is the human's, #requested, a chain head and urgent or red work.
  CLAUDE_CODE_SESSION_ID=sess-9 run "$AQ" add --project game --priority urgent --slug u2 "urgent two"
  assert_failure 5
  assert_output --partial "held by admission, nothing was queued: 6 items can start now against a cap of 6"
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

@test "make_room returns an item held to a clock time, moves nothing for an add the lock refuses, and never returns an item that started" {
  "$AQ" add --project game --priority low --slug h "the human's" >/dev/null
  legacy n "tags: at:23:59" --project game --from shepherd --priority low "tonight"
  "$AQ" set n row=game:gm-n >/dev/null
  export AGENT_QUEUE_CAP=2
  CLAUDE_CODE_SESSION_ID=sess-9 run "$AQ" add --project game --priority urgent --slug u1 "urgent one"
  assert_success
  assert_output --partial "returned n to its board row"
  AGENT_QUEUE_CAP=0 "$AQ" add --project game --from shepherd --priority low --slug c "c" >/dev/null
  "$AQ" set c row=game:gm-c >/dev/null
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
  assert_output "n"
}

@test "an urgent add over the cap returns nothing, since one return leaves it held; exactly at the cap it returns one" {
  # 2026-11-20 (ar-4026): urgent ptc-q3-bulk-lift returned ar-2860 with 65 runnable items against a cap
  # of 50. Admission then refused the add anyway (64 >= 50), so the return achieved nothing.
  "$AQ" add --project game --from shepherd --priority low --slug a "a" >/dev/null
  "$AQ" add --project game --from shepherd --priority low --slug b "b" >/dev/null
  "$AQ" add --project game --from shepherd --priority low --slug c "c" >/dev/null
  for s in a b c; do "$AQ" set "$s" row="game:gm-$s" >/dev/null; done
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

@test "the cap never holds a --running, hand-started board or auto:epics verify or dispatch's canary top-up add; dispatch's own board pull it holds" {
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
  AGENT_CALLER_FAKE='{"kind":"human","tool":"fleet-dispatch"}' "$AQ" add --project game --from board:game:gm-3 --slug gm-3 "feat(game): started by hand" >/dev/null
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
  [ "$(wc -l < "$AGENT_QUEUE_DIR/admission.jsonl")" -eq 5 ]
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

@test "the cap passes dispatch's pull of a plan phase filed on its board row, as it passes the --plan; another board pull it holds" {
  story_notes
  printf '%s\n' '## Phases' '- [ ] P1 one' '- [ ] P2 two' > "$SANDBOX/pp.md"
  # add_plan queues P1 and files P2 on its board row behind #after/, its brief the real writer's.
  run "$AQ" add --plan "$SANDBOX/pp.md" --project level --priority low --slug pp
  assert_output --partial "held pp-p2 -> level:"
  brief=$(sed -n 's/.*--agent add --detail=\(Phase 2 of the plan .*: two\. .*\) -- two (P2) .*/\1/p' "$NOTES_FIXTURE/calls.log")
  [[ "$brief" == "Phase 2 of the plan $SANDBOX/pp.md: two. "* ]] || fail "no P2 brief in calls.log: $brief"
  export AGENT_QUEUE_CAP=1 AGENT_CALLER_FAKE='{"kind":"dispatch"}'
  # Negative controls: the brief naming a plan file that is gone, a row that only mentions a plan,
  # and the same brief from no board pull are each held at the cap.
  mv "$SANDBOX/pp.md" "$SANDBOX/pp.gone"
  run "$AQ" add --project level --priority low --from board:level:lv-9 --slug lv-9 "feat(level): pp P2: two" $'\n'"$brief"
  assert_failure 5
  mv "$SANDBOX/pp.gone" "$SANDBOX/pp.md"
  run "$AQ" add --project level --priority low --from board:level:lv-7 --slug lv-7 "feat(level): the plan of the planet, phase 2"
  assert_failure 5
  run env -u AGENT_CALLER_FAKE "$AQ" add --project level --priority low --slug p-human "$brief"
  assert_failure 5
  # Dispatch's pull of that row, as fleet-dispatch pull-after promotes it, goes in past the cap.
  run "$AQ" add --project level --priority low --from board:level:lv-9 --slug lv-9 "feat(level): pp P2: two" $'\n'"$brief"
  assert_success
  run bash -c "'$AQ' list --state active --json | jq -r .slug | sort | paste -sd,"
  assert_output "lv-9,pp-p1"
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
# brief, "Run the open phases of the approved plan", is filed no more.
@test "a filer's --plan files each open phase as its own board row, the later one #after/ the first; no plan row, nothing queued" {
  story_notes
  unset AGENT_CALLER_FAKE
  echo 20 > "$NOTES_FIXTURE/story.seq"
  printf '# P\n\n## Phases\n\n- [ ] one\n- [ ] two\n' > "$SANDBOX/orphan.md"
  run "$AQ" add --plan "$SANDBOX/orphan.md" --project level --from auto:plans
  assert_failure 5
  assert_output --partial "only the board fills the queue"
  assert_output --partial "held orphan-p1 -> level:lv-20"
  assert_output --partial "held orphan-p2 -> level:lv-21 (#after/lv-20)"
  assert_called "ptask level --agent add --detail=Phase 1 of the plan $SANDBOX/orphan.md: one."
  assert_called "ptask level --agent add --detail=Phase 2 of the plan $SANDBOX/orphan.md: two."
  assert_not_called "Run the open phases"
  # A filer that names no priority files its phases at normal; NEGATIVE CONTROL: the add default (high) tagged them before.
  run grep -e '-- one (P1, P)' "$NOTES_FIXTURE/calls.log"
  assert_output --partial '#normal'
  refute_output --regexp '#(urgent|high|low)'
  [ -z "$(ls "$AGENT_QUEUE_DIR"/queued/*orphan* 2>/dev/null)" ] || fail "a filer's plan queued a phase"
  # From a session (dispatch with AGENT_QUEUE_ITEM inherited) the filer is not refused for naming none.
  CLAUDE_CODE_SESSION_ID=s1 run "$AQ" add --plan "$SANDBOX/orphan.md" --project level --from auto:plans
  assert_failure 5
  [ -z "$(ls "$AGENT_QUEUE_DIR"/queued/*orphan* 2>/dev/null)" ] || fail "a filer's plan queued a phase"
  # The human's approved plan still queues its phases.
  run "$AQ" add --plan "$SANDBOX/orphan.md" --project level --priority low
  assert_success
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
  # The board path: a dispatched session files the plan as one row.
  AGENT_QUEUE_ITEM=sess-1 run "$AQ" add --plan "$SANDBOX/proj-plan.md" --project level --from auto:plans
  assert_failure 5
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
  # The queue path (the human's plan, queued as items) writes it too.
  printf '# mine\n\n## Phases\n- [ ] do it all\n' > "$HOME/.claude/plans/sess-3.md"
  AGENT_CALLER_FAKE='{"kind":"dispatch"}' AGENT_QUEUE_ITEM=sess-3 run "$AQ" add --plan "$SANDBOX/proj-plan.md" --project level --priority low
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
  assert_output --partial "held pp-p2 -> level:lv-9 (#after/lv-9)"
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
@test "a filer's --plan for a repo with an owner files its phase rows on the owner's board" {
  story_notes
  jq '.trackers.cockpit.lab = "bnb" | .trackers.cockpit.code = "ck"' "$AGENT_QUEUE_PROJECT_MAP" > "$SANDBOX/m.json" && mv "$SANDBOX/m.json" "$AGENT_QUEUE_PROJECT_MAP"
  unset AGENT_CALLER_FAKE
  printf '# P\n\n## Phases\n\n- [ ] one\n' > "$SANDBOX/owned.md"
  run "$AQ" add --plan "$SANDBOX/owned.md" --project tools --from auto:plans --priority low
  assert_failure 5
  assert_called "ptask cockpit --agent add --detail=Phase 1 of the plan $SANDBOX/owned.md: one."
}

@test "every queued item counts against the cap, one held to a time of day or a date too" {
  # The queue holds only work that can start (a gated add files a board row), so every queued item
  # counts: one left from before, held to a time of day or a date, too.
  export AGENT_QUEUE_CAP=2
  legacy n1 "tags: at:20:00" --project game "evening one"
  legacy dated "tags: at:2099-01-01T09:00" --project game "dated"
  run "$AQ" add --project game --slug day "day"
  assert_failure 5
  assert_output --partial "2 items can start now against a cap of 2"
  "$AQ" cancel dated >/dev/null
  run "$AQ" add --project game --slug day "day"
  assert_success
}

@test "a queue item's session adding without --from files item:<its slug>, held at the cap like any add" {
  export AGENT_QUEUE_CAP=1 AGENT_QUEUE_ITEM=parent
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

@test "at the cap, an add of a slug already queued says so, not that admission held it" {
  export AGENT_QUEUE_CAP=1
  "$AQ" add --project game --slug one "one" >/dev/null
  run "$AQ" add --project game --from auto:x --slug one "one again"
  assert_failure 1
  assert_output --partial "already in the queue: one"
  [ ! -e "$AGENT_QUEUE_DIR/admission.jsonl" ]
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
  for s in ha hb gm-3 hd; do "$AQ" return "$s" --why "back" >/dev/null; done
  run grep -cE ' ptask game --agent (edit|tag) ' "$NOTES_FIXTURE/calls.log"
  assert_output 0
  for r in gm-1 gm-2 gm-3 gm-4; do assert_called "ptask game --agent unstart $r"; done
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

@test "--row, a row move and --plan check the queue for a row or plan without deriving a hold (ar-2544)" {
  story_notes
  export AGENT_QUEUE_CAP=0 # the cap derives every hold to count runnable; this test is about the writers that do not
  export AGENT_QUEUE_PR_CACHE="$SANDBOX/pr-cache"
  gh_script "echo \"gh \$*\" >> \"$SANDBOX/gh.log\"; echo OPEN"
  legacy held "tags: pr:Org/game#7" --project game "a"
  : > "$SANDBOX/gh.log"
  run "$AQ" add --project game --row lv-2 --slug by-row "feat(menu): the row's work"
  assert_success
  run "$AQ" add --project game --row lv-2 --slug twice "y"
  assert_failure; assert_output --partial "by-row already works that row"
  printf '# p\n\n## Phases\n- [ ] one\n' > "$SANDBOX/p.md"
  run "$AQ" add --project game --plan "$SANDBOX/p.md"
  assert_success
  run "$AQ" add --project game --plan "$SANDBOX/p.md"
  assert_failure; assert_output --partial "already queued"
  [ ! -s "$SANDBOX/gh.log" ] || fail "a writer asked gh: $(cat "$SANDBOX/gh.log")"
}

@test "a lock that stays busy past the wait exits 75, not 1, and writes nothing" {
  "$AQ" add --project game "one item" >/dev/null
  exec 9> "$AGENT_QUEUE_DIR/.lock"
  flock 9
  AGENT_QUEUE_LOCK_WAIT=1 run "$AQ" add --project game "two item"
  assert_failure 75
  assert_output --partial "the queue is locked by another writer"
  AGENT_QUEUE_LOCK_WAIT=1 run "$AQ" show one-item --json
  assert_failure 75
  flock -u 9
  run "$AQ" list --json
  [ "$(jq -sr 'map(.slug) | join(",")' <<<"$output")" = one-item ]
}

@test "lock-miss counts the timeouts in its window against its bound, the rotated log too; no log is no misses (ar-4471)" {
  mkdir -p "$AGENT_QUEUE_DIR"
  run "$AQ" lock-miss
  assert_success
  assert_output "0 queue lock misses in the last 1h (bound 3)"
  log="$AGENT_QUEUE_DIR/lock-miss.jsonl"
  now=$(date -u -Is) old=$(date -u -Is -d "-3 hours")
  for t in "$old" "$now" "$now"; do jq -nc --arg ts "$t" '{ts: $ts, cmd: "agent-queue list", caller: "hub"}'; done > "$log"
  jq -nc --arg ts "$now" '{ts: $ts, cmd: "agent-queue add", caller: "dispatch"}' > "$log.1"
  run "$AQ" lock-miss --max 3
  assert_success
  assert_output --partial "3 queue lock misses in the last 1h (bound 3); the latest at $now: agent-queue list from hub"
  run "$AQ" lock-miss --max 2
  assert_failure 1
  run "$AQ" lock-miss --hours 4 --max 3
  assert_failure 1
  assert_output --partial "4 queue lock misses in the last 4h"
}

# ar-5560: every line read "locks":[] on btrfs, so a 14 minute hold by an add stuck on notes named no holder.
@test "lock-miss names the pid and command holding .lock, the writer before a reader, never a waiter" {
  mkdir -p "$AGENT_QUEUE_DIR"
  jq -nc --arg ts "$(date -u -Is)" '{ts: $ts, cmd: "agent-queue show x", caller: "hub",
    locks: [".gate holds WRITE 11", ".lock holds READ 9", ".lock waits READ 12", ".lock holds WRITE 13"],
    procs: [{file: ".gate", pid: 11, cmd: "flock"}, {file: ".lock", pid: 12, cmd: "agent-queue list"},
      {file: ".lock", pid: 9, cmd: "agent-queue show y"},
      {file: ".gate", pid: 13, cmd: "agent-queue add --plan p"}, {file: ".lock", pid: 13, cmd: "agent-queue add --plan p"}]}' \
    > "$AGENT_QUEUE_DIR/lock-miss.jsonl"
  run "$AQ" lock-miss
  assert_success
  assert_output --partial "agent-queue show x from hub, held by 13 agent-queue add --plan p ("
}

# ar-3025: a timeout names who held the lock. NEGATIVE CONTROL: before it, nothing was written and
# 108 dispatch starts failed with no holder on record.
@test "a lock timeout appends one lock-miss line naming the holder, the taker and its mode" {
  "$AQ" add --project game "one item" >/dev/null
  # The holder stays alive while it holds: in a container's pid namespace the kernel hides a
  # /proc/locks entry whose taker has exited, as a bare `flock 9` does. cat opens the fifo only
  # after flock has the lock, so opening its write end here is the signal that the lock is held.
  mkfifo "$BATS_TEST_TMPDIR/hold"
  flock "$AGENT_QUEUE_DIR/.lock" cat "$BATS_TEST_TMPDIR/hold" &
  holder=$!
  exec 7> "$BATS_TEST_TMPDIR/hold"
  AGENT_QUEUE_LOCK_WAIT=1 run "$AQ" add --project game "two item" 7>&-
  assert_failure 75
  assert_output --partial "lock-miss.jsonl"
  AGENT_QUEUE_LOCK_WAIT=1 run "$AQ" show one-item --json 7>&-
  assert_failure 75
  exec 7>&-
  wait "$holder"
  log="$AGENT_QUEUE_DIR/lock-miss.jsonl"
  [ "$(wc -l < "$log")" = 2 ]
  run jq -r --argjson me "$holder" -s '.[] | [.mode, .stage, (.cmd | test("agent-queue (add|show)")),
    (.locks | index(".lock holds WRITE \($me)") != null), (.procs | any(.pid == $me and .file == ".lock")),
    (.procs | all(.cmd | test("agent-queue") | not))] | map(tostring) | join(" ")' "$log"
  assert_line --index 0 "exclusive lock true true true true"
  assert_line --index 1 "shared lock true true true true"
  # Past 1 MB the log moves to .1 and starts again.
  head -c 1048576 /dev/zero > "$log"
  exec 9> "$AGENT_QUEUE_DIR/.lock"
  flock 9
  AGENT_QUEUE_LOCK_WAIT=1 run "$AQ" show one-item --json 9>&-
  assert_failure 75
  [ "$(stat -c %s "$log.1")" = 1048576 ]
  [ "$(wc -l < "$log")" = 1 ]
}

@test "a lock-miss line names the holder by inode, since on btrfs /proc/locks gives a device stat does not report (ar-3025, ar-5560)" {
  "$AQ" add --project game "one item" >/dev/null
  exec 9> "$AGENT_QUEUE_DIR/.lock"
  flock 9
  # A btrfs subvolume: /proc/locks says 00:24, stat says the subvolume device. The second line has the same device as stat and the next inode: it must not match.
  ino=$(stat -c %i "$AGENT_QUEUE_DIR/.lock")
  printf '1: FLOCK  ADVISORY  WRITE 4242 00:24:%s 0 EOF\n2: FLOCK  ADVISORY  WRITE 4343 %02x:%02x:%s 0 EOF\n' \
    "$ino" "$(stat -c %Hd "$AGENT_QUEUE_DIR/.lock")" "$(stat -c %Ld "$AGENT_QUEUE_DIR/.lock")" "$((ino + 1))" > "$BATS_TEST_TMPDIR/locks"
  AQ_PROC_LOCKS="$BATS_TEST_TMPDIR/locks" AGENT_QUEUE_LOCK_WAIT=1 run "$AQ" show one-item --json 9>&-
  exec 9>&-
  assert_failure 75
  run jq -c '.locks' "$AGENT_QUEUE_DIR/lock-miss.jsonl"
  assert_output '[".lock holds WRITE 4242"]'
}

# The row is the task's record (ar-2927), against the real notes and a sandbox vault: an item's body
# is its row's brief, so a return loses nothing, the next promote briefs the new item from the row,
# and a retask rewrites the row first. NEGATIVE CONTROL: before ar-2927 the re-promoted body was the
# row line alone. CI's notes bats job builds notes and sets NOTES_BIN (ci_gate.bats checks it is listed).
@test "end to end: a returned item's brief comes back from its row on the next promote, and retask rewrites the row" {
  [ -n "${NOTES_BIN:-}" ] || skip "NOTES_BIN names no built notes"
  ln -sf "$NOTES_BIN" "$SANDBOX/bin/notes"
  # fleet-dispatch promote reads gates through `agent-queue` on PATH; CI has no stowed copy.
  ln -sf "$AQ" "$SANDBOX/bin/agent-queue"
  dir="$HOME/.notes/lab/projects/current/game"
  mkdir -p "$dir" "$HOME/.config/notes"
  : >"$dir/summary.md"
  printf 'vault = "~/.notes"\n[profile.personal]\nroot = "~/.notes/lab"\n' >"$HOME/.config/notes/config.toml"
  printf '%s\n' '# game' '' 'Version: v1.0.0 #beta' '' '## Inbox' '' '## Tasks' '' >"$dir/README.md"
  export PROJECT_MAP_FILE="$AGENT_QUEUE_PROJECT_MAP" NOTES_CONFIG="$HOME/.config/notes/config.toml" NOTES_NO_LAB_REFRESH=1
  unset NOTES_PROFILE
  jq -n --arg r "$REPO" '{paths: {($r): "game"}, trackers: {game: {code: "gm", lab: "personal"}}}' >"$AGENT_QUEUE_PROJECT_MAP"
  tail=$'goal: one record per task\n\n- a list\n  - nested\n\n```sh\n    echo hi\n```\n## Phases\n- [ ] P1 one'
  run "$AQ" add --project game --slug title -- $'feat(menu): the title screen\n'"$tail"
  assert_success
  assert_line 'story gm-1 on the game agent board'
  # the checklist in the brief is no row of its own
  run notes --profile personal ptask game --agent list
  refute_output --partial 'P1 one'

  run "$AQ" return title --why "over the cap"
  assert_success
  raw="$(notes --profile personal ptask game --agent list | awk -F'\t' '$4 ~ /id:gm-1 / { print $4 }')"
  [[ "$raw" == '- [ ] feat(menu): the title screen'* ]] || fail "row not back open: $raw"
  run "$REPO_ROOT/.local/bin/fleet-dispatch" promote --project game --profile personal --agent --raw "$raw"
  assert_success
  assert_output --partial 'queued game: gm-1'
  f="$(item queued gm-1)"
  body="$(awk 'f { print } $0 == "---" { f = 1 }' "$f")"
  [ "$(head -1 <<<"$body")" = "${raw#- \[ \] }" ] || fail "first line: $body"
  [ "$(tail -n +2 <<<"$body")" = "$tail" ] || fail "the brief did not come back whole: $body"

  run "$AQ" retask gm-1 $'feat(menu): the title screen\nnew brief'
  assert_success
  [ "$(notes board --json | jq -r '.rows[] | select(.id == "gm-1") | .details | join("\n")')" = "new brief" ] ||
    fail "row not rewritten: $(cat "$dir/agent/README.md")"
  [ "$(awk 'f { print } $0 == "---" { f = 1 }' "$f")" = $'feat(menu): the title screen\nnew brief' ]
}

@test "ar-2943: a session's add names its priority; an add by hand keeps the high default" {
  CLAUDE_CODE_SESSION_ID=sid-a run "$AQ" add --project game --slug s1 "bare from a session"
  assert_failure
  assert_output --partial "a session's add passes --priority"
  AGENT_QUEUE_ITEM=u1 run "$AQ" add --project game --slug s2 "bare from a dispatched session"
  assert_failure
  plan_fixture
  AGENT_QUEUE_ITEM=u1 run "$AQ" add --plan "$SANDBOX/my-plan.md" --project game
  assert_failure
  assert_output --partial "a session's add passes --priority"
  [ -z "$(ls "$AGENT_QUEUE_DIR/queued")" ]
  CLAUDE_CODE_SESSION_ID=sid-a run "$AQ" add --project game --priority low --slug s3 "named by the session"
  assert_success
  [ "$(field "$(item queued s3)" priority)" = low ]
  CLAUDE_CODE_SESSION_ID=sid-a run "$AQ" add --project game --running --slug s4 "the session's own task"
  assert_success
  # a human channel names its want, not a priority, and an emptied session env counts as none
  CLAUDE_CODE_SESSION_ID=sid-a run "$AQ" add --project game --want voice --slug s6 "a want said aloud"
  assert_success
  CLAUDE_CODE_SESSION_ID= AGENT_QUEUE_ITEM= run "$AQ" add --project game --slug s7 "a script that cleared the session"
  assert_success
  [ "$(field "$(item queued s7)" priority)" = high ]
  # negative control: the same bare add by hand, with no session around it, files high
  run "$AQ" add --project game --slug s5 "bare by hand"
  assert_success
  [ "$(field "$(item queued s5)" priority)" = high ]
}

@test "the store-sync a write starts on exit does not inherit the queue lock" {
  # A sync that held .lock waited out its own sync lock (300s) with every queue writer behind it (2026-11-18).
  printf '#!/usr/bin/env bash\nif [ -e /proc/$$/fd/8 ]; then echo "store-sync fd8=open" >> "$NOTES_FIXTURE/calls.log"; else echo "store-sync fd8=closed" >> "$NOTES_FIXTURE/calls.log"; fi\n' > "$SANDBOX/bin/store-sync"
  chmod +x "$SANDBOX/bin/store-sync"
  run "$AQ" add --project game "Menu: pick sides"
  assert_success
  run cat "$NOTES_FIXTURE/calls.log"
  assert_output --partial "store-sync fd8=closed"
  refute_output --partial "store-sync fd8=open"
}

@test "a queue call made under the write hook's own sync starts no second sync (ar-4050)" {
  # A store-sync stub that called agent-queue started the hook again from that call, and again,
  # ~600 processes that outlived their bats run. The stub stops itself at 3, so a miss fails here, not forever.
  printf '#!/usr/bin/env bash\necho "store-sync $*" >> "$NOTES_FIXTURE/sync.log"\n[ "$(wc -l < "$NOTES_FIXTURE/sync.log")" -ge 3 ] || %q list >/dev/null 2>&1\nexit 0\n' "$AQ" > "$SANDBOX/bin/store-sync"
  chmod +x "$SANDBOX/bin/store-sync"
  run "$AQ" add --project game "Menu: pick sides"
  assert_success
  assert_equal "$(cat "$NOTES_FIXTURE/sync.log")" "store-sync --now --bg"
}

@test "lag_places: a class with only held items sets no floor for the bound, as it starts nothing" {
  export AGENT_QUEUE_CLASSES="$SANDBOX/classes.json"
  today="$(date +%F)"
  # This week: requested 30 of 60 (0.5), feature 10 of 10 (1.0); research none (0), but its one item is held.
  for i in $(seq 1 30); do mix_done "$today" "dr$i" human "do thing $i" 1; done
  for i in $(seq 1 10); do mix_done "$today" "df$i" shepherd "feature done $i" 1; done
  printf '%s\t%s\tgame\t%s\t1\n' "research(game): held question" research "held question" > "$NOTES_FIXTURE/row.parse"
  "$AQ" add --project game --slug r2 "asked 2"
  "$AQ" add --project game --slug r3 "asked 3"
  "$AQ" add --project game --from shepherd --slug f1 "feature 1"
  legacy z1 "after: r2" --project game --from shepherd "research(game): held question"
  n=0; for s in r2 r3 f1 z1; do n=$((n + 1)); sed -i "s/^queued: .*/queued: ${today}T00:0$n:00Z/" "$(item queued "$s")"; done
  jq '.on = true | .lag_places = 10 | del(.classes[].min_live)' "$REPO_ROOT/.config/fleet-dispatch/classes.json" > "$SANDBOX/classes.json"
  # The floor is requested's 0.5, so feature is cut to 0.6 and both requested items go before it. Had
  # held research's 0 set the floor, both would be cut to 0.1 and f1 would go second.
  run bash -c "'$AQ' list --json --state queued | jq -r .slug | paste -sd' '"
  assert_success
  assert_output 'z1 r2 r3 f1'
}

# twinkling-soaring-hinton P5: notes sends a session's agent add to the outbox and exits 4. A board-only
# add from a session (a held follow-up) then has no row, and says so; the plan's own row and the
# item's own story row name their origin, so notes writes them directly.
@test "a session's held follow-up that notes inboxes (exit 4) is reported as inboxed, with no row" {
  story_notes
  unset AGENT_CALLER_FAKE
  echo 4 > "$NOTES_FIXTURE/story.rc"
  echo "inboxed: follow-up" > "$NOTES_FIXTURE/story.out"
  : > "$NOTES_FIXTURE/calls.log"
  rc=0; out=$("$AQ" add --project level --from shepherd --slug nudge "fix(menu): a filer's follow-up" 2>"$SANDBOX/err") || rc=$?
  assert_equal "$rc" 5
  assert_equal "$out" "inboxed nudge -> inbox"
  grep -qF "in the outbox" "$SANDBOX/err"
  run grep -c ' ptask level --agent start ' "$NOTES_FIXTURE/calls.log"
  assert_output 0
}

# ar-3684: notes shows a hand session's add the similar open rows and exits 5. The item has no row
# then, and the shortlist reaches the session so it can join one or file with --checked.
@test "a held follow-up that notes answers with a shortlist (exit 5) has no row and prints the shortlist" {
  story_notes
  unset AGENT_CALLER_FAKE
  echo 5 > "$NOTES_FIXTURE/story.rc"
  printf 'dm-4\t62\tagent\tfix(menu): the follow-up already filed\n' > "$NOTES_FIXTURE/story.out"
  : > "$NOTES_FIXTURE/calls.log"
  "$AQ" add --project level --from shepherd --slug nudge "fix(menu): a filer's follow-up" 2>"$SANDBOX/err" || true
  grep -qF "similar open rows" "$SANDBOX/err"
  grep -qF "dm-4" "$SANDBOX/err"
  run grep -c ' ptask level --agent start ' "$NOTES_FIXTURE/calls.log"
  assert_output 0
}

# ar-4657: the item's own story row refused with a shortlist (exit 5) queues nothing: a rowless item lands a
# PR no board row records (release-links). The session joins a row, or reruns with --checked, which notes takes.
@test "an add whose own story row notes answers with a shortlist (exit 5) queues nothing; --checked files it" {
  story_notes
  unset AGENT_CALLER_FAKE
  echo 5 > "$NOTES_FIXTURE/story.rc"
  printf 'dm-4\t62\tagent\tfix(menu): the work already filed\n' > "$NOTES_FIXTURE/story.out"
  rc=0; "$AQ" add --project level --running --want human --slug mine "fix(menu): the session's own work" 2>"$SANDBOX/err" || rc=$?
  assert_equal "$rc" 7
  grep -qF "dm-4" "$SANDBOX/err"
  grep -qF "mine is not queued" "$SANDBOX/err"
  grep -qF -- "--checked" "$SANDBOX/err"
  run "$AQ" show mine
  assert_failure
  rm "$NOTES_FIXTURE/story.rc"
  : > "$NOTES_FIXTURE/calls.log"
  run "$AQ" add --project level --running --want human --checked dm-4 --slug mine "fix(menu): the session's own work"
  assert_success
  run grep -F -- "--agent add" "$NOTES_FIXTURE/calls.log"
  assert_output --partial " --checked=dm-4 -- "
  run grep -x 'row: level:lv-9' "$(item running mine)"
  assert_success
}

@test "a story row for work already on the ledger and a plan's rows name their origin, new work and a want name none" {
  story_notes
  unset AGENT_CALLER_FAKE
  : > "$NOTES_FIXTURE/calls.log"
  run "$AQ" add --project level --slug own --running "feat(menu): own row"
  assert_success
  assert_called "ptask level --agent add --origin agent-queue -- feat(menu): own row"
  # NEGATIVE CONTROL: a queued add is new work, so its row names no origin and the daily cap judges it by its writer
  : > "$NOTES_FIXTURE/calls.log"
  run "$AQ" add --project level --slug later --from human "feat(menu): later row"
  assert_success
  assert_called "ptask level --agent add -- feat(menu): later row #high"
  # A queued add that continues work already on the ledger names it (story_owed): agent-land's
  # merge-owed step, dispatch's validate or adopt of an open PR.
  : > "$NOTES_FIXTURE/calls.log"
  AGENT_CALLER_FAKE='{"kind":"land"}' run "$AQ" add --project level --slug deploy-1 --from item:own "chore(deploy): restart it"
  assert_success
  assert_called "ptask level --agent add --origin agent-queue -- chore(deploy): restart it #high"
  for f in auto:validate auto:adopt; do
    : > "$NOTES_FIXTURE/calls.log"
    AGENT_CALLER_FAKE='{"kind":"dispatch"}' run "$AQ" add --project level --slug "owed-${f#auto:}" --from "$f" "chore(menu): owed by $f"
    assert_success
    assert_called "ptask level --agent add --origin agent-queue -- chore(menu): owed by $f #high"
  done
  # NEGATIVE CONTROL: an epic's verify add is new work, so the cap holds its row (the 2026-11-29 side door).
  : > "$NOTES_FIXTURE/calls.log"
  AGENT_CALLER_FAKE='{"kind":"dispatch"}' run "$AQ" add --project level --slug verify-1 --from auto:epics --tags verify "check(epics): verify it"
  assert_success
  assert_called "ptask level --agent add -- check(epics): verify it #high"
  printf '# P\n\n## Phases\n\n- [ ] one\n' > "$SANDBOX/orig.md"
  : > "$NOTES_FIXTURE/calls.log"
  run "$AQ" add --plan "$SANDBOX/orig.md" --project level --from auto:plans --priority low
  assert_failure 5
  run grep -- '--agent add' "$NOTES_FIXTURE/calls.log"
  assert_output --partial " --origin plan -- "
  # A filer that does name one keeps it.
  assert_output --partial "one (P1, P) #low"
}

@test "a plan phase after a live item with an open PR is stacked: no hold, stacked_on names the PR; closed unmerged it is a dead hold (ar-3852)" {
  stack_gh
  printf '# P\n' > "$SANDBOX/p.md"
  "$AQ" add --project game --slug base --running "a"
  legacy second "after: base" --project game "Phase 2 of the plan $SANDBOX/p.md: b"
  legacy hand "after: base" --project game "b, once base lands"
  # No PR yet: the dependency is live, so second waits.
  run bash -c "'$AQ' list --json | jq -r 'select(.slug == \"second\") | .hold'"
  assert_output "after base"
  # open_pr: is what agent-land records while the PR is open.
  "$AQ" set base open_pr=Org/game#7
  run bash -c "'$AQ' list --json | jq -r 'select(.slug == \"second\") | \"[\\(.hold // \"\")] \\(.stacked_on)\"'"
  assert_output "[] base=Org/game#7"
  [ "$("$AQ" next --json | jq -r .slug)" = second ]
  # NEGATIVE CONTROL: an item that is no plan phase waits for the close, open PR or not (ar-4537).
  run bash -c "'$AQ' list --json | jq -r 'select(.slug == \"hand\") | \"\\(.hold) \\(.stacked_on // \"none\")\"'"
  assert_output "after base none"
  # NEGATIVE CONTROL: the PR closing unmerged takes the stack away, the hold is live again.
  echo CLOSED > "$SANDBOX/pr-7"
  AGENT_QUEUE_PR_TTL=0 run bash -c "'$AQ' list --json | jq -r 'select(.slug == \"second\") | \"\\(.hold) \\(.stacked_on // \"none\")\"'"
  assert_output "after base none"
  # A dependency that closed failed stays a dead hold, whatever it recorded.
  echo OPEN > "$SANDBOX/pr-7"
  "$AQ" move base done --status failed
  run bash -c "'$AQ' list --json | jq -r 'select(.slug == \"second\") | .hold'"
  assert_output --partial "after base closed failed, dead"
}

@test "gate after/<row-id> clears as stacked for a plan phase's row while the row's item has an open PR, and says which (ar-3852)" {
  stack_gh
  printf '# P\n' > "$SANDBOX/p.md"
  "$AQ" add --project game --slug base --running "a"
  "$AQ" set base row=level:ar-2
  "$AQ" set base open_pr=Org/game#7
  st() { jq -r 'select(.tag == "after/ar-2") | "\(.state)|\(.why)|\(.stack)"' <<<"$output"; }
  jq -n --arg d "Phase 2 of the plan $SANDBOX/p.md: b" '{rows: [{id: "ar-1", state: "open", tags: ["after/ar-2"], details: [$d]},
    {id: "ar-2", state: "doing", tags: []}], done: []}' > "$NOTES_FIXTURE/board.json"
  run "$AQ" gate --json --all
  assert_success
  assert_equal "$(st)" "clear|stacked on Org/game#7|base"
  # NEGATIVE CONTROLS: a row that is no plan phase carrying the same tag waits for the close (ar-4537),
  # so the tag stays pending; so does the tag asked alone with no phase's add under way.
  jq '.rows += [{id: "ar-3", state: "open", tags: ["after/ar-2"], details: ["land it once base lands"]}]' "$NOTES_FIXTURE/board.json" > "$SANDBOX/b.json"
  mv "$SANDBOX/b.json" "$NOTES_FIXTURE/board.json"
  run "$AQ" gate --json --all
  assert_failure 3
  assert_equal "$(st)" "pending|after ar-2 (open; its item's open PR Org/game#7 is a base only for a plan phase)|"
  run "$AQ" gate --json after/ar-2
  assert_failure 3
  assert_equal "$(st)" "pending|after ar-2 (open; its item's open PR Org/game#7 is a base only for a plan phase)|"
  # With no open PR the row is plain pending.
  "$AQ" set base open_pr=
  run "$AQ" gate --json after/ar-2
  assert_failure 3
  assert_equal "$(st)" "pending|after ar-2 (open)|"
}

@test "a plan phase is not stacked on an open PR in another project's repo: its worktree has no such commit, so it holds for the close (ar-5124)" {
  stack_gh
  printf '# P\n' > "$SANDBOX/p.md"
  "$AQ" add --project game --slug base --running "a"
  "$AQ" set base open_pr=Org/app#7
  legacy second "after: base" --project game "Phase 2 of the plan $SANDBOX/p.md: b"
  run bash -c "'$AQ' list --json | jq -r 'select(.slug == \"second\") | \"\\(.hold) \\(.stacked_on // \"none\")\"'"
  assert_output "after base none"
  # The add under way has no file yet: the same rule holds it.
  run "$AQ" add --project game --slug third --running --after base "Phase 3 of the plan $SANDBOX/p.md: c"
  assert_failure
  assert_output --partial "waits on after base"
  # NEGATIVE CONTROL: the same PR number in the project's own repo stacks.
  "$AQ" set base open_pr=Org/game#7
  run bash -c "'$AQ' list --json | jq -r 'select(.slug == \"second\") | \"[\\(.hold // \"\")] \\(.stacked_on)\"'"
  assert_output "[] base=Org/game#7"
}

@test "an after: on two items that each have an open PR stays held: one worktree has one base (ar-3852)" {
  stack_gh
  echo OPEN > "$SANDBOX/pr-8"
  "$AQ" add --project game --slug base-a --running "a"
  "$AQ" add --project game --slug base-b --running "b"
  "$AQ" set base-a open_pr=Org/game#7
  "$AQ" set base-b open_pr=Org/game#8
  legacy second "after: base-a base-b" --project game "c"
  run bash -c "'$AQ' list --json | jq -r 'select(.slug == \"second\") | \"\\(.hold) \\(.stacked_on // \"none\")\"'"
  assert_output "after base-a base-b none"
}

@test "fm_get and fm_body given no file return at once, never reading the caller's stdin (ar-3455)" {
  # An awk operand of "" reads stdin, and a tool shell's stdin never closes: a lookup that came back empty hung a local run.
  # The stand-in is a fifo held open for read and write on fd 4: no writer process to outlive the test or hold bats' fd 3.
  fns="$(sed -n '/^fm_get() {/,/^}/p' "$REPO_ROOT/.local/lib/frontmatter.sh"; sed -n '/^fm_body() {/p' "$REPO_ROOT/.local/src/agent-queue/lib/core.sh")"
  mkfifo "$BATS_TEST_TMPDIR/open-stdin"
  exec 4<>"$BATS_TEST_TMPDIR/open-stdin"
  run timeout 10 bash -c "$fns"'; declare -F fm_get fm_body >/dev/null && [ -z "$(fm_get "" slug)" ] && [ -z "$(fm_body "")" ]' <&4
  exec 4>&-
  assert_success
}

@test "ar-4349: a session's urgent plan queues at high; the human's own add, a red plan and dispatch's promote keep urgent" {
  story_notes; echo 1 > "$NOTES_FIXTURE/story.seq"
  printf '## Phases\n\n- [ ] P1 One (independent)\n- [ ] P2 Two (independent)\n' > "$SANDBOX/u.md"
  CLAUDE_CODE_SESSION_ID=sid-a AGENT_QUEUE_START=0 run "$AQ" add --plan "$SANDBOX/u.md" --project level --priority urgent --slug sess
  assert_success
  assert_output --partial "a session's plan queues at high at most"
  [ "$(field "$(item queued sess-p1)" priority)" = high ]
  [ "$(field "$(item queued sess-p2)" priority)" = high ]
  cp "$SANDBOX/u.md" "$SANDBOX/r.md"; cp "$SANDBOX/u.md" "$SANDBOX/h.md"
  AGENT_QUEUE_ITEM=u1 AGENT_QUEUE_START=0 run "$AQ" add --plan "$SANDBOX/r.md" --project level --priority urgent --tags red --slug red
  assert_success
  [ "$(field "$(item queued red-p1)" priority)" = urgent ]
  cp "$SANDBOX/u.md" "$SANDBOX/b.md"
  AGENT_QUEUE_ITEM=u1 AGENT_QUEUE_START=0 run "$AQ" add --plan "$SANDBOX/b.md" --project level --priority urgent --from board:level:lv-9 --slug promo
  assert_success
  [ "$(field "$(item queued promo-p1)" priority)" = urgent ]
  # NEGATIVE CONTROL: the same urgent plan with no session around it (the human's own) keeps urgent on every phase.
  AGENT_QUEUE_START=0 run "$AQ" add --plan "$SANDBOX/h.md" --project level --priority urgent --slug hand
  assert_success
  refute_output --partial "queues at high at most"
  [ "$(field "$(item queued hand-p1)" priority)" = urgent ]
  [ "$(field "$(item queued hand-p2)" priority)" = urgent ]
}

@test "ar-3011: the queue ranks an item by its open board row's priority; a red keeps its own, a cleanup item on a #low row ranks high" {
  story_notes
  row_item retagged-down level:lv-1 high
  row_item retagged-up level:lv-2 low
  row_item red level:lv-3 low "red cause:x"
  row_item cleanup level:lv-4 high cleanup
  row_item gone level:lv-5 high
  jq -n '{rows: [{project: "level", id: "lv-1", state: "open", priority: "low"},
                 {project: "level", id: "lv-2", state: "doing", priority: "urgent"},
                 {project: "level", id: "lv-3", state: "open", priority: "low"},
                 {project: "level", id: "lv-4", state: "open", priority: "low"}]}' > "$NOTES_FIXTURE/board.json"
  run bash -c "'$AQ' list --json | jq -r '\"\(.slug) \(.priority)\"'"
  assert_success
  # The red goes first at its own low; lv-5 is on no open row, so it keeps its own high.
  assert_output $'red low\nretagged-up urgent\ncleanup high\ngone high\nretagged-down low'
  [ "$("$AQ" next --json | jq -r .slug)" = red ]
  # A real board (4,700 rows on 11-21) is past the argument limit as a whole map: only the rows items
  # work are bound, so the order still reads them.
  jq --argjson n 9000 '.rows += [range($n) | {project: "level", id: "lv-x\(.)", state: "open", priority: "high"}]' \
    "$NOTES_FIXTURE/board.json" > "$NOTES_FIXTURE/big.json" && mv "$NOTES_FIXTURE/big.json" "$NOTES_FIXTURE/board.json"
  run bash -c "'$AQ' list --json | jq -r '\"\(.slug) \(.priority)\"'"
  assert_success
  assert_output $'red low\nretagged-up urgent\ncleanup high\ngone high\nretagged-down low'
  # An item on a row by its from: board: alone, and a waiting one, rank by their rows among the 9,000.
  row_item boarded level:lv-x5 low
  sed -i -e '/^row: /d' -e 's/^from: session$/from: board:level:lv-x5/' "$(item queued boarded)"
  row_item parked level:lv-2 low
  mkdir -p "$AGENT_QUEUE_DIR/waiting" && mv "$(item queued parked)" "$AGENT_QUEUE_DIR/waiting/"
  run bash -c "'$AQ' list --json | jq -r 'select(.slug == \"boarded\" or .slug == \"parked\") | \"\(.slug) \(.priority)\"' | sort"
  assert_output $'boarded high\nparked urgent'
  rm "$(item queued boarded)" "$AGENT_QUEUE_DIR"/waiting/*parked.md
  # NEGATIVE CONTROL: a board notes cannot read ranks every item by its own line, as before.
  rm "$NOTES_FIXTURE/board.json"
  run bash -c "'$AQ' list --json | jq -r '\"\(.slug) \(.priority)\"'"
  assert_output $'red low\nretagged-down high\ncleanup high\ngone high\nretagged-up low'
}

@test "ar-4885: an item on a #normal row takes the row's normal, the queue's own word for it" {
  story_notes
  row_item on-normal level:lv-1 low
  jq -n '{rows: [{project: "level", id: "lv-1", state: "open", priority: "normal"}]}' > "$NOTES_FIXTURE/board.json"
  run bash -c "'$AQ' list --json | jq -r '\"\(.slug) \(.priority)\"'"
  assert_success
  # NEGATIVE CONTROL: the item's own low is not what it reads; the row's normal is, no longer mapped to high.
  assert_output 'on-normal normal'
}

@test "ar-3011: bump and set priority= write the item's row, which the order reads; an item with no row writes none" {
  story_notes
  row_item rowed level:lv-1 high
  "$AQ" add --project game --slug plain "plain" >/dev/null
  : > "$NOTES_FIXTURE/calls.log"
  run "$AQ" bump rowed urgent
  assert_success
  run grep -c -- '--profile bnb ptask level --agent tag --add urgent lv-1' "$NOTES_FIXTURE/calls.log"
  assert_output 1
  run "$AQ" set rowed priority=low
  assert_success
  grep -q -- 'ptask level --agent tag --add low lv-1' "$NOTES_FIXTURE/calls.log"
  [ "$(field "$(item queued rowed)" priority)" = low ]
  run "$AQ" set rowed priority=soon
  assert_failure
  assert_output --partial "urgent, high, normal or low"
  # NEGATIVE CONTROL: an item with no row has only its own line to change.
  : > "$NOTES_FIXTURE/calls.log"
  "$AQ" bump plain low >/dev/null
  run grep -c ' tag ' "$NOTES_FIXTURE/calls.log"
  assert_output 0
}

@test "ar-3011: the human's add that links a filed row gives it the --priority it names; one with no --priority, or a session's, leaves the row's" {
  story_notes
  run "$AQ" add --project level --row lv-7 --priority urgent --slug linked "work lv-7"
  assert_success
  grep -q -- 'ptask level --agent tag --add urgent lv-7' "$NOTES_FIXTURE/calls.log"
  : > "$NOTES_FIXTURE/calls.log"
  run "$AQ" add --project level --row lv-8 --running --slug mine "work lv-8"
  assert_success
  # NEGATIVE CONTROL: a session's add names a priority every time, so its low never demotes the row.
  CLAUDE_CODE_SESSION_ID=sid-a AGENT_QUEUE_START=0 run "$AQ" add --project level --row lv-9 --priority low --slug sess "work lv-9"
  assert_success
  run grep -c ' tag ' "$NOTES_FIXTURE/calls.log"
  assert_output 0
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
  assert_output --partial "held l1 -> level:lv-9 (#after/lv-9)"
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
  assert_output --partial "held l5 -> level:lv-9 (#after/lv-9)"
}

@test "a hand add --after an item running with an open PR is held on its row until that item closed ok; a plan phase's or validate item's add stacks; a landing follow-up waits on it too (ar-4537)" {
  story_notes; stack_gh
  # The incident: base came from the board (no row: line), runs with an open PR recorded (a partial
  # landing leaves its other PRs so), and the human's own session adds a landing after it.
  "$AQ" add --project level --slug base --from board:level:lv-1 "a" >/dev/null
  "$AQ" move base running >/dev/null
  "$AQ" set base pr=Org/game#7 >/dev/null
  unset AGENT_CALLER_FAKE
  export CLAUDE_CODE_ENTRYPOINT=cli
  : > "$NOTES_FIXTURE/calls.log"
  run "$AQ" add --project level --row lv-5 --after base --slug hand "chore(x): land lv-5 after base lands"
  assert_failure 5
  assert_output --partial "held hand -> level:lv-5 (#after/lv-1)"
  [ -z "$(ls "$AGENT_QUEUE_DIR"/queued/*-hand.md 2>/dev/null)" ] || fail "the held add wrote an item"
  run grep -c "fleet-dispatch start" "$NOTES_FIXTURE/calls.log"
  assert_output 0
  # NEGATIVE CONTROL: a plan phase's add with the same after: builds on base's PR, so it queues stacked.
  printf '# P\n' > "$SANDBOX/p.md"
  run env CLAUDE_CODE_ENTRYPOINT= "$AQ" add --project level --after base --slug phase "Phase 2 of the plan $SANDBOX/p.md: b"
  assert_success
  assert_equal "$("$AQ" show phase --json | jq -r '"\(.hold // "")|\(.stacked_on)"')" "|base=Org/game#7"
  # So does fleet-dispatch validate's item, which reviews base's open PR before it lands (ar-1689).
  run env AGENT_CALLER_FAKE='{"kind":"dispatch"}' AGENT_QUEUE_START=0 CLAUDE_CODE_ENTRYPOINT= "$AQ" add --project level --slug validate-base --after base --tags validate --from auto:validate "review PR 7"
  assert_success
  assert_equal "$("$AQ" show validate-base --json | jq -r '"\(.hold // "")|\(.stacked_on)"')" "|base=Org/game#7"
  # The phase's landing follow-up waits on base too: a landing is no plan phase.
  "$AQ" set phase pr=Org/game#8 >/dev/null
  run env AGENT_QUEUE_ITEM=phase CLAUDE_CODE_ENTRYPOINT= "$AQ" add --project level --priority low --slug l1 "land PR 8"
  assert_failure 5
  assert_output --partial "(#after/lv-1)"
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
  "$AQ" move w1 waiting
  "$AQ" move w1 review
  [ ! -e "$wake" ] || fail "a set or a move to running, waiting or review wrote a wake"
  "$AQ" move w1 done --status ok
  grep -q 'item-moved w1' "$wake" || fail "a close wrote no wake"
  rm -f "$wake"
  "$AQ" add --running --project game --slug w2 "w2"
  [ ! -e "$wake" ] || fail "an add of a running item wrote a wake"
  "$AQ" add --project game --slug w3 "w3"
  rm -f "$wake"
  "$AQ" cancel w3 --why "not wanted"
  grep -q 'w3' "$wake" || fail "a cancel wrote no wake"
}

# watch_fixture <slug> <tags> <title>: a running item, and a watch-companion-loop stub that logs each call,
# in watch.log (calls.log is the fleet-dispatch stub), whether the queue lock was free then, and exits NOTES_FIXTURE/watch.rc.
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

@test "a listing that reads done/ lets the shared lock go before it reads the done index, so a writer is not held off by done/'s size (ar-5532)" {
  "$AQ" add --project game --slug live "one item"
  # A done file that is a fifo: the index (queue_index done) blocks at it until this test writes, so the test knows
  # where the reader is and never sleeps. --date lists one other day's done file, which makes the listing read the index.
  d="$AGENT_QUEUE_DIR/done/2026-11-07"
  mkdir -p "$d" "$AGENT_QUEUE_DIR/done/2026-11-05"
  printf 'slug: shown\nstatus: ok\nfinished: 2026-11-05T00:00:00\n---\nshown\n' > "$AGENT_QUEUE_DIR/done/2026-11-05/20261105-000000-shown.md"
  mkfifo "$d/20261107-000000-old.md"
  "$AQ" list --json --state all --date 2026-11-05 > "$SANDBOX/all.json" &
  lister=$!
  # The writer is its own bounded process, so a listing that never reaches the fifo fails the test at the timeout, not the CI job.
  # Its open returns once the reader has the fifo, so the reader is past the lock it takes for the active states: an exclusive
  # taker gets in. It feeds the reader after the check, so a failed check still lets the reader exit. The feed ends at
  # "---": bash's printf writes a line at a time, and header_rows closes the file at "---", so a line after it can hit a
  # closed fifo and kill the writer with SIGPIPE (141).
  timeout 60 bash -c 'exec 3> "$1"; if flock -n -x "$2" true; then echo free; else echo held; fi > "$3"
    printf "slug: old\nstatus: ok\nfinished: 2026-11-07T00:00:00\n---\n" >&3' _ "$d/20261107-000000-old.md" "$AGENT_QUEUE_DIR/.lock" "$SANDBOX/lock-state"
  wait "$lister"
  [ "$(cat "$SANDBOX/lock-state")" = free ] || fail "the shared lock was held while the done index was read (or the listing never reached it)"
  run jq -rs 'map(.slug) | sort | join(",")' "$SANDBOX/all.json"
  assert_output live,shown
}

@test "backfill-outcome reads the done files without the queue lock, so a writer is not held off while it reads (ar-5532)" {
  # A done file that is a fifo: the read of every file blocks at it until this test writes, so the test knows where the
  # reader is and never sleeps. The writer is its own bounded process, so a backfill that never reaches the fifo fails
  # the test at the timeout, not the CI job. It feeds the reader after the check, so a failed check still lets it exit.
  # The feed ends at "---", as the listing test's does; backfill-outcome reads to EOF, so the body line was only unneeded.
  d="$AGENT_QUEUE_DIR/done/$(date +%F)"
  mkdir -p "$d"
  mkfifo "$d/20261107-000000-old.md"
  "$AQ" backfill-outcome > "$SANDBOX/bf.out" &
  backfill=$!
  timeout 60 bash -c 'exec 3> "$1"; if flock -n -x "$2" true; then echo free; else echo held; fi > "$3"
    printf "slug: old\nstatus: ok\nfinished: 2026-11-07T00:00:00\noutcome: no-pr\n---\n" >&3' _ "$d/20261107-000000-old.md" "$AGENT_QUEUE_DIR/.lock" "$SANDBOX/lock-state" || kill "$backfill"
  wait "$backfill" || true
  [ "$(cat "$SANDBOX/lock-state" 2>/dev/null)" = free ] || fail "the queue lock was held while backfill-outcome read the done files (or it never reached them)"
  assert_equal "$(cat "$SANDBOX/bf.out")" "$(sed -n 1p "$SANDBOX/bf.out")"
  grep -q '^stamped [0-9]* of 1 done items since' "$SANDBOX/bf.out"
}

@test "a writer gets in within LOCK_WAIT under 16 overlapping shared readers, each stalled in its sizes read (ar-5532)" {
  "$AQ" add --project game --slug one "one item" >/dev/null
  "$AQ" add --project game --slug two "two item" >/dev/null
  # Every reader stalls in `notes board` (sizing_join, the --points join hub and agent-web read), so all 16
  # overlap: the stub says it is in on a fifo the test holds open read-write (the open never blocks), then
  # waits on go.lock, which the test holds until the writer is done. Events, not timing; the stub's flock -w
  # is a guard, so a reader the test never releases cannot outlive the run.
  mkfifo "$SANDBOX/in.fifo"
  sed -i "2i [ \"\$1\" != board ] || { echo in > '$SANDBOX/in.fifo'; flock -s -w 60 '$SANDBOX/go.lock' true; echo '{\"rows\": [], \"done\": []}'; exit 0; }" "$SANDBOX/bin/notes"
  exec 5<> "$SANDBOX/in.fifo" 6> "$SANDBOX/go.lock"
  flock 6
  local i readers=()
  for i in $(seq 8); do
    "$AQ" show one --json --points > "$SANDBOX/show.$i" 3>&- 5>&- 6>&- &
    readers+=($!)
    "$AQ" list --json --points > "$SANDBOX/list.$i" 3>&- 5>&- 6>&- &
    readers+=($!)
  done
  for i in $(seq 16); do read -t 60 -r -u 5 _ || { flock -u 6; fail "only $((i - 1)) of 16 readers reached their sizes read"; }; done
  # All 16 are mid-read. A writer must not wait on any of them: one LOCK_WAIT of 2 s, under a guard.
  AGENT_QUEUE_LOCK_WAIT=2 run timeout 20 "$AQ" set two note=written 3>&- 5>&- 6>&-
  flock -u 6; exec 6>&-
  for i in "${readers[@]}"; do wait "$i"; done
  exec 5>&-
  assert_success
  [ "$(field "$(item queued two)" note)" = written ]
  for i in $(seq 8); do
    [ "$(jq -r .slug "$SANDBOX/show.$i")" = one ] || fail "show reader $i read: $(cat "$SANDBOX/show.$i")"
    [ "$(jq -sr 'map(.slug) | sort | join(",")' "$SANDBOX/list.$i")" = one,two ] || fail "list reader $i read: $(cat "$SANDBOX/list.$i")"
  done
}

@test "a child a lock holder starts does not keep .lock open: fuser on .lock lists only the holder (ar-5532)" {
  command -v fuser >/dev/null || skip "no fuser"
  # Every notes call asks fuser who has .lock open. The add records its event (item_event's notes ingest record)
  # under the exclusive lock, so there the holder ($PPID) must be listed; no notes call may ever be, since an
  # inherited fd 8 (and a detached child of it, such as lab-refresh) would keep .lock held after its holder let go.
  story_notes
  sed -i "2i printf '%s %s %s-%s :%s\\\\n' \"\$\$\" \"\$PPID\" \"\$1\" \"\${2-}\" \"\$(fuser \"\$AGENT_QUEUE_DIR/.lock\" 2>/dev/null)\" >> '$SANDBOX/holders'" "$SANDBOX/bin/notes"
  run "$AQ" add --running --project game --row lv-2 --slug held "feat(menu): the row's work"
  assert_success
  grep -q ' ingest-record :' "$SANDBOX/holders" || fail "the add recorded no event: $(cat "$SANDBOX/holders")"
  local self parent call pids
  while read -r self parent call pids; do
    [ "$call" != ingest-record ] || [[ " ${pids#:} " == *" $parent "* ]] || fail "the holder $parent did not have .lock open: ${pids#:}"
    [[ " ${pids#:} " != *" $self "* ]] || fail "notes $call ($self) kept .lock open: ${pids#:}"
  done < "$SANDBOX/holders"
}

@test "a start at add sets, moves, claims and records its run on one file in running, the new session's show between (plan cheerful-stardust P12)" {
  # fleet-dispatch start's queue writes in its order (start_record's set and move, the claim, lane_log's
  # lane_run), the launched session's preflight show first, as wt new starts it before the record.
  export AQ
  cat > "$SANDBOX/bin/fleet-dispatch" <<'STUB'
#!/usr/bin/env bash
echo "fleet-dispatch $*" >> "$NOTES_FIXTURE/calls.log"
i=$3
AGENT_QUEUE_LOCK_WAIT=1 "$AQ" show "$i" --json >/dev/null &&
  "$AQ" set "$i" session=lab:agent-1 account=main origin=hand model=opus agent=claude routed= >/dev/null &&
  "$AQ" move "$i" running >/dev/null &&
  "$AQ" claim "$i" --sid sid-s >/dev/null &&
  "$AQ" set "$i" lane_run=run1 >/dev/null
STUB
  chmod +x "$SANDBOX/bin/fleet-dispatch"
  run "$AQ" add --project game --mode plan --slug p1 "plan this"
  assert_success
  assert_called 'fleet-dispatch start --item p1'
  refute_output --partial 'could not start now'
  [ -z "$(ls "$AGENT_QUEUE_DIR"/queued/*-p1.md 2>/dev/null)" ] || fail "a copy of p1 is still queued"
  f="$(item running p1)"
  [ "$(field "$f" session)" = lab:agent-1 ]
  [ "$(field "$f" sessions)" = sid-s ]
  [ "$(field "$f" lane_run)" = run1 ]
  [ -n "$(field "$f" started)" ]
}

@test "an item in two active states stops every command that resolves it, naming both files, and writes neither; one copy again works (plan cheerful-stardust P12)" {
  "$AQ" add --project game --slug twin "one item"
  q="$(item queued twin)"
  "$AQ" move twin running >/dev/null
  r="$(item running twin)"
  # the stale copy a rewrite renamed back after the move (P0's start, 2026-11-29)
  cp -- "$r" "$q"
  run "$AQ" set twin note=x
  assert_failure
  assert_output --partial 'twin is one item in 2 active files'
  assert_output --partial "$q"
  assert_output --partial "$r"
  refute_output --partial 'twin: note=x'
  [ -z "$(field "$q" note)" ] && [ -z "$(field "$r" note)" ] || fail "a set wrote a copy of the twin"
  run "$AQ" claim twin --sid sid-t
  assert_failure
  [ -z "$(field "$q" sessions)" ] && [ -z "$(field "$r" sessions)" ] || fail "a claim wrote a copy of the twin"
  # an add asks whether the slug is queued through the same lookup: no third copy
  run "$AQ" add --project game --slug twin "again"
  assert_failure
  assert_equal "$(find "$AGENT_QUEUE_DIR" -name '*-twin.md' | wc -l)" 2
  rm -- "$q"
  run "$AQ" set twin note=x
  assert_success
  [ "$(field "$r" note)" = x ]
}

@test "an item write with no queue lock dies and writes nothing, and AQ_LOCKED or AQ_HELD from the environment takes no lock's place (plan cheerful-stardust P12)" {
  "$AQ" add --project game --slug solo "one item"
  f="$(item queued solo)"
  export AQ
  # The functions without the entry point: a write that holds no lock is refused before it touches the file.
  for w in 'fm_set "$1" note x' 'header_del "$1" priority' 'move_to "$1" running'; do
    run bash -c '. "$AQ"; '"$w" _ "$f"
    assert_failure
    assert_output --partial 'was to be written without the queue lock'
  done
  [ -z "$(field "$f" note)" ] && [ -n "$(field "$f" priority)" ] && [ -f "$f" ] || fail "an unlocked write reached $f"
  # A move under another holder's lock waits on it (75 at the wait's end), whatever its environment says.
  exec {held}>"$AGENT_QUEUE_DIR/.lock"
  flock -x "$held"
  AQ_LOCKED=1 AQ_HELD=excl AGENT_QUEUE_LOCK_WAIT=1 run "$AQ" move solo running {held}>&-
  exec {held}>&-
  assert_failure 75
  [ -f "$f" ] || fail "a move with AQ_LOCKED from the environment took no lock"
}

#!/usr/bin/env bats
# fleet-sessions queue items (lib/facts.sh): the item a session runs, carried_by, item_of, the asks an item holds and
# the rows an item hands off, joined to a session by id.
# The setup and fixtures every fleet_sessions_*.bats loads are in fleet_sessions/common.bash.
# shard-seconds: 39 (share of fleet_sessions.bats and fleet_sessions_part2.bats, 313.1 s and 150.7 s in main run 46508954763; tests/shard.sh reads it until main's table lists this file)

load 'common'

@test "a pending ask is NEEDS whatever the status; one still working past it reads carrying on" {
  # 2026-10-28: agent-12's ask sat 14h behind "WORKING busy", so it never reached the human.
  # Busy, or a gate shell under FLEET_SHELL_STALE_MIN, is what WORKING would call it with no ask.
  run b busy 0 1 0 0 1 0 0 - - - 1
  assert_output 'NEEDS 1 pending ask(s), carrying on'
  run b shell 0 2 0 5 1 3 0 - - - 1
  assert_output 'NEEDS 2 pending ask(s), carrying on'
  run b shell 0 1 0 30 1 0 0 - - - 1 - - - - gate
  assert_output 'NEEDS 1 pending ask(s), carrying on'
  # negative controls: a stale gate shell, a non-gate shell, a heavy child, idle, and a prompt
  run b shell 0 1 0 130 1 0 0 - - - 1 - - - - gate
  assert_output 'NEEDS 1 pending ask(s)'
  run b shell 0 1 0 30 1 0 0 - - - 1 - - - - none
  assert_output 'NEEDS 1 pending ask(s)'
  run b idle 0 1 1 0 1 0 0 - - - 1
  assert_output 'NEEDS 1 pending ask(s)'
  run b idle 0 1 0 0 1 0 0 - - - 1
  assert_output 'NEEDS 1 pending ask(s)'
  run b waiting 0 1 0 0 1 0 0 - - - 1
  assert_output 'NEEDS waiting on a prompt or permission'
}

@test "an item whose filed items run elsewhere is WORKING, not STALLED, and still keeps its window (ar-4015)" {
  # 2026-11-20: the coordinator hub/unity-core-playground:2 read STALLED "its item nightly-green-ucp-2823
  # is running here" while two fix sessions it filed carried the work.
  run b idle 0 0 0 30 1 0 0 - - - 1 - - - - - - - 'own:coord' - - - ucp-1,ucp-2
  assert_output 'WORKING clean, nothing on the branch, no plan file, its item coord is carried by live items: ucp-1,ucp-2'
  # the item is still its own running work: not finished, and the blocker stays for the close chain
  ! session_finished idle 0 0 0 30 1 0 0 - - - 1 - - - - - - - 'own:coord' - - - ucp-1
  run work_blockers '' idle 0 0 0 30 1 0 0 - - - 1 - - - - - - - 'own:coord'
  assert_output 'no plan file and nothing merged; its item coord is running here'
  # a merged PR with no plan, or a single-phase plan, the same
  run b idle 0 0 0 30 1 0 0 7 MERGED PASS 1 - - - - - - - 'own:coord' - - - ucp-1
  assert_output 'WORKING PR #7 merged, tree clean, its item coord is carried by live items: ucp-1'
  # every phase done or queued, and a merged PR: the same
  run b idle 0 0 0 30 1 0 0 7 MERGED PASS 1 - 2/2 - - - - - 'own:coord' - - - ucp-1
  assert_output 'WORKING PR #7 merged, tree clean, its item coord is carried by live items: ucp-1'
  # no carried items is the old read, and unlanded work still wins
  run b idle 0 0 0 30 1 0 0 - - - 1 - - - - - - - 'own:coord' - - - -
  assert_output 'STALLED clean, nothing on the branch, no plan file, its item coord is running here'
  run b idle 0 0 0 30 1 3 0 - - - 1 - - - - - - - 'own:coord' - - - ucp-1
  assert_output 'STALLED 3 dirty file(s), no PR'
}

@test "carried_by names the live items filed from a running item, only running ones in other sessions (ar-4015)" {
  local q
  q='{"slug":"coord","state":"running","sessions":"sidA"}
{"slug":"fix-1","state":"running","from":"item:coord","sessions":"sidB"}
{"slug":"fix-2","state":"waiting","from":"item:coord","sessions":"sidC"}
{"slug":"fix-8","state":"running","from":"item:coord","session":"lab:other"}
{"slug":"fix-9","state":"running","from":"item:coord","session":"lab:me"}
{"slug":"fix-3","state":"done","from":"item:coord","sessions":"sidD"}
{"slug":"fix-4","state":"queued","from":"item:coord"}
{"slug":"fix-5","state":"running","from":"item:coord-other","sessions":"sidE"}
{"slug":"fix-6","state":"running","from":"item:coord","sessions":"sidA"}
{"slug":"fix-7","state":"running","from":"board:p:x","sessions":"sidF"}'
  run carried_by "$q" sidA own:coord lab:me
  assert_output 'fix-1,fix-8'
  run carried_by "$q" sidA own:other lab:me
  [ "$output" = - ]
  run carried_by "$q" sidA 'moved:coord moved on (done)' lab:me
  [ "$output" = - ]
}

@test "a running item whose recorded PR is open elsewhere carries the session: WORKING, not STALLED (ar-3580)" {
  # 2026-11-19: ucp-671's PR #2506 rode agent-37's branch, in train #2919, and agent-15's idle session read STALLED
  CACHE="$SANDBOX/pass"; mkdir -p "$CACHE"
  printf 'agent-37-x\t2506\tOPEN\tPASS\tabc\t-\t\nold\t2400\tMERGED\tPASS\tdef\t-\t\nred\t2407\tOPEN\tFAIL\tghi\t-\t\n' > "$LEDGER_DIR/prs.tsv"
  printf 'b\t9\tOPEN\tPENDING\tjkl\t-\t\n' > "$LEDGER_DIR/prs_o_s.tsv"
  local q='{"slug":"ucp-671","state":"running","sessions":"sidA","open_pr":"o/r#2506"}
{"slug":"ucp-672","state":"running","sessions":"sidA","pr":"o/r#2400"}
{"slug":"ucp-673","state":"running","sessions":"sidA","pr":"o/r#2506 o/s#9 o/r#2400","open_pr":"o/r#2506"}
{"slug":"ucp-675","state":"running","sessions":"sidA","pr":"o/r#2407"}
{"slug":"ucp-674","state":"done","sessions":"sidC","pr":"o/r#2506"}'
  run item_open_prs "$q" ucp-671
  assert_output 'o/r#2506'
  # both fields, several refs and a second repo: each open one once; a merged one drops
  run item_open_prs "$q" ucp-673
  assert_output 'o/r#2506,o/s#9'
  # only the slugs passed count, never every running item: a merged PR, a red one, a done item, a stranger carry nothing
  for s in ucp-672 ucp-675 ucp-674 nope; do
    run item_open_prs "$q" "$s"
    [ "$output" = - ]
  done
  # a store that cannot answer carries nothing (the old STALLED read)
  rm -rf "$CACHE"; mkdir -p "$CACHE"; touch "$LEDGER_DIR/PRS_FAIL"
  run item_open_prs "$q" ucp-671
  [ "$output" = - ]
  # session_carried joins them with the items filed from it; only an own: answer reads the store
  q="$q"$'\n''{"slug":"fix-1","state":"running","from":"item:ucp-671","sessions":"sidB"}'
  rm -rf "$CACHE"; mkdir -p "$CACHE"; rm -f "$LEDGER_DIR/PRS_FAIL"
  run session_carried "$q" sidA own:ucp-671 lab:me ucp-671
  assert_output 'fix-1,o/r#2506'
  run session_carried "$q" sidA 'moved:ucp-671 moved on (done)' lab:me ucp-671
  [ "$output" = - ]
  # the bucket: carried by the open PR is WORKING; none is the old STALLED
  run b idle 0 0 0 30 1 0 0 - - - 1 - - - - - - - 'own:ucp-671' - - - 'o/r#2506'
  assert_output 'WORKING clean, nothing on the branch, no plan file, its item ucp-671 is carried by live items: o/r#2506'
  run b idle 0 0 0 30 1 0 0 - - - 1 - - - - - - - 'own:ucp-671' - - - -
  assert_output 'STALLED clean, nothing on the branch, no plan file, its item ucp-671 is running here'
}

@test "an idle clean lander is not carried by its own PR: DONE, and its close verdict reads now (ar-9777)" {
  # 2026-12-12..14: each lander agent-land refused on hold forgejo stopped, and its idle session read
  # "clean, nothing on the branch ... carried by live items: <its own PR>" for days, holding a dispatch slot.
  CACHE="$SANDBOX/pass"; mkdir -p "$CACHE"
  printf 'agent-9-x\t5801\tOPEN\tPASS\tabc\t-\t\n' > "$LEDGER_DIR/prs.tsv"
  local q='{"slug":"ar-9624","state":"running","sessions":"sidA","pr":"o/r#5801","pr_owner":"land","land_tries":"1 abc"}
{"slug":"ar-1","state":"running","sessions":"sidA","pr":"o/r#5801"}
{"slug":"ar-2","state":"review","sessions":"sidA","pr":"o/r#5801","pr_owner":"land"}' bkt blk
  # the lander's own PR is its own landing, not someone else's: it carries nothing
  run session_carried "$q" sidA own:ar-9624 lab:me ar-9624
  [ "$output" = - ]
  run item_landers "$q" ar-9624,ar-1,ar-2
  assert_output 'ar-9624'
  bkt="$(b idle 0 0 0 30 1 0 0 - - - 1 - - - - - - - own:ar-9624 - - - - - ar-9624)"
  [ "$bkt" = 'DONE clean, nothing on the branch, its lander item ar-9624 ended its turn: reap hands it back to own_parked_pr' ]
  blk="$(work_blockers '' idle 0 0 0 30 1 0 0 - - - 1 - - - - - - - own:ar-9624 - - - - - ar-9624)"
  [ -z "$blk" ]
  [ "$(verdict "$(jq -nc --arg b "${bkt%% *}" --arg k "$blk" '{bucket: $b, blockers: ($k | split("; ") | map(select(. != "")))}')" | cut -d: -f1)" = now ]
  session_finished idle 0 0 0 30 1 0 0 - - - 1 - - - - - - - own:ar-9624 - - - - - ar-9624
  # its one-shot plan's open phase is the landing the item carries: still DONE
  run b idle 0 0 0 30 1 0 0 - - - 1 0/1 'land it' - - - - - own:ar-9624 - - - - - ar-9624
  assert_output --partial 'DONE clean, nothing on the branch, its lander item ar-9624'
  run work_blockers '' idle 0 0 0 30 1 0 0 - - - 1 0/1 'land it' - - - - - own:ar-9624 - - - - - ar-9624
  assert_output ''
  # negative controls: a dirty tree, a branch ahead, a non-lander item beside it, and idle under the threshold still hold
  run b idle 0 0 0 30 1 2 0 - - - 1 - - - - - - - own:ar-9624 - - - - - ar-9624
  assert_output 'STALLED 2 dirty file(s), no PR'
  run work_blockers '' idle 0 0 0 30 1 0 3 - - - 1 - - - - - - - own:ar-9624 - - - - - ar-9624
  assert_output '3 file(s) not on the default branch, no PR; no plan file and nothing merged; its item ar-9624 is running here'
  run b idle 0 0 0 30 1 0 0 - - - 1 - - - - - - - own:ar-9624,ar-1 - - - - - ar-9624
  assert_output 'STALLED clean, nothing on the branch, no plan file, its item ar-1 is running here'
  run work_blockers '' idle 0 0 0 30 1 0 0 - - - 1 - - - - - - - own:ar-9624,ar-1 - - - - - ar-9624
  assert_output 'no plan file and nothing merged; its item ar-1 is running here'
  run b idle 0 0 0 5 1 0 0 - - - 1 - - - - - - - own:ar-9624 - - - - - ar-9624
  assert_output 'WORKING idle 5m'
  # its agent-land still running, in a background shell or detached, is the lander landing: WORKING, never DONE
  run b shell 0 0 0 30 1 0 0 - - - 1 - - - - queue - - own:ar-9624 - - - - - ar-9624
  assert_output --partial 'WORKING'
  run b idle 0 0 0 30 1 0 0 - - - 1 - - - - queue - - own:ar-9624 - - - - none ar-9624
  assert_output --partial 'WORKING'
  run work_blockers '' idle 0 0 0 30 1 0 0 - - - 1 - - - - queue - - own:ar-9624 - - - - none ar-9624
  assert_output --partial 'its item ar-9624 is running here'
}

@test "a green PR no one has touched past FLEET_GREEN_IDLE_MIN carries nothing: STALLED, so the shepherd nudges it" {
  # 2026-12-15: 17 green PRs sat 2 days after agent-land died on the private forge's 403; their sessions read WORKING
  CACHE="$SANDBOX/pass"; mkdir -p "$CACHE"
  local old fresh
  old=$(date -u -d '-5 hours' +%Y-%m-%dT%H:%M:%SZ) fresh=$(date -u -d '-10 minutes' +%Y-%m-%dT%H:%M:%SZ)
  printf 'a\t1\tOPEN\tPASS\th1\t-\t\t\t\t\t\t%s\nb\t2\tOPEN\tPASS\th2\t-\t\t\t\t\t\t%s\nc\t3\tOPEN\tPENDING\th3\t-\t\t\t\t\t\t%s\nd\t4\tOPEN\tPASS\th4\t-\t\ne\t5\tOPEN\tPASS\th5\t-\t\t\t\t\tq\t%s\nf\t6\tOPEN\tPASS\th6\t-\t\t\t\t\t\t%s\n' \
    "$old" "$fresh" "$old" "$old" "${old%Z}.123Z" > "$LEDGER_DIR/prs.tsv"
  local q='{"slug":"s1","state":"running","pr":"o/r#1"}
{"slug":"s2","state":"running","pr":"o/r#2"}
{"slug":"s3","state":"running","pr":"o/r#3"}
{"slug":"s4","state":"running","pr":"o/r#4"}
{"slug":"s5","state":"running","pr":"o/r#5"}
{"slug":"s6","state":"running","pr":"o/r#6"}'
  # green and idle 5h: no one lands it; fractional seconds in the time read the same
  for s in s1 s6; do
    run item_open_prs "$q" "$s"
    [ "$output" = - ]
  done
  # touched 10 min ago, checks still running however old, no time in the store, or in the merge queue: still carried
  for s in s2:2 s3:3 s4:4 s5:5; do
    run item_open_prs "$q" "${s%%:*}"
    assert_output "o/r#${s#*:}"
  done
  FLEET_GREEN_IDLE_MIN=600 run item_open_prs "$q" s1
  assert_output 'o/r#1'
}

@test "a queued <slug>-close item held by its at: time carries the open item, so the session is not STALLED (ar-4582)" {
  local q
  q='{"slug":"ar-4554","state":"running","sessions":"sidA"}
{"slug":"ar-4554-close","state":"queued","ready":"2099-01-01T00:00:00Z"}
{"slug":"ar-4555-close","state":"queued","ready":"2099-01-01T00:00:00Z"}
{"slug":"ar-4556-close","state":"done","ready":"2099-01-01T00:00:00Z"}
{"state":"queued"}'
  run carried_by "$q" sidA own:ar-4554 lab:me
  assert_output 'ar-4554-close'
  run carried_by "$q" sidA own:ar-4556 lab:me
  [ "$output" = - ]
  # a slugless queued row does not drop a running carrier
  q="$q"$'\n''{"slug":"fix-1","state":"running","from":"item:ar-4554","sessions":"sidB"}'
  run carried_by "$q" sidA own:ar-4554 lab:me
  assert_output 'ar-4554-close,fix-1'
  # every phase done or queued, a merged PR, and the close item held: WORKING, not the nudged STALLED
  run b idle 0 0 0 30 1 0 0 7 MERGED PASS 1 - 2/2 - - - - - 'own:ar-4554' - - - ar-4554-close
  assert_output 'WORKING PR #7 merged, tree clean, its item ar-4554 is carried by live items: ar-4554-close'
  # its at: time passed and it is still queued (starved), or it has no ready time: not carried
  q='{"slug":"ar-4554-close","state":"queued","ready":"2020-01-01T00:00:00Z"}
{"slug":"ar-4554-close","state":"queued"}'
  run carried_by "$q" sidA own:ar-4554 lab:me
  [ "$output" = - ]
}

@test "a merged side PR is not DONE while an item still runs here: every running item names the session" {
  # 2026-11-06: unity-core-playground-agent-6 merged #1922 for steam-untested-reason, read DONE and
  # was told to wind down while its own steam-beta-cut-1106 was running (three release.yml runs).
  local own='own:steam-beta-cut-1106' why='its item steam-beta-cut-1106 is running here'
  run b idle 0 0 0 30 1 0 0 1922 MERGED PASS 1 - - - - - - - "$own"
  assert_output "STALLED PR #1922 merged, tree clean, $why"
  ! session_finished idle 0 0 0 30 1 0 0 1922 MERGED PASS 1 - - - - - - - "$own"
  run work_blockers '' idle 0 0 0 30 1 0 0 1922 MERGED PASS 1 - - - - - - - "$own"
  assert_output "$why"
  # with every phase ticked the item is the one thing left open, and the reason says so
  run b idle 0 0 0 30 1 0 0 1922 MERGED PASS 1 - 2/2 - - - - - "$own"
  assert_output 'STALLED PR #1922 merged, tree clean, its item steam-beta-cut-1106 is still open with every phase done or queued'
  # the same with a single-phase plan, or the PR found only in the transcript
  run b idle 0 0 0 30 1 0 0 1922 MERGED PASS 1 - none - - - - - "$own"
  assert_output "STALLED PR #1922 merged, tree clean, $why"
  run b idle 0 0 0 30 1 0 0 - - - 1 - - - - - - '#1922' "$own"
  assert_output "STALLED clean, nothing on the branch, its PRs #1922 merged, $why"
  # a plan with a phase left still names that phase; a removed worktree has nothing left to land
  run b idle 0 0 0 30 1 0 0 1922 MERGED PASS 1 - 1/2 'P2' - - - - "$own"
  assert_output 'LANDED PR #1922 merged, tree clean, next phase: P2'
  run b idle 0 0 0 30 gone 0 0 - - - 1 - - - - - - - "$own"
  assert_output 'DONE its worktree was removed'
  # negative control: once its own item is done too (moved on), the merge is DONE
  run b idle 0 0 0 30 1 0 0 1922 MERGED PASS 1 - - - - - - - 'moved:steam-beta-cut-1106 moved on (done)'
  assert_output 'DONE PR #1922 merged, tree clean, no plan file, its PR landed'
  session_finished idle 0 0 0 30 1 0 0 1922 MERGED PASS 1 - - - - - - - 'moved:steam-beta-cut-1106 moved on (done)'
  # two running here: the row names the first (a side item coming or going is not a new fact),
  # the blockers name each, so `agent-queue move <slug>` gets a real slug
  run b idle 0 0 0 30 1 0 0 1922 MERGED PASS 1 - - - - - - - 'own:a,b'
  assert_output 'STALLED PR #1922 merged, tree clean, its item a is running here'
  run work_blockers '' idle 0 0 0 30 1 0 0 1922 MERGED PASS 1 - - - - - - - 'own:a,b'
  assert_output 'its item a is running here; its item b is running here'
  # item_of: the side item done, the release item running: own names the running one, and two
  # running here are both named
  local t=$'\t' start=1000
  run item_of "done${t}lab:s1${t}sid-9${t}steam-untested-reason${t}1500"$'\n'"running${t}lab:s1${t}sid-9${t}steam-beta-cut-1106${t}0" sid-9 lab:s1 1 "$start"
  assert_output 'own:steam-beta-cut-1106'
  run item_of "running${t}lab:s1${t}sid-9${t}a${t}0"$'\n'"running${t}lab:s1${t}sid-9${t}b${t}0" sid-9 lab:s1 1 "$start"
  assert_output 'own:a,b'
}

@test "an item parked in review owns its open PR: the session is DONE and finished, a running one still blocks" {
  # 2026-11-11: sessions that parked their item read "PR open" as unfinished, so wind-down refused
  # and fleet-dispatch's reap, which gives a red parked PR a fix-ci session once the session ends, never ran
  local v r='review:ucp-355 pr 9'
  for v in 'FAIL' 'PENDING' 'PASS'; do
    run b idle 0 0 0 30 1 0 2 9 OPEN "$v" 1 - - - - - - - "$r"
    assert_output 'DONE PR #9 parked for review, its item ucp-355 owns it'
    session_finished idle 0 0 0 30 1 0 2 9 OPEN "$v" 1 - - - - - - - "$r"
    [ -z "$(work_blockers '' idle 0 0 0 30 1 0 2 9 OPEN "$v" 1 - - - - - - - "$r")" ]
  done
  # a plan still decides: a phase left is LANDED and named, a ticked or queued one is DONE
  run b idle 0 0 0 30 1 0 2 9 OPEN FAIL 1 - 1/3 'Phase 2' - - - - "$r"
  assert_output 'LANDED PR #9 parked for review, its item ucp-355 owns it, next phase: Phase 2'
  run work_blockers '' idle 0 0 0 30 1 0 2 9 OPEN FAIL 1 - 1/3 'Phase 2' - - - - "$r"
  assert_output 'next phase: Phase 2'
  session_finished idle 0 0 0 30 1 0 2 9 OPEN FAIL 1 - 3/3 - - - - - "$r"
  session_finished idle 0 0 0 30 1 0 2 9 OPEN FAIL 1 - none - - - - - "$r"
  # negative controls: a running item, no item, another PR than the item's, dirt, or HEAD outside the PR
  run b idle 0 0 0 30 1 0 2 9 OPEN FAIL 1 - - - - - - - 'own:ucp-355'
  assert_output 'STALLED PR #9 CI red'
  run work_blockers '' idle 0 0 0 30 1 0 2 9 OPEN FAIL 1 - - - - - - - 'own:ucp-355'
  assert_output 'PR #9 open, CI FAIL; no plan file and nothing merged; its item ucp-355 is running here'
  ! session_finished idle 0 0 0 30 1 0 2 9 OPEN FAIL 1 - - - - - - - -
  run b idle 0 0 0 30 1 0 2 9 OPEN FAIL 1 - - - - - - - 'review:ucp-355 pr 5'
  assert_output 'STALLED PR #9 CI red'
  run b idle 0 0 0 30 1 0 2 9 OPEN FAIL 1 - - - - - - - 'review:ucp-355 pr -'
  assert_output 'STALLED PR #9 CI red'
  ! session_finished idle 0 0 0 30 1 3 2 9 OPEN FAIL 1 - - - - - - - "$r"
  ! session_finished idle 0 0 0 30 1 0 2 9 OPEN FAIL 0 - - - - - - - "$r"
  # parked with no PR open is not handed off: files off the branch are still its own
  run work_blockers '' idle 0 0 0 30 1 0 2 - - - 1 - - - - - - - "$r"
  assert_output '2 file(s) not on the default branch, no PR; no plan file and nothing merged'
  # a live waiter (gate or queue) keeps the open PR from being handed off: unfinished and blocked (ar-3923)
  local j
  for j in 'gate' 'queue'; do
    run b idle 0 0 0 30 1 0 2 9 OPEN FAIL 1 - - - - "$j" - - "$r"
    assert_output 'STALLED PR #9 CI red'
    ! session_finished idle 0 0 0 30 1 0 2 9 OPEN FAIL 1 - - - - "$j" - - "$r"
    run work_blockers '' idle 0 0 0 30 1 0 2 9 OPEN FAIL 1 - - - - "$j" - - "$r"
    assert_output 'PR #9 open, CI FAIL; no plan file and nothing merged'
  done
  # an open ask still decides first
  run b idle 0 1 0 30 1 0 2 9 OPEN FAIL 1 - - - - - - - "$r"
  assert_output 'NEEDS 1 pending ask(s)'
}

@test "an open PR another open item names in its pr: is handed to it: DONE naming the item, close --self now (ar-5184)" {
  # 2026-11-24: agent-60 handed red #3320 to the re-gate item ucp-3413 and read STALLED CI red, close --self keep
  local h='handed:ucp-3413 pr 9'
  run b idle 0 0 0 30 1 0 2 9 OPEN FAIL 1 - - - - - - - "$h"
  assert_output 'DONE PR #9 handed to item ucp-3413, which owns it'
  session_finished idle 0 0 0 30 1 0 2 9 OPEN FAIL 1 - - - - - - - "$h"
  [ -z "$(work_blockers '' idle 0 0 0 30 1 0 2 9 OPEN FAIL 1 - - - - - - - "$h")" ]
  [ "$(SELF=s1 verdict '{session_id: "s1", bucket: "DONE", idle_min: 30, reason: "PR #9 handed to item ucp-3413, which owns it"}' | cut -d: -f1)" = now ]
  # negative controls: dirt, HEAD past the PR, a live gate or queue job, or the item naming another PR
  run b idle 0 0 0 30 1 3 2 9 OPEN FAIL 1 - - - - - - - "$h"
  assert_output 'STALLED PR #9 CI red'
  run b idle 0 0 0 30 1 0 2 9 OPEN FAIL 0 - - - - - - - "$h"
  assert_output 'STALLED PR #9 CI red'
  local j
  for j in 'gate' 'queue'; do
    run b idle 0 0 0 30 1 0 2 9 OPEN FAIL 1 - - - - "$j" - - "$h"
    assert_output 'STALLED PR #9 CI red'
  done
  run b idle 0 0 0 30 1 0 2 9 OPEN FAIL 1 - - - - - - - 'handed:ucp-3413 pr 5'
  assert_output 'STALLED PR #9 CI red'
  ! session_finished idle 0 0 0 30 1 0 2 9 OPEN FAIL 1 - - - - - - - 'handed:ucp-3413 pr 5'
  # pr_owner: an open item whose pr: lists <repo>#<pr>, the repo the clone's origin (any case) or a sibling repo's
  git init -q "$SANDBOX/c"; git -C "$SANDBOX/c" remote add origin 'git@github.com:O/c.git'
  local q
  q="$(jq -nc '{slug: "own", state: "done", pr: "o/c#9"}, {slug: "bare", state: "queued", pr: "9"},
    {slug: "other", state: "queued", pr: "o/c#90 o/d#9"}, {slug: "ucp-3413", state: "queued", pr: "o/x#1 O/C#9"},
    {slug: "sib", state: "running", pr: "o/s#9"}')"
  run pr_owner "$q" "$SANDBOX/c" - 9
  assert_output 'ucp-3413'
  run pr_owner "$q" "$SANDBOX/c" o/s 9
  assert_output 'sib'
  # no open item names it: a done one, a bare number, another repo's or another number's
  run pr_owner "$(grep -v ucp-3413 <<<"$q")" "$SANDBOX/c" - 9
  assert_output ''
  run pr_owner "$q" - - 9
  assert_output ''
  run pr_owner "$q" "$SANDBOX/c" - -
  assert_output ''
  # an item running, waiting or parked in this session is its own even when item_of could not join it; a queued
  # one that last ran here was requeued and owns the PR, and a stateless row stops nothing
  local mine
  mine="$(jq -nc '{slug: "x"}, {slug: "r1", state: "running", session: "lab:s1", pr: "o/c#9"},
    {slug: "r2", state: "waiting", sessions: "sid-1 sid-9", pr: "o/c#9"}, {slug: "q1", state: "queued", session: "lab:s1", pr: "o/c#9"}')"
  run pr_owner "$mine" "$SANDBOX/c" - 9 sid-9 lab:s1
  assert_output 'q1'
  run pr_owner "$(grep -v q1 <<<"$mine")" "$SANDBOX/c" - 9 sid-9 lab:s1
  assert_output ''
  run pr_owner "$(grep -v q1 <<<"$mine")" "$SANDBOX/c" - 9 sid-2 lab:s2
  assert_output 'r1'
  # a fleet worker's own item records its bare server:session; with its id it owns nothing here, without it it does (ar-5878)
  local wk
  wk="$(jq -nc '{slug: "w1", state: "running", session: "lab:s1", sessions: "sid-9", pr: "o/c#9"}')"
  run pr_owner "$wk" "$SANDBOX/c" - 9 sid-9 razer-laptop@lab:s1
  assert_output ''
  run pr_owner "$wk" "$SANDBOX/c" - 9 sid-2 razer-laptop@lab:s1
  assert_output 'w1'
  # base_red_owner: any item but a done one or the row's own whose pr: or open_pr: lists it; a state that is no
  # string or no state at all is not done (ar-7349)
  local red
  red="$(jq -nc '{slug: "d1", state: "done", pr: "o/c#9"}, {slug: "own1", state: "running", pr: "o/c#9"},
    {slug: "num", state: 5, open_pr: "o/c#9"}, {slug: "bare", open_pr: "O/C#9"}')"
  run base_red_owner "$SANDBOX/c" 9 "$red" -
  assert_output 'own1'
  run base_red_owner "$SANDBOX/c" 9 "$red" own1
  assert_output 'num'
  run base_red_owner "$SANDBOX/c" 9 "$red" own1,num
  assert_output 'bare'
  run base_red_owner "$SANDBOX/c" 9 "$(grep -v bare <<<"$red")" own1,num
  assert_output ''
  # handed_item: only an open PR of a session whose item is - or moved on is handed, and only when handed_off passes on
  # it; a running or parked item keeps its own, and a moved: one keeps its relation while the PR is still this session's
  local m='moved:a moved on (queued)'
  run handed_item - - OPEN "$q" "$SANDBOX/c" - 9 0 1 - sid-9 lab:s1
  assert_output 'handed:ucp-3413 pr 9'
  run handed_item "$m" moved OPEN "$q" "$SANDBOX/c" - 9 0 1 - sid-9 lab:s1
  assert_output 'handed:ucp-3413 pr 9'
  run handed_item "$m" moved OPEN "$q" "$SANDBOX/c" - 9 2 1 - sid-9 lab:s1
  assert_output "$m"
  run handed_item "$m" moved OPEN "$q" "$SANDBOX/c" - 9 0 0 - sid-9 lab:s1
  assert_output "$m"
  run handed_item "$m" moved OPEN "$q" "$SANDBOX/c" - 9 0 1 gate sid-9 lab:s1
  assert_output "$m"
  run handed_item 'own:a' own OPEN "$q" "$SANDBOX/c" - 9 0 1 - sid-9 lab:s1
  assert_output 'own:a'
  run handed_item 'review:a pr 9' review OPEN "$q" "$SANDBOX/c" - 9 0 1 - sid-9 lab:s1
  assert_output 'review:a pr 9'
  run handed_item - - MERGED "$q" "$SANDBOX/c" - 9 0 1 - sid-9 lab:s1
  [ "$output" = - ]
}

@test "an open PR its item's queued land step names is handed to that step: DONE naming it, close --self now (ar-9523)" {
  # 2026-12-13: agent-33 filed land-ar-9360-once-git-kblab-me-answers to land #5733 behind hold:forgejo, with ar-9360 waiting
  # here, and sat keep "land it": the step names the PR only in its title (pr: takes only a PR whose body names the item),
  # and an own: or here: item was never read as handed
  git init -q "$SANDBOX/c"; git -C "$SANDBOX/c" remote add origin 'git@github.com:O/c.git'
  local q h='handed:land-a pr 9' t
  step() { jq -nc --arg t "$1" --arg st "${2:-queued}" '{slug: "a", state: "waiting", session: "lab:s1", sessions: "sid-9", pr: "o/c#9"},
    {slug: "land-a", state: $st, after: "hc-2047", from: "item:a", title: $t}'; }
  q="$(step 'land O/C#9 (a) once the forge answers')"
  run handed_item 'here:a' here OPEN "$q" "$SANDBOX/c" - 9 0 1 none sid-9 lab:s1
  assert_output "$h"
  run handed_item 'own:a' own OPEN "$q" "$SANDBOX/c" - 9 0 1 none sid-9 lab:s1
  assert_output "$h"
  run handed_item - - OPEN "$q" "$SANDBOX/c" - 9 0 1 none sid-9 lab:s1
  assert_output "$h"
  run handed_item 'here:a' here OPEN "$(step 'Land: https://github.com/O/C/pull/9')" "$SANDBOX/c" - 9 0 1 none sid-9 lab:s1
  assert_output "$h"
  # `agent-queue add "<task>"` stores no title: the first task line is the headline
  run handed_item 'here:a' here OPEN "$(jq -nc '{slug: "land-a", state: "queued", task: "\nland o/c#9 (a) once the forge answers\nmore"}')" "$SANDBOX/c" - 9 0 1 none sid-9 lab:s1
  assert_output "$h"
  run b idle 0 0 0 30 1 0 0 9 OPEN PASS 1 - - - - none - - "$h"
  assert_output 'DONE PR #9 handed to item land-a, which owns it'
  session_finished idle 0 0 0 30 1 0 0 9 OPEN PASS 1 - - - - none - - "$h"
  [ -z "$(work_blockers '' idle 0 0 0 30 1 0 0 9 OPEN PASS 1 - - - - none - - "$h")" ]
  [ "$(SELF=s1 verdict '{session_id: "s1", bucket: "DONE", idle_min: 30, reason: "PR #9 handed to item land-a, which owns it"}' | cut -d: -f1)" = now ]
  # negative controls: no land step of this PR (another number, a bare #9, a title that is no land word, a done step),
  # or something here outside the PR (dirt, HEAD past it, a live gate); with own: or here:, a pr: owner alone stays the item's
  for t in 'land o/c#90 once the forge answers' 'land #9 once the forge answers' 'landing o/c#9' 'fix o/c#9'; do
    run handed_item 'here:a' here OPEN "$(step "$t")" "$SANDBOX/c" - 9 0 1 none sid-9 lab:s1
    assert_output 'here:a'
  done
  run handed_item 'here:a' here OPEN "$(step 'land o/c#9' done)" "$SANDBOX/c" - 9 0 1 none sid-9 lab:s1
  assert_output 'here:a'
  run handed_item 'here:a' here OPEN "$q" "$SANDBOX/c" - 9 2 1 none sid-9 lab:s1
  assert_output 'here:a'
  run handed_item 'here:a' here OPEN "$q" "$SANDBOX/c" - 9 0 0 none sid-9 lab:s1
  assert_output 'here:a'
  run handed_item 'own:a' own OPEN "$q" "$SANDBOX/c" - 9 0 1 gate sid-9 lab:s1
  assert_output 'own:a'
  run handed_item 'here:a' here OPEN "$(jq -nc '{slug: "ucp-3413", state: "queued", pr: "o/c#9"}')" "$SANDBOX/c" - 9 0 1 none sid-9 lab:s1
  assert_output 'here:a'
  # the lander's own step, requeued while its session holds it, is no owner of its PR: the session is landing it
  run handed_item 'here:land-a' here OPEN "$q" "$SANDBOX/c" - 9 0 1 none sid-9 lab:s1
  assert_output 'here:land-a'
  run handed_item 'own:b,land-a' own OPEN "$q" "$SANDBOX/c" - 9 0 1 none sid-9 lab:s1
  assert_output 'own:b,land-a'
}

@test "an open PR its returned item's gated board row names was handed back to that row: DONE naming it, close --self now (ar-8167)" {
  # 2026-12-03: agent-20 handed unity-core#1271 back to row db-527 behind at/2026-12-04/0600 and read keep forever
  CACHE="$SANDBOX/pass"; mkdir -p "$CACHE"
  git init -q "$SANDBOX/c"; git -C "$SANDBOX/c" remote add origin 'git@github.com:O/c.git'
  local q m='moved:db-527 moved on (cancelled)' h='handed:row:db-527 pr 9'
  q="$(jq -nc '{slug: "db-527", state: "done", from: "board:dodginballs:db-527"}')"
  board() {
    jq -n --arg t "$1" --argjson g "$2" '{rows: [{project: "dodginballs", id: "db-527", state: "open", tags: $g, text: "feat(gameplay): dive", details: [$t]},
      {project: "dodginballs", id: "db-9", state: "open", tags: ["after/x"], text: "follow-up from o/c#9"}]}' > "$CACHE/board.json"
  }
  board 'land the branch and C#9 once the gate clears' '["at/2026-12-04/0600"]'
  run handed_item "$m" moved OPEN "$q" "$SANDBOX/c" - 9 0 1 - sid-9 lab:s1 dodginballs:db-527
  assert_output "$h"
  run b idle 0 0 0 30 1 0 2 9 OPEN FAIL 1 - - - - - - - "$h"
  assert_output 'DONE PR #9 handed back to board row db-527, which owns it'
  session_finished idle 0 0 0 30 1 0 2 9 OPEN PASS 1 - - - - - - - "$h"
  [ -z "$(work_blockers '' idle 0 0 0 30 1 0 2 9 OPEN PASS 1 - - - - - - - "$h")" ]
  [ "$(SELF=s1 verdict '{session_id: "s1", bucket: "DONE", idle_min: 30, reason: "PR #9 handed back to board row db-527, which owns it"}' | cut -d: -f1)" = now ]
  # a full name or a pull URL names it; an open item that names it outranks the row
  board 'land o/c#9' '["hold/gpu"]'
  run gated_row_owner dodginballs:db-527 o/c 9
  assert_output 'row:db-527'
  board 'see https://github.com/O/C/pull/9' '["ask/abc"]'
  run gated_row_owner dodginballs:db-527 o/c 9
  assert_output 'row:db-527'
  run handed_item "$m" moved OPEN "$(jq -nc '{slug: "ucp-3413", state: "queued", pr: "o/c#9"}')" "$SANDBOX/c" - 9 0 1 - sid-9 lab:s1 dodginballs:db-527
  assert_output 'handed:ucp-3413 pr 9'
  # no new owner, so the PR stays the session's: a session with no item (another row naming the PR is no hand-back),
  # an item with no row, or its row with no gate, gated on the PR itself, naming another repo or number, or closed
  run handed_item - - OPEN "$q" "$SANDBOX/c" - 9 0 1 - sid-9 lab:s1 dodginballs:db-9
  [ "$output" = - ]
  run handed_item "$m" moved OPEN "$q" "$SANDBOX/c" - 9 0 1 - sid-9 lab:s1 -
  assert_output "$m"
  local t
  for t in 'land o/c#9|["size/s"]' 'land o/c#9 #pr/o/c/9|["pr/o/c/9"]' 'land other/c#9, c-d#9 and c#90|["after/x"]'; do
    board "${t%|*}" "${t#*|}"
    run handed_item "$m" moved OPEN "$q" "$SANDBOX/c" - 9 0 1 - sid-9 lab:s1 dodginballs:db-527
    assert_output "$m"
  done
  board 'land o/c#9' '["after/x"]'; jq '.rows[0].state = "done"' "$CACHE/board.json" > "$CACHE/b" && mv "$CACHE/b" "$CACHE/board.json"
  run gated_row_owner dodginballs:db-527 o/c 9
  assert_output ''
  # handed back but with work outside the PR: still the session's
  board 'land o/c#9' '["after/x"]'
  run handed_item "$m" moved OPEN "$q" "$SANDBOX/c" - 9 2 1 - sid-9 lab:s1 dodginballs:db-527
  assert_output "$m"
}

@test "item_of: sessions: matches by Claude session, session: only for a lone claude, a done one only after it started" {
  local start=1000 t=$'\t'
  qi() { printf '%s\n' "$@"; }
  # requeued under this tmux session, and done in another with this sid among its sessions
  run item_of "$(qi "queued${t}lab:s1${t}-${t}a${t}0")" sid-9 lab:s1 1 "$start"
  assert_output 'moved:a moved on (queued)'
  run item_of "$(qi "done${t}lab:s2${t}sid-1 sid-9${t}a${t}500")" sid-9 lab:s1 1 "$start"
  assert_output 'moved:a moved on (done)'
  # a done item that gave its work up says how (pr_left reads it), a landed one stays done
  run item_of "$(qi "done${t}lab:s2${t}sid-9${t}a${t}500${t}-${t}cancelled")" sid-9 lab:s1 1 "$start"
  assert_output 'moved:a moved on (cancelled)'
  run item_of "$(qi "done${t}lab:s2${t}sid-9${t}a${t}500${t}9${t}failed")" sid-9 lab:s1 1 "$start"
  assert_output 'moved:a moved on (failed pr 9)'
  # any other match outranks a gave-up one, whatever the order: a retry running elsewhere is never hidden
  run item_of "$(qi "done${t}lab:s2${t}sid-9${t}a${t}500${t}9${t}failed" "running${t}lab:s3${t}sid-9${t}b${t}0")" sid-9 lab:s1 1 "$start"
  assert_output 'moved:b moved on (running in lab:s3)'
  run item_of "$(qi "running${t}lab:s3${t}sid-9${t}b${t}0" "done${t}lab:s2${t}sid-9${t}a${t}500${t}9${t}failed")" sid-9 lab:s1 1 "$start"
  assert_output 'moved:b moved on (running in lab:s3)'
  run item_of "$(qi "done${t}lab:s2${t}sid-9${t}a${t}500${t}9${t}landed")" sid-9 lab:s1 1 "$start"
  assert_output 'moved:a moved on (done)'
  run item_of "$(qi "running${t}lab:s2${t}sid-9${t}a${t}0")" sid-9 lab:s1 1 "$start"
  assert_output 'moved:a moved on (running in lab:s2)'
  # running here is its own; waiting here is only named (here:), and either beats one that moved on
  run item_of "$(qi "done${t}lab:s2${t}sid-9${t}a${t}500" "running${t}lab:s1${t}-${t}b${t}0")" sid-9 lab:s1 1 "$start"
  assert_output 'own:b'
  run item_of "$(qi "done${t}lab:s2${t}sid-9${t}a${t}500" "waiting${t}lab:s1${t}-${t}b${t}0")" sid-9 lab:s1 1 "$start"
  assert_output 'here:b'
  # parked in review here is review:, below running and waiting here, above one that moved on
  run item_of "$(qi "done${t}lab:s2${t}sid-9${t}a${t}500" "review${t}lab:s1${t}-${t}b${t}0${t}42")" sid-9 lab:s1 1 "$start"
  assert_output 'review:b pr 42'
  run item_of "$(qi "review${t}lab:s1${t}-${t}b${t}0")" sid-9 lab:s1 1 "$start"
  assert_output 'review:b pr -'
  run item_of "$(qi "review${t}lab:s1${t}-${t}b${t}0" "waiting${t}lab:s1${t}-${t}c${t}0")" sid-9 lab:s1 1 "$start"
  assert_output 'here:c'
  run item_of "$(qi "review${t}lab:s1${t}-${t}b${t}0" "running${t}lab:s1${t}-${t}c${t}0")" sid-9 lab:s1 1 "$start"
  assert_output 'own:c'
  # an item added by hand records no session:, only this Claude session: it runs here, even in a
  # tmux session shared by several claudes; one that names another Claude session is not this one's
  run item_of "$(qi "running${t}-${t}sid-9${t}c${t}0")" sid-9 hub:dotfiles 4 "$start"
  assert_output 'own:c'
  run item_of "$(qi "waiting${t}-${t}sid-9${t}c${t}0")" sid-9 hub:dotfiles 4 "$start"
  assert_output 'here:c'
  run item_of "$(qi "running${t}-${t}sid-8${t}c${t}0")" sid-9 hub:dotfiles 4 "$start"
  [ "$output" = - ]
  # session: alone: a done item counts only when it finished after this claude started (names recycle)
  run item_of "$(qi "done${t}lab:s1${t}-${t}a${t}500")" sid-9 lab:s1 1 "$start"
  [ "$output" = - ]
  run item_of "$(qi "done${t}lab:s1${t}-${t}a${t}1500")" sid-9 lab:s1 1 "$start"
  assert_output 'moved:a moved on (done)'
  # a tmux session shared by several claudes (hub/dotfiles) is no one window's by session:
  run item_of "$(qi "queued${t}lab:s1${t}-${t}a${t}0")" sid-9 lab:s1 2 "$start"
  [ "$output" = - ]
  run item_of "$(qi "queued${t}lab:s2${t}sid-8${t}a${t}0")" sid-9 lab:s1 1 "$start"
  [ "$output" = - ]
  # a recycled lane: an item that records its own Claude is not the next Claude's in that tmux
  # session (2026-11-07 ar-255 read "its item is running here" on lab:dotfiles-agent-17)
  run item_of "$(qi "running${t}lab:s1${t}sid-1${t}a${t}0")" sid-9 lab:s1 1 "$start"
  [ "$output" = - ]
  run item_of "$(qi "waiting${t}lab:s1${t}sid-1${t}a${t}0" "done${t}lab:s1${t}sid-1${t}b${t}1500")" sid-9 lab:s1 1 "$start"
  [ "$output" = - ]
}

@test "end to end: a pending ask pages once across a branch switch and a push, and the next ask pages again (ar-233)" {
  landed_fixture
  CLAUDE_CODE_SESSION_ID=sid-9 "$AGENT_ASK" post --project demo --session s1 'ship it?' >/dev/null
  id="$(basename "$(find "${AGENT_ASK_ROOT:-$HOME/.agent/asks}" -name '*.md' | head -1)" .md)"
  run "$REPO_ROOT/.local/bin/fleet-sessions" --json
  [ "$(jq -r .bucket <<<"$output")" = NEEDS ]
  "$REPO_ROOT/.local/bin/fleet-sessions" escalate sid-9 "$(jq -r .fact <<<"$output")"

  # the session carries on onto a new branch with an open PR, then pushes to it
  git -C "$SANDBOX/wt" checkout -q -b feat/y
  git -C "$SANDBOX/wt" -c user.email=t@t -c user.name=t commit -q --allow-empty -m more
  printf 'feat/y\t876\tOPEN\tPENDING\t%s\n' "$(git -C "$SANDBOX/wt" rev-parse HEAD)" > "$LEDGER_DIR/prs.tsv"
  run "$REPO_ROOT/.local/bin/fleet-sessions" --json
  [ "$(jq -r '"\(.bucket) \(.branch) \(.pr)"' <<<"$output")" = 'NEEDS feat/y 876' ]
  [ "$(jq -r .escalated <<<"$output")" = true ]
  git -C "$SANDBOX/wt" -c user.email=t@t -c user.name=t commit -q --allow-empty -m push
  printf 'feat/y\t876\tOPEN\tPENDING\t%s\n' "$(git -C "$SANDBOX/wt" rev-parse HEAD)" > "$LEDGER_DIR/prs.tsv"
  run "$REPO_ROOT/.local/bin/fleet-sessions" --json
  [ "$(jq -r .escalated <<<"$output")" = true ]

  # answered, the session leaves NEEDS on the next tick; its next ask is a new page
  "$AGENT_ASK" answer "$id" yes >/dev/null
  "$REPO_ROOT/.local/bin/fleet-sessions" tick
  [ "$(jq -r '.sessions[0].bucket' "$XDG_STATE_HOME/fleet/state.json")" = WORKING ]
  CLAUDE_CODE_SESSION_ID=sid-9 "$AGENT_ASK" post --project demo --session s1 'and the docs?' >/dev/null
  run "$REPO_ROOT/.local/bin/fleet-sessions" --json
  [ "$(jq -r .bucket <<<"$output")" = NEEDS ]
  [ "$(jq -r .escalated <<<"$output")" = false ]
}

@test "a session working a queue item carries the item as dispatch; others carry null" {
  landed_fixture
  run "$REPO_ROOT/.local/bin/fleet-sessions" --json
  [ "$(jq -r .dispatch <<<"$output")" = null ]

  queue_item running lab:s1
  run "$REPO_ROOT/.local/bin/fleet-sessions" --json
  [ "$(jq -r .dispatch <<<"$output")" = 'apociseum: fix-wave-save' ]
  run "$REPO_ROOT/.local/bin/fleet-sessions" --fresh
  assert_line --index 1 --partial '[dispatch: apociseum: fix-wave-save]'

  # A value with no server names no session, and the same name on another server is not this one.
  rm -r "$HOME/.agent/queue/running"; queue_item waiting s1
  run "$REPO_ROOT/.local/bin/fleet-sessions" --json
  [ "$(jq -r .dispatch <<<"$output")" = null ]
  rm -r "$HOME/.agent/queue/waiting"; queue_item running default:s1
  run "$REPO_ROOT/.local/bin/fleet-sessions" --json
  [ "$(jq -r .dispatch <<<"$output")" = null ]

  # A recycled lane: an item that records sessions: tags only the Claude whose id it holds, not the next Claude on that tmux session.
  rm -r "$HOME/.agent/queue/running"; queue_item running lab:s1
  sed -i '/^---$/i sessions: sid-1' "$HOME/.agent/queue/running/20261103-100000-fix-wave-save.md"
  run "$REPO_ROOT/.local/bin/fleet-sessions" --json
  [ "$(jq -r .dispatch <<<"$output")" = null ]
  run "$REPO_ROOT/.local/bin/fleet-sessions" --fresh
  refute_output --partial '[dispatch:'

  # When the item's sessions: includes this Claude's id, it carries the dispatch tag again.
  sed -i 's/^sessions: sid-1$/sessions: sid-1 sid-9/' "$HOME/.agent/queue/running/20261103-100000-fix-wave-save.md"
  run "$REPO_ROOT/.local/bin/fleet-sessions" --json
  [ "$(jq -r .dispatch <<<"$output")" = 'apociseum: fix-wave-save' ]
  run "$REPO_ROOT/.local/bin/fleet-sessions" --fresh
  assert_line --index 1 --partial '[dispatch: apociseum: fix-wave-save]'

  # An item waiting here (item_of's here:) carries its tag too.
  mkdir -p "$HOME/.agent/queue/waiting"
  mv "$HOME/.agent/queue/running/20261103-100000-fix-wave-save.md" "$HOME/.agent/queue/waiting/"
  run "$REPO_ROOT/.local/bin/fleet-sessions" --json
  [ "$(jq -r .dispatch <<<"$output")" = 'apociseum: fix-wave-save' ]
}

@test "a Codex run's row reads WORKING busy and joins its queue item by thread id" {
  landed_fixture
  local row
  row="{\"target\":\"lab/s1:1\",\"pane\":\"lab/%7\",\"status\":\"busy\",\"plan_mode\":false,\"session_id\":\"th-1\",\"cwd\":\"$SANDBOX/wt\",\"idle_since\":$(date +%s),\"context_tokens\":0,\"plan_file\":\"\",\"transcript\":\"\",\"edited_files\":[],\"account\":\"codex\",\"harness\":\"codex\"}"
  printf '#!/usr/bin/env bash\necho %q\nexit 0\n' "$row" > "$SANDBOX/bin/agent-panel"
  mkdir -p "$HOME/.agent/queue/running"
  printf 'slug: cx-1\nproject: apociseum\nmode: oneshot\npriority: high\nfrom: board:apociseum:ar-7\norigin: run\nagent: codex\nqueued: 2026-11-03T10:00:00Z\nsession: lab:s1\nsessions: th-0 th-1\n---\nfix it\n' \
    > "$HOME/.agent/queue/running/20261103-100000-cx-1.md"
  run "$REPO_ROOT/.local/bin/fleet-sessions" --json
  assert_success
  [ "$(jq -r .bucket <<<"$output")" = WORKING ]
  [ "$(jq -c '[.item, .by]' <<<"$output")" = '[{"slug":"cx-1","is":"own","row":"apociseum:ar-7"},"dispatch"]' ]
  # negative control: a panel that lists no Codex run gives no row at all
  printf '#!/usr/bin/env bash\nexit 0\n' > "$SANDBOX/bin/agent-panel"
  run "$REPO_ROOT/.local/bin/fleet-sessions" --json
  assert_output ''
}

@test "a session's row names its queue item, the board row and who started it (by), by the same join as its bucket" {
  landed_fixture
  run "$REPO_ROOT/.local/bin/fleet-sessions" --json
  [ "$(jq -r .item <<<"$output")" = null ]
  # dispatched: its tmux session, a board row
  mkdir -p "$HOME/.agent/queue/running"
  printf 'slug: ar-9\nproject: apociseum\nmode: oneshot\npriority: high\nfrom: board:apociseum:ar-9\norigin: run\nagent: claude\nqueued: 2026-11-03T10:00:00Z\nsession: lab:s1\n---\nfix wave save\n' \
    > "$HOME/.agent/queue/running/20261103-100000-ar-9.md"
  run "$REPO_ROOT/.local/bin/fleet-sessions" --json
  [ "$(jq -c '[.item, .by]' <<<"$output")" = '[{"slug":"ar-9","is":"own","row":"apociseum:ar-9"},"dispatch"]' ]
  # added by hand: no session:, only this Claude session among its sessions, its story row in row:
  rm -r "$HOME/.agent/queue/running"; mkdir -p "$HOME/.agent/queue/running"
  printf 'slug: hand-fix\nproject: apociseum\nmode: oneshot\npriority: high\nfrom: human\nrow: agent-runtime:ar-660\nagent: claude\nqueued: 2026-11-03T10:00:00Z\nsessions: sid-9\n---\nfix it\n' \
    > "$HOME/.agent/queue/running/20261103-100000-hand-fix.md"
  run "$REPO_ROOT/.local/bin/fleet-sessions" --json
  [ "$(jq -c '[.item, .by]' <<<"$output")" = '[{"slug":"hand-fix","is":"own","row":"agent-runtime:ar-660"},"hand"]' ]
  [ "$(jq -r .dispatch <<<"$output")" = null ]
  # two running here: the row names the first, and `also` the rest, so the Queue finds each one's session
  printf 'slug: side-fix\nproject: apociseum\nmode: oneshot\npriority: high\nfrom: human\nagent: claude\nqueued: 2026-11-03T10:05:00Z\nsessions: sid-9\n---\nfix it too\n' \
    > "$HOME/.agent/queue/running/20261103-100500-side-fix.md"
  run "$REPO_ROOT/.local/bin/fleet-sessions" --json
  [ "$(jq -c '[.item.slug, .item.also]' <<<"$output")" = '["hand-fix",["side-fix"]]' ]
  [ "$(jq -r .item.canary <<<"$output")" = null ]
  # a running canary eval names itself in item.canary, behind a side item too: the shepherd's takeover closes its
  # row with no branch check (ar-5878)
  local c=canary-telemetry-r-1975-2026w50-haiku-ma
  printf 'slug: %s\nproject: agent-runtime\nmode: oneshot\npriority: low\nfrom: canary\nagent: claude\nqueued: 2026-11-03T10:06:00Z\nsessions: sid-9\n---\nCanary eval\n' "$c" \
    > "$HOME/.agent/queue/running/20261103-100600-$c.md"
  run "$REPO_ROOT/.local/bin/fleet-sessions" --json
  [ "$(jq -c '[.item.slug, .item.canary]' <<<"$output")" = "[\"hand-fix\",\"$c\"]" ]
  # negative control: a sandboxed lane's item (its canary: id set) is dispatch's to score and close, so no canary here
  printf 'canary: telemetry-r\n' | cat - "$HOME/.agent/queue/running/20261103-100600-$c.md" > "$HOME/c.md"
  mv "$HOME/c.md" "$HOME/.agent/queue/running/20261103-100600-$c.md"
  run "$REPO_ROOT/.local/bin/fleet-sessions" --json
  [ "$(jq -c '[.item.slug, .item.canary, .item.also]' <<<"$output")" = "[\"hand-fix\",null,[\"side-fix\",\"$c\"]]" ]
}

@test "end to end: a failed agent-queue read is unreadable and keeps the rows' last cells, never 'no items' (ar-2839)" {
  clean_fixture
  cp -P "$SANDBOX/bin/agent-queue" "$SANDBOX/agent-queue.ok"
  local doc="$XDG_STATE_HOME/fleet/state.json"
  # running here with nothing on the branch: STALLED by its item
  queue_item running lab:s1
  "$REPO_ROOT/.local/bin/fleet-sessions" tick
  [ "$(cut -f10 "$FLEET_SHEPHERD_DIR/watch.state")" = STALLED ]
  cp "$FLEET_SHEPHERD_DIR/watch.state" "$SANDBOX/state.ok"
  # the lock busy past LOCK_WAIT: exit 1, nothing printed. Read as no items, the row would be CHAT.
  printf '#!/usr/bin/env bash\necho "agent-queue: lock busy" >&2\nexit 1\n' > "$SANDBOX/bin/agent-queue"
  run "$REPO_ROOT/.local/bin/fleet-sessions" tick
  assert_success
  [ "$(jq -c .unreadable "$doc")" = '["agent-queue"]' ]
  cmp "$SANDBOX/state.ok" "$FLEET_SHEPHERD_DIR/watch.state"
  [ ! -s "$FLEET_SHEPHERD_DIR/watch.log" ]
  # and the session asking to close itself is told to wait, where an item-less CHAT would close now
  run "$REPO_ROOT/.local/bin/fleet-sessions" close --self sid-9
  assert_failure 1
  assert_output 'after: this pass could not read agent-queue; ask again once it reads'

  # NEGATIVE CONTROL: a good read that really has no item logs the move, names nothing unreadable,
  # and the same CHAT row closes now
  cp -P "$SANDBOX/agent-queue.ok" "$SANDBOX/bin/agent-queue"
  rm -r "$HOME/.agent/queue/running"
  run "$REPO_ROOT/.local/bin/fleet-sessions" tick
  assert_success
  [ "$(jq -c .unreadable "$doc")" = '[]' ]
  run cat "$FLEET_SHEPHERD_DIR/watch.log"
  assert_line --regexp '^[0-9-]+ [0-9:]+  s1:1  stage STALLED -> CHAT'
  run "$REPO_ROOT/.local/bin/fleet-sessions" close --self sid-9
  assert_success
  assert_line --index 0 --partial 'now: '
}

@test "end to end: a session whose item handed off its pushed branch (salvage: its HEAD) has nothing to land; another head still does (ar-2777)" {
  clean_fixture
  local g=(git -C "$SANDBOX/wt" -c user.email=t@t -c user.name=t)
  echo 1 > "$SANDBOX/wt/f"; "${g[@]}" add f; "${g[@]}" commit -q -m 'add f'
  "${g[@]}" push -q origin feat/x 2>/dev/null
  queue_item queued lab:s1
  local f="$HOME/.agent/queue/queued/20261103-100000-fix-wave-save.md"
  sed -i "s|^session: .*|&\nsalvage: feat/x@$("${g[@]}" rev-parse HEAD)\nhandoff: $HOME/.claude/plans/fix-wave-save.md\nhandoffs: 1|" "$f"
  run "$REPO_ROOT/.local/bin/fleet-sessions" --json
  [ "$(jq -r .bucket <<<"$output")" = DONE ]
  [ "$(jq -r .reason <<<"$output")" = 'clean, nothing on the branch, no plan file, its item fix-wave-save moved on (queued)' ]
  # negative control: a commit past the salvaged head is this session's own, unlanded
  echo 2 > "$SANDBOX/wt/g"; "${g[@]}" add g; "${g[@]}" commit -q -m 'add g'
  run "$REPO_ROOT/.local/bin/fleet-sessions" --json
  [ "$(jq -r .bucket <<<"$output")" = STALLED ]
  [ "$(jq -r .reason <<<"$output")" = '2 file(s) not on the default branch, no PR' ]
}

@test "end to end: a draft branch of an item another session landed has nothing to land; a file the merge lacks still does (ar-5157)" {
  superseded_fixture
  run "$REPO_ROOT/.local/bin/fleet-sessions" --json
  assert_success
  [ "$(jq -r .bucket <<<"$output")" = DONE ]
  refute_output --partial 'not on the default branch'
  # negative control: an edit to f made after the merge is this session's own, unlanded
  local g=(git -C "$SANDBOX/wt" -c user.email=t@t -c user.name=t)
  echo later > "$SANDBOX/wt/f"; GIT_COMMITTER_DATE=2026-11-25T09:00:00Z "${g[@]}" commit -q -am 'edit f after the merge'
  run "$REPO_ROOT/.local/bin/fleet-sessions" --json
  [ "$(jq -r .bucket <<<"$output")" = STALLED ]
  [ "$(jq -r .reason <<<"$output")" = '1 file(s) not on the default branch, no PR' ]
  # negative control: a file the item's merge never changed, from before the merge, is unlanded too
  "${g[@]}" reset -q --hard HEAD~1
  echo 2 > "$SANDBOX/wt/g"; "${g[@]}" add g; GIT_COMMITTER_DATE=2026-11-21T12:00:00Z "${g[@]}" commit -q -m 'add g'
  run "$REPO_ROOT/.local/bin/fleet-sessions" --json
  [ "$(jq -r .bucket <<<"$output")" = STALLED ]
  [ "$(jq -r .reason <<<"$output")" = '2 file(s) not on the default branch, no PR' ]
}

@test "end to end: a fleet worker's draft branch of an item another session landed reads DONE, not STALLED (ar-5157)" {
  superseded_fixture
  worker_ssh
  run "$REPO_ROOT/.local/bin/fleet-sessions" --json
  assert_success
  local w; w="$(jq -c 'select(.host == "razer-laptop")' <<<"$output")"
  assert_equal "$(jq -r .bucket <<<"$w")" DONE
  # negative control: a merged commit this machine's clone lacks proves nothing
  sed -i "s|^merged: .*|merged: 4594309f2ba9124d2548aa0dd142217711275404|" "$HOME/.agent/queue/done/$(date +%F)/20261103-100000-fix-wave-save.md"
  run "$REPO_ROOT/.local/bin/fleet-sessions" --json
  w="$(jq -c 'select(.host == "razer-laptop")' <<<"$output")"
  assert_equal "$(jq -r '[.bucket, .reason] | join(" ")' <<<"$w")" 'STALLED 1 file(s) not on the default branch, no PR'
}

@test "end to end: an ask a queued item holds through its ask: tag is handed over, not the posting session's open ask" {
  # 2026-11-06: hub/dotfiles:7 queued its next phase behind its own ask, as the LANDED nudge says,
  # and wind-down auto refused it because that ask still read as the session's (ar-764).
  landed_fixture
  export ASK_ROOT="$HOME/.agent/asks"
  mkdir -p "$ASK_ROOT/apociseum" "$HOME/.agent/queue/queued"
  printf 'id: Ob1\nstatus: pending\nsession: s1\nclaude_session: sid-9\n' > "$ASK_ROOT/apociseum/Ob1.md"
  queue_item running lab:s1
  "$SANDBOX/bin/agent-queue" move fix-wave-save done --status ok >/dev/null
  # rollout_item <tags>: phase 2 queued with these tags
  rollout_item() {
    printf 'slug: rollout\nproject: apociseum\nmode: oneshot\npriority: high\ntags: %s\nfrom: human\nagent: claude\nqueued: 2026-11-03T10:00:00Z\n---\nPhase 2 of %s: rollout\n' \
      "$1" "$SANDBOX/plan.md" > "$HOME/.agent/queue/queued/20261103-100000-rollout.md"
  }
  # negative control: queued with no ask tag, the ask is still the session's open question
  rollout_item night
  run "$REPO_ROOT/.local/bin/fleet-sessions" --json
  [ "$(jq -r .reason <<<"$output")" = '1 pending ask(s)' ]
  [ "$(jq -r .finished <<<"$output")" = false ]
  # an item held on another ask does not hand this one over
  rollout_item 'night ask:Zz9=b'
  run "$REPO_ROOT/.local/bin/fleet-sessions" --json
  [ "$(jq -r .reason <<<"$output")" = '1 pending ask(s)' ]
  # held on this ask, with an option or without: DONE, finished, nothing blocks
  for tag in 'ask:Ob1=a' 'ask:Ob1'; do
    rollout_item "night $tag"
    run "$REPO_ROOT/.local/bin/fleet-sessions" --json
    [ "$(jq -r .bucket <<<"$output")" = DONE ]
    [ "$(jq -r .finished <<<"$output")" = true ]
    [ "$(jq -r '.blockers | length' <<<"$output")" = 0 ]
    [ "$(jq -r .reason <<<"$output")" = 'PR #875 merged, tree clean, its next phases are queue items: rollout' ]
  done
  # started before the answer, the item still holds the ask: the row does not flip back to NEEDS
  mkdir -p "$HOME/.agent/queue/running"
  mv "$HOME/.agent/queue/queued/20261103-100000-rollout.md" "$HOME/.agent/queue/running/"
  run "$REPO_ROOT/.local/bin/fleet-sessions" --json
  [ "$(jq -r .finished <<<"$output")" = true ]
  # the ask still counts in own_asks (2026-11-07)
  [ "$(jq -r .own_asks <<<"$output")" = 1 ]
  # but not one it holds itself: the shepherd's window close sets no reopen for it (ar-4271)
  [ "$(jq -r .asks <<<"$output")" = 0 ]
  [ "$(jq -r '.blockers | length' <<<"$output")" = 0 ]
}

@test "end to end: an earlier session of the live item filed a pending ask, it is this session's own ask too (ar-4650)" {
  # ar-4640: agent-1 carried on an item whose first session asked onC7wY, and read STALLED with the answer outstanding.
  landed_fixture
  export ASK_ROOT="$HOME/.agent/asks"
  mkdir -p "$ASK_ROOT/apociseum"
  printf 'id: Old1\nstatus: pending\nsession: s0\nclaude_session: sid-old\n' > "$ASK_ROOT/apociseum/Old1.md"
  queue_item running lab:s1
  # negative control: the item records no earlier session, the ask is nobody's here
  run "$REPO_ROOT/.local/bin/fleet-sessions" --json
  [ "$(jq -r .own_asks <<<"$output")" = 0 ]
  # the item records both sessions: the earlier one's pending ask is this session's own
  sed -i '/^---$/i sessions: sid-old sid-9' "$HOME/.agent/queue/running/20261103-100000-fix-wave-save.md"
  run "$REPO_ROOT/.local/bin/fleet-sessions" --json
  [ "$(jq -r .own_asks <<<"$output")" = 1 ]
  [ "$(jq -r .bucket <<<"$output")" = NEEDS ]
  [ "$(jq -r '.blockers[0]' <<<"$output")" = 'open ask Old1' ]
  # a later session of the item does not lend its ask to an earlier one
  printf 'id: Late\nstatus: pending\nsession: s3\nclaude_session: sid-late\n' > "$ASK_ROOT/apociseum/Late.md"
  sed -i 's/^sessions: .*/sessions: sid-old sid-9 sid-late/' "$HOME/.agent/queue/running/20261103-100000-fix-wave-save.md"
  run "$REPO_ROOT/.local/bin/fleet-sessions" --json
  [ "$(jq -r .own_asks <<<"$output")" = 1 ]
  [ "$(jq -r '.blockers[0]' <<<"$output")" = 'open ask Old1' ]
  # a session of another item does not lend its ask
  printf 'id: Other\nstatus: pending\nsession: s2\nclaude_session: sid-else\n' > "$ASK_ROOT/apociseum/Other.md"
  run "$REPO_ROOT/.local/bin/fleet-sessions" --json
  [ "$(jq -r .own_asks <<<"$output")" = 1 ]
  # answered: nothing left to wait on
  sed -i 's/^status: pending/status: answered/' "$ASK_ROOT/apociseum/Old1.md"
  run "$REPO_ROOT/.local/bin/fleet-sessions" --json
  [ "$(jq -r .own_asks <<<"$output")" = 0 ]
}

@test "end to end: the item running here holds another session's pending ask through its ask: tag, so the session is NEEDS, not STALLED (ar-5878)" {
  # 2026-11-28: dotfiles-agent-39 tagged its adopted item ask:OtPvmy=merge (an approval agent-16 posted) and
  # waited 9h on a green PR; the ar-764 hand-over took the ask from its poster and gave it to nobody.
  landed_fixture
  export ASK_ROOT="$HOME/.agent/asks"
  mkdir -p "$ASK_ROOT/apociseum"
  printf 'id: Ap1\nstatus: pending\nsession: s0\nclaude_session: sid-gone\n' > "$ASK_ROOT/apociseum/Ap1.md"
  queue_item running lab:s1
  local f="$HOME/.agent/queue/running/20261103-100000-fix-wave-save.md"
  # negative control: no ask: tag, the poster's ask is nobody's here
  run "$REPO_ROOT/.local/bin/fleet-sessions" --json
  [ "$(jq -r .own_asks <<<"$output")" = 0 ]
  [ "$(jq -r .bucket <<<"$output")" != NEEDS ]
  # tagged, with an option or without: this session waits on it
  for tag in 'ask:Ap1=merge' 'ask:Ap1'; do
    sed -i '/^tags: /d' "$f"; sed -i "/^---\$/i tags: adopt $tag" "$f"
    run "$REPO_ROOT/.local/bin/fleet-sessions" --json
    [ "$(jq -r .bucket <<<"$output")" = NEEDS ]
    [ "$(jq -r .asks <<<"$output")" = 1 ]
    [ "$(jq -r .own_asks <<<"$output")" = 1 ]
    [ "$(jq -r '.blockers[0]' <<<"$output")" = 'open ask Ap1' ]
  done
  # an answered ask holds nothing
  sed -i 's/^status: pending/status: answered/' "$ASK_ROOT/apociseum/Ap1.md"
  run "$REPO_ROOT/.local/bin/fleet-sessions" --json
  [ "$(jq -r .own_asks <<<"$output")" = 0 ]
  [ "$(jq -r .bucket <<<"$output")" != NEEDS ]
}

@test "end to end: a session whose own ask the human parked waits on the human's later step: NEEDS, never STALLED, and its window reopens on the answer (ar-7872)" {
  # 2026-11-29 06:55: parks moved dotfiles-agent-29, -55 and platform-agent-3 to STALLED for about an hour, so they
  # counted in the fleet-bottleneck KPI (fleet-bench counts STALLED samples only): pending_asks dropped a parked ask.
  landed_fixture
  export ASK_ROOT="$HOME/.agent/asks"
  mkdir -p "$ASK_ROOT/demo"
  echo wip > "$SANDBOX/wt/notes.txt"
  git -C "$SANDBOX/wt" add notes.txt
  git -C "$SANDBOX/wt" -c user.email=t@t -c user.name=t commit -q -m 'more work'
  # negative control: no ask, a commit after the merged PR left idle an hour is STALLED
  run "$REPO_ROOT/.local/bin/fleet-sessions" --json
  assert_success
  [ "$(jq -r .bucket <<<"$output")" = STALLED ]
  # its own ask, parked until a later date: still its ask, and the reason says parked
  printf 'id: Pk1\nstatus: pending\nsession: s1\nclaude_session: sid-9\nparked_until: 2999-01-01T00:00:00Z\n' > "$ASK_ROOT/demo/Pk1.md"
  run "$REPO_ROOT/.local/bin/fleet-sessions" --json
  [ "$(jq -r .bucket <<<"$output")" = NEEDS ]
  [ "$(jq -r .reason <<<"$output")" = "1 pending ask(s) parked for the human's later step" ]
  [ "$(jq -r .asks <<<"$output")" = 1 ]
  [ "$(jq -r '.blockers[0]' <<<"$output")" = 'open ask Pk1' ]
  [ "$(jq -r .parked_asks <<<"$output")" = 1 ]
  # negative control: the same ask unparked is a plain pending ask
  sed -i '/^parked_until: /d' "$ASK_ROOT/demo/Pk1.md"
  run "$REPO_ROOT/.local/bin/fleet-sessions" --json
  [ "$(jq -r .reason <<<"$output")" = '1 pending ask(s)' ]
  [ "$(jq -r .parked_asks <<<"$output")" = 0 ]
  # one parked and one not: the human owes an answer now, so the reason is a plain pending one
  printf 'id: Pk2\nstatus: pending\nsession: s1\nclaude_session: sid-9\nparked_until: 2999-01-01T00:00:00Z\n' > "$ASK_ROOT/demo/Pk2.md"
  run "$REPO_ROOT/.local/bin/fleet-sessions" --json
  [ "$(jq -r .reason <<<"$output")" = '2 pending ask(s)' ]
  # answered, both: the unlanded commit is STALLED again
  sed -i 's/^status: pending/status: answered/' "$ASK_ROOT/demo/Pk1.md" "$ASK_ROOT/demo/Pk2.md"
  run "$REPO_ROOT/.local/bin/fleet-sessions" --json
  [ "$(jq -r .bucket <<<"$output")" = STALLED ]
}

@test "end to end: a session that joined an ask a queued item holds still waits on it; the hand-over leaves only a joiner its ask (ar-5878)" {
  # 2026-12-02: razer ucp-3993 joined Qk1a5F (agent-ask attach_session), which home-config-agent-2 posted and its queued
  # item held through ask:Qk1a5F=ssh+token; the ar-764 hand-over took the ask from every waiter, so it read STALLED 4.5h.
  landed_fixture
  export ASK_ROOT="$HOME/.agent/asks"
  mkdir -p "$ASK_ROOT/home-config" "$HOME/.agent/queue/queued"
  local hold="$HOME/.agent/queue/queued/20261202-100000-hc-p2.md"
  # hold_item <sessions>: the poster's next phase, queued behind Jn1
  hold_item() {
    printf 'slug: hc-p2\nproject: home-config\nmode: oneshot\npriority: high\ntags: ask:Jn1=ssh+token\nfrom: human\nagent: claude\nqueued: 2026-12-02T10:00:00Z\nsessions: %s\n---\nland PR 1922\n' "$1" > "$hold"
  }
  printf 'id: Jn1\nstatus: pending\nsession: hc-agent-2\nclaude_session: sid-poster\nclaude_session: sid-9\n' > "$ASK_ROOT/home-config/Jn1.md"
  hold_item sid-poster
  run "$REPO_ROOT/.local/bin/fleet-sessions" --json
  assert_success
  [ "$(jq -r .bucket <<<"$output")" = NEEDS ]
  [ "$(jq -r .asks <<<"$output")" = 1 ]
  [ "$(jq -r '.blockers[0]' <<<"$output")" = 'open ask Jn1' ]
  # negative control: this session posted it, so the queued item took it over
  printf 'id: Jn1\nstatus: pending\nsession: s1\nclaude_session: sid-9\nclaude_session: sid-late\n' > "$ASK_ROOT/home-config/Jn1.md"
  run "$REPO_ROOT/.local/bin/fleet-sessions" --json
  [ "$(jq -r .asks <<<"$output")" = 0 ]
  [ "$(jq -r .own_asks <<<"$output")" = 1 ]
  # negative control: a joiner whose own run is a session of the holding item handed it over too
  printf 'id: Jn1\nstatus: pending\nsession: hc-agent-2\nclaude_session: sid-poster\nclaude_session: sid-9\n' > "$ASK_ROOT/home-config/Jn1.md"
  hold_item 'sid-poster sid-9'
  run "$REPO_ROOT/.local/bin/fleet-sessions" --json
  [ "$(jq -r .asks <<<"$output")" = 0 ]
  # handed_asks itself: a sibling's ask this session never joined, and a row with no session id, hand over as before
  PENDING_ASKS=$'sid-poster\tJn1\nsid-9\tJn1\nsid-old\tSb1'
  run handed_asks $'Jn1\tsid-poster\nSb1\t' sid-9
  assert_output 'Sb1'
  run handed_asks $'Jn1\tsid-poster\nSb1\t' ''
  assert_output $'Jn1\nSb1'
  run handed_asks $'Jn1\tsid-poster\nSb1\t' sid-poster
  assert_output $'Jn1\nSb1'
}

@test "end to end: a fleet worker's row joins its running item, which records the bare server:session, by session id (ar-5878)" {
  # 2026-12-02: every razer row read moved: on its own running item (session: lab:unity-core-playground-agent-3 against
  # the row's razer-laptop@lab:...), so the asks and plan of that item went unread.
  landed_fixture
  worker_ssh
  queue_item running lab:s1
  local f="$HOME/.agent/queue/running/20261103-100000-fix-wave-save.md"
  sed -i '/^---$/i sessions: sid-9' "$f"
  run "$REPO_ROOT/.local/bin/fleet-sessions" --json
  assert_success
  local w; w="$(jq -c 'select(.host == "razer-laptop")' <<<"$output")"
  [ -n "$w" ]
  assert_equal "$(jq -r '.item | if type == "object" then .is else . end' <<<"$w" | cut -d: -f1)" own
  # negative control: an item whose sessions: lack this id is not the worker's, though its server:session matches
  sed -i 's/^sessions: .*/sessions: sid-other/' "$f"
  run "$REPO_ROOT/.local/bin/fleet-sessions" --json
  w="$(jq -c 'select(.host == "razer-laptop")' <<<"$output")"
  refute [ "$(jq -r '.item | if type == "object" then .is else . end' <<<"$w" | cut -d: -f1)" = own ]
}

@test "end to end: a red PR on a red base that another live item claims waits on that item, not STALLED CI red (ar-1513)" {
  # platform#1493 sat red behind develop's Android E2E red while fix-ci-android-mobile-e2e-red-on-develop worked it.
  landed_fixture
  export FLEET_MAIN_TTL=0 MAIN_CACHE="$SANDBOX/cache"
  local tip repo q="$HOME/.agent/queue"
  tip="$(git -C "$SANDBOX/wt" rev-parse origin/main)"
  # A ref names <owner>/<repo>, which the sandbox path (with its space) is not: the clone reads as a GitHub one.
  git -C "$SANDBOX/wt" remote set-url origin https://github.com/o/r.git
  repo=o/r
  owner() { # owner <state> <pr: list>: item fix-base, on another session, recording <pr: list>
    rm -rf "$q/running/"*fix-base.md "$q/done"; mkdir -p "$q/$1"
    printf 'slug: fix-base\nproject: apociseum\nmode: oneshot\npriority: high\nfrom: human\nagent: claude\nqueued: 2026-11-03T09:00:00Z\nsession: lab:s2\npr: %s\n---\nfix the base\n' \
      "$2" > "$q/$1/20261103-090000-fix-base.md"
  }
  queue_item running lab:s1
  ledger main "[$(r Tests failure "$tip" 1)]"
  open_pr FAIL
  owner running "${repo^^}#9 $repo#12"
  run "$REPO_ROOT/.local/bin/fleet-sessions" --json
  assert_success
  session="$(jq -c 'select(.bucket != "NIGHTLY")' <<<"$output")"
  [ "$(jq -r .bucket <<<"$session")" = WORKING ]
  [ "$(jq -r .reason <<<"$session")" = 'PR #9 waiting on base red, owned by fix-base' ]

  # negative controls, each STALLED CI red: the base is green, the owner is done, the only claim is the
  # session's own item, no item claims the PR
  ledger main "[$(r Tests success "$tip" 1)]"
  run "$REPO_ROOT/.local/bin/fleet-sessions" --json
  [ "$(jq -r 'select(.bucket != "NIGHTLY") | .reason' <<<"$output")" = 'PR #9 CI red' ]
  ledger main "[$(r Tests failure "$tip" 1)]"
  owner done "$repo#9"
  printf 'status: ok\nfinished: 2026-11-03T12:00:00Z\n' | sed -i '/^session:/r /dev/stdin' "$q/done/20261103-090000-fix-base.md"
  run "$REPO_ROOT/.local/bin/fleet-sessions" --json
  [ "$(jq -r 'select(.bucket != "NIGHTLY") | .reason' <<<"$output")" = 'PR #9 CI red' ]
  rm -rf "$q/done"
  sed -i "s|^session: lab:s1\$|session: lab:s1\npr: $repo#9|" "$q/running/20261103-100000-fix-wave-save.md"
  run "$REPO_ROOT/.local/bin/fleet-sessions" --json
  [ "$(jq -r 'select(.bucket != "NIGHTLY") | .reason' <<<"$output")" = 'PR #9 CI red' ]
  queue_item running lab:s1
  owner running "$repo#12"
  run "$REPO_ROOT/.local/bin/fleet-sessions" --json
  [ "$(jq -r 'select(.bucket != "NIGHTLY") | .reason' <<<"$output")" = 'PR #9 CI red' ]
}

@test "a running canary with a dirty tree names its score and close, never a PR (ar-5878)" {
  # 2026-11-30: lab agent-9 and razer agent-8 read "dirty file(s), no PR", took the shepherd's open-the-PR
  # nudge as against their canary brief, and sat STALLED 9h with nothing telling them to score again.
  local step='canary canary-x-2026w49 still open: fleet-bench canary score unless one is recorded (a run that recorded none is not the one score), then fleet-dispatch canary-close canary-x-2026w49; a canary opens no PR'
  run b idle 0 0 0 30 1 2 0 - - - 1 - - - - - - - 'own:canary-x-2026w49'
  assert_output "STALLED 2 dirty file(s), $step"
  run work_blockers '' idle 0 0 0 30 1 2 0 - - - 1 - - - - - - - 'own:canary-x-2026w49'
  assert_output "2 dirty file(s), $step; no plan file and nothing merged; its item canary-x-2026w49 is running here"
  run b idle 0 0 0 30 1 0 3 - - - 1 - - - - - - - 'own:canary-x-2026w49'
  assert_output "STALLED 3 file(s) not on the default branch, $step"
  # a worker's run reads moved: while its item runs under the hub's name
  run b idle 0 0 0 30 1 2 0 - - - 1 - - - - - - - 'moved:canary-x-2026w49 moved on (running in lab:dotfiles-agent-8)'
  assert_output "STALLED 2 dirty file(s), $step"
  # every lane's canary runs that brief: a claude lane with a model (hp-victus agent-1 read "no PR" for 7h on
  # 2026-12-07), a harness lane, and one beside a side item
  for it in 'own:canary-x-2026w50-haiku-ma' 'own:canary-x-2026w50-codex' 'own:ar-2,canary-x-2026w50-sonnet-me'; do
    local slug="canary-${it##*canary-}"
    run b idle 0 0 0 30 1 2 0 - - - 1 - - - - - - - "$it"
    assert_output "STALLED 2 dirty file(s), ${step//canary-x-2026w49/$slug}"
  done
  # negative controls: a closed canary, an item that only starts with canary-, one with no week, and any other
  # item keep the PR wording
  for it in 'moved:canary-x-2026w49 moved on (done)' 'own:canary-score-fix' 'own:canary-x-w49-haiku' 'own:ar-1'; do
    run b idle 0 0 0 30 1 2 0 - - - 1 - - - - - - - "$it"
    assert_output 'STALLED 2 dirty file(s), no PR'
  done
}

@test "close --self on a fleet worker: an item requeued here since the holder read it reads moved, not running here (ar-8986)" {
  rm -f "$SANDBOX/lease-held"
  export CLAUDE_CODE_SESSION_ID=sid-w FLEET_HOST=razer-laptop FLEET_STATE_FILE="$SANDBOX/state/state.json"
  mkdir -p "$SANDBOX/state" "$HOME/.agent/queue/running"
  local f="$SANDBOX/state/state.json" now; now="$(date +%s)"
  worker_ssh
  printf 'slug: hc-q\nproject: demo\nmode: oneshot\npriority: high\nfrom: human\nagent: claude\nqueued: 2026-12-11T08:00:00Z\nstarted: 2026-12-11T08:10:00Z\nsession: lab:demo-agent-1\nsessions: sid-w\n---\nfix q\n' \
    > "$HOME/.agent/queue/running/20261211-080000-hc-q.md"
  # The holder read the item running here, before this worker's requeue reached its queue store (ar-8865).
  jq -nc --argjson t "$now" '{generated_epoch: $t, sessions: [{session_id: "sid-w", host: "razer-laptop",
    bucket: "STALLED", pr: "-", blockers: ["its item hc-q is running here"]}]}' > "$f"
  # NEGATIVE CONTROL: while the queue here still reads it running, the holder's blocker holds.
  run "$REPO_ROOT/.local/bin/fleet-sessions" close --self
  assert_failure 1
  assert_line --index 0 "keep: work left here: its item hc-q is running here"
  "$SANDBOX/bin/agent-queue" move hc-q queued >/dev/null
  [ "$("$SANDBOX/bin/agent-queue" show hc-q --json | jq -r .state)" = queued ]
  run "$REPO_ROOT/.local/bin/fleet-sessions" close --self
  assert_success
  assert_output "now: quiet 0m, nothing to land"
  refute_output --partial "running here"
  # So is the holder's "still open" wording for the same item (every phase done or queued).
  jq -c '.sessions[0].blockers = ["its item hc-q is still open with every phase done or queued"]' "$f" > "$f.new" && mv "$f.new" "$f"
  run "$REPO_ROOT/.local/bin/fleet-sessions" close --self
  assert_success
  assert_output "now: quiet 0m, nothing to land"
}

@test "close --self on a fleet worker: an item parked waiting here, or running on a peer host, is not running here (ar-8936)" {
  # 2026-12-10: verify-tr-605-3-t2 on razer-laptop moved its item to waiting and close --self read
  # "keep: work left here: its item verify-tr-605-3-t2 is running here" from the holder's older row.
  rm -f "$SANDBOX/lease-held"
  export CLAUDE_CODE_SESSION_ID=sid-w FLEET_HOST=razer-laptop FLEET_STATE_FILE="$SANDBOX/state/state.json"
  mkdir -p "$SANDBOX/state" "$HOME/.agent/queue/running"
  local f="$SANDBOX/state/state.json" now item="$HOME/.agent/queue/running/20261211-080000-hc-w.md"; now="$(date +%s)"
  worker_ssh
  printf 'slug: hc-w\nproject: demo\nmode: oneshot\npriority: high\nfrom: human\nagent: claude\nqueued: 2026-12-11T08:00:00Z\nstarted: 2026-12-11T08:10:00Z\nsession: lab:demo-agent-1\nsessions: sid-w\nhost: razer-laptop\n---\nfix w\n' > "$item"
  jq -nc --argjson t "$now" '{generated_epoch: $t, sessions: [{session_id: "sid-w", host: "razer-laptop",
    bucket: "STALLED", pr: "-", blockers: ["no plan file and nothing merged", "its item hc-w is running here"]}]}' > "$f"
  # NEGATIVE CONTROL: running here on this host, the holder's blocker holds.
  run "$REPO_ROOT/.local/bin/fleet-sessions" close --self
  assert_failure 1
  assert_line --index 0 "keep: work left here: its item hc-w is running here"
  "$SANDBOX/bin/agent-queue" move hc-w waiting >/dev/null
  [ "$("$SANDBOX/bin/agent-queue" show hc-w --json | jq -r .state)" = waiting ]
  run "$REPO_ROOT/.local/bin/fleet-sessions" close --self
  assert_success
  assert_line --index 0 "now: quiet 0m, nothing to land"
  refute_output --partial "running here"
  # Running again with a host: that names a peer while this session is still its newest claimant: a name that
  # differs, never a hand-off, so the blocker holds (fail closed).
  "$SANDBOX/bin/agent-queue" move hc-w running >/dev/null
  local run_item; run_item="$(ls "$HOME/.agent/queue/running/"*-hc-w.md)"
  sed -i 's/^host: .*/host: cachyos-x8664-main/' "$run_item"
  [ "$("$SANDBOX/bin/agent-queue" show hc-w --json | jq -r '"\(.state) \(.host) \(.sessions)"')" = "running cachyos-x8664-main sid-w" ]
  run "$REPO_ROOT/.local/bin/fleet-sessions" close --self
  assert_failure 1
  assert_line --index 0 "keep: work left here: its item hc-w is running here"
  # A newer session on that peer took it up: the peer holds it, not this session.
  sed -i 's/^sessions: .*/sessions: sid-w sid-peer/' "$run_item"
  [ "$("$SANDBOX/bin/agent-queue" show hc-w --json | jq -r '"\(.state) \(.host) \(.sessions)"')" = "running cachyos-x8664-main sid-w sid-peer" ]
  run "$REPO_ROOT/.local/bin/fleet-sessions" close --self
  assert_success
  assert_line --index 0 "now: quiet 0m, nothing to land"
  refute_output --partial "running here"
}

@test "item_of: an item whose host: names another machine than the row's is never here (ar-8936)" {
  local t=$'\t' start=1000
  export FLEET_HOST=cachyos-x8664-main
  # a worker's row joins its item on its own host, the holder's local row on FLEET_HOST
  run item_of "running${t}lab:s1${t}sid-9${t}a${t}0${t}-${t}-${t}hp-victus" sid-9 hp-victus@lab:s1 1 "$start"
  assert_output 'own:a'
  run item_of "running${t}lab:s1${t}sid-9${t}a${t}0${t}-${t}-${t}cachyos-x8664-main" sid-9 lab:s1 1 "$start"
  assert_output 'own:a'
  # a recycled tmux name on another machine, joined by the name alone, is no match, running or done
  # (assert_output - reads its expected text from stdin, so the bare "-" answer is compared by hand)
  run item_of "running${t}lab:s1${t}-${t}a${t}0${t}-${t}-${t}hp-victus" sid-9 lab:s1 1 "$start"
  [ "$output" = - ]
  run item_of "done${t}lab:s1${t}-${t}a${t}1500${t}-${t}ok${t}hp-victus" sid-9 lab:s1 1 "$start"
  [ "$output" = - ]
  # joined by an older session id while a newer session on the peer holds it: moved on
  run item_of "waiting${t}lab:s1${t}sid-9 sid-8${t}a${t}0${t}-${t}-${t}hp-victus" sid-9 razer-laptop@lab:s1 1 "$start"
  assert_output 'moved:a moved on (waiting in lab:s1)'
  # still the newest claimant: a host: that differs is a name, not a hand-off
  run item_of "running${t}lab:s1${t}sid-9${t}a${t}0${t}-${t}-${t}hp-victus" sid-9 razer-laptop@lab:s1 1 "$start"
  assert_output 'own:a'
  # an item that records no host keeps the old join
  run item_of "running${t}lab:s1${t}sid-9${t}a${t}0" sid-9 lab:s1 1 "$start"
  assert_output 'own:a'
}

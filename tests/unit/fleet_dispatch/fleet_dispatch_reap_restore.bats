#!/usr/bin/env bats
# fleet-dispatch, reap: harness run ends, orphan rows, lost hosts, and record and restore of sessions.
# One of the tests/unit/fleet_dispatch/*.bats files, split so CI shards can spread them; its fixtures are in common.bash. Its tests continue in fleet_dispatch_reap_restore_part2.bats to _part4.bats (ar-8167), fleet_dispatch_reap_rows.bats, fleet_dispatch_restore.bats and fleet_dispatch_reap_ended.bats (ar-6542, ar-6688).
# The fixtures and setup they share are in common.bash beside it.

load 'common'

@test "reap: a green tier-3 PR's lander runs on claude" {
  pr_item OPEN
  run cmd_reap
  agent-queue set fix-crash agent=codex tags=tier3 >/dev/null
  fix_ended 1111111111111111111111111111111111111111 PASS
  reap_to_lander
  assert_output --partial 'land queue item fix-crash'
  assert_equal "$(agent-queue show fix-crash --json | jq -r .agent)" claude
}

@test "reap: a green PR's lander files the run unrated with cause land; a red PR's fix-ci files a redo with cause fix-ci (ar-4725)" {
  pr_item OPEN
  stub model-lane 'echo "model-lane $*" >> "$NOTES_FIXTURE/calls.log"; echo "{\"dispatch_model\":\"opus\"}"'
  run cmd_reap
  fix_ended 1111111111111111111111111111111111111111 PASS
  agent-queue set fix-crash lane_run=r-green >/dev/null
  reap_to_lander
  assert_output --partial 'land queue item fix-crash'
  agent-queue move fix-crash running >/dev/null
  agent-queue set fix-crash session=lab:game-agent-1 lane_run=r-red >/dev/null
  agent-queue move fix-crash review >/dev/null
  fix_ended 2222222222222222222222222222222222222222 FAIL
  run cmd_reap
  assert_output --partial 'fix-ci queue item fix-crash'
  run grep -F 'model-lane outcome' "$NOTES_FIXTURE/calls.log"
  assert_output $'model-lane outcome r-green unrated --cause land\nmodel-lane outcome r-red redo --cause fix-ci'
}

@test "reap: a red PR in review with no session recorded never reads as gone" {
  pr_item OPEN
  run cmd_reap
  fix_ended 1111111111111111111111111111111111111111 FAIL
  # no session recorded (a cloud run): settle_sessionless keeps it parked, never requeued
  sed -i '/^session: /d; /^sessions: /d' "$(qitem review fix-crash)"
  run cmd_reap
  assert_equal "$(agent-queue show fix-crash --json | jq -r .state)" review
}

# 2026-11-07: ar-255 sat in review on its open PR, its lane got a new Claude, and reap read that one
# as the item's: back to running, and fleet-sessions held the new session STALLED on it.
@test "reap: a recycled lane is not the session of an item that records its own ids" {
  pr_item OPEN
  agent-queue move fix-crash review >/dev/null
  sed -i 's/^agent: claude$/agent: claude\nsessions: old-1/' "$AGENT_QUEUE_DIR"/review/*-fix-crash.md
  started_item mine lab:game-agent-2
  sed -i 's/^agent: claude$/agent: claude\nsessions: s2/' "$AGENT_QUEUE_DIR"/running/*-mine.md
  started_item lane lab:game-agent-3
  started_item away lab:game-agent-4
  sed -i 's/^agent: claude$/agent: claude\nsessions: s4/' "$AGENT_QUEUE_DIR"/running/*-away.md
  printf 'game-agent-%s\n' 1 2 3 4 > "$NOTES_FIXTURE/tmux.sessions.lab"
  stub agent-panel 'for x in 1:busy:new-1 2:idle:s2 3:busy:s3 4:busy:new-4; do IFS=: read -r n st id <<<"$x"; echo "{\"target\":\"lab/game-agent-$n:1\",\"status\":\"$st\",\"session_id\":\"$id\"}"; done
    echo "{\"target\":\"hub/dotfiles:5\",\"status\":\"waiting\",\"session_id\":\"s4\"}"'
  stub agent-ask 'printf "a1\tgame\t\tpending\tquestion\tq?\ta|b\t\t\t\tb\t2026-11-07\tgame-agent-2\t\t\ts2\n"'
  run cmd_reap
  assert_success
  [ -n "$(qitem review fix-crash)" ] || fail "a new Claude in the lane read as the item's and moved it"
  # A live session waiting on the human, or stopped on a pending ask, is a session status: its item stays running.
  [ -n "$(qitem running mine)" ] || fail "the item's own Claude on a pending ask moved its item"
  [ -n "$(qitem running lane)" ] || fail "an item with no ids lost its lane"
  [ -n "$(qitem running away)" ] || fail "the item's own Claude waiting on the human moved its item"
  # a running item whose lane went to another Claude settles on its open PR: the passes above missed it once already
  agent-queue move fix-crash running >/dev/null
  DISPATCH_REAP_CONFIRM=0 run cmd_reap
  assert_output --partial 'review queue item fix-crash (PR o/game#12 open'
  # its own Claude back on the panel: running is left alone
  agent-queue move fix-crash running >/dev/null
  stub agent-panel 'echo "{\"target\":\"hub/dotfiles:3\",\"status\":\"busy\",\"session_id\":\"old-1\"}"'
  stub agent-ask 'exit 0'
  run cmd_reap
  [ -n "$(qitem running fix-crash)" ] || fail "reaped an item whose own Claude is live"
}

# 2026-11-10 audit: 4 of 24 Codex runs that asked stopped with their item running; their items failed or
# sat in review, and the answer became a board row instead of restarting the work. A wait on the human
# lives on the item's board row, or in queued/ held on the ask when the row cannot carry it (ar-10131).
# ar-11992: an open PR no longer keeps it in the queue; the returned item keeps it, and the row's promote reopens it.
@test "reap: a gone session's item with an open PR and a pending ask for it goes back to its row behind the ask, keeping its PR, and the row's promote reopens it" {
  pr_item OPEN
  agent-queue set fix-crash "note=pushed the fix, need a call on the API" >/dev/null
  id=$(agent-ask post --project game --task fix-crash --options 'a=keep it|b=drop it' 'keep the old API?')
  : > "$NOTES_FIXTURE/calls.log"
  run cmd_reap
  assert_success
  assert_output --partial "queue item fix-crash returned to its board row behind ask $id (game-agent-1 ended)"
  assert_called "tag --add ask/$id/a/b fix crash"
  it=$(agent-queue show fix-crash --json)
  assert_equal "$(jq -r '[.state, .end_reason, .pr] | join(" ")' <<<"$it")" "done returned o/game#12"
  # The next pass leaves it on its row, not in review/ on its open PR, and dispatch starts nothing.
  run cmd_reap
  assert_success
  assert_equal "$(agent-queue show fix-crash --json | jq -r .state)" done
  run agent-queue next --json
  assert_failure
  # The answer clears the row's gate, the row's promote reopens the item with its PR, and the brief continues it.
  agent-ask answer "$id" b >/dev/null 2>&1
  promote_back
  run agent-queue next --json
  assert_equal "$(jq -r .slug <<<"$output")" fix-crash
  run item_brief "$(agent-queue show fix-crash --json)"
  assert_output --partial 'already opened o/game#12: check out its head branch (gh pr checkout 12 -R o/game)'
}

@test "reap: a gone session's item held by the ask its ask: field names, with no PR, goes back to its board row gated on it, a pushed branch kept on the item; with no row it waits queued on the ask" {
  project game beta "$SANDBOX/repos/game"
  started_item p lab:game-agent-1 '' '' human
  id=$(agent-ask post --project game --options 'yes=ship it|no=hold it' 'ship it?')
  agent-queue set p ask="$id" row=game:gm-4 >/dev/null
  : > "$NOTES_FIXTURE/calls.log"
  run cmd_reap
  assert_success
  assert_output --partial "queue item p returned to its board row behind ask $id (game-agent-1 ended)"
  assert_called "tag --add ask/$id/yes/no gm-4"
  assert_equal "$(qfield "$(ls "$AGENT_QUEUE_DIR"/done/*/*-p.md)" end_reason)" returned
  [ -z "$(ls "$AGENT_QUEUE_DIR"/queued/*-p.md 2>/dev/null)" ] || fail "a wait on the human was left in queued/"
  # An item with no row has nothing to carry the gate, so it waits queued on the ask; one with a pushed branch
  # goes back with it on the item, which the row's promote reopens (ar-11992).
  started_item q lab:game-agent-2
  agent-queue set q ask="$id" >/dev/null
  started_item b lab:game-agent-3
  agent-queue set b ask="$id" row=game:gm-8 branch=agent-3-fix >/dev/null
  : > "$NOTES_FIXTURE/calls.log"
  run cmd_reap
  assert_success
  assert_output --partial "queue item q queued on ask $id (game-agent-2 ended)"
  assert_output --partial "queue item b returned to its board row behind ask $id (game-agent-3 ended)"
  assert_equal "$(agent-queue show q --json | jq -r '[.state, .tags] | join(" ")')" "queued ask/$id/yes/no"
  assert_equal "$(agent-queue show b --json | jq -r '[.state, .end_reason, .branch] | join(" ")')" "done returned agent-3-fix"
  assert_called "tag --add ask/$id/yes/no gm-8"
}

# ar-8774: agent-queue return takes every queued item `after:` the returned one back to its own row, and a returned
# root reads dead to a follower left behind, so an asking item with followers waits queued on its ask and moves alone.
@test "reap: a gone session's item on its own ask with queued items after it waits queued on the ask, and the ask path returns none of them" {
  project game beta "$SANDBOX/repos/game"
  started_item p lab:game-agent-1 '' '' human
  id=$(agent-ask post --project game --options 'yes=ship it|no=hold it' 'ship it?')
  agent-queue set p ask="$id" row=game:gm-4 >/dev/null
  for f in f1 f2; do agent-queue add --project game --slug "$f" --after p "follows p" >/dev/null; agent-queue set "$f" row=game:gm-1${f#f} >/dev/null; done
  agent-queue add --project game --slug g1 --after f1 "follows f1" >/dev/null
  # a machine filer's item with no row, which no return files one for (a hand add gets one, ar-12084)
  agent-queue set g1 from=auto:plans >/dev/null
  agent-queue add --project game --slug other "unrelated" >/dev/null
  : > "$NOTES_FIXTURE/calls.log"
  run cmd_reap
  assert_success
  assert_output --partial "queue item p queued on ask $id (game-agent-1 ended)"
  assert_equal "$(agent-queue show p --json | jq -r '[.state, .tags] | join(" ")')" "queued ask/$id/yes/no"
  # The ask path moved only the asking item. f2, held only on p (a row and no PR), goes back to its own row gated
  # #after/ on p's row by the held-rows step (reap_held_rows, ar-10197); f1 stays, since g1, with no row, follows it.
  for s in f1 g1 other; do [ -n "$(qitem queued "$s")" ] || fail "$s left queued/"; done
  assert_not_called "tag --add ask/"
  assert_called 'tag --add after/gm-4 gm-12'
  if grep -q 'gm-11' <<<"$(grep -v '^notes board --json' "$NOTES_FIXTURE/calls.log")"; then fail "f1's row was touched"; fi
  # The next pass leaves it held, its row untouched.
  run cmd_reap
  assert_equal "$(agent-queue show p --json | jq -r .state)" queued
  assert_not_called "tag --add ask/"
  [ -n "$(qitem queued f1)" ] || fail "the next pass returned a follower"
}

@test "reap: a queued item held on a pending ask with a follower (after: a comma list) stays queued with one no row can carry, and goes back after one that returns (ar-12084)" {
  project game beta "$SANDBOX/repos/game"
  id=$(agent-ask post --project game --options 'yes=ship it|no=hold it' 'ship it?')
  agent-queue add --project game --slug root "work root" >/dev/null
  agent-queue set root row=game:gm-5 >/dev/null
  sed -i "1a tags: ask:$id=yes+no" "$(qitem queued root)"
  agent-queue add --project game --slug other "other work" >/dev/null
  # A machine filer's item with no row, which no return files one for, so it keeps root in the queue.
  agent-queue add --project game --slug multi --after other,root "follows both" >/dev/null
  agent-queue set multi from=auto:plans >/dev/null
  # One with its own row goes back first, gated on both (other has no row, so its slug), and frees the item it follows.
  agent-queue add --project game --slug lead "work lead" >/dev/null
  agent-queue set lead row=game:gm-7 >/dev/null
  sed -i "1a tags: ask:$id=yes+no" "$(qitem queued lead)"
  agent-queue add --project game --slug rowed --after other,lead "follows both" >/dev/null
  agent-queue set rowed row=game:gm-6 >/dev/null
  : > "$NOTES_FIXTURE/calls.log"
  run cmd_reap
  assert_success
  assert_equal "$(agent-queue show root --json | jq -r '[.state, .tags] | join(" ")')" "queued ask:$id=yes+no"
  [ -n "$(qitem queued multi)" ] || fail "its follower was returned with it"
  assert_not_called "tag --add ask/$id/yes/no gm-5"
  assert_called 'tag --add after/other --add after/gm-7 gm-6'
  assert_called "tag --add ask/$id/yes/no gm-7"
  for s in rowed lead; do assert_equal "$(qfield "$(ls "$AGENT_QUEUE_DIR"/done/*/*-"$s".md)" end_reason)" returned; done
}

# ar-7309, ar-10131, ar-11992: a queued item held on a pending ask whose row can carry the wait goes back to it, its PR
# kept on the item; any other stays held.
@test "reap: a queued item held on a pending ask goes back to its row gated on it, one with a PR too, an answered one stays queued" {
  project game beta "$SANDBOX/repos/game"
  id=$(agent-ask post --project game --options 'yes=ship it|no=hold it' 'ship it?')
  done_id=$(agent-ask post --project game --options 'yes=ship it|no=hold it' 'ship that?')
  agent-ask answer "$done_id" yes >/dev/null 2>&1
  for s in rowed prd answered; do agent-queue add --project game --slug "$s" "work $s" >/dev/null; done
  agent-queue set rowed row=game:gm-5 >/dev/null
  agent-queue set prd row=game:gm-6 pr=o/game#14 >/dev/null
  agent-queue set answered row=game:gm-7 >/dev/null
  sed -i "1a tags: ask:$id=yes+no" "$(qitem queued rowed)" "$(qitem queued prd)"
  sed -i "1a tags: ask:$done_id=yes+no" "$(qitem queued answered)"
  : > "$NOTES_FIXTURE/calls.log"
  run cmd_reap
  assert_success
  assert_called "tag --add ask/$id/yes/no gm-5"
  assert_equal "$(qfield "$(ls "$AGENT_QUEUE_DIR"/done/*/*-rowed.md)" end_reason)" returned
  assert_called "tag --add ask/$id/yes/no gm-6"
  assert_equal "$(agent-queue show prd --json | jq -r '[.state, .end_reason, .pr] | join(" ")')" "done returned o/game#14"
  # Negative control: an answered ask holds nothing, so dispatch starts that item as it is.
  [ -n "$(qitem queued answered)" ] || fail "an item its answered ask released left the queue"
  # agent-queue list joins each item's row (`notes board --json --id`, board_ids), a read; nothing else touches gm-7.
  if grep -qF gm-7 <<<"$(grep -v '^notes board --json' "$NOTES_FIXTURE/calls.log")"; then fail "the answered item's row was touched"; fi
  grep -q "reap: queue item rowed returned to its board row behind ask $id" "$FLEET_DISPATCH_JOURNAL" || fail "the sweep was not logged"
}

@test "reap: an answered ask holds nothing, so the unclosed run still fails (negative control)" {
  project game beta "$SANDBOX/repos/game"
  row game human 'fix crash' '- [/] fix crash'
  started_item fix-crash lab:game-agent-1 run '' 'board:game:fix crash'
  id=$(agent-ask post --project game --task fix-crash --options 'a=yes|b=no' 'ship it?')
  agent-ask answer "$id" a >/dev/null 2>&1
  run cmd_reap
  assert_success
  assert_equal "$(qfield "$(ls "$AGENT_QUEUE_DIR"/done/*/*-fix-crash.md)" status)" failed
}

@test "reap: a gone session's item whose after: item is not done goes back to its board row behind it, not failed" {
  project game beta "$SANDBOX/repos/game"
  # after: is a list (ar-39): zero is done ok, so first alone still holds.
  agent-queue add --project game --slug zero "the zeroth part" >/dev/null
  agent-queue move zero done --status ok >/dev/null
  agent-queue add --project game --slug first "the first part" >/dev/null
  agent-queue set first row=game:gm-1 >/dev/null
  started_item second lab:game-agent-1
  agent-queue set second after=zero,first row=game:gm-2 >/dev/null
  : > "$NOTES_FIXTURE/calls.log"
  run cmd_reap
  assert_success
  assert_output --partial 'returned queue item second (game-agent-1 ended; it waits after first)'
  assert_called 'tag --add after/gm-1 gm-2'
  assert_equal "$(qfield "$(ls "$AGENT_QUEUE_DIR"/done/*/*-second.md)" end_reason)" returned
  [ -z "$(ls "$AGENT_QUEUE_DIR"/queued/*-second.md 2>/dev/null)" ]
  # A board row it waits after holds it the same way while open (ar-10810), and not once done.
  row game agent gm-9 '- [ ] the ninth part <!-- id:gm-9 -->'
  row game agent gm-3 '- [/] the third part <!-- id:gm-3 -->'
  started_item third lab:game-agent-1
  agent-queue set third after=gm-9 row=game:gm-3 >/dev/null
  : > "$NOTES_FIXTURE/calls.log"
  run cmd_reap
  assert_success
  assert_output --partial 'returned queue item third (game-agent-1 ended; it waits after gm-9)'
  assert_called 'tag --add after/gm-9 gm-3'
  started_item fourth lab:game-agent-1
  agent-queue set fourth after=gm-9 >/dev/null
  sed -i 's/\[ \] the ninth/[x] the ninth/' "$NOTES_FIXTURE/rows.game.agent"
  run cmd_reap
  assert_output --partial 'failed queue item fourth'
  # Negative control: once its after: item is done, the unclosed run is the run's own failure.
  rm "$AGENT_QUEUE_DIR"/done/*/*-second.md
  started_item second lab:game-agent-1
  agent-queue set second after=zero,first >/dev/null
  agent-queue move first done --status ok >/dev/null
  run cmd_reap
  assert_output --partial 'failed queue item second'
  assert_equal "$(qfield "$(ls "$AGENT_QUEUE_DIR"/done/*/*-second.md)" status)" failed
}

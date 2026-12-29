#!/usr/bin/env bats
# A part of fleet_dispatch_reap_pr.bats (see its header), split so CI shards can spread them (ar-8405).
# The setup and fixtures all use are in fleet_dispatch_reap_pr.bash beside it.
# shard-seconds: 175 (main run 48349454627's per-test JUnit times for these tests, after the ar-8486 split; tests/shard.sh reads it until main's table lists this file)

load 'fleet_dispatch_reap_pr'


# ar-9811 (plan P5): dispatch files no row about its own items. An exhausted parked PR posts one ask keyed by the
# item's cause and parks the item behind it; a second item on that cause (a later phase of its plan) joins the ask.
@test "reap: an exhausted parked PR files no row and posts one ask; a second item on that cause joins it" {
  local h1=1111111111111111111111111111111111111111 id ask
  pr_item OPEN
  agent-queue set fix-crash 'tags=red cause:ab12cd34' >/dev/null
  run cmd_reap
  for _ in 1 2 3; do fix_ended "$h1" FAIL; run cmd_reap; done
  assert_output --partial "asked about queue item fix-crash (PR o/game#12 is red at ${h1:0:12} after 2 fix-ci tries, ask "
  assert_not_called 'ptask game --owner agent add'
  assert_not_called 'ptask game add'
  id=$(agent-queue show fix-crash --json | jq -r '.ask // ""')
  [ -n "$id" ] || fail "the item records no ask"
  ask=$(agent-ask show "$id")
  grep -qx 'status: pending' <<<"$ask" || fail "ask $id is not pending: $ask"
  grep -qx 'blocker: fleet-dispatch/game:cause-ab12cd34' <<<"$ask" || fail "ask $id is not keyed by the cause: $ask"
  assert_equal "$(agent-queue show fix-crash --json | jq -r '[.state, .fix_human] | join("|")')" "done|$h1 fix"
  # asked once: the stamp holds, so the next pass posts nothing more
  run cmd_reap
  refute_output --partial 'asked about queue item fix-crash'
  assert_equal "$(grep -c '^blocker: fleet-dispatch/game:cause-ab12cd34$' "$HOME"/.agent/asks/*/*.md)" 1
  # a second item on that cause, stuck past its hours, joins the standing ask rather than posting or filing another
  started_item fix-crash-p2 lab:game-agent-2 run '' 'board:game:fix crash p2'
  sed -i 's/^---$/tags: red cause:ab12cd34\n---/' "$AGENT_QUEUE_DIR"/running/*-fix-crash-p2.md
  mkdir -p "$FLEET_DISPATCH_DIR/stuck"; printf '0 0\nchore(review): probe\n' > "$FLEET_DISPATCH_DIR/stuck/fix-crash-p2"   # stuck since the epoch: past its hours
  run reap_stuck fix-crash-p2 "$(agent-queue show fix-crash-p2 --json)" "queue item fix-crash-p2: probe" "chore(review): probe"
  assert_output "queue item fix-crash-p2 (ask $id, returned to its board row behind ask $id)"
  assert_equal "$(agent-queue show fix-crash-p2 --json | jq -r '.ask // ""')" "$id"
  assert_equal "$(grep -c '^blocker: fleet-dispatch/game:cause-ab12cd34$' "$HOME"/.agent/asks/*/*.md)" 1
  assert_not_called 'ptask game --owner agent add'
  # NEGATIVE CONTROL: an item with no cause keys the ask on itself, so it posts its own
  started_item lone lab:game-agent-3 run '' 'board:game:lone'
  printf '0 0\nchore(review): probe\n' > "$FLEET_DISPATCH_DIR/stuck/lone"
  run reap_stuck lone "$(agent-queue show lone --json)" "queue item lone: probe" "chore(review): probe"
  refute_output "queue item lone (ask $id)"
  assert_output --regexp '^queue item lone \(ask ([A-Za-z0-9_-]+), returned to its board row behind ask \1\)$'
}


# ar-4229 (2026-11-23): its green PR got a lander while ask yaEAMh, which an earlier run of it posted with no --task, held the merge.
@test "reap: a green parked PR whose run posted an untagged ask gets no lander: the item goes back to its row behind that ask (ar-4892, ar-7309, ar-10131, ar-11992)" {
  local h1=1111111111111111111111111111111111111111 it id x
  pr_item OPEN
  agent-queue claim fix-crash --sid run-2 >/dev/null
  run cmd_reap
  assert_output --partial 'review queue item fix-crash (PR o/game#12 open'
  # NEGATIVE CONTROL: an untagged ask from a session that never ran it, or its run's ask filed for another task, holds nothing
  x=$(CLAUDE_CODE_SESSION_ID=else-9 agent-ask post --project game --options 'a=yes|b=no' 'something else?')
  o=$(CLAUDE_CODE_SESSION_ID=run-2 agent-ask post --project game --task other-x --options 'a=yes|b=no' 'about other-x?')
  it=$(agent-queue show fix-crash --json)
  run item_ask fix-crash "$it"
  assert_success
  assert_output ''
  # One open question per session (#990): the other-x ask closes before the run asks its own.
  agent-ask drop "$o" superseded >/dev/null
  # Its run's own untagged ask holds it, on whatever project the run filed it (yaEAMh was home-config, its item agent-runtime).
  # post checks --project against the map agent-queue reads, so the other project is registered there.
  jq '.trackers.tools = {repo: null}' "$DISPATCH_PROJECT_MAP" > "$DISPATCH_PROJECT_MAP.tmp" && mv "$DISPATCH_PROJECT_MAP.tmp" "$DISPATCH_PROJECT_MAP"
  id=$(CLAUDE_CODE_SESSION_ID=run-2 agent-ask post --project tools --options 'land=land it|close=close it' 'land or close o/game#12?')
  run item_ask fix-crash "$it"
  assert_output "$id=land+close"
  # An ask the item names (ask:) still comes before an untagged one.
  run item_ask fix-crash "$(jq --arg x "$x" '.ask = $x' <<<"$it")"
  assert_output "$x=a+b"
  fix_ended "$h1" PASS
  run cmd_reap
  assert_success
  assert_output --partial "queue item fix-crash returned to its board row behind ask $id"
  refute_output --partial 'land queue item fix-crash'
}


# ar-2589: #2182's fix-ci tries were spent on a superseded red at 4bbda5c; that head read green and sat in review, ownerless.
# ar-9811: the escalation is an ask the item waits on, so the head is never ownerless; the answer sends it back.
@test "reap: an escalated head waits on its ask even once green; the answer requeues it and that head gets a lander on its own count" {
  local h1=1111111111111111111111111111111111111111 id
  pr_item OPEN
  run cmd_reap
  for _ in 1 2 3; do fix_ended "$h1" FAIL; run cmd_reap; done
  assert_output --partial "asked about queue item fix-crash (PR o/game#12 is red at ${h1:0:12} after 2 fix-ci tries"
  id=$(agent-queue show fix-crash --json | jq -r .ask)
  assert_equal "$(agent-queue show fix-crash --json | jq -r '[.state, .pr, .ask] | join("|")')" "done|o/game#12|$id"
  # back on its row behind the ask, its head going green starts nothing: no run, no lander (ar-10131, ar-11992)
  printf 'OPEN - %s PASS\n' "$h1" > "$NOTES_FIXTURE/pr.state"
  run cmd_reap
  refute_output --partial 'land queue item fix-crash'
  run agent-queue next
  assert_failure
  ( SETTINGS_OVERRIDES=/dev/null; agent-ask answer "$id" retry && agent-ask deliver --all ) >/dev/null 2>&1
  promote_back
  assert_equal "$(agent-queue show fix-crash --json | jq -r .state)" queued
  # the answered run ended with the PR open and green: the lander's count is its own
  fix_ended "$h1" PASS
  run cmd_reap
  assert_output --partial "land queue item fix-crash (PR o/game#12 green at ${h1:0:12}, try 1 of 2)"
  assert_equal "$(agent-queue show fix-crash --json | jq -r '[.state, .pr_owner, .fix_human] | join("|")')" "queued|land|$h1 fix"
  run item_brief "$(agent-queue show fix-crash --json)"
  refute_output --partial '/fix-ci'
  # its lands spent at that head too: one more ask, then quiet on either color
  fix_ended "$h1" PASS; run cmd_reap
  fix_ended "$h1" PASS; run cmd_reap
  assert_output --partial "asked about queue item fix-crash (PR o/game#12 is green at ${h1:0:12} after 2 land tries"
  assert_equal "$(agent-queue show fix-crash --json | jq -r '[.state, .fix_human] | join("|")')" "done|$h1 fix land"
  for ci in PASS FAIL; do
    printf 'OPEN - %s %s\n' "$h1" "$ci" > "$NOTES_FIXTURE/pr.state"; run cmd_reap
    refute_output --partial 'fix-crash'
  done
  # a stamp from before it named owners (the head alone, as #2182's was) and from before ar-9811 (a row's: no ask) is
  # asked about once, not held forever (ar-9901: ar-9452's PR sat parked); the answer releases it, and it still quiets only the spent owner
  id=$(agent-queue show fix-crash --json | jq -r .ask)
  ( SETTINGS_OVERRIDES=/dev/null; agent-ask answer "$id" retry && agent-ask deliver --all ) >/dev/null 2>&1
  promote_back
  local h2=2222222222222222222222222222222222222222
  agent-queue set fix-crash "fix_human=$h2" "fix_tries=2 $h2" land_tries= ask= >/dev/null
  fix_ended "$h2" FAIL; run cmd_reap
  assert_output --partial "asked about queue item fix-crash (PR o/game#12 is red at ${h2:0:12} after 2 fix-ci tries, ask "
  refute_output --partial 'fix-ci queue item fix-crash'
  id=$(agent-queue show fix-crash --json | jq -r '.ask // ""')
  [ -n "$id" ] || fail "the row-stamped item records no ask"
  grep -qx 'kind: gate' <<<"$(agent-ask show "$id")" || fail "a row-stamp's first ask is not a gate: $(agent-ask show "$id")"
  assert_equal "$(agent-queue show fix-crash --json | jq -r '[.state, .fix_human] | join("|")')" "done|$h2 fix"
  ( SETTINGS_OVERRIDES=/dev/null; agent-ask answer "$id" retry && agent-ask deliver --all ) >/dev/null 2>&1
  promote_back
  fix_ended "$h2" PASS; run cmd_reap
  assert_output --partial "land queue item fix-crash (PR o/game#12 green at ${h2:0:12}, try 1 of 2)"
  # its lander carries the stamp written out, so the hub reads its owners as this pass did
  assert_equal "$(agent-queue show fix-crash --json | jq -r .fix_human)" "$h2 fix"
  fix_ended "$h2" PASS; run cmd_reap
  fix_ended "$h2" PASS; run cmd_reap
  assert_output --partial "asked about queue item fix-crash (PR o/game#12 is green at ${h2:0:12} after 2 land tries"
  assert_equal "$(agent-queue show fix-crash --json | jq -r .fix_human)" "$h2 fix land"
  # answered retry, its run left the same head: asked again (ar-9811), the stamp naming each owner once; while that ask is open, quiet
  id=$(agent-queue show fix-crash --json | jq -r .ask)
  ( SETTINGS_OVERRIDES=/dev/null; agent-ask answer "$id" retry && agent-ask deliver --all ) >/dev/null 2>&1
  promote_back
  fix_ended "$h2" PASS; run cmd_reap
  assert_output --partial "asked about queue item fix-crash (PR o/game#12 is green at ${h2:0:12} after 2 land tries"
  refute_output --partial "asked about queue item fix-crash (PR o/game#12 is green at ${h2:0:12} after 2 land tries, ask $id"
  assert_equal "$(agent-queue show fix-crash --json | jq -r '[.state, .fix_human] | join("|")')" "done|$h2 fix land"
}


# One case table for the rule, read by hub-core's queue::fix_human_escalated test too, so the hub cannot diverge from dispatch.
@test "fix_human_escalated: every row of tests/fixtures/fix-human-stamp.tsv" {
  local n=0 bad='' stamp owner head want case got out
  while IFS=$'\t' read -r stamp owner head want case; do
    [ "$stamp" != - ] || stamp=''
    if out=$(fix_human_escalated "$stamp" "$owner" "$head"); then got=yes; else got=no; fi
    [ "$got" = "$want" ] || bad="$bad'$stamp' $owner at $head -> $got (want $want): $case"$'\n'
    # own_parked_pr keeps a stamp for this head by its printed owners, and clears one for another head
    if [ "${stamp%% *}" = "$head" ]; then want=owners; else want=none; fi
    [ -n "$out" ] && got=owners || got=none
    [ "$got" = "$want" ] || bad="$bad'$stamp' $owner at $head printed $got (want $want): $case"$'\n'
    n=$((n + 1))
  done < <(grep -v '^#' "$REPO_ROOT/tests/fixtures/fix-human-stamp.tsv" | grep -v '^$')
  [ "$n" -ge 14 ] || fail "the fixture lost its rows: $n"
  [ -z "$bad" ] || fail "$bad"
}


# 2026-11-12: 26 items sat in review, 11 of them on green PRs nobody was asked to merge.
@test "reap: a green PR parked in review gets a lander twice per head, then one ask; red and green keep their own counts" {
  local h1=1111111111111111111111111111111111111111 h2=2222222222222222222222222222222222222222
  pr_item OPEN
  run cmd_reap
  assert_output --partial 'review queue item fix-crash'
  fix_ended "$h1" PASS
  run cmd_reap
  assert_success
  assert_output --partial "land queue item fix-crash (PR o/game#12 green at ${h1:0:12}, try 1 of 2)"
  assert_equal "$(agent-queue show fix-crash --json | jq -r '[.state, .land_tries, .pr_owner, .mode, .fix_tries // ""] | join("|")')" "queued|1 $h1|land|oneshot|"
  # its brief decides it: land through agent-land, close with a reason, or ask; never fix-ci
  run item_brief "$(agent-queue show fix-crash --json)"
  assert_line --index 0 --partial 'Its PR o/game#12 is open and green at 111111111111'
  assert_output --partial 'ingest-prs/SKILL.md'
  assert_output --partial 'agent-land 12 --repo o/game --item fix-crash'
  assert_output --partial 'fleet-dispatch item-tier fix-crash'
  assert_output --partial 'never deleting the branch'
  refute_output --partial '/fix-ci'
  # the lander pushed a base merge and it went red: fix-ci owns that head, on its own count
  fix_ended "$h2" FAIL
  run cmd_reap
  assert_output --partial "fix-ci queue item fix-crash (PR o/game#12 red at ${h2:0:12}, try 1 of 2)"
  assert_equal "$(agent-queue show fix-crash --json | jq -r '[.pr_owner, .land_tries] | join("|")')" "fix|1 $h1"
  run item_brief "$(agent-queue show fix-crash --json)"
  assert_line --index 0 '/fix-ci o/game#12'
  # green again and the lander ended without landing, twice: one ask its row waits on, no row filed, then quiet
  fix_ended "$h2" PASS
  run cmd_reap
  assert_output --partial 'land queue item fix-crash (PR o/game#12 green at 222222222222, try 2 of 2)'
  fix_ended "$h2" PASS
  run cmd_reap
  assert_output --partial "asked about queue item fix-crash (PR o/game#12 is green at ${h2:0:12} after 2 land tries, ask "
  assert_not_called 'ptask game --owner agent add'
  run cmd_reap
  refute_output --partial 'fix-crash'
  assert_equal "$(agent-queue show fix-crash --json | jq -r .state)" done
  # answered, a pushed red head: both counts start again, so its green after fix-ci gets a lander, not a second ask
  ( SETTINGS_OVERRIDES=/dev/null; agent-ask answer "$(agent-queue show fix-crash --json | jq -r .ask)" retry && agent-ask deliver --all ) >/dev/null 2>&1
  promote_back
  fix_ended 3333333333333333333333333333333333333333 FAIL
  run cmd_reap
  assert_output --partial 'fix-ci queue item fix-crash (PR o/game#12 red at 333333333333, try 1 of 2)'
  fix_ended 4444444444444444444444444444444444444444 PASS
  run cmd_reap
  assert_output --partial 'land queue item fix-crash (PR o/game#12 green at 444444444444, try 1 of 2)'
}


@test "a fix-ci or land item_brief carries the item's comments after its PR brief" {
  pr_item OPEN
  agent-queue set fix-crash "land_tries=1 $OID" pr_owner=land >/dev/null
  local c='[{"at":"2026-12-10T03:00:00Z","by":"human","text":"land it by hand"}]' it
  it=$(agent-queue show fix-crash --json | jq -c --argjson c "$c" '.comments = $c')
  run item_brief "$it"
  assert_line '  2026-12-10T03:00:00Z human: land it by hand'
  agent-queue set fix-crash "fix_tries=1 $OID" pr_owner=fix >/dev/null
  it=$(agent-queue show fix-crash --json | jq -c --argjson c "$c" '.comments = $c')
  run item_brief "$it"
  assert_line --index 0 '/fix-ci o/game#12'
  assert_line '  2026-12-10T03:00:00Z human: land it by hand'
  # NEGATIVE CONTROL: no comments, no heading.
  run item_brief "$(agent-queue show fix-crash --json)"
  refute_output --partial 'Comments left'
}


# ar-8584: p50's lander ran `agent-land 5201 --item p50` with no --plan/--phase, so hamster's P50 box stayed open after the merge.
@test "a land brief lands an item holding one open plan phase with that phase's --plan and --phase" {
  pr_item OPEN
  cat > "$SANDBOX/plan.md" <<'EOF'
# p

## Phases

- [x] P1 first
- [ ] P2 the user's fix (after 1)
- [ ] P3 last
EOF
  agent-queue set fix-crash "land_tries=1 $OID" pr_owner=land "plan=$SANDBOX/plan.md" phases=2 >/dev/null
  run item_brief "$(agent-queue show fix-crash --json)"
  assert_output --partial "agent-land 12 --repo o/game --item fix-crash --plan $SANDBOX/plan.md --phase 'P2 the user'\\''s fix (after 1)' in the foreground"
  # NEGATIVE CONTROL: an item holding two phases, or none, gets the bare landing.
  agent-queue set fix-crash phases='2 3' >/dev/null
  run item_brief "$(agent-queue show fix-crash --json)"
  assert_output --partial 'agent-land 12 --repo o/game --item fix-crash in the foreground'
  refute_output --partial '--phase'
  # a held phase already ticked, and an item with no plan, get the bare landing too
  sed -i 's/^- \[ \] P2/- [x] P2/' "$SANDBOX/plan.md"
  agent-queue set fix-crash phases=2 >/dev/null
  run item_brief "$(agent-queue show fix-crash --json)"
  refute_output --partial '--phase'
  run item_brief "$(agent-queue show fix-crash --json | jq -c 'del(.plan)')"
  assert_output --partial 'agent-land 12 --repo o/game --item fix-crash in the foreground'
}


# ar-6518: the lander of .dotfiles-private#194, a Forgejo PR, was told `gh pr view 194 -R`, which read the GitHub mirror's #194, merged in October.
@test "a land, fix-ci or continue brief reads, checks out and closes a Forgejo PR through Forgejo, never gh" {
  fj_item open success
  agent-queue set fix-crash "land_tries=1 $OID" "fix_tries=1 $OID" pr_owner=land >/dev/null
  local it fix rest
  it=$(agent-queue show fix-crash --json)
  fix=$(jq -c '.pr_owner = "fix"' <<<"$it"); rest=$(jq -c 'del(.pr_owner, .fix_tries, .land_tries)' <<<"$it")
  run item_brief "$it"
  assert_output --partial 'it is on Forgejo (git.example.test/o/game), not GitHub'
  assert_output --partial '| curl -s -K - https://git.example.test/api/v1/repos/o/game/pulls/12'
  assert_output --partial 'git worktree add ~/.worktrees/<repo>-<head> -b <head> <remote>/<head>'
  assert_output --partial 'POST https://git.example.test/api/v1/repos/o/game/issues/12/comments'
  # ar-10037: the close waits on the comment's 201, and a non-201 POST or PATCH fails the item naming the status (ar-11251: Forgejo answers a PATCH close 201)
  assert_output --partial "issues/12/comments with {\"body\": \"<reason>\"}, reading its HTTP status (curl -w '%{http_code}'); only when that POST returns 201, PATCH https://git.example.test/api/v1/repos/o/game/pulls/12 with {\"state\": \"closed\"}, reading its status the same way."
  assert_output --partial 'On any other POST status do not PATCH, and on a PATCH status other than 201: the PR is still open, so end the item naming that status, agent-queue move fix-crash done --status failed --why "Forgejo <POST comment|PATCH close> on #12 returned <status>, PR left open", never deleting the branch'
  assert_output --partial 'agent-land 12 --repo o/game --item fix-crash'
  refute_output --partial 'gh pr '
  run item_brief "$fix"
  assert_output --partial 'never a new one: it is on Forgejo (git.example.test/o/game)'
  refute_output --partial 'gh pr '
  run item_brief "$rest"
  assert_output --partial 'check out its head branch (it is on Forgejo (git.example.test/o/game)'
  refute_output --partial 'gh pr '
  # NEGATIVE CONTROL: the same ref with no Forgejo remote is a GitHub PR, read with gh.
  git -C "$SANDBOX/repos/game" remote remove forgejo
  run item_brief "$it"
  assert_output --partial 'gh pr view 12 -R o/game, its diff and checks'
  assert_output --partial 'gh pr checkout 12 -R o/game;'
  refute_output --partial 'Forgejo'
  run item_brief "$fix"
  assert_output --partial 'never a new one: gh pr checkout 12 -R o/game here (when git'
  run item_brief "$rest"
  assert_output --partial 'check out its head branch (gh pr checkout 12 -R o/game)'
}

# ar-10646: ar-10626 landed BlackNBrownStudios/.dotfiles#6428 --partial, and its requeued run's brief said Forgejo
# .dotfiles-private#583 "merged as a partial landing" while it was open: its brief named the first pr: ref.
@test "a partial's brief names the PR it merged and the open Forgejo PR still to land, through Forgejo, never gh" {
  fj_item open success
  AQ_PR_PROVEN=1 agent-queue set fix-crash partial=yes 'pr=o/game#12 o/core#5' landed_by=s1=o/core#5 >/dev/null
  run item_brief "$(agent-queue show fix-crash --json)"
  assert_success
  # NEGATIVE CONTROL: before partial_landed this read "merged o/game#12 as a partial landing".
  assert_output --partial 'merged o/core#5 as a partial landing (agent-land --partial), and o/game#12 has no landing recorded yet'
  assert_output --partial "check out o/game#12's head branch (it is on Forgejo (git.example.test/o/game), so use no gh for it"
  refute_output --partial 'merged o/game#12'
  refute_output --partial 'gh pr '
  # With nothing left to land, it names the merged PR to close on.
  AQ_PR_PROVEN=1 agent-queue set fix-crash 'landed_by=s1=o/core#5 s2=o/game#12' >/dev/null
  run item_brief "$(agent-queue show fix-crash --json)"
  assert_output --partial 'merged o/core#5 o/game#12 as a partial landing'
  assert_output --partial 'close it that way on o/game#12.'
}

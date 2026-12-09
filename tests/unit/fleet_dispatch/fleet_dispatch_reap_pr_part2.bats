#!/usr/bin/env bats
# The second half of fleet_dispatch_reap_pr.bats (see its header), split so CI shards can spread them (ar-8405).
# The setup and fixtures both use are in fleet_dispatch_reap_pr.bash beside it.
# shard-seconds: 352 (half of the 704 s main run 48312435948 measured for fleet_dispatch_reap_pr.bats; tests/shard.sh reads it until main's table lists this file)

load 'fleet_dispatch_reap_pr'

# ar-8163 (2026-12-04): dotfiles#4542's escalation met the agent-runtime board's full daily cap (notes exit 6) and was "not filed" every pass.
@test "reap: a spent PR whose agent board's daily cap is full goes to the human sheet once, never 'not filed'" {
  local h1=1111111111111111111111111111111111111111
  pr_item OPEN
  run cmd_reap
  printf '6\ngame has taken its 10 new agent rows for today\n' > "$NOTES_FIXTURE/refuse.game.agent"
  for _ in 1 2 3; do fix_ended "$h1" FAIL; run cmd_reap; done
  refute_output --partial 'not filed'
  assert_output --partial 'agent row for queue item fix-crash (PR o/game#12 red after 2 fix-ci tries, on the game sheet (the game board refused it: notes exit 6))'
  assert_output --partial 'fleet-dispatch: the game board did not take the escalation (notes exit 6: game has taken its 10 new agent rows for today), so it goes to the human sheet'
  assert_called "notes --profile bnb ptask game add fix(ci): PR o/game#12 is red at ${h1:0:12} after 2 fix-ci tries; fix it or close it (queue item fix-crash) #red #escalate #size/s --origin fleet-dispatch"
  assert_equal "$(agent-queue show fix-crash --json | jq -r .fix_human)" "$h1 fix"
  # filed once: the stamp holds, so the next pass asks no board
  fix_ended "$h1" FAIL; run cmd_reap
  refute_output --partial 'fix-crash'
  assert_equal "$(grep -c 'ptask game add fix(ci)' "$NOTES_FIXTURE/calls.log")" 1
  # NEGATIVE CONTROL: a reap_stuck row is no escalation, so the same refusal leaves it for the next pass
  run file_row agent "$(agent-queue show fix-crash --json)" "chore(x): probe"
  assert_output --partial 'not filed: the game board did not take the row (notes exit 6)'
}

# No intake hold (the human, 2026-12-07: "there should be no intake hold"): file_row reads none, so an `intake`
# hold left set stops no row; notes alone decides, and its refusal is still said.
@test "reap: with an intake hold set a spent PR's row is filed on its board once; a board notes refuses is still said (negative control)" {
  local h1=1111111111111111111111111111111111111111 out=''
  pr_item OPEN
  run cmd_reap
  stub agent-hold '[ "$2" != intake ] || { echo "held: intake since 2026-12-05T11:22 by human: board cleanup"; exit 1; }'
  : > "$NOTES_FIXTURE/calls.log"
  for _ in 1 2 3; do fix_ended "$h1" FAIL; run cmd_reap; out+=$output$'\n'; done
  assert_equal "$(grep -c 'agent row for queue item fix-crash (PR o/game#12 red after 2 fix-ci tries, on the game board)' <<<"$out")" 1
  refute grep -q 'held: intake' <<<"$out"
  assert_equal "$(grep -c 'ptask game --agent add ' "$NOTES_FIXTURE/calls.log")" 1   # the board was asked once, not parked
  assert_equal "$(agent-queue show fix-crash --json | jq -r '.fix_human // ""')" "$h1 fix"
  run cmd_stopped
  refute_output --partial 'Stalled since'
  printf '6\ngame is paused for intake\n' > "$NOTES_FIXTURE/refuse.game"
  run file_row agent "$(agent-queue show fix-crash --json)" "chore(x): probe"
  assert_output --partial 'not filed: the game board did not take the row (notes exit 6)'
}

# ar-4229 (2026-11-23): its green PR got a lander while ask yaEAMh, which an earlier run of it posted with no --task, held the merge.
@test "reap: a green parked PR whose run posted an untagged ask gets no lander: the item waits in waiting/ behind that ask (ar-4892, ar-7309)" {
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
  agent-ask cancel "$o" superseded >/dev/null
  # Its run's own untagged ask holds it, on whatever project the run filed it (yaEAMh was home-config, its item agent-runtime).
  id=$(CLAUDE_CODE_SESSION_ID=run-2 agent-ask post --project tools --options 'land=land it|close=close it' 'land or close o/game#12?')
  run item_ask fix-crash "$it"
  assert_output "$id=land+close"
  # An ask the item names (ask:) still comes before an untagged one.
  run item_ask fix-crash "$(jq --arg x "$x" '.ask = $x' <<<"$it")"
  assert_output "$x=a+b"
  fix_ended "$h1" PASS
  run cmd_reap
  assert_success
  assert_output --partial "queue item fix-crash waiting on ask $id"
  refute_output --partial 'land queue item fix-crash'
}

# ar-2589: #2182's fix-ci tries were spent on a superseded red at 4bbda5c; that head read green and sat in review, ownerless.
@test "reap: a head whose fix-ci tries were escalated and then reads green gets a lander, once its land tries are its own" {
  local h1=1111111111111111111111111111111111111111
  pr_item OPEN
  run cmd_reap
  for _ in 1 2 3; do fix_ended "$h1" FAIL; run cmd_reap; done
  assert_output --partial 'agent row for queue item fix-crash (PR o/game#12 red after 2 fix-ci tries'
  fix_ended "$h1" PASS
  run cmd_reap
  assert_output --partial "land queue item fix-crash (PR o/game#12 green at ${h1:0:12}, try 1 of 2)"
  assert_equal "$(agent-queue show fix-crash --json | jq -r '[.state, .pr_owner, .fix_human] | join("|")')" "queued|land|$h1 fix"
  run item_brief "$(agent-queue show fix-crash --json)"
  refute_output --partial '/fix-ci'
  # its lands spent at that head too: one more row, then quiet on either color
  fix_ended "$h1" PASS; run cmd_reap
  fix_ended "$h1" PASS; run cmd_reap
  assert_output --partial 'agent row for queue item fix-crash (PR o/game#12 green after 2 land tries'
  assert_equal "$(agent-queue show fix-crash --json | jq -r .fix_human)" "$h1 fix land"
  for ci in PASS FAIL; do
    fix_ended "$h1" "$ci"; run cmd_reap
    refute_output --partial 'fix-crash'
  done
  # a stamp from before it named owners (the head alone, as #2182's was) still quiets only the spent owner
  local h2=2222222222222222222222222222222222222222
  agent-queue set fix-crash "fix_human=$h2" "fix_tries=2 $h2" land_tries= >/dev/null
  fix_ended "$h2" FAIL; run cmd_reap
  refute_output --partial 'fix-crash'
  fix_ended "$h2" PASS; run cmd_reap
  assert_output --partial "land queue item fix-crash (PR o/game#12 green at ${h2:0:12}, try 1 of 2)"
  # its lander carries the stamp written out, so the hub reads its owners as this pass did
  assert_equal "$(agent-queue show fix-crash --json | jq -r .fix_human)" "$h2 fix"
  fix_ended "$h2" PASS; run cmd_reap
  fix_ended "$h2" PASS; run cmd_reap
  assert_output --partial 'agent row for queue item fix-crash (PR o/game#12 green after 2 land tries'
  assert_equal "$(agent-queue show fix-crash --json | jq -r .fix_human)" "$h2 fix land"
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
@test "reap: a green PR parked in review gets a lander twice per head, then one agent row; red and green keep their own counts" {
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
  # green again and the lander ended without landing, twice: one agent row, then quiet
  fix_ended "$h2" PASS
  run cmd_reap
  assert_output --partial 'land queue item fix-crash (PR o/game#12 green at 222222222222, try 2 of 2)'
  fix_ended "$h2" PASS
  run cmd_reap
  assert_output --partial 'agent row for queue item fix-crash (PR o/game#12 green after 2 land tries, on the game board)'
  assert_called "notes --profile bnb ptask game --agent add chore(review): PR o/game#12 is green at ${h2:0:12} after 2 land tries; land it"
  run cmd_reap
  refute_output --partial 'fix-crash'
  assert_equal "$(agent-queue show fix-crash --json | jq -r .state)" review
  # a pushed red head: both counts start again, so its green after fix-ci gets a lander, not a second row
  fix_ended 3333333333333333333333333333333333333333 FAIL
  run cmd_reap
  assert_output --partial 'fix-ci queue item fix-crash (PR o/game#12 red at 333333333333, try 1 of 2)'
  fix_ended 4444444444444444444444444444444444444444 PASS
  run cmd_reap
  assert_output --partial 'land queue item fix-crash (PR o/game#12 green at 444444444444, try 1 of 2)'
}

# ar-6518: the lander of .dotfiles-private#194, a Forgejo PR, was told `gh pr view 194 -R`, which read the GitHub mirror's #194, merged in October.
@test "a land, fix-ci or continue brief reads, checks out and closes a Forgejo PR through Forgejo, never gh" {
  fj_item open success
  agent-queue set fix-crash "land_tries=1 $OID" "fix_tries=1 $OID" pr_owner=land >/dev/null
  local it; it=$(agent-queue show fix-crash --json)
  run land_brief "$it" claude
  assert_output --partial 'it is on Forgejo (git.example.test/o/game), not GitHub'
  assert_output --partial '| curl -s -K - https://git.example.test/api/v1/repos/o/game/pulls/12'
  assert_output --partial 'git worktree add ~/.worktrees/<repo>-<head> -b <head> <remote>/<head>'
  assert_output --partial 'POST https://git.example.test/api/v1/repos/o/game/issues/12/comments'
  assert_output --partial 'PATCH https://git.example.test/api/v1/repos/o/game/pulls/12 with {"state": "closed"}, never deleting the branch'
  assert_output --partial 'agent-land 12 --repo o/game --item fix-crash'
  refute_output --partial 'gh pr '
  run fix_ci_brief "$it" claude
  assert_output --partial 'never a new one: it is on Forgejo (git.example.test/o/game)'
  refute_output --partial 'gh pr '
  run pr_line "$it"
  assert_output --partial 'check out its head branch (it is on Forgejo (git.example.test/o/game)'
  refute_output --partial 'gh pr '
  # NEGATIVE CONTROL: the same ref with no Forgejo remote is a GitHub PR, read with gh.
  git -C "$SANDBOX/repos/game" remote remove forgejo
  run land_brief "$it" claude
  assert_output --partial 'gh pr view 12 -R o/game, its diff and checks'
  assert_output --partial 'gh pr checkout 12 -R o/game;'
  refute_output --partial 'Forgejo'
  run fix_ci_brief "$it" claude
  assert_output --partial 'never a new one: gh pr checkout 12 -R o/game here (when git'
  run pr_line "$it"
  assert_output --partial 'check out its head branch (gh pr checkout 12 -R o/game)'
}

# ar-3741: a PR in conflict with its base runs no checks, so it read NONE and sat in review with no owner.
@test "reap: takeover: a PR in conflict with its base gets a lander told to merge the base in, whatever its checks read" {
  local h1=1111111111111111111111111111111111111111
  pr_item OPEN
  stub model-lane 'echo "model-lane $*" >> "$NOTES_FIXTURE/calls.log"; echo "{\"dispatch_model\":\"opus\"}"'
  run cmd_reap
  # mergeable, checks not finished: still parked, no owner
  fix_ended "$h1" "NONE MERGEABLE"
  run cmd_reap
  assert_equal "$(agent-queue show fix-crash --json | jq -r .state)" review
  fix_ended "$h1" "NONE CONFLICTING"
  agent-queue set fix-crash lane_run=r-cfl >/dev/null
  run cmd_reap
  assert_success
  assert_output --partial "land queue item fix-crash (PR o/game#12 in conflict with its base at ${h1:0:12}, try 1 of 2)"
  # A conflict is the run's own: it rates redo, with its cause (ar-4725).
  assert_called 'model-lane outcome r-cfl redo --cause conflict'
  assert_equal "$(agent-queue show fix-crash --json | jq -r '[.state, .pr_owner, .land_tries] | join("|")')" "queued|land|1 $h1 conflict"
  run item_brief "$(agent-queue show fix-crash --json)"
  assert_line --index 0 --partial 'Its PR o/game#12 is open and in conflict with its base at 111111111111'
  assert_output --partial 'merge its base into its branch and resolve the conflicts'
  assert_output --partial 'agent-land 12 --repo o/game --item fix-crash'
  refute_output --partial 'open and green'
  # red and in conflict: the conflict first, on the lander's count
  fix_ended "$h1" "FAIL CONFLICTING"
  run cmd_reap
  assert_output --partial "land queue item fix-crash (PR o/game#12 in conflict with its base at ${h1:0:12}, try 2 of 2)"
  fix_ended "$h1" "FAIL CONFLICTING"
  run cmd_reap
  assert_output --partial 'agent row for queue item fix-crash (PR o/game#12 in conflict with its base after 2 land tries'
  assert_called "notes --profile bnb ptask game --agent add chore(review): PR o/game#12 is in conflict with its base at ${h1:0:12} after 2 land tries; land it"
}

@test "reap: takeover: an item with no PR whose session pushed work its trunk lacks is requeued from that branch twice, then fails" {
  takeover_item
  stub model-lane 'echo "model-lane $*" >> "$NOTES_FIXTURE/calls.log"; echo "{\"dispatch_model\":\"opus\"}"'
  agent-queue set tk lane_run=r-tk >/dev/null
  run cmd_reap
  assert_success
  assert_output --partial "takeover queue item tk (branch work at ${WORK:0:12}, try 1 of 2)"
  assert_called 'model-lane outcome r-tk redo --cause takeover'
  assert_equal "$(agent-queue show tk --json | jq -r '[.state, .salvage, .takeover_tries] | join("|")')" "queued|work@$WORK|1"
  assert_equal "$(agent-queue show tk --json | jq -r .note)" "session game-agent-1 ended with its work on branch work at ${WORK:0:12}, not on origin/main; requeued from it (takeover 1 of 2)"
  run item_brief "$(agent-queue show tk --json)"
  assert_output --partial "left its unfinished work on branch work at $WORK on origin"
  # the taker ended too without closing it: the second try, then it fails as before
  for _ in 2 3; do
    agent-queue move tk running >/dev/null
    agent-queue set tk session=lab:game-agent-1 >/dev/null
    run cmd_reap
  done
  assert_output --partial 'failed queue item tk'
  assert_equal "$(agent-queue show tk --json | jq -r .takeover_tries)" 2
  grep -q "queue item tk requeued from branch work at ${WORK:0:12} (takeover 2 of 2)" "$FLEET_DISPATCH_JOURNAL" || fail "second takeover not logged"
}

@test "reap: takeover: a branch with nothing to land, or one its checkout cannot fetch, fails the item as before" {
  takeover_item
  agent-queue set tk "branch=work@$BASE" >/dev/null
  started_item gone lab:game-agent-2
  agent-queue set gone "branch=gone@0123456789abcdef0123456789abcdef01234567" >/dev/null
  run cmd_reap
  assert_success
  assert_output --partial 'failed queue item tk'
  assert_output --partial 'failed queue item gone'
  refute_output --partial 'takeover queue item'
}

@test "reap: a session that opened a PR from its pushed branch and never recorded it settles by that PR, not by a takeover" {
  branch_item OPEN
  run cmd_reap
  assert_success
  assert_output --partial 'review queue item tk (PR o/game#7 open'
  refute_output --partial 'takeover queue item'
  assert_equal "$(agent-queue show tk --json | jq -r '[.state, .pr] | join("|")')" "review|o/game#7"
  grep -qF "its branch's PR o/game#7 recorded" "$FLEET_DISPATCH_JOURNAL" || fail "recorded PR not logged"
  assert_equal "$(grep -c 'action reaped --from game --item tk' "$NOTES_FIXTURE/calls.log")" 1
}

@test "reap: the branch's merged PR closes the item ok with merged:" {
  branch_item MERGED
  git -C "$SANDBOX/repos/game" push -q origin "$WORK:refs/heads/main"
  run cmd_reap
  assert_equal "$(agent-queue show tk --json | jq -r '[.state, .status, .pr, .merged] | join("|")')" "done|ok|o/game#7|$WORK"
}

@test "reap: a PR at an older head than the branch's pushed work is no proof for it: the work is taken over" {
  branch_item MERGED 0123456789abcdef0123456789abcdef01234567
  run cmd_reap
  assert_output --partial "takeover queue item tk (branch work at ${WORK:0:12}"
  assert_equal "$(agent-queue show tk --json | jq -r '.pr // ""')" ""
}

@test "reap: a PR closed unmerged is no proof for the branch's work either: it is taken over, not failed" {
  branch_item CLOSED
  run cmd_reap
  assert_output --partial "takeover queue item tk (branch work at ${WORK:0:12}"
  assert_equal "$(agent-queue show tk --json | jq -r '.pr // ""')" ""
}

@test "reap: a branch no PR was opened from still takes over, and a Forgejo checkout is not read through gh" {
  branch_item OPEN
  stub gh 'printf "gh %s\n" "$*" >> "$NOTES_FIXTURE/calls.log"; echo "[]"'
  run cmd_reap
  assert_output --partial "takeover queue item tk (branch work at ${WORK:0:12}"
  assert_equal "$(agent-queue show tk --json | jq -r '.pr // ""')" ""
  mkdir -p "$SANDBOX/repos/game/.forgejo/workflows"; : > "$SANDBOX/repos/game/.forgejo/workflows/mirror-to-github.yaml"
  : > "$NOTES_FIXTURE/calls.log"
  run branch_pr "$(agent-queue show tk --json)"
  assert_failure
  assert_not_called 'gh pr list'
}

@test "reap: a Forgejo checkout's branch PR is read from the forge's API through so_branch_prs, not gh (ar-6862)" {
  fj_branch_item
  fj_list "$(fj_pr_json 3 false closed work "$WORK")" "$(fj_pr_json 7 true closed work "$WORK")" "$(fj_pr_json 8 false open other "$WORK")"
  run branch_pr "$(agent-queue show tk --json)"
  assert_success
  assert_output "o/game#7"
  assert_not_called 'gh pr list'
  grep -q 'git.example.test/api/v1/repos/o/game/pulls?state=all' "$NOTES_FIXTURE/fj.urls" || fail "the forge's PR list was not read"
}

@test "reap: branch_pr finds no PR (none, closed only, an older head) and says so by failing, never a PR called null#null (ar-6862)" {
  fj_branch_item
  fj_list "$(fj_pr_json 3 false closed work "$WORK")" "$(fj_pr_json 4 false open work 0123456789abcdef0123456789abcdef01234567)"
  run branch_pr "$(agent-queue show tk --json)"
  assert_failure
  assert_output ""
  fj_list
  run branch_pr "$(agent-queue show tk --json)"
  assert_failure
  assert_output ""
  stub gh 'echo "[]"'
  rm -rf "$SANDBOX/repos/game/.forgejo"
  run branch_pr "$(agent-queue show tk --json)"
  assert_failure
  assert_output ""
}

@test "reap: a Forgejo PR whose branch was deleted after the merge reads head.ref as refs/pull/N/head and still matches by its head sha (ar-6862)" {
  fj_branch_item
  fj_list "$(fj_pr_json 7 true closed refs/pull/7/head "$WORK")"
  run branch_pr "$(agent-queue show tk --json)"
  assert_success
  assert_output "o/game#7"
}

@test "reap: a green PR parked in review whose validate item is live gets no lander; that item's session lands it (ar-1689)" {
  local h1=1111111111111111111111111111111111111111
  pr_item OPEN
  run cmd_reap
  started_item validate-fix-crash-11111111 "" "" "" auto:validate queued
  agent-queue set fix-crash validate=validate-fix-crash-11111111 >/dev/null
  fix_ended "$h1" PASS
  run cmd_reap
  assert_success
  refute_output --partial 'land queue item fix-crash'
  assert_equal "$(agent-queue show fix-crash --json | jq -r .state)" review
  # once it is done, a green PR with nobody on it gets its lander again
  agent-queue cancel validate-fix-crash-11111111 --why test >/dev/null
  fix_ended "$h1" PASS
  run cmd_reap
  assert_output --partial "land queue item fix-crash (PR o/game#12 green at ${h1:0:12}, try 1 of 2)"
}

@test "reap: a stacked PR parked in review gets no lander while its after: item is live, a red one still gets fix-ci, and the lander starts once that item closes ok (ar-5878)" {
  local h1=1111111111111111111111111111111111111111
  pr_item OPEN
  run cmd_reap
  started_item dep lab:game-agent-2 "" "" human review
  agent-queue set fix-crash after=dep >/dev/null
  fix_ended "$h1" PASS
  run cmd_reap
  assert_success
  refute_output --partial 'land queue item fix-crash'
  assert_equal "$(agent-queue show fix-crash --json | jq -r '"\(.state) \(.note)"')" 'review PR o/game#12 green, stacked: its lander starts once dep closes ok'
  # in conflict with its base: still no lander, since agent-land would exit 4 all the same
  fix_ended "$h1" PASS CONFLICTING
  run cmd_reap
  refute_output --partial 'land queue item fix-crash'
  # red: fix-ci owns it while it waits, so it is green when dep lands
  fix_ended "$h1" FAIL
  run cmd_reap
  assert_output --partial 'fix-ci queue item fix-crash'
  # NEGATIVE CONTROL: once dep closed ok, the same green PR gets its lander on the next pass
  agent-queue set fix-crash fix_tries= pr_owner= >/dev/null
  agent-queue move dep done --status ok >/dev/null
  fix_ended "$h1" PASS
  run cmd_reap
  assert_output --partial "land queue item fix-crash (PR o/game#12 green at ${h1:0:12}, try 1 of 2)"
}

@test "reap: a legal-pr item's PR never gets a lander, green or in conflict, whatever its pr_owner reads; a red one still gets fix-ci (ar-7194)" {
  local h1=1111111111111111111111111111111111111111
  pr_item OPEN
  run cmd_reap
  agent-queue set fix-crash tags=legal-pr pr_owner=fix >/dev/null
  fix_ended "$h1" PASS
  run cmd_reap
  assert_success
  refute_output --partial 'land queue item fix-crash'
  assert_equal "$(agent-queue show fix-crash --json | jq -r .state)" review
  fix_ended "$h1" PASS CONFLICTING
  run cmd_reap
  refute_output --partial 'land queue item fix-crash'
  fix_ended "$h1" FAIL
  run cmd_reap
  assert_output --partial 'fix-ci queue item fix-crash'
}

@test "reap: negative control for legal-pr: the same green PR with pr_owner fix and no legal-pr tag gets its lander (ar-7194)" {
  local h1=1111111111111111111111111111111111111111
  pr_item OPEN
  run cmd_reap
  agent-queue set fix-crash pr_owner=fix >/dev/null
  fix_ended "$h1" PASS
  run cmd_reap
  assert_output --partial "land queue item fix-crash"
}

@test "reap: a green PR parked in review with pr_owner human gets no lander, a red one still gets fix-ci (ar-6896)" {
  local h1=1111111111111111111111111111111111111111
  pr_item OPEN
  run cmd_reap
  agent-queue set fix-crash pr_owner=human >/dev/null
  fix_ended "$h1" PASS
  run cmd_reap
  assert_success
  refute_output --partial 'land queue item fix-crash'
  assert_equal "$(agent-queue show fix-crash --json | jq -r .state)" review
  # red: fix-ci owns it, and its own landing parks it for the human again (agent-land workflow_gate)
  fix_ended "$h1" FAIL
  run cmd_reap
  assert_output --partial 'fix-ci queue item fix-crash'
}

#!/usr/bin/env bats
# fleet-dispatch, reap: settling an item by its PR, the fix-ci and lander owners of a parked PR, and takeovers of pushed work.
# One of the tests/unit/fleet_dispatch/*.bats files, split so CI shards can spread them (ar-6688);
# the fixtures and setup they share are in common.bash beside it.
# One of six files (fleet_dispatch_reap_pr.bats, then _part2 to _part6): as one file it was a shard by itself (ar-8405, ar-8486).
# The setup and fixtures all use are in fleet_dispatch_reap_pr.bash beside it.

load 'fleet_dispatch_reap_pr'


@test "reap: a gone session's item on a pending ask is held queued on it, one in review with no PR stays parked, and the next pass leaves both (ar-5661, ar-10131)" {
  project game beta "$SANDBOX/repos/game"
  started_item blocked lab:game-agent-1 run '' human
  started_item parked lab:game-agent-3 run '' human review
  id=$(agent-ask post --project game --task blocked --options 'a=keep it|b=drop it' 'which API?')
  agent-queue set blocked "note=waiting for the human to answer ask $id" lane_run=trial-1 >/dev/null
  stub model-lane 'echo "model-lane $*" >> "$NOTES_FIXTURE/calls.log"'

  run cmd_reap
  assert_success
  refute_output --partial 'failed queue item'
  # A pending ask on an item with no row holds it in queued/ on that ask, which dispatch starts nothing on
  # until the answer (ar-10131); a review item with no PR stays in review.
  assert_output --partial "queue item blocked queued on ask $id (game-agent-1 ended)"
  assert_equal "$(agent-queue show blocked --json | jq -r '[.state, .tags] | join("|")')" "queued|ask/$id/a/b"
  assert_equal "$(agent-queue show parked --json | jq -r .state)" review
  assert_equal "$(qfield "$(qitem review parked)" note)" 'session game-agent-3 ended; review without a PR'
  # The hold is no redo of the model's: its run files unrated, cause blocked (ar-7309).
  assert_equal "$(grep '^model-lane ' "$NOTES_FIXTURE/calls.log")" 'model-lane outcome trial-1 unrated --cause blocked'
  mtime=$(stat -c %y "$(qitem queued blocked)")
  dispatch_event() { echo "$*" >> "$NOTES_FIXTURE/events.log"; }
  : > "$NOTES_FIXTURE/calls.log"
  run cmd_reap
  assert_success
  assert_not_called 'ptask game --owner agent add'
  assert [ ! -e "$NOTES_FIXTURE/events.log" ]
  assert_equal "$(stat -c %y "$(qitem queued blocked)")" "$mtime"
  assert_equal "$(agent-queue show parked --json | jq -r .state)" review
}

# 2026-11-13 (ar-2267): consoles-p3 was closed status:failed while queued on an unanswered ask (OBAJTo);
# an item already queued must stay queued, not fail when its former session ends.
@test "reap: a queue item held on an unanswered ask stays queued, not failed (ar-2267)" {
  project game beta "$SANDBOX/repos/game"
  id=$(agent-ask post --project game --options 'a=yes|b=no' 'ship it?')
  started_item held lab:game-agent-1 '' '' human queued
  agent-queue set held ask="$id" >/dev/null

  run cmd_reap
  assert_success
  refute_output --partial 'failed queue item'
  assert_equal "$(agent-queue show held --json | jq -r .state)" queued
}


@test "reap: a gone session's merged PR closes the item ok with merged:, and its started row on merge proof" {
  pr_item MERGED
  run cmd_reap
  assert_success
  assert_output --partial 'closed game: fix crash (queue item fix-crash, PR o/game#12 merged)'
  f=$(ls "$AGENT_QUEUE_DIR"/done/*/*-fix-crash.md)
  assert_equal "$(qfield "$f" status) $(qfield "$f" merged)" "ok $OID"
  run grep -F 'ptask game --owner agent done fix crash' "$NOTES_FIXTURE/calls.log"
  assert_output "notes --profile bnb ptask game --owner agent done fix crash --proof pr:o/game#12 commit:${OID:0:12}"
  # The reap and the settle are on the chain log, as the runner's own writes.
  # The settle goes under the land stage, where the registry (the pipeline) folds it.
  run grep -o 'stage [a-z]* --action [a-z]* --from game --item fix-crash.* -- .*' "$NOTES_FIXTURE/calls.log"
  assert_output - <<OUT
stage dispatch --action reaped --from game --item fix-crash --id fix crash --why item was running --by fleet-dispatch -- session game-agent-1 gone
stage land --action settled --from game --item fix-crash --id fix crash --pr o/game#12 --sha $OID --by fleet-dispatch -- row closed on merge proof
OUT
}


@test "reap: a merged PR's row stays open while another open item names it, and closes once none does (ar-4657)" {
  pr_item MERGED
  # An ask's resume item shares the asking item's row (ask-resume asking_row).
  started_item asker '' '' '' 'board:game:fix crash' queued
  run cmd_reap
  assert_success
  refute_output --partial 'closed game'
  assert_equal "$(qfield "$(ls "$AGENT_QUEUE_DIR"/done/*/*-fix-crash.md)" status)" ok
  run grep -c 'ptask game --owner agent done fix crash' "$NOTES_FIXTURE/calls.log"
  assert_output 0
  # A --repeat rerun on the row keeps the slug, and is still another item: told apart by its file.
  local done_it; done_it=$(agent-queue show fix-crash --json)
  rm "$AGENT_QUEUE_DIR"/queued/*-asker.md
  started_item fix-crash '' '' '' 'board:game:fix crash' queued
  run row_close fix-crash '' "$done_it"
  assert_success
  refute_output --partial 'closed game'
  # Negative control: with no other item on the row, the same close takes it.
  rm "$AGENT_QUEUE_DIR"/queued/*-fix-crash.md
  run row_close fix-crash '' "$done_it"
  assert_success
  assert_output --partial 'closed game: fix crash (queue item fix-crash, PR o/game#12 merged)'
}


@test "reap: a merged PR's row stays open while another open item holds it only through takes: (ar-10893)" {
  pr_item MERGED
  run cmd_reap
  assert_success
  # The same done item on a row with no space in its id, which a takes: list can name.
  row game agent gm-7 '- [/] ship it'
  local done_it; done_it=$(agent-queue show fix-crash --json | jq -c '.row = "game:gm-7"')
  started_item taker lab:game-agent-2 '' '' human queued
  sed -i '/^---$/i takes: game:GM-7' "$AGENT_QUEUE_DIR"/queued/*-taker.md
  run row_close fix-crash '' "$done_it"
  assert_success
  refute_output --partial 'closed game: gm-7'
  # Negative control: with the taker gone, the same close takes the row.
  rm "$AGENT_QUEUE_DIR"/queued/*-taker.md
  run row_close fix-crash '' "$done_it"
  assert_success
  assert_output --partial 'closed game: gm-7'
}


@test "reap: a merged PR whose commit is not on origin/main closes the item but never the row" {
  pr_item MERGED 0123456789abcdef0123456789abcdef01234567
  run cmd_reap
  assert_success
  refute_output --partial 'closed game'
  assert_equal "$(qfield "$(ls "$AGENT_QUEUE_DIR"/done/*/*-fix-crash.md)" status)" ok
  run grep -c 'ptask .* done ' "$NOTES_FIXTURE/calls.log"
  assert_output 0
  grep -q 'row left started, no merge proof' "$FLEET_DISPATCH_JOURNAL" || fail "no reason logged"
  # ar-2897: every later pass found the same and logged it again; now once, and no row yet
  run row_close fix-crash
  run row_close fix-crash
  assert_equal "$(grep -c 'row left started, no merge proof' "$FLEET_DISPATCH_JOURNAL")" 1
  assert_not_called 'notes --profile bnb ptask game --owner agent add'
}


# A close notes refuses was a bare "failed" line on every pass that never said why (ucp-2587).
@test "reap: a close notes refuses logs its error once, row left started" {
  pr_item MERGED
  echo 'error: fix crash: the agent sheet is locked by another writer' > "$NOTES_FIXTURE/ptask.done.fail"
  run cmd_reap
  assert_success
  refute_output --partial 'closed game'
  assert_equal "$(qfield "$(ls "$AGENT_QUEUE_DIR"/done/*/*-fix-crash.md)" status)" ok
  grep -qF 'closing game row fix crash failed: fix crash not closed (error: fix crash: the agent sheet is locked by another writer)' "$FLEET_DISPATCH_JOURNAL" || fail "no reason logged: $(cat "$FLEET_DISPATCH_JOURNAL")"
  run row_close fix-crash
  run row_close fix-crash
  assert_equal "$(grep -c 'closing game row fix crash failed' "$FLEET_DISPATCH_JOURNAL")" 1
  assert_not_called 'notes --profile bnb ptask game --owner agent add'
  grep -qF -- '- [/] fix crash' "$NOTES_FIXTURE/rows.game.agent" || fail "row moved"
  # The error changing is the same fact: no new line.
  echo 'error: fix crash: the agent sheet is locked by a sync' > "$NOTES_FIXTURE/ptask.done.fail"
  run row_close fix-crash
  assert_equal "$(grep -c 'closing game row fix crash failed' "$FLEET_DISPATCH_JOURNAL")" 1
  # Past the orphan window it asks the human once, and files no board row (ar-9811).
  sed -i '1s/^[0-9]*/0/' "$FLEET_DISPATCH_DIR/stuck/fix-crash"   # stuck since the epoch: past its hours
  run row_close fix-crash
  assert_output --partial 'queue item fix-crash (ask '
  run row_close fix-crash
  refute_output --partial 'queue item fix-crash (ask '
  assert_equal "$(grep -rl 'dispatch cannot close game row fix crash' "$HOME/.agent/asks" | wc -l)" 1
  assert_not_called 'ptask game --owner agent add'
  # Once notes accepts the close, the row closes and the stuck marker goes.
  assert [ -e "$FLEET_DISPATCH_DIR/stuck/fix-crash" ]
  rm "$NOTES_FIXTURE/ptask.done.fail"
  run row_close fix-crash
  assert_output --partial 'closed game: fix crash'
  assert [ ! -e "$FLEET_DISPATCH_DIR/stuck/fix-crash" ]
  grep -qF -- '- [x] fix crash' "$NOTES_FIXTURE/rows.game.agent" || fail "row not closed"
}


# ar-9698: a landed parent notes refused for open children stayed started with no item, and board_orphan_started
# counted it for two days (ar-9091 under ar-9193, ar-9136 under ar-9360). It waits un-started, as agent-land leaves it.
@test "reap: a merged PR's row notes refuses for open children is un-started to close with them, no stuck line" {
  pr_item MERGED
  echo 'error: fix crash has 2 open child row(s) (gm-7, gm-8); pass --children drop to close them with it, or --children <id> to move them under another row' > "$NOTES_FIXTURE/ptask.done.fail"
  run cmd_reap
  assert_success
  assert_output --partial 'fix-crash: board row fix crash un-started, it closes with its open children (gm-7, gm-8)'
  refute_output --partial 'closed game'
  assert_equal "$(qfield "$(ls "$AGENT_QUEUE_DIR"/done/*/*-fix-crash.md)" status)" ok
  grep -qF -- '- [ ] fix crash' "$NOTES_FIXTURE/rows.game.agent" || fail "parent still started: $(cat "$NOTES_FIXTURE/rows.game.agent")"
  ! grep -qF 'closing game row fix crash failed' "$FLEET_DISPATCH_JOURNAL" || fail "logged as a failed close"
  assert [ ! -e "$FLEET_DISPATCH_DIR/stuck/fix-crash" ]
  # A later pass finds the row no longer started and leaves it: no second un-start, no board row.
  run row_close fix-crash
  assert_success
  refute_output --partial 'un-started'
  assert_not_called 'notes --profile bnb ptask game --owner agent add'
  # land_row's `open` reaches the open parent: notes' unstart would be a no-op there, so it is no un-start,
  # but the refusal it logs once, as before.
  run row_close fix-crash open "$(agent-queue show fix-crash --json)"
  assert_success
  refute_output --partial 'un-started'
  grep -qF 'closing game row fix crash failed: it has open child rows (gm-7, gm-8)' "$FLEET_DISPATCH_JOURNAL" || fail "open parent's refusal not logged"
  run row_close fix-crash open "$(agent-queue show fix-crash --json)"
  assert_equal "$(grep -c 'closing game row fix crash failed' "$FLEET_DISPATCH_JOURNAL")" 1
}


@test "reap: a gone session's open PR moves its item to review once, row untouched" {
  pr_item OPEN
  run cmd_reap
  assert_output --partial 'review queue item fix-crash (PR o/game#12 open'
  assert_equal "$(agent-queue show fix-crash --json | jq -r .state)" review
  run cmd_reap
  refute_output --partial 'review queue item'
  assert_equal "$(agent-queue show fix-crash --json | jq -r .state)" review
  grep -qF -- '- [/] fix crash' "$NOTES_FIXTURE/rows.game.agent" || fail "row moved"
}


# 2026-11-08 to 11-10: fix-traefik's home-config PR was open on Forgejo, and every reap pass asked gh,
# which sees only the GitHub mirror, and logged "could not read" (270 lines).
@test "reap: a Forgejo-canonical repo's PR is read from its Forgejo API, never gh: merged closes the item and row" {
  fj_item merged success
  run cmd_reap
  assert_success
  assert_output --partial 'closed game: fix crash (queue item fix-crash, PR o/game#12 merged)'
  f=$(ls "$AGENT_QUEUE_DIR"/done/*/*-fix-crash.md)
  assert_equal "$(qfield "$f" status) $(qfield "$f" merged)" "ok $OID"
  run grep -c '^gh pr view' "$NOTES_FIXTURE/calls.log"
  assert_output 0
  grep -qx 'https://git.example.test/api/v1/repos/o/game/pulls/12' "$NOTES_FIXTURE/fj.urls" || fail "Forgejo not asked"
  run grep -c sekret-token "$NOTES_FIXTURE/fj.urls"
  assert_output 0
  # every read, the checks too, carries the token on stdin, and rbw is asked once
  run grep -vc 'header = "Authorization: token sekret-token"' "$NOTES_FIXTURE/fj.auth"
  assert_output 0
  grep -q '/commits/1111111111111111111111111111111111111111/statuses' "$NOTES_FIXTURE/fj.auth" || fail "checks not read"
  run grep -c 'rbw get forgejo_repo_admin' "$RBW_FIXTURE/calls.log"
  assert_output 1
}


# 2026-12-08: about 12 PR_CLOSED_UNMERGED closes carried no end_reason, so fleet-bench counted them uncaused (ar-8501).
# ar-13462: ar-12468's #7696, closed as its land brief says for the merged #7841, was stamped failed the same way;
# ar-13211's #8158, whose replacement #8173 was still open, is the NEGATIVE CONTROL.
@test "reap: an item whose PR closed unmerged and whose run no classifier read closes failed with end_reason stopped, and one a merged PR superseded closes landed_by_other" {
  pr_item CLOSED
  started_item sup ''
  agent-queue set sup pr=o/game#14 >/dev/null
  local n by
  for n in 12:15 14:13; do
    by=${n#*:} n=${n%:*}
    printf 'CLOSED -\n' > "$NOTES_FIXTURE/pr.$n"
    jq -n --arg b "superseded by #$by: the same gate there. Branch kept." '{closedAt: "2026-12-31T17:51:41Z", comments: [{body: $b, createdAt: "2026-12-31T17:51:41Z"}]}' > "$NOTES_FIXTURE/close.$n"
  done
  printf 'MERGED %s\n' "$OID" > "$NOTES_FIXTURE/pr.13"; printf 'OPEN -\n' > "$NOTES_FIXTURE/pr.15"
  gh_script 'case "$*" in
*"--json closedAt,comments"*) jq -r "${@: -1}" "$NOTES_FIXTURE/close.$3" ;;
*"--json state "*) cut -d" " -f1 "$NOTES_FIXTURE/pr.$3" ;;
*) cat "$NOTES_FIXTURE/pr.$3" ;;
esac'
  run cmd_reap
  assert_output --partial 'closed queue item sup (landed by o/game#13, which superseded PR o/game#14)'
  f=$(ls "$AGENT_QUEUE_DIR"/done/*/*-sup.md)
  assert_equal "$(qfield "$f" status)|$(qfield "$f" end_reason)|$(qfield "$f" outcome)|$(qfield "$f" pr)|$(qfield "$f" merged)" "ok|landed_by_other|unrated|o/game#13|$OID"
  assert_output --partial 'failed queue item fix-crash (PR o/game#12 closed unmerged)'
  f=$(ls "$AGENT_QUEUE_DIR"/done/*/*-fix-crash.md)
  assert_equal "$(qfield "$f" status)" failed
  assert_equal "$(qfield "$f" end_reason)" stopped
  assert_equal "$(qfield "$f" note)" 'PR o/game#12 closed unmerged; session game-agent-1 ended (end_reason: stopped)'
}

@test "reap: a Forgejo PR open parks its item in review, then its red check gets a fix-ci owner; closed fails it" {
  fj_item open success
  run cmd_reap
  assert_output --partial 'review queue item fix-crash (PR o/game#12 open'
  # a warning is a pass, as Forgejo's combined state reads it: a lander, never fix-ci
  jq -c '.[0].status = "warning"' "$NOTES_FIXTURE/fj.status" > "$NOTES_FIXTURE/s" && mv "$NOTES_FIXTURE/s" "$NOTES_FIXTURE/fj.status"
  run cmd_reap
  refute_output --partial 'fix-ci'
  assert_output --partial 'land queue item fix-crash (PR o/game#12 green at 111111111111, try 1 of 2)'
  agent-queue move fix-crash running >/dev/null; agent-queue set fix-crash session=lab:game-agent-1 >/dev/null; agent-queue move fix-crash review >/dev/null
  jq -cn '[{id: 2, status: "failure", context: "checks / test"}, {id: 1, status: "success", context: "checks / lint"}]' > "$NOTES_FIXTURE/fj.status"
  run cmd_reap
  assert_output --partial 'fix-ci queue item fix-crash (PR o/game#12 red at 111111111111, try 1 of 2)'
  agent-queue move fix-crash running >/dev/null; agent-queue set fix-crash session=lab:game-agent-1 >/dev/null
  fj_pr closed
  run cmd_reap
  assert_output --partial 'failed queue item fix-crash (PR o/game#12 closed unmerged)'
}


# 2026-12-01 to 12-05: .dotfiles-private flipped to Forgejo, and its GitHub-era pr: Kblack0610/.dotfiles-private#1488
# was read as Forgejo PR 1488, so reap logged "could not read PR" and the item sat in running (ar-7566).
@test "reap: a ref that names the GitHub remote of a Forgejo checkout is read with gh, and one naming its Forgejo remote from Forgejo" {
  fj_item merged success
  git -C "$SANDBOX/repos/game" remote add github https://github.com/O/game.git
  agent-queue set fix-crash pr=O/game#12 >/dev/null
  printf 'CLOSED %s\n' "$OID" > "$NOTES_FIXTURE/pr.state"
  gh_script 'printf "gh %s\n" "$*" >> "$NOTES_FIXTURE/calls.log"
case "$*" in *"--json closedAt,comments"*) jq -r "${@: -1}" "$NOTES_FIXTURE/pr.close.json" ;; *) cat "$NOTES_FIXTURE/pr.state" ;; esac'
  run cmd_reap
  assert_output --partial 'failed queue item fix-crash (PR O/game#12 closed unmerged)'
  [ ! -e "$NOTES_FIXTURE/fj.urls" ] || fail "Forgejo asked for a GitHub ref"
  grep -q '^gh pr view 12 -R O/game ' "$NOTES_FIXTURE/calls.log" || fail "gh not asked for O/game"
  # the same checkout under agent-core forge failover lands on GitHub; a ref naming its Forgejo remote still reads Forgejo
  rm -rf "$SANDBOX/repos/game/.forgejo"
  git -C "$SANDBOX/repos/game" remote set-url forgejo https://git.example.test/f/game.git
  started_item fix-two lab:game-agent-2 run '' 'board:game:fix crash'
  agent-queue set fix-two pr=f/game#12 owner=agent >/dev/null
  run cmd_reap
  grep -qx 'https://git.example.test/api/v1/repos/f/game/pulls/12' "$NOTES_FIXTURE/fj.urls" || fail "Forgejo not asked for a Forgejo ref"
  run grep -c '^gh pr view 12 -R f/game' "$NOTES_FIXTURE/calls.log"
  assert_output 0
}


@test "reap: a ref remotes on both forges name, or one no remote names in its exact case, is read where the checkout lands" {
  fj_item merged success
  git -C "$SANDBOX/repos/game" remote add github https://github.com/o/game.git
  run cmd_reap
  assert_output --partial 'closed game: fix crash (queue item fix-crash, PR o/game#12 merged)'
  grep -qx 'https://git.example.test/api/v1/repos/o/game/pulls/12' "$NOTES_FIXTURE/fj.urls" || fail "Forgejo not asked"
  rm -f "$NOTES_FIXTURE/fj.urls"
  started_item fix-two lab:game-agent-2 run '' 'board:game:fix crash'
  agent-queue set fix-two pr=O/Game#12 owner=agent >/dev/null
  run cmd_reap
  grep -qx 'https://git.example.test/api/v1/repos/o/game/pulls/12' "$NOTES_FIXTURE/fj.urls" || fail "Forgejo not asked for a case-blind ref"
  run grep -c '^gh pr view' "$NOTES_FIXTURE/calls.log"
  assert_output 0
}

#!/usr/bin/env bats
# fleet-dispatch, reap: settling an item by its PR, the fix-ci and lander owners of a parked PR, and takeovers of pushed work.
# One of the tests/unit/fleet_dispatch/*.bats files, split so CI shards can spread them (ar-6688);
# the fixtures and setup they share are in common.bash beside it.
# One of two files (the other is fleet_dispatch_reap_pr_part2.bats): as one file it was a shard by itself (ar-8405).
# The setup and fixtures both use are in fleet_dispatch_reap_pr.bash beside it.

load 'fleet_dispatch_reap_pr'

@test "reap: a waiting item with no ask, PR or report goes back to queued once; one with an ask waits behind it, one in review stays parked (ar-5661)" {
  project game beta "$SANDBOX/repos/game"
  started_item idle lab:game-agent-2 run '' auto:epics waiting
  started_item blocked lab:game-agent-1 run '' human waiting
  started_item parked lab:game-agent-3 run '' human review
  id=$(agent-ask post --project game --task blocked --options 'a=keep it|b=drop it' 'which API?')
  agent-queue set blocked "note=waiting for the human to answer ask $id" lane_run=trial-1 >/dev/null
  stub model-lane 'echo "model-lane $*" >> "$NOTES_FIXTURE/calls.log"'

  run cmd_reap
  assert_success
  refute_output --partial 'failed queue item'
  assert_output --partial 'requeued queue item idle (game-agent-2 ended: waiting with no ask, PR or report)'
  [ -n "$(qitem queued idle)" ] || fail "a waiting item with no ask was not requeued"
  assert_equal "$(qfield "$(qitem queued idle)" note)" 'session game-agent-2 ended: waiting with no ask, PR or report; requeued'
  grep -q 'reaped game-agent-2: session gone, queue item idle requeued: waiting with no ask, PR or report' "$FLEET_DISPATCH_JOURNAL"
  # A pending ask on an item with no row leaves it in waiting/, where the answer moves it, never queued/
  # (ar-7309); a review item with no PR stays in review.
  refute_output --partial 'queue item blocked'
  assert_equal "$(agent-queue show blocked --json | jq -r .state)" waiting
  assert_equal "$(agent-queue show parked --json | jq -r .state)" review
  assert_equal "$(qfield "$(qitem review parked)" note)" 'session game-agent-3 ended; review without a PR'
  assert_not_called 'model-lane'
  mtime=$(stat -c %y "$(qitem waiting blocked)")
  dispatch_event() { echo "$*" >> "$NOTES_FIXTURE/events.log"; }

  # Its requeued run ends waiting again: it stays parked, with one row, and is not requeued a second time.
  agent-queue move idle running >/dev/null
  agent-queue move idle waiting >/dev/null
  # The requeue dropped its session: (cmd_move), and its next run records it again.
  agent-queue set idle session=lab:game-agent-2 >/dev/null
  : > "$NOTES_FIXTURE/calls.log"
  run cmd_reap
  assert_success
  run cmd_reap
  assert_success
  assert_equal "$(agent-queue show idle --json | jq -r .state)" waiting
  assert_equal "$(grep -c 'twice ended waiting with no ask, PR or report' "$NOTES_FIXTURE/calls.log")" 1
  assert [ ! -e "$NOTES_FIXTURE/events.log" ]
  assert_equal "$(stat -c %y "$(qitem waiting blocked)")" "$mtime"
  assert_equal "$(agent-queue show parked --json | jq -r .state)" review
}

# 2026-11-13 (ar-2267): consoles-p3 was closed status:failed while queued on an unanswered ask (OBAJTo);
# an item already queued must stay queued, not fail when its former session ends.
@test "reap: a queue item held on an unanswered ask stays queued, not failed (ar-2267)" {
  project game beta "$SANDBOX/repos/game"
  id=$(agent-ask post --project game --options 'a=yes|b=no' 'ship it?')
  started_item held lab:game-agent-1 '' '' human queued
  agent-queue set held ask="$id" >/dev/null

  run settle_item held game-agent-1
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
  run grep -F 'ptask game --agent done fix crash' "$NOTES_FIXTURE/calls.log"
  assert_output "notes --profile bnb ptask game --agent done fix crash --proof pr:o/game#12 commit:${OID:0:12}"
  # The reap and the settle are on the chain log, as the runner's own writes.
  # The settle goes under the land stage, where the registry (flow.json) folds it.
  run grep -o 'stage [a-z]* --action [a-z]* --from game --item fix-crash.* -- .*' "$NOTES_FIXTURE/calls.log"
  assert_output - <<OUT
stage dispatch --action reaped --from game --item fix-crash --why item was running --by fleet-dispatch -- session game-agent-1 gone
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
  run grep -c 'ptask game --agent done fix crash' "$NOTES_FIXTURE/calls.log"
  assert_output 0
  # A --repeat rerun on the row keeps the slug, and is still another item: told apart by its file.
  local done_it; done_it=$(agent-queue show fix-crash --json)
  rm "$AGENT_QUEUE_DIR"/queued/*-asker.md
  started_item fix-crash '' '' '' 'board:game:fix crash' queued
  run close_row fix-crash '' "$done_it"
  assert_success
  refute_output --partial 'closed game'
  # Negative control: with no other item on the row, the same close takes it.
  rm "$AGENT_QUEUE_DIR"/queued/*-fix-crash.md
  run close_row fix-crash '' "$done_it"
  assert_success
  assert_output --partial 'closed game: fix crash (queue item fix-crash, PR o/game#12 merged)'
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
  run close_row fix-crash
  run close_row fix-crash
  assert_equal "$(grep -c 'row left started, no merge proof' "$FLEET_DISPATCH_JOURNAL")" 1
  assert_not_called 'notes --profile bnb ptask game --agent add'
}

# A close notes refuses was a bare "failed" line on every pass that never said why (ucp-2587).
@test "reap: a close notes refuses logs its error once, row left started" {
  pr_item MERGED
  echo 'error: fix crash has 2 open child row(s) (gm-7, gm-8); finish them first' > "$NOTES_FIXTURE/ptask.done.fail"
  run cmd_reap
  assert_success
  refute_output --partial 'closed game'
  assert_equal "$(qfield "$(ls "$AGENT_QUEUE_DIR"/done/*/*-fix-crash.md)" status)" ok
  grep -qF 'closing game row fix crash failed: fix crash has 2 open child row(s) (gm-7, gm-8)' "$FLEET_DISPATCH_JOURNAL" || fail "no reason logged: $(cat "$FLEET_DISPATCH_JOURNAL")"
  run close_row fix-crash
  run close_row fix-crash
  assert_equal "$(grep -c 'closing game row fix crash failed' "$FLEET_DISPATCH_JOURNAL")" 1
  assert_not_called 'notes --profile bnb ptask game --agent add'
  grep -qF -- '- [/] fix crash' "$NOTES_FIXTURE/rows.game.agent" || fail "row moved"
  # The error changing (a child closed) is the same fact: no new line.
  echo 'error: fix crash has 1 open child row(s) (gm-8); finish them first' > "$NOTES_FIXTURE/ptask.done.fail"
  run close_row fix-crash
  assert_equal "$(grep -c 'closing game row fix crash failed' "$FLEET_DISPATCH_JOURNAL")" 1
  # Past the orphan window it reaches the agent board as a red once.
  DISPATCH_ORPHAN_HOURS=0
  run close_row fix-crash
  run close_row fix-crash
  assert_equal "$(grep -c 'ptask game --agent add chore(board): dispatch cannot close game row fix crash' "$NOTES_FIXTURE/calls.log")" 1
  # Once notes accepts the close, the row closes and the stuck marker goes.
  assert [ -e "$FLEET_DISPATCH_DIR/stuck/fix-crash" ]
  rm "$NOTES_FIXTURE/ptask.done.fail"
  run close_row fix-crash
  assert_output --partial 'closed game: fix crash'
  assert [ ! -e "$FLEET_DISPATCH_DIR/stuck/fix-crash" ]
  grep -qF -- '- [x] fix crash' "$NOTES_FIXTURE/rows.game.agent" || fail "row not closed"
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
  gh_script 'printf "gh %s\n" "$*" >> "$NOTES_FIXTURE/calls.log"; cat "$NOTES_FIXTURE/pr.state"'
  run cmd_reap
  assert_output --partial 'failed queue item fix-crash (PR O/game#12 closed unmerged)'
  [ ! -e "$NOTES_FIXTURE/fj.urls" ] || fail "Forgejo asked for a GitHub ref"
  grep -q '^gh pr view 12 -R O/game ' "$NOTES_FIXTURE/calls.log" || fail "gh not asked for O/game"
  # the same checkout under forge-failover lands on GitHub; a ref naming its Forgejo remote still reads Forgejo
  rm -rf "$SANDBOX/repos/game/.forgejo"
  git -C "$SANDBOX/repos/game" remote set-url forgejo https://git.example.test/f/game.git
  started_item fix-two lab:game-agent-2 run '' 'board:game:fix crash'
  agent-queue set fix-two pr=f/game#12 lane=agent >/dev/null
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
  agent-queue set fix-two pr=O/Game#12 lane=agent >/dev/null
  run cmd_reap
  grep -qx 'https://git.example.test/api/v1/repos/o/game/pulls/12' "$NOTES_FIXTURE/fj.urls" || fail "Forgejo not asked for a case-blind ref"
  run grep -c '^gh pr view' "$NOTES_FIXTURE/calls.log"
  assert_output 0
}

# 2026-11-21 to 12-06: audio is not cloned on razer-laptop, so its kblack0610/audio#20 had no remote to name a
# forge and went to gh, "Could not resolve to a Repository" on every pass (au-33). The map's forgejo slug names it.
@test "reap: a pr: whose repo has no checkout here is read from the forge its project-map forgejo slug names, never gh (au-33)" {
  fj_item open success
  project audio beta -
  jq '.forges.forgejo = "git.example.test" | .trackers.audio.forgejo = "kblack0610/audio"' "$DISPATCH_PROJECT_MAP" > "$SANDBOX/m" &&
    mv "$SANDBOX/m" "$DISPATCH_PROJECT_MAP"
  started_item fix-au lab:audio-agent-1 run '' human running audio
  agent-queue set fix-au pr=kblack0610/audio#12 >/dev/null
  run cmd_reap
  assert_output --partial 'review queue item fix-au (PR kblack0610/audio#12 open'
  grep -qx 'https://git.example.test/api/v1/repos/kblack0610/audio/pulls/12' "$NOTES_FIXTURE/fj.urls" || fail "Forgejo not asked"
  run grep -c '^gh pr view 12 -R kblack0610/audio' "$NOTES_FIXTURE/calls.log"
  assert_output 0
  # NEGATIVE CONTROL: a ref no tracker's forgejo slug spells exactly (case is the forge's mark) is still gh's.
  started_item fix-gh lab:audio-agent-2 run '' human running audio
  agent-queue set fix-gh pr=Kblack0610/audio#12 >/dev/null
  run cmd_reap
  grep -q '^gh pr view 12 -R Kblack0610/audio' "$NOTES_FIXTURE/calls.log" || fail "gh not asked for a GitHub-cased ref"
  grep -q 'queue item fix-gh left: could not read PR Kblack0610/audio#12' "$FLEET_DISPATCH_JOURNAL" || fail "no reason logged"
  # NEGATIVE CONTROL: a map host not on SO_FORGEJO_HOSTS is never called; the ref stays gh's, as an unlisted remote's does.
  rm -f "$NOTES_FIXTURE/fj.urls"
  started_item fix-host lab:audio-agent-3 run '' human running audio
  agent-queue set fix-host pr=kblack0610/audio#12 >/dev/null
  SO_FORGEJO_HOSTS=git.other.test run cmd_reap
  [ ! -e "$NOTES_FIXTURE/fj.urls" ] || fail "an unlisted map host was called"
  grep -q 'queue item fix-host left: could not read PR kblack0610/audio#12' "$FLEET_DISPATCH_JOURNAL" || fail "no reason logged"
}

@test "reap: a Forgejo PR on a host not listed is never asked (no token leaves) and the item is left; a bare pr: needs its Item stamp" {
  fj_item merged success
  SO_FORGEJO_HOSTS=git.other.test run cmd_reap
  assert_equal "$(agent-queue show fix-crash --json | jq -r .state)" running
  [ ! -e "$NOTES_FIXTURE/fj.urls" ] || fail "an unlisted host was called"
  grep -q 'queue item fix-crash left: could not read PR o/game#12' "$FLEET_DISPATCH_JOURNAL" || fail "no reason logged"
  # a bare number is read from the project's checkout, and only a PR whose body stamps the item counts
  agent-queue set fix-crash pr=12 >/dev/null
  fj_pr merged "$OID" 'Item: other-item'
  run cmd_reap
  assert_equal "$(agent-queue show fix-crash --json | jq -r .state)" running
  fj_pr merged
  run cmd_reap
  assert_equal "$(qfield "$(ls "$AGENT_QUEUE_DIR"/done/*/*-fix-crash.md)" status)" ok
}

# 2026-11-29: a headless run parked its item in review on a red PR, its pane the replay viewer, and
# reap read that live pane as the owner, so no fix-ci came for 4 days (ar-4101, ar-4026, #3557).
@test "reap: a headless run's red PR parked in review on its replay gets a fix-ci owner and the replay closes; a live pane with no replay mark, or a report with no PR, keeps it" {
  pr_item OPEN
  printf '%s\n' '{"harnesses": {"paid": {"launcher": "opencode", "sandbox": "pub"}}}' > "$SANDBOX/harnesses.json"
  HARNESSES="$SANDBOX/harnesses.json"
  stub tmux-close 'echo "tmux-close $*" >> "$NOTES_FIXTURE/calls.log"'
  stub agent-panel 'exit 0'
  sed -i 's/^agent: claude/agent: paid/' "$AGENT_QUEUE_DIR"/running/*-fix-crash.md
  fix_ended 1111111111111111111111111111111111111111 FAIL
  echo game-agent-1 > "$NOTES_FIXTURE/tmux.sessions.lab"
  # NEGATIVE CONTROL: the same live pane with no replay record or mark is a session that may still own it.
  run cmd_reap
  assert_success
  assert_equal "$(agent-queue show fix-crash --json | jq -r .state)" review
  mkdir -p "$FLEET_DISPATCH_DIR/replay"
  printf 'lab\tgame-agent-1\t\n' > "$FLEET_DISPATCH_DIR/replay/fix-crash@game-agent-1"
  echo fix-crash > "$NOTES_FIXTURE/tmux.option.game-agent-1.@headless"
  run cmd_reap
  assert_success
  assert_output --partial 'fix-ci queue item fix-crash (PR o/game#12 red at 111111111111, try 1 of 2)'
  assert_equal "$(agent-queue show fix-crash --json | jq -r .state)" queued
  assert_called "tmux-close -L lab session game-agent-1"
  [ ! -e "$FLEET_DISPATCH_DIR/replay/fix-crash@game-agent-1" ] || fail "the replay's record outlived its close"
  # NEGATIVE CONTROL: a report-only run parked in review (no PR) on its replay waits for its review, never closed ok.
  started_item rep lab:game-agent-rep '' '' human review
  sed -i 's/^agent: claude/agent: paid/' "$AGENT_QUEUE_DIR"/review/*-rep.md
  agent-queue set rep report=/tmp/rep.md >/dev/null
  printf 'lab\tgame-agent-rep\t\n' > "$FLEET_DISPATCH_DIR/replay/rep@game-agent-rep"
  echo rep > "$NOTES_FIXTURE/tmux.option.game-agent-rep.@headless"
  echo game-agent-rep >> "$NOTES_FIXTURE/tmux.sessions.lab"
  run cmd_reap
  assert_success
  assert_equal "$(agent-queue show rep --json | jq -r .state)" review
  assert_not_called "tmux-close -L lab session game-agent-rep"
}

# 2026-12-05: P1's session handed .dotfiles#4709 off at 19:27 and idled at its prompt; its cancelled image job sat 14h (ar-7748).
@test "reap: a review item its run handed off on its PR gets its owner while the Claude idles in its pane, or a lost pane record holds it" {
  pr_item OPEN
  stub agent-panel 'exit 0'
  stub tmux-close 'echo "tmux-close $*" >> "$NOTES_FIXTURE/calls.log"'
  fix_ended 1111111111111111111111111111111111111111 FAIL
  echo game-agent-1 > "$NOTES_FIXTURE/tmux.sessions.lab"
  # NEGATIVE CONTROL: a live session parked on its PR with no handoff is idle at its PR and keeps it.
  run cmd_reap
  assert_success
  assert_equal "$(agent-queue show fix-crash --json | jq -r .state)" review
  assert_not_called "tmux-close -L lab session game-agent-1"
  agent-queue set fix-crash end_reason=handoff >/dev/null
  sed -i 's/^agent: claude$/agent: claude\nawaiting: o\/game#12/' "$AGENT_QUEUE_DIR"/review/*-fix-crash.md
  # A session that will not close is left for the next pass: two agents never work one PR.
  stub tmux-close 'exit 1'
  run cmd_reap
  assert_success
  assert_equal "$(agent-queue show fix-crash --json | jq -r .state)" review
  stub tmux-close 'echo "tmux-close $*" >> "$NOTES_FIXTURE/calls.log"'
  run cmd_reap
  assert_success
  assert_output --partial 'fix-ci queue item fix-crash (PR o/game#12 red at 111111111111, try 1 of 2)'
  assert_equal "$(agent-queue show fix-crash --json | jq -r .state)" queued
  assert_called "tmux-close -L lab session game-agent-1"
  grep -q 'closed game-agent-1: queue item fix-crash was handed off' "$FLEET_DISPATCH_JOURNAL"
  # The same handoff with its tmux server gone and a lost pane record holding the session: restore owes it nothing.
  agent-queue move fix-crash running >/dev/null
  agent-queue set fix-crash session=lab:game-agent-1 >/dev/null
  agent-queue move fix-crash review --end handoff >/dev/null
  printf 'OPEN - %s FAIL\n' 2222222222222222222222222222222222222222 > "$NOTES_FIXTURE/pr.state"
  : > "$NOTES_FIXTURE/tmux.sessions.lab"
  mkdir -p "$FLEET_DISPATCH_DIR/panes"
  jq -n '{server: "lab", instance: "1 1", panes: [{session: "game-agent-1", window: "w", cwd: "/x", claude: "conv-1"}]}' \
    > "$FLEET_DISPATCH_DIR/panes/lab.lost.json"
  run cmd_reap
  assert_success
  assert_output --partial 'fix-ci queue item fix-crash (PR o/game#12 red at 222222222222'
}

# 2026-11-09: 16 of 20 PRs parked in review were red and nothing restarted them.
@test "reap: a red PR parked in review gets a fix-ci owner twice per head, then one agent row, no page (ar-4765); a new head starts again" {
  local h1=1111111111111111111111111111111111111111 h2=2222222222222222222222222222222222222222
  pr_item OPEN
  run cmd_reap
  assert_output --partial 'review queue item fix-crash'
  # checks still running or none: it stays parked, no owner
  for ci in PENDING NONE; do
    fix_ended "$h1" "$ci"
    run cmd_reap
    assert_success
    assert_equal "$(agent-queue show fix-crash --json | jq -r .state)" review
  done
  fix_ended "$h1" FAIL
  agent-queue set fix-crash mode=plan >/dev/null
  run cmd_reap
  assert_success
  assert_output --partial "fix-ci queue item fix-crash (PR o/game#12 red at ${h1:0:12}, try 1 of 2)"
  assert_equal "$(agent-queue show fix-crash --json | jq -r '[.state, .fix_tries, .mode] | join("|")')" "queued|1 $h1|oneshot"
  # its brief is the fix, on the PR's own branch, and it never merges
  run item_brief "$(agent-queue show fix-crash --json)"
  assert_line --index 0 '/fix-ci o/game#12'
  assert_output --partial 'gh pr checkout 12 -R o/game'
  assert_output --partial 'fix-ci try 1 of 2'
  assert_output --partial 'run agent-queue move fix-crash review'
  refute_output --partial 'Run agent-land in the foreground'
  echo '{"harnesses": {"opencode": {"headless": true}}}' > "$SANDBOX/h.json"; HARNESSES=$SANDBOX/h.json
  run item_brief "$(agent-queue show fix-crash --json)" opencode
  assert_line --index 0 'Read ~/.claude/skills/fix-ci/SKILL.md and follow it for PR o/game#12.'
  # the fix session pushed and it is red again: the second try
  fix_ended "$h2" FAIL
  run cmd_reap
  assert_output --partial 'try 2 of 2'
  # spent: one #red #escalate row on the project's agent board, the item left parked on its PR.
  # NEGATIVE CONTROL: before ar-4765 this was a human-sheet row and a page.
  fix_ended "$h2" FAIL
  run cmd_reap
  assert_output --partial 'agent row for queue item fix-crash (PR o/game#12 red after 2 fix-ci tries, on the game board)'
  assert_equal "$(agent-queue show fix-crash --json | jq -r '[.state, .fix_human] | join("|")')" "review|$h2 fix"
  # the gated agent-runtime board takes a row only with an evidenced reason (ar-7558)
  assert_called "notes --profile bnb ptask game --agent add fix(ci): PR o/game#12 is red at ${h2:0:12} after 2 fix-ci tries; fix it or close it (queue item fix-crash) #red #escalate #size/s --origin fleet-dispatch --why runtime-fault"
  run cmd_reap
  refute_output --partial 'fix-crash'
  assert_equal "$(grep -c 'ptask game --agent add fix(ci)' "$NOTES_FIXTURE/calls.log")" 1
  assert_equal "$(grep -c 'ptask game add' "$NOTES_FIXTURE/calls.log")" 0
  assert_equal "$(grep -c 'agent-notify' "$NOTES_FIXTURE/calls.log")" 0
  # a push moved the head and it is red: the count starts again
  fix_ended "$h1" FAIL
  run cmd_reap
  assert_output --partial 'try 1 of 2'
  assert_equal "$(agent-queue show fix-crash --json | jq -r '[.state, .fix_human // ""] | join("|")')" "queued|"
}

# 2026-11-25: #3516, #3538 and #3576 read red with every job cancelled at ~617s on starved runners. fix-ci
# may not rerun a timeout and found nothing to fix, so each spent two tries and sat escalated.
@test "reap: a PR red on runner timeouts only gets its failed jobs rerun once per head, no fix try; still cut after it, fix-ci" {
  local h1=1111111111111111111111111111111111111111 h2=2222222222222222222222222222222222222222
  pr_item OPEN
  run cmd_reap
  fix_ended "$h1" INFRA MERGEABLE 101,102
  run cmd_reap
  assert_success
  assert_output --partial "rerun queue item fix-crash (PR o/game#12 red at ${h1:0:12} on runner timeouts, run 101 102)"
  assert_called "gh run rerun 101 --failed -R o/game"
  assert_called "gh run rerun 102 --failed -R o/game"
  assert_equal "$(agent-queue show fix-crash --json | jq -r '[.state, .rerun_tries, .fix_tries // "", .pr_owner // ""] | join("|")')" "review|1 $h1||"
  # the rerun runs: still parked
  fix_ended "$h1" PENDING
  run cmd_reap
  assert_equal "$(agent-queue show fix-crash --json | jq -r .state)" review
  # NEGATIVE CONTROL: cut again at the same head, the code may hang, so it is fix-ci's red and no second rerun
  fix_ended "$h1" INFRA MERGEABLE 103
  run cmd_reap
  assert_output --partial "fix-ci queue item fix-crash (PR o/game#12 red at ${h1:0:12}, try 1 of 2)"
  refute_output --partial 'rerun queue item'
  assert_equal "$(grep -c 'gh run rerun 103' "$NOTES_FIXTURE/calls.log")" 0
  # an item already escalated at a head, as the 2026-11-25 three were, still gets that head's one rerun
  agent-queue set fix-crash "fix_human=$h2 fix" "fix_tries=2 $h2" >/dev/null
  fix_ended "$h2" INFRA MERGEABLE 104
  run cmd_reap
  assert_output --partial "rerun queue item fix-crash (PR o/game#12 red at ${h2:0:12} on runner timeouts, run 104)"
  assert_called "gh run rerun 104 --failed -R o/game"
}

# ar-8164: a job GitHub failed having run no step (its runner lost before it began) has no steps in the rollup,
# so the PR read FAIL, not INFRA, and a fix-ci try was spent on a red no fix could clear.
@test "reap: a PR red only on a job that ran no step and the gate after it is rerun once, no fix try; a failed step is fix-ci's, read once a head" {
  local h1=1111111111111111111111111111111111111111 h2=2222222222222222222222222222222222222222 h3=3333333333333333333333333333333333333333
  pr_item OPEN
  run cmd_reap
  steps_gh
  # a push since reap read the head: the rollup is another head's, so no verdict, no stamp, a fix try as before
  lost_rollup "$h2"
  fix_ended "$h1" FAIL MERGEABLE 101 11,13
  run cmd_reap
  assert_output --partial "fix-ci queue item fix-crash (PR o/game#12 red at ${h1:0:12}, try 1 of 2)"
  assert_equal "$(agent-queue show fix-crash --json | jq -r '.steps_read // "-"')" -
  agent-queue set fix-crash fix_tries= pr_owner= >/dev/null
  lost_rollup "$h1"
  fix_ended "$h1" FAIL MERGEABLE 101 11,13
  run cmd_reap
  assert_success
  assert_output --partial "rerun queue item fix-crash (PR o/game#12 red at ${h1:0:12} on runner timeouts, run 101)"
  refute_output --partial 'fix-ci queue item'
  assert_called "gh run rerun 101 --failed -R o/game"
  assert_equal "$(agent-queue show fix-crash --json | jq -r '[.state, .rerun_tries, .fix_tries // "", .pr_owner // ""] | join("|")')" "review|1 $h1||"
  # NEGATIVE CONTROL: the shard ran and failed a step, so the red is the code's, and the verdict is stamped
  lost_rollup "$h2" success failure
  fix_ended "$h2" FAIL MERGEABLE 102 11,13
  run cmd_reap
  assert_output --partial "fix-ci queue item fix-crash (PR o/game#12 red at ${h2:0:12}, try 1 of 2)"
  assert_equal "$(grep -c 'gh run rerun 102' "$NOTES_FIXTURE/calls.log")" 0
  assert_equal "$(agent-queue show fix-crash --json | jq -r .steps_read)" "$h2 11,13"
  # an escalated head stays parked pass after pass, and its jobs are read once
  agent-queue set fix-crash "fix_human=$h3 fix" "fix_tries=2 $h3" >/dev/null
  lost_rollup "$h3" success failure
  fix_ended "$h3" FAIL MERGEABLE 103 11,13
  : > "$NOTES_FIXTURE/calls.log"
  run cmd_reap
  run cmd_reap
  assert_equal "$(grep -c 'actions/jobs/11' "$NOTES_FIXTURE/calls.log")" 1
  assert_equal "$(agent-queue show fix-crash --json | jq -r '[.state, .steps_read] | join("|")')" "review|$h3 11,13"
}

# 2026-11-29: 21 of the last 40 playground heads given a fix-ci try were red only on the merge gate's
# "re-gate: main changed" line (#3227 spent 7), which the train's next gate clears and no fix can (ar-6427).
@test "reap: a PR red only on the merge gate's re-gate waits on the gate with no fix try, read once a head; past the wait, fix-ci" {
  local h1=1111111111111111111111111111111111111111
  pr_item OPEN
  run cmd_reap
  regate_gh
  ann 51 're-gate: main changed Assets/A.cs that EditMode depends on since run 9 tested abc123'
  fix_ended "$h1" FAIL MERGEABLE 7 51
  run cmd_reap
  assert_success
  refute_output --partial 'fix-ci queue item'
  assert_equal "$(agent-queue show fix-crash --json | jq -r '[.state, .fix_tries // "", .pr_owner // "", (.regate_wait | split(" ") | [.[0], .[2]] | join(" "))] | join("|")')" "review|||$h1 51"
  assert_equal "$(agent-queue show fix-crash --json | jq -r .note)" "PR o/game#12 waits on the merge gate's re-gate at ${h1:0:12}: red only on main moving under its green gate; fix-ci takes it after 12h"
  # the next pass reads the stamp, not the annotations, and says nothing again
  run cmd_reap
  assert_equal "$(grep -c 'check-runs/51/annotations' "$NOTES_FIXTURE/calls.log")" 1
  assert_equal "$(agent-queue show fix-crash --json | jq -r '[.state, .fix_tries // ""] | join("|")')" 'review|'
  # the gate ran again and main had moved again: a new job, the same wait
  local t; t=$(agent-queue show fix-crash --json | jq -r '.regate_wait | split(" ")[1]')
  ann 61 're-gate: main changed Assets/B.cs that EditMode depends on since run 10 tested abc124'
  fix_ended "$h1" FAIL MERGEABLE 8 61
  run cmd_reap
  assert_equal "$(agent-queue show fix-crash --json | jq -r '[.state, .regate_wait] | join("|")')" "review|$h1 $t 61"
  # NEGATIVE CONTROL: a wait past DISPATCH_REGATE_HOURS (a member the train dropped) is fix-ci's
  agent-queue set fix-crash "regate_wait=$h1 $(($(date +%s) - 13 * 3600)) 61" >/dev/null
  run cmd_reap
  assert_output --partial "fix-ci queue item fix-crash (PR o/game#12 red at ${h1:0:12}, try 1 of 2)"
}

@test "reap: a re-gate red beside a real failure, or a real red alone, still spends a fix-ci try" {
  local h1=1111111111111111111111111111111111111111 h2=2222222222222222222222222222222222222222
  pr_item OPEN
  run cmd_reap
  regate_gh
  # NEGATIVE CONTROL: the gate line is a re-gate, and a test job is red too
  ann 51 're-gate: main changed Assets/A.cs that EditMode depends on since run 9 tested abc123' 'a Checks job ended failure'
  ann 52 'Expected 3 but was 4'
  fix_ended "$h1" FAIL MERGEABLE 7 51,52
  run cmd_reap
  assert_output --partial "fix-ci queue item fix-crash (PR o/game#12 red at ${h1:0:12}, try 1 of 2)"
  assert_equal "$(agent-queue show fix-crash --json | jq -r .regate_wait)" "$h1 - 51,52"
  # NEGATIVE CONTROL: a real test red, no gate line at all
  ann 53 'Expected 3 but was 4'
  fix_ended "$h2" FAIL MERGEABLE 8 53
  run cmd_reap
  assert_output --partial "fix-ci queue item fix-crash (PR o/game#12 red at ${h2:0:12}"
}

# ucp-486 and ucp-486-finish-landing both named #2127 (set pr= is never refused) and each got an owner.
@test "reap: two items parked on one PR get one owner, the one queued first; the other stays in review, said once" {
  local h1=1111111111111111111111111111111111111111
  pr_item OPEN
  run cmd_reap
  started_item twin lab:game-agent-1 '' '' human review
  agent-queue set twin pr=o/game#12 >/dev/null
  fix_ended "$h1" FAIL
  run cmd_reap
  assert_output --partial "fix-ci queue item fix-crash (PR o/game#12 red at ${h1:0:12}, try 1 of 2)"
  refute_output --partial 'fix-ci queue item twin'
  assert_equal "$(agent-queue show twin --json | jq -r '[.state, .fix_tries // "", .note] | join("|")')" 'review||PR o/game#12 is worked by queue item fix-crash'
  run cmd_reap
  refute_output --partial 'fix-ci queue item twin'
  assert_equal "$(grep -c 'queue item twin: PR o/game#12 red .*, left to queue item fix-crash' "$FLEET_DISPATCH_JOURNAL")" 1
  # NEGATIVE CONTROL: on a PR of its own, the twin gets its owner
  agent-queue set twin pr=o/game#13 >/dev/null
  run cmd_reap
  assert_output --partial 'fix-ci queue item twin (PR o/game#13'
}

@test "reap: a spent PR whose agent board refuses the row keeps its old stamp, so the next pass files it" {
  local h1=1111111111111111111111111111111111111111
  pr_item OPEN
  run cmd_reap
  touch "$NOTES_FIXTURE/refuse.game"
  for _ in 1 2 3; do fix_ended "$h1" FAIL; run cmd_reap; done
  assert_output --partial 'agent row for queue item fix-crash (PR o/game#12 red after 2 fix-ci tries, not filed: the game board did not take the row (notes exit 1))'
  assert_equal "$(agent-queue show fix-crash --json | jq -r '.fix_human // ""')" ""
  rm "$NOTES_FIXTURE/refuse.game"
  fix_ended "$h1" FAIL; run cmd_reap
  assert_output --partial 'agent row for queue item fix-crash (PR o/game#12 red after 2 fix-ci tries, on the game board)'
  assert_equal "$(agent-queue show fix-crash --json | jq -r .fix_human)" "$h1 fix"
  fix_ended "$h1" FAIL; run cmd_reap
  refute_output --partial 'fix-crash'
}

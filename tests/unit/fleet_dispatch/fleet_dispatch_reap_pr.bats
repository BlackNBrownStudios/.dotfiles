#!/usr/bin/env bats
# fleet-dispatch, reap: settling an item by its PR, the fix-ci and lander owners of a parked PR, and takeovers of pushed work.
# One of the tests/unit/fleet_dispatch/*.bats files, split so CI shards can spread them (ar-6688);
# the fixtures and setup they share are in common.bash beside it.
# shard-seconds: 82 (estimated at 2 s a test; tests/shard.sh reads it until main's table lists this file)

load 'common'
# TEMP ar-7876: each test's start and end to make's stdout (the job log, live), to name what holds the shard
_ar7876_out() { local p=$$ c; while [ "${p:-1}" -gt 1 ]; do c=$(tr '\0' ' ' < "/proc/$p/cmdline" 2>/dev/null); case "$c" in make*) printf 'TRACE %s %s\n' "$(date +%T)" "$*" > "/proc/$p/fd/1" 2>/dev/null; return 0 ;; esac; p=$(awk '{print $4}' "/proc/$p/stat" 2>/dev/null); done; return 0; }
_ar7876_out "start ${BATS_TEST_NAME:-?}"
teardown() { _ar7876_out "end ${BATS_TEST_NAME:-?}"; }

# takeover_item -- a running item on a gone session with no PR, whose Stop hook pushed branch work to
# origin at a commit main lacks (WORK); BASE is main's head. The branch is gone from the checkout.
takeover_item() {
  g() { git -C "$SANDBOX/repos/game" -c user.name=t -c user.email=t@t "$@"; }
  git init -q --bare "$SANDBOX/origin.git"
  git -c init.defaultBranch=main init -q "$SANDBOX/repos/game"
  g commit -q --allow-empty -m base
  g remote add origin "$SANDBOX/origin.git"
  g push -q origin HEAD:main
  BASE=$(g rev-parse HEAD)
  g checkout -q -b work
  g commit -q --allow-empty -m work
  g push -q origin work
  WORK=$(g rev-parse HEAD)
  g checkout -q main
  g branch -q -D work
  project game beta "$SANDBOX/repos/game"
  started_item tk lab:game-agent-1
  agent-queue set tk "branch=work@$WORK" >/dev/null
}

# branch_item <state> [head] -- takeover_item's item `tk`, whose session pushed branch `work` and opened PR
# o/game#7 from it without recording it; the gh stub lists PRs 3 (closed) and 7 (<state>, at <head>, default the
# pushed sha) by that head and reads #7 as <state>.
branch_item() {
  takeover_item
  printf '%s %s\n' "$1" "$WORK" > "$NOTES_FIXTURE/pr.state"
  stub gh 'printf "gh %s\n" "$*" >> "$NOTES_FIXTURE/calls.log"
case "$*" in
"pr list --head work --state all --json number,url,state,headRefOid") echo "[{\"number\":3,\"url\":\"https://github.com/o/game/pull/3\",\"state\":\"CLOSED\",\"headRefOid\":\"'"$WORK"'\"},{\"number\":7,\"url\":\"https://github.com/o/game/pull/7\",\"state\":\"'"$1"'\",\"headRefOid\":\"'"${2:-$WORK}"'\"}]" ;;
"pr list"*) echo "[]" ;;
*) [ -s "$NOTES_FIXTURE/pr.state" ] && cat "$NOTES_FIXTURE/pr.state" ;;
esac'
}

# fj_branch_item -- branch_item's `tk` on a Forgejo-canonical checkout; fj_list <PR json>... sets what its API lists (page 1).
fj_branch_item() {
  branch_item OPEN
  mkdir -p "$SANDBOX/repos/game/.forgejo/workflows"; : > "$SANDBOX/repos/game/.forgejo/workflows/mirror-to-github.yaml"
  git -C "$SANDBOX/repos/game" remote add forgejo https://git.example.test/o/game.git
  export SO_CURL=curl-fj SO_FORGEJO_HOSTS=git.example.test
  printf 'sekret-token' > "$RBW_FIXTURE/forgejo_repo_admin"
  stub curl-fj 'url=${*: -1}; printf "%s\n" "$url" >> "$NOTES_FIXTURE/fj.urls"; cat >/dev/null
case "$url" in */pulls\?state=all*) cat "$NOTES_FIXTURE/fj.list" ;; *) exit 22 ;; esac'
  : > "$NOTES_FIXTURE/calls.log"
}

fj_list() { printf '[%s]' "$(IFS=,; echo "$*")" > "$NOTES_FIXTURE/fj.list"; }

# fj_pr_json <number> <merged> <state> <head ref> <sha> -- one PR of Forgejo's list
fj_pr_json() {
  jq -cn --argjson n "$1" --argjson m "$2" --arg st "$3" --arg r "$4" --arg s "$5" \
    '{number: $n, merged: $m, state: $st, head: {ref: $r, sha: $s}, base: {repo: {full_name: "o/game"}}}'
}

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
  grep -q 'reaped game-agent-2: session gone, queue item idle requeued: waiting with no ask, PR or report' "$FLEET_DISPATCH_DIR/log.md"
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
  grep -q 'row left started, no merge proof' "$FLEET_DISPATCH_DIR"/log.md || fail "no reason logged"
  # ar-2897: every later pass found the same and logged it again; now once, and no row yet
  run close_row fix-crash
  run close_row fix-crash
  assert_equal "$(grep -c 'row left started, no merge proof' "$FLEET_DISPATCH_DIR"/log.md)" 1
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
  grep -qF 'closing game row fix crash failed: fix crash has 2 open child row(s) (gm-7, gm-8)' "$FLEET_DISPATCH_DIR"/log.md || fail "no reason logged: $(cat "$FLEET_DISPATCH_DIR"/log.md)"
  run close_row fix-crash
  run close_row fix-crash
  assert_equal "$(grep -c 'closing game row fix crash failed' "$FLEET_DISPATCH_DIR"/log.md)" 1
  assert_not_called 'notes --profile bnb ptask game --agent add'
  grep -qF -- '- [/] fix crash' "$NOTES_FIXTURE/rows.game.agent" || fail "row moved"
  # The error changing (a child closed) is the same fact: no new line.
  echo 'error: fix crash has 1 open child row(s) (gm-8); finish them first' > "$NOTES_FIXTURE/ptask.done.fail"
  run close_row fix-crash
  assert_equal "$(grep -c 'closing game row fix crash failed' "$FLEET_DISPATCH_DIR"/log.md)" 1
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

# adopt_closed <tags> <comment> -- pr_item's fix-crash as adopt-prs files it (from auto:adopt, its row game
# gm-7 started, tags <tags>), its PR o/game#12 closed with <comment> made a second before the close, an older and a
# later comment that each cite a decision; gh runs its real -q filter for the close read. Ask ywriLY is answered
# close, ask keepIT answered keep, ask pendNG pending.
adopt_closed() {
  pr_item CLOSED
  printf 'gm-7\t- [/] chore(review): land or close stranded PR o/game#12 <!-- id:gm-7 -->\n' > "$NOTES_FIXTURE/rows.game.agent"
  f=$(qitem running fix-crash)
  sed -i "s/^from: .*/from: auto:adopt\nrow: game:gm-7\ntags: $1/; /^lane: human/d; /^profile: /d" "$f"
  sheet_asks
  printf 'id: ywriLY\nstatus: answered\nanswered_by: judge\nanswer: close\nquestion: close #12?\n' > "$HOME/.agent/asks/game/ywriLY.md"
  printf 'id: keepIT\nstatus: answered\nanswered_by: judge\nanswer: keep: it still lands\nquestion: close #12?\n' > "$HOME/.agent/asks/game/keepIT.md"
  printf 'id: pendNG\nstatus: pending\nquestion: close #12?\n' > "$HOME/.agent/asks/game/pendNG.md"
  jq -n --arg b "$2" '{state: "CLOSED", closedAt: "2026-11-28T14:25:05Z", comments: [
    {body: "an earlier note: superseded by #77", createdAt: "2026-11-25T18:40:34Z"},
    {body: $b, createdAt: "2026-11-28T14:25:04Z"},
    {body: "a later comment, superseded by #99", createdAt: "2026-11-29T09:00:00Z"}]}' > "$NOTES_FIXTURE/pr.close.json"
  gh_script 'printf "gh %s\n" "$*" >> "$NOTES_FIXTURE/calls.log"
case "$*" in *"--json closedAt,comments"*) jq -r "${@: -1}" "$NOTES_FIXTURE/pr.close.json" ;; *) cat "$NOTES_FIXTURE/pr.state" ;; esac'
}

# ar-7876: pr-kblack0610-dotfiles-3595's session closed #3595 as superseded on ask ywriLY, reap failed the
# adopt item, its row ar-6458 went back to Next up and dispatch started it again on a PR already closed.
@test "reap: an adopt item whose PR closed citing an answered ask is cancelled as done and its row dropped, not re-queued" {
  adopt_closed adopt "Closing as superseded. The red was pool timeouts, not tests. Decision: ask ywriLY."
  run cmd_reap
  assert_success
  assert_output --partial 'cancelled queue item fix-crash as done (PR o/game#12 closed unmerged by decision)'
  assert_output --partial 'dropped game: gm-7 (queue item fix-crash cancelled: PR o/game#12 closed unmerged by decision: Closing as superseded.'
  f=$(qitem 'done/*' fix-crash)
  [ "$(qfield "$f" status)" = cancelled ] && [ "$(qfield "$f" cancel_as)" = done ] || fail "item not cancelled as done: $(cat "$f")"
  grep -qF -- '- [x] chore(review): land or close stranded PR o/game#12 <!-- id:gm-7 dropped: PR o/game#12 closed unmerged by decision: Closing as superseded.' \
    "$NOTES_FIXTURE/rows.game.agent" || fail "row not dropped: $(cat "$NOTES_FIXTURE/rows.game.agent")"
  ! grep -q ' unstart ' "$NOTES_FIXTURE/calls.log" || fail "row un-started, so dispatch would promote it again"
  ! grep -qs '"verdict":"failed"' "$FLEET_DISPATCH_DIR/verdicts.jsonl" || fail "a close by decision was recorded failed"
  run cmd_reap
  refute_output --partial 'dropped'
  refute_output --partial 'un-started'
}

@test "reap: an adopt item's close that cites a superseding PR drops its row too; the close comment is the one made by the close" {
  adopt_closed adopt "Superseded by #3608, which runs fast shards as job pods."
  run cmd_reap
  assert_output --partial 'dropped game: gm-7 (queue item fix-crash cancelled: PR o/game#12 closed unmerged by decision: Superseded by #3608'
}

@test "reap: an adopt item whose PR closed citing no decision still fails and un-starts its row" {
  # NEGATIVE CONTROL: the same reap and fixture, a comment with no decision in it. The older comment's
  # "superseded by #77" and the later one's "superseded by #99" were not made with the close, so neither is its reason.
  adopt_closed adopt "closing, this went stale"
  run cmd_reap
  assert_output --partial 'failed queue item fix-crash (PR o/game#12 closed unmerged)'
  assert_output --partial 'un-started game: gm-7 (queue item fix-crash ended failed)'
  grep -qF -- '- [ ] chore(review)' "$NOTES_FIXTURE/rows.game.agent" || fail "row not handed back"
}

@test "reap: an adopt item whose PR closed on an ask still pending fails as before" {
  adopt_closed adopt "Closing on ask pendNG."
  run cmd_reap
  assert_output --partial 'failed queue item fix-crash (PR o/game#12 closed unmerged)'
  refute_output --partial 'dropped'
}

@test "reap: an adopt item whose PR closed on an ask answered other than close fails as before" {
  adopt_closed adopt "Closing on Ask keepIT."
  run cmd_reap
  assert_output --partial 'failed queue item fix-crash (PR o/game#12 closed unmerged)'
  refute_output --partial 'dropped'
}

@test "reap: an adopt item whose close comment cannot be read stays running, never failed" {
  adopt_closed adopt "Superseded by #3608."
  gh_script 'case "$*" in *"--json closedAt,comments"*) exit 1 ;; *) cat "$NOTES_FIXTURE/pr.state" ;; esac'
  run cmd_reap
  assert_success
  refute_output --partial 'failed queue item'
  refute_output --partial 'dropped'
  assert_equal "$(agent-queue show fix-crash --json | jq -r .state)" running
  grep -q 'queue item fix-crash left: could not read the close comment of PR o/game#12' "$FLEET_DISPATCH_DIR"/log.md || fail "no reason logged"
}

@test "reap: a work item's PR closed by decision is no adopt close: it fails and its row goes back to be judged" {
  adopt_closed cleanup "Superseded by #3608. Decision: ask ywriLY."
  run cmd_reap
  assert_output --partial 'failed queue item fix-crash (PR o/game#12 closed unmerged)'
  refute_output --partial 'dropped'
  ! grep -q 'closedAt,comments' "$NOTES_FIXTURE/calls.log" || fail "a work item's close comment was read"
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
  grep -q 'queue item fix-gh left: could not read PR Kblack0610/audio#12' "$FLEET_DISPATCH_DIR"/log.md || fail "no reason logged"
  # NEGATIVE CONTROL: a map host not on SO_FORGEJO_HOSTS is never called; the ref stays gh's, as an unlisted remote's does.
  rm -f "$NOTES_FIXTURE/fj.urls"
  started_item fix-host lab:audio-agent-3 run '' human running audio
  agent-queue set fix-host pr=kblack0610/audio#12 >/dev/null
  SO_FORGEJO_HOSTS=git.other.test run cmd_reap
  [ ! -e "$NOTES_FIXTURE/fj.urls" ] || fail "an unlisted map host was called"
  grep -q 'queue item fix-host left: could not read PR kblack0610/audio#12' "$FLEET_DISPATCH_DIR"/log.md || fail "no reason logged"
}

@test "reap: a Forgejo PR on a host not listed is never asked (no token leaves) and the item is left; a bare pr: needs its Item stamp" {
  fj_item merged success
  SO_FORGEJO_HOSTS=git.other.test run cmd_reap
  assert_equal "$(agent-queue show fix-crash --json | jq -r .state)" running
  [ ! -e "$NOTES_FIXTURE/fj.urls" ] || fail "an unlisted host was called"
  grep -q 'queue item fix-crash left: could not read PR o/game#12' "$FLEET_DISPATCH_DIR"/log.md || fail "no reason logged"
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
  grep -q 'closed game-agent-1: queue item fix-crash was handed off' "$FLEET_DISPATCH_DIR/log.md"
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
  assert_equal "$(grep -c 'queue item twin: PR o/game#12 red .*, left to queue item fix-crash' "$LOG")" 1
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

# 2026-12-06: with intake held, ucp#3693's and fin-8's rows were refused 23 times each (notes exit 6), said only on stderr.
hold_intake() { stub agent-hold '[ "$2" != intake ] || { echo "held: intake since 2026-12-05T11:22 by human: board cleanup"; exit 1; }'; }

@test "reap: while intake is held a spent PR's row waits in fleet-dispatch stopped, said once; the first reap after the hold files it" {
  local h1=1111111111111111111111111111111111111111 out=''
  pr_item OPEN
  run cmd_reap
  printf '6\nintake is closed\n' > "$NOTES_FIXTURE/refuse.game"
  hold_intake
  for _ in 1 2 3; do fix_ended "$h1" FAIL; run cmd_reap; out+=$output$'\n'; done
  refute grep -q 'not filed' <<<"$out"
  assert_equal "$(grep -c 'agent row for queue item fix-crash (PR o/game#12 red after 2 fix-ci tries, held: intake is closed' <<<"$out")" 1
  assert_equal "$(grep -c 'queue item fix-crash: .*held: intake is closed' "$LOG")" 1
  assert_equal "$(agent-queue show fix-crash --json | jq -r '.fix_human // ""')" "$h1 fix"
  run cmd_stopped
  assert_output --partial ': fix(ci): PR o/game#12 is red at 111111111111 after 2 fix-ci tries; fix it or close it (queue item fix-crash). Filed once intake reopens.'
  # A switch that cannot be read is no hold: the board is asked, and notes refuses
  stub agent-hold 'exit 2'
  run file_row agent "$(agent-queue show fix-crash --json)" "chore(x): probe"
  assert_output --partial 'not filed: the game board did not take the row (notes exit 6)'
  # NEGATIVE CONTROL: the hold released, the next reap files the held row once and the stall is gone
  rm "$NOTES_FIXTURE/refuse.game"
  stub agent-hold 'exit 0'
  run cmd_reap; run cmd_reap
  assert_equal "$(grep -c 'queue item fix-crash: intake reopened, so its held row went to its board: on the game board' "$LOG")" 1
  run cmd_stopped
  refute_output --partial 'Stalled since'
}

@test "reap: a held row whose item closed is dropped, never filed" {
  local h1=1111111111111111111111111111111111111111
  pr_item OPEN
  run cmd_reap
  hold_intake
  for _ in 1 2 3; do fix_ended "$h1" FAIL; run cmd_reap; done
  run cmd_stopped
  assert_output --partial 'queue item fix-crash). Filed once intake reopens.'
  agent-queue cancel fix-crash --why test >/dev/null
  run cmd_reap
  run cmd_stopped
  refute_output --partial 'Stalled since'
  stub agent-hold 'exit 0'
  run cmd_reap
  refute grep -q 'intake reopened' "$LOG"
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
  grep -q "queue item tk requeued from branch work at ${WORK:0:12} (takeover 2 of 2)" "$FLEET_DISPATCH_DIR"/log.md || fail "second takeover not logged"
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
  grep -qF "its branch's PR o/game#7 recorded" "$FLEET_DISPATCH_DIR"/log.md || fail "recorded PR not logged"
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

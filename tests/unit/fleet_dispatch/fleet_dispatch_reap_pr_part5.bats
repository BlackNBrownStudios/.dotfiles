#!/usr/bin/env bats
# A part of fleet_dispatch_reap_pr.bats (see its header), split so each part fits one shard (ar-8486).

load 'fleet_dispatch_reap_pr'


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
  assert_output --partial "asked about queue item fix-crash (PR o/game#12 is in conflict with its base at ${h1:0:12} after 2 land tries"
  grep -q 'PR o/game#12 is in conflict with its base after 2 land tries' "$HOME"/.agent/asks/*/"$(agent-queue show fix-crash --json | jq -r .ask)".md || fail 'the ask lacks the PR'
  assert_not_called 'ptask game --owner agent add'
}


# ar-8797: the escalation filed a row for #5147 four minutes after it merged. The pass read the PR open and in
# conflict; gh reads it merged by the time the ask is due, so nothing is asked and the stamp is not set.
@test "reap: a land escalation re-reads the PR live and files nothing when gh now says it merged" {
  local h1=1111111111111111111111111111111111111111
  pr_item OPEN
  stub model-lane 'echo "{\"dispatch_model\":\"opus\"}"'
  for _ in 1 2; do fix_ended "$h1" "NONE CONFLICTING"; run cmd_reap; done
  assert_equal "$(agent-queue show fix-crash --json | jq -r .land_tries)" "2 $h1 conflict"
  # the pass's first read is the open, conflicting PR; every read after it is the merge
  printf 'MERGED %s %s PASS MERGEABLE\n' "$OID" "$h1" > "$NOTES_FIXTURE/pr.merged"
  gh_script 'printf "gh %s\n" "$*" >> "$NOTES_FIXTURE/calls.log"; cat "$NOTES_FIXTURE/pr.state"; [ ! -s "$NOTES_FIXTURE/pr.merged" ] || cp "$NOTES_FIXTURE/pr.merged" "$NOTES_FIXTURE/pr.state"'
  fix_ended "$h1" "NONE CONFLICTING"
  run cmd_reap
  assert_success
  refute_output --partial 'asked about queue item fix-crash'
  assert_equal "$(agent-queue show fix-crash --json | jq -r '.ask // ""')" ''
  # parked in review with no stamp: the pass's first read was the open PR, so only the re-read saw the merge
  assert_equal "$(agent-queue show fix-crash --json | jq -r '[.state, (.fix_human // "")] | join("|")')" "review|"
}


# ar-8797: a push between the pass's read and the filing moves the head, so the ask would name a head that is gone.
@test "reap: a land escalation files nothing when the live read finds the PR on a new head" {
  local h1=1111111111111111111111111111111111111111 h2=2222222222222222222222222222222222222222
  pr_item OPEN
  stub model-lane 'echo "{\"dispatch_model\":\"opus\"}"'
  for _ in 1 2; do fix_ended "$h1" "NONE CONFLICTING"; run cmd_reap; done
  printf 'OPEN - %s NONE CONFLICTING\n' "$h2" > "$NOTES_FIXTURE/pr.merged"
  gh_script 'printf "gh %s\n" "$*" >> "$NOTES_FIXTURE/calls.log"; cat "$NOTES_FIXTURE/pr.state"; [ ! -s "$NOTES_FIXTURE/pr.merged" ] || cp "$NOTES_FIXTURE/pr.merged" "$NOTES_FIXTURE/pr.state"'
  fix_ended "$h1" "NONE CONFLICTING"
  run cmd_reap
  assert_success
  assert_equal "$(agent-queue show fix-crash --json | jq -r '[.state, (.fix_human // ""), (.ask // "")] | join("|")')" "review||"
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
  run dispatch_store branch-pr <<<"$(agent-queue show tk --json)"
  assert_failure
  assert_not_called 'gh pr list'
}


@test "reap: a Forgejo checkout's branch PR is read from the forge's API through so_branch_prs, not gh (ar-6862)" {
  fj_branch_item
  fj_list "$(fj_pr_json 3 false closed work "$WORK")" "$(fj_pr_json 7 true closed work "$WORK")" "$(fj_pr_json 8 false open other "$WORK")"
  run dispatch_store branch-pr <<<"$(agent-queue show tk --json)"
  assert_success
  assert_output "o/game#7"
  assert_not_called 'gh pr list'
  grep -q 'git.example.test/api/v1/repos/o/game/pulls?state=all' "$NOTES_FIXTURE/fj.urls" || fail "the forge's PR list was not read"
}


@test "reap: branch-pr finds no PR (none, closed only, an older head) and says so by failing, never a PR called null#null (ar-6862)" {
  fj_branch_item
  fj_list "$(fj_pr_json 3 false closed work "$WORK")" "$(fj_pr_json 4 false open work 0123456789abcdef0123456789abcdef01234567)"
  run dispatch_store branch-pr <<<"$(agent-queue show tk --json)"
  assert_failure
  assert_output ""
  fj_list
  run dispatch_store branch-pr <<<"$(agent-queue show tk --json)"
  assert_failure
  assert_output ""
  stub gh 'echo "[]"'
  rm -rf "$SANDBOX/repos/game/.forgejo"
  run dispatch_store branch-pr <<<"$(agent-queue show tk --json)"
  assert_failure
  assert_output ""
}


@test "reap: a Forgejo PR whose branch was deleted after the merge reads head.ref as refs/pull/N/head and still matches by its head sha (ar-6862)" {
  fj_branch_item
  fj_list "$(fj_pr_json 7 true closed refs/pull/7/head "$WORK")"
  run dispatch_store branch-pr <<<"$(agent-queue show tk --json)"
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
  agent-queue drop validate-fix-crash-11111111 --why test >/dev/null
  fix_ended "$h1" PASS
  run cmd_reap
  assert_output --partial "land queue item fix-crash (PR o/game#12 green at ${h1:0:12}, try 1 of 2)"
}


# base_gh -- pr_item's gh, plus the PR's base and rollup ($NOTES_FIXTURE/pr.json, `pr view --json baseRefName,statusCheckRollup`)
# and main's tip: its check runs ($NOTES_FIXTURE/main.runs) and commit statuses ($NOTES_FIXTURE/main.status), each read through the call's own -q/--jq.
# base_red <PR conclusion> <main conclusion> writes them: the PR's `shell tests` job reads <PR conclusion> beside a green lint, and main's `shell tests` run <main conclusion>.
base_gh() {
  gh_script 'printf "gh %s\n" "$*" >> "$NOTES_FIXTURE/calls.log"
q=; prev=; for a in "$@"; do case $prev in -q | --jq) q=$a ;; esac; prev=$a; done
case "$*" in
*"--json baseRefName,statusCheckRollup"*) jq -r "$q" "$NOTES_FIXTURE/pr.json" ;;
api\ */commits/main/check-runs*) jq -r "$q" "$NOTES_FIXTURE/main.runs" ;;
api\ */commits/main/status*) jq -r "$q" "$NOTES_FIXTURE/main.status" ;;
*) [ -s "$NOTES_FIXTURE/pr.state" ] || exit 1; cat "$NOTES_FIXTURE/pr.state" ;;
esac'
}
base_red() {
  jq -cn --arg c "$1" '{baseRefName: "main", statusCheckRollup: [["shell tests", $c, 11], ["lint", "SUCCESS", 12]]
    | map({__typename: "CheckRun", name: .[0], workflowName: "tests", status: "COMPLETED", conclusion: .[1], detailsUrl: "https://github.com/o/game/actions/runs/101/job/\(.[2])"})}' > "$NOTES_FIXTURE/pr.json"
  jq -cn --arg c "$2" '{check_runs: [{name: "shell tests", conclusion: $c}, {name: "lint", conclusion: "success"}]}' > "$NOTES_FIXTURE/main.runs"
  echo '{"statuses": []}' > "$NOTES_FIXTURE/main.status"
}

@test "reap: a stacked PR red only on a check red on its base gets no fix-ci try while its after: item is live; a red of its own does, and so does the base red once that item closes ok (ar-10115)" {
  local h1=1111111111111111111111111111111111111111
  pr_item OPEN
  base_gh
  run cmd_reap
  started_item dep lab:game-agent-2 "" "" human review
  agent-queue set fix-crash after=dep >/dev/null
  base_red FAILURE failure
  fix_ended "$h1" FAIL
  run cmd_reap
  assert_success
  refute_output --partial 'fix-ci queue item fix-crash'
  assert_equal "$(agent-queue show fix-crash --json | jq -r '"\(.state)|\(.fix_tries // "")|\(.note)"')" 'review||PR o/game#12 red only on checks red on main too, stacked: its fix-ci starts once dep closes ok'
  # every pass the hold lasts spends no try, so the tries never reach the human's ask
  run cmd_reap
  refute_output --partial 'fix-ci queue item fix-crash'
  assert_equal "$(agent-queue show fix-crash --json | jq -r '"\(.state)|\(.fix_tries // "")"')" 'review|'
  # NEGATIVE CONTROL: main green, so the red is the PR's own: fix-ci takes it while dep is still live
  base_red FAILURE success
  run cmd_reap
  assert_output --partial "fix-ci queue item fix-crash (PR o/game#12 red at ${h1:0:12}, try 1 of 2)"
  # NEGATIVE CONTROL: main red again, but dep closed ok, so nothing holds the try
  agent-queue set fix-crash fix_tries= pr_owner= >/dev/null
  agent-queue move dep done --status ok >/dev/null
  base_red FAILURE failure
  fix_ended "$h1" FAIL
  run cmd_reap
  assert_output --partial "fix-ci queue item fix-crash (PR o/game#12 red at ${h1:0:12}, try 1 of 2)"
}

@test "reap: a green PR parked in review gets its lander while its after: item is live: only a fix-ci try on its base's red waits (ar-10427)" {
  local h1=1111111111111111111111111111111111111111
  pr_item OPEN
  run cmd_reap
  started_item dep lab:game-agent-2 "" "" human review
  agent-queue set fix-crash after=dep >/dev/null
  fix_ended "$h1" PASS
  run cmd_reap
  assert_success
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
  fix_ended "$h1" FAIL
  run cmd_reap
  assert_output --partial 'fix-ci queue item fix-crash'
}


# ar-9893: platform#1896, a legal-pr Terms fix, sat in review in conflict with no owner: no lander may merge it, and the human cannot merge a conflict.
@test "reap: a legal-pr item's PR in conflict gets fix-ci told to merge the base in, never a lander (ar-9893)" {
  local h1=1111111111111111111111111111111111111111
  pr_item OPEN
  run cmd_reap
  agent-queue set fix-crash tags=legal-pr pr_owner=fix >/dev/null
  fix_ended "$h1" PASS CONFLICTING
  run cmd_reap
  assert_success
  refute_output --partial 'land queue item fix-crash'
  assert_output --partial "fix-ci queue item fix-crash (PR o/game#12 in conflict with its base at ${h1:0:12}, try 1 of 2)"
  assert_equal "$(agent-queue show fix-crash --json | jq -r '[.state, .pr_owner, .fix_tries] | join("|")')" "queued|fix|1 $h1 conflict"
  run item_brief "$(agent-queue show fix-crash --json)"
  assert_output --partial 'is in conflict with its base at 111111111111, the human merges it'
  assert_output --partial 'Merge its base into its branch and resolve the conflicts first'
  assert_output --partial 'Do not merge'
  refute_output --partial 'agent-land'
  # NEGATIVE CONTROL: a red one's brief still names the red
  agent-queue set fix-crash "fix_tries=1 $h1" >/dev/null
  run item_brief "$(agent-queue show fix-crash --json)"
  assert_output --partial 'Its PR o/game#12 is red at 111111111111'
  refute_output --partial 'in conflict'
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
  # red: fix-ci owns it, and its own landing parks it for the human again (agent-land workflow gate)
  fix_ended "$h1" FAIL
  run cmd_reap
  assert_output --partial 'fix-ci queue item fix-crash'
}


@test "reap: a Forgejo PR list longer than a page is read across its pages, and an unreadable page fails the read, never reads as no PR (ar-9642)" {
  fj_branch_item
  export SO_FORGEJO_PAGE=2   # read by forge-pr, a child of the branch-pr op
  stub curl-fj 'url=${*: -1}; printf "%s\n" "$url" >> "$NOTES_FIXTURE/fj.urls"; cat >/dev/null
p=${url##*page=}; [ -f "$NOTES_FIXTURE/fj.page$p" ] && exec cat "$NOTES_FIXTURE/fj.page$p"; [ "$p" -gt 3 ] || exit 22; echo "[]"'
  printf '[%s,%s]' "$(fj_pr_json 9 false open a "$WORK")" "$(fj_pr_json 8 false open b "$WORK")" > "$NOTES_FIXTURE/fj.page1"
  printf '[%s,%s]' "$(fj_pr_json 7 true closed work "$WORK")" "$(fj_pr_json 6 false open c "$WORK")" > "$NOTES_FIXTURE/fj.page2"
  printf '[]' > "$NOTES_FIXTURE/fj.page3"   # past it, Forgejo answers [] (the stub, from page 4)
  run dispatch_store branch-pr <<<"$(agent-queue show tk --json)"
  assert_success
  assert_output "o/game#7"
  # NEGATIVE CONTROL: a page that cannot be read fails the read, so the reap never takes a PR it missed as none.
  rm "$NOTES_FIXTURE/fj.page3"
  run dispatch_store branch-pr <<<"$(agent-queue show tk --json)"
  assert_failure
  assert_output ""
}


# queue_gh <true|false|fail|dropped|by-hand> -- what GitHub's merge queue read of a PR answers (stubs/gh).
queue_gh() { echo "$1" > "${GH_FIXTURE:-$NOTES_FIXTURE}/gh.queue"; }
# land_state -> "<state>|<fix_tries>|<land_tries>|<headless_land's head>|<ask>" of fix-crash.
land_state() { agent-queue show fix-crash --json | jq -r '[.state, .fix_tries // "", .land_tries // "", (.headless_land // "" | split(" ")[0] // ""), .ask // ""] | join("|")'; }

# ar-11441: #6735 sat at position 96 of a queue merging 7 an hour, and each merge moved the base. ar-9179: 12 green PRs
# each spent 2 land tries at position 59, then got their own row for that one cause.
@test "reap: a green PR waiting in a moving merge queue gets no lander, no headless run, spends no land try and raises no ask; out of it, it does" {
  local h1=1111111111111111111111111111111111111111
  pr_item OPEN
  run cmd_reap
  queue_gh true
  agent-queue set fix-crash "land_tries=1 $h1" >/dev/null
  git -C "$SANDBOX/repos/game" -c user.name=t -c user.email=t@t commit -q --allow-empty -m "other (#13)"
  git -C "$SANDBOX/repos/game" push -q origin HEAD:main
  fix_ended "$h1" PASS
  run cmd_reap
  assert_success
  refute_output --partial 'queue item fix-crash (PR'
  # parked with the stamp that says agent-land records its merge, and nothing started on it
  assert_equal "$(land_state)" "review||1 $h1|$h1|"
  # both tries spent before the read: still no ask
  agent-queue set fix-crash "land_tries=2 $h1" >/dev/null
  run cmd_reap
  refute_output --partial 'asked about queue item fix-crash'
  assert_equal "$(land_state)" "review||2 $h1|$h1|"
  assert_not_called '--unit fleet-land-fix-crash'
  # NEGATIVE CONTROL: out of the queue, the same item takes its last try, then is asked about
  queue_gh false
  agent-queue set fix-crash "land_tries=1 $h1" >/dev/null
  run cmd_reap
  assert_output --partial "land queue item fix-crash (PR o/game#12 green at ${h1:0:12}, try 2 of 2)"
  fix_ended "$h1" PASS
  run cmd_reap
  assert_output --partial 'asked about queue item fix-crash'
}

# Its own checks stay green, so before this a dropped PR got a lander, which agent-land refused the enqueue (ar-12031).
@test "reap: a green PR its merge queue dropped on failed checks goes to a fix session, not a lander" {
  local h1=1111111111111111111111111111111111111111
  pr_item OPEN
  run cmd_reap
  queue_gh dropped
  agent-queue set fix-crash "headless_land=$h1 elsewhere" >/dev/null
  fix_ended "$h1" PASS
  run cmd_reap
  assert_success
  assert_output --partial "fix-ci queue item fix-crash (PR o/game#12 red in its merge queue at ${h1:0:12}, try 1 of 2)"
  assert_equal "$(agent-queue show fix-crash --json | jq -r '[.state, .fix_tries, .pr_owner] | join("|")')" "queued|1 $h1 queue|fix"
}

# ar-12804: a person took a PR out of the queue and the next landing put it back.
@test "reap: a green PR a person took out of its merge queue stays parked, with a note, and nothing lands it" {
  local h1=1111111111111111111111111111111111111111
  pr_item OPEN
  run cmd_reap
  queue_gh by-hand
  fix_ended "$h1" PASS
  run cmd_reap
  assert_success
  run cmd_reap
  refute_output --partial 'queue item fix-crash (PR'
  assert_not_called '--unit fleet-land-fix-crash'
  assert_equal "$(agent-queue show fix-crash --json | jq -r .state)" review
  run bash -c 'agent-queue show fix-crash --json | jq -r .note'
  assert_output --partial 'PR o/game#12 was taken out of its merge queue by hand by kb'
  run grep -c 'was taken out of its merge queue by hand by kb' "$FLEET_DISPATCH_JOURNAL"
  assert_output 1
}

@test "reap: a queued PR's item is finished with the window that landed it still open, and an unstamped one is left to it" {
  local h1=1111111111111111111111111111111111111111
  pr_item OPEN
  stub tmux-close 'echo "tmux-close $*" >> "$NOTES_FIXTURE/calls.log"'
  queue_gh dropped
  fix_ended "$h1" PASS
  echo game-agent-1 > "$NOTES_FIXTURE/tmux.sessions.lab"
  # NEGATIVE CONTROL: a live session parked on its PR that no landing left in the queue keeps it.
  run cmd_reap
  assert_success
  assert_equal "$(agent-queue show fix-crash --json | jq -r .state)" review
  agent-queue set fix-crash "headless_land=$h1 elsewhere" >/dev/null
  run cmd_reap
  assert_success
  assert_output --partial "fix-ci queue item fix-crash (PR o/game#12 red in its merge queue at ${h1:0:12}, try 1 of 2)"
  assert_not_called 'tmux-close -L lab session game-agent-1'
}

@test "reap: a merge queue read that fails parks a green PR for that pass, with no lander, no try and no ask" {
  local h1=1111111111111111111111111111111111111111
  pr_item OPEN
  run cmd_reap
  queue_gh fail
  agent-queue set fix-crash "land_tries=2 $h1" >/dev/null
  fix_ended "$h1" PASS
  run cmd_reap
  refute_output --partial 'asked about queue item fix-crash'
  assert_equal "$(land_state)" "review||2 $h1||"
  run grep -c 'merge queue: whether o/game#12 is in its merge queue could not be read (HTTP 502)' "$FLEET_DISPATCH_JOURNAL"
  refute_output 0
  # NEGATIVE CONTROL: the next pass reads it, out of the queue, and asks
  queue_gh false
  run cmd_reap
  assert_output --partial 'asked about queue item fix-crash'
}


# ar-10587: a stacked PR held by stack_held got only a note (item-set, which coord-watch drops), so no coordinator
# woke on the hold. It now writes one `parked` event naming the item, its row and its PR.
@test "reap: a stacked PR held off fix-ci on its base's red writes one parked event naming its row, and coord-watch wakes on it (ar-10587)" {
  local h1=1111111111111111111111111111111111111111
  pr_item OPEN
  base_gh
  run cmd_reap
  started_item dep lab:game-agent-2 "" "" human review
  agent-queue set fix-crash after=dep row=game:gm-9 >/dev/null
  printf '# plan\n## Follow-through\n- [ ] gm-9 the crash fix lands\n' > "$SANDBOX/coord.md"
  base_red FAILURE failure
  fix_ended "$h1" FAIL
  : > "$NOTES_FIXTURE/log.jsonl"
  run cmd_reap
  assert_success
  refute_output --partial 'fix-ci queue item fix-crash'
  assert_equal "$(agent-queue show fix-crash --json | jq -r .state)" review
  run env -u AGENT_QUEUE_ITEM -u CLAUDE_CODE_SESSION_ID "$REPO_ROOT/.local/bin/coord-watch" filter "$SANDBOX/coord.md" < "$NOTES_FIXTURE/log.jsonl"
  assert_success
  assert_output --regexp '^parked gm-9 item=fix-crash pr=o/game#12 \| PR o/game#12 red only on checks red on main too, stacked: its fix-ci starts once dep closes ok$'
  # NEGATIVE CONTROL: the next pass finds it held the same way and writes no second event, so the hold wakes once.
  : > "$NOTES_FIXTURE/log.jsonl"
  run cmd_reap
  assert_success
  run env -u AGENT_QUEUE_ITEM -u CLAUDE_CODE_SESSION_ID "$REPO_ROOT/.local/bin/coord-watch" filter "$SANDBOX/coord.md" < "$NOTES_FIXTURE/log.jsonl"
  assert_success
  assert_output ''
}


# ar-9876: P3 of plan abstract-llama sat in review about 1h on 2026-12-15, its PR in conflict, its session gone and its
# after: item live; stack_held wrote only a note, so its coordinator never woke. ar-10427 requeues the lander at once.
@test "reap: a stacked PR in conflict with its base, its session gone, is requeued and coord-watch wakes on it (ar-9876)" {
  local h1=1111111111111111111111111111111111111111
  pr_item OPEN
  run cmd_reap
  started_item dep lab:game-agent-2 "" "" human review
  agent-queue set fix-crash after=dep row=game:gm-9 >/dev/null
  printf '# plan\n## Follow-through\n- [ ] gm-9 the crash fix lands\n' > "$SANDBOX/coord.md"
  fix_ended "$h1" "NONE CONFLICTING"
  : > "$NOTES_FIXTURE/log.jsonl"
  run cmd_reap
  assert_success
  assert_output --partial "land queue item fix-crash (PR o/game#12 in conflict with its base at ${h1:0:12}, try 1 of 2)"
  assert_equal "$(agent-queue show fix-crash --json | jq -r .state)" queued
  run env -u AGENT_QUEUE_ITEM -u CLAUDE_CODE_SESSION_ID "$REPO_ROOT/.local/bin/coord-watch" filter "$SANDBOX/coord.md" < "$NOTES_FIXTURE/log.jsonl"
  assert_success
  assert_line --regexp '^requeued gm-9 item=fix-crash pr=o/game#12 \| PR in conflict with its base with nobody on it: land try 1$'
}
